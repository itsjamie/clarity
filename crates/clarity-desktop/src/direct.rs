//! Direct conversations are server projections. Pending requests have no
//! membership or history and never share ordinary group management controls.
use clarity_protocol::{ChannelKind, DirectState, GroupChannel, GroupMember, GroupSnapshot};

/// The account belongs to something on this server. Blocking by code and
/// managing the account need that.
pub(super) fn has_membership(groups: &[GroupSnapshot], actor: &str) -> bool {
    groups.iter().any(|group| match &group.direct {
        // Direct snapshots intentionally have no public member list.
        Some(direct) => matches!(direct.state, DirectState::Active | DirectState::Archived),
        None => group.members.iter().any(|member| member.code == actor),
    })
}

/// A request, or a conversation whose history can be opened.
pub(super) fn listed(group: &GroupSnapshot) -> bool {
    group
        .direct
        .as_ref()
        .is_some_and(|direct| match direct.state {
            DirectState::Incoming | DirectState::Outgoing => true,
            DirectState::Active => channel(group).is_some(),
            DirectState::Archived => archive(group).is_some(),
        })
}

/// One of the two asked, and the other has not answered.
pub(super) fn requested(group: &GroupSnapshot) -> bool {
    let state = group.direct.as_ref().map(|direct| &direct.state);
    matches!(state, Some(DirectState::Incoming | DirectState::Outgoing))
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

pub(super) fn archive_label(ended_at: Option<u64>) -> String {
    match ended_at.and_then(crate::dates::moment) {
        Some(moment) => format!("This conversation ended {moment}."),
        None => "This conversation has ended.".into(),
    }
}

/// Requests to answer, conversations, then what you wait for and what has
/// ended. Each part keeps the order of the server, which has the conversation
/// with the newest message first.
pub(super) fn inbox(groups: &[GroupSnapshot]) -> Vec<&GroupSnapshot> {
    let mut rows: Vec<_> = groups.iter().filter(|g| listed(g)).collect();
    rows.sort_by_key(|group| match group.direct.as_ref().map(|d| &d.state) {
        Some(DirectState::Incoming) => 0,
        Some(DirectState::Active) => 1,
        Some(DirectState::Outgoing) => 2,
        _ => 3,
    });
    rows
}

#[cfg(test)]
mod tests {
    use super::super::channel_chat::{Access, Chats};
    use super::*;
    use clarity_protocol::{DirectConversation, GroupRole};

    fn member(code: &str) -> GroupMember {
        GroupMember {
            code: code.into(),
            name: None,
            role: GroupRole::Member,
            blocked: false,
            online: false,
            voice_channel_id: None,
        }
    }

    fn listed_state(g: &GroupSnapshot) -> bool {
        let state = &g.direct.as_ref().unwrap().state;
        matches!(state, DirectState::Active | DirectState::Archived)
    }

    fn conversation(state: DirectState) -> GroupSnapshot {
        let mut g = GroupSnapshot {
            id: "dm".into(),
            name: String::new(),
            direct: Some(DirectConversation {
                peer: "friend".into(),
                name: None,
                state,
                ended_at: None,
            }),
            members: vec![],
            channels: vec![],
            bans: vec![],
            ban_names: None,
            invites: vec![],
            gifs: None,
            show_presence: false,
            show_voice: None,
            voice_enabled: None,
            media: None,
        };
        if listed_state(&g) {
            g.channels.push(GroupChannel {
                id: "messages".into(),
                name: "messages".into(),
                kind: ChannelKind::Text,
                unread: Some(3),
                mentions: Some(1),
                alert_revision: None,
                activity: None,
                notification_mode: Some(clarity_protocol::NotificationMode::All),
            });
        }
        g
    }

    #[test]
    fn requests_lead_then_conversations_as_the_server_sorts_them_then_the_rest() {
        let named = |id: &str, state| GroupSnapshot {
            id: id.into(),
            ..conversation(state)
        };
        let mut broken = named("broken", DirectState::Active);
        broken.channels.clear();
        let rows = [
            named("ended", DirectState::Archived),
            named("asked", DirectState::Outgoing),
            named("newest", DirectState::Active),
            broken,
            named("older", DirectState::Active),
            named("new", DirectState::Incoming),
        ];
        let ids: Vec<_> = inbox(&rows).iter().map(|row| row.id.as_str()).collect();
        assert_eq!(ids, ["new", "newest", "older", "asked", "ended"]);
    }

    #[test]
    fn archive_requires_fresh_selection_and_permits_new_consent() {
        let mut dm = conversation(DirectState::Active);
        let mut chats = Chats::default();
        chats.open("dm", "messages", Access::Writable);
        dm.direct.as_mut().unwrap().state = DirectState::Archived;
        dm.direct.as_mut().unwrap().ended_at = Some(60);
        let groups = vec![dm];
        chats.reconcile(&groups);
        assert!(!chats.showing("dm", "messages"));
        assert!(can_request(&groups, "me", &member("friend")));
        assert!(channel(&groups[0]).is_none());
        assert!(archive(&groups[0]).is_some());
        chats.open("dm", "messages", Access::Archive);
        chats.reconcile(&groups);
        assert!(chats.showing("dm", "messages"));
        assert!(has_membership(&groups, "me"));
        chats.reconcile(&[conversation(DirectState::Active)]);
        assert!(!chats.showing("dm", "messages"));
        // Long ago, so with its year in every time zone.
        assert!(archive_label(Some(86_400)).contains(", 1970 at "));
        assert_eq!(
            archive_label(Some(u64::MAX)),
            "This conversation has ended."
        );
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
        let mut groups = vec![
            conversation(DirectState::Incoming),
            conversation(DirectState::Outgoing),
        ];
        assert!(!has_membership(&groups, "me"));
        groups.push(conversation(DirectState::Active));
        assert!(has_membership(&groups, "me"));
        let ordinary = groups.last_mut().unwrap();
        ordinary.direct = None;
        ordinary.members.push(member("me"));
        assert!(has_membership(&groups, "me"));
        assert!(!has_membership(&groups, "other"));
    }

    #[test]
    fn direct_history_requires_an_active_unblocked_pair_and_one_text_channel() {
        let mut dm = conversation(DirectState::Active);
        assert_eq!(channel(&dm).unwrap().unread, Some(3));
        let mut chats = Chats::default();
        chats.open("dm", "messages", Access::Writable);
        chats.reconcile(std::slice::from_ref(&dm));
        assert!(chats.showing("dm", "messages"));
        dm.members.push(member("friend"));
        dm.members[0].blocked = true;
        chats.reconcile(std::slice::from_ref(&dm));
        assert!(!chats.showing("dm", "messages") && !listed(&dm));
        dm.members.clear();
        dm.channels[0].kind = ChannelKind::Voice;
        assert!(channel(&dm).is_none());
        dm.channels[0].kind = ChannelKind::Text;
        for state in [DirectState::Incoming, DirectState::Outgoing] {
            dm.direct.as_mut().unwrap().state = state;
            assert!(channel(&dm).is_none() && listed(&dm));
        }
    }
}
