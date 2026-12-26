//! The roster as lists show it: the rail, the Home sidebar, Home and the
//! palette. Projections only. Nothing here changes or remembers anything.
use super::{
    CallModel, Groups, Pane, Place, channel_chat::Chats, channel_notifications::news, direct,
    group_voice::Phase, members::listed_in, place::texts,
};
use crate::{icons::Icon, names::Names, ui::Badge};
use clarity_protocol::{
    ChannelKind, DirectState, GroupChannel, GroupCommand, GroupMember, GroupSnapshot,
    NotificationMode,
};

/// How a conversation is marked when it has something new. There is this one
/// rule, so the rail, the sidebars, Home and the search always agree.
///
/// - Red counts what calls the user: a mention, a message request, and in a
///   direct message whatever its notification setting makes news. The rail
///   adds up exactly these.
/// - White counts anything else that is unread.
/// - A muted conversation counts in grey beside its bell, and adds to nothing.
fn mark(channel: &GroupChannel, calls: u32) -> Badge {
    let unread = channel.unread.unwrap_or_default();
    let mentions = channel.mentions.unwrap_or_default();
    match (channel.notification_mode, calls) {
        (Some(NotificationMode::Muted), _) => Badge::Muted { unread, mentions },
        (_, 0) => Badge::Unread(unread),
        (_, calls) => Badge::Mention(calls),
    }
}

/// The mark of a text channel in a group.
pub(super) fn channel_mark(channel: &GroupChannel) -> Badge {
    mark(channel, channel.mentions.unwrap_or_default())
}

/// What a mark adds to the red number in the rail.
fn calls(badge: Badge) -> u32 {
    match badge {
        Badge::Mention(count) => count,
        _ => 0,
    }
}

/// A group in the rail, or Home. Muted channels count for neither mark.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Tile {
    pub id: String,
    pub name: String,
    pub unread: bool,
    pub mentions: u32,
    /// What room is open there, such as "Mara has a room open".
    pub rooms: Option<String>,
}

impl Tile {
    /// A page in the rail that never has anything new.
    pub fn plain(name: &str) -> Self {
        Self {
            id: String::new(),
            name: name.into(),
            unread: false,
            mentions: 0,
            rooms: None,
        }
    }
}

/// A direct message in the Home sidebar.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DirectRow {
    pub group: String,
    pub peer: String,
    pub state: DirectState,
    pub badge: Badge,
    /// Text waits here that was never sent.
    pub draft: bool,
}

/// A conversation in the palette and on Home.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Conversation {
    pub group: String,
    pub channel: String,
    /// The channel, or None for a direct message.
    pub name: Option<String>,
    /// The group's name, or the friend code of the other person.
    pub context: String,
    pub unread: u32,
    pub badge: Badge,
}

impl Conversation {
    /// The quiet second line: which group, or that it is a direct message.
    pub fn place(&self) -> &str {
        match self.name {
            Some(_) => &self.context,
            None => "Direct message",
        }
    }
}

/// People in a voice channel, for "Happening now".
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LiveCall {
    pub group: String,
    pub group_name: String,
    pub channel: String,
    pub channel_name: String,
    /// Friend codes, without your own.
    pub people: Vec<String>,
}

/// What asking somebody for a conversation means.
pub const BOTH_AGREE: &str = "You can write once both of you agree.";

/// Where "Message" leads for a person.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Messaging {
    /// This direct message. While the other has not agreed to it, it says so.
    Open { id: String, state: DirectState },
    /// Nothing yet. This asks for one through a group both are in.
    Ask(GroupCommand),
    /// Nowhere. Direct messages need a group that both are in.
    Nowhere,
}

