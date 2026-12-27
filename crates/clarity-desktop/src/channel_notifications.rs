//! A local group mute overrides the acknowledged choices of its channels.
//! No event queue, previews, or private message bodies are persisted here.
use super::{Groups, direct, explanation};
use crate::{
    icons::Icon,
    theme::Palette,
    ui::{
        IconButton, MenuItem, Presence, Select, SettingsGroup, SettingsRow, keyed, menu,
        menu_heading, menu_separator, settings_switch,
    },
};
use clarity_identity::{Settings, Store};
use clarity_protocol::{ChannelKind, GroupChannel, GroupCommand, GroupSnapshot, NotificationMode};

const MODES: [NotificationMode; 3] = [
    NotificationMode::All,
    NotificationMode::Mentions,
    NotificationMode::Muted,
];

/// What is new in a conversation under its own setting. A muted one never has
/// news, and keeps its unread count.
pub(super) fn news(channel: &GroupChannel) -> u32 {
    if channel.kind != ChannelKind::Text {
        return 0;
    }
    match channel.notification_mode {
        Some(NotificationMode::All) => channel.unread.unwrap_or_default(),
        Some(NotificationMode::Mentions) => channel.mentions.unwrap_or_default(),
        Some(NotificationMode::Muted) | None => 0,
    }
}

fn look(mode: NotificationMode) -> (Icon, &'static str) {
    match mode {
        NotificationMode::All => (Icon::Bell, "All messages"),
        NotificationMode::Mentions => (Icon::At, "Mentions only"),
        NotificationMode::Muted => (Icon::BellOff, "Muted"),
    }
}

pub(super) fn channels(
    groups: &[GroupSnapshot],
) -> impl Iterator<Item = (&GroupSnapshot, &GroupChannel)> {
    groups
        .iter()
        .filter(|group| group.direct.is_none() || direct::channel(group).is_some())
        .flat_map(|group| {
            group
                .channels
                .iter()
                .filter(|channel| {
                    channel.kind == ChannelKind::Text && channel.notification_mode.is_some()
                })
                .map(move |channel| (group, channel))
        })
}

/// Recognizes a change of the setting of this conversation.
pub(super) fn changes(channel: &GroupChannel) -> impl Fn(&GroupCommand) -> bool {
    move |command| {
        matches!(command, GroupCommand::SetNotifications { channel_id, .. }
            if *channel_id == channel.id)
    }
}

fn change(group: &GroupSnapshot, channel: &GroupChannel, mode: NotificationMode) -> GroupCommand {
    GroupCommand::SetNotifications {
        group_id: group.id.clone(),
        channel_id: channel.id.clone(),
        mode,
    }
}

impl Groups {
    pub(super) fn group_muted(&self, prefs: &Settings, group: &str) -> bool {
        prefs
            .notification_rules
            .muted(&prefs.signaling_server, &self.me, group, None)
    }

    pub fn mute_group(&self, prefs: &mut Settings, group: &str, muted: bool) {
        prefs
            .notification_rules
            .set_muted(&prefs.signaling_server, &self.me, group, None, muted);
    }

    pub fn has_notification_choices(&self) -> bool {
        channels(&self.roster()).next().is_some()
    }

    /// The setting of every conversation in one place: a card for each group, and one for direct
    /// messages.
    pub fn notification_choices(
        &mut self,
        ui: &mut egui::Ui,
        pal: &Palette,
        store: &mut Store,
    ) -> bool {
        let roster = self.roster();
        let names = roster.names(store);
        let settings = &store.settings;
        let mut mute = None;
        let mut chosen = None;
        let groups = roster.iter().filter(|group| group.direct.is_none());
        let mut direct: Vec<_> = channels(&roster)
            .filter(|(g, _)| g.direct.is_some())
            .collect();
        for group in groups.map(Some).chain((!direct.is_empty()).then_some(None)) {
            let (title, key) = group.map_or(("Direct messages", "direct"), |g| {
                (g.name.as_str(), g.id.as_str())
            });
            let card: Vec<_> = match group {
                Some(group) => channels(std::slice::from_ref(group)).collect(),
                None => std::mem::take(&mut direct),
            };
            let running = |(_, channel): &(_, &GroupChannel)| self.task(changes(channel)).running();
            let list = SettingsGroup::new().title(title).key(key);
            list.busy(card.iter().any(running)).show(ui, pal, |ui| {
                let mut local =
                    |ui: &mut egui::Ui, voice: Option<&GroupChannel>, label: &str, sub: &str| {
                        let channel = voice.map(|v| v.id.as_str());
                        let muted = settings.notification_rules.muted(
                            &settings.signaling_server,
                            &self.me,
                            key,
                            channel,
                        );
                        if let Some(on) = settings_switch(ui, pal, label, sub, muted) {
                            mute = Some((key, channel.map(str::to_owned), on));
                        }
                    };
                if group.is_some() {
                    local(
                        ui,
                        None,
                        &format!("Mute {title}"),
                        "Silence this group on this device. Keep the channel choices below.",
                    );
                }
                for (group, channel) in card {
                    let error = self.task(changes(channel)).error();
                    let peer = group.direct.as_ref().map(|direct| names.of(&direct.peer));
                    let row = match peer {
                        Some(name) => SettingsRow::new(name).avatar(name, Presence::None),
                        None => SettingsRow::new(&channel.name).icon(Icon::Hash),
                    };
                    let label = match peer {
                        Some(name) => name.to_owned(),
                        None => format!("#{}", channel.name),
                    };
                    let modes = MODES.map(|mode| (mode, look(mode).1));
                    let picked = keyed(ui, &channel.id, |ui| {
                        row.wrong(error.map(explanation)).show(ui, pal, |ui| {
                            let select = Select::new(&label);
                            select.show(ui, pal, &modes, channel.notification_mode?)
                        })
                    });
                    if let Some(mode) = picked {
                        chosen = Some(change(group, channel, mode));
                    }
                }
                #[cfg(windows)]
                if let Some(group) = group {
                    for channel in group
                        .channels
                        .iter()
                        .filter(|c| c.kind == ChannelKind::Voice)
                    {
                        keyed(ui, &channel.id, |ui| {
                            local(
                                ui,
                                Some(channel),
                                &format!("Mute alerts in {}", channel.name),
                                "Voice channel. Call audio stays on.",
                            )
                        });
                    }
                }
            });
        }
        if let Some(command) = chosen {
            self.issue(command);
        }
        if let Some((group, voice, on)) = mute {
            let prefs = &mut store.settings;
            prefs.notification_rules.set_muted(
                &prefs.signaling_server,
                &self.me,
                group,
                voice.as_deref(),
                on,
            );
            return true;
        }
        false
    }

