//! Where the user is inside groups, and where they land when the server
//! takes that place away. Pure. `Groups` moves it and shows what it says.
use super::direct;
use crate::icons::Icon;
use clarity_identity::ChannelChoice;
use clarity_protocol::{ChannelKind, GroupChannel, GroupCommand, GroupRole, GroupSnapshot};
use std::collections::{BTreeMap, HashMap};

/// What the groups screen shows. Home, Friends, Settings and rooms leave it
/// alone, so coming back finds the same page.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Place {
    /// Join or create a group.
    Add,
    /// An invitation that somebody opened. `Groups` has it, with its code.
    Invitation,
    Group {
        group: String,
        pane: Pane,
    },
    /// A direct message. It keeps one id from the request to the saved archive.
    Direct {
        group: String,
    },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Pane {
    /// A text channel.
    Conversation(String),
    /// Show this channel's call if joined, or offer to join it.
    Voice(String),
    /// The group has no channels yet.
    Empty,
    Settings {
        section: Section,
        /// Where leaving the settings goes. Never settings again.
        back: Box<Pane>,
    },
}

/// One page of a group's settings.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Section {
    Overview,
    Channels,
    Members,
    Invitations,
    Banned,
    Danger,
}

impl Section {
    pub const ALL: [Self; 6] = [
        Self::Overview,
        Self::Channels,
        Self::Members,
        Self::Invitations,
        Self::Banned,
        Self::Danger,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Overview => "Overview",
            Self::Channels => "Channels",
            Self::Members => "Members",
            Self::Invitations => "Invitations",
            Self::Banned => "Banned",
            Self::Danger => "Danger zone",
        }
    }

    pub fn icon(self) -> Icon {
        match self {
            Self::Overview => Icon::Info,
            Self::Channels => Icon::Hash,
            Self::Members => Icon::People,
            Self::Invitations => Icon::PersonAdd,
            Self::Banned => Icon::Ban,
            Self::Danger => Icon::Warning,
        }
    }

    /// Members change nothing here except their own membership.
    pub fn open_to(self, role: GroupRole) -> bool {
        matches!(self, Self::Overview | Self::Danger)
            || matches!(role, GroupRole::Owner | GroupRole::Moderator)
    }
}

/// How many conversations the search offers to go back to, with the open one.
const RECENT: usize = 7;

/// The current place, the last channel selected in each group, and the
/// conversations that were open before. Only the selections are persisted.
///
/// ```text
/// any       --the user opens a page-->        that page     a notice disappears
/// Settings  --back-->                         the pane it was opened from
/// Voice     --the call is over-->             the last text channel if any
/// Group     --its channel is gone-->          the group's landing channel  *
/// Settings  --the role no longer fits-->      Overview                     *
/// Group     --the group is gone-->            nowhere                      *
/// Direct    --the conversation is gone-->     nowhere                      *
/// Direct    --the user blocks that person-->  nowhere
/// Empty     --a channel appears-->            the group's landing channel
/// any       --server, identity or account-->  nowhere
/// ```
///
/// * says why, once, unless the user's own command took it away. The notice
///   stays until the next page opens or it is dismissed.
///
/// A place opened before the first roster waits for it. A group's landing
/// channel is the last selection with matching ID and kind, then the first
/// text channel, first voice channel or `Pane::Empty`. Opening a voice pane
/// never joins. Settings and automatic returns leave the selection alone.
/// Nowhere means Home. The app goes there when the groups screen has no
/// place. No terminal state.
///
/// `recent` lists each conversation once, the latest first. One that is gone,
/// or whose person was blocked, is not in it. It is never saved.
#[derive(Default)]
pub(super) struct Places {
    place: Option<Place>,
    last: BTreeMap<String, ChannelChoice>,
    /// The chat beside a call and the way back from it, in memory only.
    chat: HashMap<String, String>,
    recent: Vec<Place>,
    notice: Option<String>,
}

impl Places {
    pub(super) fn restore(&mut self, channels: &BTreeMap<String, ChannelChoice>) {
        self.last.clone_from(channels);
        for (group, choice) in channels {
            if let ChannelChoice::Text(id) = choice {
                self.chat.insert(group.clone(), id.clone());
            }
        }
    }

    pub(super) fn choices(&self) -> &BTreeMap<String, ChannelChoice> {
        &self.last
    }

