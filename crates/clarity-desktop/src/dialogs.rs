//! Dialogs over the current screen: create a room, follow a link, what stands
//! in the way of a start, a friend's name or removal, and replacing the
//! identity.

use clarity_protocol::links::AppLink;
use egui::{Context, Ui};

use crate::groups::{CallModel, Groups};
use crate::names::Names;
use crate::pasted::{Pasted, is_for, is_secret, origin, told_apart};
use crate::share_picker::{about_profile, best_for};
use crate::state::{
    AppState, Attempt, IdentityTrouble, Leaving, Overlay, RoomAccess, RoomExpiry, Screen,
    SessionStart,
};
use crate::theme::Palette;
use crate::ui::{
    Actions, Button, Choice, Confirm, Field, Select, Sheet, Size, Tone, labelled, note, sheet_text,
};

/// Creates a room: who can join, what is shared with it, and for how long.
/// Sharing starts later, inside the room. What somebody chooses is kept for the
/// next room.
pub fn create_room_modal(ctx: &Context, pal: &Palette, state: &mut AppState) {
    // Opening a room leaves the one being watched; say so before it happens.
    let watching = state.session.watching().is_some_and(|view| !view.ended());
    let sheet = Sheet::new("create-room", "Create a room")
        .subtitle("You choose what to share once it is open.");
    let out = sheet.show(ctx, pal, |ui| {
        ui.spacing_mut().item_spacing.y = 12.0;
        labelled(ui, pal, "Who can join", |ui| {
            let access = RoomAccess::ALL.map(|access| (access, access.label()));
            let select = options(ui, "Who can join");
            if let Some(access) = select.show(ui, pal, &access, state.new_room_access) {
                state.new_room_access = access;
            }
            if nobody_could_join(state) {
                let sentence = "You have no friends here yet, so nobody could join. Choose \
                                another option, or add a friend first.";
                note(ui, pal, Tone::Error, sentence);
            }
        });
        labelled(ui, pal, "Best for", |ui| {
            if let Some(profile) = best_for(ui, pal, state.new_room_profile) {
                state.new_room_profile = profile;
            }
            note(ui, pal, Tone::Info, about_profile(state.new_room_profile));
        });
        #[cfg(windows)]
        room_audio(ui, pal, state);
        labelled(ui, pal, "Closes after", |ui| {
            let expiry = RoomExpiry::ALL.map(|expiry| (expiry, expiry.label()));
            let select = options(ui, "Closes after");
            if let Some(expiry) = select.show(ui, pal, &expiry, state.new_room_expiry) {
                state.new_room_expiry = expiry;
            }
        });
        if watching {
            let sentence = "Opening a room leaves the room you're watching.";
            note(ui, pal, Tone::Info, sentence);
        }
        let create = Actions::new("Create room").enabled(!nobody_could_join(state));
        create.show(ui, pal)
    });
    match out.inner {
        _ if out.dismissed => state.close_overlay(),
        Some(Choice::Confirm) => try_open_room(state),
        Some(Choice::Cancel) => state.close_overlay(),
        None => {}
    }
}

/// A friends-only room needs somebody to let in.
fn nobody_could_join(state: &AppState) -> bool {
    state.new_room_access == RoomAccess::FriendsOnly && !state.has_friends()
}

/// A list of options as wide as the dialog.
fn options<'a>(ui: &Ui, name: &'a str) -> Select<'a> {
    Select::new(name).width(ui.available_width()).large()
}

