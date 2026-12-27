//! The search, from the shortcut that opens it to where a result leads.
use super::*;
use egui::accesskit::Role;

fn open(size: Vec2, scene: &str) -> Bench<Window> {
    let mut bench = window(size);
    bench.scene(scene);
    bench.keys(Modifiers::COMMAND, Key::K);
    bench.settle();
    bench
}

fn sheet(bench: &Bench<Window>) -> Rect {
    bench.get_as(Role::Dialog, "Search").rect
}

/// The results in view from top to bottom: their names, and what a screen
/// reader says after them.
fn rows(bench: &Bench<Window>) -> Vec<(String, String)> {
    let sheet = sheet(bench);
    let shown = |seen: &&Seen| sheet.contains(seen.rect.center()) && !Part::Sidebar.holds(seen);
    let rows = bench.seen().filter(|seen| seen.on.is_some()).filter(shown);
    let mut rows: Vec<_> = rows.collect();
    rows.sort_by(|a, b| a.rect.top().total_cmp(&b.rect.top()));
    let words = |seen: &Seen| {
        let about = seen.description.clone();
        (seen.name.clone(), about.unwrap_or_default())
    };
    rows.into_iter().map(words).collect()
}

/// The row that Enter opens. The ring, the selection and what a screen reader
/// says must name the same one, and it must be in view.
#[track_caller]
fn marked(bench: &Bench<Window>) -> String {
    assert_eq!(bench.focused(), "Search", "the field keeps the cursor");
    let name = bench.active().to_owned();
    let ring = bench.ring().expect("a ring");
    let mut rows = bench.seen().filter(|seen| seen.on == Some(true));
    let row = rows.find(|seen| seen.rect.expand(1.0).contains_rect(ring));
    let row = row.expect("the ring is on the marked row");
    assert_eq!(row.name, name);
    assert!(sheet(bench).contains_rect(row.rect), "{name} is in view");
    name
}

#[test]
fn it_opens_with_where_you_were_and_what_is_new() {
    let bench = open(NORMAL, "home");
    let expected = [
        // Recent.
        ("general", "Weekend crew, 2 unread"),
        ("trail-maps", "Weekend crew, 1 new for you"),
        ("announcements", "Studio North, 2 new for you"),
        ("Mara Kovács", "Online, Direct message, 2 new for you"),
        ("Jules Martin", "Ended"),
        // Unread, without those above.
        ("Ren Aoki", "Message request, 1 new for you"),
        ("Friends", "Friend request, 1 new for you"),
        // Actions, as far as they are in view.
        ("Create a room", "Ctrl N"),
    ];
    let expected = expected.map(|(name, about)| (name.to_owned(), about.to_owned()));
    assert_eq!(rows(&bench)[..8], expected);
    for title in ["Recent", "Unread", "Actions"] {
        assert!(bench.has(title), "{title}");
    }
    // The place on screen is no place to go to.
    let bench = open(NORMAL, "groups");
    assert_eq!(rows(&bench)[0].0, "trail-maps");
    assert!(!rows(&bench).iter().any(|(name, _)| name == "general"));
}

#[test]
fn the_arrow_keys_show_where_the_keyboard_is_and_keep_it_in_view() {
    for size in [NORMAL, SMALL] {
        let mut bench = open(size, "home");
        assert_eq!(marked(&bench), "general");
        bench.key(Key::ArrowUp);
        assert_eq!(marked(&bench), "general", "there is nothing above");
        bench.key(Key::ArrowDown);
        assert_eq!(marked(&bench), "trail-maps");
        for _ in 0..20 {
            bench.key(Key::ArrowDown);
            bench.wait(1.0);
            bench.settle();
            marked(&bench);
        }
        assert_eq!(marked(&bench), "Settings", "the last action");
        for _ in 0..20 {
            bench.key(Key::ArrowUp);
        }
        bench.wait(1.0);
        bench.settle();
        assert_eq!(marked(&bench), "general");
        // The title above the first row comes back too.
        let title = bench.text("Recent");
        assert!(sheet(&bench).contains_rect(title), "{title:?}");
    }
}

