//! Friends: adding somebody, requests, and the people you have.

use clarity_identity::{Contact, ContactError};
use clarity_protocol::{DirectState, GroupCommand, HostedRoom};
use egui::{Key, Layout, Ui, vec2};

use crate::groups::{BOTH_AGREE, Groups, LiveCall, Messaging, Task, explanation};
use crate::home::{friends_connection, here, sharing_pill};
use crate::home_sidebar::{presence_of, rank};
use crate::icons::{self, Icon};
use crate::names::Names;
use crate::page::page_column;
use crate::settings::unsaved;
use crate::state::{AppState, CursorTo, FriendForm, Overlay, Screen};
use crate::theme::Palette;
use crate::ui::{
    Button, CopyButton, Field, IconButton, MenuItem, Presence, SettingsRow, Size, answered,
    beside_field, heard, keyed, menu, menu_danger, menu_item, menu_separator, mono_text, plain,
    settings_block, settings_group, status_icon, text, wrapped,
};

/// What a click on somebody asks for, on this page and in the sidebar. It
/// happens after the list is drawn, because the names in it are borrowed.
pub enum Act {
    Answer(Answer, String),
    /// Takes back a request that nobody answered.
    Cancel(String),
    /// Joins a room by its viewer URL.
    Join(String),
    /// Opens a direct message.
    Open(String),
    /// Asks for one.
    Ask(GroupCommand),
    Pin(String),
    Rename(String),
    /// Asks before a friend is removed.
    Remove(String),
}

impl Act {
    pub fn take(self, state: &mut AppState, groups: &mut Groups) {
        match self {
            Self::Answer(answer, code) => answer.give(state, code),
            Self::Cancel(code) => state.remove_friend(&code),
            Self::Join(url) => state.join_room(url),
            Self::Open(id) => {
                groups.open_direct(&id);
                state.go(Screen::Groups);
            }
            Self::Ask(command) => groups.issue(command),
            Self::Pin(code) => state.toggle_pin(&code),
            Self::Rename(code) => state.open_rename(&code),
            Self::Remove(code) => state.set_overlay(Overlay::RemoveFriend { code }),
        }
    }
}

pub fn friends(ui: &mut Ui, pal: &Palette, state: &mut AppState, groups: &mut Groups) {
    let sub = "Add each other to see who is online and join each other's rooms.";
    let mut act = None;
    page_column(ui, pal, "Friends", sub, |ui| {
        unsaved(ui, pal, state);
        friends_connection(ui, pal, state);
        add_a_friend(ui, pal, state, groups);
        let roster = groups.roster();
        let names = roster.names(&state.store);
        let asking = names.with_listed(&state.presence_view.request_names);
        let answer = requests(ui, pal, state, groups, asking);
        act = your_friends(ui, pal, state, groups, names).or(answer);
    });
    if let Some(act) = act {
        act.take(state, groups);
    }
}

/// Their code, and yours for them.
fn add_a_friend(ui: &mut Ui, pal: &Palette, state: &mut AppState, groups: &Groups) {
    settings_group(ui, pal, Some("Add a friend"), |ui| {
        settings_block(ui, pal, |ui| {
            their_code(ui, pal, state);
            asked(ui, pal, state, groups);
        });
        let Some(identity) = &state.store.identity else {
            return;
        };
        let code = identity.friend_code();
        let sub = "Send it to whoever should add you.";
        let row = SettingsRow::new("Your friend code").sub(sub);
        row.show(ui, pal, |ui| {
            ui.add(plain(mono_text(&code, 13.5, pal.text_bright)));
            CopyButton::new("Copy", &code)
                .about("friend code")
                .show(ui, pal);
        });
    });
}