    pub(super) fn get(&self) -> Option<&Place> {
        self.place.as_ref()
    }

    /// The conversations opened last, the latest first.
    pub(super) fn recent(&self) -> &[Place] {
        &self.recent
    }

    pub(super) fn notice(&self) -> Option<&str> {
        self.notice.as_deref()
    }

    pub(super) fn dismiss(&mut self) {
        self.notice = None;
    }

    /// Something the user should know that keeps them where they are.
    pub(super) fn say(&mut self, notice: &str) {
        self.notice = Some(notice.to_owned());
    }

    /// The user blocked this person, so their conversation closes at once.
    pub(super) fn forget_direct(&mut self, groups: &[GroupSnapshot], peer: &str) {
        let theirs = |place: &Place| {
            let Place::Direct { group } = place else {
                return false;
            };
            groups.iter().any(|g| {
                g.id == *group && g.direct.as_ref().is_some_and(|direct| direct.peer == peer)
            })
        };
        self.recent.retain(|place| !theirs(place));
        if self.place.as_ref().is_some_and(theirs) {
            self.place = None;
        }
    }

    pub(super) fn open(&mut self, place: Place) {
        self.notice = None;
        if let Place::Group { group, pane } = &place {
            match pane {
                Pane::Conversation(id) => {
                    self.chat.insert(group.clone(), id.clone());
                    self.last
                        .insert(group.clone(), ChannelChoice::Text(id.clone()));
                }
                Pane::Voice(id) => {
                    self.last
                        .insert(group.clone(), ChannelChoice::Voice(id.clone()));
                }
                Pane::Settings { .. } | Pane::Empty => {}
            }
        }
        self.place = Some(place);
    }

    /// Settings open over the pane that is there, and change section in place.
    pub(super) fn open_settings(&mut self, group: &GroupSnapshot, section: Section) {
        let back = match self.place.take() {
            Some(Place::Group { group: id, pane }) if id == group.id => match pane {
                Pane::Settings { back, .. } => back,
                pane => Box::new(pane),
            },
            _ => Box::new(self.landing(group)),
        };
        self.open(Place::Group {
            group: group.id.clone(),
            pane: Pane::Settings { section, back },
        });
    }

    /// Goes back to the conversation from the call or the settings. False
    /// when there is nothing to go back from.
    pub(super) fn back(&mut self, groups: &[GroupSnapshot]) -> bool {
        let Some(Place::Group { group, pane }) = &self.place else {
            return false;
        };
        let pane = match pane {
            Pane::Settings { back, .. } => (**back).clone(),
            Pane::Voice(_) => {
                let Some(channel) = groups
                    .iter()
                    .find(|g| g.id == *group)
                    .and_then(|g| self.chat(g))
                else {
                    return false;
                };
                Pane::Conversation(channel.id.clone())
            }
            Pane::Conversation(_) | Pane::Empty => return false,
        };
        let group = group.clone();
        self.notice = None;
        self.place = Some(Place::Group { group, pane });
        true
    }

    /// Where opening a group goes.
    pub(super) fn landing(&self, group: &GroupSnapshot) -> Pane {
        let channel = self
            .last
            .get(&group.id)
            .and_then(|last| selected(group, last))
            .or_else(|| texts(group).next())
            .or_else(|| group.channels.first());
        match channel {
            Some(c) if c.kind == ChannelKind::Text => Pane::Conversation(c.id.clone()),
            Some(c) => Pane::Voice(c.id.clone()),
            None => Pane::Empty,
        }
    }

