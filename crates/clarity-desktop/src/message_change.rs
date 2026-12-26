//! Changing a message that was sent. This is separate from the draft of a new one.
use super::{
    Keep, Request, composer,
    field::{self, Field},
    files::{wordless, words_of_file},
    mentions::{Directory, Picking},
    tidy, valid,
    view::Here,
};
use crate::{
    icons::Icon,
    ui::{Button, COMPOSER_TALLEST, Choice, Confirm, CopyButton, IconButton, Size, message_limit},
};
use clarity_protocol::{ChannelMessage, GroupCommand};
use egui::{Ui, vec2};

#[derive(Clone, PartialEq, Eq)]
pub(super) struct Target {
    id: String,
    revision: u32,
}

impl Target {
    fn own(message: &ChannelMessage, account: &str) -> Option<Self> {
        if message.author != account {
            return None;
        }
        Some(Self {
            id: message.id.clone(),
            revision: message.revision?,
        })
    }

    pub(super) fn matches(&self, message: &ChannelMessage) -> bool {
        self.id == message.id && Some(self.revision) == message.revision
    }

    /// The field that edits it. Messages above it come and go, so it can't
    /// be counted from the top, or typing would stop when one does.
    fn field(&self) -> egui::Id {
        egui::Id::new(("message editor", &self.id))
    }
}

/// Idle can edit or request deletion of a versioned post by this account.
/// Editing saves only a changed valid body. Confirming requires an explicit
/// second action, and submission or an interruption retires it. A submitted
/// edit waits in Saving with its text frozen. Success returns to Idle and
/// anything else to Editing, so a failed save or a lost connection never
/// discards the text. Fresh history preserves only an exact ID and revision.
/// An edit whose message already reads as intended was saved, so it returns
/// to Idle. Otherwise Changed shows any edited text to copy and requires
/// dismissal. So does a deletion that was refused because the message is not
/// the one that was confirmed. Another change can start from Idle or from
/// that notice, and never while there is text to lose. Esc cancels all of them
/// except a save that is on its way. Denial cancels everything.
/// No terminal states. The caller owns the pending request.
#[derive(Default)]
pub(super) enum Change {
    #[default]
    Idle,
    Editing {
        target: Target,
        body: String,
        picking: Picking,
    },
    Saving {
        target: Target,
        body: String,
    },
    Confirming(Target),
    Changed(Option<String>),
}

impl Change {
    pub(super) fn target(&self) -> Option<&Target> {
        match self {
            Self::Editing { target, .. }
            | Self::Saving { target, .. }
            | Self::Confirming(target) => Some(target),
            Self::Idle | Self::Changed(_) => None,
        }
    }

    #[cfg(test)]
    pub(super) fn editing(message: &ChannelMessage, body: &str) -> Self {
        Self::Editing {
            target: Target::own(message, &message.author).expect("an editable message"),
            body: body.into(),
            picking: Picking::Closed,
        }
    }

    pub(super) fn idle(&self) -> bool {
        matches!(self, Self::Idle)
    }

    pub(super) fn cancel(&mut self) {
        *self = Self::Idle;
    }

    /// One press of Esc. False when nothing was open.
    pub(super) fn escape(&mut self) -> bool {
        match self {
            Self::Idle => return false,
            Self::Editing { picking, .. } if picking.is_open() => picking.settle(),
            Self::Saving { .. } => {}
            _ => self.cancel(),
        }
        true
    }

    /// The server accepted the submitted change. Returns the text of an edit.
    pub(super) fn saved(&mut self) -> Option<String> {
        match std::mem::take(self) {
            Self::Saving { body, .. } => return Some(body),
            other => *self = other,
        }
        None
    }

    /// The server has another version of the message than the one submitted.
    /// An edit finds out what became of it from the next page.
    pub(super) fn outdated(&mut self) {
        if self.idle() {
            *self = Self::Changed(None);
        }
    }

    /// Nothing is open that a new change would throw away.
    pub(super) fn free(&self) -> bool {
        matches!(self, Self::Idle | Self::Confirming(_) | Self::Changed(None))
    }

    /// This message is in the field.
    pub(super) fn edits(&self, message: &ChannelMessage) -> bool {
        matches!(self, Self::Editing { target, .. } if target.matches(message))
    }

    /// The text that this message is about to have.
    pub(super) fn saving(&self, message: &ChannelMessage) -> Option<&str> {
        match self {
            Self::Saving { target, body } if target.matches(message) => Some(body),
            _ => None,
        }
    }

    /// The request or its connection failed. Only an edit survives.
    pub(super) fn interrupted(&mut self) {
        *self = match std::mem::take(self) {
            Self::Editing { target, body, .. } | Self::Saving { target, body } => Self::Editing {
                target,
                body,
                picking: Picking::Closed,
            },
            Self::Changed(text) => Self::Changed(text),
            Self::Idle | Self::Confirming(_) => Self::Idle,
        };
    }