fn their_code(ui: &mut Ui, pal: &Palette, state: &mut AppState) {
    const GAP: f32 = 8.0;
    let ready = !state.friend_code_draft.trim().is_empty();
    let send = Button::primary("Send request")
        .size(Size::Large)
        .enabled(ready);
    let room = ui.available_width() - send.natural(ui) - 2.0 * GAP;
    let half = (room / 2.0).floor();
    let column = Layout::top_down(egui::Align::Min);
    let refused = match state.friend_form {
        FriendForm::Refused(why) => Some(why),
        FriendForm::Open | FriendForm::Asked(_) => None,
    };
    let chosen = ui.horizontal_top(|ui| {
        ui.spacing_mut().item_spacing.x = GAP;
        let code = ui.allocate_ui_with_layout(vec2(half, 0.0), column, |ui| {
            Field::new("Friend code", &mut state.friend_code_draft)
                .hint("clr-ABCD-EFGH")
                .error(refused)
                .mono()
                .show(ui, pal)
        });
        let code = code.inner;
        if code.changed() {
            state.friend_form = FriendForm::Open;
        }
        if state.takes_cursor(CursorTo::FriendCode) {
            code.request_focus();
        }
        let name = ui.allocate_ui_with_layout(vec2(room - half, 0.0), column, |ui| {
            Field::new("Nickname", &mut state.friend_name_draft)
                .hint("Optional, only for you")
                .show(ui, pal)
        });
        let clicked = beside_field(ui, |ui| send.show(ui, pal).clicked());
        let left = code.lost_focus() || name.inner.lost_focus();
        let entered = left && ui.input(|input| input.key_pressed(Key::Enter));
        if clicked || entered {
            // To correct it, or to add the next one.
            code.request_focus();
        }
        clicked || (entered && ready)
    });
    if chosen.inner {
        state.send_friend_form();
    }
}

pub fn refusal(error: &ContactError) -> &'static str {
    match error {
        ContactError::InvalidCode => "That isn't a friend code. It looks like clr-ABCD-EFGH.",
        ContactError::IsSelf => "That's your own code. Enter your friend's.",
        ContactError::AlreadyAdded => "You already added this person.",
    }
}

/// The request from the form went out, until somebody answers it. Whoever had asked you is a friend
/// right away.
fn asked(ui: &mut Ui, pal: &Palette, state: &AppState, groups: &Groups) {
    let FriendForm::Asked(code) = &state.friend_form else {
        return;
    };
    let mut pending = state.store.contacts.pending();
    let Some(contact) = pending.find(|contact| contact.code == *code) else {
        return;
    };
    let roster = groups.roster();
    let name = roster.names(&state.store).of(code);
    ui.add_space(4.0);
    if held_back(state, contact) {
        let words = format!("Your request to {name} goes out once you're connected.");
        return heard(&wrapped(ui, text(&words, 12.5, pal.text_muted)));
    }
    let minutes = clarity_identity::INVITE_TTL_SECONDS / 60;
    let words = format!("Request sent to {name}. It waits {minutes} minutes for an answer.");
    ui.horizontal_top(|ui| {
        ui.spacing_mut().item_spacing.x = 6.0;
        icons::show(ui, Icon::Check, 16.0, pal.green);
        heard(&wrapped(ui, text(&words, 12.5, pal.green)));
    });
}

/// Where you know somebody new from. Their code follows, because anybody can
/// choose any name.
pub fn origin(groups: &Groups, code: &str) -> String {
    match groups.shared_with(code) {
        Some(shared) => format!("From {shared}"),
        None => "Friend code".to_owned(),
    }
}

/// The answer to somebody who added you.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Answer {
    /// Adds them back, which makes you friends on both sides.
    Accept,
    /// Nobody learns about it.
    Ignore,
}

impl Answer {
    pub fn give(self, state: &mut AppState, code: String) {
        match self {
            Self::Accept => state.add_friend(&code),
            Self::Ignore => {
                state.store.settings.dismissed_requests.push(code);
                state.save_settings();
            }
        }
    }
}

/// One person who added you and waits. Home shows the same row.
pub fn friend_request(
    ui: &mut Ui,
    pal: &Palette,
    groups: &Groups,
    names: Names,
    code: &str,
) -> Option<Answer> {
    let name = names.known(code).unwrap_or("Somebody");
    let title = format!("{name} wants to be friends");
    let sub = origin(groups, code);
    let row = SettingsRow::new(&title).sub(&sub).code(code);
    let row = row.avatar(names.of(code), Presence::None);
    keyed(ui, ("request from", code), |ui| {
        row.show(ui, pal, |ui| {
            let ignore = Button::neutral("Ignore").about(name).show(ui, pal);
            let accept = Button::primary("Accept").about(name).show(ui, pal);
            match (answered(&ignore), answered(&accept)) {
                (true, _) => Some(Answer::Ignore),
                (_, true) => Some(Answer::Accept),
                _ => None,
            }
        })
    })
}