    pub(super) fn chat<'a>(&self, group: &'a GroupSnapshot) -> Option<&'a GroupChannel> {
        let last = self.chat.get(&group.id);
        texts(group)
            .find(|channel| last == Some(&channel.id))
            .or_else(|| texts(group).next())
    }

    /// Checks the place against a confirmed roster. `own` is the user's
    /// command this roster answers, if any.
    pub(super) fn reconcile(
        &mut self,
        old: &[GroupSnapshot],
        new: &[GroupSnapshot],
        me: &str,
        own: Option<&GroupCommand>,
    ) {
        // A group may be rejoined. Only a roster containing it can tell us
        // whether its saved channel still exists.
        self.last.retain(|id, channel| {
            new.iter()
                .find(|g| g.id == *id)
                .is_none_or(|g| g.direct.is_none() && selected(g, channel).is_some())
        });
        self.chat.retain(|id, channel| {
            new.iter()
                .any(|g| g.id == *id && g.direct.is_none() && texts(g).any(|c| c.id == *channel))
        });
        self.recent.retain(|place| exists(place, new));
        let Some(place) = self.place.take() else {
            return;
        };
        let (place, lost) = self.resolve(place, old, new, me);
        if let Some(place) = &place
            && exists(place, new)
        {
            self.recent.retain(|other| other != place);
            self.recent.insert(0, place.clone());
            self.recent.truncate(RECENT);
        }
        self.place = place;
        if let Some(lost) = lost
            && !own.is_some_and(gives_up)
        {
            self.notice = Some(lost);
        }
    }

    fn resolve(
        &self,
        place: Place,
        old: &[GroupSnapshot],
        new: &[GroupSnapshot],
        me: &str,
    ) -> (Option<Place>, Option<String>) {
        let id = match &place {
            Place::Add | Place::Invitation => return (Some(place), None),
            Place::Direct { group } | Place::Group { group, .. } => group.clone(),
        };
        let was = old.iter().find(|g| g.id == id);
        let Some(group) = new.iter().find(|g| g.id == id) else {
            return (None, Some(gone(&place, was)));
        };
        if group.direct.is_some() {
            return if direct::listed(group) {
                (Some(Place::Direct { group: id }), None)
            } else {
                (None, Some(gone(&Place::Direct { group: id }, was)))
            };
        }
        let Place::Group { pane, .. } = place else {
            return (None, Some(gone(&place, was)));
        };
        let (pane, lost) = self.resolve_pane(pane, was, group, me);
        (Some(Place::Group { group: id, pane }), lost)
    }

    fn resolve_pane(
        &self,
        pane: Pane,
        was: Option<&GroupSnapshot>,
        group: &GroupSnapshot,
        me: &str,
    ) -> (Pane, Option<String>) {
        match pane {
            Pane::Conversation(id) if !texts(group).any(|c| c.id == id) => {
                let name = was.and_then(|g| g.channels.iter().find(|c| c.id == id));
                let lost = match name {
                    Some(channel) => {
                        format!("You no longer have access to #{}.", channel.name)
                    }
                    None => "That channel is no longer available.".into(),
                };
                (self.landing(group), Some(lost))
            }
            Pane::Voice(id)
                if !group
                    .channels
                    .iter()
                    .any(|c| c.kind == ChannelKind::Voice && c.id == id) =>
            {
                (
                    self.landing(group),
                    Some("That voice channel is no longer available.".into()),
                )
            }
            Pane::Empty => (self.landing(group), None),
            Pane::Settings { section, back } => {
                // Nobody looks at the pane underneath, so it moves quietly.
                let back = Box::new(self.resolve_pane(*back, was, group, me).0);
                if section.open_to(role(group, me)) {
                    return (Pane::Settings { section, back }, None);
                }
                let section = Section::Overview;
                let lost = format!("Your role in {} changed.", group.name);
                (Pane::Settings { section, back }, Some(lost))
            }
            pane => (pane, None),
        }
    }

    /// The conversation above or below in the sidebar, around the ends. The
    /// groups screen lists a group's text channels. Every other sidebar, and
    /// a direct message, lists the direct messages.
    pub(super) fn neighbor(
        &self,
        groups: &[GroupSnapshot],
        in_group: bool,
        down: bool,
    ) -> Option<Place> {
        let group = match &self.place {
            Some(Place::Group { group, .. }) if in_group => groups.iter().find(|g| g.id == *group),
            _ => None,
        };
        let (rows, current): (Vec<Place>, _) = match group {
            Some(group) => {
                let id = group.id.clone();
                let place = |pane| Place::Group {
                    group: id.clone(),
                    pane,
                };
                (
                    texts(group)
                        .map(|c| place(Pane::Conversation(c.id.clone())))
                        .collect(),
                    self.chat(group)
                        .map(|c| place(Pane::Conversation(c.id.clone()))),
                )
            }
            None => (
                direct::inbox(groups)
                    .iter()
                    .map(|g| Place::Direct {
                        group: g.id.clone(),
                    })
                    .collect(),
                self.place.clone(),
            ),
        };
        let here = rows.iter().position(|row| Some(row) == current.as_ref());
        // From a call or the settings, the first step returns to the text.
        if let Some(i) = here
            && self.place.as_ref() != Some(&rows[i])
        {
            return rows.into_iter().nth(i);
        }
        let count = rows.len();
        let next = match here {
            Some(_) if count < 2 => return None,
            Some(i) if down => (i + 1) % count,
            Some(i) => (i + count - 1) % count,
            None if down => 0,
            None => count.checked_sub(1)?,
        };
        rows.into_iter().nth(next)
    }
}

