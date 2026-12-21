//! Private text channels have their own authenticated worker, independent of
//! voice and the group management command queue.
use super::{Binding, Reply, explanation, group_config};
use clarity_client::presence::GroupSession;
use clarity_identity::Store;
use clarity_protocol::{
    ChannelKind, ChannelMessage, GroupCommand, GroupError, GroupReply, GroupSnapshot,
};
use std::time::{Duration, Instant};
use tokio::sync::oneshot;
use uuid::Uuid;

const REFRESH: Duration = Duration::from_secs(5);

/// Closed opens one channel on selection. Selecting again closes it.
/// Switching replaces the worker, draft and reply receiver. Disappearing
/// membership, channel or account also closes. No terminal states.
#[derive(Default)]
pub(super) enum Chat {
    #[default]
    Closed,
    Open(Box<Conversation>),
}

pub(super) struct Conversation {
    group: String,
    channel: String,
    editor: Uuid,
    draft: String,
    binding: Binding<GroupSession>,
    state: State,
}

struct Page {
    messages: Vec<ChannelMessage>,
    has_older: bool,
    before: Option<String>,
}

/// Initial requests the latest page. Ready accepts older/latest, send or
/// timed refresh of the displayed page. Pending owns a unique receiver.
/// Only a matching channel and ack enter Ready. Transient failure clears
/// history and enters Retry, preserving an unconfirmed post's nonce and
/// exact draft. Only explicit retry resends. Denial or malformed replies
/// enter terminal Denied, scrubbing the draft. Reopen to start over.
#[derive(Default)]
enum State {
    #[default]
    Initial,
    Ready {
        page: Page,
        due: Instant,
    },
    Pending {
        request: Request,
        previous: Option<Page>,
        rx: oneshot::Receiver<Reply>,
    },
    Retry {
        request: Request,
        error: GroupError,
    },
    Denied(GroupError),
}

#[derive(Clone, PartialEq, Eq)]
enum Request {
    Read(Option<String>),
    Send(String),
}

fn valid(body: &str) -> bool {
    !body.trim().is_empty()
        && body.len() <= 1500
        && !body
            .chars()
            .any(|ch| ch.is_control() && !matches!(ch, '\n' | '\t'))
}

impl Chat {
    pub(super) fn selected(&self, channel: &str) -> bool {
        matches!(self, Self::Open(chat) if chat.channel == channel)
    }

    pub(super) fn toggle(&mut self, group: &str, channel: &str) {
        *self = if self.selected(channel) {
            Self::Closed
        } else {
            Self::Open(Box::new(Conversation {
                group: group.into(),
                channel: channel.into(),
                editor: Uuid::new_v4(),
                draft: String::new(),
                binding: Binding::Detached,
                state: State::Initial,
            }))
        };
    }

    pub(super) fn reconcile(&mut self, groups: &[GroupSnapshot]) {
        if let Self::Open(chat) = self
            && !groups.iter().any(|g| {
                g.id == chat.group
                    && g.channels
                        .iter()
                        .any(|c| c.id == chat.channel && c.kind == ChannelKind::Text)
            })
        {
            *self = Self::Closed;
        }
    }

    pub(super) fn show(
        &mut self,
        ui: &mut egui::Ui,
        store: &Store,
        runtime: Option<&tokio::runtime::Handle>,
        primary: Option<[u8; 32]>,
        code: &str,
    ) {
        let Self::Open(chat) = self else { return };
        let now = Instant::now();
        if let State::Pending { rx, .. } = &mut chat.state {
            match rx.try_recv() {
                Ok(reply) => chat.finish(reply, now),
                Err(oneshot::error::TryRecvError::Closed) => {
                    chat.finish(Err(GroupError::Unavailable), now)
                }
                Err(oneshot::error::TryRecvError::Empty) => {}
            }
        }
        if matches!(&chat.binding, Binding::Attached(worker) if worker.is_closed()) {
            chat.binding = Binding::Detached;
            chat.lost(now);
        }
        let action = ui
            .push_id(chat.editor, |ui| chat.panel(ui, store, code, now))
            .inner;
        if let Some(request) = action {
            let (tx, rx) = oneshot::channel();
            let Some(command) = chat.begin(request, rx) else {
                return;
            };
            if matches!(chat.binding, Binding::Detached)
                && let (Some(rt), Some(config)) = (runtime, group_config(store))
            {
                let ctx = ui.ctx().clone();
                chat.binding
                    .attach(GroupSession::start(rt, config, primary, move || {
                        ctx.request_repaint()
                    }));
            }
            if let Binding::Attached(worker) = &chat.binding
                && let Err(error) = worker.submit(command, tx)
            {
                chat.finish(Err(error), now);
            }
            ui.ctx().request_repaint();
        }
    }
}