/// Requests to you, then those you sent.
fn requests(
    ui: &mut Ui,
    pal: &Palette,
    state: &AppState,
    groups: &Groups,
    names: Names,
) -> Option<Act> {
    let incoming: Vec<&str> = state.friend_requests().collect();
    let sent: Vec<&Contact> = state.store.contacts.pending().collect();
    if incoming.is_empty() && sent.is_empty() {
        return None;
    }
    let mut act = None;
    settings_group(ui, pal, Some("Friend requests"), |ui| {
        for code in incoming {
            if let Some(answer) = friend_request(ui, pal, groups, names, code) {
                act = Some(Act::Answer(answer, code.to_owned()));
            }
        }
        for contact in sent {
            let known = names.known(&contact.code);
            let name = known.unwrap_or(&contact.code);
            let sub = waits(request_words(state, contact), contact.added_seconds_ago());
            // Whoever gets no answer wants to check the code.
            let code = known.map_or("", |_| &contact.code);
            let row = SettingsRow::new(name).sub(&sub).code(code);
            let row = row.avatar(name, Presence::None);
            let cancel = keyed(ui, ("request to", &contact.code), |ui| {
                row.show(ui, pal, |ui| {
                    let request = format!("the request to {name}");
                    let cancel = Button::neutral("Cancel").about(&request);
                    answered(&cancel.show(ui, pal))
                })
            });
            if cancel {
                act = Some(Act::Cancel(contact.code.clone()));
            }
        }
    });
    act
}

/// Your request to somebody waits until the server is there.
fn held_back(state: &AppState, contact: &Contact) -> bool {
    contact.unsent && !state.presence_view.link.connected()
}

/// How far your request to somebody is.
pub fn request_words(state: &AppState, contact: &Contact) -> &'static str {
    match held_back(state, contact) {
        true => "Not sent yet",
        false => "Waiting for an answer",
    }
}

/// The same with how long it still waits. The server forgets it after a while.
fn waits(request: &str, added_seconds_ago: Option<u64>) -> String {
    let left = |seconds| clarity_identity::INVITE_TTL_SECONDS.saturating_sub(seconds);
    match added_seconds_ago.map(left) {
        // Saved before requests had a time. Those never expire.
        None => request.to_owned(),
        Some(0..=60) => format!("{request}, expires any moment"),
        Some(left) => format!("{request}, expires in {} minutes", left.div_ceil(60)),
    }
}

/// Everybody who added you back: in a room first, then online, then away.
fn your_friends(
    ui: &mut Ui,
    pal: &Palette,
    state: &AppState,
    groups: &Groups,
    names: Names,
) -> Option<Act> {
    let mut contacts: Vec<_> = state.store.contacts.active().collect();
    contacts.sort_by_key(|contact| rank(state, groups, contact));
    let calls = groups.live_calls();
    let mut act = None;
    settings_group(ui, pal, Some("Your friends"), |ui| {
        if contacts.is_empty() {
            let sentence = "They show up here once you have both added each other.";
            let row = SettingsRow::new("No friends yet").sub(sentence);
            return row
                .washed(Icon::People, pal.text_muted)
                .show(ui, pal, |_| {});
        }
        for contact in contacts {
            let code = contact.code.as_str();
            let call = calls
                .iter()
                .find(|call| call.people.iter().any(|person| person == code));
            let click = keyed(ui, ("friend", code), |ui| {
                friend(ui, pal, state, groups, names, contact, call)
            });
            act = click.or(act.take());
        }
    });
    act
}