    pub(super) fn start(&mut self, message: &ChannelMessage, account: &str, edit: bool) {
        if self.free()
            && let Some(target) = Target::own(message, account)
        {
            *self = if edit {
                Self::Editing {
                    target,
                    // Nobody typed the words that stand for a file.
                    body: match wordless(message) {
                        true => String::new(),
                        false => message.body.clone(),
                    },
                    picking: Picking::Closed,
                }
            } else {
                Self::Confirming(target)
            };
        }
    }

    pub(super) fn reconcile(&mut self, messages: &[ChannelMessage]) {
        if let Some(target) = self.target()
            && !messages.iter().any(|m| target.matches(m))
        {
            let applied = matches!(self, Self::Editing { target, body, .. }
                if messages.iter().any(|m| m.id == target.id && m.body == meant(body, m)));
            *self = match std::mem::take(self) {
                _ if applied => Self::Idle,
                Self::Editing { body, .. } => Self::Changed(Some(body)),
                _ => Self::Changed(None),
            };
        }
    }

    pub(super) fn submit(
        &mut self,
        selected: &Target,
        group: &str,
        channel: &str,
        messages: &[ChannelMessage],
    ) -> Option<GroupCommand> {
        if self.target() != Some(selected) {
            return None;
        }
        let message = messages.iter().find(|m| selected.matches(m))?;
        let group_id = group.to_owned();
        let channel_id = channel.to_owned();
        let message_id = selected.id.clone();
        let revision = selected.revision;
        let command = match self {
            Self::Editing { body, .. } => {
                *body = meant(body, message);
                if !valid(body) || *body == message.body {
                    return None;
                }
                GroupCommand::EditMessage {
                    group_id,
                    channel_id,
                    message_id,
                    revision,
                    body: body.clone(),
                }
            }
            Self::Confirming(_) => GroupCommand::DeleteMessage {
                group_id,
                channel_id,
                message_id,
                revision,
            },
            _ => return None,
        };
        *self = match std::mem::take(self) {
            Self::Editing { target, body, .. } => Self::Saving { target, body },
            _ => Self::Idle,
        };
        Some(command)
    }

    /// What happened to a change that the server has no message for any more, in the message box,
    /// with the text to rescue. True when the user has seen it.
    pub(super) fn notice(&mut self, ui: &mut Ui, here: Here) -> bool {
        let Self::Changed(lost) = self else {
            return false;
        };
        let (words, why) = match lost {
            Some(_) => (
                "Your edit wasn't saved",
                "The message changed or was deleted in the meantime.",
            ),
            None => (
                "The message wasn't deleted",
                "It changed in the meantime. Look at it again first.",
            ),
        };
        let shown = lost.as_ref();
        let shown = shown.map(|lost| here.names.mentions(here.group, lost));
        let copy = shown.as_ref().map(|shown| {
            let copy = CopyButton::new("Copy your text", shown).size(Size::Compact);
            let wide = copy.natural(ui);
            // Beside a call the words need the room.
            match ui.available_width() < 400.0 {
                true => (copy.icon_only(), composer::SMALL),
                false => (copy, wide),
            }
        });
        let room = composer::SMALL + copy.as_ref().map_or(0.0, |(_, wide)| wide + 4.0);
        let strip = composer::Strip {
            lead: composer::Lead::Icon(Icon::Warning, here.pal.amber),
            words,
            why: Some(why),
            said: None,
            more: None,
            room,
        };
        let done = strip.show(ui, here, |ui| {
            if let Some((copy, _)) = copy {
                copy.show(ui, here.pal);
            }
            let done = IconButton::new(Icon::Close, "Dismiss").size(composer::SMALL);
            done.show(ui, here.pal).clicked()
        });
        if done {
            self.cancel();
        }
        done
    }

