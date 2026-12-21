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
            Some(direct) => direct.state == DirectState::Active,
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
            .any(|d| d.peer == member.code)
}

pub(super) fn channel(group: &GroupSnapshot) -> Option<&GroupChannel> {
    let [channel] = group.channels.as_slice() else {
        return None;
    };
    (matches!(group.direct.as_ref()?.state, DirectState::Active)
        && channel.kind == ChannelKind::Text
        && !group.members.iter().any(|member| member.blocked))
    .then_some(channel)
}

pub(super) fn show(
    ui: &mut egui::Ui,
    groups: &[GroupSnapshot],
    store: &Store,
    chat: &mut Chat,
    runtime: Option<&tokio::runtime::Handle>,
    primary: Option<[u8; 32]>,
    actor: &str,
) -> Option<GroupCommand> {
    let mut action = None;
    ui.separator();
    ui.heading("Direct messages");
    ui.small("Request a DM from a group's member list. Both people must agree before messaging. The server can read saved messages.");
    for group in groups {
        let Some(direct) = &group.direct else {
            continue;
        };
        let active = channel(group);
        if direct.state == DirectState::Active && active.is_none() {
            continue;
        }
        let peer = &direct.peer;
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
                        if let Some(channel) = active {
                            let selected = chat.selected(&channel.id);
                            if ui
                                .selectable_label(
                                    selected,
                                    channel_label("messages", channel.unread),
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
                    }
                }
            });
            if let Some(channel) = active
                && chat.selected(&channel.id)
            {
                chat.show(
                    ui,
                    store,
                    runtime,
                    primary,
                    actor,
                    channel.unread.unwrap_or_default() > 0,
                );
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
            });
        }
        g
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
