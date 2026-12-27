//! The whole app in a test window: every screen with its frame, driven and
//! drawn the way `ClarityApp` does it. There is no server, no tray icon and
//! nothing from the profile of whoever runs the tests.
use super::*;
use crate::groups::{
    CHAT_SCENES,
    demo::{Folder, Person, Profile, SCENES},
};
use crate::groups::{Groups, Pane, Place};
use crate::ui::testing::{Bench, Seen};
use clarity_client::presence::{PresenceState, Previewed};
use clarity_client::voice::{VoiceCommand, VoiceEvent};
use clarity_identity::{LinkedAccount, Store};
use clarity_protocol::{
    ChannelKind, DirectState, GroupCommand, GroupError, GroupMember, GroupReply, GroupRole,
    GroupSnapshot, InvitationPreview,
};
use egui::{Key, Modifiers, Rect, Vec2, accesskit::Role, pos2, vec2};
use std::time::{Duration, Instant};

#[path = "frame_test.rs"]
mod frame;
#[path = "frame_benchmark.rs"]
mod frame_benchmark;
#[path = "pages_test.rs"]
mod pages;
#[path = "room_test.rs"]
mod rooms;
#[path = "search_test.rs"]
mod search;
#[path = "settings_test.rs"]
mod settings_pages;
#[path = "voice_message_test.rs"]
mod voice_messages;

const NORMAL: Vec2 = vec2(1280.0, 800.0);
/// What is left of the smallest window.
const SMALL: Vec2 = vec2(940.0, 600.0);
const ROOM: &str = "https://clarity.example/r/ROOMAAAA#key";
/// The tile of Home in the rail, while something else is on screen.
const HOME: &str = "Home, 4 new for you, Mara Kovács has a room open";

struct Window {
    app: ClarityApp,
    frame: eframe::Frame,
    _folder: Option<Folder>,
}

/// The app on Home, with the groups and friends of the demo.
fn window(size: Vec2) -> Bench<Window> {
    let Profile { mut store, folder } = Profile::new("app");
    let own = store
        .identity
        .as_ref()
        .expect("made for this")
        .friend_code();
    for person in [Person::Mara, Person::Priya] {
        let added = store.contacts.add(&person.code(), person.name(), &own);
        added.expect("a new friend");
        store.contacts.confirm(&person.code());
    }
    opened(size, store, Some(folder))
}

/// The app with this profile, as after a start.
fn opened(size: Vec2, store: Store, folder: Option<Folder>) -> Bench<Window> {
    let mut app = ClarityApp::new(AppState::new(store));
    app.offline = true;
    seed_demo_presence(&mut app.state);
    let window = Window {
        app,
        frame: eframe::Frame::_new_kittest(),
        _folder: folder,
    };
    let mut seeded = false;
    let mut bench = Bench::sized(size, window, move |ui, window| {
        let ctx = ui.ctx().clone();
        let app = &mut window.app;
        if !std::mem::replace(&mut seeded, true) {
            app.groups.seed_demo(&ctx, &app.state.store);
        }
        app.drive_closing(&ctx);
        app.drive_groups(&ctx);
        app.drive_session(&ctx, &window.frame);
        let recording = app.groups.has_recording();
        app.state
            .reconcile_overlay(app.groups.call_role(), recording);
        eframe::App::ui(app, ui, &mut window.frame);
    });
    bench.settle();
    bench
}

/// The page is laid out while a screen has a window of its own, whatever became of the main one.
#[test]
fn a_minimized_window_keeps_the_size_of_its_page() {
    let ctx = egui::Context::default();
    let page = |size: Vec2, minimized: bool| {
        let mut input = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, size)),
            ..Default::default()
        };
        let window = input.viewports.get_mut(&input.viewport_id).unwrap();
        window.minimized = Some(minimized);
        keep_size_while_minimized(&mut input);
        let mut output = ctx.run_ui(input, |_| ());
        output.textures_delta.clear();
        ctx.content_rect().size()
    };
    let icon = vec2(160.0, 31.0);
    assert_eq!(page(NORMAL, false), NORMAL);
    assert_eq!(page(icon, true), NORMAL);
    assert_eq!(page(SMALL, false), SMALL);
}

#[test]
fn a_window_in_the_tray_takes_no_frames() {
    let (ctx, frames) = (
        egui::Context::default(),
        clarity_client::FrameSink::default(),
    );
    let mut picture = ui::Motion::default();
    let mut takes = |visible: bool| {
        frames.put(clarity_client::VideoFrame {
            width: 1,
            height: 1,
            data: vec![0; 4].into(),
        });
        let mut output = ctx.run_ui(Default::default(), |ui| {
            hide_in_the_tray(ui.ctx(), Some(visible));
            picture.refresh(ui.ctx(), &frames);
        });
        output.textures_delta.clear();
        !frames.is_unread()
    };
    assert!(takes(true));
    assert!(!takes(false));
    assert!(takes(true));
}

/// Lists repeat the same names, so a click needs to know where.
#[derive(Clone, Copy)]
enum Part {
    Rail,
    Sidebar,
    Page,
}

impl Part {
    fn holds(self, seen: &Seen) -> bool {
        let x = seen.rect.center().x;
        match self {
            Self::Rail => x < 64.0,
            Self::Sidebar => (64.0..304.0).contains(&x),
            Self::Page => x >= 304.0,
        }
    }
}

impl Bench<Window> {
    /// Lets what just happened reach the screen.
    fn settle(&mut self) {
        for _ in 0..3 {
            self.step(vec![]);
        }
    }

    /// Watches a room, at the stage that `scene` names.
    fn watch(&mut self, scene: &str) {
        let ctx = self.ctx.clone();
        crate::room::demo::seed_viewer(&ctx, self.state(), scene);
        self.settle();
    }

    fn scene(&mut self, spec: &str) {
        let ctx = self.ctx.clone();
        self.state.app.show_scene(&ctx, spec);
        self.settle();
    }

    /// What lies behind the window shows in `hole` and nowhere else, however thin the gap.
    #[track_caller]
    fn assert_open_only(&self, hole: Rect) {
        let solid = self.solid();
        let lines = |length: f32| {
            (0..=12).map(move |n| (length * n as f32 / 12.0).clamp(0.5, length - 0.5))
        };
        let steps = |length: f32| (0..length as usize).map(|n| n as f32 + 0.5);
        let across = lines(self.size.y).flat_map(|y| steps(self.size.x).map(move |x| pos2(x, y)));
        let down = lines(self.size.x).flat_map(|x| steps(self.size.y).map(move |y| pos2(x, y)));
        for at in across.chain(down) {
            // The edge of the hole can lie within a point.
            if hole.expand(1.0).contains(at) == hole.shrink(1.0).contains(at) {
                let covered = solid.iter().any(|rect| rect.contains(at));
                assert_eq!(
                    covered,
                    !hole.contains(at),
                    "{at:?} with a hole at {hole:?}"
                );
            }
        }
    }

    /// The first control of this name in one part of the window.
    #[track_caller]
    fn first_in(&self, part: Part, name: &str) -> &Seen {
        let first = self
            .seen()
            .filter(|seen| seen.control && seen.name == name && part.holds(seen))
            .min_by(|a, b| a.rect.top().total_cmp(&b.rect.top()));
        first.unwrap_or_else(|| panic!("no {name:?} there among {:?}", self.names()))
    }

    #[track_caller]
    fn click_in(&mut self, part: Part, name: &str) {
        self.go_and_click(|bench| bench.first_in(part, name).rect);
    }

    /// Clicks what is at this place, and scrolls down to it if necessary.
    #[track_caller]
    fn go_and_click(&mut self, find: impl Fn(&Self) -> Rect) {
        let window = self.ctx.content_rect();
        let place = find(self);
        if place.bottom() > window.bottom() {
            let over = pos2(place.center().x, window.center().y);
            self.scroll(over, place.bottom() - window.bottom() + 16.0);
        }
        let place = find(self);
        assert!(window.contains_rect(place), "{place:?} is out of reach");
        self.click_at(place.center());
        self.settle();
    }

    /// Goes on with Tab, or back with Shift+Tab, until something with such a name has the focus.
    #[track_caller]
    fn tab_to(&mut self, modifiers: Modifiers, name: &str) {
        let found = (0..60).any(|_| {
            self.keys(modifiers, Key::Tab);
            self.settle();
            self.focused().starts_with(name)
        });
        assert!(found, "Tab leads to {name:?}");
    }

    /// Picks the first match in the search palette.
    fn palette(&mut self, query: &str) {
        self.keys(Modifiers::COMMAND, Key::K);
        self.write(query);
        self.key(Key::Enter);
        self.settle();
    }

    fn state(&mut self) -> &mut AppState {
        &mut self.state.app.state
    }

    /// Lets the app do something that reaches a server, which it does nowhere else in a test. Give
    /// it one that this test made, or none.
    fn online(&mut self, act: impl FnOnce(&mut ClarityApp, &egui::Context, &eframe::Frame)) {
        let Window { app, frame, .. } = &mut self.state;
        app.offline = false;
        act(app, &self.ctx, frame);
        app.offline = true;
    }

    fn groups(&mut self) -> &mut groups::Groups {
        &mut self.state.app.groups
    }

    /// The list the server sends once this message request is accepted.
    fn accepted(&mut self, id: &str) -> Vec<GroupSnapshot> {
        let mut groups = self.groups().roster().to_vec();
        let at = |id: &str| groups.iter().position(|g| g.id == id).expect("in the demo");
        let (active, request) = (at("dm-mara"), at(id));
        groups[request].channels = groups[active].channels.clone();
        let direct = groups[request].direct.as_mut().expect("a request");
        direct.state = DirectState::Active;
        groups
    }

    /// Enough to notice another call, or a change in this one.
    fn call(&mut self) -> String {
        let call = self.groups().call().expect("in a call");
        let place = (&call.group, &call.channel);
        format!(
            "{place:?} {:?} {:?} {}",
            call.phase,
            call.share,
            call.count()
        )
    }

    fn draft(&self, composer: &str) -> String {
        self.get(composer).value.clone().unwrap_or_default()
    }

    /// This conversation is open with its composer in view, and typing goes
    /// there.
    #[track_caller]
    fn assert_writing(&self, composer: &str, size: Vec2) {
        assert!(self.state.app.state.on_screen(Screen::Groups));
        let field = self.get(composer);
        assert!(field.focused, "{:?} has the cursor", self.focused());
        let window = Rect::from_min_size(egui::Pos2::ZERO, size);
        assert!(window.contains_rect(field.rect), "{:?}", field.rect);
    }
}

#[path = "call_test.rs"]
mod call;

type Way = fn(&mut Bench<Window>);