impl Conversation {
    fn begin(&mut self, request: Request, rx: oneshot::Receiver<Reply>) -> Option<GroupCommand> {
        match &self.state {
            State::Initial if request == Request::Read(None) => {}
            State::Ready { .. } => {}
            State::Retry { request: saved, .. } if saved == &request => {}
            _ => return None,
        }
        let group_id = self.group.clone();
        let channel_id = self.channel.clone();
        let command = match &request {
            Request::Read(before) => GroupCommand::History {
                group_id,
                channel_id,
                before: before.clone(),
            },
            Request::Send(nonce) if valid(&self.draft) => GroupCommand::PostMessage {
                group_id,
                channel_id,
                body: self.draft.clone(),
                nonce: nonce.clone(),
            },
            _ => return None,
        };
        let previous = match std::mem::take(&mut self.state) {
            State::Ready { page, .. } => Some(page),
            _ => None,
        };
        self.state = State::Pending {
            request,
            previous,
            rx,
        };
        Some(command)
    }

    fn lost(&mut self, now: Instant) {
        if matches!(self.state, State::Pending { .. }) {
            self.finish(Err(GroupError::Unavailable), now);
        } else if matches!(self.state, State::Ready { .. }) {
            self.state = State::Retry {
                request: Request::Read(None),
                error: GroupError::Unavailable,
            };
        }
    }

    fn finish(&mut self, reply: Reply, now: Instant) {
        if !matches!(self.state, State::Pending { .. }) {
            return;
        }
        let State::Pending { request, .. } = std::mem::take(&mut self.state) else {
            unreachable!()
        };
        let (before, expected) = match &request {
            Request::Read(before) => (before.clone(), None),
            Request::Send(nonce) => (None, Some(nonce)),
        };
        self.state = match reply {
            Ok(GroupReply::Messages {
                group_id,
                channel_id,
                messages,
                has_older,
                ack,
            }) if group_id == self.group
                && channel_id == self.channel
                && expected == ack.as_ref() =>
            {
                if ack.is_some() {
                    self.draft.clear();
                }
                State::Ready {
                    page: Page {
                        messages,
                        has_older,
                        before,
                    },
                    due: now + REFRESH,
                }
            }
            Err(error @ (GroupError::Unavailable | GroupError::RateLimited)) => {
                State::Retry { request, error }
            }
            other => {
                self.draft.clear();
                State::Denied(other.err().unwrap_or(GroupError::Invalid))
            }
        };
    }