fn friend(
    ui: &mut Ui,
    pal: &Palette,
    state: &AppState,
    groups: &Groups,
    names: Names,
    contact: &Contact,
    call: Option<&LiveCall>,
) -> Option<Act> {
    let code = contact.code.as_str();
    let known = names.known(code);
    let name = known.unwrap_or(code);
    let seen = state.presence_view.friends.get(code);
    let room = seen.and_then(|friend| friend.hosting.as_ref());
    let presence = presence_of(state, groups, code);
    let messaging = groups.messaging(code);
    let (asking, failed) = match &messaging {
        Messaging::Ask(command) => match groups.task(|c| c == command) {
            Task::Failed(error) => (false, Some(explanation(error))),
            task => (task.running(), None),
        },
        _ => (false, None),
    };
    let mut sub = doing(
        room,
        call,
        presence,
        seen.and_then(|friend| friend.last_seen_seconds_ago),
    );
    if matches!(
        messaging,
        Messaging::Open {
            state: DirectState::Outgoing,
            ..
        }
    ) {
        let waits = if sub.is_empty() {
            "Message"
        } else {
            ", message"
        };
        sub = format!("{sub}{waits} request sent");
    }
    // Nobody can tell what they are doing, so their code keeps its place.
    let own = if presence == Presence::None { code } else { "" };
    let row = SettingsRow::new(name).sub(&sub).code(own);
    let row = row.avatar(name, presence);
    row.wrong(failed).show(ui, pal, |ui| {
        let mut act = None;
        if state.pinned(code) {
            status_icon(ui, pal, Icon::StarFilled, "Pinned", pal.text_dim);
        }
        match (room, &messaging) {
            (Some(room), _) => {
                sharing_pill(ui, pal, room);
                let theirs = format!("{name}'s room");
                let way_in = Button::neutral(state.way_in(room)).about(&theirs);
                if way_in.show(ui, pal).clicked() {
                    act = Some(Act::Join(room.viewer_url.clone()));
                }
            }
            // The line below the name says that you wait.
            (
                _,
                Messaging::Open {
                    state: DirectState::Outgoing,
                    ..
                },
            ) => {}
            (_, Messaging::Open { id, state }) => {
                let from = format!("from {name}");
                let open = match state {
                    DirectState::Incoming => Button::neutral("Answer request").about(&from),
                    _ => Button::neutral("Message").about(name),
                };
                if open.show(ui, pal).clicked() {
                    act = Some(Act::Open(id.clone()));
                }
            }
            (_, Messaging::Ask(command)) => {
                let ask = Button::neutral("Message").about(name);
                let ask = ask.busy(asking).hint(BOTH_AGREE);
                if ask.show(ui, pal).clicked() {
                    act = Some(Act::Ask(command.clone()));
                }
            }
            // They have no name, or an older app that doesn't tell it.
            (_, Messaging::Nowhere) if known.is_none() => {
                let add = format!("for {name}");
                let add = Button::neutral("Add a name").about(&add);
                if add.show(ui, pal).clicked() {
                    act = Some(Act::Rename(code.to_owned()));
                }
            }
            (_, Messaging::Nowhere) => {}
        }
        let label = format!("More for {name}");
        let more = IconButton::new(Icon::More, &label).show(ui, pal);
        menu(ui, pal, &more, |ui| {
            let shown = room.is_none();
            let click = friend_menu(ui, pal, state, names, contact, &messaging, shown);
            act = click.or(act.take());
        });
        act
    })
}

