//! Home: what is going on, and what to do next.

use std::time::{Duration, Instant};

use clarity_protocol::{DirectState, GroupCommand, HostedRoom, SharingState};
use egui::{Margin, Ui};

use crate::chrome::room_state;
use crate::friends::{Answer, friend_request, origin};
use crate::groups::{Connection, Conversation, DirectRow, Groups, LiveCall, explanation};
use crate::home_sidebar::presence_of;
use crate::icons::Icon;
use crate::left_room::LeftRoom;
use crate::names::{self, Names};
use crate::page::page_column;
use crate::room::{Caller, FEW, FULL};
use crate::settings::unsaved;
use crate::state::{AppState, JoinRequest, Role, Screen, Tone as LinkTone};
use crate::theme::Palette;
use crate::ui::{
    Badge, Button, NavRow, Presence, SettingsRow, Size, Tone, answered, banner, banner_actions,
    describe, keyed, live_pill, paused_pill, settings_block, settings_group, settings_link,
    settings_skeleton,
};

/// What Home shows, read once a frame, so that its parts and the line under
/// its title agree.
struct Glance {
    /// Who asks to come into your room, and whether they can.
    door: Vec<JoinRequest>,
    entry: Entry,
    /// Message requests.
    messages: Vec<DirectRow>,
    /// Codes of people who want to be friends.
    friends: Vec<String>,
    /// Your own rooms that are open without you.
    left: Vec<LeftRoom>,
    /// Friends' open rooms, with the name of whose they are.
    rooms: Vec<(String, HostedRoom)>,
    calls: Vec<LiveCall>,
    /// Conversations with something new. Muted ones are not among them.
    unread: Vec<Conversation>,
}

impl Glance {
    fn new(state: &AppState, groups: &Groups) -> Self {
        let roster = groups.roster();
        let rooms = state.hosted_rooms(roster.names(&state.store));
        let mut messages = groups.directs();
        messages.retain(|row| row.state == DirectState::Incoming);
        let mut unread = groups.conversations();
        unread.retain(|row| row.badge.any());
        // What is meant for you comes before what a whole channel reads.
        unread.sort_by_key(|row| row.name.is_some() && !matches!(row.badge, Badge::Mention(_)));
        Self {
            door: state.at_the_door().to_vec(),
            entry: Entry::of(state),
            messages,
            friends: state.friend_requests().map(str::to_owned).collect(),
            left: state.left_rooms.open(Instant::now()).cloned().collect(),
            rooms: rooms
                .map(|(name, room)| (name.to_owned(), room.clone()))
                .collect(),
            calls: groups.live_calls(),
            unread,
        }
    }

    /// Somebody waits for an answer.
    fn waits(&self) -> bool {
        !(self.door.is_empty() && self.messages.is_empty() && self.friends.is_empty())
    }

    /// Something goes on.
    fn happens(&self) -> bool {
        !(self.left.is_empty() && self.rooms.is_empty() && self.calls.is_empty())
    }

    fn quiet(&self) -> bool {
        !self.waits() && !self.happens() && self.unread.is_empty()
    }
}

/// Whether somebody can come into your room right now.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Entry {
    Free,
    Full,
    /// The room lost the server, so no answer reaches anybody.
    Unreachable,
}

impl Entry {
    fn of(state: &AppState) -> Self {
        match state.session.hosting() {
            Some(view) if view.offline() => Self::Unreachable,
            Some(view) if view.full() => Self::Full,
            _ => Self::Free,
        }
    }
}

/// Home starts with a Summary of up to eight unread conversations. Show
/// more and Show fewer toggle between Summary and Expanded (all). Neither
/// is terminal. Leaving Home resets the list. The roster owns the rows.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum UnreadList {
    #[default]
    Summary,
    Expanded,
}

impl UnreadList {
    fn toggle(&mut self) {
        *self = match self {
            Self::Summary => Self::Expanded,
            Self::Expanded => Self::Summary,
        };
    }
}