/// An archive opens only from the list of direct messages: nobody can write
/// in it, so it is no answer to "Message".
fn messaging(groups: &[GroupSnapshot], me: &str, code: &str) -> Messaging {
    let open = groups.iter().find_map(|group| {
        let direct = group.direct.as_ref().filter(|_| direct::listed(group))?;
        let writes = direct.peer == code && direct.state != DirectState::Archived;
        writes.then(|| Messaging::Open {
            id: group.id.clone(),
            state: direct.state.clone(),
        })
    });
    let ask = || {
        groups.iter().find_map(|group| {
            let member = group.members.iter().find(|m| m.code == code)?;
            direct::can_request(groups, me, member).then(|| {
                Messaging::Ask(GroupCommand::RequestDirect {
                    group_id: group.id.clone(),
                    code: code.to_owned(),
                })
            })
        })
    };
    open.or_else(ask).unwrap_or(Messaging::Nowhere)
}

/// The names of the groups that somebody else is in, too.
fn shared_with<'a>(groups: &'a [GroupSnapshot], code: &str) -> Vec<&'a str> {
    let theirs = |group: &&GroupSnapshot| {
        let mut others = group.members.iter().filter(|member| !member.blocked);
        group.direct.is_none() && others.any(|member| member.code == code)
    };
    let groups = groups.iter().filter(theirs);
    groups.map(|group| group.name.as_str()).collect()
}

fn tile(group: &GroupSnapshot) -> Tile {
    let marks = || texts(group).map(channel_mark);
    Tile {
        id: group.id.clone(),
        name: group.name.clone(),
        unread: marks().any(Badge::any),
        mentions: marks().map(calls).sum(),
        rooms: None,
    }
}

/// Home as the rail shows it, with `asking` others who wait there for an answer.
fn home(directs: &[DirectRow], asking: usize) -> Tile {
    let asking = u32::try_from(asking).unwrap_or(u32::MAX);
    let waiting = directs.iter().map(|row| calls(row.badge));
    let mentions = waiting.fold(asking, u32::saturating_add);
    let more = |row: &DirectRow| matches!(row.badge, Badge::Unread(1..));
    Tile {
        unread: mentions > 0 || directs.iter().any(more),
        mentions,
        ..Tile::plain("Home")
    }
}

fn direct_row(group: &GroupSnapshot, chats: &Chats) -> Option<DirectRow> {
    let direct = group.direct.as_ref()?;
    let channel = direct::channel(group);
    let badge = match direct.state {
        // It waits for an answer.
        DirectState::Incoming => Badge::Mention(1),
        _ => channel.map(direct_mark).unwrap_or_default(),
    };
    Some(DirectRow {
        group: group.id.clone(),
        peer: direct.peer.clone(),
        state: direct.state.clone(),
        badge,
        draft: channel.is_some_and(|c| chats.has_draft(&group.id, &c.id)),
    })
}

/// The mark of an open direct message.
fn direct_mark(channel: &GroupChannel) -> Badge {
    mark(channel, news(channel))
}

fn conversations(groups: &[GroupSnapshot]) -> Vec<Conversation> {
    let mut rows = Vec::new();
    for group in groups {
        let peer = match &group.direct {
            Some(_) if direct::channel(group).is_none() => continue,
            Some(direct) => Some(&direct.peer),
            None => None,
        };
        rows.extend(texts(group).map(|channel| Conversation {
            group: group.id.clone(),
            channel: channel.id.clone(),
            name: peer.is_none().then(|| channel.name.clone()),
            context: peer.unwrap_or(&group.name).clone(),
            unread: channel.unread.unwrap_or_default(),
            badge: match peer {
                Some(_) => direct_mark(channel),
                None => channel_mark(channel),
            },
        }));
    }
    rows.sort_by_key(|row| std::cmp::Reverse(row.unread));
    rows
}