/// What else can be done about a friend, behind the button of their row here
/// and on a right click in the sidebar. `shown` says that the row itself has
/// the button for messages.
pub fn friend_menu(
    ui: &mut Ui,
    pal: &Palette,
    state: &AppState,
    names: Names,
    contact: &Contact,
    messaging: &Messaging,
    shown: bool,
) -> Option<Act> {
    let code = contact.code.as_str();
    let mut act = None;
    match messaging {
        Messaging::Open {
            id,
            state: DirectState::Outgoing,
        } => {
            if menu_item(ui, pal, Some(Icon::Chat), "Message request").clicked() {
                act = Some(Act::Open(id.clone()));
            }
        }
        Messaging::Nowhere => {
            MenuItem::new("Message")
                .icon(Icon::Chat)
                .caption("needs a shared group")
                .enabled(false)
                .show(ui, pal);
        }
        _ if shown => {}
        Messaging::Open { id, state } => {
            let label = match state {
                DirectState::Incoming => "Answer request",
                _ => "Message",
            };
            if menu_item(ui, pal, Some(Icon::Chat), label).clicked() {
                act = Some(Act::Open(id.clone()));
            }
        }
        Messaging::Ask(command) => {
            if menu_item(ui, pal, Some(Icon::Chat), "Message").clicked() {
                act = Some(Act::Ask(command.clone()));
            }
        }
    }
    let (icon, label) = match state.pinned(code) {
        true => (Icon::Star, "Unpin"),
        false => (Icon::StarFilled, "Pin"),
    };
    if menu_item(ui, pal, Some(icon), label).clicked() {
        act = Some(Act::Pin(code.to_owned()));
    }
    if menu_item(ui, pal, Some(Icon::Pencil), "Rename").clicked() {
        act = Some(Act::Rename(code.to_owned()));
    }
    if menu_item(ui, pal, Some(Icon::Copy), "Copy friend code").clicked() {
        ui.ctx().copy_text(code.to_owned());
    }
    if !contact.pending
        && menu_item(ui, pal, Some(Icon::ShareScreen), "Copy share request").clicked()
    {
        let (name, app) = (names.of(code), crate::APP);
        ui.ctx().copy_text(format!(
            "Hey {name}, could you share your screen with me in {app}? Paste the invite here \
             when you're ready."
        ));
    }
    menu_separator(ui, pal);
    let (label, gone) = match contact.pending {
        true => ("Cancel request", Act::Cancel(code.to_owned())),
        false => ("Remove friend", Act::Remove(code.to_owned())),
    };
    if menu_danger(ui, pal, Some(Icon::PersonRemove), label).clicked() {
        act = Some(gone);
    }
    act
}

/// What a friend is doing, in words. Nothing while nothing is known.
fn doing(
    room: Option<&HostedRoom>,
    call: Option<&LiveCall>,
    presence: Presence,
    seen_seconds_ago: Option<u64>,
) -> String {
    match (room, call, presence, seen_seconds_ago) {
        (Some(room), ..) => format!("In their room, {}", here(room)),
        (_, Some(call), ..) => format!("In {}, {}", call.channel_name, call.group_name),
        (_, _, Presence::None, _) => String::new(),
        (_, _, Presence::Offline, Some(0..60)) => "Last seen just now".to_owned(),
        (_, _, Presence::Offline, Some(seconds)) => {
            format!("Last seen {} ago", clarity_core::ago_compact(seconds))
        }
        (_, _, Presence::Offline, None) => "Offline".to_owned(),
        _ => "Online".to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use clarity_protocol::SharingState;

    #[test]
    fn a_friend_is_said_to_do_the_most_telling_thing() {
        let room = HostedRoom {
            room_id: "room".into(),
            viewer_url: "https://clarity.example/r/room#key".into(),
            viewer_count: 4,
            sharing_state: SharingState::Live,
        };
        let call = LiveCall {
            group: "crew".into(),
            group_name: "Weekend crew".into(),
            channel: "lounge".into(),
            channel_name: "Lounge".into(),
            people: vec!["clr-MARA-MARA".into()],
        };
        let online = Presence::Online;
        let both = doing(Some(&room), Some(&call), online, None);
        assert_eq!(both, "In their room, 5 here");
        assert_eq!(
            doing(None, Some(&call), online, None),
            "In Lounge, Weekend crew"
        );
        assert_eq!(doing(None, None, online, Some(20)), "Online");
        let away = |seen| doing(None, None, Presence::Offline, seen);
        assert_eq!(away(Some(59)), "Last seen just now");
        assert_eq!(away(Some(3 * 60 * 60)), "Last seen 3h ago");
        assert_eq!(away(None), "Offline");
        // The server has not said anything about them yet.
        assert_eq!(doing(None, None, Presence::None, None), "");
    }

    #[test]
    fn a_sent_request_says_how_long_it_still_waits() {
        const ALL: u64 = clarity_identity::INVITE_TTL_SECONDS;
        let waits = |ago| waits("Not sent yet", ago);
        assert_eq!(waits(None), "Not sent yet");
        assert_eq!(waits(Some(ALL - 61)), "Not sent yet, expires in 2 minutes");
        for over in [ALL - 60, ALL, ALL + 5] {
            assert_eq!(waits(Some(over)), "Not sent yet, expires any moment");
        }
    }
}