#[test]
fn every_way_to_a_conversation_shows_its_composer_with_the_cursor_in_it() {
    let maps = "Message #trail-maps";
    let mara = "Message Mara Kovács";
    let ways: [(&str, &str, Way); 10] = [
        ("a channel on Home", maps, |b| {
            b.click_in(Part::Page, "trail-maps");
        }),
        ("a person on Home", mara, |b| {
            b.click_in(Part::Page, "Mara Kovács");
        }),
        ("a group in the rail", "Message #general", |b| {
            b.click_in(Part::Rail, "Weekend crew, 1 new for you");
        }),
        ("a channel in the sidebar", maps, |b| {
            b.click_in(Part::Rail, "Weekend crew, 1 new for you");
            b.click_in(Part::Sidebar, "trail-maps");
        }),
        ("a person in the sidebar", mara, |b| {
            b.click_in(Part::Sidebar, "Mara Kovács");
        }),
        ("a channel in the palette", maps, |b| b.palette("trail")),
        ("a group in the palette", "Message #announcements", |b| {
            b.palette("studio");
        }),
        ("a person in the palette, by arrow keys", mara, |b| {
            b.keys(Modifiers::COMMAND, Key::K);
            b.write("Mara");
            b.key(Key::ArrowDown);
            b.key(Key::ArrowUp);
            b.key(Key::Enter);
            b.settle();
        }),
        ("the next channel", maps, |b| {
            b.click_in(Part::Rail, "Weekend crew, 1 new for you");
            b.keys(Modifiers::ALT, Key::ArrowDown);
            b.settle();
        }),
        ("the way back from a room", mara, |b| {
            b.click_in(Part::Sidebar, "Mara Kovács");
            b.watch("idle");
            b.state().leave_session();
            b.settle();
        }),
    ];
    for size in [NORMAL, SMALL] {
        for (from, composer, open) in ways {
            println!("{from} at {size:?}");
            let mut bench = window(size);
            open(&mut bench);
            bench.assert_writing(composer, size);
            bench.write("hello");
            assert_eq!(bench.draft(composer), "hello");
            bench.assert_no_id_clash();
        }
    }
}

#[test]
fn home_lists_conversations_by_name_and_the_keyboard_reaches_them() {
    let mut bench = window(NORMAL);
    for _ in 0..60 {
        if bench.focused() == "trail-maps" {
            break;
        }
        bench.key(Key::Tab);
    }
    let row = bench.get("trail-maps");
    assert!(row.focused, "Tab reaches the row");
    let ring = bench.ring().expect("focus is visible");
    assert!(ring.expand(4.0).contains_rect(row.rect));
    bench.key(Key::Enter);
    bench.settle();
    bench.assert_writing("Message #trail-maps", NORMAL);
}

#[test]
fn other_screens_keep_the_conversation_its_draft_and_the_call() {
    let mut bench = window(NORMAL);
    bench.click_in(Part::Rail, "Weekend crew, 1 new for you");
    bench.click_in(Part::Sidebar, "trail-maps");
    bench.write("half a sentence");
    bench.scene("call-away");
    let call = bench.call();
    let place = bench.groups().place().cloned();
    let ways: [(Screen, Way); 5] = [
        (Screen::Home, |b| b.click_in(Part::Rail, HOME)),
        (Screen::Friends, |b| b.click_in(Part::Sidebar, "Friends")),
        (Screen::Settings, |b| {
            b.keys(Modifiers::COMMAND, Key::Comma);
            b.settle();
        }),
        (Screen::Home, |b| b.click_in(Part::Rail, HOME)),
        (Screen::Groups, |b| {
            b.click_in(Part::Rail, "Weekend crew, 1 new for you")
        }),
    ];
    for (screen, go) in ways {
        go(&mut bench);
        assert_eq!(bench.state().screen(), Some(screen));
        assert_eq!(bench.call(), call);
        assert!(
            bench.has("Leave call"),
            "the call is in reach on every screen"
        );
        assert_eq!(bench.groups().place(), place.as_ref());
        assert!(bench.groups().has_draft("crew", "trail-maps"));
    }
    assert_eq!(bench.draft("Message #trail-maps"), "half a sentence");
    bench.assert_writing("Message #trail-maps", NORMAL);
}

/// The account in `settings.json`, as the next start would read it.
fn account_on_disk(bench: &mut Bench<Window>) -> Option<LinkedAccount> {
    let store = Store::open_in(bench.state().store.dir()).expect("the profile of the test");
    store.settings.linked_account
}

#[test]
fn a_linked_device_goes_on_with_the_same_account_after_a_restart() {
    let mut bench = window(NORMAL);
    bench.state().store.persist_identity().expect("a new file");
    assert_eq!(account_on_disk(&mut bench), None);
    bench.groups().use_account(Some([9; 32]));
    bench.settle();
    let linked = account_on_disk(&mut bench).expect("it is kept");
    assert_eq!(bench.groups().linked_account().as_ref(), Some(&linked));
    let store = Store::open_in(bench.state().store.dir()).expect("the same profile");
    let mut next = opened(NORMAL, store, None);
    assert_eq!(next.groups().linked_account(), Some(linked));
    // It is that account that the groups see.
    let code = clarity_protocol::code::encode(&[9; 32]);
    let roster = next.groups().roster();
    assert!(roster[0].members.iter().any(|m| m.code == code));
}

#[test]
fn a_linked_account_is_forgotten_with_its_server_its_device_its_access_or_by_choice() {
    let other = || clarity_identity::Identity::create("Sam", "Another computer").ok();
    let ways: [(&str, Way); 4] = [
        ("another server", |b| {
            b.state().store.settings.signaling_server = "https://other.example".into();
        }),
        ("another device", |_| {}),
        ("its own groups", |b| b.groups().use_account(None)),
        ("no access", |b| {
            b.groups().reconnect();
            b.settle();
            b.groups().answer(Err(GroupError::Forbidden));
        }),
    ];
    for (way, leave) in ways {
        let mut bench = window(NORMAL);
        let server = bench.state().store.settings.signaling_server.clone();
        bench.groups().use_account(Some([9; 32]));
        bench.settle();
        // A server that can't be reached says nothing about access.
        bench.groups().reconnect();
        bench.settle();
        bench.groups().lose_connection(Instant::now());
        bench.settle();
        assert!(account_on_disk(&mut bench).is_some());
        if way == "another device" {
            bench.state().store.identity = other();
        }
        leave(&mut bench);
        bench.settle();
        assert_eq!(account_on_disk(&mut bench), None, "{way}");
        // Going back to the first server doesn't bring it back.
        bench.state().store.settings.signaling_server = server;
        bench.settle();
        assert_eq!(bench.groups().linked_account(), None, "{way}");
    }
    // Without an identity nobody knows whose choice it was.
    let mut bench = window(NORMAL);
    bench.groups().use_account(Some([9; 32]));
    bench.settle();
    bench.state().store.identity = None;
    bench.settle();
    assert!(account_on_disk(&mut bench).is_some());
}

#[test]
fn a_room_returns_to_the_conversation_even_after_a_look_at_another() {
    let mut bench = window(NORMAL);
    bench.click_in(Part::Rail, "Weekend crew, 1 new for you");
    bench.write("later");
    bench.watch("idle");
    assert!(bench.state().on_screen(Screen::Room));
    // Text goes on during a room.
    bench.click_in(Part::Rail, "Weekend crew, 1 new for you");
    bench.assert_writing("Message #general", NORMAL);
    assert_eq!(bench.draft("Message #general"), "later");
    assert!(bench.state().session.watching().is_some());
    bench.palette("the room");
    assert!(bench.state().on_screen(Screen::Room));
    assert_eq!(bench.state().room_return.label(), "Back to conversation");
    bench.state().leave_session();
    bench.settle();
    assert!(bench.state().on_screen(Screen::Groups));
    assert_eq!(bench.draft("Message #general"), "later");
}

#[test]
fn a_room_returns_to_a_conversation_that_was_chosen_before_any_list() {
    let mut bench = window(NORMAL);
    let roster = bench.groups().roster().to_vec();
    bench.scene("connecting");
    bench.groups().open_channel("crew", "trail-maps");
    bench.state().go(Screen::Groups);
    bench.settle();
    // Opening the room fails at first, and works on the second try.
    for scene in ["rejected", "idle"] {
        bench.watch(scene);
        assert_eq!(bench.state().room_return, state::RoomReturn::Conversation);
    }
    bench.state().leave_session();
    bench.settle();
    assert!(bench.state().on_screen(Screen::Groups));
    bench
        .groups()
        .answer(Ok(GroupReply::Snapshot { groups: roster }));
    bench.settle();
    bench.assert_writing("Message #trail-maps", NORMAL);
}

#[test]
fn a_room_does_not_return_to_a_conversation_that_is_gone() {
    let mut bench = window(NORMAL);
    bench.click_in(Part::Rail, "Weekend crew, 1 new for you");
    bench.watch("idle");
    assert_eq!(bench.state().room_return, state::RoomReturn::Conversation);
    let roster = bench.groups().roster()[1..].to_vec();
    bench.groups().push_roster(roster);
    bench.settle();
    assert!(bench.state().on_screen(Screen::Room), "the room goes on");
    assert_eq!(bench.state().room_return.label(), "Back to Home");
    bench.state().leave_session();
    bench.settle();
    assert!(bench.state().on_screen(Screen::Home));
    assert!(bench.has("You no longer have access to Weekend crew."));
}

#[test]
fn home_tells_loading_unreachable_and_no_groups_apart() {
    const UNREACHABLE: &str = "Can't reach the server. Trying again…";
    let mut bench = window(NORMAL);
    bench.scene("connecting");
    let offers_a_group = |bench: &Bench<Window>| {
        bench
            .seen()
            .any(|seen| seen.name == "Add a group" && Part::Page.holds(seen))
    };
    assert!(!bench.groups().loaded());
    assert!(!bench.has(UNREACHABLE));
    assert!(!offers_a_group(&bench), "nobody knows yet");
    // The computer started before its network did.
    let now = std::time::Instant::now();
    bench.groups().lose_connection(now);
    bench.settle();
    assert!(bench.has(UNREACHABLE));
    assert!(bench.has("Try now"));
    assert!(!offers_a_group(&bench), "nobody knows yet");
    let mut bench = window(NORMAL);
    bench.scene("empty");
    assert!(!bench.has(UNREACHABLE));
    assert!(offers_a_group(&bench));
}

#[test]
fn a_profile_that_cannot_be_opened_says_why_and_what_to_keep() {
    let folder = std::path::Path::new(r"C:\Users\sam\AppData\Roaming\clarity");
    let error = clarity_identity::StoreError::Corrupt {
        path: folder.join("identity.json"),
    };
    let window = (NoProfile::new(&error), false);
    let mut bench = Bench::sized(NoProfile::SIZE, window, |ui, (window, read)| {
        *read |= window.show(ui);
    });
    bench.assert_all_named();
    let words: Vec<_> = bench.texts();
    assert!(
        words
            .iter()
            .any(|(text, ..)| text.contains("identity.json is corrupt"))
    );
    for (text, rect, clip) in words {
        assert!(clip.contains_rect(rect), "{text:?} is cut");
    }
    bench.click("Close");
    assert!(bench.state.1);
}

#[test]
fn a_group_that_is_gone_leads_home_and_says_so_once() {
    const GONE: &str = "You no longer have access to Weekend crew.";
    let mut bench = window(NORMAL);
    bench.click_in(Part::Rail, "Weekend crew, 1 new for you");
    let roster = bench.groups().roster()[1..].to_vec();
    bench.groups().push_roster(roster.clone());
    bench.settle();
    assert!(bench.state().on_screen(Screen::Home));
    assert!(bench.has(GONE));
    bench.click("Dismiss");
    bench.groups().push_roster(roster);
    bench.settle();
    assert!(!bench.has(GONE));
}

/// Opens a conversation from a group's settings, or from wherever else.
const FROM_ANYWHERE: [(&str, Way); 3] = [
    ("Message #general", |b| {
        b.click_in(Part::Rail, "Weekend crew, 1 new for you");
    }),
    ("Message #trail-maps", |b| b.palette("trail")),
    ("Message Mara Kovács", |b| b.palette("Mara")),
];

#[test]
fn a_conversation_opens_whatever_an_invitation_or_a_command_is_doing() {
    for scene in [
        "groups.settings-invitations",
        "groups.running",
        "groups.failed",
        "groups.offline",
    ] {
        for (composer, open) in FROM_ANYWHERE {
            println!("{composer} from {scene}");
            let mut bench = window(NORMAL);
            bench.scene(scene);
            let link = "http://127.0.0.1:3000/join#0b6e746969f748158a8602d8347f951b";
            assert_eq!(bench.has(link), scene.ends_with("invitations"));
            open(&mut bench);
            bench.assert_writing(composer, NORMAL);
            assert!(!bench.has(link), "it was for that page only");
        }
    }
}