fn selected<'a>(group: &'a GroupSnapshot, choice: &ChannelChoice) -> Option<&'a GroupChannel> {
    let (id, kind) = match choice {
        ChannelChoice::Text(id) => (id, ChannelKind::Text),
        ChannelChoice::Voice(id) => (id, ChannelKind::Voice),
    };
    group
        .channels
        .iter()
        .find(|c| c.id == *id && c.kind == kind)
}

/// Whether this is a conversation, and in the roster.
fn exists(place: &Place, groups: &[GroupSnapshot]) -> bool {
    match place {
        Place::Direct { group } => groups.iter().any(|g| g.id == *group && direct::listed(g)),
        Place::Group {
            group,
            pane: Pane::Conversation(channel),
        } => groups
            .iter()
            .any(|g| g.id == *group && texts(g).any(|c| c.id == *channel)),
        _ => false,
    }
}

pub(super) fn texts(group: &GroupSnapshot) -> impl Iterator<Item = &GroupChannel> {
    group
        .channels
        .iter()
        .filter(|channel| channel.kind == ChannelKind::Text)
}

/// What the account may do in a group. An account the roster does not list
/// there may do the least.
pub(super) fn role(group: &GroupSnapshot, me: &str) -> GroupRole {
    group
        .members
        .iter()
        .find(|member| member.code == me)
        .map_or(GroupRole::Member, |member| member.role)
}

fn gone(place: &Place, was: Option<&GroupSnapshot>) -> String {
    match (place, was) {
        (Place::Group { .. }, Some(group)) if group.direct.is_none() => {
            format!("You no longer have access to {}.", group.name)
        }
        (Place::Group { .. }, _) => "That group is no longer available.".into(),
        _ => "That conversation is no longer available.".into(),
    }
}