/// What a click asks for. It happens after the page is drawn, because the
/// names on it are borrowed.
enum Act {
    /// Let somebody into your room, or not.
    Door {
        peer_id: String,
        admit: bool,
    },
    /// See all of those who ask to come into your room.
    ShowDoor,
    Friend(Answer, String),
    AcceptMessages(String),
    DeclineMessages(String),
    GoBack(LeftRoom),
    CloseLeft(LeftRoom),
    JoinRoom(String),
    JoinCall {
        group: String,
        channel: String,
    },
    Open(Conversation),
    ToggleUnread,
    OwnRoom,
    CreateRoom,
    UseCode,
    AddFriend,
    AddGroup,
}

pub fn home(ui: &mut Ui, pal: &Palette, state: &mut AppState, groups: &mut Groups) {
    let glance = Glance::new(state, groups);
    let line = quiet_line(&glance, state, groups);
    let mut act = None;
    page_column(ui, pal, "Home", line, |ui| {
        came_back(ui, pal, state);
        unsaved(ui, pal, state);
        #[cfg(any(windows, test))]
        crate::updates::notice(ui, pal, state);
        groups.banners(ui, pal, Margin::ZERO);
        // The groups may already say the same about the server.
        let told = matches!(
            groups.connection(),
            Connection::Retrying | Connection::Refused | Connection::BadAddress
        );
        if !told {
            friends_connection(ui, pal, state);
        }
        name_notice(ui, pal, state);
        let roster = groups.roster();
        let names = roster.names(&state.store);
        let asking = names.with_listed(&state.presence_view.request_names);
        let clicks = [
            waiting(ui, pal, &glance, groups, asking),
            happening(ui, pal, &glance, (state, groups), names),
            unread(ui, pal, &glance, (state, groups), names),
            start(
                ui,
                pal,
                state,
                groups,
                !glance.waits() && glance.left.is_empty(),
            ),
        ];
        act = clicks.into_iter().flatten().next();
    });
    match act {
        Some(Act::Door { peer_id, admit }) => state.answer_request(peer_id, admit),
        Some(Act::ShowDoor) => {
            state.room.all_requests = true;
            state.go(Screen::Room);
        }
        Some(Act::Friend(answer, code)) => answer.give(state, code),
        // The answer opens the conversation, or says there why it failed.
        Some(Act::AcceptMessages(id)) => {
            groups.issue(GroupCommand::AcceptDirect { id: id.clone() });
            groups.open_direct(&id);
            state.go(Screen::Groups);
        }
        Some(Act::DeclineMessages(id)) => groups.issue(GroupCommand::DismissDirect { id }),
        Some(Act::GoBack(room)) => state.go_back(room),
        Some(Act::CloseLeft(room)) => state.left_rooms.close(room),
        Some(Act::JoinRoom(url)) => state.join_room(url),
        Some(Act::JoinCall { group, channel }) => state.join_call(group, channel),
        Some(Act::ToggleUnread) => state.home_unread.toggle(),
        Some(Act::Open(item)) => {
            match item.name {
                Some(_) => groups.open_channel(&item.group, &item.channel),
                None => groups.open_direct(&item.group),
            }
            state.go(Screen::Groups);
        }
        Some(Act::OwnRoom) => state.go(Screen::Room),
        Some(Act::CreateRoom) => state.open_create(),
        Some(Act::UseCode) => state.open_join(),
        Some(Act::AddFriend) => state.open_friend_form(),
        Some(Act::AddGroup) => {
            groups.open_add();
            state.go(Screen::Groups);
        }
        None => {}
    }
}

/// Says that nothing is going on, once that is known.
fn quiet_line(glance: &Glance, state: &AppState, groups: &Groups) -> &'static str {
    let known = state.presence_view.link.connected()
        && matches!(
            groups.connection(),
            Connection::Ready | Connection::NotEnabled
        );
    if !glance.quiet() || !known {
        ""
    } else if !state.session.is_none() || groups.call().is_some() {
        "Nothing else is going on. Open rooms, other calls and new messages show up here."
    } else if state.store.contacts.is_empty() && groups.tiles().is_empty() {
        "Your friends' rooms, calls and messages will appear here."
    } else {
        "It's quiet right now. Open rooms, calls and new messages show up here."
    }
}