    /// The field in place of the message that is being edited. `arrives` puts
    /// the cursor in it.
    pub(super) fn edit(
        &mut self,
        ui: &mut Ui,
        here: Here,
        names: &Directory,
        (message, arrives): (&ChannelMessage, bool),
        keeps: &mut Vec<Keep>,
    ) -> Option<Request> {
        let Self::Editing {
            target,
            body,
            picking,
        } = self
        else {
            return None;
        };
        let edge = if field::limit(body, "save").is_some() {
            here.pal.red
        } else {
            here.pal.border_strong
        };
        let around = egui::Frame::NONE
            .fill(here.pal.input)
            .stroke(egui::Stroke::new(1.0, edge))
            .corner_radius(crate::theme::CONTROL_RADIUS)
            .inner_margin(egui::Margin::symmetric(10, 0));
        let hint = match words_of_file(message) {
            Some(_) => "Say something about this file",
            None => "",
        };
        let field = Field {
            id: target.field(),
            name: "Edit message",
            hint,
            body: &mut *body,
            picking: &mut *picking,
            keeps: &mut *keeps,
            arrives,
        };
        // Its place in the list says nothing about how tall it can get.
        let room = vec2(ui.available_width(), COMPOSER_TALLEST + 2.0);
        let written = ui
            .allocate_ui(room, |ui| around.show(ui, |ui| field.show(ui, here, names)))
            .inner;
        let around = written.response.rect;
        let writing = (&mut *body, picking);
        let used = field::offer(ui, here, names, &written.inner, around, writing);
        keeps.extend(used);
        let wrong = field::limit(body, "save");
        let tidied = meant(body, message);
        let same = tidied == message.body;
        let mut save = written.inner.enter;
        let mut cancel = false;
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 4.0;
            let ready = valid(&tidied) && !same;
            let button = Button::neutral("Save").size(Size::Compact);
            save |= button.enabled(ready).show(ui, here.pal).clicked();
            let button = Button::ghost("Cancel").size(Size::Compact);
            cancel = button.shortcut("Esc").show(ui, here.pal).clicked();
            if let Some(wrong) = &wrong {
                ui.add_space(4.0);
                message_limit(ui, here.pal, wrong);
            }
        });
        if cancel || (save && same) {
            self.cancel();
            return None;
        }
        (save && valid(&tidied)).then(|| Request::Apply(target.clone()))
    }

    /// Asks before a message goes. Returns the deletion once the user agreed.
    pub(super) fn confirm(&mut self, ctx: &egui::Context, here: Here) -> Option<Request> {
        let Self::Confirming(target) = self else {
            return None;
        };
        let question = Confirm::new(
            "delete message",
            "Delete this message?",
            "It goes away for everyone, with its reactions and its file.",
            "Delete",
        );
        match question.danger().show(ctx, here.pal)? {
            Choice::Confirm => Some(Request::Apply(target.clone())),
            Choice::Cancel => {
                self.cancel();
                None
            }
        }
    }
}

/// What the message says with this text. With a file there may be no words.
fn meant(text: &str, message: &ChannelMessage) -> String {
    let body = tidy(text);
    match words_of_file(message) {
        Some(words) if body.trim().is_empty() => words,
        _ => body,
    }
}

#[cfg(test)]
mod tests {
    use super::super::{
        Conversation, State,
        tests::{open, reply},
    };
    use super::*;
    use clarity_protocol::GroupError;
    use std::time::Instant;
    use tokio::sync::oneshot;

    fn message() -> ChannelMessage {
        let c = open();
        let State::Ready { mut page, .. } = c.state else {
            panic!()
        };
        page.messages.pop().unwrap()
    }

    #[test]
    fn the_words_for_a_file_are_not_edited_and_come_back_without_others() {
        let mut m = message();
        m.author = "me".into();
        m.media = Some(clarity_protocol::Media::Available {
            kind: clarity_protocol::MediaKind::Voice,
            name: "Voice message.webm".into(),
            size: 9,
            milliseconds: 12_000,
            width: None,
            height: None,
            waveform: None,
            poster: false,
            expires_at: 9,
        });
        let words = "Voice message (0:12)";
        for (before, typed, sent) in [
            (words, "", None),
            (words, "About Saturday", Some("About Saturday")),
            ("About Saturday", " ", Some(words)),
        ] {
            m.body = before.into();
            let mut change = Change::Idle;
            change.start(&m, "me", true);
            let Change::Editing { target, body, .. } = &mut change else {
                panic!()
            };
            assert_eq!(body, if before == words { "" } else { before });
            *body = typed.into();
            let target = target.clone();
            let command = change.submit(&target, "group", "text", std::slice::from_ref(&m));
            let body = command.map(|command| match command {
                GroupCommand::EditMessage { body, .. } => body,
                _ => panic!(),
            });
            assert_eq!(body.as_deref(), sent);
        }
    }

    #[test]
    fn cancelled_changes_cannot_submit() {
        let m = message();
        for edit in [true, false] {
            let mut change = Change::Idle;
            change.start(&m, "test", edit);
            let target = change.target().unwrap().clone();
            change.cancel();
            assert!(change.idle());
            assert!(
                change
                    .submit(&target, "group", "text", std::slice::from_ref(&m))
                    .is_none()
            );
        }
    }

    #[test]
    fn escape_cancels_an_edit_but_never_one_that_is_being_saved() {
        let mut c = open();
        assert!(!c.change.escape());
        c.change = Change::editing(&message(), "edited text");
        let apply = Request::Apply(c.change.target().unwrap().clone());
        c.begin(apply, oneshot::channel().1).unwrap();
        assert!(c.change.escape());
        assert!(matches!(c.change, Change::Saving { .. }));
        c.finish(Err(GroupError::RateLimited), Instant::now());
        assert!(c.change.escape());
        assert!(c.change.idle());
    }