/// Losing a place to one of these is what the user asked for.
fn gives_up(command: &GroupCommand) -> bool {
    matches!(
        command,
        GroupCommand::Leave { .. }
            | GroupCommand::Delete { .. }
            | GroupCommand::DeleteChannel { .. }
            | GroupCommand::Transfer { .. }
            | GroupCommand::EndDirect { .. }
            | GroupCommand::EraseArchive { .. }
            | GroupCommand::DismissDirect { .. }
            | GroupCommand::Block { .. }
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::groups::channel_notifications::tests::group as crew;
    use clarity_protocol::{DirectConversation, DirectState};

    /// "g" is called test and has the text channel "c", called chat.
    fn channel(id: &str, kind: ChannelKind) -> GroupChannel {
        GroupChannel {
            id: id.into(),
            name: id.into(),
            kind,
            ..crew().channels.remove(0)
        }
    }

    fn with(channels: &[&str]) -> GroupSnapshot {
        GroupSnapshot {
            channels: channels
                .iter()
                .map(|id| channel(id, ChannelKind::Text))
                .collect(),
            ..crew()
        }
    }

    fn dm(id: &str, state: DirectState) -> GroupSnapshot {
        GroupSnapshot {
            id: id.into(),
            direct: Some(DirectConversation {
                peer: "friend".into(),
                name: None,
                state,
                ended_at: None,
            }),
            members: vec![],
            ..crew()
        }
    }

    fn conversation(channel: &str) -> Place {
        Place::Group {
            group: "g".into(),
            pane: Pane::Conversation(channel.into()),
        }
    }

    fn voice(channel: &str) -> Place {
        Place::Group {
            group: "g".into(),
            pane: Pane::Voice(channel.into()),
        }
    }

    fn settings(section: Section, back: Pane) -> Place {
        Place::Group {
            group: "g".into(),
            pane: Pane::Settings {
                section,
                back: Box::new(back),
            },
        }
    }

    fn at(place: Place) -> Places {
        let mut places = Places::default();
        places.open(place);
        places
    }

    #[test]
    fn a_group_opens_on_the_channel_last_open_there_or_its_first() {
        let group = with(&["a", "b"]);
        let mut places = Places::default();
        assert_eq!(places.landing(&group), Pane::Conversation("a".into()));
        places.open(conversation("b"));
        places.open(Place::Add);
        assert_eq!(places.landing(&group), Pane::Conversation("b".into()));
        let smaller = with(&["a"]);
        places.reconcile(&[group], std::slice::from_ref(&smaller), "me", None);
        assert_eq!(places.landing(&smaller), Pane::Conversation("a".into()));
        assert_eq!(places.landing(&with(&[])), Pane::Empty);
        assert_eq!(places.notice(), None, "nobody was looking at it");
    }

    #[test]
    fn a_saved_voice_channel_survives_leaving_and_is_checked_by_id_and_kind_on_return() {
        let channel_list = |channels: &[(&str, ChannelKind)]| GroupSnapshot {
            channels: channels
                .iter()
                .map(|(id, kind)| channel(id, *kind))
                .collect(),
            ..crew()
        };
        use ChannelKind::{Text, Voice};
        let group = channel_list(&[("a", Voice), ("news", Text), ("b", Voice), ("other", Text)]);
        let mut places = Places::default();
        places.restore(at(conversation("other")).choices());
        places.open(voice("b"));
        assert_eq!(places.chat(&group).unwrap().id, "other");
        assert!(places.back(std::slice::from_ref(&group)));
        assert_eq!(places.get(), Some(&conversation("other")));
        assert_eq!(places.landing(&group), Pane::Voice("b".into()));
        places.reconcile(std::slice::from_ref(&group), &[], "me", None);
        let mut later = Places::default();
        later.restore(places.choices());
        assert!(later.recent().is_empty());
        assert!(later.get().is_none());
        assert_eq!(later.landing(&group), Pane::Voice("b".into()));
        let changed = channel_list(&[("a", Voice), ("news", Text), ("b", Text)]);
        assert_eq!(later.landing(&changed), Pane::Conversation("news".into()));
        later.open(voice("b"));
        later.reconcile(&[group], &[changed], "me", None);
        assert_eq!(later.get(), Some(&conversation("news")));
        assert!(later.notice().is_some());
        let voices = channel_list(&[("a", Voice), ("c", Voice)]);
        later.reconcile(&[], std::slice::from_ref(&voices), "me", None);
        assert_eq!(later.get(), Some(&voice("a")));
        assert!(!later.back(&[voices]));
        later.reconcile(&[], &[with(&[])], "me", None);
        assert_eq!(later.landing(&with(&[])), Pane::Empty);
    }

    #[test]
    fn the_latest_conversations_are_remembered_once_each_and_only_while_they_exist() {
        let group = with(&["a", "b", "c", "d", "e", "f", "g", "h"]);
        let request = dm("dm", DirectState::Incoming);
        let roster = [group, request];
        let direct = Place::Direct { group: "dm".into() };
        let mut places = Places::default();
        let go = |places: &mut Places, place: Place| {
            places.open(place);
            places.reconcile(&roster, &roster, "me", None);
        };
        go(&mut places, conversation("a"));
        go(&mut places, direct.clone());
        go(&mut places, conversation("b"));
        // These are not conversations.
        go(&mut places, Place::Add);
        go(&mut places, settings(Section::Overview, Pane::Empty));
        go(&mut places, conversation("a"));
        let recent = [conversation("a"), conversation("b"), direct.clone()];
        assert_eq!(places.recent(), recent);
        // The channel of a direct message is that direct message.
        let by_channel = Place::Group {
            group: "dm".into(),
            pane: Pane::Conversation("chat".into()),
        };
        go(&mut places, by_channel);
        assert_eq!(places.recent()[0], direct);
        assert_eq!(places.recent().len(), 3);
        places.forget_direct(&roster, "friend");
        assert_eq!(places.recent(), &recent[..2]);
        places.reconcile(&roster, &[with(&["b"])], "me", None);
        assert_eq!(places.recent(), &recent[1..2]);
        for channel in ["a", "b", "c", "d", "e", "f", "g", "h"] {
            go(&mut places, conversation(channel));
        }
        assert_eq!(places.recent().len(), RECENT);
        assert_eq!(places.recent()[0], conversation("h"));
    }

    #[test]
    fn a_lost_channel_falls_back_in_the_group_and_explains_itself_once() {
        let (old, new) = (vec![with(&["a", "plans"])], vec![with(&["a"])]);
        let mut places = at(conversation("plans"));
        places.reconcile(&[], &old, "me", None);
        assert_eq!(places.notice(), None);
        places.reconcile(&old, &new, "me", None);
        assert_eq!(places.get(), Some(&conversation("a")));
        assert_eq!(
            places.notice(),
            Some("You no longer have access to #plans.")
        );
        places.dismiss();
        places.reconcile(&new, &new, "me", None);
        assert_eq!(places.notice(), None, "it is said once");
        places.reconcile(&new, &[with(&[])], "me", None);
        let empty = |pane| Place::Group {
            group: "g".into(),
            pane,
        };
        assert_eq!(places.get(), Some(&empty(Pane::Empty)));
        places.dismiss();
        places.reconcile(&[with(&[])], &[with(&["new"])], "me", None);
        assert_eq!(places.get(), Some(&conversation("new")));
        assert_eq!(places.notice(), None);
    }

    #[test]
    fn a_lost_group_or_conversation_leads_home_and_says_which() {
        let mut places = at(conversation("a"));
        places.reconcile(&[with(&["a"])], &[], "me", None);
        assert_eq!(places.get(), None);
        assert_eq!(places.notice(), Some("You no longer have access to test."));
        places.open(Place::Add);
        assert_eq!(places.notice(), None, "moving on answers it");

        let direct = Place::Direct { group: "dm".into() };
        for state in [
            DirectState::Incoming,
            DirectState::Outgoing,
            DirectState::Active,
            DirectState::Archived,
        ] {
            let mut places = at(direct.clone());
            let roster = [dm("dm", state)];
            places.reconcile(&[], &roster, "me", None);
            assert_eq!(places.get(), Some(&direct), "one id for its whole life");
            places.reconcile(&roster, &[], "me", None);
            assert_eq!(places.get(), None);
            assert_eq!(
                places.notice(),
                Some("That conversation is no longer available.")
            );
        }
    }

    #[test]
    fn what_the_user_gave_up_needs_no_explanation() {
        let id = || "g".to_owned();
        for command in [
            GroupCommand::Leave { group_id: id() },
            GroupCommand::Delete { group_id: id() },
        ] {
            let mut places = at(conversation("a"));
            places.reconcile(&[with(&["a"])], &[], "me", Some(&command));
            assert_eq!((places.get(), places.notice()), (None, None));
        }
        let delete = GroupCommand::DeleteChannel {
            group_id: id(),
            channel_id: "a".into(),
        };
        let mut places = at(conversation("a"));
        places.reconcile(&[with(&["a", "b"])], &[with(&["b"])], "me", Some(&delete));
        assert_eq!(places.get(), Some(&conversation("b")));
        assert_eq!(places.notice(), None);
        let mut places = at(conversation("a"));
        places.reconcile(&[with(&["a"])], &[], "me", Some(&GroupCommand::List));
        assert!(places.notice().is_some(), "a refresh gives nothing up");
        let roster = [dm("dm", DirectState::Active)];
        let direct = Place::Direct { group: "dm".into() };
        let mut places = at(direct.clone());
        places.forget_direct(&roster, "stranger");
        assert_eq!(places.get(), Some(&direct));
        places.forget_direct(&roster, "friend");
        assert_eq!((places.get(), places.notice()), (None, None));
    }

    #[test]
    fn a_place_opened_before_the_roster_waits_and_a_direct_message_is_recognized() {
        let mut places = at(Place::Group {
            group: "g".into(),
            pane: Pane::Empty,
        });
        places.reconcile(&[], &[with(&["a"])], "me", None);
        assert_eq!(places.get(), Some(&conversation("a")));
        let mut places = at(Place::Group {
            group: "dm".into(),
            pane: Pane::Conversation("c".into()),
        });
        places.reconcile(&[], &[dm("dm", DirectState::Active)], "me", None);
        assert_eq!(places.get(), Some(&Place::Direct { group: "dm".into() }));
        let mut places = at(conversation("a"));
        places.reconcile(&[], &[], "me", None);
        assert_eq!(places.notice(), Some("That group is no longer available."));
    }

    #[test]
    fn settings_return_to_the_pane_they_were_opened_from() {
        let mut group = with(&["a", "b"]);
        group.channels.push(channel("lounge", ChannelKind::Voice));
        group.members[0].role = GroupRole::Moderator;
        let mut places = at(conversation("b"));
        places.open_settings(&group, Section::Overview);
        places.open_settings(&group, Section::Channels);
        let back = Pane::Conversation("b".into());
        assert_eq!(
            places.get(),
            Some(&settings(Section::Channels, back.clone()))
        );
        assert!(places.back(std::slice::from_ref(&group)));
        assert_eq!(places.get(), Some(&conversation("b")));
        assert!(
            !places.back(&[]),
            "a conversation is not on top of anything"
        );
        let call = voice("lounge");
        places.open(call.clone());
        places.open_settings(&group, Section::Members);
        assert!(places.back(std::slice::from_ref(&group)));
        assert_eq!(places.get(), Some(&call));
        assert!(places.back(std::slice::from_ref(&group)));
        assert_eq!(places.get(), Some(&conversation("b")));
        // From elsewhere they sit on the group's own landing channel.
        places.open(Place::Add);
        places.open_settings(&group, Section::Overview);
        assert_eq!(
            places.get(),
            Some(&settings(Section::Overview, Pane::Voice("lounge".into())))
        );
        assert!(!at(Place::Add).back(&[]));
    }

    #[test]
    fn settings_a_role_lost_move_to_the_overview() {
        let member = with(&["a"]);
        let mut moderator = member.clone();
        moderator.members[0].role = GroupRole::Moderator;
        let mut places = at(conversation("a"));
        places.open_settings(&moderator, Section::Banned);
        let back = Pane::Conversation("a".into());
        places.reconcile(&[], std::slice::from_ref(&moderator), "me", None);
        assert_eq!(places.get(), Some(&settings(Section::Banned, back.clone())));
        places.reconcile(&[moderator], std::slice::from_ref(&member), "me", None);
        assert_eq!(places.get(), Some(&settings(Section::Overview, back)));
        assert_eq!(places.notice(), Some("Your role in test changed."));
        places.dismiss();
        // The channel underneath goes away without a word.
        places.reconcile(&[member], &[with(&["b"])], "me", None);
        let back = Pane::Conversation("b".into());
        assert_eq!(places.get(), Some(&settings(Section::Overview, back)));
        assert_eq!(places.notice(), None);
    }

    #[test]
    fn members_see_only_what_they_can_use() {
        let open = |role| {
            Section::ALL
                .into_iter()
                .filter(|s| s.open_to(role))
                .collect::<Vec<_>>()
        };
        assert_eq!(
            open(GroupRole::Member),
            [Section::Overview, Section::Danger]
        );
        assert_eq!(open(GroupRole::Moderator), Section::ALL);
        assert_eq!(open(GroupRole::Owner), Section::ALL);
        assert_eq!(role(&crew(), "stranger"), GroupRole::Member);
    }

    #[test]
    fn previous_and_next_walk_the_sidebar_that_is_shown() {
        let mut group = with(&["a", "b"]);
        group.channels.push(channel("lounge", ChannelKind::Voice));
        let roster = [
            group,
            dm("ended", DirectState::Archived),
            dm("active", DirectState::Active),
        ];
        let direct = |id: &str| Place::Direct { group: id.into() };
        let mut places = at(conversation("a"));
        for down in [true, false] {
            assert_eq!(
                places.neighbor(&roster, true, down),
                Some(conversation("b"))
            );
        }
        places.open(voice("lounge"));
        assert_eq!(
            places.neighbor(&roster, true, true),
            Some(conversation("a")),
            "the first step leaves the call view"
        );
        // Home shows the direct messages, whatever group is still open.
        assert_eq!(
            places.neighbor(&roster, false, true),
            Some(direct("active"))
        );
        assert_eq!(
            places.neighbor(&roster, false, false),
            Some(direct("ended"))
        );
        places.open(direct("ended"));
        assert_eq!(places.neighbor(&roster, true, true), Some(direct("active")));
        let one = at(conversation("a"));
        assert_eq!(one.neighbor(&[with(&["a"])], true, true), None);
        assert_eq!(Places::default().neighbor(&[], false, false), None);
    }
}