/// The sound that viewers hear, and a check of it on this computer.
#[cfg(windows)]
fn room_audio(ui: &mut Ui, pal: &Palette, state: &mut AppState) {
    use crate::presenter::AudioScope;
    let mut scopes = vec![(AudioScope::Off, "No sound".to_owned())];
    if clarity_client::supports_process_loopback() {
        scopes.push((AudioScope::Filtered, "All apps except Discord".into()));
        scopes.extend(state.audio_choices.iter().map(|app| {
            let label = format!("{app} and what it starts");
            (AudioScope::Application(app.clone()), label)
        }));
    }
    scopes.push((AudioScope::All, "Everything, with calls".into()));
    let labels: Vec<_> = scopes
        .iter()
        .enumerate()
        .map(|(at, (_, label))| (at, label.as_str()))
        .collect();
    let current = scopes.iter().position(|(at, _)| *at == state.room_audio);
    // A scope that can't work here has no option of its own.
    let current = current.unwrap_or_default();
    let (check, scope) = (&mut state.sound_check, &state.room_audio);
    let picked = labelled(ui, pal, "Sound", |ui| {
        let picked = check.beside(ui, pal, scope, |ui, width| {
            let select = Select::new("Sound").width(width).large();
            select.show(ui, pal, &labels, current)
        });
        check.line(ui, pal, scope);
        picked
    });
    if let Some(picked) = picked {
        state.room_audio = scopes.swap_remove(picked).0;
        state.sound_check = Default::default();
    }
}

/// Opens an idle room as chosen. Sharing starts later, from inside the room.
fn try_open_room(state: &mut AppState) {
    // What stands in while there are no friends is not what they chose.
    if state.new_room_access != state.usual_access() {
        state.store.settings.room_access = state.new_room_access;
    }
    state.store.settings.capture_profile = state.new_room_profile;
    state.save_settings();
    state.open_room();
}

/// Takes what a friend sent. The link of a room joins it, and everything else
/// leads to the page that asks about it. A bad paste is told here instead of
/// leading into a failing session.
pub fn join_modal(ctx: &Context, pal: &Palette, state: &mut AppState, groups: &mut Groups) {
    // Joining leaves the room being watched; say so before it happens.
    let watching = state.session.watching().is_some_and(|view| !view.ended());
    let server = state.store.settings.signaling_server.as_str();
    let Overlay::Join { draft, wrong } = &mut state.overlay else {
        return;
    };
    let found = Pasted::answer(draft, server).filter(|found| *found != Pasted::Broken);
    let sheet = Sheet::new("join-room", "Join with a link or code")
        .subtitle("Paste what a friend sent you.");
    let out = sheet.show(ctx, pal, |ui| {
        ui.spacing_mut().item_spacing.y = 12.0;
        let why = "That isn't a whole link or code. Copy all of it, and paste it here.";
        let hidden = is_secret(draft, true);
        let field = Field::new("Link or code", draft)
            .hint("Paste it here")
            .error(wrong.then_some(why))
            .mono();
        let field = if hidden { field.secret() } else { field };
        let field = field.show(ui, pal);
        *wrong &= !field.changed();
        let (label, about) = match &found {
            None => ("Continue", None),
            Some(room @ Pasted::Room { .. }) => {
                let leaves = "Joining leaves the room you're watching.".to_owned();
                let about = if watching { leaves } else { room.about(server) };
                ("Join room", Some(about))
            }
            Some(group @ Pasted::Group(_)) => ("Review invitation", Some(group.about(server))),
            Some(other) => ("Continue", Some(other.about(server))),
        };
        if let Some(about) = about {
            note(ui, pal, Tone::Info, &about);
        }
        let ready = !draft.trim().is_empty();
        Actions::new(label).enabled(ready).show(ui, pal)
    });
    match (out.inner, found) {
        _ if out.dismissed => state.close_overlay(),
        (Some(Choice::Cancel), _) => state.close_overlay(),
        (Some(Choice::Confirm), None) => *wrong = true,
        (Some(Choice::Confirm), Some(Pasted::Room { url, .. })) => state.join_room(url),
        (Some(Choice::Confirm), Some(found)) => {
            state.close_overlay();
            found.follow(state, groups);
        }
        (None, _) => {}
    }
}