    fn panel(
        &mut self,
        ui: &mut egui::Ui,
        store: &Store,
        code: &str,
        now: Instant,
    ) -> Option<Request> {
        let (page, idle) = match &self.state {
            State::Initial => return Some(Request::Read(None)),
            State::Pending {
                previous: Some(page),
                ..
            } => (page, false),
            State::Pending { previous: None, .. } => {
                ui.spinner();
                return None;
            }
            State::Ready { page, .. } => (page, true),
            State::Denied(error) => {
                ui.label(explanation(*error));
                return None;
            }
            State::Retry { request, error } => {
                ui.label(explanation(*error));
                let label = match request {
                    Request::Send(_) => {
                        ui.label("Delivery unconfirmed. Retry uses the same message ID.");
                        ui.label(&self.draft);
                        "Retry send"
                    }
                    Request::Read(_) => "Retry history",
                };
                return ui.button(label).clicked().then(|| request.clone());
            }
        };
        let mut action = None;
        ui.horizontal(|ui| {
            if ui
                .add_enabled(idle && page.has_older, egui::Button::new("Older"))
                .clicked()
                && let Some(first) = page.messages.first()
            {
                action = Some(Request::Read(Some(first.id.clone())));
            }
            if ui.add_enabled(idle, egui::Button::new("Latest")).clicked() {
                action = Some(Request::Read(None));
            }
            ui.small("Saved on this server. Members can read retained history.");
        });
        egui::ScrollArea::vertical()
            .id_salt(&page.before)
            .max_height(260.0)
            .stick_to_bottom(true)
            .show(ui, |ui| {
                if page.messages.is_empty() {
                    ui.label("No messages here yet.");
                }
                for message in &page.messages {
                    let author = if message.author == code {
                        "You"
                    } else {
                        store
                            .contacts
                            .name_of(&message.author)
                            .unwrap_or(&message.author)
                    };
                    ui.horizontal_wrapped(|ui| {
                        ui.strong(author);
                        if let Ok(stamp) =
                            time::OffsetDateTime::from_unix_timestamp(message.sent_at as i64)
                        {
                            ui.small(format!(
                                "{} {:02}:{:02} UTC",
                                stamp.date(),
                                stamp.hour(),
                                stamp.minute()
                            ));
                        }
                    });
                    ui.add(egui::Label::new(&message.body).wrap());
                    ui.add_space(6.0);
                }
            });
        let can_type = !matches!(
            self.state,
            State::Pending {
                request: Request::Send(_),
                ..
            }
        );
        ui.add_enabled(
            can_type,
            egui::TextEdit::multiline(&mut self.draft)
                .char_limit(1500)
                .hint_text("Write a message")
                .desired_width(f32::INFINITY)
                .desired_rows(2),
        );
        ui.horizontal(|ui| {
            if ui
                .add_enabled(idle && valid(&self.draft), egui::Button::new("Send"))
                .clicked()
            {
                action = Some(Request::Send(Uuid::new_v4().to_string()));
            }
            ui.small(format!("{} / 1500 bytes", self.draft.len()));
        });
        if action.is_none()
            && let State::Ready { due, .. } = self.state
        {
            if now >= due {
                return Some(Request::Read(page.before.clone()));
            }
            ui.ctx().request_repaint_after(due - now);
        }
        action
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn reply(ack: Option<&str>) -> Reply {
        Ok(GroupReply::Messages {
            group_id: "group".into(),
            channel_id: "text".into(),
            messages: vec![ChannelMessage {
                id: "old".into(),
                author: "test".into(),
                body: "hello".into(),
                sent_at: 42,
            }],
            ack: ack.map(str::to_owned),
            has_older: true,
        })
    }

    fn open() -> Box<Conversation> {
        let mut chat = Chat::Closed;
        chat.toggle("group", "text");
        let Chat::Open(mut c) = chat else { panic!() };
        assert!(matches!(
            c.begin(Request::Read(None), oneshot::channel().1),
            Some(GroupCommand::History { before: None, .. })
        ));
        c.finish(reply(None), Instant::now());
        c
    }

    #[test]
    fn paging_preserves_draft_and_post_returns_to_latest() {
        let mut c = open();
        c.draft = "draft".into();
        let now = Instant::now();
        assert!(
            matches!(c.begin(Request::Read(Some("old".into())),oneshot::channel().1),Some(GroupCommand::History{before:Some(id),..}) if id=="old")
        );
        assert!(
            c.begin(Request::Send("nonce".into()), oneshot::channel().1)
                .is_none()
        );
        c.finish(reply(None), now);
        assert!(
            matches!(&c.state, State::Ready{page:Page{before:Some(id),..},due} if id=="old" && *due==now+REFRESH)
        );
        assert_eq!(c.draft, "draft");
        c.begin(Request::Send("nonce".into()), oneshot::channel().1)
            .unwrap();
        c.finish(reply(Some("nonce")), now);
        assert!(matches!(
            c.state,
            State::Ready {
                page: Page { before: None, .. },
                ..
            }
        ));
        assert!(c.draft.is_empty());
    }

    #[test]
    fn retry_never_changes_nonce_or_body_and_denial_clears_everything() {
        let mut c = open();
        c.draft = "secret".into();
        let request = Request::Send("nonce".into());
        let first = c.begin(request.clone(), oneshot::channel().1);
        c.lost(Instant::now());
        assert!(matches!(c.state, State::Retry { .. }));
        c.finish(reply(Some("nonce")), Instant::now());
        assert_eq!(c.draft, "secret");
        assert!(
            c.begin(Request::Send("other".into()), oneshot::channel().1)
                .is_none()
        );
        assert_eq!(first, c.begin(request, oneshot::channel().1));
        c.finish(Err(GroupError::Forbidden), Instant::now());
        assert!(matches!(c.state, State::Denied(GroupError::Forbidden)));
        assert!(c.draft.is_empty());
        assert!(c.begin(Request::Read(None), oneshot::channel().1).is_none());
    }

    #[test]
    fn wrong_ack_or_channel_never_displays_private_body() {
        for wrong in [true, false] {
            let mut c = open();
            c.draft = "private".into();
            c.begin(Request::Send("n".into()), oneshot::channel().1)
                .unwrap();
            if wrong {
                c.channel = "other".into();
            }
            c.finish(
                reply(Some(if wrong { "n" } else { "wrong" })),
                Instant::now(),
            );
            assert!(matches!(c.state, State::Denied(GroupError::Invalid)));
            assert!(c.draft.is_empty());
        }
    }

    #[test]
    fn access_loss_and_selection_retire_pending_responses() {
        let mut c = open();
        c.lost(Instant::now());
        assert!(matches!(c.state, State::Retry { .. }));
        let (tx, rx) = oneshot::channel();
        c.begin(Request::Read(None), rx).unwrap();
        let mut chat = Chat::Open(c);
        chat.toggle("group", "other");
        assert!(tx.send(reply(None)).is_err());
        assert!(chat.selected("other"));
        chat.toggle("group", "other");
        assert!(matches!(chat, Chat::Closed));
        chat.toggle("group", "other");
        chat.reconcile(&[]);
        assert!(matches!(chat, Chat::Closed));
    }

    #[test]
    fn drafts_limit_utf8_bytes_and_forbid_control_codes() {
        assert!(valid(&"é".repeat(750)));
        assert!(!valid(&"é".repeat(751)));
        assert!(!valid(" \n\t"));
        assert!(!valid("text\0"));
        assert!(valid("hi\n\tfriend"));
    }
}