/// Why nobody knows what friends are doing.
pub fn friends_connection(ui: &mut Ui, pal: &Palette, state: &mut AppState) {
    let Some((tone, sentence)) = state.presence_view.link.trouble() else {
        return;
    };
    let (tone, action) = match tone {
        LinkTone::Good | LinkTone::Pending => (Tone::Warning, Some("Try now")),
        LinkTone::Bad => (Tone::Error, None),
    };
    let now = banner(ui, pal, tone, sentence, action);
    if now.is_some_and(|now| now.clicked()) {
        state.presence_view.hurry = true;
    }
}

/// Clarity ended by a fault, and opened again by itself.
fn came_back(ui: &mut Ui, pal: &Palette, state: &mut AppState) {
    const WORDS: &str = "Clarity Share had a problem and opened again by itself. If you were in a \
                         call or a room, join it again.";
    if state.came_back
        && banner(ui, pal, Tone::Info, WORDS, Some("OK")).is_some_and(|ok| ok.clicked())
    {
        state.came_back = false;
    }
}

/// Names used to stay on the device. Whoever chose one back then reads once
/// that this has changed.
fn name_notice(ui: &mut Ui, pal: &Palette, state: &mut AppState) {
    let Some(name) = state.name_to_explain() else {
        return;
    };
    let sentence = format!("Friends and people in your groups now see your name, {name}.");
    let actions = ["OK", "Change name"];
    let [ok, change] = banner_actions(ui, pal, Tone::Info, &sentence, actions);
    if ok || change {
        state.knows_name_shows();
    }
    if change {
        state.open_name_field();
    }
}

/// Who stands at the door of your room, then message requests, then friend
/// requests.
fn waiting(
    ui: &mut Ui,
    pal: &Palette,
    glance: &Glance,
    groups: &Groups,
    names: Names,
) -> Option<Act> {
    if !glance.waits() {
        return None;
    }
    let mut act = None;
    settings_group(ui, pal, Some("Waiting for you"), |ui| {
        act = door(ui, pal, glance, groups, names);
        for row in &glance.messages {
            let click = message_request(ui, pal, groups, names, row);
            act = click.or(act.take());
        }
        for code in &glance.friends {
            let answer = friend_request(ui, pal, groups, names, code);
            act = answer
                .map(|answer| Act::Friend(answer, code.clone()))
                .or(act.take());
        }
    });
    act
}

/// The people who ask to come into your room, with the answers that the room
/// has for them. When there are many, one row that leads to the list there.
fn door(ui: &mut Ui, pal: &Palette, glance: &Glance, groups: &Groups, names: Names) -> Option<Act> {
    if glance.door.len() > FEW {
        let title = format!("{} people want to join your room", glance.door.len());
        let row = SettingsRow::new(&title).washed(Icon::PersonAdd, pal.text);
        let show = keyed(ui, "the door", |ui| {
            row.show(ui, pal, |ui| {
                let show = Button::primary("Show").about("who wants to join");
                show.show(ui, pal).clicked()
            })
        });
        return show.then_some(Act::ShowDoor);
    }
    let mut act = None;
    for request in &glance.door {
        let answer = join_request(ui, pal, groups, names, request, glance.entry);
        act = answer
            .map(|admit| Act::Door {
                peer_id: request.peer_id.clone(),
                admit,
            })
            .or(act.take());
    }
    act
}

/// Returns whether to let them in.
fn join_request(
    ui: &mut Ui,
    pal: &Palette,
    groups: &Groups,
    names: Names,
    request: &JoinRequest,
    entry: Entry,
) -> Option<bool> {
    let caller = Caller::new(request, names);
    let detail = caller.detail();
    let Caller { name, code, friend } = caller;
    let title = format!("{name} wants to join your room");
    let sub = match code {
        _ if entry == Entry::Full => FULL.to_owned(),
        _ if friend => "Friend".to_owned(),
        Some(code) => origin(groups, code),
        None => Caller::UNKNOWN.to_owned(),
    };
    let code = code.filter(|_| !friend && entry != Entry::Full);
    keyed(ui, ("at the door", &request.peer_id), |ui| {
        let words = SettingsRow::new(&title).sub(&sub);
        let words = words.code(code.unwrap_or_default());
        let words = words.avatar(name, Presence::None);
        words.show(ui, pal, |ui| {
            let button = Button::neutral("Decline").about(name).hint(&detail);
            let button = button.enabled(entry != Entry::Unreachable);
            let no = answered(&button.show(ui, pal));
            let button = Button::primary("Let in").about(name).hint(&detail);
            let yes = answered(&button.enabled(entry == Entry::Free).show(ui, pal));
            (yes || no).then_some(yes)
        })
    })
}