/// Explains a link of another server than the one in Settings. Clarity never
/// goes there by itself, because that would end what goes on here.
pub fn elsewhere_modal(ctx: &Context, pal: &Palette, state: &mut AppState) {
    let Overlay::Elsewhere(link) = &state.overlay else {
        return;
    };
    let link = link.clone();
    let here = state.store.settings.signaling_server.as_str();
    let there = origin(&link);
    let title = is_for(&link, here);
    let body = format!(
        "Clarity Share uses {} on this computer.",
        told_apart(here, there)
    );
    let change = format!("Use {}", told_apart(there, here));
    // The code of a device is for this app and not for a browser.
    let browser = matches!(link, AppLink::Group { .. });
    let sheet = Sheet::new("elsewhere", &title).close_icon();
    let out = sheet.show(ctx, pal, |ui| {
        ui.spacing_mut().item_spacing.y = 8.0;
        sheet_text(ui, pal, &body);
        ui.add_space(4.0);
        let clicked = |ui: &mut Ui, button: Button| {
            let button = button.size(Size::Large).full_width();
            button.show(ui, pal).clicked()
        };
        let open = browser && clicked(ui, Button::primary("Open in browser"));
        let change = match browser {
            true => Button::neutral(&change),
            false => Button::primary(&change),
        };
        (open, clicked(ui, change))
    });
    let (open, change) = out.inner;
    if open {
        ctx.open_url(egui::OpenUrl::new_tab(link.to_string()));
    }
    if change {
        state.use_server_of(link);
    } else if open || out.dismissed {
        state.close_overlay();
    }
}

/// Explains why a new room can't be opened or joined while one is hosted,
/// and offers the way back to it. Nothing is closed or left from here: the
/// user closes their room deliberately, from the room.
pub fn busy_modal(ctx: &Context, pal: &Palette, state: &mut AppState) {
    let Overlay::Busy(attempt) = state.overlay else {
        return;
    };
    let body = match attempt {
        Attempt::Join => {
            "Close your room before you join another, so your viewers aren't left without a \
             presenter."
        }
        Attempt::Create => {
            "You can host one room at a time. Close your room before you open another."
        }
    };
    let question = Confirm::new("busy", "You're hosting a room", body, "Go to your room");
    match question.cancel("Not now").show(ctx, pal) {
        Some(Choice::Confirm) => state.go(Screen::Room),
        Some(Choice::Cancel) => state.close_overlay(),
        None => {}
    }
}

/// The words of a question: its title, what will happen, and the answers.
#[derive(Debug, PartialEq, Eq)]
struct Words {
    title: String,
    body: &'static str,
    stay: &'static str,
    leave: &'static str,
}