#[test]
fn clearing_a_search_or_cancelling_it_never_opens_the_highlighted_result() {
    let mut bench = open(SMALL, "home");
    bench.write("trail");
    bench.settle();
    assert_eq!(marked(&bench), "trail-maps");
    bench.key(Key::Tab);
    bench.settle();
    assert_eq!(bench.focused(), "Clear search");
    assert_eq!(bench.rings().len(), 1);
    bench.key(Key::Enter);
    bench.settle();
    assert!(!bench.has("Clear search"));
    assert_eq!(marked(&bench), "general");
    bench.key(Key::Tab);
    bench.settle();
    assert_eq!(bench.focused(), "Cancel");
    assert_eq!(bench.rings().len(), 1);
    bench.key(Key::Enter);
    bench.settle();
    assert!(matches!(bench.state().overlay, Overlay::None));
    assert!(bench.state().on_screen(Screen::Home));
}

#[test]
fn a_pointer_can_cancel_search_with_a_private_link_in_the_field() {
    let mut bench = open(NORMAL, "home");
    bench.write(ROOM);
    bench.settle();
    assert_eq!(marked(&bench), "Join this room");
    bench.click("Cancel");
    bench.settle();
    assert!(matches!(bench.state().overlay, Overlay::None));
    assert!(bench.state().starting.is_none());
}

#[test]
fn enter_alone_goes_back_and_forth_between_the_last_two_places() {
    let mut bench = open(NORMAL, "home");
    bench.key(Key::Enter);
    bench.settle();
    bench.assert_writing("Message #general", NORMAL);
    for composer in [
        "Message #trail-maps",
        "Message #general",
        "Message #trail-maps",
    ] {
        bench.keys(Modifiers::COMMAND, Key::K);
        bench.key(Key::Enter);
        bench.settle();
        bench.assert_writing(composer, NORMAL);
    }
}

#[test]
fn a_pasted_room_link_is_the_first_result_and_asks_before_it_ends_a_call() {
    let mut bench = open(NORMAL, "call-away.home");
    bench.write(ROOM);
    bench.settle();
    let first = ("Join this room".into(), "On clarity.example".into());
    assert_eq!(rows(&bench), [first]);
    assert!(bench.state().starting.is_none(), "pasting joins nothing");
    bench.key(Key::Enter);
    bench.settle();
    assert!(bench.has("Leave the call in Lounge?"));
    assert!(bench.groups().call().is_some());
}

#[test]
fn a_pasted_group_code_is_shown_for_review_and_joins_nothing_by_itself() {
    let mut bench = open(NORMAL, "home");
    bench.write(CODE);
    bench.settle();
    let first = ("Review this invitation".into(), "Group".into());
    assert_eq!(rows(&bench), [first]);
    bench.key(Key::Enter);
    bench.settle();
    bench.join_with_the_keyboard();
}

#[test]
fn a_pasted_friend_code_waits_in_the_form_that_adds_friends() {
    let mut bench = open(NORMAL, "home");
    bench.write(" clr-abcd-efgh ");
    bench.settle();
    let first = ("Add clr-ABCD-EFGH".into(), "Friend code".into());
    assert_eq!(rows(&bench), [first]);
    let friends = bench.state().store.contacts.iter().count();
    bench.key(Key::Enter);
    bench.settle();
    assert!(bench.state().on_screen(Screen::Friends));
    assert_eq!(bench.draft("Friend code"), "clr-ABCD-EFGH");
    let now = bench.state().store.contacts.iter().count();
    assert_eq!(now, friends, "nobody is asked yet");
    // The cursor is there, so one more Enter sends it.
    assert_eq!(bench.focused(), "Friend code");
    bench.key(Key::Enter);
    bench.settle();
    let added = bench.state().store.contacts.name_of("clr-ABCD-EFGH");
    assert!(added.is_some());
    assert_eq!(bench.draft("Friend code"), "");
}