fn message_request(
    ui: &mut Ui,
    pal: &Palette,
    groups: &Groups,
    names: Names,
    row: &DirectRow,
) -> Option<Act> {
    let name = names.known(&row.peer).unwrap_or("Somebody");
    let id = &row.group;
    let accept = GroupCommand::AcceptDirect { id: id.clone() };
    let decline = GroupCommand::DismissDirect { id: id.clone() };
    let accepting = groups.task(|c| *c == accept).running();
    let declining = groups.task(|c| *c == decline).running();
    let answer = groups.task(|c| *c == accept || *c == decline);
    let failed = answer.error().map(explanation);
    let title = format!("{name} wants to message you");
    // The same person can also ask to be friends, with buttons of the same names.
    let what = format!("messages from {name}");
    let sub = origin(groups, &row.peer);
    keyed(ui, ("message request", id), |ui| {
        let words = SettingsRow::new(&title).sub(&sub).code(&row.peer);
        let words = words.avatar(names.of(&row.peer), Presence::None);
        words.wrong(failed).show(ui, pal, |ui| {
            let button = Button::neutral("Decline").about(&what).busy(declining);
            let no = answered(&button.enabled(!accepting).show(ui, pal));
            let button = Button::primary("Accept").about(&what).busy(accepting);
            let yes = answered(&button.enabled(!declining).show(ui, pal));
            match (no, yes) {
                (true, _) => Some(Act::DeclineMessages(id.clone())),
                (_, true) => Some(Act::AcceptMessages(id.clone())),
                _ => None,
            }
        })
    })
}

/// Your room that is open without you, friends' open rooms, and group calls with somebody in them.
fn happening(
    ui: &mut Ui,
    pal: &Palette,
    glance: &Glance,
    (state, groups): (&AppState, &Groups),
    names: Names,
) -> Option<Act> {
    if !glance.happens() {
        return None;
    }
    let mine = groups.call().map(|call| (call.group, call.channel));
    let mut act = None;
    settings_group(ui, pal, Some("Happening now"), |ui| {
        for room in &glance.left {
            act = left_room(ui, pal, room).or(act.take());
        }
        for (name, room) in &glance.rooms {
            let title = format!("{name}'s room");
            let sub = match room.sharing_state {
                SharingState::Idle => room_state(room),
                SharingState::Live | SharingState::Paused => here(room),
            };
            let row = SettingsRow::new(&title).sub(&sub);
            let row = row.avatar(name, Presence::Online);
            let join = keyed(ui, ("room", &room.room_id), |ui| {
                row.show(ui, pal, |ui| {
                    sharing_pill(ui, pal, room);
                    Button::neutral(state.way_in(room))
                        .about(&title)
                        .show(ui, pal)
                        .clicked()
                })
            });
            if join {
                act = Some(Act::JoinRoom(room.viewer_url.clone()));
            }
        }
        for call in &glance.calls {
            let place = (call.group.clone(), call.channel.clone());
            let here = mine.as_ref() == Some(&place);
            let title = who_is_where(call, names, here);
            let label = if here { "Open" } else { "Join" };
            let row = SettingsRow::new(&title).sub(&call.group_name);
            let row = row.washed(Icon::Speaker, pal.green);
            let join = keyed(ui, ("call", &place), |ui| {
                row.show(ui, pal, |ui| {
                    let join = Button::neutral(label).about(&call.channel_name);
                    join.show(ui, pal).clicked()
                })
            });
            if join {
                let (group, channel) = place;
                act = Some(Act::JoinCall { group, channel });
            }
        }
    });
    act
}

