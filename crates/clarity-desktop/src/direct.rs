//! Direct conversations are server projections. Pending requests have no
//! membership or history and never share ordinary group management controls.
use super::{
    View,
    channel_chat::{Chat, channel_label},
    confirmed,
};
use clarity_identity::Store;
use clarity_protocol::{
    ChannelKind, DirectState, GroupChannel, GroupCommand, GroupMember, GroupReply, GroupSnapshot,
};

pub(super) fn has_membership(view: &View, actor: &str) -> bool {
    match view {
        View::Roster { groups, .. }
        | View::Refreshing { groups, .. }
        | View::Loaded(
            GroupReply::InviteCreated { groups, .. } | GroupReply::Snapshot { groups },
        ) => groups.iter().any(|group| match &group.direct {
            // Direct snapshots intentionally have no public member list.
            Some(direct) => matches!(direct.state, DirectState::Active | DirectState::Archived),
            None => group.members.iter().any(|member| member.code == actor),
        }),
        View::Loaded(GroupReply::Devices { .. }) => true,
        _ => false,
    }
}

pub(super) fn can_request(groups: &[GroupSnapshot], actor: &str, member: &GroupMember) -> bool {
    actor != member.code
        && !member.blocked
        && !groups
            .iter()
            .filter_map(|g| g.direct.as_ref())
            .any(|d| d.peer == member.code && d.state != DirectState::Archived)
}

pub(super) fn channel(group: &GroupSnapshot) -> Option<&GroupChannel> {
    text_channel(group, DirectState::Active)
}

pub(super) fn archive(group: &GroupSnapshot) -> Option<&GroupChannel> {
    text_channel(group, DirectState::Archived)
}

fn text_channel(group: &GroupSnapshot, expected: DirectState) -> Option<&GroupChannel> {
    let [channel] = group.channels.as_slice() else {
        return None;
    };
    (group.direct.as_ref()?.state == expected
        && channel.kind == ChannelKind::Text
        && !group.members.iter().any(|member| member.blocked))
    .then_some(channel)
}

fn archive_label(ended_at: Option<u64>) -> String {
    let Some(stamp) = ended_at
        .and_then(|s| i64::try_from(s).ok())
        .and_then(|s| time::OffsetDateTime::from_unix_timestamp(s).ok())
    else {
        return "Read-only archive".into();
    };
    format!(
        "Read-only archive · {} {:02}:{:02}:{:02} UTC",
        stamp.date(),
        stamp.hour(),
        stamp.minute(),
        stamp.second()
    )
}

pub(super) fn show(
    ui: &mut egui::Ui,
    groups: &[GroupSnapshot],
    store: &Store,
    chat: &mut Chat,
    runtime: Option<&tokio::runtime::Handle>,
    (primary, actor): (Option<[u8; 32]>, &str),
    jump: Option<&super::Jump>,
) -> Option<GroupCommand> {
    let mut action = None;
    ui.separator();
    ui.heading("Direct messages");
    ui.small("Request a DM from a group's member list. Both people must agree before messaging. The server can read saved messages.");
    for group in groups {
        let Some(direct) = &group.direct else {
            continue;
        };
        let history = channel(group).or_else(|| archive(group));
        if matches!(direct.state, DirectState::Active | DirectState::Archived) && history.is_none()
        {
            continue;
        }
        let peer = &direct.peer;
        if jump.is_some_and(|target| {
            target.group(&group.id)
                || channel(group).is_some_and(|c| target.channel(&group.id, &c.id))
        }) {
            ui.scroll_to_cursor(Some(egui::Align::Min));
        }
        ui.push_id(&group.id, |ui| {
            ui.horizontal_wrapped(|ui| {
                if let Some(name) = store.contacts.name_of(peer) {
                    ui.strong(name);
                }
                ui.monospace(peer);
                match direct.state {
                    DirectState::Incoming => {
                        ui.label("Wants to message you");
                        if ui.button("Accept DM").clicked() {
                            action = Some(GroupCommand::AcceptDirect {
                                id: group.id.clone(),
                            });
                        }
                        if ui.button("Decline").clicked() {
                            action = Some(GroupCommand::DismissDirect {
                                id: group.id.clone(),
                            });
                        }
                    }
                    DirectState::Outgoing => {
                        ui.label("Request sent");
                        if ui.button("Cancel request").clicked() {
                            action = Some(GroupCommand::DismissDirect {
                                id: group.id.clone(),
                            });
                        }
                    }
                    DirectState::Active => {
                        if let Some(channel) = history {
                            let selected = chat.selected(&channel.id);
                            if ui
                                .selectable_label(
                                    selected,
                                    channel_label("messages", channel.unread, channel.mentions),
                                )
                                .clicked()
                            {
                                chat.toggle(&group.id, &channel.id);
                                ui.ctx().request_repaint();
                            }
                        }
                        if confirmed(
                            ui,
                            "Block",
                            &format!("Block {peer} and hide this conversation"),
                        ) {
                            action = Some(GroupCommand::Block { code: peer.clone() });
                        }
                        let warning = format!(
                            "End DM with {peer}?\nYou lose access. They keep a read-only archive."
                        );
                        if confirmed(ui, "End DM", &warning) {
                            action = Some(GroupCommand::EndDirect { id: group.id.clone() });
                        }
                    }
                    DirectState::Archived => {
                        let label = archive_label(direct.ended_at);
                        if let Some(channel) = history {
                            let selected = chat.selected(&channel.id);
                            if ui.selectable_label(selected, &label).clicked() {
                                chat.toggle_archive(&group.id, &channel.id);
                                ui.ctx().request_repaint();
                            }
                        }
                        let warning = format!(
                            "Erase the remaining server history with {peer}?\n{label}\nThis cannot be undone."
                        );
                        if confirmed(ui, "Erase archive", &warning) {
                            action = Some(GroupCommand::EraseArchive { id: group.id.clone() });
                        }
                    }
                }
            });
            if let Some(channel) = history
                && chat.selected(&channel.id)
            {
                chat.show(ui, store, runtime, primary, actor, (group, channel));
            }
        });
    }
    action
}

