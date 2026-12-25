//! States of Home, Friends, the first run and the dialogs that a running app
//! shows only sometimes, for `CLARITY_SCENE` and for tests. The groups have
//! theirs in `group_demo.rs`.

use clarity_protocol::{FriendPresence, HostedRoom, SharedName, SharingState, code};

use crate::groups::demo::Person;
use crate::state::{AppState, FirstRun, Mode, Overlay, RoomAccess, Screen, Wrong};

/// The tokens of [`scene`], to go through all of them.
#[cfg(test)]
pub const SCENES: &[&str] = &[
    "alone",
    "answered",
    "quiet",
    "name-shows",
    "came-back",
    "many-friends",
    "wrong-code",
    "request-sent",
    "rename-friend",
    "remove-friend",
    "create-for-nobody",
    "create-unheard",
    "join-refused",
    "join-group",
    "elsewhere",
    "onboarding-known",
    "onboarding-link",
    "onboarding-refused",
    "onboarding-unsaved",
    "onboarding-code",
];

/// Shows what one token of `CLARITY_SCENE` names. False when it is not one of
/// these.
pub fn scene(state: &mut AppState, token: &str) -> bool {
    let refused = |wrong| Mode::FirstRun(FirstRun::Name { wrong: Some(wrong) });
    match token {
        // Nobody added yet, as after the first run.
        "alone" => {
            state.store.contacts = Default::default();
            state.presence_view.friends.clear();
            state.presence_view.requests.clear();
        }
        // Nobody waits to become a friend.
        "answered" => state.presence_view.requests.clear(),
        // Friends, who are all away.
        "quiet" => {
            state.presence_view.requests.clear();
            for friend in state.presence_view.friends.values_mut() {
                friend.online = false;
                friend.hosting = None;
                friend.last_seen_seconds_ago = Some(5 * 60 * 60);
            }
        }
        // The profile of an older version, whose names stayed on the device.
        "name-shows" => state.store.settings.told_name_shows = false,
        "came-back" => state.came_back = true,
        "many-friends" => many_friends(state),
        "wrong-code" => {
            state.mode = Mode::Main {
                screen: Screen::Friends,
            };
            state.friend_code_draft = "clr-1234".to_owned();
            state.send_friend_form();
        }
        "request-sent" => {
            state.mode = Mode::Main {
                screen: Screen::Friends,
            };
            state.friend_code_draft = Person::Sofia.code();
            state.friend_name_draft = "Sofia".to_owned();
            // A profile that is used again still has the last request.
            state.store.contacts.remove(&state.friend_code_draft);
            state.send_friend_form();
        }
        "rename-friend" => state.open_rename(&Person::Priya.code()),
        "remove-friend" => {
            let code = Person::Priya.code();
            state.overlay = Overlay::RemoveFriend { code };
        }
        "create-for-nobody" => {
            state.overlay = Overlay::Create;
            state.new_room_access = RoomAccess::FriendsOnly;
        }
        "create-unheard" => {
            state.open_create();
            #[cfg(windows)]
            {
                use crate::sound_check::{NOTHING_PLAYS, SoundCheck};
                state.room_audio = crate::presenter::AudioScope::Filtered;
                state.sound_check = SoundCheck::Reading(NOTHING_PLAYS);
            }
        }
        "join-refused" => {
            state.overlay = Overlay::Join {
                draft: "https://clarity.example/r/".to_owned(),
                wrong: true,
            };
        }
        "join-group" => {
            state.overlay = Overlay::Join {
                draft: "0123456789ab4def8abc0123456789ab".to_owned(),
                wrong: false,
            };
        }
        "elsewhere" => {
            let link = "https://friends.example/join#0123456789ab4def8abc0123456789ab";
            let link = clarity_protocol::links::AppLink::parse(link);
            state.overlay = Overlay::Elsewhere(link.expect("a link"));
        }
        "onboarding-known" | "onboarding-link" => {
            state.name_draft.clear();
            if token == "onboarding-link" {
                state.link_draft =
                    "https://clarity.example/join#0123456789ab4def8abc0123456789ab".to_owned();
            } else {
                state.store.settings.signaling_server = "https://clarity.example".to_owned();
            }
            state.mode = Mode::FirstRun(FirstRun::START);
        }
        "onboarding-refused" => {
            state.link_draft = "k7qm4-rtx9p".to_owned();
            let refusal = crate::onboarding::way_in(&state.link_draft, None);
            state.mode = refused(Wrong::Link(refusal.expect_err("a code alone")));
        }
        "onboarding-unsaved" => {
            state.link_draft = "https://clarity.example".to_owned();
            let why = "Your profile wasn't saved: Couldn't access C:\\Users\\sam\\AppData\\\
                       Roaming\\clarity\\identity.json: Access is denied. (os error 5)";
            state.mode = refused(Wrong::Profile(why.to_owned()));
        }
        "onboarding-code" => state.mode = Mode::FirstRun(FirstRun::Code),
        _ => return false,
    }
    true
}

