//! Private text channels have their own authenticated worker, independent of
//! voice and the group management command queue.
use super::{Binding, Reply, explanation, group_config};
use clarity_client::presence::GroupSession;
use clarity_identity::Store;
use clarity_protocol::{
    ChannelKind, ChannelMessage, GroupCommand, GroupError, GroupReply, GroupSnapshot, Reaction,
    ReplyPreview, ReplyTarget,
};
use std::time::{Duration, Instant};
use tokio::sync::oneshot;
use uuid::Uuid;
#[path = "channel_files.rs"]
mod files;
#[path = "gif_picker.rs"]
mod gif_picker;
#[path = "message_change.rs"]
mod message_change;
use message_change::{Change, Target};

const REACTIONS: [(Reaction, &str); 5] = [
    (Reaction::Like, "Like"),
    (Reaction::Love, "Love"),
    (Reaction::Laugh, "Laugh"),
    (Reaction::Celebrate, "Celebrate"),
    (Reaction::Surprised, "Surprised"),
];
const REFRESH: Duration = Duration::from_secs(5);
const HISTORY_SCROLL: &str = "channel history";

#[cfg(all(test, windows))]
#[path = "linked_chat_test.rs"]
mod linked;

/// Closed opens one channel on selection. Close chat or a DM toggle closes it
/// explicitly. Focusing the same conversation keeps the draft.
/// Switching replaces the worker, draft and reply receiver. Disappearing
/// membership, channel or account also closes. A change to or from archive
/// access closes even if the IDs match. A newly visible block in this
/// group drops the page and receiver. Reopening requires a new selection.
/// No terminal states.
#[derive(Default)]
pub(super) enum Chat {
    #[default]
    Closed,
    Open(Box<Conversation>),
}

pub(super) struct Conversation {
    access: Access,
    group: String,
    channel: String,
    editor: Uuid,
    draft: String,
    reply: ReplyChoice,
    search_input: String,
    change: Change,
    gifs: gif_picker::Picker,
    files: files::Files,
    binding: Binding<GroupSession>,
    /// The last frame that showed the newest message in the focused window.
    /// A scrolled, covered or closed page stops renewing it.
    tail_seen: Option<u64>,
    state: State,
}

/// Immutable for one open conversation. Archives only permit history reads.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Access {
    Writable,
    Archive,
}

/// Plain or Replying to one revision. Select replaces the choice. Cancel,
/// acknowledgement and denial clear it. No terminal states. Only a visible
/// target can start a send. A pending or retrying send freezes the choice.
#[derive(Default)]
enum ReplyChoice {
    #[default]
    Plain,
    Replying(ReplyTarget),
}

impl ReplyChoice {
    fn select(&mut self, message: &ChannelMessage) {
        if let Some(revision) = message.revision {
            *self = Self::Replying(ReplyTarget {
                id: message.id.clone(),
                revision,
            });
        }
    }
    fn clear(&mut self) {
        *self = Self::Plain;
    }
    fn target(&self) -> Option<ReplyTarget> {
        match self {
            Self::Plain => None,
            Self::Replying(t) => Some(t.clone()),
        }
    }
    fn original<'a>(&self, page: &'a Page) -> Option<&'a ChannelMessage> {
        let Self::Replying(t) = self else { return None };
        page.messages
            .iter()
            .find(|m| m.id == t.id && m.revision == Some(t.revision))
    }
    fn valid_on(&self, page: &Page) -> bool {
        matches!(self, Self::Plain) || self.original(page).is_some()
    }
}

#[derive(Clone, PartialEq, Eq)]
enum Filter {
    All,
    Matching(String),
}

impl std::fmt::Debug for Filter {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::All => "All",
            Self::Matching(_) => "Matching",
        })
    }
}

/// Allowed lets a focused view of the tail mark itself read. A refused or
/// interrupted marker waits in Paused, so it cannot loop. The next page
/// starts over. The Mark read button works in both.
#[derive(Default)]
enum AutoMark {
    #[default]
    Allowed,
    Paused,
}

struct Page {
    auto_mark: AutoMark,
    position: Position,
    filter: Filter,
    messages: Vec<ChannelMessage>,
    // Number of rows covered by the most recent tail response.
    tail_len: usize,
    has_older: bool,
    before: Option<String>,
}

/// Navigation and post acknowledgements start a fresh scroll area.
/// Rendering consumes Reset or Prepend once into Preserve. Prepend measures
/// the inserted rows to anchor the old first message. Preserve leaves egui
/// in control. Dropping the page retires any pending scroll effect.
#[derive(Default)]
enum Position {
    Reset,
    Prepend(usize),
    #[default]
    Preserve,
}

impl Page {
    fn older(&self) -> Option<Request> {
        self.has_older.then_some(())?;
        Some(self.fetch(Some(self.messages.first()?.id.clone())))
    }

    fn reaction_cursor(&self, id: &str) -> Option<String> {
        let prefix = self.messages.len().saturating_sub(self.tail_len);
        if let Some(i) = self.messages[..prefix].iter().position(|m| m.id == id) {
            return Some(self.messages[i + 1].id.clone());
        }
        self.before.clone()
    }

    fn merge(&mut self, mut old: Page, request: &Request) {
        if old.filter != self.filter {
            return;
        }
        if matches!(
            request,
            Request::Read(Some(_)) | Request::Search(_, Some(_))
        ) && old.older().as_ref() == Some(request)
        {
            let ids: std::collections::HashSet<_> = old.messages.iter().map(|m| &m.id).collect();
            self.messages.retain(|m| !ids.contains(&m.id));
            self.has_older &= !self.messages.is_empty();
            self.position = Position::Prepend(self.messages.len());
            self.before = old.before;
            self.tail_len = old.tail_len;
            self.messages.append(&mut old.messages);
            return;
        }
        if let Request::React(id, ..) = request
            && old.reaction_cursor(id) != old.before
        {
            // The server returned the slice ending at the reacted message.
            if let Some(updated) = self.messages.pop().filter(|m| m.id == *id)
                && let Some(row) = old.messages.iter_mut().find(|m| m.id == *id)
            {
                *row = updated;
            }
            old.position = Position::Preserve;
            *self = old;
            return;
        }
        if matches!(
            request,
            Request::Refresh | Request::Mark(_) | Request::React(..)
        ) && self.has_older
            && let Some(first) = self.messages.first()
            && let Some(index) = old.messages.iter().position(|m| m.id == first.id)
        {
            old.messages.truncate(index);
            if matches!(request, Request::Mark(_)) {
                for m in &mut old.messages {
                    m.unread = Some(false);
                }
            }
            old.messages.append(&mut self.messages);
            self.messages = old.messages;
            self.has_older = old.has_older;
        }
    }

    fn fetch(&self, before: Option<String>) -> Request {
        match &self.filter {
            Filter::All => Request::Read(before),
            Filter::Matching(term) => Request::Search(term.clone(), before),
        }
    }

    fn first_unread(&self) -> Option<usize> {
        self.messages.iter().position(|m| m.unread == Some(true))
    }

    fn mark(&self, include_older: bool) -> Option<Request> {
        if !matches!(self.filter, Filter::All) || self.before.is_some() {
            return None;
        }
        if !(include_older && self.has_older) {
            self.first_unread()?;
        }
        Some(Request::Mark(self.messages.last()?.id.clone()))
    }
}

pub(super) fn channel_label(name: &str, unread: Option<u32>, mentions: Option<u32>) -> String {
    conversation_label(&format!("# {name}"), unread, mentions)
}

pub(super) fn conversation_label(name: &str, unread: Option<u32>, mentions: Option<u32>) -> String {
    let label = match unread {
        None | Some(0) => name.to_owned(),
        Some(100..) => format!("{name}  ·  99+ unread"),
        Some(count) => format!("{name}  ·  {count} unread"),
    };
    match mentions {
        None | Some(0) => label,
        Some(1) => format!("{label}  ·  1 mention"),
        Some(100..) => format!("{label}  ·  99+ mentions"),
        Some(count) => format!("{label}  ·  {count} mentions"),
    }
}

enum RefreshHint {
    None,
    Unread(u32),
    Manual,
}

impl RefreshHint {
    fn needs_read(&self, page: &Page) -> bool {
        page.before.is_none()
            && matches!(page.filter, Filter::All)
            && match self {
                Self::None => false,
                Self::Manual => true,
                Self::Unread(count) => {
                    page.messages
                        .iter()
                        .filter(|m| m.unread == Some(true))
                        .count()
                        != *count as usize
                }
            }
    }
}

/// Initial requests the latest page. Ready accepts scroll-back, search, send or
/// timed refresh of the displayed page. Only Ready on the latest page can
/// mark through its last ID. Auto-mark requires an unread post on that
/// page and a focused view of the final post's lower edge, including
/// attachments, expanded previews and reactions. An explicit mark can
/// cover unread posts on earlier pages. Pending owns a unique receiver.
/// Only a matching channel and ack enter Ready. A timed refresh the server
/// refuses for now returns to Ready with its page and any open edit, and the
/// timer tries again. So does a refused read marker, even for a message
/// deleted meanwhile. Automatic marking waits for that refresh. Other
/// transient failures and a lost socket clear history and enter Retry,
/// preserving an unconfirmed post's nonce and exact draft. Edits and confirmed deletes require the current revision.
/// A mutation success returns to latest without touching the draft.
/// Retry after an interrupted or malformed mark reads fresh history instead, and after a failed
/// edit or delete the page it was made from, where an open edit resumes.
/// So does a rejected reply, reaction or page cursor whose message changed
/// or was deleted, keeping the draft. The reply choice stays pinned to the
/// old revision until the user cancels or reselects. A latest read or new
/// search that finds nothing means the channel itself is gone.
/// Only explicit retry resends. Denial or malformed replies
/// enter terminal Denied, scrubbing the draft. Reopen to start over.
/// Reactions require a visible revision. Success refreshes the same page
/// without resetting the composer. Failure retries history, never a write.
/// Searches keep their filter on refresh and older pages and never mark read.
/// Scrolling near the top prepends a matching page and keeps the tail live.
/// Refresh replaces its overlapping suffix without repositioning. Explicit
/// navigation and successful sends reposition only after a matching reply.
/// A changed roster count brings the next latest-page read forward. Pending
/// coalesces the count until the reply and schedules at most one follow-up
/// if that reply still disagrees, including a linked read to zero.
/// A confirmed manual refresh takes precedence over counts until the
/// current reply settles. Only unfiltered latest history is refreshed.
/// No hint replays a mutation.
/// Archives allow only latest, search and older reads. All failures there are
/// terminal and the view has no automatic refresh or retry.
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
        hint: RefreshHint,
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
    Refresh,
    Apply(Target),
    React(String, u32, Reaction),
    Read(Option<String>),
    Search(String, Option<String>),
    Mark(String),
    Send(String),
}

const EMOJI: [&str; 5] = ["👍", "❤", "😂", "🎉", "😮"];