/// `mine` is the call you are in. It knows best who else is in it, also while
/// the server can't be reached.
fn live_calls(groups: &[GroupSnapshot], me: &str, mine: Option<&CallModel>) -> Vec<LiveCall> {
    let mine = mine.filter(|call| call.phase != Phase::Joining);
    let mut calls = Vec::new();
    for group in groups
        .iter()
        .filter(|g| g.direct.is_none() && g.voice_enabled == Some(true))
    {
        for channel in group
            .channels
            .iter()
            .filter(|c| c.kind == ChannelKind::Voice)
        {
            let mine = mine.filter(|call| (&call.group, &call.channel) == (&group.id, &channel.id));
            let here = |member: &&GroupMember| match mine {
                Some(call) => {
                    !member.blocked && call.people.iter().any(|who| who.code == member.code)
                }
                None => listed_in(member, &channel.id),
            };
            let others = group.members.iter().filter(|member| member.code != me);
            let people: Vec<_> = others.filter(here).map(|m| m.code.clone()).collect();
            if !people.is_empty() {
                calls.push(LiveCall {
                    group: group.id.clone(),
                    group_name: group.name.clone(),
                    channel: channel.id.clone(),
                    channel_name: channel.name.clone(),
                    people,
                });
            }
        }
    }
    calls
}

impl Groups {
    /// The place on the groups screen as the title bar names it. None before
    /// the first list, when the names are not known.
    pub fn here(&self, names: Names) -> Option<(Icon, String)> {
        let roster = self.roster();
        let (group, pane) = match self.place()? {
            Place::Add => return Some((Icon::Plus, "Add a group".into())),
            Place::Invitation => return Some((Icon::Link, "Invitation".into())),
            Place::Direct { group } => {
                let direct = roster.group(group)?.direct.as_ref()?;
                return Some((Icon::Chat, names.of(&direct.peer).to_owned()));
            }
            Place::Group { group, pane } => (roster.group(group)?, pane),
        };
        let name = |id: &str| {
            let channel = group.channels.iter().find(|c| c.id == id)?;
            Some(channel.name.clone())
        };
        Some(match pane {
            Pane::Conversation(id) => (Icon::Hash, name(id)?),
            Pane::Empty => (Icon::People, group.name.clone()),
            Pane::Call => {
                let called = self.called.as_ref().map(|(_, channel)| channel.as_str());
                let called = self.voice.place().map(|(_, channel)| channel).or(called);
                let name = called.and_then(name);
                (Icon::Speaker, name.unwrap_or_else(|| "Call".into()))
            }
            Pane::Settings { .. } => (Icon::Settings, "Group settings".into()),
        })
    }

    /// Home. `asking` is how many wait there for an answer, besides message requests.
    pub fn home_tile(&self, asking: usize) -> Tile {
        home(&self.directs(), asking)
    }

    /// One per group, in the server's order.
    pub fn tiles(&self) -> Vec<Tile> {
        let roster = self.roster();
        roster
            .iter()
            .filter(|g| g.direct.is_none())
            .map(tile)
            .collect()
    }

    /// In the order of [`direct::inbox`].
    pub fn directs(&self) -> Vec<DirectRow> {
        let roster = self.roster();
        direct::inbox(&roster)
            .into_iter()
            .filter_map(|group| direct_row(group, &self.chats))
            .collect()
    }

    /// Everything the user can write in: the one they were last in, then
    /// the most unread first.
    pub fn conversations(&self) -> Vec<Conversation> {
        let mut rows = conversations(&self.roster());
        if let Some(open) = rows
            .iter()
            .position(|row| self.chats.showing(&row.group, &row.channel))
        {
            rows[..=open].rotate_right(1);
        }
        rows
    }

    /// Group calls with somebody else in them.
    pub fn live_calls(&self) -> Vec<LiveCall> {
        live_calls(&self.roster(), &self.me, self.call().as_ref())
    }

    /// How to write to somebody.
    pub fn messaging(&self, code: &str) -> Messaging {
        messaging(&self.roster(), &self.me, code)
    }