/// More friends than fit in the window, some with long names, three open
/// rooms and requests in both directions.
fn many_friends(state: &mut AppState) {
    const NAMES: [&str; 14] = [
        "Alexandra-Konstantina Papadimitriou-Oikonomou",
        "Bo",
        "Maximilian Freiherr von und zu Hohenlohe-Langenburg",
        "Chidi Anagonye",
        "Dana Whitfield",
        "Esra Yıldız",
        "Farah Haddad",
        "Gus Lindqvist",
        "Hana Sato",
        "Ivo Petrov",
        "June Castellanos",
        "Kwame Mensah",
        "",
        "Leilani Kahananui",
    ];
    let Some(own) = state.store.identity.as_ref().map(|i| i.friend_code()) else {
        return;
    };
    let somebody = |at: usize| code::encode(&[at as u8 + 40; 32]);
    for (at, name) in NAMES.into_iter().enumerate() {
        let code = somebody(at);
        // Whoever has no name is called by their code.
        let name = if name.is_empty() { &code } else { name };
        if state.store.contacts.add(&code, name, &own).is_err() {
            continue;
        }
        state.store.contacts.confirm(&code);
        let sharing = match at {
            0 => Some(SharingState::Live),
            2 => Some(SharingState::Paused),
            4 => Some(SharingState::Idle),
            _ => None,
        };
        let friend = FriendPresence {
            code: code.clone(),
            name: None,
            online: at < 9,
            hosting: sharing.map(|sharing_state| HostedRoom {
                room_id: format!("room-{at}"),
                viewer_url: format!("https://clarity.example/r/room-{at}#secret"),
                viewer_count: at as u32 * 3,
                sharing_state,
            }),
            last_seen_seconds_ago: (at >= 9).then(|| (at as u64 - 8).pow(5) * 60),
        };
        state.presence_view.friends.insert(code, friend);
    }
    // One of them pinned, though away, and one of them waits for an answer.
    state.store.settings.favorites.push(somebody(11));
    let _ = state
        .store
        .contacts
        .add(&somebody(20), "Mireille Dubois", &own);
    let _ = state.store.contacts.add(&somebody(21), "", &own);
    state.presence_view.requests = vec![
        Person::Jules.code(),
        Person::Ren.code(),
        somebody(22),
        somebody(23),
    ];
    // Somebody from no group of yours says who they are.
    state.presence_view.request_names = vec![SharedName {
        code: somebody(23),
        name: "Noor Haddad".into(),
    }];
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::groups::demo::Profile;

    #[test]
    fn every_listed_scene_is_one() {
        for token in SCENES {
            let profile = Profile::new("scenes");
            let Profile { store, folder } = profile;
            let mut state = AppState::new(store);
            assert!(scene(&mut state, token), "{token}");
            drop(folder);
        }
        let Profile { store, folder } = Profile::new("scenes");
        assert!(!scene(&mut AppState::new(store), "no such scene"));
        drop(folder);
    }
}
