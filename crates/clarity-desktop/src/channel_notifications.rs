//! Notification controls render only acknowledged server projections. No
//! event queue, previews, or private message bodies are persisted here.
use super::direct;
use clarity_identity::Store;
use clarity_protocol::{ChannelKind, GroupChannel, GroupCommand, GroupSnapshot, NotificationMode};

fn attention(channel: &GroupChannel) -> bool {
    if channel.kind != ChannelKind::Text {
        return false;
    }
    match channel.notification_mode {
        Some(NotificationMode::All) => channel.unread.unwrap_or_default() > 0,
        Some(NotificationMode::Mentions) => channel.mentions.unwrap_or_default() > 0,
        Some(NotificationMode::Muted) | None => false,
    }
}

fn label(mode: NotificationMode) -> &'static str {
    match mode {
        NotificationMode::All => "All messages",
        NotificationMode::Mentions => "Mentions only",
        NotificationMode::Muted => "Muted",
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

pub(super) fn show(
    ui: &mut egui::Ui,
    groups: &[GroupSnapshot],
    store: &Store,
    editable: bool,
) -> Option<GroupCommand> {
    let count = channels(groups).filter(|(_, c)| attention(c)).count();
    if count > 0 {
        let noun = if count == 1 {
            "conversation"
        } else {
            "conversations"
        };
        ui.strong(format!("New activity in {count} {noun}"));
    }
    channels(groups).next()?;
    let mut action = None;
    ui.collapsing("Conversation notifications", |ui| {
        ui.small("Choose what counts as new activity. Muting keeps unread badges visible.");
        if !editable {
            ui.small("Refresh groups to change these settings.");
        }
        for (group, channel) in channels(groups) {
            let Some(mode) = channel.notification_mode else {
                continue;
            };
            ui.push_id(&channel.id, |ui| {
                ui.horizontal_wrapped(|ui| {
                    if attention(channel) {
                        ui.strong("New");
                    }
                    if let Some(dm) = &group.direct {
                        if let Some(name) = store.contacts.name_of(&dm.peer) {
                            ui.label(name);
                        }
                        ui.monospace(&dm.peer);
                    } else {
                        ui.label(format!("{} / #{}", group.name, channel.name));
                    }
                    ui.add_enabled_ui(editable, |ui| {
                        if let Some(next) = mode_picker(ui, mode) {
                            action = Some(GroupCommand::SetNotifications {
                                group_id: group.id.clone(),
                                channel_id: channel.id.clone(),
                                mode: next,
                            });
                        }
                    });
                });
            });
        }
    });
    action
}

fn mode_picker(ui: &mut egui::Ui, mode: NotificationMode) -> Option<NotificationMode> {
    use NotificationMode::*;
    let mut chosen = mode;
    egui::ComboBox::from_id_salt("notifications")
        .selected_text(label(mode))
        .show_ui(ui, |ui| {
            for next in [All, Mentions, Muted] {
                ui.selectable_value(&mut chosen, next, label(next));
            }
        });
    (chosen != mode).then_some(chosen)
}

fn peers<'a>(group: &'a GroupSnapshot, actor: &str) -> Vec<&'a str> {
    if let Some(dm) = &group.direct {
        return if actor != dm.peer && direct::channel(group).is_some() {
            vec![dm.peer.as_str()]
        } else {
            vec![]
        };
    }
    group
        .members
        .iter()
        .filter(|m| !m.blocked && m.code != actor)
        .map(|m| m.code.as_str())
        .collect()
}

fn suffix(draft: &str, code: &str) -> Option<String> {
    let pad = if draft.is_empty() || draft.ends_with(char::is_whitespace) {
        ""
    } else {
        " "
    };
    let text = format!("{pad}@{code} ");
    (draft.len() + text.len() <= super::channel_chat::MAX_MESSAGE_BYTES).then_some(text)
}

pub(super) fn picker(
    ui: &mut egui::Ui,
    group: &GroupSnapshot,
    actor: &str,
    contacts: &clarity_identity::Contacts,
    draft: &mut String,
    composer: &egui::Response,
) {
    let peers = peers(group, actor);
    if peers.is_empty() {
        return;
    }
    ui.menu_button("@ Mention", |ui| {
        for code in peers {
            let name = contacts
                .name_of(code)
                .map_or_else(|| code.to_owned(), |name| format!("{name} ({code})"));
            let text = suffix(draft, code);
            if ui
                .add_enabled(text.is_some(), egui::Button::new(name))
                .clicked()
                && let Some(text) = text
            {
                draft.push_str(&text);
                ui.close();
                composer.request_focus();
                if let Some(mut state) = egui::TextEdit::load_state(ui.ctx(), composer.id) {
                    let end = egui::text::CCursor::new(draft.chars().count());
                    state
                        .cursor
                        .set_char_range(Some(egui::text::CCursorRange::one(end)));
                    state.store(ui.ctx(), composer.id);
                }
            }
        }
    });
}
#[cfg(test)]
pub(super) mod tests {
    use super::*;
    use NotificationMode::*;
    use clarity_protocol::{DirectConversation, DirectState, GroupMember, GroupRole};

    pub(in crate::groups) fn group() -> GroupSnapshot {
        let member = |code: &str, blocked| GroupMember {
            code: code.into(),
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
            show_presence: false,
            show_voice: None,
            bans: vec![],
            invites: vec![],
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
                notification_mode: Some(All),
            }],
        }
    }

    #[test]
    fn attention_counts_each_matching_conversation_once() {
        let mut group = group();
        for (i, mode) in [Some(Muted), Some(Mentions), None].into_iter().enumerate() {
            let mut c = group.channels[0].clone();
            c.id = i.to_string();
            c.notification_mode = mode;
            group.channels.push(c);
        }
        let count = |g: &GroupSnapshot| {
            channels(std::slice::from_ref(g))
                .filter(|(_, c)| attention(c))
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
    fn mention_candidates_exclude_self_blocks_and_pending_requests() {
        let mut g = group();
        assert_eq!(peers(&g, "me"), ["friend"]);
        g.members.clear();
        g.direct = Some(DirectConversation {
            peer: "dm".into(),
            state: DirectState::Incoming,
            ended_at: None,
        });
        assert!(peers(&g, "me").is_empty());
        g.direct.as_mut().unwrap().state = DirectState::Active;
        assert_eq!(peers(&g, "me"), ["dm"]);
        assert!(peers(&g, "dm").is_empty());
        g.direct.as_mut().unwrap().state = DirectState::Archived;
        assert!(peers(&g, "me").is_empty());
        assert!(channels(&[g]).next().is_none());
    }

    #[test]
    fn mention_suffix_keeps_full_tokens_separate_within_byte_limit() {
        let code = "clr-ABCD-EFGH";
        assert_eq!(suffix("hi", code).as_deref(), Some(" @clr-ABCD-EFGH "));
        assert_eq!(suffix("hi\n", code).as_deref(), Some("@clr-ABCD-EFGH "));
        assert!(suffix(&"a".repeat(3056), code).is_some());
        assert!(suffix(&"a".repeat(3057), code).is_none());
    }
}