/// An invitation of the server in Settings.
const CODE: &str = "0b6e746969f748158a8602d8347f951b";

impl Bench<Window> {
    /// Nobody needs a technical word to get in or to link a device.
    #[track_caller]
    fn assert_plain_words(&self) {
        for (text, ..) in self.texts() {
            let words = text.to_lowercase();
            for word in ["key", "token", "identity", "account code", "creator"] {
                assert!(!words.contains(word), "{text:?}");
            }
        }
    }

    /// Joins the group of the invitation that is open, with the keyboard, and
    /// not before that.
    #[track_caller]
    fn join_with_the_keyboard(&mut self) {
        assert_eq!(self.groups().place(), Some(&Place::Invitation));
        self.groups()
            .answer_invitation(Previewed::Offered(InvitationPreview {
                id: "film-club".into(),
                group: "Film club".into(),
                members: 5,
                full: false,
                from: Some("Mara".into()),
            }));
        self.settle();
        assert_eq!(self.focused(), "Mara invited you to Film club");
        let join = GroupCommand::Redeem { token: CODE.into() };
        assert!(!self.groups().sent().contains(&join), "it waits for yes");
        self.tab_to(Modifiers::NONE, "Join group");
        self.key(Key::Enter);
        self.settle();
        assert!(self.groups().sent().contains(&join));
    }
}

#[test]
fn an_invitation_is_pasted_reviewed_and_used_without_the_mouse() {
    let ways: [(&str, Way); 2] = [
        ("Join with a link or code", |b| {
            b.click_in(Part::Page, "Join with a link or code");
        }),
        ("Add a group", |b| b.click_in(Part::Rail, "Add a group")),
    ];
    for (from, open) in ways {
        for whole_link in [false, true] {
            println!("{from}, a link: {whole_link}");
            let mut bench = window(NORMAL);
            open(&mut bench);
            let server = bench.state().store.settings.signaling_server.clone();
            bench.write(&match whole_link {
                true => format!("{server}/join#{CODE}"),
                false => CODE.into(),
            });
            bench.key(Key::Enter);
            bench.settle();
            bench.join_with_the_keyboard();
        }
    }
}

#[test]
fn an_invitation_of_another_server_is_explained_and_leads_there_only_on_request() {
    let link = format!("https://friends.example/join#{CODE}");
    let ways: [(&str, Way); 3] = [
        ("Join with a link or code", |b| {
            b.click_in(Part::Page, "Join with a link or code");
        }),
        ("Add a group", |b| b.click_in(Part::Rail, "Add a group")),
        ("the search", |b| b.keys(Modifiers::COMMAND, Key::K)),
    ];
    for (from, open) in ways {
        println!("{from}");
        let mut bench = window(NORMAL);
        let server = "https://clarity.example";
        bench.state().store.settings.signaling_server = server.into();
        open(&mut bench);
        bench.write(&link);
        bench.key(Key::Enter);
        bench.settle();
        assert!(bench.has("This invitation is for friends.example"));
        assert!(bench.has("Clarity Share uses clarity.example on this computer."));
        assert!(bench.has("Open in browser"));
        assert!(!bench.texts().iter().any(|(text, ..)| text.contains(CODE)));
        // Leaving it there changes nothing.
        bench.key(Key::Escape);
        bench.settle();
        assert_eq!(bench.state().overlay, Overlay::None);
        assert_eq!(bench.state().store.settings.signaling_server, server);
        let link = clarity_protocol::links::AppLink::parse(&link);
        bench
            .state()
            .set_overlay(Overlay::Elsewhere(link.expect("a link")));
        bench.settle();
        bench.click("Use friends.example");
        bench.settle();
        assert_eq!(bench.draft("Server address"), "https://friends.example");
        assert_eq!(bench.state().store.settings.signaling_server, server);
        // Its server is in use now, so the invitation goes on by itself.
        bench.click("Connect");
        bench.settle();
        let now = &bench.state().store.settings.signaling_server;
        assert_eq!(now, "https://friends.example");
        assert!(bench.state().on_screen(Screen::Groups));
        assert_eq!(bench.groups().place(), Some(&Place::Invitation));
        assert!(bench.groups().sent().is_empty(), "and still asks first");
    }
}

#[test]
fn a_link_opened_in_a_browser_shows_what_it_is_for_and_changes_nothing() {
    let (group, device) = (format!("join#{CODE}"), "link#K7QM4RTX9P".to_owned());
    // Whatever is open here at that moment.
    let places: [Way; 4] = [
        |_| {},
        |b| b.scene("linked-devices"),
        |b| b.scene("settings.replace-identity"),
        |b| b.keys(Modifiers::COMMAND, Key::K),
    ];
    for place in places {
        let mut bench = window(NORMAL);
        place(&mut bench);
        let (links, opened) = channel();
        bench.state.app.links = opened;
        let open = |bench: &mut Bench<Window>, server: &str, end: &str| {
            let link = AppLink::parse(&format!("{server}/{end}")).expect("a whole link");
            links.send(link).expect("the app is there");
            bench.settle();
            assert_eq!(bench.groups().linked_account(), None);
            let joins = |sent: &GroupCommand| matches!(sent, GroupCommand::Redeem { .. });
            assert!(!bench.groups().sent().iter().any(joins));
        };
        let here = bench.state().store.settings.signaling_server.clone();
        open(&mut bench, &here, &group);
        assert_eq!(bench.groups().place(), Some(&Place::Invitation));
        assert!(bench.state().on_screen(Screen::Groups));
        assert_eq!(bench.state().overlay, Overlay::None);
        open(&mut bench, &here, &device);
        assert!(bench.has("Use your groups on this device?"));
        for (end, what) in [(&group, "This invitation"), (&device, "This code")] {
            open(&mut bench, "https://friends.example", end);
            assert!(bench.has(&format!("{what} is for friends.example")));
            assert_eq!(bench.state().store.settings.signaling_server, here);
        }
    }
}

#[test]
fn the_first_run_takes_a_link_that_was_opened_in_a_browser() {
    let mut bench = window(NORMAL);
    let (links, opened) = channel();
    bench.state.app.links = opened;
    let open = |code: &str| {
        let link = AppLink::parse(&format!("https://friends.example/join#{code}"));
        links
            .send(link.expect("a whole link"))
            .expect("it is there");
    };
    bench.scene("onboarding");
    bench.state().store.identity = None;
    bench.settle();
    bench.write("Robin");
    bench.key(Key::Enter);
    bench.write("my server");
    bench.key(Key::Enter);
    bench.settle();
    open(CODE);
    bench.settle();
    // It stands where they would have pasted it, and nothing went on yet.
    bench.text("This invitation is for friends.example. You see the group before you join it.");
    assert_eq!(bench.draft("Your name"), "Robin");
    assert!(bench.state().store.identity.is_none());
    bench.click("Continue");
    bench.settle();
    assert_eq!(bench.groups().place(), Some(&Place::Invitation));

    // Whoever has just got their friend code needs no more steps.
    let mut bench = window(NORMAL);
    let (links, opened) = channel();
    bench.state.app.links = opened;
    bench.scene("onboarding-code");
    let server = bench.state().store.settings.signaling_server.clone();
    let link = AppLink::parse(&format!("{server}/join#{CODE}")).expect("a whole link");
    links.send(link).expect("the app is there");
    bench.settle();
    assert_eq!(bench.groups().place(), Some(&Place::Invitation));
    assert!(bench.state().on_screen(Screen::Groups));
}

#[test]
fn the_plus_beside_a_heading_adds_that_kind_of_channel() {
    for (button, kind) in [
        ("Add a voice channel", ChannelKind::Voice),
        ("Add a text channel", ChannelKind::Text),
    ] {
        let mut bench = window(SMALL);
        bench.click_in(Part::Rail, "Weekend crew, 1 new for you");
        bench.click_in(Part::Sidebar, button);
        bench.settle();
        assert_eq!(bench.focused(), "Channel name");
        bench.write("plans");
        bench.key(Key::Enter);
        bench.settle();
        let command = GroupCommand::CreateChannel {
            group_id: "crew".into(),
            name: "plans".into(),
            kind,
        };
        assert!(bench.groups().sent().contains(&command));
    }
}

#[test]
fn a_reordered_list_leaves_the_open_direct_message_and_the_cursor_alone() {
    let composer = "Message Mara Kovács";
    let mut bench = window(NORMAL);
    bench.click_in(Part::Sidebar, "Mara Kovács");
    bench.write("half");
    let row = |bench: &Bench<Window>| {
        let row = bench.first_in(Part::Sidebar, "Mara Kovács");
        row.rect.top()
    };
    let before = (bench.get(composer).rect, row(&bench));
    // Somebody else writes, so their conversation is the newest one now.
    let mut roster = bench.groups().roster().to_vec();
    let mara = roster.iter().position(|g| g.id == "dm-mara").expect("open");
    let mut dan = roster[mara].clone();
    dan.id = "dm-dan".into();
    let direct = dan.direct.as_mut().expect("a direct message");
    direct.peer = Person::Dan.code();
    direct.name = Some(Person::Dan.name().into());
    roster.insert(mara, dan);
    bench.groups().push_roster(roster);
    bench.settle();
    assert_ne!(row(&bench), before.1, "the row moved");
    assert_eq!(bench.get(composer).rect, before.0);
    bench.write(" a sentence");
    assert_eq!(bench.draft(composer), "half a sentence");
    bench.assert_writing(composer, NORMAL);
}

#[test]
fn the_search_field_keeps_the_cursor_when_something_appears_above_it() {
    let mut bench = window(NORMAL);
    bench.click_in(Part::Rail, "Weekend crew, 1 new for you");
    bench.keys(Modifiers::COMMAND, Key::F);
    bench.settle();
    bench.write("cab");
    let top = bench.get("Search messages").rect.top();
    bench.groups().lose_connection(std::time::Instant::now());
    bench.settle();
    let field = bench.get("Search messages");
    assert!(field.rect.top() > top, "a banner is above it");
    bench.write("in");
    assert_eq!(bench.draft("Search messages"), "cabin");
}

/// Rows, headings and marks that say whether somebody is here, or in a call.
fn says_who_is_here(bench: &Bench<Window>) -> Vec<String> {
    let words = |seen: &Seen| [Some(seen.name.clone()), seen.description.clone()];
    let mut said: Vec<_> = bench.seen().flat_map(words).flatten().collect();
    said.retain(|words| {
        ["Online", "Offline", "In Lounge"]
            .iter()
            .any(|w| words.contains(w))
    });
    said
}

#[test]
fn nobody_is_online_or_offline_while_the_server_cannot_be_reached() {
    let mut bench = window(NORMAL);
    bench.click_in(Part::Rail, "Weekend crew, 1 new for you");
    let me = bench.state().own_display_name();
    let before = says_who_is_here(&bench);
    for words in ["Online, 4", "Offline, 2", "In Lounge", "Online", "Offline"] {
        assert!(
            before.iter().any(|said| said == words),
            "{words}: {before:?}"
        );
    }
    let listed = |bench: &Bench<Window>, name| {
        let seen = bench.seen().filter(|seen| seen.name == name);
        seen.filter(|seen| Part::Sidebar.holds(seen)).count()
    };
    assert_eq!(listed(&bench, "Dan Reyes"), 1, "below the call");
    assert!(bench.has(&format!("{me}, online")));

    let groups = bench.groups().roster().to_vec();
    bench.groups().lose_connection(Instant::now());
    bench.settle();
    assert_eq!(says_who_is_here(&bench), [] as [&str; 0]);
    assert!(bench.has("Everyone, 6"));
    assert_eq!(listed(&bench, "Dan Reyes"), 0);
    // Your own card is about this computer, and the banner says why.
    assert!(bench.has(&format!("{me}, offline")));
    assert!(bench.has(crate::state::UNREACHABLE) && bench.has("Try now"));

    bench.groups().reconnect();
    bench.settle();
    bench.groups().answer(Ok(GroupReply::Snapshot { groups }));
    bench.settle();
    assert_eq!(says_who_is_here(&bench), before);
    assert!(bench.has(&format!("{me}, online")));
}