fn leave_words(leaving: Leaving, then: &SessionStart, call: Option<&CallModel>) -> Words {
    let call_name = || match call {
        Some(call) if !call.channel_name.is_empty() => {
            format!("Leave the call in {}?", call.channel_name)
        }
        _ => "Leave the call?".into(),
    };
    let sharing = call.is_some_and(|call| call.share.on());
    if then.quits() {
        let (body, stay, leave) = match (leaving, sharing) {
            (Leaving::HostedRoom, _) => (
                "Quitting closes your room for everyone in it.",
                "Keep room open",
                "Close room and quit",
            ),
            (Leaving::WatchedRoom, _) => (
                "Quitting leaves the room you're watching.",
                "Stay in room",
                "Leave and quit",
            ),
            (Leaving::Recording, _) => (
                "You have a recording that isn't sent yet. Quitting discards it.",
                "Keep it",
                "Discard and quit",
            ),
            (_, false) => ("Quitting ends your call.", "Stay in call", "Leave and quit"),
            (_, true) => (
                "Quitting ends your call and stops sharing your screen in it.",
                "Stay in call",
                "Leave and quit",
            ),
        };
        let (title, leave) = if *then == SessionStart::Quit {
            (format!("{}?", crate::closing::QUIT), leave)
        } else {
            let action = match leaving {
                Leaving::HostedRoom => "Close room and restart",
                Leaving::Recording => "Discard and restart",
                _ => "Leave and restart",
            };
            ("Restart Clarity Share to update?".into(), action)
        };
        return Words {
            title,
            body,
            stay,
            leave,
        };
    }
    match leaving {
        Leaving::Call => {
            let (body, leave) = match (then, sharing) {
                (SessionStart::Join(_), false) => {
                    ("Joining a room ends your call.", "Leave and join room")
                }
                (SessionStart::Join(_), true) => (
                    "Joining a room ends your call and stops sharing your screen in it.",
                    "Leave and join room",
                ),
                (_, false) => ("Opening a room ends your call.", "Leave and open room"),
                (_, true) => (
                    "Opening a room ends your call and stops sharing your screen in it.",
                    "Leave and open room",
                ),
            };
            Words {
                title: call_name(),
                body,
                stay: "Stay in call",
                leave,
            }
        }
        Leaving::Share => Words {
            title: "Stop sharing your screen?".into(),
            body: "Moving to another channel stops it. You can share again there.",
            stay: "Keep sharing",
            leave: "Stop and move",
        },
        Leaving::HostedRoom => Words {
            title: "Close your room?".into(),
            body: "Joining the call closes your room for everyone in it.",
            stay: "Keep room open",
            leave: "Close and join call",
        },
        Leaving::WatchedRoom => Words {
            title: "Leave the room?".into(),
            body: "Joining the call leaves the room you're watching.",
            stay: "Stay in room",
            leave: "Leave and join call",
        },
        Leaving::Recording => unreachable!("only quitting ends it"),
    }
}

/// Asks before a start ends something the user is in, see `state::Starting`.
/// Staying goes back to the dialog it came from, with everything typed there.
pub fn leave_question(ctx: &Context, pal: &Palette, state: &mut AppState, groups: &Groups) {
    let Overlay::Leave { leaving, then, .. } = &state.overlay else {
        return;
    };
    let words = leave_words(*leaving, then, groups.call().as_ref());
    let mut question = Confirm::new("leave", &words.title, words.body, words.leave);
    if *leaving == Leaving::Recording {
        // It is the only copy, and Enter may be meant for something else.
        question = question.danger();
    }
    match question.cancel(words.stay).show(ctx, pal) {
        Some(Choice::Confirm) => state.agree_to_leave(),
        Some(Choice::Cancel) => state.close_overlay(),
        None => {}
    }
}

/// Another name for a friend. Empty is a way to say "the name they chose".
pub fn rename_friend_modal(ctx: &Context, pal: &Palette, state: &mut AppState, groups: &Groups) {
    let Overlay::RenameFriend { code, draft } = &mut state.overlay else {
        return;
    };
    let roster = groups.roster();
    let title = match roster.names(&state.store).known(code) {
        Some(name) => format!("Rename {name}"),
        None => "Add a name".to_owned(),
    };
    // What they are called without your name for them.
    let nobody = clarity_identity::Contacts::default();
    let own = Names::new(&nobody, &roster).known(code);
    let help = match own {
        Some(own) => format!("Only you see it. Leave it empty to call them {own}."),
        None => format!("Only you see it. Their friend code is {code}."),
    };
    let sheet = Sheet::new("rename-friend", &title);
    let out = sheet.show(ctx, pal, |ui| {
        Field::new("Nickname", draft)
            .hint(own.unwrap_or_default())
            .help(&help)
            .show(ui, pal);
        Actions::new("Save name").show(ui, pal)
    });
    match out.inner {
        _ if out.dismissed => state.close_overlay(),
        Some(Choice::Confirm) => {
            let (code, name) = (code.clone(), draft.clone());
            state.rename_friend(&code, &name);
            state.close_overlay();
        }
        Some(Choice::Cancel) => state.close_overlay(),
        None => {}
    }
}

