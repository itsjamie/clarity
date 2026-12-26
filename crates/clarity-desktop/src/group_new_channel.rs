//! The sheet that names a new channel. The sidebar opens it, and so does the
//! page of a group without text channels, so that nobody has to go through
//! the group's settings for it.
use super::{Groups, Pane, Place, Section, Task, explanation, place::role};
use crate::{
    theme::Palette,
    ui::{Actions, Choice, Field, Sheet},
};
use clarity_protocol::{
    ChannelKind, GroupChannel, GroupCommand, GroupError, GroupSnapshot, MAX_GROUP_NAME_CHARS,
};

/// One new channel at a time.
///
/// ```text
/// Closed  --"Add a text channel" or the same for voice-->     Open
/// Open    --"Add channel"-->                                  Open    the command goes out
/// Open    --that command made the channel-->                  Closed  a text channel opens
/// Open    --cancelled | another page opens-->                 Closed  a command may still succeed
/// Open    --the group, or the right to change it, is gone-->  Closed
/// any     --server, identity or account-->                    Closed
/// ```
///
/// `Requests` knows how the command for the name in the field is doing. A
/// name that was changed since is a new entry: what the server says about the
/// older one neither shows here nor closes the sheet. No terminal state.
#[derive(Default)]
pub(super) enum NewChannel {
    #[default]
    Closed,
    Open {
        group: String,
        kind: ChannelKind,
        name: String,
    },
}

impl NewChannel {
    /// What "Add channel" sends. None without a name.
    fn command(&self) -> Option<GroupCommand> {
        let Self::Open { group, kind, name } = self else {
            return None;
        };
        let name = name.trim();
        (!name.is_empty()).then(|| GroupCommand::CreateChannel {
            group_id: group.clone(),
            name: name.to_owned(),
            kind: *kind,
        })
    }

    /// Checks a confirmed roster. `own` is the user's command behind it, if
    /// any. Returns where to go when that made a text channel.
    pub(super) fn reconcile(
        &mut self,
        old: &[GroupSnapshot],
        new: &[GroupSnapshot],
        me: &str,
        own: Option<&GroupCommand>,
    ) -> Option<Place> {
        let Self::Open { group: id, .. } = self else {
            return None;
        };
        let before = old.iter().find(|g| g.id == *id);
        let after = new.iter().find(|g| g.id == *id);
        let Some(group) = after.filter(|g| Section::Channels.open_to(role(g, me))) else {
            *self = Self::Closed;
            return None;
        };
        let Some(GroupCommand::CreateChannel { name, kind, .. }) = own else {
            return None;
        };
        if self.command().as_ref() != own {
            return None;
        }
        let known = |id: &str| before.is_some_and(|g| g.channels.iter().any(|c| c.id == id));
        let made = |c: &&GroupChannel| c.kind == *kind && c.name == *name && !known(&c.id);
        let channel = group.channels.iter().find(made)?;
        *self = Self::Closed;
        (*kind == ChannelKind::Text).then(|| Place::Group {
            group: group.id.clone(),
            pane: Pane::Conversation(channel.id.clone()),
        })
    }
}

#[cfg(any(test, debug_assertions))]
impl NewChannel {
    /// Types this.
    pub(super) fn demo_name(&mut self, text: &str) {
        if let Self::Open { name, .. } = self {
            *name = text.to_owned();
        }
    }
}

/// What opens the sheet, and its title.
pub(super) fn title(kind: ChannelKind) -> &'static str {
    match kind {
        ChannelKind::Text => "Add a text channel",
        ChannelKind::Voice => "Add a voice channel",
    }
}

/// Why the server didn't take the name of a channel or a group.
pub(super) fn trouble(error: GroupError) -> &'static str {
    match error {
        // Groups may share a name. Channels of one kind in a group may not.
        GroupError::Conflict => "There is already a channel with this name.",
        GroupError::LimitReached => "This group has as many channels as it can. Delete one first.",
        error => explanation(error),
    }
}

impl Groups {
    /// Asks for the name of a new channel.
    pub(super) fn add_channel(&mut self, group: &str, voice: bool) {
        self.dismiss_failure();
        self.new_channel = NewChannel::Open {
            group: group.to_owned(),
            kind: match voice {
                true => ChannelKind::Voice,
                false => ChannelKind::Text,
            },
            name: String::new(),
        };
    }