    /// "Weekend crew and Studio North": the groups you share with somebody.
    /// None if there is none.
    pub fn shared_with(&self, code: &str) -> Option<String> {
        let roster = self.roster();
        let groups = shared_with(&roster, code);
        (!groups.is_empty()).then(|| crate::names::list(&groups))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::groups::channel_notifications::tests::group as crew;
    use clarity_protocol::DirectConversation;

    fn channel(id: &str, unread: u32, mode: NotificationMode) -> GroupChannel {
        GroupChannel {
            id: id.into(),
            name: id.into(),
            unread: Some(unread),
            mentions: Some(unread / 2),
            notification_mode: Some(mode),
            ..crew().channels.remove(0)
        }
    }

    fn dm(id: &str, state: DirectState) -> GroupSnapshot {
        GroupSnapshot {
            id: id.into(),
            direct: Some(DirectConversation {
                peer: "friend".into(),
                name: Some("Sam".into()),
                state,
                ended_at: None,
            }),
            members: vec![],
            channels: vec![channel("messages", 3, NotificationMode::All)],
            ..crew()
        }
    }

    #[test]
    fn muted_channels_count_beside_their_bell_and_leave_the_rail_quiet() {
        let mut group = crew();
        group.channels = vec![channel("loud", 0, NotificationMode::All)];
        assert_eq!((tile(&group).unread, tile(&group).mentions), (false, 0));
        group
            .channels
            .push(channel("quiet", 8, NotificationMode::Muted));
        assert_eq!((tile(&group).unread, tile(&group).mentions), (false, 0));
        group
            .channels
            .push(channel("some", 4, NotificationMode::Mentions));
        assert_eq!((tile(&group).unread, tile(&group).mentions), (true, 2));
        let rows = conversations(&[group]);
        assert_eq!((rows[0].channel.as_str(), rows[0].unread), ("quiet", 8));
        let (unread, mentions) = (8, 4);
        assert_eq!(rows[0].badge, Badge::Muted { unread, mentions });
    }

    #[test]
    fn a_red_number_counts_what_calls_you_and_a_muted_conversation_only_counts() {
        let mode = |mode, unread, mentions| GroupChannel {
            mentions: Some(mentions),
            ..channel("c", unread, mode)
        };
        use NotificationMode::{All, Mentions, Muted};
        let quiet = Badge::Muted {
            unread: 3,
            mentions: 1,
        };
        for (unread, mentions, setting, in_a_group, in_a_direct_message) in [
            (0, 0, All, Badge::Unread(0), Badge::Unread(0)),
            (3, 0, All, Badge::Unread(3), Badge::Mention(3)),
            (3, 1, All, Badge::Mention(1), Badge::Mention(3)),
            (3, 0, Mentions, Badge::Unread(3), Badge::Unread(3)),
            (3, 1, Mentions, Badge::Mention(1), Badge::Mention(1)),
            (3, 1, Muted, quiet, quiet),
        ] {
            let channel = mode(setting, unread, mentions);
            assert_eq!(channel_mark(&channel), in_a_group, "{setting:?}");
            assert_eq!(direct_mark(&channel), in_a_direct_message, "{setting:?}");
        }
    }

    #[test]
    fn home_counts_exactly_the_red_marks_of_its_rows() {
        let row = |state, badge| DirectRow {
            group: "dm".into(),
            peer: "friend".into(),
            state,
            badge,
            draft: false,
        };
        let marks = |rows: &[DirectRow], requests| {
            let tile = home(rows, requests);
            (tile.unread, tile.mentions)
        };
        assert_eq!(marks(&[], 0), (false, 0));
        assert_eq!(marks(&[], 2), (true, 2));
        let quiet = row(DirectState::Active, Badge::Unread(4));
        assert_eq!(marks(std::slice::from_ref(&quiet), 0), (true, 0));
        let (unread, mentions) = (9, 2);
        for silent in [Badge::Unread(0), Badge::Muted { unread, mentions }] {
            let row = row(DirectState::Active, silent);
            assert_eq!(marks(&[row], 0), (false, 0), "{silent:?}");
        }
        let chats = Chats::default();
        let request = direct_row(&dm("dm", DirectState::Incoming), &chats);
        let request = request.expect("a direct message");
        assert_eq!(request.badge, Badge::Mention(1));
        let new = row(DirectState::Active, Badge::Mention(3));
        assert_eq!(marks(&[request, new, quiet], 1), (true, 5));
        for state in [DirectState::Outgoing, DirectState::Archived] {
            let row = direct_row(&dm("dm", state), &chats).expect("a direct message");
            assert_eq!(row.badge, Badge::None);
        }
    }

    #[test]
    fn only_open_direct_messages_are_conversations() {
        for (state, listed) in [
            (DirectState::Active, true),
            (DirectState::Archived, false),
            (DirectState::Incoming, false),
            (DirectState::Outgoing, false),
        ] {
            let groups = [dm("dm", state)];
            let rows = conversations(&groups);
            assert_eq!(!rows.is_empty(), listed);
            for row in rows {
                assert_eq!((row.name.as_deref(), &*row.context), (None, "friend"));
                assert_eq!(row.place(), "Direct message");
            }
        }
        let row = &conversations(&[crew()])[0];
        assert_eq!(row.name.as_deref(), Some("chat"));
        assert_eq!(row.place(), "test");
    }

    #[test]
    fn a_message_opens_what_is_there_and_asks_only_through_a_shared_group() {
        let state = |state: DirectState| Messaging::Open {
            id: "dm".into(),
            state,
        };
        for open in [
            DirectState::Active,
            DirectState::Incoming,
            DirectState::Outgoing,
        ] {
            let groups = [crew(), dm("dm", open.clone())];
            assert_eq!(messaging(&groups, "me", "friend"), state(open));
        }
        let ask = Messaging::Ask(GroupCommand::RequestDirect {
            group_id: crew().id,
            code: "friend".into(),
        });
        // Nobody writes in an archive, so this starts over.
        let ended = dm("dm", DirectState::Archived);
        for groups in [vec![crew()], vec![crew(), ended.clone()]] {
            assert_eq!(messaging(&groups, "me", "friend"), ask);
        }
        assert_eq!(messaging(&[ended], "me", "friend"), Messaging::Nowhere);
        // "hidden" is blocked.
        for code in ["stranger", "hidden", "me"] {
            assert_eq!(
                messaging(&[crew()], "me", code),
                Messaging::Nowhere,
                "{code}"
            );
        }
    }

    #[test]
    fn shared_groups_are_the_ones_both_are_in() {
        let mut other = crew();
        other.name = "Studio".into();
        other.members.retain(|member| member.code == "me");
        let groups = [crew(), other, dm("dm", DirectState::Active)];
        assert_eq!(shared_with(&groups, "friend"), ["test"]);
        assert_eq!(shared_with(&groups, "me"), ["test", "Studio"]);
        for code in ["stranger", "hidden"] {
            assert!(shared_with(&groups, code).is_empty(), "{code}");
        }
    }

    #[test]
    fn a_live_call_lists_others_who_show_themselves() {
        let mut group = crew();
        group.voice_enabled = Some(true);
        group.channels = vec![GroupChannel {
            kind: ChannelKind::Voice,
            ..channel("lounge", 0, NotificationMode::All)
        }];
        for member in &mut group.members {
            member.online = true;
            member.voice_channel_id = Some("lounge".into());
        }
        // "hidden" is blocked, so nobody learns that they are here.
        let live = |group: &GroupSnapshot| live_calls(std::slice::from_ref(group), "me", None);
        let calls = live(&group);
        assert_eq!(calls.len(), 1);
        assert_eq!(calls[0].people, ["friend"]);
        group.members[1].voice_channel_id = None;
        assert!(live(&group).is_empty());
        group.members[1].voice_channel_id = Some("lounge".into());
        group.voice_enabled = None;
        assert!(live(&group).is_empty());
    }
}