/// The way back into a room of yours, and how long there is one.
fn left_room(ui: &mut Ui, pal: &Palette, room: &LeftRoom) -> Option<Act> {
    let now = Instant::now();
    // The number changes with the next full second.
    let part = room.closes_at.saturating_duration_since(now).subsec_nanos();
    ui.ctx()
        .request_repaint_after(Duration::from_nanos(part.max(1).into()));
    let sub = format!("It closes in {} without you.", room.closes_in(now));
    let row = SettingsRow::new("Your room is still open").sub(&sub);
    let row = row.washed(Icon::ShareScreen, pal.green);
    keyed(ui, ("left", &room.room_id), |ui| {
        row.show(ui, pal, |ui| {
            let close = answered(&Button::neutral("Close room").show(ui, pal));
            let back = Button::primary("Go back").about("to your room");
            match (close, answered(&back.show(ui, pal))) {
                (true, _) => Some(Act::CloseLeft(room.clone())),
                (_, true) => Some(Act::GoBack(room.clone())),
                _ => None,
            }
        })
    })
}

/// "5 here", with whoever shares.
pub fn here(room: &HostedRoom) -> String {
    format!("{} here", room.viewer_count.saturating_add(1))
}

/// Whether a screen is shared in a room, the way calls say it too.
pub fn sharing_pill(ui: &mut Ui, pal: &Palette, room: &HostedRoom) {
    match room.sharing_state {
        SharingState::Live => {
            live_pill(ui, pal);
        }
        SharingState::Paused => {
            paused_pill(ui, pal);
        }
        SharingState::Idle => {}
    }
}

/// "Mara and Dan are in Lounge", and "with you" if you are there, too.
fn who_is_where(call: &LiveCall, names: Names, with_you: bool) -> String {
    let name = |code: &String| names.known(code).unwrap_or(code).to_owned();
    let people: Vec<String> = call.people.iter().map(name).collect();
    let people: Vec<&str> = people.iter().map(String::as_str).collect();
    let verb = if people.len() == 1 { "is" } else { "are" };
    let who = match people.as_slice() {
        [one, two, rest @ ..] if rest.len() > 1 => {
            format!("{one}, {two} and {} others", rest.len())
        }
        few => names::list(few),
    };
    let with = if with_you { " with you" } else { "" };
    format!("{who} {verb} in {}{with}", call.channel_name)
}

/// Conversations with something new.
fn unread(
    ui: &mut Ui,
    pal: &Palette,
    glance: &Glance,
    (state, groups): (&AppState, &Groups),
    names: Names,
) -> Option<Act> {
    const SUMMARY_SIZE: usize = 8;
    let known = groups.loaded();
    // On its way. When it failed, the banner says so.
    let coming = !known && groups.connection() == Connection::Connecting;
    if !coming && glance.unread.is_empty() {
        return None;
    }
    let mut act = None;
    settings_group(ui, pal, Some("Unread"), |ui| {
        if coming {
            return settings_skeleton(ui, pal, 3);
        }
        for (index, item) in glance.unread.iter().enumerate() {
            // Keep the button in place so Tab leads to the first new row.
            if index == SUMMARY_SIZE {
                let expanded = state.home_unread == UnreadList::Expanded;
                let more = glance.unread.len() - SUMMARY_SIZE;
                let label = match (expanded, more) {
                    (true, _) => "Show fewer conversations".to_owned(),
                    (false, 1) => "Show 1 more conversation".to_owned(),
                    (false, _) => format!("Show {more} more conversations"),
                };
                let icon = if expanded {
                    Icon::ArrowUp
                } else {
                    Icon::ArrowDown
                };
                let clicked = settings_block(ui, pal, |ui| {
                    let button = Button::ghost(&label).icon(icon).full_width().show(ui, pal);
                    describe(&button, |node| node.set_expanded(expanded));
                    button.clicked()
                });
                if clicked {
                    act = Some(Act::ToggleUnread);
                }
                if !expanded {
                    break;
                }
            }
            let row = |name| {
                NavRow::new(name)
                    .size(Size::Large)
                    .unread(true)
                    .badge(item.badge)
                    .subtitle(item.place())
                    .id_salt((&item.group, &item.channel))
            };
            let row = match item.name.as_deref() {
                Some(name) => row(name).icon(Icon::Hash),
                None => {
                    let name = names.of(&item.context);
                    row(name).avatar(name, presence_of(state, groups, &item.context))
                }
            };
            if settings_link(ui, pal, row).clicked() {
                act = Some(Act::Open(item.clone()));
            }
        }
    });
    act
}