#[test]
fn what_opens_nothing_says_so_and_enter_leaves_it_there() {
    let broken = "https://clarity.example/r/ROOMAAAA";
    for (query, answer) in [
        (broken, "This link doesn't work here"),
        ("zebra", "Nothing matches"),
    ] {
        let mut bench = open(NORMAL, "home");
        bench.write(query);
        bench.settle();
        assert_eq!(rows(&bench), []);
        assert!(bench.has(answer), "{query}");
        assert_eq!(bench.active(), "", "a screen reader stays in the field");
        bench.key(Key::Enter);
        bench.settle();
        assert_eq!(rows(&bench), []);
        assert!(bench.has(answer), "{query}");
        // The field itself hides a link.
        let Overlay::Palette { query: typed, .. } = &bench.state().overlay else {
            panic!("the search is closed");
        };
        assert_eq!(typed, query);
        bench.key(Key::Escape);
        bench.settle();
        assert_eq!(bench.state().overlay, Overlay::None);
    }
}

/// What to type, the row it should find first, and where that leads.
const FINDS: [(&str, &str, &str, Way); 12] = [
    ("weekend", "Weekend crew", "Group", |b| {
        b.assert_writing("Message #general", NORMAL);
    }),
    ("#design", "design-review", "Studio North", |b| {
        b.assert_writing("Message #design-review", NORMAL);
    }),
    ("studio ann", "announcements", "Studio North", |b| {
        b.assert_writing("Message #announcements", NORMAL);
    }),
    ("photos", "photos", "12 unread", |b| {
        b.assert_writing("Message #photos", NORMAL);
    }),
    ("@kovacs", "Mara Kovács", "Direct message", |b| {
        b.assert_writing("Message Mara Kovács", NORMAL);
    }),
    ("aoki", "Ren Aoki", "Message request", |b| {
        assert!(b.has("Accept"));
    }),
    ("priya", "Priya Nair", "Friend", |b| {
        assert!(b.state().on_screen(Screen::Friends));
    }),
    ("create", "Create a room", "Ctrl N", |b| {
        assert!(matches!(b.state().overlay, Overlay::Create));
    }),
    ("add a gr", "Add a group", "", |b| {
        assert_eq!(b.groups().place(), Some(&Place::Add));
    }),
    ("notif", "Notifications", "Settings", |b| {
        assert!(b.state().on_screen(Screen::Settings));
        assert!(b.has("New messages"));
    }),
    ("friends", "Friends", "Friend request", |b| {
        assert!(b.state().on_screen(Screen::Friends));
    }),
    ("home", "Home", "", |b| {
        assert!(b.state().on_screen(Screen::Home));
    }),
];

#[test]
fn it_finds_places_people_settings_and_commands_by_name() {
    for (query, name, about, arrive) in FINDS {
        println!("{query}");
        let mut bench = open(NORMAL, "settings");
        bench.write(query);
        bench.settle();
        assert_eq!(marked(&bench), name);
        let (_, words) = rows(&bench).swap_remove(0);
        let says = words.split(", ").any(|word| word == about);
        assert!(says || words == about, "{words:?}");
        bench.key(Key::Enter);
        bench.settle();
        arrive(&mut bench);
    }
}

#[test]
fn it_joins_calls_and_the_rooms_of_friends() {
    // Something is in the way each time, and the question about that knows
    // what comes after it.
    for (query, name, about) in [
        ("movie", "Join Movie night", "Weekend crew"),
        ("lounge", "Join Lounge", "Weekend crew, 3 here"),
        ("mara's room", "Join Mara Kovács's room", "Sharing, 5 here"),
    ] {
        let mut bench = window(NORMAL);
        let room = name.ends_with("room");
        match room {
            true => bench.scene("call-away.home"),
            false => bench.watch("idle"),
        }
        bench.settle();
        bench.keys(Modifiers::COMMAND, Key::K);
        bench.write(query);
        bench.settle();
        assert_eq!(rows(&bench)[0], (name.into(), about.into()));
        bench.key(Key::Enter);
        bench.settle();
        let Overlay::Leave { then, .. } = &bench.state().overlay else {
            panic!("{name} asks nothing");
        };
        match then {
            SessionStart::Join(_) => assert!(room, "{name}"),
            SessionStart::Call { group, .. } => assert!(!room && group == "crew", "{name}"),
            _ => panic!("{name} starts something else"),
        }
    }
    // The one you are in is a place, not something to join.
    let mut bench = open(NORMAL, "call-away.home");
    bench.write("lounge");
    bench.settle();
    assert_eq!(rows(&bench)[0].0, "Lounge");
    bench.key(Key::Enter);
    bench.settle();
    let call = Place::Group {
        group: "crew".into(),
        pane: Pane::Voice("lounge".into()),
    };
    assert_eq!(bench.groups().place(), Some(&call));
}