fn insert_at(draft: &mut String, range: std::ops::Range<usize>, text: &str) -> usize {
    let start = range.start.min(draft.chars().count());
    let end = range.end.min(draft.chars().count());
    let byte = |n| draft.char_indices().nth(n).map_or(draft.len(), |(i, _)| i);
    draft.replace_range(byte(start)..byte(end), text);
    start + text.chars().count()
}

fn insert(composer: &egui::Response, draft: &mut String, text: &str) {
    let mut state = egui::TextEdit::load_state(&composer.ctx, composer.id).unwrap_or_default();
    let end = draft.chars().count();
    let range = state.cursor.char_range().map_or(end..end, |r| {
        let range = r.as_sorted_char_range();
        range.start.0..range.end.0
    });
    let pos = insert_at(draft, range, text);
    state
        .cursor
        .set_char_range(Some(egui::text::CCursorRange::one(
            egui::text::CCursor::new(pos),
        )));
    state.store(&composer.ctx, composer.id);
    composer.request_focus();
}

fn message_actions(
    ui: &mut egui::Ui,
    rect: egui::Rect,
    message: &ChannelMessage,
    enabled: bool,
    reply: &mut ReplyChoice,
    focus: &mut bool,
) -> Option<Request> {
    let rev = message.revision?;
    let id = ui.make_persistent_id(("message-actions", &message.id, rev));
    let popup = id.with("picker");
    if !ui.rect_contains_pointer(rect) && !egui::Popup::is_id_open(ui.ctx(), popup) {
        return None;
    }
    let mut selection = None;
    let key = egui::Id::new("quick-reactions");
    let mut quick = ui
        .data(|d| d.get_temp::<[bool; 5]>(key))
        .unwrap_or([true, true, true, false, false]);
    let pal = crate::theme::Palette::clarity();
    let mut bar = ui.new_child(
        egui::UiBuilder::new()
            .id_salt(id)
            .max_rect(egui::Rect::from_min_size(
                rect.min,
                egui::vec2(rect.width(), 30.),
            ))
            .layout(egui::Layout::right_to_left(egui::Align::Center)),
    );
    if !enabled {
        bar.disable();
    }
    bar.spacing_mut().item_spacing.x = 3.;
    egui::Frame::NONE
        .fill(pal.raised)
        .corner_radius(8)
        .inner_margin(3)
        .show(&mut bar, |ui| {
            if ui.button("Reply").clicked() {
                reply.select(message);
                *focus = true;
            }
            if let Some(counts) = &message.reactions {
                let more = ui
                    .button("☺ +")
                    .on_hover_text("All reactions and quick picks");
                egui::Popup::menu(&more)
                    .id(popup)
                    .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
                    .show(|ui| {
                        ui.vertical(|ui| {
                            ui.strong("Reactions");
                            ui.horizontal(|ui| {
                                for (i, (reaction, label)) in REACTIONS.iter().enumerate() {
                                    let mine =
                                        counts.iter().any(|r| r.mine && r.reaction == *reaction);
                                    if ui
                                        .selectable_label(
                                            mine,
                                            egui::RichText::new(EMOJI[i]).size(19.),
                                        )
                                        .on_hover_text(if mine {
                                            format!("Remove {label}")
                                        } else {
                                            label.to_string()
                                        })
                                        .clicked()
                                    {
                                        selection = Some(*reaction);
                                        ui.close();
                                    }
                                }
                            });
                            ui.separator();
                            ui.strong("Show on hover");
                            for (i, (_, label)) in REACTIONS.iter().enumerate() {
                                if ui.checkbox(&mut quick[i], *label).changed() {
                                    ui.data_mut(|d| d.insert_temp(key, quick));
                                }
                            }
                        });
                    });
                for (i, (reaction, label)) in REACTIONS.iter().enumerate().rev() {
                    if quick[i]
                        && ui
                            .button(egui::RichText::new(EMOJI[i]).size(17.))
                            .on_hover_text(*label)
                            .clicked()
                    {
                        selection = Some(*reaction);
                    }
                }
            }
        });
    selection.map(|r| Request::React(message.id.clone(), rev, r))
}

pub(super) const MAX_MESSAGE_BYTES: usize = 3072;

fn valid(body: &str) -> bool {
    !body.trim().is_empty()
        && body.len() <= MAX_MESSAGE_BYTES
        && !body
            .chars()
            .any(|ch| ch.is_control() && !matches!(ch, '\n' | '\t'))
}

impl Chat {
    pub(super) fn seed_preview(&mut self) {
        self.focus("demo", "general");
        let Self::Open(chat) = self else { return };
        let messages: Vec<_> = [
            ("Mara", "Anyone around for a game tonight?"),
            ("Dan", "I'm in. Want to start around eight?"),
            ("Mara", "Sounds good! I'll be in Lounge a little early."),
            ("Dan", "Great, I'll bring the playlist."),
        ]
        .into_iter()
        .enumerate()
        .map(|(i, (name, body))| ChannelMessage {
            id: i.to_string(),
            author: name.into(),
            body: body.into(),
            sent_at: 1798052400 + i as u64 * 60,
            unread: Some(false),
            revision: Some(0),
            mentioned: Some(false),
            attachment: None,
            reactions: Some(vec![]),
            reply: None,
        })
        .collect();
        chat.state = State::Ready {
            due: Instant::now() + REFRESH,
            page: Page {
                auto_mark: AutoMark::Paused,
                position: Position::Reset,
                filter: Filter::All,
                tail_len: messages.len(),
                messages,
                has_older: false,
                before: None,
            },
        };
    }

    pub(super) fn selected(&self, channel: &str) -> bool {
        matches!(self, Self::Open(chat) if chat.channel == channel)
    }

    /// The conversation whose newest message was on screen in the previous
    /// frame, or already in this one.
    pub(super) fn reading(&self, frame: u64) -> Option<(&str, &str)> {
        match self {
            Self::Open(chat) if chat.tail_seen.is_some_and(|seen| seen + 1 >= frame) => {
                Some((&chat.group, &chat.channel))
            }
            _ => None,
        }
    }

    pub(super) fn toggle(&mut self, group: &str, channel: &str) {
        self.select(group, channel, Access::Writable);
    }

    pub(super) fn focus(&mut self, group: &str, channel: &str) {
        if !self.selected(channel) {
            self.toggle(group, channel);
        }
    }

    pub(super) fn toggle_archive(&mut self, group: &str, channel: &str) {
        self.select(group, channel, Access::Archive);
    }

    fn select(&mut self, group: &str, channel: &str, access: Access) {
        *self = if self.selected(channel) {
            Self::Closed
        } else {
            Self::Open(Box::new(Conversation {
                access,
                group: group.into(),
                channel: channel.into(),
                editor: Uuid::new_v4(),
                draft: String::new(),
                reply: ReplyChoice::Plain,
                search_input: String::new(),
                change: Change::Idle,
                gifs: Default::default(),
                files: files::Files::default(),
                binding: Binding::Detached,
                tail_seen: None,
                state: State::Initial,
            }))
        };
    }

    pub(super) fn roster_changed(
        &mut self,
        old: &[GroupSnapshot],
        new: &[GroupSnapshot],
        now: Instant,
    ) {
        self.reconcile(new);
        let Self::Open(chat) = self else { return };
        let Some(group) = new.iter().find(|g| g.id == chat.group) else {
            return;
        };
        let previous_group = old.iter().find(|g| g.id == chat.group);
        if group.members.iter().any(|member| {
            member.blocked
                && !previous_group.is_some_and(|prior| {
                    prior
                        .members
                        .iter()
                        .any(|m| m.blocked && m.code == member.code)
                })
        }) {
            *self = Self::Closed;
            return;
        }
        let unread = |group: &GroupSnapshot| {
            group
                .channels
                .iter()
                .find(|c| c.id == chat.channel && c.kind == ChannelKind::Text)
                .and_then(|c| c.unread)
                .unwrap_or_default()
        };
        let count = unread(group);
        let previous = previous_group.map_or(0, unread);
        if count != previous {
            self.hint(RefreshHint::Unread(count), now);
        }
    }

    pub(super) fn refresh_latest(&mut self, now: Instant) {
        self.hint(RefreshHint::Manual, now);
    }

    fn hint(&mut self, next: RefreshHint, now: Instant) {
        let Self::Open(chat) = self else { return };
        if chat.access != Access::Writable {
            return;
        }
        match &mut chat.state {
            State::Ready { page, due } if next.needs_read(page) => {
                *due = now;
            }
            State::Pending { hint, .. } if !matches!(hint, RefreshHint::Manual) => {
                *hint = next;
            }
            _ => {}
        }
    }