    pub(super) fn new_channel_sheet(&mut self, ctx: &egui::Context, pal: &Palette) {
        let asked = self.new_channel.command();
        let task = asked.map_or(Task::Idle, |command| self.task(|c| *c == command));
        let roster = self.roster();
        let NewChannel::Open { group, kind, name } = &mut self.new_channel else {
            return;
        };
        let about = match roster.group(group) {
            Some(group) => format!("Everyone in {} can use it.", group.name),
            None => String::new(),
        };
        let hint = match kind {
            ChannelKind::Text => "Such as plans",
            ChannelKind::Voice => "Such as Lounge",
        };
        let sheet = Sheet::new("new channel", title(*kind)).subtitle(&about);
        let out = sheet.show(ctx, pal, |ui| {
            Field::new("Channel name", name)
                .hint(hint)
                .limit(MAX_GROUP_NAME_CHARS)
                .error(task.error().map(trouble))
                .show(ui, pal);
            Actions::new("Add channel")
                .enabled(!name.trim().is_empty())
                .busy(task.running())
                .show(ui, pal)
        });
        if out.dismissed || out.inner == Some(Choice::Cancel) {
            self.new_channel = NewChannel::Closed;
            self.dismiss_failure();
        } else if out.inner == Some(Choice::Confirm)
            && let Some(command) = self.new_channel.command()
        {
            self.issue(command);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::groups::{Drive, Shown, channel_notifications::tests::group as crew, demo::Profile};
    use ChannelKind::{Text, Voice};
    use clarity_protocol::GroupRole;

    /// The user looks after "g", which has the text channel "chat".
    fn roster(more: &[(&str, ChannelKind)]) -> Vec<GroupSnapshot> {
        let mut group = crew();
        group.members[0].role = GroupRole::Moderator;
        for (name, kind) in more {
            group.channels.push(GroupChannel {
                id: format!("id of {name}"),
                name: (*name).into(),
                kind: *kind,
                ..group.channels[0].clone()
            });
        }
        vec![group]
    }

    fn naming(name: &str, kind: ChannelKind) -> NewChannel {
        NewChannel::Open {
            group: "g".into(),
            kind,
            name: name.into(),
        }
    }

    fn creates(name: &str, kind: ChannelKind) -> GroupCommand {
        GroupCommand::CreateChannel {
            group_id: "g".into(),
            name: name.into(),
            kind,
        }
    }

    fn open(sheet: &NewChannel) -> bool {
        matches!(sheet, NewChannel::Open { .. })
    }

    #[test]
    fn nothing_is_sent_without_a_name() {
        let sent = naming(" plans ", Voice).command();
        assert_eq!(sent, Some(creates("plans", Voice)));
        assert_eq!(naming("  ", Text).command(), None);
        assert_eq!(NewChannel::Closed.command(), None);
    }

    #[test]
    fn a_new_text_channel_opens_and_a_new_voice_channel_only_closes_the_sheet() {
        for (kind, leads) in [(Text, Some("id of plans")), (Voice, None)] {
            let mut sheet = naming("plans ", kind);
            let own = creates("plans", kind);
            let goes = sheet.reconcile(&roster(&[]), &roster(&[("plans", kind)]), "me", Some(&own));
            assert!(!open(&sheet));
            let expected = leads.map(|channel| Place::Group {
                group: "g".into(),
                pane: Pane::Conversation(channel.into()),
            });
            assert_eq!(goes, expected);
        }
    }

    #[test]
    fn only_the_channel_behind_the_users_command_closes_the_sheet() {
        let (old, new) = (roster(&[]), roster(&[("plans", Text)]));
        for (case, old, new, own) in [
            ("somebody else made it", &old, &new, None),
            ("not there yet", &old, &old, Some(creates("plans", Text))),
            (
                "it was there before",
                &new,
                &new,
                Some(creates("plans", Text)),
            ),
            (
                "the name changed since",
                &old,
                &new,
                Some(creates("plan", Text)),
            ),
            ("a voice channel", &old, &new, Some(creates("plans", Voice))),
        ] {
            let mut sheet = naming("plans", Text);
            assert_eq!(
                sheet.reconcile(old, new, "me", own.as_ref()),
                None,
                "{case}"
            );
            assert!(open(&sheet), "{case}");
        }
    }

    #[test]
    fn the_sheet_goes_with_the_group_and_the_right_to_change_it() {
        let mut member = roster(&[]);
        member[0].members[0].role = GroupRole::Member;
        for new in [vec![], member] {
            let mut sheet = naming("plans", Text);
            assert_eq!(sheet.reconcile(&roster(&[]), &new, "me", None), None);
            assert!(!open(&sheet));
        }
    }

    /// One frame of the app.
    fn show(groups: &mut Groups, profile: &Profile, shown: Shown) {
        let with = Drive {
            store: profile,
            runtime: None,
            shown,
            keys: true,
        };
        groups.drive(&egui::Context::default(), with);
    }

    /// What the user or the app does, and how.
    type Way = (&'static str, fn(&mut Groups, &Profile));

    #[test]
    fn the_sheet_goes_when_another_page_opens() {
        let profile = Profile::new("new-channel");
        let mut group = roster(&[("plans", Text)]);
        group[0].members[0].code = profile.code();
        let mut groups = Groups::connected(&profile, group);
        let ways: [Way; 5] = [
            ("another channel", |g, _| g.open_channel("g", "id of plans")),
            ("settings", |g, _| {
                g.open_group_settings("g", Section::Overview)
            }),
            ("another screen", |g, me| show(g, me, Shown::Elsewhere)),
            ("another account", |g, _| g.use_account(Some([2; 32]))),
            ("no access", |g, _| g.refused()),
        ];
        for (way, go) in ways {
            groups.open_group("g");
            show(&mut groups, &profile, Shown::Groups);
            groups.add_channel("g", false);
            show(&mut groups, &profile, Shown::Groups);
            assert!(open(&groups.new_channel), "{way}");
            go(&mut groups, &profile);
            assert!(!open(&groups.new_channel), "{way}");
        }
    }
}