    /// What counts as new activity in one conversation, and an end to what is new.
    pub(super) fn notifications(
        &mut self,
        ui: &mut egui::Ui,
        pal: &Palette,
        group: &GroupSnapshot,
        channel: &GroupChannel,
        group_muted: bool,
    ) {
        // Nothing new comes to a conversation that is over.
        let over = direct::archive(group).is_some();
        let Some(mode) = channel.notification_mode.filter(|_| !over) else {
            return;
        };
        let (icon, description) = if group_muted {
            (Icon::BellOff, "This group is muted on this device")
        } else {
            look(mode)
        };
        let bell = IconButton::new(icon, "Notifications")
            .busy(self.task(changes(channel)).running())
            .show(ui, pal);
        ui.ctx()
            .accesskit_node_builder(bell.id, |node| node.set_description(description));
        let mut chosen = None;
        menu(ui, pal, &bell, |ui| {
            menu_heading(ui, pal, "Notifications");
            for next in MODES {
                let item = MenuItem::new(look(next).1).checked(next == mode);
                if item.show(ui, pal).clicked() && next != mode {
                    chosen = Some(next);
                }
            }
            menu_separator(ui, pal);
            if group.direct.is_none() {
                let label = if group_muted {
                    "Unmute group on this device"
                } else {
                    "Mute group on this device"
                };
                if MenuItem::new(label).show(ui, pal).clicked() {
                    self.intents.push(super::Intent::MuteGroup {
                        group: group.id.clone(),
                        muted: !group_muted,
                    });
                }
            }
            let unread = self.chats.can_mark_read(&group.id, channel);
            let read = MenuItem::new("Mark as read").enabled(unread);
            if read.show(ui, pal).clicked() {
                self.chats.mark_read(&group.id, channel);
            }
        });
        if let Some(mode) = chosen {
            self.issue(change(group, channel, mode));
        }
    }
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;
    use NotificationMode::*;
    use clarity_protocol::{DirectConversation, DirectState, GroupMember, GroupRole};

    pub(in crate::groups) fn group() -> GroupSnapshot {
        let member = |code: &str, blocked| GroupMember {
            code: code.into(),
            name: None,
            role: GroupRole::Member,
            blocked,
            online: false,
            voice_channel_id: None,
        };
        GroupSnapshot {
            id: "g".into(),
            name: "test".into(),
            direct: None,
            voice_enabled: None,
            media: None,
            show_presence: false,
            show_voice: None,
            bans: vec![],
            ban_names: None,
            invites: vec![],
            gifs: None,
            members: vec![
                member("me", false),
                member("friend", false),
                member("hidden", true),
            ],
            channels: vec![GroupChannel {
                id: "c".into(),
                name: "chat".into(),
                kind: ChannelKind::Text,
                unread: Some(100),
                mentions: Some(3),
                alert_revision: None,
                activity: None,
                notification_mode: Some(All),
            }],
        }
    }

    #[test]
    fn news_counts_each_matching_conversation_once() {
        let mut group = group();
        for (i, mode) in [Some(Muted), Some(Mentions), None].into_iter().enumerate() {
            let mut c = group.channels[0].clone();
            c.id = i.to_string();
            c.notification_mode = mode;
            group.channels.push(c);
        }
        let count = |g: &GroupSnapshot| {
            channels(std::slice::from_ref(g))
                .filter(|(_, c)| news(c) > 0)
                .count()
        };
        assert_eq!(count(&group), 2);
        assert_eq!(count(&group), 2);
        group.channels[2].mentions = Some(0);
        assert_eq!(count(&group), 1);
        group.channels[0].unread = Some(0);
        assert_eq!(count(&group), 0);
        assert_eq!(channels(&[group]).count(), 3);
    }

    #[test]
    fn a_conversation_that_has_not_begun_or_is_over_has_no_news() {
        let mut group = group();
        group.members.clear();
        for (state, count) in [
            (DirectState::Incoming, 0),
            (DirectState::Active, 1),
            (DirectState::Archived, 0),
        ] {
            group.direct = Some(DirectConversation {
                peer: "dm".into(),
                name: None,
                state,
                ended_at: None,
            });
            assert_eq!(channels(std::slice::from_ref(&group)).count(), count);
        }
    }
}