    #[test]
    fn only_versioned_own_messages_offer_controls() {
        let mut m = message();
        let mut change = Change::Idle;
        change.start(&m, "friend", true);
        assert!(change.idle());
        m.revision = None;
        change.start(&m, "test", false);
        assert!(change.idle());
    }

    #[test]
    fn unchanged_refresh_preserves_edits_but_removal_or_replacement_cancels() {
        let mut m = message();
        let mut change = Change::Idle;
        change.start(&m, "test", true);
        let Change::Editing { body, .. } = &mut change else {
            panic!()
        };
        *body = "new text".into();
        change.reconcile(std::slice::from_ref(&m));
        assert!(matches!(&change, Change::Editing{body,..} if body=="new text"));
        m.revision = Some(1);
        change.reconcile(std::slice::from_ref(&m));
        assert!(matches!(&change, Change::Changed(Some(text)) if text == "new text"));
        change.interrupted();
        assert!(matches!(change, Change::Changed(Some(_))));
        let mut delete = Change::Idle;
        delete.start(&m, "test", false);
        delete.reconcile(&[]);
        assert!(matches!(delete, Change::Changed(None)));
    }

    #[test]
    fn save_requires_a_valid_changed_body_and_preserves_composer() {
        let mut c = open();
        c.draft = "separate draft".into();
        c.change.start(&message(), "test", true);
        let apply = Request::Apply(c.change.target().unwrap().clone());
        assert!(c.begin(apply.clone(), oneshot::channel().1).is_none());
        for text in ["  ", "edited text"] {
            let Change::Editing { body, .. } = &mut c.change else {
                panic!()
            };
            *body = text.into();
            let cmd = c.begin(apply.clone(), oneshot::channel().1);
            if text.trim().is_empty() {
                assert!(cmd.is_none());
            } else {
                assert!(
                    matches!(cmd,Some(GroupCommand::EditMessage{revision:0,body,message_id,..}) if body==text && message_id=="old")
                );
            }
        }
        c.finish(reply(None), Instant::now());
        assert_eq!(c.draft, "separate draft");
        assert!(c.change.idle());
    }

    #[test]
    fn a_failed_save_or_lost_socket_reopens_the_edit() {
        let edited = |c: &Conversation| matches!(&c.change, Change::Editing { body, .. } if body == "edited text");
        for lost in [false, true] {
            let mut c = open();
            c.change = Change::editing(&message(), "edited text");
            let apply = Request::Apply(c.change.target().unwrap().clone());
            c.begin(apply.clone(), oneshot::channel().1).unwrap();
            assert!(matches!(c.change, Change::Saving { .. }));
            assert!(!c.change.idle());
            if lost {
                c.lost(Instant::now());
            } else {
                c.finish(Err(GroupError::RateLimited), Instant::now());
            }
            assert!(edited(&c));
            assert!(c.begin(Request::Read(None), oneshot::channel().1).is_some());
            c.finish(reply(None), Instant::now());
            assert!(edited(&c));
            // Saving again uses the same text and revision.
            assert!(c.begin(apply, oneshot::channel().1).is_some());
            c.finish(reply(None), Instant::now());
            assert!(c.change.idle());
        }
    }

    #[test]
    fn an_edit_saved_before_its_answer_was_lost_is_not_reported_as_cancelled() {
        let mut m = message();
        let mut change = Change::editing(&m, "edited text");
        change.interrupted();
        m.revision = Some(1);
        m.body = "edited text".into();
        change.reconcile(std::slice::from_ref(&m));
        assert!(change.idle());
        change.start(&m, "test", false);
        change.interrupted();
        assert!(change.idle());
    }

    #[test]
    fn deletion_needs_confirmation_and_conflict_only_retries_history() {
        let mut c = open();
        c.draft = "keep".into();
        let apply = Request::Apply(Target::own(&message(), "test").unwrap());
        assert!(c.begin(apply.clone(), oneshot::channel().1).is_none());
        c.change.start(&message(), "test", false);
        assert!(matches!(c.change, Change::Confirming(_)));
        assert!(
            matches!(c.begin(apply.clone(),oneshot::channel().1), Some(GroupCommand::DeleteMessage{revision:0,message_id,..}) if message_id=="old")
        );
        c.finish(Err(GroupError::Conflict), Instant::now());
        assert!(matches!(
            c.state,
            State::Retry {
                request: Request::Read(None),
                ..
            }
        ));
        assert!(c.begin(apply, oneshot::channel().1).is_none());
        assert_eq!(c.draft, "keep");
    }
}