/// Asks before a friend is removed, and says what stays.
pub fn remove_friend_modal(ctx: &Context, pal: &Palette, state: &mut AppState, groups: &Groups) {
    let Overlay::RemoveFriend { code } = &state.overlay else {
        return;
    };
    let code = code.clone();
    let roster = groups.roster();
    let confirm = format!("Remove {}", roster.names(&state.store).of(&code));
    let title = format!("{confirm}?");
    // Members of a group still see who is online.
    let body = match groups.shared_with(&code) {
        Some(_) => {
            "You'll no longer see each other's rooms. The groups you share and your direct \
             messages stay."
        }
        None => "You'll no longer see each other's rooms, or when the other one is online.",
    };
    let question = Confirm::new("remove-friend", &title, body, &confirm).danger();
    match question.show(ctx, pal) {
        Some(Choice::Confirm) => {
            state.remove_friend(&code);
            state.close_overlay();
        }
        Some(Choice::Cancel) => state.close_overlay(),
        None => {}
    }
}

pub fn replace_identity_modal(ctx: &Context, pal: &Palette, state: &mut AppState) {
    let Some(identity) = state.store.identity.as_ref() else {
        state.close_overlay();
        return;
    };
    let key = identity.public_key();
    let code = identity.friend_code();
    let sheet = Sheet::new("replace-identity", "Replace your identity on this device?");
    let out = sheet.show(ctx, pal, |ui| {
        ui.spacing_mut().item_spacing.y = 12.0;
        let sentence = format!(
            "Your code {code} will stop working. You'll lose access to the groups and direct \
             messages of this identity, including groups you own. Give those to somebody else \
             first."
        );
        sheet_text(ui, pal, &sentence);
        let sentence = "Your list of friends stays on this device. Give them your new code.";
        sheet_text(ui, pal, sentence);
        Actions::new("Replace identity").danger().show(ui, pal)
    });
    match out.inner {
        Some(Choice::Confirm) if !out.dismissed && state.overlay.confirm_replacement(key) => {
            let mut updated = identity.clone();
            let result = updated
                .rotate()
                .map_err(|error| error.to_string())
                .and_then(|()| {
                    state
                        .store
                        .save_identity(updated)
                        .map_err(|error| error.to_string())
                });
            state.identity_trouble = result.err().map(IdentityTrouble::Replacement);
        }
        Some(Choice::Cancel) => state.close_overlay(),
        _ if out.dismissed => state.close_overlay(),
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_question_says_what_ends_and_what_comes_next() {
        let call = || SessionStart::Call {
            group: "crew".into(),
            channel: "lounge".into(),
        };
        let join = SessionStart::Join("https://clarity.example/r/A#key".into());
        let open = leave_words(Leaving::Call, &SessionStart::Open, None);
        assert_eq!(open.title, "Leave the call?");
        assert_eq!(open.leave, "Leave and open room");
        let joining = leave_words(Leaving::Call, &join, None);
        assert_eq!(joining.leave, "Leave and join room");
        let asked = [
            open,
            joining,
            leave_words(Leaving::Share, &call(), None),
            leave_words(Leaving::HostedRoom, &call(), None),
            leave_words(Leaving::WatchedRoom, &call(), None),
            leave_words(Leaving::Call, &SessionStart::Quit, None),
            leave_words(Leaving::HostedRoom, &SessionStart::Quit, None),
            leave_words(Leaving::Recording, &SessionStart::Quit, None),
            leave_words(Leaving::Call, &SessionStart::Update, None),
            leave_words(Leaving::HostedRoom, &SessionStart::Update, None),
            leave_words(Leaving::Recording, &SessionStart::Update, None),
        ];
        for (at, words) in asked.iter().enumerate() {
            assert!(!asked[..at].contains(words), "{words:?}");
        }
    }
}