/// Always here, so that nobody has to look for it. It is all there is when
/// nothing is going on. `leads` says that nothing above it matters more.
fn start(
    ui: &mut Ui,
    pal: &Palette,
    state: &AppState,
    groups: &Groups,
    leads: bool,
) -> Option<Act> {
    let alone = state.store.contacts.is_empty();
    // Only a list that arrived can say that there are no groups.
    let no_groups = groups.loaded() && groups.tiles().is_empty();
    let keys = format!("{} N", crate::theme::mod_key());
    let create = match leads {
        true => Button::primary("Create a room"),
        false => Button::neutral("Create a room"),
    };
    let neutral = Button::neutral;
    // One room at a time, so the open one takes the place of a new one.
    let share = match state.session.role() {
        Role::Hosting(_) => (
            Icon::ShareScreen,
            "Your room is open",
            "Send its link to whoever should see your screen.",
            neutral("Go to your room"),
            Act::OwnRoom,
        ),
        _ => (
            Icon::ShareScreen,
            "Share your screen",
            "Choose who can watch, then pick a screen or window.",
            create.shortcut(&keys),
            Act::CreateRoom,
        ),
    };
    let mut rows = vec![
        share,
        (
            Icon::Link,
            "Got an invitation?",
            "Paste an invitation to a room or group.",
            neutral("Join with a link or code"),
            Act::UseCode,
        ),
    ];
    if alone {
        rows.push((
            Icon::PersonAdd,
            "Bring your friends",
            "Use their friend code to see when they're online.",
            neutral("Add a friend"),
            Act::AddFriend,
        ));
    }
    if no_groups {
        rows.push((
            Icon::People,
            "Talk as a group",
            "Create or join a group for chats and calls.",
            neutral("Add a group"),
            Act::AddGroup,
        ));
    }
    let mut chosen = None;
    settings_group(ui, pal, Some("Start something"), |ui| {
        for (icon, title, sub, button, act) in rows {
            let row = SettingsRow::new(title).sub(sub).washed(icon, pal.text);
            let clicked = keyed(ui, title, |ui| {
                row.show(ui, pal, |ui| button.show(ui, pal).clicked())
            });
            if clicked {
                chosen = Some(act);
            }
        }
    });
    chosen
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unread_summary_expands_and_collapses() {
        let mut list = UnreadList::default();
        assert_eq!(list, UnreadList::Summary);
        list.toggle();
        assert_eq!(list, UnreadList::Expanded);
        list.toggle();
        assert_eq!(list, UnreadList::Summary);
    }

    #[test]
    fn a_call_names_everyone_or_counts_the_rest() {
        let nobody = clarity_identity::Contacts::default();
        let names = Names::new(&nobody, &[]);
        let sentence = |people: &[&str], with_you| {
            let call = LiveCall {
                group: "crew".into(),
                group_name: "Weekend crew".into(),
                channel: "lounge".into(),
                channel_name: "Lounge".into(),
                people: people.iter().map(|&code| code.into()).collect(),
            };
            who_is_where(&call, names, with_you)
        };
        assert_eq!(sentence(&["Mara"], false), "Mara is in Lounge");
        assert_eq!(
            sentence(&["Mara", "Dan"], false),
            "Mara and Dan are in Lounge"
        );
        assert_eq!(
            sentence(&["Mara", "Dan", "Priya"], false),
            "Mara, Dan and Priya are in Lounge"
        );
        assert_eq!(
            sentence(&["Mara", "Dan", "Priya", "Ade"], false),
            "Mara, Dan and 2 others are in Lounge"
        );
        assert_eq!(sentence(&["Mara"], true), "Mara is in Lounge with you");
    }
}