/// Without the server nobody knows what others see.
#[test]
fn others_see_you_as_offline_stands_there_only_while_somebody_knows() {
    let mut bench = window(NORMAL);
    bench.click_in(Part::Rail, "Weekend crew, 1 new for you");
    let me = format!("{} (you)", bench.state().own_display_name());
    let mut groups = bench.groups().roster().to_vec();
    groups[0].show_presence = false;
    let own = |member: &&mut GroupMember| member.role == GroupRole::Owner;
    groups[0].members.iter_mut().find(own).expect("you").online = false;
    bench.groups().push_roster(groups);
    bench.settle();
    bench.click_in(Part::Page, &me);
    bench.settle();
    let said = |bench: &Bench<Window>| {
        const HIDDEN: &str = "Others see you as offline.";
        let says = |seen: &&Seen| {
            [&seen.name, seen.description.as_deref().unwrap_or("")].contains(&HIDDEN)
        };
        bench.seen().filter(says).count()
    };
    assert_eq!(
        said(&bench),
        2,
        "in the list and on your card: {:?}",
        bench.names()
    );
    bench.groups().lose_connection(Instant::now());
    bench.settle();
    assert_eq!(said(&bench), 0);
}

/// The app with a profile that knows this server, before its first frame.
fn started(server: &str) -> (ClarityApp, egui::Context, Folder) {
    let Profile { mut store, folder } = Profile::new("started");
    store.settings.signaling_server = server.into();
    let groups = Groups::connected(&store, vec![]);
    let mut app = ClarityApp::new(AppState::new(store));
    app.groups = groups;
    (app, egui::Context::default(), folder)
}

/// Friends and groups have a connection of their own to the same server. Without a word from the
/// app every other of these tries would wait, together for more than 15 seconds.
#[test]
fn friends_are_tried_again_at_once_when_asked_and_when_the_groups_are_back() {
    let server = std::net::TcpListener::bind("127.0.0.1:0").expect("a port");
    let address = server.local_addr().expect("an address");
    let (mut app, ctx, _folder) = started(&format!("http://{address}"));
    // It hangs up each time.
    let tried = || drop(server.accept().expect("another try"));
    let start = Instant::now();
    app.drive_presence(&ctx);
    tried();
    for _ in 0..4 {
        app.state.presence_view.hurry = true;
        app.drive_presence(&ctx);
        tried();
        app.groups.lose_connection(Instant::now());
        app.groups.reconnect();
        app.groups.deliver();
        app.groups
            .reply(Ok(GroupReply::Snapshot { groups: vec![] }));
        // Those of the demo need no server.
        app.offline = true;
        app.drive_groups(&ctx);
        app.offline = false;
        tried();
    }
    assert!(start.elapsed() < Duration::from_secs(10));
}

#[test]
fn groups_are_tried_again_at_once_when_the_friends_are_back() {
    let (mut app, ctx, _folder) = started("http://127.0.0.1:9");
    // Nobody runs what is started in it, so nothing goes out.
    let idle = tokio::runtime::Builder::new_current_thread().build();
    app.runtime = Some(idle.expect("a runtime"));
    app.drive_presence(&ctx);
    let later = Instant::now() + Duration::from_secs(3600);
    app.groups.lose_connection(later);
    let mut after = |state| {
        let link = app.presence.as_mut().expect("a connection for friends");
        link.hears(clarity_client::presence::PresenceEvent::State(state));
        app.drive_presence(&ctx);
        app.groups.next_try().expect("it is lost")
    };
    assert!(after(PresenceState::Reconnecting) > later);
    assert!(after(PresenceState::Connected) <= Instant::now());
}

/// The banner takes the button away that was just used.
#[test]
fn after_try_now_the_keyboard_goes_on_below_the_banner() {
    let link = |state| crate::state::PresenceLinkState::Running(state);
    for (scene, next) in [
        ("friends", "Friend code"),
        ("quiet.groups.read.home", "Create a room"),
        ("groups.general", "Notifications"),
        ("groups.call", "Chat"),
        ("groups.settings-channels", "Rename general"),
    ] {
        for size in [NORMAL, SMALL] {
            let mut bench = window(size);
            bench.scene(scene);
            let groups = bench.groups().roster().to_vec();
            bench.groups().lose_connection(Instant::now());
            let lost = link(PresenceState::Reconnecting);
            bench.state().presence_view.show(lost);
            bench.settle();
            bench.focus("Try now");
            bench.key(Key::Enter);
            bench.settle();
            assert_eq!(
                bench.focused(),
                "Try now",
                "{scene}: it may take another one"
            );
            bench.groups().reconnect();
            bench.settle();
            bench.groups().answer(Ok(GroupReply::Snapshot { groups }));
            let back = link(PresenceState::Connected);
            bench.state().presence_view.show(back);
            bench.settle();
            assert!(!bench.has("Try now"));
            assert_eq!(bench.focused(), next, "{scene} at {size:?}");
        }
    }
}

#[test]
fn only_the_banner_says_that_the_server_is_away() {
    let mut bench = window(NORMAL);
    // Its messages are read again, which takes long.
    bench.scene("groups.chat-stale");
    assert!(bench.has("Loading"));
    bench.groups().lose_connection(Instant::now());
    bench.settle();
    assert!(bench.has(crate::state::UNREACHABLE));
    assert!(!bench.has("Loading"));
}

/// A screen, a control on it, and something that comes or goes above that control.
const ABOVE_A_CONTROL: [(&str, &str, Way); 8] = [
    ("home", "Join with a link or code", |b| {
        b.state().presence_view.requests.push(Person::Ren.code());
    }),
    ("friends", "Ignore Jules Martin", |b| {
        let requests = &mut b.state().presence_view.requests;
        requests.insert(0, Person::Ren.code());
    }),
    ("friends", "More for Priya Nair", |b| {
        b.state().presence_view.requests.clear()
    }),
    ("groups.settings-channels", "Rename trail-maps", |b| {
        let mut roster = b.groups().roster().to_vec();
        let mut plans = roster[0].channels[0].clone();
        (plans.id, plans.name) = ("plans".into(), "plans".into());
        roster[0].channels.insert(0, plans);
        b.groups().push_roster(roster);
    }),
    ("groups.settings-banned", "Unban Jules Martin", |b| {
        let mut roster = b.groups().roster().to_vec();
        roster[0].bans.insert(0, Person::Ade.code());
        b.groups().push_roster(roster);
    }),
    ("groups.settings-overview", "Rename", |b| {
        b.groups().lose_connection(std::time::Instant::now());
    }),
    ("groups.general", "Notifications", |b| {
        b.groups().lose_connection(std::time::Instant::now());
    }),
    ("home", "Studio North, 2 new for you", |b| {
        let mut roster = b.groups().roster().to_vec();
        let mut other = roster[1].clone();
        (other.id, other.name) = ("other".into(), "Other".into());
        roster.insert(0, other);
        b.groups().push_roster(roster);
    }),
];

#[test]
fn a_control_keeps_the_focus_when_something_comes_or_goes_above_it() {
    let focused = |bench: &Bench<Window>| {
        let mut focused = bench.seen().filter(|seen| seen.focused);
        focused.next().map(|seen| (seen.name.clone(), seen.rect))
    };
    for (scene, control, change) in ABOVE_A_CONTROL {
        let mut bench = window(NORMAL);
        bench.scene(scene);
        bench.focus(control);
        bench.settle();
        let (name, before) = focused(&bench).expect("it can have the focus");
        assert_eq!(name, control);
        change(&mut bench);
        bench.settle();
        let Some((name, after)) = focused(&bench) else {
            panic!("{control:?} on {scene} lost the focus")
        };
        assert_eq!(name, control, "on {scene}");
        assert_ne!(after, before, "{control:?} on {scene} did not move");
    }
}

#[test]
fn the_first_run_takes_a_name_without_a_click() {
    let mut bench = window(NORMAL);
    bench.scene("onboarding-known");
    bench.write("Robin");
    bench.key(Key::Enter);
    bench.settle();
    let identity = bench.state().store.identity.as_ref();
    let code = identity.expect("made just now").friend_code();
    assert!(bench.has("Welcome, Robin"));
    assert!(bench.has(&code), "{:?}", bench.names());
    bench.key(Key::Enter);
    bench.settle();
    assert!(bench.state().on_screen(Screen::Home));
}

#[test]
fn only_the_user_moves_the_cursor_to_another_conversation() {
    let mut bench = window(NORMAL);
    bench.click_in(Part::Rail, "Weekend crew, 1 new for you");
    bench.click_in(Part::Sidebar, "photos");
    bench.write("only for photos");
    let mut roster = bench.groups().roster().to_vec();
    roster[0].channels.retain(|channel| channel.id != "photos");
    bench.groups().push_roster(roster);
    bench.settle();
    assert!(bench.has("You no longer have access to #photos."));
    bench.write(" and nobody else");
    assert_eq!(bench.draft("Message #general"), "");
}

#[test]
fn a_request_becomes_a_conversation_with_the_cursor_in_its_message_box() {
    // You accept theirs, or they accept yours while you wait there.
    for (id, person, yours) in [
        ("dm-ren", Person::Ren, true),
        ("dm-tomas", Person::Tomas, false),
    ] {
        for size in [NORMAL, SMALL] {
            let mut bench = window(size);
            // Another conversation was open before.
            bench.click_in(Part::Rail, "Weekend crew, 1 new for you");
            bench.groups().open_direct(id);
            bench.settle();
            let groups = bench.accepted(id);
            if yours {
                bench.click("Accept");
                bench.settle();
                let accept = GroupCommand::AcceptDirect { id: id.into() };
                assert_eq!(bench.groups().sent().last(), Some(&accept));
                bench.groups().answer(Ok(GroupReply::Snapshot { groups }));
            } else {
                bench.groups().push_roster(groups);
            }
            bench.settle();
            let composer = format!("Message {}", person.name());
            bench.assert_writing(&composer, size);
            bench.write("hello");
            assert_eq!(bench.draft(&composer), "hello");
        }
    }
}

#[test]
fn enter_in_the_palette_opens_the_highlighted_row_after_the_list_changed_its_order() {
    let mut bench = window(NORMAL);
    bench.keys(Modifiers::COMMAND, Key::K);
    // Matches the direct message and the friend, among others.
    bench.write("m");
    let highlighted = |bench: &Bench<Window>| {
        let mut rows = bench.seen().filter(|seen| seen.on == Some(true));
        rows.find(|seen| seen.name.ends_with("trail-maps"))
            .map(|seen| seen.rect.top())
    };
    for _ in 0..30 {
        if highlighted(&bench).is_some() {
            break;
        }
        bench.key(Key::ArrowDown);
    }
    let before = highlighted(&bench).expect("the arrow keys reach it");
    // Somebody makes a channel that fits better, so it goes above.
    let mut roster = bench.groups().roster().to_vec();
    let mut maps = roster[0].channels[0].clone();
    (maps.id, maps.name) = ("maps".into(), "maps".into());
    roster[0].channels.push(maps);
    bench.groups().push_roster(roster);
    bench.settle();
    let after = highlighted(&bench).expect("still highlighted");
    assert_ne!(after, before, "it moved");
    bench.key(Key::Enter);
    bench.settle();
    bench.assert_writing("Message #trail-maps", NORMAL);
}