    pub(super) fn reconcile(&mut self, groups: &[GroupSnapshot]) {
        if let Self::Open(chat) = self
            && !groups.iter().any(|g| {
                g.id == chat.group
                    && match chat.access {
                        Access::Writable => {
                            g.direct.is_none() || super::direct::channel(g).is_some()
                        }
                        Access::Archive => super::direct::archive(g).is_some(),
                    }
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
        source: (&GroupSnapshot, &clarity_protocol::GroupChannel),
    ) {
        let Self::Open(chat) = self else { return };
        let now = Instant::now();
        // Read this before the reply. A worker can answer and then close,
        // and its answer must not be mistaken for a lost one.
        let closed = matches!(&chat.binding, Binding::Attached(worker) if worker.is_closed());
        chat.take_reply(now);
        if closed {
            chat.binding = Binding::Detached;
            chat.lost(now);
        }
        chat.files.poll(&chat.state);
        let mut transfer = None;
        let action = ui
            .push_id(chat.editor, |ui| {
                chat.panel(ui, &store.contacts, code, now, source, &mut transfer)
            })
            .inner;
        chat.gifs.drive(ui.ctx(), runtime);
        if let Some(job) = transfer {
            let client = group_config(store).map(|config| clarity_client::presence::FileClient {
                config,
                primary,
                group_id: chat.group.clone(),
                channel_id: chat.channel.clone(),
            });
            chat.files
                .launch(job, chat.access, ui.ctx().clone(), runtime, client);
        }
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
    fn auto_mark(&self, focused: bool, bottom_visible: bool) -> Option<Request> {
        match &self.state {
            State::Ready { page, .. }
                if self.access == Access::Writable
                    && matches!(page.auto_mark, AutoMark::Allowed)
                    && focused
                    && bottom_visible
                    && self.change.idle() =>
            {
                page.mark(false)
            }
            _ => None,
        }
    }

    fn begin(&mut self, request: Request, rx: oneshot::Receiver<Reply>) -> Option<GroupCommand> {
        if self.access == Access::Archive
            && !matches!(request, Request::Read(_) | Request::Search(..))
        {
            return None;
        }
        match &self.state {
            State::Initial if request == Request::Read(None) => {}
            State::Ready { .. } => {}
            State::Retry { request: saved, .. } if saved == &request => {}
            _ => return None,
        }
        // Send the same wire query as navigation, but keep Refresh in
        // Pending so the matching reply preserves the reader's position.
        let refresh;
        let query = if request == Request::Refresh {
            let State::Ready { page, .. } = &self.state else {
                return None;
            };
            refresh = page.fetch(page.before.clone());
            &refresh
        } else {
            &request
        };
        let group_id = self.group.clone();
        let channel_id = self.channel.clone();
        let command = match query {
            Request::React(id, revision, reaction) if self.change.idle() => {
                let State::Ready { page, .. } = &self.state else {
                    return None;
                };
                let counts = page
                    .messages
                    .iter()
                    .find(|m| m.id == *id && m.revision == Some(*revision))?
                    .reactions
                    .as_ref()?;
                GroupCommand::SetReaction {
                    group_id,
                    channel_id,
                    message_id: id.clone(),
                    revision: *revision,
                    reaction: *reaction,
                    active: !counts
                        .iter()
                        .any(|item| item.mine && item.reaction == *reaction),
                    before: page.reaction_cursor(id),
                    query: match &page.filter {
                        Filter::All => None,
                        Filter::Matching(term) => Some(term.clone()),
                    },
                }
            }
            Request::Apply(target) => {
                let State::Ready { page, .. } = &self.state else {
                    return None;
                };
                self.change
                    .submit(target, &group_id, &channel_id, &page.messages)?
            }
            Request::Mark(through) if matches!(&self.state, State::Ready { page,.. } if page.mark(true).as_ref() == Some(&request)) => {
                GroupCommand::MarkRead {
                    group_id,
                    channel_id,
                    through: through.clone(),
                }
            }
            Request::Search(query, before)
                if !query.trim().is_empty()
                    && query.chars().count() <= 128
                    && !query.chars().any(char::is_control) =>
            {
                GroupCommand::SearchMessages {
                    group_id,
                    channel_id,
                    query: query.clone(),
                    before: before.clone(),
                }
            }
            Request::Read(before) => GroupCommand::History {
                group_id,
                channel_id,
                before: before.clone(),
            },
            Request::Send(nonce) if self.change.idle() && valid(&self.draft) => {
                if let State::Ready { page, .. } = &self.state
                    && !self.reply.valid_on(page)
                {
                    return None;
                }
                GroupCommand::PostMessage {
                    reply_to: self.reply.target(),
                    group_id,
                    channel_id,
                    body: self.draft.clone(),
                    nonce: nonce.clone(),
                }
            }
            _ => return None,
        };
        let previous = match std::mem::take(&mut self.state) {
            State::Ready { page, .. } => Some(page),
            _ => None,
        };
        self.state = State::Pending {
            request,
            previous,
            hint: RefreshHint::None,
            rx,
        };
        Some(command)
    }

    fn take_reply(&mut self, now: Instant) {
        if let State::Pending { rx, .. } = &mut self.state {
            match rx.try_recv() {
                Ok(reply) => self.finish(reply, now),
                Err(oneshot::error::TryRecvError::Closed) => {
                    self.finish(Err(GroupError::Unavailable), now)
                }
                Err(oneshot::error::TryRecvError::Empty) => {}
            }
        }
    }

    fn lost(&mut self, now: Instant) {
        if matches!(self.state, State::Pending { .. }) {
            self.finish(Err(GroupError::Unavailable), now);
        }
        if let State::Ready { page, .. } = &self.state {
            let request = page.fetch(page.before.clone());
            self.change.interrupted();
            self.state = if self.access == Access::Archive {
                State::Denied(GroupError::Unavailable)
            } else {
                State::Retry {
                    request,
                    error: GroupError::Unavailable,
                }
            };
        }
    }

    fn finish(&mut self, reply: Reply, now: Instant) {
        if !matches!(self.state, State::Pending { .. }) {
            return;
        }
        let State::Pending {
            request,
            previous,
            hint,
            ..
        } = std::mem::take(&mut self.state)
        else {
            unreachable!()
        };
        let (before, expected) = match &request {
            Request::Read(before) | Request::Search(_, before) => (before.clone(), None),
            Request::Refresh | Request::React(..) => {
                (previous.as_ref().and_then(|page| page.before.clone()), None)
            }
            Request::Mark(_) | Request::Apply(_) => (None, None),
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
                    self.reply.clear();
                    self.search_input.clear();
                }
                let mut page = Page {
                    auto_mark: AutoMark::default(),
                    position: match request {
                        Request::Refresh | Request::React(..) | Request::Mark(_) => {
                            Position::Preserve
                        }
                        Request::Apply(_)
                            if previous.as_ref().is_some_and(|p| {
                                p.before.is_none()
                                    && p.messages.len() == p.tail_len
                                    && matches!(p.filter, Filter::All)
                            }) =>
                        {
                            Position::Preserve
                        }
                        _ => Position::Reset,
                    },
                    filter: match &request {
                        Request::Refresh | Request::React(..) => previous
                            .as_ref()
                            .expect("refresh requires a page")
                            .filter
                            .clone(),
                        Request::Search(term, _) => Filter::Matching(term.clone()),
                        _ => Filter::All,
                    },
                    tail_len: messages.len(),
                    messages,
                    has_older,
                    before,
                };
                if let Some(previous) = previous {
                    page.merge(previous, &request);
                }
                self.change.saved();
                self.change.reconcile(&page.messages);
                // A malformed mark reply must not drive an automatic write loop.
                if matches!(request, Request::Mark(_))
                    && page.mark(false).as_ref() == Some(&request)
                {
                    self.state = State::Retry {
                        request: Request::Read(None),
                        error: GroupError::Conflict,
                    };
                    return;
                }
                State::Ready {
                    due: if hint.needs_read(&page) {
                        now
                    } else {
                        now + REFRESH
                    },
                    page,
                }
            }
            // Often sent without the user asking, so it must not take the
            // history away. Its message may just have been deleted.
            Err(
                GroupError::Unavailable
                | GroupError::RateLimited
                | GroupError::Conflict
                | GroupError::NotFound,
            ) if matches!(request, Request::Mark(_)) && previous.is_some() => State::Ready {
                page: Page {
                    auto_mark: AutoMark::Paused,
                    ..previous.expect("checked above")
                },
                due: now + REFRESH,
            },
            Err(error @ (GroupError::Conflict | GroupError::NotFound))
                if self.access == Access::Writable
                    && (before.is_some()
                        || !matches!(
                            request,
                            Request::Refresh | Request::Read(_) | Request::Search(..)
                        )) =>
            {
                self.change.interrupted();
                State::Retry {
                    request: Request::Read(None),
                    error,
                }
            }
            Err(GroupError::Unavailable | GroupError::RateLimited)
                if self.access == Access::Writable && matches!(request, Request::Refresh) =>
            {
                State::Ready {
                    page: previous.expect("refresh requires a page"),
                    due: now + REFRESH,
                }
            }
            Err(error @ (GroupError::Unavailable | GroupError::RateLimited))
                if self.access == Access::Writable =>
            {
                self.change.interrupted();
                let request = match request {
                    // Reload the page being edited, so the edit can reopen.
                    Request::Apply(_) => {
                        previous.map_or(Request::Read(None), |page| page.fetch(page.before.clone()))
                    }
                    Request::React(..) => Request::Read(None),
                    // Retry has discarded the anchor and its newer rows.
                    Request::Read(Some(_)) | Request::Search(_, Some(_))
                        if previous
                            .as_ref()
                            .is_some_and(|p| p.older().as_ref() == Some(&request)) =>
                    {
                        previous.unwrap().fetch(None)
                    }
                    other => other,
                };
                State::Retry { request, error }
            }
            other => {
                self.change.cancel();
                self.draft.clear();
                self.reply.clear();
                self.search_input.clear();
                State::Denied(other.err().unwrap_or(GroupError::Invalid))
            }
        };
    }

    fn panel(
        &mut self,
        ui: &mut egui::Ui,
        contacts: &clarity_identity::Contacts,
        code: &str,
        now: Instant,
        (group, channel): (&GroupSnapshot, &clarity_protocol::GroupChannel),
        transfer: &mut Option<files::Job>,
    ) -> Option<Request> {
        let position = match &mut self.state {
            State::Ready { page, .. } => std::mem::take(&mut page.position),
            _ => Position::Preserve,
        };
        if matches!(position, Position::Reset) {
            egui::scroll_area::State::default().store(
                ui.ctx(),
                ui.make_persistent_id(egui::IdSalt::new(HISTORY_SCROLL)),
            );
        }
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
                if matches!(error, GroupError::Conflict | GroupError::NotFound) {
                    ui.label("The message changed or is no longer available. Reload history before trying again.");
                } else {
                    ui.label(explanation(*error));
                }
                let label = match request {
                    Request::Send(_) => {
                        ui.label("Delivery unconfirmed. Retry reuses the send ID. If the send ID has expired, retry may post a new message.");
                        ui.label(&self.draft);
                        "Retry send"
                    }
                    Request::Refresh
                    | Request::Read(_)
                    | Request::Search(..)
                    | Request::Mark(_)
                    | Request::React(..)
                    | Request::Apply(_) => "Retry history",
                };
                return ui.button(label).clicked().then(|| request.clone());
            }
        };
        let mut action = None;
        let mut focus_composer = false;
        let writable = self.access == Access::Writable;
        self.change.notice(ui);
        let navigate = idle && self.change.idle();
        // Only a send clears the text fields. Disabling one during a
        // background read would take its focus and lose what is typed next.
        let can_type = !matches!(
            self.state,
            State::Pending {
                request: Request::Send(_),
                ..
            }
        );
        ui.horizontal_wrapped(|ui| {
            let field = ui.add_enabled(
                can_type && self.change.idle(),
                egui::TextEdit::singleline(&mut self.search_input)
                    .margin(egui::Margin::symmetric(10, 6))
                    .hint_text("Search messages")
                    .char_limit(128)
                    .desired_width(160.0),
            );
            let query = self.search_input.trim();
            let enabled = navigate && !query.is_empty() && !query.chars().any(char::is_control);
            if ui
                .add_enabled(enabled, egui::Button::new("Search"))
                .clicked()
                || (enabled && field.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)))
            {
                action = Some(Request::Search(query.to_owned(), None));
            }
            if let Filter::Matching(term) = &page.filter {
                ui.label(format!("Results for {term}"));
                if ui
                    .add_enabled(navigate, egui::Button::new("Clear search"))
                    .clicked()
                {
                    self.search_input.clear();
                    action = Some(Request::Read(None));
                }
            }
        });
        ui.horizontal_wrapped(|ui| {
            if writable
                && let Some(mark) = page.mark(channel.unread.unwrap_or_default() > 0)
                && ui
                    .add_enabled(navigate, egui::Button::new("Mark read"))
                    .clicked()
            {
                action = Some(mark);
            }
            ui.small(if writable {
                "Saved on this server. Members can read retained history."
            } else {
                "Only you retain access. A new DM requires a fresh request."
            });
        });
        let mut last_visible = false;
        let mut inserted_height = 0.0;
        let upward = ui.input(|i| i.smooth_scroll_delta().y > 0.0);
        let mut scroll = egui::ScrollArea::vertical()
            .id_salt(HISTORY_SCROLL)
            .max_height(if group.direct.is_some() {
                260.0
            } else {
                (ui.clip_rect().height() - 350.0).max(160.0)
            })
            .auto_shrink([false, group.direct.is_some()])
            .stick_to_bottom(page.before.is_none() && !matches!(position, Position::Prepend(_)))
            .show(ui, |ui| {
                let top = ui.cursor().top();
                if page.messages.is_empty() {
                    ui.label("No messages here yet.");
                }
                let first_unread = page.first_unread();
                for (i, message) in page.messages.iter().enumerate() {
                    if matches!(position, Position::Prepend(n) if i == n) {
                        inserted_height = ui.cursor().top() - top;
                    }
                    if writable && Some(i) == first_unread {
                        ui.separator();
                        ui.strong("Unread messages");
                    }
                    let start = ui.cursor().min;
                    let author = if message.author == code {
                        "You"
                    } else {
                        contacts.name_of(&message.author).unwrap_or(&message.author)
                    };
                    ui.horizontal_wrapped(|ui| {
                        let pal = crate::theme::Palette::clarity();
                        crate::ui::avatar(
                            ui,
                            26.0,
                            &crate::ui::initials(author),
                            pal.accent_wash,
                            pal.accent,
                        );
                        ui.label(
                            egui::RichText::new(author)
                                .strong()
                                .size(15.0)
                                .color(pal.text_bright),
                        );
                        if writable && message.mentioned == Some(true) {
                            ui.strong("Mentioned you");
                        }
                        if message.revision.is_some_and(|revision| revision > 0) {
                            ui.small("edited");
                        }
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
                    if let Some(reply) = &message.reply {
                        match reply {
                            ReplyPreview::Visible { author, excerpt } => {
                                ui.small(format!("In reply to {author}: {excerpt}"))
                            }
                            ReplyPreview::Unavailable => ui.small("Original message unavailable"),
                        };
                    }
                    if message.body.split_whitespace().any(gif_picker::gif_url) {
                        ui.horizontal_wrapped(|ui| {
                            for part in message.body.split_inclusive(char::is_whitespace) {
                                if gif_picker::gif_url(part.trim()) {
                                    ui.hyperlink_to("Open GIF", part.trim());
                                } else {
                                    ui.label(part);
                                }
                            }
                        });
                    } else {
                        ui.add(
                            egui::Label::new(egui::RichText::new(&message.body).size(15.0)).wrap(),
                        );
                    }
                    if let Some(counts) = &message.reactions
                        && !counts.is_empty()
                    {
                        ui.horizontal_wrapped(|ui| {
                            for (i, (reaction, label)) in REACTIONS.iter().enumerate() {
                                if let Some(item) = counts.iter().find(|r| r.reaction == *reaction)
                                {
                                    ui.label(format!(
                                        "{} {}{}",
                                        EMOJI[i],
                                        item.count,
                                        if item.mine { " · you" } else { "" }
                                    ))
                                    .on_hover_text(*label);
                                }
                            }
                        });
                    }
                    let rect = egui::Rect::from_min_max(
                        start,
                        egui::pos2(ui.max_rect().right(), ui.cursor().top()),
                    );
                    if writable
                        && let Some(request) = message_actions(
                            ui,
                            rect,
                            message,
                            navigate,
                            &mut self.reply,
                            &mut focus_composer,
                        )
                    {
                        action = Some(request);
                    }
                    if writable
                        && let Some(request) = ui
                            .push_id((&message.id, message.revision), |ui| {
                                self.change.row(ui, message, code, idle)
                            })
                            .inner
                    {
                        action = Some(request);
                    }
                    if let Some(job) = self.files.row(ui, message) {
                        *transfer = Some(job);
                    }
                    if i + 1 == page.messages.len() {
                        // The inner list can be at its end while the outer
                        // panel clips the file or reactions below the caption.
                        last_visible = ui.is_visible()
                            && ui.clip_rect().contains(ui.min_rect().center_bottom());
                    }
                    ui.add_space(6.0);
                }
            });
        if inserted_height > 0.0 {
            scroll.state.offset.y += inserted_height;
            scroll.state.store(ui.ctx(), scroll.id);
            ui.ctx()
                .request_discard("anchor conversation after loading earlier messages");
        }
        let at_bottom =
            scroll.state.offset.y + scroll.inner_rect.height() + 1.0 >= scroll.content_size.y;
        if navigate
            && action.is_none()
            && matches!(position, Position::Preserve)
            && scroll.state.offset.y <= 48.0
            && (!at_bottom || (upward && ui.rect_contains_pointer(scroll.inner_rect)))
        {
            action = page.older();
        }
        if let Some(job) = self.files.controls(ui) {
            *transfer = Some(job);
        }
        if !writable {
            return action;
        }
        if matches!(self.reply, ReplyChoice::Replying(_)) {
            ui.horizontal_wrapped(|ui| {
                if let Some(original) = self.reply.original(page) {
                    ui.label(format!(
                        "Replying to {}: {}",
                        original.author,
                        original.body.chars().take(120).collect::<String>()
                    ));
                } else {
                    ui.label("Original message unavailable");
                }
                if ui
                    .add_enabled(idle, egui::Button::new("Cancel reply"))
                    .clicked()
                {
                    self.reply.clear();
                }
            });
        }
        let id = ui.make_persistent_id("channel-composer");
        let pal = crate::theme::Palette::clarity();
        let hint = group.direct.as_ref().map_or_else(
            || format!("Message #{}", channel.name),
            |dm| {
                format!(
                    "Message @{}",
                    contacts.name_of(&dm.peer).unwrap_or(&dm.peer)
                )
            },
        );
        let composer = egui::Frame::NONE
            .fill(pal.raised)
            .corner_radius(10)
            .inner_margin(egui::Margin::symmetric(10, 8))
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.spacing_mut().button_padding = egui::vec2(5., 4.);
                    ui.spacing_mut().item_spacing.x = 6.;
                    ui.style_mut().visuals.widgets.inactive.bg_stroke = egui::Stroke::NONE;
                    ui.style_mut().visuals.widgets.inactive.weak_bg_fill =
                        egui::Color32::TRANSPARENT;
                    if let Some(job) = self.files.attach(ui) {
                        *transfer = Some(job);
                    }
                    let width = (ui.available_width() - 86.).max(60.);
                    let composer = ui.add_enabled(
                        can_type,
                        egui::TextEdit::multiline(&mut self.draft)
                            .id(id)
                            .return_key(egui::KeyboardShortcut::new(
                                egui::Modifiers::SHIFT,
                                egui::Key::Enter,
                            ))
                            .frame(egui::Frame::NONE)
                            .margin(egui::Margin::symmetric(4, 7))
                            .hint_text(hint)
                            .desired_width(width)
                            .desired_rows(1),
                    );
                    ui.add_enabled_ui(can_type, |ui| {
                        let gif = ui.button(egui::RichText::new("GIF").strong());
                        egui::Popup::menu(&gif)
                            .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
                            .show(|ui| {
                                if let Some(url) = self.gifs.show(ui) {
                                    let link = if self.draft.is_empty() {
                                        url
                                    } else {
                                        format!(" {url} ")
                                    };
                                    insert(&composer, &mut self.draft, &link);
                                }
                            });
                        ui.menu_button(egui::RichText::new("☺").size(22.), |ui| {
                            for row in [
                                "😀😃😄😁😂😊",
                                "😎😍😜😮😢😡",
                                "👍👎👏🙏👌💪",
                                "❤🎉🔥✨⭐🚀",
                            ] {
                                ui.horizontal(|ui| {
                                    for ch in row.chars() {
                                        if ui.button(egui::RichText::new(ch).size(19.)).clicked() {
                                            insert(&composer, &mut self.draft, &ch.to_string());
                                            ui.close();
                                        }
                                    }
                                });
                            }
                        })
                        .response
                        .on_hover_text("Insert emoji");
                    });
                    composer
                })
                .inner
            })
            .inner;
        if focus_composer {
            composer.request_focus();
        }
        ui.horizontal_wrapped(|ui| {
            if can_type && channel.notification_mode.is_some() {
                super::channel_notifications::picker(
                    ui,
                    group,
                    code,
                    contacts,
                    &mut self.draft,
                    &composer,
                );
            }
            let sendable = idle && self.change.idle() && valid(&self.draft) && self.reply.valid_on(page);
            let enter = !composer.gained_focus() && composer.has_focus() && composer.enabled() && ui.input(|i| i.events.iter().any(|event| matches!(event,
                egui::Event::Key {key:egui::Key::Enter, pressed:true, repeat:false, modifiers, ..} if modifiers.is_none()
            )));
            if ui.add_enabled(sendable, egui::Button::new("Send").min_size(egui::vec2(78.0,32.0))).clicked()
                || (sendable && enter)
            {
                action = Some(Request::Send(Uuid::new_v4().to_string()));
            }
            ui.small("Enter to send · Shift+Enter for a new line");
            if self.draft.len() > MAX_MESSAGE_BYTES {
                ui.small("Message too long. Shorten it before sending.");
            }
        });
        // A dialog's backdrop is a layer above this one.
        let covered = ui
            .ctx()
            .layer_id_at(scroll.inner_rect.center())
            .is_some_and(|top| top.order > ui.layer_id().order);
        let focused = ui.is_enabled()
            && !covered
            && !ui.ctx().will_discard()
            && ui.input(|i| {
                i.raw.focused
                    && i.viewport().focused != Some(false)
                    && i.viewport().visible() != Some(false)
                    && !i.events.contains(&egui::Event::WindowFocused(false))
            });
        let tail_visible = last_visible && at_bottom;
        if focused && tail_visible && page.before.is_none() && matches!(page.filter, Filter::All) {
            self.tail_seen = Some(ui.ctx().cumulative_frame_nr());
        }
        if action.is_none()
            && let State::Ready { due, .. } = self.state
        {
            if let Some(mark) = self.auto_mark(focused, tail_visible) {
                return Some(mark);
            }
            if now >= due {
                return Some(Request::Refresh);
            }
            ui.ctx().request_repaint_after(due - now);
        }
        action
    }
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;

    pub(super) fn reply(ack: Option<&str>) -> Reply {
        Ok(GroupReply::Messages {
            group_id: "group".into(),
            channel_id: "text".into(),
            messages: vec![ChannelMessage {
                attachment: None,
                reactions: Some(vec![]),
                reply: None,
                id: "old".into(),
                author: "test".into(),
                body: "hello".into(),
                sent_at: 42,
                unread: Some(false),
                revision: Some(0),
                mentioned: Some(false),
            }],
            ack: ack.map(str::to_owned),
            has_older: true,
        })
    }

    pub(in super::super) fn open() -> Box<Conversation> {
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
    fn sidebar_refocus_preserves_draft_and_switch_opens_a_fresh_conversation() {
        let mut chat = Chat::Closed;
        chat.focus("group", "general");
        let Chat::Open(c) = &mut chat else { panic!() };
        c.draft = "in progress".into();
        let editor = c.editor;
        chat.focus("group", "general");
        assert!(matches!(&chat, Chat::Open(c) if c.editor == editor && c.draft == "in progress"));
        chat.focus("group", "other");
        assert!(
            matches!(&chat, Chat::Open(c) if c.editor != editor && c.draft.is_empty() && c.channel == "other")
        );
    }

    #[test]
    fn reactions_preserve_page_and_draft_and_retry_only_reads() {
        let mut c = open();
        c.draft = "in progress".into();
        let State::Ready { page, .. } = &mut c.state else {
            panic!()
        };
        page.before = Some("cursor".into());
        page.filter = Filter::Matching("hello".into());
        let react = Request::React("old".into(), 0, Reaction::Like);
        assert!(
            c.begin(
                Request::React("old".into(), 1, Reaction::Like),
                oneshot::channel().1
            )
            .is_none()
        );
        assert!(
            matches!(c.begin(react.clone(),oneshot::channel().1),Some(GroupCommand::SetReaction{active:true,before:Some(id),query:Some(term),..}) if id=="cursor" && term=="hello")
        );
        let mut response = reply(None);
        if let Ok(GroupReply::Messages { messages, .. }) = &mut response {
            messages[0].reactions = Some(vec![clarity_protocol::ReactionCount {
                reaction: Reaction::Like,
                mine: true,
                count: 1,
            }]);
        }
        c.finish(response, Instant::now());
        assert_eq!(c.draft, "in progress");
        let State::Ready { page, .. } = &c.state else {
            panic!()
        };
        assert!(page.mark(true).is_none());
        assert!(
            matches!(c.begin(react,oneshot::channel().1),Some(GroupCommand::SetReaction{active:false,before:Some(id),query:Some(term),..}) if id=="cursor" && term=="hello")
        );
        c.finish(Err(GroupError::Unavailable), Instant::now());
        assert!(matches!(
            c.state,
            State::Retry {
                request: Request::Read(None),
                ..
            }
        ));
    }

    #[test]
    fn changed_or_deleted_messages_keep_the_draft_and_reload_latest_history() {
        let older = || Some("old".to_owned());
        for (request, before) in [
            (Request::Send("n".into()), None),
            (Request::React("old".into(), 0, Reaction::Like), None),
            (Request::Read(older()), None),
            (Request::Search("hello".into(), older()), None),
            (Request::Refresh, older()),
        ] {
            for error in [GroupError::NotFound, GroupError::Conflict] {
                let mut c = open();
                c.draft = "in progress".into();
                let State::Ready { page, .. } = &mut c.state else {
                    panic!()
                };
                page.messages[0].unread = Some(true);
                c.reply.select(&page.messages[0]);
                page.before = before.clone();
                assert!(c.begin(request.clone(), oneshot::channel().1).is_some());
                c.finish(Err(error), Instant::now());
                assert!(matches!(
                    &c.state,
                    State::Retry { request: Request::Read(None), error: e } if *e == error
                ));
                assert_eq!(c.draft, "in progress");
                assert!(c.begin(Request::Read(None), oneshot::channel().1).is_some());
                let mut latest = reply(None);
                if let Ok(GroupReply::Messages { messages, .. }) = &mut latest {
                    messages.clear();
                }
                c.finish(latest, Instant::now());
                assert_eq!(c.draft, "in progress");
                // The pinned original is gone, so nothing sends as a plain post.
                let send = Request::Send("n".into());
                assert!(c.begin(send.clone(), oneshot::channel().1).is_none());
                c.reply.clear();
                assert!(c.begin(send, oneshot::channel().1).is_some());
            }
        }
    }

    #[test]
    fn a_missing_channel_still_retires_the_draft() {
        for request in [
            Request::Refresh,
            Request::Read(None),
            Request::Search("hello".into(), None),
        ] {
            let mut c = open();
            c.draft = "in progress".into();
            c.begin(request, oneshot::channel().1).unwrap();
            c.finish(Err(GroupError::NotFound), Instant::now());
            assert!(matches!(c.state, State::Denied(GroupError::NotFound)));
            assert!(c.draft.is_empty());
        }
    }

    #[test]
    fn replies_freeze_on_retry_clear_on_ack_and_never_fall_back_to_plain() {
        let mut c = open();
        c.draft = "answer".into();
        let State::Ready { page, .. } = &mut c.state else {
            panic!()
        };
        assert!(c.reply.valid_on(page));
        c.reply.select(&page.messages[0]);
        page.messages[0].revision = Some(1);
        assert!(!c.reply.valid_on(page));
        let send = Request::Send("n".into());
        assert!(c.begin(send.clone(), oneshot::channel().1).is_none());
        c.reply.clear();
        let State::Ready { page, .. } = &c.state else {
            panic!()
        };
        c.reply.select(&page.messages[0]);
        let first = c.begin(send.clone(), oneshot::channel().1).unwrap();
        assert!(
            matches!(&first,GroupCommand::PostMessage{reply_to:Some(t),..} if t.id=="old" && t.revision==1)
        );
        c.finish(Err(GroupError::Unavailable), Instant::now());
        assert_eq!(c.begin(send, oneshot::channel().1), Some(first));
        c.finish(reply(Some("n")), Instant::now());
        assert!(c.reply.target().is_none());
        assert!(c.draft.is_empty());
    }

    #[test]
    fn searches_preserve_filter_on_refresh_and_older_pages_without_marking_read() {
        let mut c = open();
        let search = Request::Search("hello".into(), None);
        assert!(matches!(
            c.begin(search.clone(), oneshot::channel().1),
            Some(GroupCommand::SearchMessages { before: None, .. })
        ));
        let mut incoming = reply(None);
        if let Ok(GroupReply::Messages { messages, .. }) = &mut incoming {
            messages[0].unread = Some(true);
        }
        c.finish(incoming, Instant::now());
        let State::Ready { page, .. } = &c.state else {
            panic!()
        };
        assert!(page.fetch(None) == search);
        assert!(page.mark(true).is_none());
        assert!(c.auto_mark(true, true).is_none());
        let older = page.fetch(Some("old".into()));
        assert!(
            matches!(c.begin(older,oneshot::channel().1),Some(GroupCommand::SearchMessages{query,before:Some(id),..}) if query=="hello" && id=="old")
        );
    }

    #[test]
    fn archiving_retires_an_unconfirmed_send_and_its_draft_even_for_the_same_ids() {
        use clarity_protocol::{DirectConversation, DirectState, GroupChannel};
        let mut c = open();
        c.draft = "pending".into();
        let (tx, rx) = oneshot::channel();
        c.begin(Request::Send("n".into()), rx).unwrap();
        let mut chat = Chat::Open(c);
        let groups = [GroupSnapshot {
            id: "group".into(),
            name: String::new(),
            voice_enabled: None,
            show_presence: false,
            show_voice: None,
            members: vec![],
            bans: vec![],
            invites: vec![],
            direct: Some(DirectConversation {
                peer: "friend".into(),
                state: DirectState::Archived,
                ended_at: Some(1),
            }),
            channels: vec![GroupChannel {
                id: "text".into(),
                name: "messages".into(),
                kind: ChannelKind::Text,
                unread: None,
                mentions: None,
                alert_revision: None,
                notification_mode: None,
            }],
        }];
        chat.reconcile(&groups);
        assert!(matches!(chat, Chat::Closed));
        chat.toggle_archive("group", "text");
        assert!(tx.send(reply(Some("n"))).is_err());
        assert!(
            matches!(chat,Chat::Open(c) if c.draft.is_empty() && matches!(c.state,State::Initial))
        );
    }

    #[test]
    fn archives_only_allow_history_and_never_retry_or_auto_mark() {
        let mut chat = Chat::Closed;
        chat.toggle_archive("group", "text");
        let Chat::Open(mut c) = chat else { panic!() };
        let now = Instant::now();
        assert!(matches!(
            c.begin(Request::Read(None), oneshot::channel().1),
            Some(GroupCommand::History { before: None, .. })
        ));
        let mut incoming = reply(None);
        if let Ok(GroupReply::Messages { messages, .. }) = &mut incoming {
            messages[0].unread = Some(true);
        }
        c.finish(incoming, now);
        assert!(c.auto_mark(true, true).is_none());
        assert!(
            c.begin(Request::Mark("old".into()), oneshot::channel().1)
                .is_none()
        );
        c.draft = "never send".into();
        assert!(
            c.begin(Request::Send("nonce".into()), oneshot::channel().1)
                .is_none()
        );
        assert!(
            matches!(c.begin(Request::Read(Some("old".into())),oneshot::channel().1),Some(GroupCommand::History{before:Some(cursor),..}) if cursor=="old")
        );
        c.lost(now);
        assert!(matches!(c.state, State::Denied(_)));
        assert!(c.begin(Request::Read(None), oneshot::channel().1).is_none());
    }

    fn roster(unread: u32, mode: clarity_protocol::NotificationMode) -> Vec<GroupSnapshot> {
        use clarity_protocol::GroupChannel;
        vec![GroupSnapshot {
            id: "group".into(),
            name: "channel".into(),
            direct: None,
            voice_enabled: None,
            show_voice: None,
            show_presence: false,
            bans: vec![],
            invites: vec![],
            members: vec![],
            channels: vec![GroupChannel {
                id: "text".into(),
                name: "chat".into(),
                kind: ChannelKind::Text,
                unread: Some(unread),
                mentions: Some(1),
                alert_revision: None,
                notification_mode: Some(mode),
            }],
        }]
    }

    fn counts(unread: u32) -> Vec<GroupSnapshot> {
        roster(unread, clarity_protocol::NotificationMode::All)
    }

    #[test]
    fn scrolling_up_requests_history_and_anchors_the_visible_message() {
        let mut c = open();
        let now = Instant::now();
        let ctx = egui::Context::default();
        let contacts = clarity_identity::Contacts::default();
        let groups = counts(0);
        let long_page = |ack: Option<&str>| {
            let mut result = reply(ack);
            let Ok(GroupReply::Messages { messages, .. }) = &mut result else {
                panic!()
            };
            messages[0].body = "line\n".repeat(50);
            result
        };
        let frame = |c: &mut Conversation, scroll_up: bool| {
            let mut offset = 0.0;
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(1000.0, 760.0),
                )),
                ..Default::default()
            };
            let mut output = ctx.run_ui(input, |ui| {
                let salt = HISTORY_SCROLL;
                if scroll_up {
                    // Put the same egui scroll area at a non-sticky offset.
                    egui::ScrollArea::vertical()
                        .id_salt(salt)
                        .max_height(260.0)
                        .vertical_scroll_offset(42.0)
                        .show(ui, |ui| ui.add_space(1000.0));
                } else {
                    let next = c.panel(
                        ui,
                        &contacts,
                        "me",
                        now,
                        (&groups[0], &groups[0].channels[0]),
                        &mut None,
                    );
                    let near_top = matches!(&c.state, State::Ready { page, .. } if page.has_older)
                        && egui::scroll_area::State::load(
                            &ctx,
                            ui.make_persistent_id(egui::IdSalt::new(salt)),
                        )
                        .is_some_and(|s| s.offset.y == 42.0);
                    assert_eq!(next == Some(Request::Read(Some("old".into()))), near_top);
                }
                offset = egui::scroll_area::State::load(
                    &ctx,
                    ui.make_persistent_id(egui::IdSalt::new(salt)),
                )
                .unwrap()
                .offset
                .y;
            });
            output.textures_delta.clear();
            offset
        };
        c.begin(Request::Read(None), oneshot::channel().1).unwrap();
        c.finish(long_page(None), now);
        let bottom = frame(&mut c, false);
        assert!(bottom > 200.0);
        frame(&mut c, true);
        assert_eq!(frame(&mut c, false), 42.0);
        c.draft = "unsent".into();
        assert!(matches!(
            c.begin(Request::Refresh, oneshot::channel().1),
            Some(GroupCommand::History { before: None, .. })
        ));
        c.finish(long_page(None), now);
        assert_eq!(frame(&mut c, false), 42.0);
        c.begin(Request::Read(None), oneshot::channel().1).unwrap();
        assert_eq!(frame(&mut c, false), 42.0);
        c.finish(long_page(None), now);
        assert_eq!(frame(&mut c, false), bottom);
        assert_eq!(c.draft, "unsent");
        frame(&mut c, true);
        c.begin(Request::Send("nonce".into()), oneshot::channel().1)
            .unwrap();
        c.finish(long_page(Some("nonce")), now);
        assert_eq!(frame(&mut c, false), bottom);
        assert!(c.draft.is_empty());
        frame(&mut c, true);
        c.begin(Request::Read(Some("old".into())), oneshot::channel().1)
            .unwrap();
        let mut earlier = long_page(None);
        if let Ok(GroupReply::Messages { messages, .. }) = &mut earlier {
            messages[0].id = "earlier".into();
        }
        c.finish(earlier, now);
        let anchored = frame(&mut c, false);
        assert!(anchored > bottom + 42.0);
        assert_eq!(frame(&mut c, false), anchored);
    }

    #[test]
    fn a_busy_timed_refresh_keeps_the_page_and_an_open_edit() {
        for error in [GroupError::Unavailable, GroupError::RateLimited] {
            let mut c = open();
            let now = Instant::now();
            let State::Ready { page, .. } = &c.state else {
                panic!()
            };
            let message = page.messages[0].clone();
            c.change = Change::editing(&message, "half done");
            c.begin(Request::Refresh, oneshot::channel().1).unwrap();
            c.finish(Err(error), now);
            assert!(!c.change.idle());
            assert!(matches!(&c.state, State::Ready { page, due }
                if page.messages[0].id == message.id && *due == now + REFRESH));
            // Losing the socket is not a busy server.
            c.begin(Request::Refresh, oneshot::channel().1).unwrap();
            c.lost(now);
            assert!(!c.change.idle());
            assert!(matches!(c.state, State::Retry { .. }));
            c.begin(Request::Read(None), oneshot::channel().1).unwrap();
            c.finish(reply(None), now);
            assert!(matches!(&c.change, Change::Editing { body, .. } if body == "half done"));
        }
    }

    #[test]
    fn an_answer_that_arrived_before_the_socket_closed_still_counts() {
        let mut c = open();
        c.draft = "hello".into();
        let (tx, rx) = oneshot::channel();
        c.begin(Request::Send("nonce".into()), rx).unwrap();
        tx.send(reply(Some("nonce"))).unwrap();
        c.take_reply(Instant::now());
        c.lost(Instant::now());
        assert!(c.draft.is_empty());
        assert!(matches!(
            c.state,
            State::Retry {
                request: Request::Read(None),
                ..
            }
        ));
    }

    #[test]
    fn a_refresh_lost_with_its_socket_retries_the_displayed_search_cursor() {
        let mut c = open();
        let query = Request::Search("hello".into(), Some("old".into()));
        c.begin(query.clone(), oneshot::channel().1).unwrap();
        c.finish(reply(None), Instant::now());
        assert!(matches!(c.begin(Request::Refresh, oneshot::channel().1),
            Some(GroupCommand::SearchMessages { query, before: Some(id), .. })
                if query == "hello" && id == "old"));
        c.lost(Instant::now());
        assert!(matches!(&c.state, State::Retry { request, .. } if request == &query));
        c.begin(query, oneshot::channel().1).unwrap();
        c.finish(reply(None), Instant::now());
        c.begin(Request::Refresh, oneshot::channel().1).unwrap();
        c.finish(reply(None), Instant::now());
        assert!(matches!(&c.state, State::Ready {page,..}
            if matches!(&page.filter, Filter::Matching(term) if term == "hello")
            && page.before.as_deref() == Some("old") && page.mark(true).is_none()));
    }

    #[test]
    fn manual_refresh_keeps_the_draft_and_fetches_edits_and_deletions_at_equal_counts() {
        use super::super::{Groups, View};
        let mut desktop = Groups {
            view: View::Roster {
                groups: counts(0),
                due: Instant::now() + REFRESH,
                held: None,
            },
            chat: Chat::Open(open()),
            ..Default::default()
        };
        let Chat::Open(c) = &mut desktop.chat else {
            panic!()
        };
        c.draft = "keep typing".into();
        let editor = c.editor;
        for deleted in [false, true] {
            let (tx, rx) = oneshot::channel();
            assert!(desktop.view.request(&GroupCommand::List, rx));
            assert!(
                matches!(desktop.view, View::Refreshing { .. }),
                "Waiting drops the open conversation"
            );
            tx.send(Ok(GroupReply::Snapshot { groups: counts(0) }))
                .unwrap();
            desktop.poll_roster();
            let Chat::Open(c) = &mut desktop.chat else {
                panic!()
            };
            let now = Instant::now();
            assert!(matches!(c.state, State::Ready { due, .. } if due <= now));
            assert!(matches!(
                c.begin(Request::Refresh, oneshot::channel().1),
                Some(GroupCommand::History { before: None, .. })
            ));
            let mut result = reply(None);
            let Ok(GroupReply::Messages { messages, .. }) = &mut result else {
                panic!()
            };
            if deleted {
                messages.clear();
            } else {
                messages[0].body = "updated".into();
                messages[0].revision = Some(1);
            }
            c.finish(result, now);
            let State::Ready { page, due } = &c.state else {
                panic!()
            };
            assert_eq!(*due, now + REFRESH);
            assert_eq!(
                page.messages.first().map(|m| m.body.as_str()),
                (!deleted).then_some("updated")
            );
            assert!(matches!(page.position, Position::Preserve));
            assert_eq!(c.draft, "keep typing");
            assert_eq!(c.editor, editor);
        }
    }

    #[test]
    fn desktop_panel_requests_latest_on_the_first_frame_after_a_roster_refresh() {
        use super::super::{Groups, View};
        let mut conversation = open();
        conversation.draft = "still typing".into();
        let mut desktop = Groups {
            view: View::Refreshing {
                groups: counts(0),
                mode: super::super::RefreshMode::CheckUnread,
                rx: oneshot::channel().1,
            },
            chat: Chat::Open(conversation),
            ..Default::default()
        };
        desktop.complete(Ok(GroupReply::Snapshot { groups: counts(1) }));
        let View::Roster { groups, .. } = &desktop.view else {
            panic!()
        };
        let Chat::Open(c) = &mut desktop.chat else {
            panic!()
        };
        let ctx = egui::Context::default();
        let contacts = clarity_identity::Contacts::default();
        let mut action = None;
        let mut output = ctx.run_ui(Default::default(), |ui| {
            action = c.panel(
                ui,
                &contacts,
                "me",
                Instant::now(),
                (&groups[0], &groups[0].channels[0]),
                &mut None,
            );
        });
        output.textures_delta.clear();
        assert!(matches!(action, Some(Request::Refresh)));
        assert_eq!(c.draft, "still typing");
    }

    #[test]
    fn a_new_visible_block_or_loss_of_membership_retires_pending_history() {
        let now = Instant::now();
        let mut blocked = counts(1);
        blocked[0].members.push(clarity_protocol::GroupMember {
            code: "clr-ABCD-EFGH".into(),
            role: clarity_protocol::GroupRole::Member,
            online: false,
            voice_channel_id: None,
            blocked: true,
        });
        for next in [&blocked[..], &[][..]] {
            let mut c = open();
            let (tx, rx) = oneshot::channel();
            c.begin(Request::Read(None), rx).unwrap();
            let mut chat = Chat::Open(c);
            chat.roster_changed(&counts(0), next, now);
            assert!(matches!(chat, Chat::Closed));
            assert!(tx.send(reply(None)).is_err());
        }
        let mut chat = Chat::Open(open());
        chat.roster_changed(&blocked, &blocked, now);
        assert!(matches!(chat, Chat::Open(_)));
    }

    #[test]
    fn rising_unread_advances_latest_read_once_and_preserves_the_draft() {
        let mut c = open();
        c.draft = "unsent".into();
        let mut chat = Chat::Open(c);
        let now = Instant::now();
        chat.roster_changed(&counts(0), &counts(1), now);
        let Chat::Open(c) = &mut chat else { panic!() };
        assert!(matches!(c.state, State::Ready { due, .. } if due == now));
        assert!(matches!(
            c.begin(Request::Read(None), oneshot::channel().1),
            Some(GroupCommand::History { before: None, .. })
        ));
        c.finish(reply(None), now);
        chat.roster_changed(&counts(1), &counts(1), now);
        chat.roster_changed(&counts(1), &counts(0), now);
        let Chat::Open(c) = chat else { panic!() };
        assert!(matches!(c.state, State::Ready { due, .. } if due == now + REFRESH));
        assert_eq!(c.draft, "unsent");
    }

    #[test]
    fn linked_read_clears_stale_markers_without_replaying_the_draft() {
        let mut c = open();
        c.draft = "still typing".into();
        let State::Ready { page, .. } = &mut c.state else {
            panic!()
        };
        page.messages[0].unread = Some(true);
        let mut chat = Chat::Open(c);
        let now = Instant::now();
        chat.roster_changed(&counts(1), &counts(0), now);
        let Chat::Open(c) = &mut chat else { panic!() };
        assert!(matches!(c.state, State::Ready { due, .. } if due == now));
        c.begin(Request::Read(None), oneshot::channel().1).unwrap();
        c.finish(reply(None), now);
        let State::Ready { page, due } = &c.state else {
            panic!()
        };
        assert_eq!(*due, now + REFRESH);
        assert_eq!(page.first_unread(), None);
        assert_eq!(c.draft, "still typing");
    }

    #[test]
    fn pending_post_consumes_coalesced_hints_only_after_its_ack() {
        for count in [0, 1, 2] {
            let mut c = open();
            c.draft = "post".into();
            c.begin(Request::Send("nonce".into()), oneshot::channel().1)
                .unwrap();
            let mut chat = Chat::Open(c);
            let now = Instant::now();
            chat.roster_changed(&counts(0), &counts(1), now);
            chat.roster_changed(&counts(1), &counts(count), now);
            let Chat::Open(mut c) = chat else { panic!() };
            assert!(matches!(
                c.state,
                State::Pending {
                    request: Request::Send(_),
                    ..
                }
            ));
            assert_eq!(c.draft, "post");
            let mut response = reply(Some("nonce"));
            let Ok(GroupReply::Messages { messages, .. }) = &mut response else {
                panic!()
            };
            messages[0].unread = Some(true);
            c.finish(response, now);
            assert!(c.draft.is_empty());
            let expected = if count != 1 { now } else { now + REFRESH };
            assert!(matches!(c.state, State::Ready { due, .. } if due == expected));
        }
    }

    #[test]
    fn refresh_during_a_send_survives_later_counts_without_replaying_the_post() {
        let mut c = open();
        c.draft = "send once".into();
        c.begin(Request::Send("nonce".into()), oneshot::channel().1)
            .unwrap();
        let mut chat = Chat::Open(c);
        let now = Instant::now();
        chat.roster_changed(&counts(0), &counts(1), now);
        chat.refresh_latest(now);
        chat.roster_changed(&counts(1), &counts(0), now);
        let Chat::Open(mut c) = chat else { panic!() };
        assert_eq!(c.draft, "send once");
        c.finish(reply(Some("nonce")), now);
        assert!(c.draft.is_empty());
        assert!(matches!(c.state, State::Ready { due, .. } if due == now));
        assert!(matches!(
            c.begin(Request::Refresh, oneshot::channel().1),
            Some(GroupCommand::History { before: None, .. })
        ));
        c.finish(reply(None), now);
        assert!(matches!(c.state, State::Ready { due, .. } if due == now + REFRESH));
    }

    #[test]
    fn refreshing_an_invite_discards_the_secret_and_retires_a_revoked_chat() {
        use super::super::{Groups, View};
        let mut c = open();
        let (late, pending) = oneshot::channel();
        c.begin(Request::Refresh, pending).unwrap();
        let mut desktop = Groups {
            view: View::Loaded(GroupReply::InviteCreated {
                groups: counts(0),
                token: "secret".into(),
                invite_id: "invite".into(),
            }),
            chat: Chat::Open(c),
            ..Default::default()
        };
        let (tx, rx) = oneshot::channel();
        assert!(desktop.view.request(&GroupCommand::List, rx));
        assert!(matches!(desktop.view, View::Refreshing { .. }));
        assert!(
            !desktop
                .view
                .request(&GroupCommand::List, oneshot::channel().1)
        );
        tx.send(Ok(GroupReply::Snapshot { groups: vec![] }))
            .unwrap();
        desktop.poll_roster();
        assert!(matches!(desktop.chat, Chat::Closed));
        assert!(late.send(reply(None)).is_err());
    }

    #[test]
    fn roster_hints_refresh_expanded_history_but_skip_archives_and_searches() {
        for request in [
            Request::Read(Some("old".into())),
            Request::Search("game".into(), None),
            Request::Read(None),
        ] {
            let mut c = open();
            let archive = matches!(request, Request::Read(None));
            let expanded = matches!(request, Request::Read(Some(_)));
            let groups = |n| {
                let mut groups = counts(n);
                if archive {
                    groups[0].direct = Some(clarity_protocol::DirectConversation {
                        peer: "friend".into(),
                        state: clarity_protocol::DirectState::Archived,
                        ended_at: Some(42),
                    });
                }
                groups
            };
            if archive {
                c.access = Access::Archive;
            }
            c.begin(request, oneshot::channel().1).unwrap();
            let mut chat = Chat::Open(c);
            let now = Instant::now();
            chat.roster_changed(&groups(0), &groups(1), now);
            chat.refresh_latest(now);
            let Chat::Open(c) = &mut chat else { panic!() };
            c.finish(reply(None), now);
            chat.roster_changed(&groups(1), &groups(2), now);
            chat.refresh_latest(now);
            let Chat::Open(c) = chat else { panic!() };
            let expected = if expanded { now } else { now + REFRESH };
            assert!(matches!(c.state, State::Ready { due, .. } if due == expected));
        }
    }

    #[test]
    fn preference_refresh_keeps_the_conversation_and_its_draft() {
        use super::super::View;
        use clarity_protocol::NotificationMode;
        let groups = |mode| roster(2, mode);
        let mut conversation = open();
        conversation.draft = "still typing".into();
        let mut chat = Chat::Open(conversation);
        let mut view = View::Roster {
            groups: groups(NotificationMode::All),
            due: Instant::now() + REFRESH,
            held: None,
        };
        assert!(view.await_snapshot(oneshot::channel().1));
        let View::Refreshing { groups: old, .. } = &view else {
            panic!()
        };
        assert_eq!(
            old[0].channels[0].notification_mode,
            Some(NotificationMode::All)
        );
        chat.reconcile(old);
        view.finish(Ok(GroupReply::Snapshot {
            groups: groups(NotificationMode::Muted),
        }));
        let View::Roster {
            groups: updated, ..
        } = &view
        else {
            panic!()
        };
        chat.reconcile(updated);
        assert_eq!(
            updated[0].channels[0].notification_mode,
            Some(NotificationMode::Muted)
        );
        assert!(matches!(chat,Chat::Open(c) if c.draft=="still typing"));
    }

    #[test]
    fn unread_before_latest_page_requires_an_explicit_mark() {
        let mut c = open();
        assert!(c.auto_mark(true, true).is_none());
        let State::Ready { page, .. } = &c.state else {
            panic!()
        };
        assert!(page.mark(false).is_none());
        let manual = page.mark(true).unwrap();
        assert!(
            matches!(c.begin(manual, oneshot::channel().1),Some(GroupCommand::MarkRead {through,..}) if through == "old")
        );
    }

    #[test]
    fn badge_omits_zero_or_unsupported_and_caps_counts() {
        for n in [None, Some(0)] {
            assert_eq!(channel_label("chat", n, None), "# chat");
        }
        assert_eq!(
            channel_label("chat", Some(99), Some(0)),
            "# chat  ·  99 unread"
        );
        assert_eq!(
            channel_label("chat", Some(100), Some(1)),
            "# chat  ·  99+ unread  ·  1 mention"
        );
        assert_eq!(
            channel_label("chat", Some(100), Some(100)),
            "# chat  ·  99+ unread  ·  99+ mentions"
        );
    }

    fn unread() -> Box<Conversation> {
        let mut c = open();
        let State::Ready { page, .. } = &mut c.state else {
            panic!()
        };
        let mut msg = page.messages[0].clone();
        msg.id = "new".into();
        msg.unread = Some(true);
        page.messages.push(msg.clone());
        msg.id = "mine".into();
        msg.unread = Some(false);
        page.messages.push(msg);
        assert_eq!(page.first_unread(), Some(1));
        c
    }

    #[test]
    fn a_visible_caption_does_not_mark_a_clipped_attachment_read() {
        let mut c = open();
        let State::Ready { page, .. } = &mut c.state else {
            panic!()
        };
        let post = &mut page.messages[0];
        post.unread = Some(true);
        post.attachment = Some(clarity_protocol::Attachment::Available {
            kind: clarity_protocol::FileKind::Png,
            name: "map.png".into(),
            size: 128,
            expires_at: 123,
        });
        let ctx = egui::Context::default();
        let groups = counts(1);
        let contacts = clarity_identity::Contacts::default();
        let now = Instant::now();
        let draw = |c: &mut Conversation, clip_bottom: f32| {
            let mut action = None;
            let mut output = ctx.run_ui(
                egui::RawInput {
                    focused: true,
                    ..Default::default()
                },
                |ui| {
                    ui.set_width(640.0);
                    let mut clip = ui.clip_rect();
                    clip.max.y = clip_bottom;
                    ui.set_clip_rect(clip);
                    action = c.panel(
                        ui,
                        &contacts,
                        "me",
                        now,
                        (&groups[0], &groups[0].channels[0]),
                        &mut None,
                    );
                },
            );
            output.textures_delta.clear();
            (action, output.shapes)
        };
        // Use the actual layout to clip the parent between caption and controls.
        let (_, shapes) = draw(&mut c, 800.0);
        let label = |name: &str| {
            shapes
                .iter()
                .find_map(|s| match &s.shape {
                    egui::Shape::Text(t) if t.galley.text() == name => {
                        Some(t.galley.rect.translate(t.pos.to_vec2()))
                    }
                    _ => None,
                })
                .unwrap()
        };
        let caption = label("hello");
        let download = label("Download");
        assert!(caption.bottom() < download.top());
        assert!(
            draw(&mut c, (caption.bottom() + download.top()) / 2.0)
                .0
                .is_none()
        );
        // Seeing the download label alone still hides the reaction row.
        assert!(draw(&mut c, download.bottom()).0.is_none());
        assert!(matches!(draw(&mut c, 800.0).0, Some(Request::Mark(id)) if id == "old"));

        // A preview taller than the list pushes the caption above the
        // viewport. The end of the post must still be reachable.
        let State::Ready { page, .. } = &c.state else {
            panic!()
        };
        let image = egui::ColorImage::filled([320, 384], egui::Color32::BLUE);
        c.files = files::Files::with_preview(
            &page.messages[0],
            ctx.load_texture("map", image, Default::default()),
        );
        assert!(draw(&mut c, 800.0).0.is_none());
        assert!(matches!(draw(&mut c, 800.0).0, Some(Request::Mark(id)) if id == "old"));
        // A dialog above it hides the tail, so nothing is read behind it.
        let cover = || {
            egui::Area::new("scrim".into())
                .order(egui::Order::Middle)
                .fixed_pos(egui::Pos2::ZERO)
                .show(&ctx, |ui| {
                    ui.allocate_rect(ui.ctx().content_rect(), egui::Sense::click());
                });
        };
        let covered = |c: &mut Conversation| {
            let mut action = None;
            let mut output = ctx.run_ui(
                egui::RawInput {
                    focused: true,
                    ..Default::default()
                },
                |ui| {
                    ui.set_width(640.0);
                    action = c.panel(
                        ui,
                        &contacts,
                        "me",
                        now,
                        (&groups[0], &groups[0].channels[0]),
                        &mut None,
                    );
                    cover();
                },
            );
            output.textures_delta.clear();
            action
        };
        // egui measures a new dialog in one frame and places it in the next.
        covered(&mut c);
        covered(&mut c);
        let before = c.tail_seen;
        assert!(covered(&mut c).is_none());
        assert_eq!(c.tail_seen, before);
        draw(&mut c, 800.0);
        assert!(matches!(draw(&mut c, 800.0).0, Some(Request::Mark(_))));
        // Only a tail in view counts as reading, and only while it stays there.
        let seen = c.tail_seen.unwrap();
        draw(&mut c, caption.top());
        draw(&mut c, caption.top());
        assert_eq!(c.tail_seen, Some(seen));
        let chat = Chat::Open(c);
        assert_eq!(chat.reading(seen + 1), Some(("group", "text")));
        assert_eq!(chat.reading(seen + 2), None);
    }

    #[test]
    fn only_focused_visible_latest_can_auto_mark_once_and_keeps_the_draft() {
        let mut c = unread();
        c.draft = "in progress".into();
        assert!(c.auto_mark(false, true).is_none());
        assert!(c.auto_mark(true, false).is_none());
        assert!(
            c.begin(Request::Mark("new".into()), oneshot::channel().1)
                .is_none()
        );
        let mark = c.auto_mark(true, true).unwrap();
        assert!(
            matches!(c.begin(mark, oneshot::channel().1), Some(GroupCommand::MarkRead{through,..}) if through=="mine")
        );
        assert!(c.auto_mark(true, true).is_none());
        c.finish(reply(None), Instant::now());
        assert!(c.auto_mark(true, true).is_none());
        assert_eq!(c.draft, "in progress");
    }

    #[test]
    fn stale_mark_response_cannot_trigger_a_write_loop() {
        let mut c = unread();
        let State::Ready { page, .. } = &c.state else {
            panic!()
        };
        let stale = GroupReply::Messages {
            group_id: c.group.clone(),
            channel_id: c.channel.clone(),
            messages: page.messages.clone(),
            has_older: false,
            ack: None,
        };
        let mark = c.auto_mark(true, true).unwrap();
        c.begin(mark, oneshot::channel().1).unwrap();
        c.finish(Ok(stale), Instant::now());
        assert!(c.auto_mark(true, true).is_none());
        assert!(matches!(
            c.state,
            State::Retry {
                request: Request::Read(None),
                ..
            }
        ));
    }

    #[test]
    fn hover_actions_are_scoped_to_the_message_and_do_not_move_history() {
        let GroupReply::Messages { messages, .. } = reply(None).unwrap() else {
            unreachable!()
        };
        let ctx = egui::Context::default();
        crate::theme::install_fonts(&ctx);
        let draw = |pos| {
            let mut selected = None;
            let mut output = ctx.run_ui(
                egui::RawInput {
                    events: vec![egui::Event::PointerMoved(pos)],
                    ..Default::default()
                },
                |ui| {
                    let rect =
                        egui::Rect::from_min_size(egui::pos2(10., 10.), egui::vec2(500., 60.));
                    let before = ui.cursor();
                    selected = message_actions(
                        ui,
                        rect,
                        &messages[0],
                        true,
                        &mut ReplyChoice::Plain,
                        &mut false,
                    );
                    assert_eq!(before, ui.cursor());
                },
            );
            output.textures_delta.clear();
            assert!(selected.is_none());
            output
                .shapes
                .iter()
                .any(|s| matches!(&s.shape,egui::Shape::Text(t) if t.galley.text()=="Reply"))
        };
        assert!(!draw(egui::pos2(40., 90.)));
        assert!(draw(egui::pos2(40., 40.)));
        assert!(!draw(egui::pos2(40., 90.)));
    }

    #[test]
    fn quick_reactions_have_visible_glyphs() {
        let ctx = egui::Context::default();
        crate::theme::install_fonts(&ctx);
        let mut output = ctx.run_ui(Default::default(), |ui| {
            // has_glyph compares font faces, so check the actual atlas entries.
            let mut entries = std::collections::HashSet::new();
            for s in std::iter::once("\u{10ffff}").chain(EMOJI) {
                let galley = ui.painter().layout_no_wrap(
                    s.into(),
                    egui::FontId::proportional(17.),
                    egui::Color32::WHITE,
                );
                let uv = galley.rows[0].glyphs[0].uv_rect;
                assert!(entries.insert(uv.min), "duplicate glyph for {s}");
            }
        });
        output.textures_delta.clear();
    }

    #[test]
    fn emoji_insertion_replaces_unicode_selection() {
        let mut draft = "a🙂bc".to_owned();
        assert_eq!(insert_at(&mut draft, 1..3, "❤"), 2);
        assert_eq!(draft, "a❤c");
    }

    #[test]
    fn enter_sends_only_from_the_composer_and_shift_enter_inserts_a_line() {
        let ctx = egui::Context::default();
        let mut c = open();
        c.draft = "draft".into();
        let groups = counts(0);
        let mut frame = |focus: bool, modifiers: egui::Modifiers| {
            let mut action = None;
            let input = egui::RawInput {
                events: [true, false]
                    .map(|pressed| egui::Event::Key {
                        key: egui::Key::Enter,
                        physical_key: None,
                        pressed,
                        repeat: false,
                        modifiers,
                    })
                    .into(),
                ..Default::default()
            };
            let mut output = ctx.run_ui(input, |ui| {
                if focus {
                    ui.memory_mut(|m| m.request_focus(ui.make_persistent_id("channel-composer")));
                }
                action = c.panel(
                    ui,
                    &Default::default(),
                    "me",
                    Instant::now(),
                    (&groups[0], &groups[0].channels[0]),
                    &mut None,
                );
            });
            output.textures_delta.clear();
            (action, c.draft.clone())
        };
        assert!(frame(false, egui::Modifiers::NONE).0.is_none());
        let (action, draft) = frame(true, egui::Modifiers::SHIFT);
        assert!(action.is_none() && draft.contains('\n'));
        assert!(matches!(
            frame(true, egui::Modifiers::NONE).0,
            Some(Request::Send(_))
        ));
    }

    #[test]
    fn typing_continues_through_background_reads_and_pauses_only_for_a_send() {
        let ctx = egui::Context::default();
        let contacts = clarity_identity::Contacts::default();
        let group = super::super::channel_notifications::tests::group();
        let mut c = open();
        let frame = |c: &mut Conversation, events: Vec<egui::Event>| {
            let input = egui::RawInput {
                events,
                ..Default::default()
            };
            let mut output = ctx.run_ui(input, |ui| {
                c.panel(
                    ui,
                    &contacts,
                    "test",
                    Instant::now(),
                    (&group, &group.channels[0]),
                    &mut None,
                );
            });
            output.textures_delta.clear();
            ctx.memory(|memory| memory.focused())
        };
        let focused = |c: &mut Conversation| {
            frame(c, vec![]);
            frame(c, vec![])
        };
        focused(&mut c);
        // Tab from nothing lands on the first field, which is the search box.
        frame(
            &mut c,
            vec![egui::Event::Key {
                key: egui::Key::Tab,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            }],
        );
        let search = focused(&mut c);
        assert!(search.is_some());
        frame(&mut c, vec![egui::Event::Text("map".into())]);
        assert_eq!(c.search_input, "map");
        c.begin(Request::Refresh, oneshot::channel().1).unwrap();
        assert_eq!(focused(&mut c), search);
        c.finish(reply(None), Instant::now());
        c.draft = "hello".into();
        c.begin(Request::Send("nonce".into()), oneshot::channel().1)
            .unwrap();
        assert_ne!(focused(&mut c), search);
    }

    #[test]
    fn a_refused_read_marker_keeps_the_page_without_looping() {
        for error in [
            GroupError::RateLimited,
            GroupError::Unavailable,
            GroupError::NotFound,
            GroupError::Conflict,
        ] {
            let mut c = unread();
            let now = Instant::now();
            let mark = c.auto_mark(true, true).unwrap();
            c.begin(mark, oneshot::channel().1).unwrap();
            c.finish(Err(error), now);
            assert!(matches!(&c.state, State::Ready { page, due }
                if !page.messages.is_empty() && *due == now + REFRESH));
            assert!(c.auto_mark(true, true).is_none());
            assert!(matches!(&c.state, State::Ready { page, .. } if page.mark(false).is_some()));
            let State::Ready { page, .. } = &c.state else {
                panic!()
            };
            let messages = page.messages.clone();
            c.begin(Request::Refresh, oneshot::channel().1).unwrap();
            c.finish(
                Ok(GroupReply::Messages {
                    group_id: c.group.clone(),
                    channel_id: c.channel.clone(),
                    messages,
                    has_older: false,
                    ack: None,
                }),
                now,
            );
            assert!(c.auto_mark(true, true).is_some());
        }
    }

    #[test]
    fn older_pages_never_advance_and_failed_mark_retries_as_history() {
        let mut c = unread();
        let State::Ready { page, .. } = &mut c.state else {
            panic!()
        };
        page.before = Some("cursor".into());
        assert!(c.auto_mark(true, true).is_none());
        assert!(
            c.begin(Request::Mark("mine".into()), oneshot::channel().1)
                .is_none()
        );
        let mut c = unread();
        c.begin(Request::Mark("mine".into()), oneshot::channel().1)
            .unwrap();
        c.lost(Instant::now());
        assert!(matches!(
            c.state,
            State::Retry {
                request: Request::Read(None),
                ..
            }
        ));
        assert!(c.auto_mark(true, true).is_none());
        assert!(
            c.begin(Request::Mark("mine".into()), oneshot::channel().1)
                .is_none()
        );
    }

    #[test]
    fn duplicate_history_stops_paging_and_lost_anchor_retries_the_tail() {
        let mut c = open();
        let now = Instant::now();
        c.begin(Request::Read(Some("old".into())), oneshot::channel().1)
            .unwrap();
        c.finish(reply(None), now);
        let State::Ready { page, .. } = &c.state else {
            panic!()
        };
        assert_eq!(page.messages.len(), 1);
        assert!(page.older().is_none());

        let mut c = open();
        c.begin(Request::Read(Some("old".into())), oneshot::channel().1)
            .unwrap();
        c.finish(Err(GroupError::Unavailable), now);
        assert!(matches!(
            c.state,
            State::Retry {
                request: Request::Read(None),
                ..
            }
        ));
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
        let mut earlier = reply(None);
        if let Ok(GroupReply::Messages { messages, .. }) = &mut earlier {
            messages[0].id = "earlier".into();
        }
        c.finish(earlier, now);
        let State::Ready { page, .. } = &c.state else {
            panic!()
        };
        assert!(page.older() == Some(Request::Read(Some("earlier".into()))));
        assert_eq!(page.reaction_cursor("earlier").as_deref(), Some("old"));
        assert!(matches!(
            c.begin(Request::React("earlier".into(), 0, Reaction::Like), oneshot::channel().1),
            Some(GroupCommand::SetReaction { before: Some(id), .. }) if id == "old"
        ));
        let mut reacted = reply(None);
        if let Ok(GroupReply::Messages { messages, .. }) = &mut reacted {
            messages[0].id = "earlier".into();
            messages[0].body = "updated".into();
        }
        c.finish(reacted, now);
        let State::Ready { page, .. } = &c.state else {
            panic!()
        };
        assert_eq!(page.messages[0].body, "updated");
        assert_eq!(page.messages[1].id, "old");
        assert!(matches!(
            c.begin(Request::Refresh, oneshot::channel().1),
            Some(GroupCommand::History { before: None, .. })
        ));
        let mut tail = reply(None);
        if let Ok(GroupReply::Messages { messages, .. }) = &mut tail {
            let mut new = messages[0].clone();
            new.id = "new".into();
            messages.push(new);
        }
        c.finish(tail, now);
        let State::Ready { page, .. } = &c.state else {
            panic!()
        };
        assert_eq!(
            page.messages
                .iter()
                .map(|m| m.id.as_str())
                .collect::<Vec<_>>(),
            ["earlier", "old", "new"]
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
        assert!(valid(&"é".repeat(1536)));
        assert!(!valid(&"é".repeat(1537)));
        assert!(!valid(" \n\t"));
        assert!(!valid("text\0"));
        assert!(valid("hi\n\tfriend"));
    }
}
