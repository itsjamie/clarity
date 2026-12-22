//! Inline changes are separate from the unsent channel draft.
use super::{Request, valid};
use clarity_protocol::{ChannelMessage, GroupCommand};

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

    fn matches(&self, message: &ChannelMessage) -> bool {
        self.id == message.id && Some(self.revision) == message.revision
    }
}

/// Idle can edit or request deletion of a versioned post by this account.
/// Editing saves only a changed valid body. Confirming requires an explicit
/// second action. Cancel, submission and failure retire the editor. Refresh
/// preserves only an exact ID and revision, otherwise Changed requires
/// dismissal. No terminal states. The caller owns the pending request.
#[derive(Default)]
pub(super) enum Change {
    #[default]
    Idle,
    Editing {
        target: Target,
        body: String,
    },
    Confirming(Target),
    Changed,
}

impl Change {
    fn target(&self) -> Option<&Target> {
        match self {
            Self::Editing { target, .. } | Self::Confirming(target) => Some(target),
            _ => None,
        }
    }

    #[cfg(test)]
    pub(super) fn editing(message: &ChannelMessage, body: &str) -> Self {
        Self::Editing {
            target: Target::own(message, &message.author).expect("an editable message"),
            body: body.into(),
        }
    }

    pub(super) fn idle(&self) -> bool {
        matches!(self, Self::Idle)
    }

    pub(super) fn cancel(&mut self) {
        *self = Self::Idle;
    }

    fn start(&mut self, message: &ChannelMessage, account: &str, edit: bool) {
        if self.idle()
            && let Some(target) = Target::own(message, account)
        {
            *self = if edit {
                Self::Editing {
                    target,
                    body: message.body.clone(),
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
            *self = Self::Changed;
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
            Self::Editing { body, .. } if valid(body) && *body != message.body => {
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
        self.cancel();
        Some(command)
    }

    pub(super) fn notice(&mut self, ui: &mut egui::Ui) {
        if matches!(self, Self::Changed) {
            ui.label("The original message changed or left this page. Your change was cancelled.");
            if ui.button("Dismiss").clicked() {
                self.cancel();
            }
        }
    }

    pub(super) fn row(
        &mut self,
        ui: &mut egui::Ui,
        message: &ChannelMessage,
        account: &str,
        ready: bool,
    ) -> Option<Request> {
        let target = Target::own(message, account)?;
        if self.target() != Some(&target) {
            let enabled = ready && self.idle();
            ui.horizontal(|ui| {
                if ui
                    .add_enabled(enabled, egui::Button::new("Edit").small())
                    .clicked()
                {
                    self.start(message, account, true);
                }
                if ui
                    .add_enabled(enabled, egui::Button::new("Delete").small())
                    .clicked()
                {
                    self.start(message, account, false);
                }
            });
            return None;
        }
        let (label, enabled) = match self {
            Self::Editing { body, .. } => {
                ui.add(
                    egui::TextEdit::multiline(body)
                        .char_limit(1500)
                        .desired_rows(2)
                        .desired_width(f32::INFINITY),
                );
                ui.small(format!("{} / 1500 bytes", body.len()));
                ("Save edit", valid(body) && *body != message.body)
            }
            Self::Confirming(_) => {
                ui.label("Delete this message for everyone?");
                ("Confirm delete", true)
            }
            _ => return None,
        };
        ui.horizontal(|ui| {
            if ui
                .add_enabled(ready && enabled, egui::Button::new(label))
                .clicked()
            {
                return Some(Request::Apply(target));
            }
            if ui.button("Cancel").clicked() {
                self.cancel();
            }
            None
        })
        .inner
    }
}

#[cfg(test)]
mod tests {
    use super::super::{
        State,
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
        assert!(matches!(change, Change::Changed));
        let mut delete = Change::Idle;
        delete.start(&m, "test", false);
        delete.reconcile(&[]);
        assert!(matches!(delete, Change::Changed));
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