#[test]
fn an_accepted_request_leaves_the_cursor_in_what_is_open_above_it() {
    let composer = "Message Tomás Ito";
    let mut bench = window(NORMAL);
    bench.scene("groups.sent-request");
    bench.keys(Modifiers::COMMAND, Key::K);
    bench.write("cab");
    let groups = bench.accepted("dm-tomas");
    bench.groups().push_roster(groups);
    bench.settle();
    assert_eq!(bench.draft(composer), "", "it is there, below the palette");
    bench.write("in");
    let Overlay::Palette { query, .. } = &bench.state().overlay else {
        panic!("the palette closed")
    };
    assert_eq!(query, "cabin");

    let mut bench = window(NORMAL);
    bench.scene("groups.sent-request");
    bench.state().open_create();
    bench.settle();
    let inside = bench.focused().to_owned();
    assert_ne!(inside, "", "a dialog has the cursor");
    let groups = bench.accepted("dm-tomas");
    bench.groups().push_roster(groups);
    bench.settle();
    assert!(bench.has(composer));
    assert_eq!(bench.focused(), inside);
}

#[test]
fn the_chat_beside_a_call_never_takes_the_cursor() {
    let mut bench = window(NORMAL);
    let ctx = bench.ctx.clone();
    bench.groups().call_demo(&ctx);
    bench.click_in(Part::Rail, "Weekend crew, 1 new for you");
    // This one has no message box that could take it.
    bench.groups().open_direct("dm-ren");
    bench.settle();
    assert!(bench.groups().open_call());
    bench.settle();
    assert!(bench.has("Message #general"), "the chat is beside the call");
    assert_ne!(bench.focused(), "Message #general");
}

/// Dan's row under the voice channel says the same as Dan's tile, whether you
/// watch or not.
#[test]
fn a_paused_screen_says_so_everywhere_and_never_that_it_is_live() {
    let mut bench = window(NORMAL);
    bench.scene("groups.call");
    let ctx = bench.ctx.clone();
    assert!(bench.has("LIVE"));
    assert!(!bench.has("Paused"));
    bench.groups().call_pauses(&ctx, true);
    bench.settle();
    assert!(bench.has("Paused"), "in the sidebar");
    assert!(bench.has("Dan Reyes, Mic on, Screen paused"), "on the tile");
    assert!(!bench.has("LIVE"));
    bench.groups().call_pauses(&ctx, false);
    bench.settle();
    assert!(bench.has("LIVE"));
}

#[test]
fn deafened_reads_the_same_in_the_sidebar_and_on_your_tile() {
    let mut bench = window(NORMAL);
    bench.scene("groups.call-deafened");
    let marks = bench.seen().filter(|seen| seen.name == "Deafened").count();
    assert_eq!(marks, 2, "the row and the tile");
    let you = |seen: &&Seen| seen.name.ends_with("Deafened, you");
    assert_eq!(bench.seen().filter(you).count(), 1);
}

#[test]
fn a_person_under_a_voice_channel_opens_the_card_with_their_volume() {
    let mut bench = window(NORMAL);
    bench.scene("groups.call-away");
    bench.click_in(Part::Sidebar, "Mara Kovács");
    assert!(bench.has("Copy friend code"));
    assert!(bench.has("Volume for Mara Kovács"));
    bench.key(Key::Escape);
    bench.settle();
    // Nobody can be louder for you in a call you are not in.
    bench.click("Leave call");
    bench.settle();
    bench.click_in(Part::Sidebar, "Mara Kovács");
    assert!(bench.has("Copy friend code"));
    assert!(!bench.has("Volume for Mara Kovács"));
}

#[test]
fn the_card_of_a_person_starts_at_what_one_would_do_with_them() {
    let mut bench = window(NORMAL);
    bench.scene("groups.members");
    let mut groups = bench.groups().roster().to_vec();
    for who in &mut groups[0].members {
        // Everybody is in one place only, the list.
        who.voice_channel_id = None;
        who.blocked = who.name.as_deref() == Some("Dan Reyes");
    }
    let tomas = groups[0].members[4].code.clone();
    bench.groups().push_roster(groups);
    bench.settle();
    let opens = |bench: &mut Bench<Window>, person: &str, first: &str| {
        bench.focus(person);
        bench.key(Key::Enter);
        bench.settle();
        assert_eq!(bench.focused(), first, "{person}");
        bench.key(Key::Escape);
        bench.settle();
        assert_eq!(bench.focused(), person);
    };
    opens(&mut bench, "Mara Kovács", "Message");
    opens(&mut bench, "Dan Reyes", "Unblock");
    opens(&mut bench, "Ren Aoki", "Answer request");
    opens(&mut bench, "Sam (you)", "Copy friend code");
    // Asked already, and then a friend as well, so that nothing is left to do.
    opens(&mut bench, "Tomás Ito", "Add friend");
    bench.state().add_friend(&tomas);
    opens(&mut bench, "Tomás Ito", "Copy friend code");
}

/// The answer takes away the button that was just used.
#[test]
fn the_keyboard_goes_on_in_a_card_to_what_is_left_to_do() {
    let mut bench = window(NORMAL);
    bench.scene("groups.members");
    let groups = bench.groups().roster().to_vec();
    let mut before = groups.clone();
    let tomas = groups[0].members[4].code.clone();
    before.retain(|group| group.direct.as_ref().is_none_or(|d| d.peer != tomas));
    bench.groups().push_roster(before);
    bench.settle();
    bench.focus("Tomás Ito");
    bench.key(Key::Enter);
    bench.settle();
    assert_eq!(bench.focused(), "Message");
    bench.key(Key::Enter);
    bench.settle();
    assert_eq!(bench.focused(), "Message", "on its way");
    bench.groups().answer(Ok(GroupReply::Snapshot { groups }));
    bench.settle();
    assert!(bench.has("Waiting for Tomás Ito to accept."));
    assert_eq!(bench.focused(), "Add friend");
    bench.key(Key::Enter);
    bench.settle();
    assert!(!bench.has("Add friend"));
    assert_eq!(bench.focused(), "Copy friend code");
}

/// The answer brings the new members, so the question, the card below it and the row go together.
#[test]
fn the_keyboard_goes_from_the_card_of_a_removed_member_to_the_next_row() {
    // The groups can also change right before the answer.
    for early in [false, true] {
        let mut bench = window(NORMAL);
        bench.scene("groups.members");
        bench.focus("Tomás Ito");
        for button in ["More", "Remove from group", "Remove Tomás Ito"] {
            bench.key(Key::Enter);
            bench.settle();
            bench.focus(button);
        }
        bench.key(Key::Enter);
        bench.settle();
        let mut groups = bench.groups().roster().to_vec();
        let tomas = |member: &GroupMember| member.name.as_deref() == Some("Tomás Ito");
        groups[0].members.retain(|member| !tomas(member));
        if early {
            bench.groups().push_roster(groups.clone());
            bench.settle();
            assert_eq!(bench.focused(), "Remove Tomás Ito", "until it is answered");
        }
        bench.groups().answer(Ok(GroupReply::Snapshot { groups }));
        bench.settle();
        assert!(!bench.has("Tomás Ito"));
        assert_eq!(bench.focused(), "Ren Aoki", "early: {early}");
    }
}

/// The conversation takes its page and every control on it along.
#[test]
fn whoever_ends_a_conversation_by_keyboard_goes_on_at_home() {
    let gone = |bench: &mut Bench<Window>| {
        let mut groups = bench.groups().roster().to_vec();
        groups.retain(|group| group.id != "dm-mara");
        groups
    };
    let mut bench = window(NORMAL);
    bench.scene("groups.dm");
    for (control, key) in [("More", Key::Enter), ("End conversation", Key::Enter)] {
        bench.focus(control);
        bench.key(key);
        bench.settle();
    }
    bench.key(Key::Tab);
    bench.settle();
    assert_eq!(bench.focused(), "End conversation");
    bench.key(Key::Enter);
    bench.settle();
    let groups = gone(&mut bench);
    bench.groups().answer(Ok(GroupReply::Snapshot { groups }));
    bench.settle();
    assert!(bench.state().on_screen(Screen::Home));
    assert!(bench.get_as(Role::Heading, "Home").focused);
    // When the server took it away, the key that is just being pressed was meant for the page. The
    // title does nothing with it.
    let mut bench = window(NORMAL);
    bench.scene("groups.dm");
    bench.focus("More");
    let groups = gone(&mut bench);
    bench.groups().push_roster(groups);
    bench.settle();
    let before: Vec<_> = bench.names().into_iter().map(str::to_owned).collect();
    bench.key(Key::Enter);
    bench.settle();
    assert!(bench.get_as(Role::Heading, "Home").focused);
    assert_eq!(bench.names(), before);
}

/// Its button is gone with the page before it.
#[test]
fn whoever_comes_to_a_page_by_keyboard_starts_at_its_title() {
    let ways: [(&str, &[&str], &str); 5] = [
        ("groups", &["Weekend crew", "Group settings"], "Overview"),
        ("groups", &["Weekend crew", "Invite people"], "Invitations"),
        ("groups.privacy", &["Back"], "Home"),
        (
            "groups.offline.home",
            &["Accept messages from Ren Aoki"],
            REQUEST,
        ),
        ("home", &["Accept messages from Ren Aoki"], REQUEST),
    ];
    const REQUEST: &str = "Ren Aoki wants to message you";
    for (scene, controls, title) in ways {
        let mut bench = window(NORMAL);
        bench.scene(scene);
        for control in controls {
            bench.focus(control);
            bench.key(Key::Enter);
            bench.settle();
        }
        assert_eq!(bench.focused(), title);
        // The rail and the sidebar are before it.
        bench.key(Key::Tab);
        bench.settle();
        let next = bench.seen().find(|seen| seen.focused).expect("a control");
        assert!(next.control && Part::Page.holds(next), "{next:?}");
        // Nothing moves for somebody with a mouse.
        let mut bench = window(NORMAL);
        bench.scene(scene);
        for control in controls {
            bench.click(control);
            bench.settle();
        }
        assert!(bench.has(title));
        assert_eq!(bench.focused(), "");
    }
    // Esc takes the focus from everything.
    let mut bench = window(NORMAL);
    bench.scene("groups.privacy");
    bench.focus("Back");
    bench.key(Key::Escape);
    bench.settle();
    assert_eq!(bench.focused(), "Home");
}

#[test]
fn a_name_or_a_picture_in_the_history_opens_the_card_of_that_person() {
    let mut bench = window(NORMAL);
    bench.scene("groups.general");
    let name = "Profile of Priya Nair";
    let first = bench.get_as(egui::accesskit::Role::Button, name).rect;
    for at in [first.center(), first.left_center() - vec2(30.0, 0.0)] {
        assert!(!bench.has("Message"));
        bench.click_at(at);
        bench.settle();
        assert!(bench.has("Message"), "{at}");
        // Who this is comes before what one can do.
        let names = bench.names();
        let last = |name: &str| names.iter().rposition(|own| *own == name);
        assert!(last("Priya Nair") < last("More"), "{names:?}");
        bench.key(Key::Escape);
        bench.settle();
    }
}