#[cfg(test)]
mod tests {
    use super::*;
    use clarity_protocol::{DirectConversation, GroupRole};

    fn member(code: &str) -> GroupMember {
        GroupMember {
            code: code.into(),
            role: GroupRole::Member,
            blocked: false,
            online: false,
            voice_channel_id: None,
        }
    }

    fn conversation(state: DirectState) -> GroupSnapshot {
        let mut g = GroupSnapshot {
            id: "dm".into(),
            name: String::new(),
            direct: Some(DirectConversation {
                peer: "friend".into(),
                state,
                ended_at: None,
            }),
            members: vec![],
            channels: vec![],
            bans: vec![],
            invites: vec![],
            show_presence: false,
            show_voice: None,
            voice_enabled: None,
        };
        if g.direct.as_ref().unwrap().state == DirectState::Active {
            g.channels.push(GroupChannel {
                id: "messages".into(),
                name: "messages".into(),
                kind: ChannelKind::Text,
                unread: Some(3),
                mentions: Some(1),
                alert_revision: None,
                notification_mode: Some(clarity_protocol::NotificationMode::All),
            });
        }
        g
    }

    #[test]
    fn archive_requires_fresh_selection_and_permits_new_consent() {
        let mut dm = conversation(DirectState::Active);
        let mut chat = Chat::Closed;
        chat.toggle("dm", "messages");
        dm.direct.as_mut().unwrap().state = DirectState::Archived;
        dm.direct.as_mut().unwrap().ended_at = Some(60);
        let groups = vec![dm];
        chat.reconcile(&groups);
        assert!(matches!(chat, Chat::Closed));
        assert!(can_request(&groups, "me", &member("friend")));
        assert!(channel(&groups[0]).is_none());
        assert!(archive(&groups[0]).is_some());
        chat.toggle_archive("dm", "messages");
        chat.reconcile(&groups);
        assert!(chat.selected("messages"));
        assert!(has_membership(
            &View::Roster {
                groups,
                due: std::time::Instant::now(),
                held: None,
            },
            "me"
        ));
        chat.reconcile(&[conversation(DirectState::Active)]);
        assert!(matches!(chat, Chat::Closed));
        assert!(archive_label(Some(60)).contains("1970-01-01 00:01:00 UTC"));
        assert_eq!(archive_label(Some(u64::MAX)), "Read-only archive");
    }

    #[test]
    fn request_excludes_self_blocks_and_existing_pairs() {
        let mut friend = member("friend");
        assert!(can_request(&[], "me", &friend));
        assert!(!can_request(&[], "friend", &friend));
        for state in [
            DirectState::Incoming,
            DirectState::Outgoing,
            DirectState::Active,
        ] {
            let groups = [conversation(state)];
            assert!(!can_request(&groups, "me", &friend));
            assert!(can_request(&groups, "me", &member("other")));
        }
        friend.blocked = true;
        assert!(!can_request(&[], "me", &friend));
    }

    #[test]
    fn only_memberships_enable_account_actions() {
        let view = |groups| View::Roster {
            groups,
            due: std::time::Instant::now(),
            held: None,
        };
        let mut groups = vec![
            conversation(DirectState::Incoming),
            conversation(DirectState::Outgoing),
        ];
        assert!(!has_membership(&view(groups.clone()), "me"));
        groups.push(conversation(DirectState::Active));
        assert!(has_membership(&view(groups.clone()), "me"));
        let ordinary = groups.last_mut().unwrap();
        ordinary.direct = None;
        ordinary.members.push(member("me"));
        assert!(has_membership(&view(groups.clone()), "me"));
        assert!(!has_membership(&view(groups), "other"));
    }

    #[test]
    fn direct_history_requires_an_active_unblocked_pair_and_one_text_channel() {
        let mut dm = conversation(DirectState::Active);
        assert_eq!(channel(&dm).unwrap().unread, Some(3));
        let mut chat = Chat::Closed;
        chat.toggle("dm", "messages");
        chat.reconcile(std::slice::from_ref(&dm));
        assert!(chat.selected("messages"));
        dm.members.push(member("friend"));
        dm.members[0].blocked = true;
        chat.reconcile(std::slice::from_ref(&dm));
        assert!(matches!(chat, Chat::Closed));
        dm.members.clear();
        dm.channels[0].kind = ChannelKind::Voice;
        assert!(channel(&dm).is_none());
        dm.channels[0].kind = ChannelKind::Text;
        for state in [DirectState::Incoming, DirectState::Outgoing] {
            dm.direct.as_mut().unwrap().state = state;
            assert!(channel(&dm).is_none());
        }
    }
}