#[test]
fn a_call_can_be_muted_and_left_from_the_search_and_only_during_it() {
    let mut bench = open(NORMAL, "call-away.home");
    bench.write("unmute");
    bench.key(Key::Enter);
    bench.settle();
    let sent = bench.groups().call_sent();
    assert!(matches!(sent[..], [VoiceCommand::Unmute]), "{}", sent.len());
    assert_eq!(bench.state().overlay, Overlay::None);
    bench.palette("leave call");
    assert!(bench.groups().call().is_none());
    assert!(bench.state().on_screen(Screen::Home));
    bench.keys(Modifiers::COMMAND, Key::K);
    for command in ["unmute", "deafen", "leave call"] {
        bench.write(command);
        bench.settle();
        let offered = rows(&bench)
            .into_iter()
            .any(|(name, _)| ["Unmute", "Deafen", "Leave call"].contains(&name.as_str()));
        assert!(!offered, "{command}");
        bench.keys(Modifiers::COMMAND, Key::A);
    }
}

#[test]
fn the_mark_follows_the_pointer_only_while_that_moves() {
    let mut bench = open(NORMAL, "home");
    let at = |bench: &Bench<Window>, name: &str| {
        let sheet = sheet(bench);
        let mut rows = bench.seen().filter(|seen| sheet.contains_rect(seen.rect));
        rows.find(|seen| seen.name == name && seen.on.is_some())
            .expect("a result")
            .rect
            .center()
    };
    let place = at(&bench, "announcements");
    bench.point_at(place);
    bench.settle();
    assert_eq!(marked(&bench), "announcements");
    // It rests there while the keys go on.
    bench.key(Key::ArrowDown);
    bench.settle();
    assert_eq!(marked(&bench), "Mara Kovács");
    bench.write("m");
    bench.settle();
    assert_eq!(
        marked(&bench),
        rows(&bench)[0].0,
        "a new list starts at the top"
    );
    let place = at(&bench, "Mara Kovács");
    bench.click_at(place);
    bench.settle();
    bench.assert_writing("Message Mara Kovács", NORMAL);
}

#[test]
fn the_field_in_the_title_bar_opens_it_and_a_shortcut_replaces_it() {
    let mut bench = window(NORMAL);
    bench.click("Search");
    bench.settle();
    assert_eq!(marked(&bench), "general");
    bench.keys(Modifiers::COMMAND, Key::N);
    bench.settle();
    assert!(matches!(bench.state().overlay, Overlay::Create));
}

#[test]
fn a_long_name_ends_before_the_words_that_say_where_it_is() {
    for query in ["", "cabin", "late", "maximilian", "saturday"] {
        let mut bench = open(SMALL, "long-names.home");
        bench.write(query);
        bench.settle();
        let sheet = sheet(&bench);
        assert!(Rect::from_min_size(egui::Pos2::ZERO, SMALL).contains_rect(sheet));
        // The sheet is painted last, and its field is the first thing in it.
        let field = match query {
            "" => "Find a place or person, or paste a link or code",
            query => query,
        };
        let mut texts = bench.texts();
        let first = texts.iter().position(|(text, ..)| text == field);
        texts.drain(..first.expect("the field"));
        // An empty field paints a text without letters.
        texts.retain(|(_, rect, _)| rect.is_positive());
        let rows = rows(&bench).len();
        assert!(rows > 0 && texts.len() > rows, "{query:?}");
        for (text, rect, _) in &texts {
            let inside = sheet.x_range().contains(rect.left());
            assert!(inside && rect.right() < sheet.right(), "{text:?}");
        }
        assert_eq!(frame::overlap(texts), None, "{query:?}");
    }
}