#[test]
fn a_picture_opens_over_the_window_and_closes_when_another_page_takes_it() {
    let mut bench = window(NORMAL);
    bench.scene("groups.chat-files");
    bench.click("Open tent.png");
    bench.settle();
    assert!(bench.has("tent.png"));
    bench.key(Key::Escape);
    bench.settle();
    assert!(!bench.has("tent.png"));
    assert_eq!(bench.focused(), "Open tent.png");
    bench.scene("groups.chat-picture");
    assert!(bench.has("Actual size"));
    for page in ["home", "groups.general"] {
        bench.scene(page);
        assert!(!bench.has("Actual size"), "{page}");
    }
}

/// BUGS.md, D37.
#[test]
fn a_channel_reads_from_its_header_over_its_messages_to_its_members() {
    let mut bench = window(NORMAL);
    bench.scene("groups.general");
    let names = bench.names();
    let order = [
        "Add a voice channel",
        "Search messages",
        "Messages",
        "Attach a file",
        "Message #general",
        "Add an emoji",
        "Online, 4",
    ];
    let order = order.map(|name| names.iter().position(|own| *own == name));
    assert!(order[0].is_some() && order.is_sorted(), "{order:?}");
}

/// BUGS.md, D35.
#[test]
fn the_chat_beside_a_call_begins_right_below_the_header() {
    let mut bench = window(NORMAL);
    bench.scene("groups.call");
    let boxes = bench.boxes();
    let corner = NORMAL.to_pos2();
    let mut panels = boxes
        .iter()
        .filter(|shape| shape.fill == theme::Palette::clarity().panel);
    let chat = panels.find(|panel| panel.rect.max == corner);
    // Its button stands in the middle of the header, which has a line below.
    let line = bench.get("Chat").rect.center().y + 24.0;
    let top = chat.expect("the chat").rect.top();
    assert!((line..=line + 1.0).contains(&top), "{top} and {line}");
}

#[test]
fn a_conversation_that_is_over_offers_only_what_still_works() {
    for (scene, writable) in [("groups.dm", true), ("groups.ended-dm", false)] {
        let mut bench = window(NORMAL);
        bench.scene(scene);
        for control in ["Notifications", "Attach a file", "Add an emoji"] {
            assert_eq!(bench.has(control), writable, "{control} in {scene}");
        }
        assert!(bench.has("Search messages") && bench.has("More"));
        let readers = match writable {
            true => "You, Mara Kovács and whoever runs the server",
            false => "You and whoever runs the server",
        };
        bench.text(&format!(
            "Messages are saved on your server. {readers} can read them."
        ));
    }
}

/// The other person ends it. The messages stay away until the user asks, but the page says why.
#[test]
fn a_conversation_that_ends_on_screen_says_so_and_offers_what_was_said() {
    for size in [NORMAL, SMALL] {
        let mut bench = window(size);
        bench.scene("groups.dm");
        bench.assert_writing("Message Mara Kovács", size);
        bench.groups().end_demo("dm-mara");
        bench.settle();
        bench.text("This conversation has ended");
        assert!(bench.spoken().contains(&"This conversation has ended"));
        assert!(!bench.has("Message Mara Kovács") && !bench.has("Messages"));
        bench.click("Show messages");
        bench.settle();
        assert!(!bench.has("Show messages") && !bench.has("Message Mara Kovács"));
        bench.text(
            "You and whoever runs the server can still read it. To write again, message Mara Kovács \
             from a group you share.",
        );
    }
}

#[test]
fn the_keyboard_waits_where_the_old_messages_will_be() {
    let mut bench = window(NORMAL);
    bench.scene("groups.dm");
    bench.groups().end_demo("dm-mara");
    bench.settle();
    bench.focus("Show messages");
    bench.key(Key::Enter);
    bench.settle();
    assert_eq!(bench.focused(), "Loading");
}

#[test]
fn a_running_command_leaves_every_page_and_sidebar_alone() {
    for scene in [
        "home",
        "groups",
        "groups.dm",
        "groups.call",
        "groups.settings-members",
    ] {
        let mut bench = window(NORMAL);
        bench.scene(scene);
        let texts = |bench: &Bench<Window>| -> Vec<_> {
            bench.texts().into_iter().map(|(text, ..)| text).collect()
        };
        let before = texts(&bench);
        assert!(before.len() > 20, "{scene} has something to blank");
        // Nothing here starts it, so nothing here has progress to show.
        bench.groups().issue(GroupCommand::Leave {
            group_id: "studio".into(),
        });
        bench.settle();
        assert!(bench.groups().busy());
        assert_eq!(texts(&bench), before, "{scene} while it runs");
        bench.groups().answer(Err(GroupError::Conflict));
        bench.settle();
        assert!(!bench.groups().busy());
        assert_eq!(texts(&bench), before, "{scene} after it failed");
    }
}

/// Everything that opens or joins a room, from Home during a call.
const INTO_A_ROOM: [(&str, Way); 10] = [
    ("the Create dialog", |b| {
        b.keys(Modifiers::COMMAND, Key::N);
        b.settle();
        b.click("Create room");
        b.settle();
    }),
    ("the Join dialog", |b| {
        b.palette("Join with a link");
        b.write(ROOM);
        b.key(Key::Enter);
        b.settle();
    }),
    ("a friend's room on Home", |b| {
        b.click_in(Part::Page, "Join Mara Kovács's room")
    }),
    ("a friend's room on Friends", |b| {
        b.click_in(Part::Sidebar, "Friends");
        b.click_in(Part::Page, "Join Mara Kovács's room");
    }),
    ("a friend's room in the sidebar", |b| {
        b.click_in(Part::Sidebar, "Join Mara Kovács's room");
    }),
    ("a friend's room in the palette", |b| b.palette("Join Mara")),
    ("a link in a message", |b| {
        b.scene("groups.chat-words");
        b.click("Join room");
        b.settle();
    }),
    ("a link in a message that is on its way", |b| {
        if !b.has("Join room") {
            let server = b.state().store.settings.signaling_server.clone();
            b.click_in(Part::Page, "trail-maps");
            b.write(&format!("{server}/r/ROOMAAAA#key"));
            b.key(Key::Enter);
            b.settle();
        }
        b.click("Join room");
        b.settle();
    }),
    ("a notification", |b| {
        // What `tray::pump` does with a click on one.
        b.state().join_room(ROOM.into());
        b.settle();
    }),
    ("the Quick Share shortcut", |b| {
        #[cfg(windows)]
        b.state().quick_share(
            clarity_client::CaptureTarget::Display(1),
            "Display 1".into(),
        );
        #[cfg(not(windows))]
        b.state().open_room();
        b.settle();
    }),
];

#[test]
fn your_name_goes_back_to_its_place_when_a_call_ends() {
    let mut bench = window(NORMAL);
    let places =
        |bench: &Bench<Window>| ["Copy friend code", "Settings"].map(|name| bench.get(name).rect);
    let before = places(&bench);
    bench.scene("call-away");
    assert!(bench.has("Leave call"));
    assert_eq!(places(&bench), before, "the call is above it");
    bench.click("Leave call");
    bench.settle();
    assert!(!bench.has("Leave call"));
    assert_eq!(places(&bench), before);
}

#[test]
fn every_way_into_a_room_asks_before_the_call_ends() {
    for (from, start) in INTO_A_ROOM {
        let mut bench = window(NORMAL);
        bench.scene("call-away");
        assert!(bench.groups().call().is_some());
        start(&mut bench);
        assert!(bench.has("Leave the call in Lounge?"), "{from} asks");
        assert!(
            bench.groups().call().is_some(),
            "{from} waits for the answer"
        );
        bench.click("Stay in call");
        bench.settle();
        assert!(bench.groups().call().is_some());
        assert!(bench.state().starting.is_none());
        // Closes the dialog that it came from, if there was one.
        bench.key(Key::Escape);
        bench.settle();
        assert_eq!(bench.state().overlay, Overlay::None);
        start(&mut bench);
        let leave = bench
            .names()
            .into_iter()
            .find(|name| name.starts_with("Leave and "));
        let leave = leave.expect("a way to go on").to_owned();
        bench.click(&leave);
        bench.settle();
        assert!(bench.groups().call().is_none(), "{from} goes on");
        assert_eq!(bench.state().overlay, Overlay::None);
        assert!(bench.state().starting.is_none());
    }
}

#[test]
fn staying_in_the_call_goes_back_to_the_dialog_with_the_link_still_there() {
    let mut bench = window(NORMAL);
    bench.scene("call-away");
    bench.palette("Join with a link");
    bench.write(ROOM);
    bench.key(Key::Enter);
    bench.settle();
    // Esc says the same as the button.
    bench.key(Key::Escape);
    bench.settle();
    assert!(bench.get("Link or code").focused);
    // The field hides what it holds, because a link lets somebody in.
    let draft = ROOM.into();
    let wrong = false;
    assert_eq!(bench.state().overlay, Overlay::Join { draft, wrong });
    assert!(bench.groups().call().is_some());
}

/// Everything that joins a call while a room is open.
const INTO_A_CALL: [(&str, Way); 2] = [
    ("the sidebar", |b| {
        b.click_in(Part::Rail, "Weekend crew, 1 new for you");
        b.click_in(Part::Sidebar, "Lounge");
    }),
    ("Home", |b| {
        b.click_in(Part::Rail, "Home, 4 new for you");
        b.click_in(Part::Page, "Join Lounge");
    }),
];

#[test]
fn every_way_into_a_call_asks_before_a_watched_room_is_left() {
    for (from, start) in INTO_A_CALL {
        let mut bench = window(NORMAL);
        bench.watch("idle");
        start(&mut bench);
        assert!(bench.has("Leave the room?"), "{from} asks");
        bench.click("Stay in room");
        bench.settle();
        assert!(bench.state().session.watching().is_some());
        start(&mut bench);
        bench.click("Leave and join call");
        bench.settle();
        assert!(bench.state().session.is_none(), "{from} goes on");
        assert!(bench.state().starting.is_none());
    }
}

#[test]
fn joining_a_call_closes_the_hosted_room_only_after_yes() {
    let mut bench = window(NORMAL);
    let ctx = bench.ctx.clone();
    bench.state.app.seed_demo_presenter(&ctx, "live");
    bench.settle();
    let closing = |bench: &Bench<Window>| {
        let view = bench
            .state
            .app
            .state
            .session
            .hosting()
            .expect("still hosting");
        view.open().expect("still open").closing
    };
    let (_, start) = INTO_A_CALL[0];
    start(&mut bench);
    assert!(bench.has("Close your room?"));
    bench.click("Keep room open");
    bench.settle();
    assert!(!closing(&bench));
    start(&mut bench);
    bench.click("Close and join call");
    bench.settle();
    assert!(closing(&bench));
    assert!(!bench.state().starting.is_none(), "the call waits for that");
    let Session::Hosting { view, .. } = &mut bench.state().session else {
        panic!("still hosting")
    };
    view.on(host::HostEvent::Ended(host::HostEnd::Closed));
    bench.settle();
    assert!(bench.state().starting.is_none());
}

/// Everything that quits, besides the tray.
const QUITS: [(&str, Way); 3] = [
    ("closing the window", |b| assert!(!b.close(), "it asks")),
    ("the search", |b| b.palette("Quit")),
    ("the keyboard", |b| {
        b.keys(Modifiers::COMMAND, Key::Q);
        b.settle();
    }),
];

#[test]
fn only_a_confirmed_restart_hands_off_the_update_after_leaving_the_call() {
    for restart in [true, false] {
        let mut bench = window(NORMAL);
        bench.scene("call-away");
        let (sender, receiver) = channel();
        bench.state.app.on_update = sender;
        bench.state().updates = updates::tests::ready();
        bench.state().open_settings(state::SettingsSection::About);
        bench.settle();
        bench.click("Restart and update");
        bench.settle();
        assert!(bench.has("Restart Clarity Share to update?"));
        bench.click("Stay in call");
        bench.settle();
        assert!(bench.groups().call().is_some());
        assert_eq!(bench.state().exit, Exit::Stays);
        assert!(receiver.try_recv().is_err());
        if restart {
            bench.click("Restart and update");
        } else {
            bench.state().quit();
        }
        bench.settle();
        assert!(receiver.try_recv().is_err());
        bench.click(if restart {
            "Leave and restart"
        } else {
            "Leave and quit"
        });
        bench.settle();
        assert!(bench.groups().call().is_none());
        assert_eq!(bench.state().exit, Exit::Leaves);
        assert_eq!(receiver.try_recv().is_ok(), restart);
        assert!(receiver.try_recv().is_err());
    }
}

#[test]
fn quitting_asks_before_it_ends_a_call_and_only_then_lets_the_window_go() {
    for (from, quit) in QUITS {
        let mut bench = window(NORMAL);
        bench.scene("call-away");
        quit(&mut bench);
        bench.settle();
        assert!(bench.has("Quit Clarity Share?"), "{from} asks");
        bench.click("Stay in call");
        bench.settle();
        assert!(bench.groups().call().is_some());
        assert_eq!(bench.state().exit, Exit::Stays);
        quit(&mut bench);
        bench.settle();
        bench.asked();
        bench.click("Leave and quit");
        bench.settle();
        assert!(bench.groups().call().is_none(), "{from} goes on");
        assert!(bench.asked().contains(&egui::ViewportCommand::Close));
        assert!(bench.close(), "nothing keeps the window any more");
    }
}

#[test]
fn an_update_waits_for_explicit_consent_before_discarding_an_unsent_recording() {
    let mut bench = window(NORMAL);
    bench.scene("groups.record-running");
    let (sender, receiver) = channel();
    bench.state.app.on_update = sender;
    bench.state().updates = updates::tests::ready();
    bench.state().open_settings(state::SettingsSection::About);
    bench.settle();
    bench.click("Restart and update");
    bench.settle();
    assert!(bench.has("Restart Clarity Share to update?"));
    assert!(bench.has("Discard and restart"));
    bench.key(Key::Enter);
    bench.settle();
    assert!(bench.groups().has_recording());
    assert_eq!(bench.state().exit, Exit::Stays);
    assert!(receiver.try_recv().is_err());
    if !bench.has("Keep it") {
        bench.click("Restart and update");
        bench.settle();
    }
    bench.click("Keep it");
    bench.settle();
    assert!(bench.groups().has_recording());
    assert_eq!(bench.state().exit, Exit::Stays);
    assert!(receiver.try_recv().is_err());
    bench.click("Restart and update");
    bench.settle();
    bench.click("Discard and restart");
    bench.settle();
    assert_eq!(bench.state().exit, Exit::Leaves);
    assert!(receiver.try_recv().is_ok());
    assert!(receiver.try_recv().is_err());
}

#[test]
fn quitting_asks_before_a_recording_is_lost() {
    for scene in ["record-running", "record-look"] {
        for (from, quit) in QUITS {
            // The look at it lies over everything else.
            if scene == "record-look" && from != "closing the window" {
                continue;
            }
            let mut bench = window(NORMAL);
            bench.scene(&format!("groups.{scene}"));
            quit(&mut bench);
            bench.settle();
            assert!(bench.has("Quit Clarity Share?"), "{scene}, {from}");
            // Whoever is typing presses Enter without looking.
            bench.key(Key::Enter);
            bench.settle();
            assert!(bench.groups().has_recording(), "{scene}, {from}");
            assert!(!bench.asked().contains(&egui::ViewportCommand::Close));
            quit(&mut bench);
            bench.settle();
            bench.click("Keep it");
            bench.settle();
            assert!(bench.groups().has_recording());
            quit(&mut bench);
            bench.settle();
            bench.asked();
            bench.click("Discard and quit");
            bench.settle();
            assert!(bench.asked().contains(&egui::ViewportCommand::Close));
        }
    }
}

#[test]
fn a_recording_goes_to_the_conversation_where_it_began() {
    let mut bench = window(NORMAL);
    bench.scene("groups.record-look");
    bench.scene("groups.dm");
    assert!(bench.has("Only you have seen it so far."));
    bench.click("Send to #general");
    bench.settle();
    assert!(!bench.has("Your recording"));
    assert!(bench.groups().has_recording(), "the server hasn't got it");
    let failed = "Screen recording.webm wasn't sent";
    assert!(!bench.has(failed), "that is another conversation");
    // There is no server here, so it waits there for another try.
    bench.scene("groups.general");
    bench.groups().open_channel("crew", "general");
    bench.settle();
    assert!(bench.has(failed));
    assert!(bench.has("Try again"));
}

#[test]
fn a_recording_that_nobody_wants_leaves_its_conversation_as_it_was() {
    // Its name depends on what this computer can record.
    let plus = |bench: &Bench<Window>| {
        let mut all = bench.seen();
        all.find(|it| it.name.starts_with("Attach"))
            .unwrap()
            .enabled
    };
    let mut bench = window(NORMAL);
    bench.scene("groups.record-look");
    assert!(!plus(&bench));
    bench.click("Discard");
    bench.settle();
    assert!(!bench.groups().has_recording());
    assert!(plus(&bench));
}

#[test]
fn a_recording_waits_in_the_message_box_when_its_look_is_closed() {
    let mut bench = window(NORMAL);
    bench.scene("groups.record-look");
    bench.key(Key::Escape);
    bench.settle();
    assert!(!bench.has("Your recording"));
    let waits = |bench: &Bench<Window>| {
        let mut all = bench.seen();
        all.any(|it| it.name.starts_with("Screen recording.webm, "))
    };
    assert!(waits(&bench));
    // It is nowhere else, so quitting asks.
    assert!(bench.groups().has_recording());
    assert!(!bench.close());
    bench.settle();
    assert!(bench.has("Quit Clarity Share?"));
    bench.click("Keep it");
    bench.settle();
    // Another look at it changes nothing.
    bench.click("Review and send");
    bench.settle();
    assert!(bench.has("Your recording") && !waits(&bench));
    bench.key(Key::Escape);
    bench.settle();
    assert!(waits(&bench) && bench.groups().has_recording());
    bench.click("Remove file");
    bench.settle();
    assert!(!waits(&bench) && !bench.groups().has_recording());
}

#[test]
fn a_recording_that_was_not_sent_goes_back_to_the_message_box_before_it_can_be_removed() {
    let mut bench = window(NORMAL);
    bench.scene("groups.record-look");
    bench.click("Send to #general");
    bench.settle();
    assert!(bench.has("Screen recording.webm wasn't sent"));
    bench.click("Stop sending");
    bench.settle();
    let waits = "Screen recording.webm, ";
    assert!(bench.seen().any(|it| it.name.starts_with(waits)));
    assert!(bench.groups().has_recording() && bench.has("Review and send"));
    bench.click("Remove file");
    bench.settle();
    assert!(!bench.groups().has_recording());
}

#[test]
fn a_recording_goes_out_only_from_the_look_at_it() {
    let mut bench = window(NORMAL);
    bench.scene("groups");
    // The button that opened the menu, and is off while there is a recording.
    bench.focus("Attach a file");
    bench.scene("groups.record-look");
    bench.key(Key::Escape);
    bench.settle();
    // Whoever closed it goes on with the text, and the text goes alone.
    assert_eq!(bench.focused(), "Message #general");
    assert!(!bench.has("Send"));
    bench.key(Key::Enter);
    bench.settle();
    bench.write("One moment");
    bench.key(Key::Enter);
    bench.settle();
    let waits = "Screen recording.webm, ";
    assert!(bench.seen().any(|it| it.name.starts_with(waits)));
    bench.click("Review and send");
    bench.settle();
    assert!(bench.has("Only you have seen it so far."));
    bench.click("Send to #general");
    bench.settle();
    // There is no server here.
    assert!(bench.has("Screen recording.webm wasn't sent"));
}

#[test]
fn a_recording_outlives_the_conversation_that_it_was_for() {
    for sent in [false, true] {
        let mut bench = window(NORMAL);
        bench.scene("groups.record-look");
        match sent {
            true => bench.click("Send to #general"),
            false => bench.key(Key::Escape),
        }
        bench.settle();
        assert!(!bench.has("Your recording"));
        bench.scene("groups.no-channels");
        assert!(bench.has("Your recording") && !bench.has("Record again"));
        assert!(bench.has("Download") && bench.groups().has_recording());
        bench.click("Discard");
        bench.settle();
        assert!(!bench.has("Your recording") && !bench.groups().has_recording());
    }
}

#[test]
fn a_recording_for_a_conversation_that_is_gone_can_only_be_saved() {
    let mut bench = window(NORMAL);
    bench.scene("groups.record-gone");
    let gone = "You can't send it to this conversation any more. Download it to keep it.";
    assert!(bench.has(gone));
    bench.key(Key::Escape);
    bench.settle();
    assert!(bench.has(gone), "closing would lose it");
    // Nothing is written in a test, so it fails. The recording is still there.
    let own = bench.seen().filter(|it| it.name == "Download").last();
    let own = own.unwrap().rect.center();
    bench.click_at(own);
    bench.settle();
    assert!(bench.has("Can't save the recording. Check your Downloads folder."));
    assert!(bench.groups().has_recording());
    bench.click("Discard");
    bench.settle();
    assert!(!bench.groups().has_recording());
}

#[test]
fn a_recording_with_the_microphone_says_that_the_call_does_not_hear_you() {
    for (scene, muted) in [("record-running", false), ("record-muted", true)] {
        let mut bench = window(NORMAL);
        bench.scene("groups.call-talking");
        bench.scene(&format!("groups.general.{scene}"));
        assert_eq!(bench.has("You're muted in the call"), muted);
        let call = bench.groups().call().unwrap();
        assert_eq!(call.phase.mic_on(), !muted);
    }
}

#[test]
fn a_recording_goes_on_beside_a_call_a_shared_screen_and_a_room() {
    let runs = "Recording your screen 0:42";
    let mut bench = window(NORMAL);
    bench.scene("groups.call-sharing");
    bench.scene("groups.general.record-running");
    assert!(bench.has(runs) && bench.has("Sharing your screen"));
    let role = bench.groups().call_role();
    assert!(matches!(role, state::CallRole::In { sharing: true, .. }));
    bench.groups().call_act(groups::CallAct::Leave);
    bench.settle();
    assert!(bench.has(runs), "it isn't a part of the call");

    let mut bench = window(NORMAL);
    bench.scene("groups.record-running");
    let ctx = bench.ctx.clone();
    bench.state.app.seed_demo_presenter(&ctx, "live");
    bench.settle();
    assert!(bench.has(runs));
    bench.click("Stop");
    bench.settle();
    assert!(bench.state().session.hosting().is_some(), "the room stays");
}

#[test]
fn the_bar_of_a_recording_is_on_every_page() {
    for size in [NORMAL, SMALL] {
        let mut bench = window(size);
        bench.scene("groups.record-running");
        for page in ["home", "friends", "settings", "groups"] {
            bench.scene(page);
            assert!(bench.has("Recording your screen 0:42"), "{page}");
            assert!(bench.has("Stop"), "{page}");
            bench.assert_no_id_clash();
        }
        bench.click("Stop");
        bench.settle();
        assert!(bench.has("Getting your recording ready…"));
        assert!(!bench.get("Stop").enabled);
    }
}

#[test]
fn quitting_needs_no_question_when_nothing_would_be_missed() {
    for scene in ["home", "groups", "onboarding"] {
        let mut bench = window(NORMAL);
        bench.scene(scene);
        assert!(!bench.close(), "it leaves first");
        assert!(bench.asked().contains(&egui::ViewportCommand::Close));
        assert!(bench.close(), "{scene}");
    }
    // Watching is over when the window goes.
    let mut bench = window(NORMAL);
    bench.watch("idle");
    bench.close();
    assert!(bench.close());
}

#[test]
fn quitting_closes_the_users_room_first_unless_the_server_is_away() {
    for away in [false, true] {
        let mut bench = window(NORMAL);
        let ctx = bench.ctx.clone();
        bench.state.app.seed_demo_presenter(&ctx, "live");
        let on = |bench: &mut Bench<Window>, event| {
            let Session::Hosting { view, .. } = &mut bench.state().session else {
                panic!("hosting")
            };
            view.on(event);
            bench.settle();
        };
        let lost = away.then(std::time::Instant::now);
        on(&mut bench, host::HostEvent::Reconnecting(lost));
        bench.close();
        bench.settle();
        assert!(bench.has("Quitting closes your room for everyone in it."));
        bench.click("Close room and quit");
        bench.settle();
        if !away {
            assert_eq!(bench.state().exit, Exit::Stays, "the room closes first");
            on(&mut bench, host::HostEvent::Ended(host::HostEnd::Closed));
        }
        assert_eq!(bench.state().exit, Exit::Leaves);
        assert!(bench.close());
    }
}

#[test]
fn switching_text_keeps_the_same_call_and_clickable_capture_controls() {
    for size in [NORMAL, SMALL] {
        let mut bench = window(size);
        bench.scene("groups.call-sharing");
        bench.groups().call_act(groups::CallAct::Unmute);
        let ctx = bench.ctx.clone();
        bench.groups().call_says(&ctx, vec![VoiceEvent::Publishing]);
        let before = bench.call();
        bench.groups().call_sent();
        let screen = Rect::from_min_size(egui::Pos2::ZERO, size);
        for channel in ["photos", "trail-maps", "general"] {
            bench.click_in(Part::Sidebar, channel);
            bench.assert_writing(&format!("Message #{channel}"), size);
            assert_eq!(bench.call(), before);
            for label in ["Mute", "Deafen", "Stop sharing", "Leave call"] {
                let button = bench.get(label);
                assert!(
                    button.enabled && screen.contains_rect(button.rect),
                    "{label}"
                );
            }
        }
        let general = Place::Group {
            group: "crew".into(),
            pane: Pane::Conversation("general".into()),
        };
        bench.click("Stop sharing");
        let share = bench.groups().call().map(|call| call.share);
        assert_eq!(share, Some(groups::Share::Stopping));
        bench.click("Mute");
        let sent = bench.groups().call_sent();
        assert!(matches!(
            sent[..],
            [VoiceCommand::StopShare, VoiceCommand::Mute]
        ));
        assert_eq!(bench.groups().place(), Some(&general));
        bench.click("Leave call");
        assert!(bench.groups().call().is_none());
        assert_eq!(bench.groups().place(), Some(&general));
    }
}

#[test]
fn escape_closes_one_thing_at_a_time_on_the_groups_screen() {
    let mut bench = window(NORMAL);
    bench.scene("groups.settings-members");
    bench.keys(Modifiers::COMMAND, Key::K);
    bench.key(Key::Escape);
    bench.settle();
    let settings = |bench: &mut Bench<Window>| {
        let place = bench.groups().place();
        matches!(
            place,
            Some(Place::Group {
                pane: Pane::Settings { .. },
                ..
            })
        )
    };
    assert!(settings(&mut bench), "only the palette closed");
    bench.key(Key::Escape);
    bench.settle();
    assert!(!settings(&mut bench));
    bench.assert_writing("Message #general", NORMAL);
    bench.key(Key::Escape);
    bench.settle();
    // A page is no layer, so nothing happens.
    bench.assert_writing("Message #general", NORMAL);
    // From the messages it leads back to the message box.
    bench.tab_to(Modifiers::SHIFT, "Attach a file");
    bench.keys(Modifiers::SHIFT, Key::Tab);
    bench.tab_to(Modifiers::NONE, "More actions");
    bench.key(Key::Escape);
    bench.settle();
    bench.assert_writing("Message #general", NORMAL);
}

/// At its smallest the window drew them over the buttons of the message box.
#[test]
fn members_stand_beside_a_conversation_and_cover_nothing() {
    for size in [NORMAL, SMALL] {
        let mut bench = window(size);
        bench.scene("groups.members");
        let members = bench.get("Online, 4").rect;
        let row = bench.first_in(Part::Page, "Mara Kovács").rect;
        assert!(row.right() <= size.x && members.right() <= size.x);
        for name in ["Message #general", "Add an emoji"] {
            let control = bench.get(name).rect;
            assert!(control.right() < members.left(), "{name} in {size:?}");
        }
        bench.click("Members");
        bench.settle();
        assert!(!bench.has("Online, 4"));
    }
}

#[test]
fn the_members_have_the_page_to_themselves_where_a_conversation_has_no_room() {
    // The smallest window at 150 %.
    let mut bench = window(egui::vec2(627.0, 400.0));
    bench.scene("groups.members");
    let row = bench.first_in(Part::Page, "Mara Kovács").rect;
    assert!(row.width() > 240.0, "{row}");
    assert!(!bench.has("Message #general"));
    bench.click("Members");
    bench.settle();
    assert!(!bench.has("Online, 4") && bench.has("Message #general"));
}

#[test]
fn everything_is_drawn_larger_or_smaller_with_the_keys_and_stays_so() {
    let mut bench = window(NORMAL);
    let press = |bench: &mut Bench<Window>, key, zoom: u16| {
        bench.keys(egui::Modifiers::COMMAND, key);
        bench.settle();
        let words = format!("{zoom}%");
        assert!(bench.has(&words), "{words}");
        assert_eq!(bench.spoken(), [words]);
        assert_eq!(bench.state().store.settings.zoom, zoom);
        assert_eq!(crate::main_window::shown(&bench.ctx), zoom);
    };
    press(&mut bench, egui::Key::Plus, 110);
    press(&mut bench, egui::Key::Equals, 125);
    press(&mut bench, egui::Key::Minus, 110);
    // The settings are open to it, too, and so is a dialog.
    bench.scene("home.join");
    press(&mut bench, egui::Key::Num0, 100);
    press(&mut bench, egui::Key::Minus, 90);
    bench.wait(1.6);
    assert!(!bench.has("90%"));
    let saved = Store::open_in(bench.state().store.dir()).expect("saved");
    assert_eq!(saved.settings.zoom, 90);
}

#[test]
fn a_panel_has_the_page_to_itself_where_a_call_has_no_room_beside_it() {
    let small = egui::vec2(627.0, 400.0);
    for (scene, button, inside) in [
        ("groups.call-watching.call-chat", "Chat", "Message #general"),
        (
            "groups.call-watching.call-members",
            "Members",
            "Mara Kovács",
        ),
    ] {
        let mut bench = window(small);
        bench.scene(scene);
        assert_eq!(bench.get(button).on, Some(true), "{scene}");
        let there = bench.first_in(Part::Page, inside).rect;
        assert!(there.width() >= 200.0, "{scene}: {there}");
        // The call goes on, and its controls are in the sidebar.
        assert!(bench.has("Leave call"));
        bench.click(button);
        bench.settle();
        assert_eq!(bench.get(button).on, Some(false), "{scene}");
        assert!(!bench.has(inside) || button == "Members");
    }
}

#[test]
fn escape_leads_from_the_members_to_the_message_box() {
    for size in [NORMAL, SMALL] {
        let mut bench = window(size);
        bench.scene("groups.members");
        bench.tab_to(Modifiers::NONE, "Mara Kovács");
        bench.key(Key::Enter);
        bench.settle();
        // Not on "More", which stands above it.
        assert_eq!(bench.focused(), "Message");
        // First the card goes. The panel is a part of the page and stays.
        bench.key(Key::Escape);
        bench.settle();
        assert!(bench.focused().starts_with("Mara Kovács"));
        bench.key(Key::Escape);
        bench.settle();
        assert_eq!(bench.get("Members").on, Some(true));
        bench.assert_writing("Message #general", size);
    }
}

#[test]
fn a_scene_name_means_one_thing() {
    let mut bench = window(NORMAL);
    let mut both = SCENES.to_vec();
    both.retain(|token| bench.state().apply_scene(token));
    // Without the server the friends and the groups lose their connection.
    // The app opens the two sections of its settings, and the groups fill them.
    assert_eq!(both, ["offline", "privacy", "linked-devices"]);
}

#[test]
fn every_scene_draws_at_every_size() {
    let app = [
        "home",
        "home.many-friends",
        "home.remove-friend",
        "home.palette",
        "home.palette-found",
        "home.palette-link",
        "home.palette-broken-link",
        "home.palette-code",
        "home.palette-nothing",
        "home.create",
        "home.join",
        "home.busy",
        "friends",
        "friends.leave-call",
        "home.quit",
        "settings",
        "settings.replace-identity",
        "voice-and-audio",
        "screen-sharing",
        "video",
        "server-and-network",
        "appearance",
        "notifications",
        "about",
        "room",
    ];
    let states = crate::settings::SCENES.iter().map(|(token, _)| *token);
    let app = app.into_iter().chain(states).map(str::to_owned);
    let account = |token: &str| {
        let section = match token.split_once('-').map_or(token, |(part, _)| part) {
            "privacy" => "privacy",
            "linked" | "devices" => "linked-devices",
            "recovery" => "account-recovery",
            "alerts" => "alerts-on",
            _ => return None,
        };
        Some(format!("{section}.{token}"))
    };
    let groups = SCENES
        .iter()
        .map(|token| account(token).unwrap_or_else(|| format!("groups.{token}")));
    let chats = CHAT_SCENES.map(|scene| format!("groups.chat-{scene}"));
    for scene in app.chain(groups).chain(chats) {
        for (size, scale) in [(NORMAL, 1.0), (SMALL, 1.5)] {
            let mut bench = window(size);
            bench.scale = scale;
            bench.scene(&scene);
            bench.assert_no_id_clash();
            // Names and quotes may end in "…". What the app says goes on below.
            let mut cut = bench.shortened();
            cut.retain(|text| text.ends_with('.') && !text.starts_with("In reply to"));
            assert_eq!(cut, [""; 0], "{scene}");
        }
    }
}

/// The window is see-through where nothing is painted, and its border is translucent.
#[test]
fn the_desktop_never_shows_through_the_window() {
    for size in [NORMAL, SMALL] {
        let mut bench = window(size);
        for scene in ["home", "groups", "settings", "room"] {
            bench.scene(scene);
            bench.assert_open_only(Rect::NOTHING);
        }
    }
}

#[test]
fn nothing_keeps_drawing_while_nothing_happens() {
    for scene in [
        "home",
        "home.palette",
        "friends",
        "groups",
        "groups.crowd",
        "groups.dm",
        "groups.request",
        "groups.call",
        "groups.call-away.home",
        "groups.call-quiet",
        "groups.call-watching",
        "groups.call-two-screens",
        "groups.call-screen-paused",
        "groups.call-full",
        "groups.call-own-window",
        "groups.call-sharing",
        "groups.call-share-paused",
        "groups.call-share-failed",
        "groups.call-picker",
        "groups.call-picker-missing",
        "groups.push-to-talk.call",
        "groups.call-returned",
        "groups.call-ended",
        "groups.settings-members",
        "groups.offline",
        "privacy",
        "settings",
    ] {
        let mut bench = window(NORMAL);
        bench.scene(scene);
        for _ in 0..10 {
            bench.step(vec![]);
        }
        assert!(!bench.moving, "{scene} asks for frame after frame");
    }
}
