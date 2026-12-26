//! The frame around every screen: the title bar, the rail, the sidebars and
//! what stands at their foot. `search_test.rs` has the search.
use super::*;
use clarity_client::voice::{RemoteMic, RemoteScreen, VoicePeer};
use clarity_protocol::GroupRole;
use egui::PointerButton;

fn hold(bench: &mut Bench<Window>, at: egui::Pos2, pressed: bool) {
    bench.step(vec![egui::Event::PointerButton {
        pos: at,
        button: PointerButton::Primary,
        pressed,
        modifiers: Modifiers::NONE,
    }]);
}

#[test]
fn the_borderless_window_resizes_from_every_edge_and_corner_on_press() {
    use egui::{CursorIcon as Cursor, ViewportCommand::BeginResize, viewport::ResizeDirection::*};
    let mut bench = window(NORMAL);
    for (at, direction, cursor) in [
        (pos2(600.0, 2.0), North, Cursor::ResizeVertical),
        (pos2(600.0, 798.0), South, Cursor::ResizeVertical),
        (pos2(2.0, 450.0), West, Cursor::ResizeHorizontal),
        (pos2(1278.0, 450.0), East, Cursor::ResizeHorizontal),
        (pos2(8.0, 2.0), NorthWest, Cursor::ResizeNwSe),
        (pos2(1272.0, 2.0), NorthEast, Cursor::ResizeNeSw),
        (pos2(9.0, 791.0), SouthWest, Cursor::ResizeNeSw),
        (pos2(1271.0, 791.0), SouthEast, Cursor::ResizeNwSe),
    ] {
        bench.point_at(at);
        assert_eq!(bench.cursor(), cursor, "{at:?}");
        bench.asked();
        hold(&mut bench, at, true);
        assert_eq!(bench.asked(), [BeginResize(direction)], "{at:?}");
        bench.point_at(at + vec2(1.0, 1.0));
        hold(&mut bench, at, false);
        assert!(bench.asked().is_empty(), "one native resize per press");
    }
}

#[test]
fn the_title_moves_the_window_but_search_and_caption_buttons_do_not() {
    use egui::ViewportCommand::{Maximized, StartDrag};
    let mut bench = window(NORMAL);
    let at = pos2(244.0, 22.0);
    bench.asked();
    bench.point_at(at);
    hold(&mut bench, at, true);
    bench.point_at(at + vec2(24.0, 0.0));
    bench.point_at(at + vec2(48.0, 0.0));
    hold(&mut bench, at + vec2(48.0, 0.0), false);
    assert_eq!(bench.asked(), [StartDrag]);
    bench.click_at(at);
    bench.click_at(at);
    assert_eq!(bench.asked(), [Maximized(true)]);
    bench.tap("Maximize");
    assert_eq!(bench.asked(), [Maximized(true)]);
    bench.tap("Search");
    assert!(bench.asked().is_empty());
}

/// Sums up the red numbers of the rows in one part of the window.
fn calls(bench: &Bench<Window>, part: Part) -> u32 {
    let rows = bench.seen().filter(|seen| part.holds(seen));
    let marks = rows.filter_map(|seen| seen.description.as_deref());
    marks
        .flat_map(|about| about.split(", "))
        .filter_map(|word| word.strip_suffix(" new for you")?.parse::<u32>().ok())
        .sum()
}

/// The name of a tile in the rail with its marks, such as "Home, 4 new for you".
fn tile(bench: &Bench<Window>, name: &str) -> String {
    let mut tiles = bench.seen().filter(|seen| Part::Rail.holds(seen));
    let tile = tiles.find(|seen| seen.name.split(',').next() == Some(name));
    tile.expect("in the rail").name.clone()
}

/// Everything written left of the page, and where.
fn written(bench: &Bench<Window>) -> Vec<(String, Rect)> {
    let texts = bench.texts().into_iter();
    texts
        .filter(|(_, rect, _)| rect.left() < 304.0 && rect.top() > 44.0)
        .map(|(text, rect, _)| (text, rect))
        .collect()
}

/// Changes what the server says about the demo's groups.
fn push(bench: &mut Bench<Window>, change: impl FnOnce(&mut Vec<GroupSnapshot>)) {
    let mut roster = bench.groups().roster().to_vec();
    change(&mut roster);
    bench.groups().push_roster(roster);
    bench.settle();
}

/// The first control of this name in one part.
fn control<'a>(bench: &'a Bench<Window>, part: Part, name: &str) -> &'a Seen {
    let mut found = bench.seen().filter(|seen| part.holds(seen) && seen.control);
    found.find(|seen| seen.name == name).expect("a control")
}

/// Opens the menu behind a right click on something in one part.
fn right_click(bench: &mut Bench<Window>, part: Part, name: &str) {
    let at = control(bench, part, name).rect.center();
    bench.press_at(at, PointerButton::Secondary);
    bench.settle();
}

#[test]
fn tab_goes_through_the_frame_as_the_eye_does_and_the_ring_shows_every_stop() {
    let mut bench = window(NORMAL);
    bench.scene("groups.call-away");
    bench.focus("Search");
    let mut walk = vec![];
    while walk.last().is_none_or(|name| name != "Settings") {
        let stop = bench.seen().find(|seen| seen.focused).expect("a stop");
        let ring = bench.ring().expect("focus is visible");
        assert!(stop.rect.expand(4.0).contains_rect(ring), "{:?}", stop.name);
        walk.push(stop.name.clone());
        bench.key(Key::Tab);
    }
    let you = format!("{} (you)", bench.state().own_display_name());
    let expected = [
        "Search",
        "Minimize",
        "Maximize",
        "Close",
        // The rail.
        HOME,
        "Weekend crew, 1 new for you",
        "Studio North, 2 new for you",
        "Add a group",
        // The group.
        "Weekend crew",
        "Add a text channel",
        "general",
        "trail-maps",
        "photos",
        "cabin-weekend-in-september-planning",
        "Add a voice channel",
        "Lounge",
        &you,
        "Mara Kovács",
        "Dan Reyes",
        "Priya Nair",
        "Movie night",
        // The call, and you.
        "Connected",
        "Unmute",
        "Deafen",
        "Share screen",
        "Leave call",
        "Copy friend code",
        "Settings",
    ];
    assert_eq!(walk, expected);
}

#[test]
fn tab_never_stops_at_something_without_a_name() {
    for scene in [
        "home",
        "friends",
        "settings",
        "groups.general",
        "groups.call",
        "groups.add",
    ] {
        let mut bench = window(NORMAL);
        bench.scene(scene);
        let mut stops = vec![];
        loop {
            bench.key(Key::Tab);
            // From the last to the first takes one frame more.
            bench.step(vec![]);
            let stop = bench.ctx.memory(|memory| memory.focused());
            let stop = stop.expect("Tab always leads somewhere");
            if stops.contains(&stop) {
                break;
            }
            stops.push(stop);
            assert_ne!(bench.focused(), "", "{scene}, stop {}", stops.len());
        }
        assert!(stops.len() > 20, "{scene}: {}", stops.len());
    }
}

#[test]
fn the_arrow_keys_walk_up_and_down_the_rail_and_the_sidebar() {
    let mut bench = window(NORMAL);
    bench.scene("groups");
    for (start, down) in [
        (
            HOME,
            &[
                "Weekend crew, 1 new for you",
                "Studio North, 2 new for you",
                "Add a group",
            ][..],
        ),
        (
            "Lounge",
            &["Mara Kovács", "Dan Reyes", "Priya Nair", "Movie night"][..],
        ),
        ("general", &["trail-maps", "photos"][..]),
    ] {
        bench.focus(start);
        bench.settle();
        for name in down {
            bench.key(Key::ArrowDown);
            assert_eq!(bench.focused(), *name);
        }
        let up = down.iter().rev().skip(1).chain([&start]);
        for name in up {
            bench.key(Key::ArrowUp);
            assert_eq!(bench.focused(), *name);
        }
    }
    bench.key(Key::Enter);
    bench.settle();
    bench.assert_writing("Message #general", NORMAL);
}

#[test]
fn the_next_channel_comes_into_view_however_long_the_list_is() {
    let mut bench = window(SMALL);
    bench.scene("groups.crowd");
    push(&mut bench, |roster| {
        for n in 0..14 {
            let mut channel = roster[0].channels[0].clone();
            (channel.id, channel.name) = (format!("more-{n}"), format!("more-{n}"));
            roster[0].channels.insert(1, channel);
        }
    });
    let open = |bench: &Bench<Window>| {
        let mut rows = bench.seen().filter(|seen| Part::Sidebar.holds(seen));
        let row = rows
            .find(|seen| seen.on == Some(true))
            .expect("one is open");
        (row.name.clone(), row.rect)
    };
    let list = |bench: &Bench<Window>| {
        let top = bench.text("Weekend crew").bottom();
        top..bench.get("Connected").rect.top()
    };
    let start = open(&bench).0;
    let mut seen = vec![];
    for key in [Key::ArrowDown; 25].into_iter().chain([Key::ArrowUp; 9]) {
        bench.keys(Modifiers::ALT, key);
        bench.settle();
        bench.wait(1.0);
        bench.settle();
        let (name, rect) = open(&bench);
        let list = list(&bench);
        assert!(
            list.contains(&rect.top()) && list.contains(&rect.bottom()),
            "{name} at {rect:?} is not in {list:?}"
        );
        seen.push(name);
    }
    assert_eq!(seen.iter().filter(|name| **name == start).count(), 2);
    assert!(seen.contains(&"gear".to_owned()), "the last one: {seen:?}");
}

#[test]
fn a_shortcut_to_the_next_channel_waits_until_the_search_is_closed() {
    let mut bench = window(NORMAL);
    bench.scene("groups");
    bench.keys(Modifiers::COMMAND, Key::K);
    bench.keys(Modifiers::ALT, Key::ArrowDown);
    bench.settle();
    let general = Place::Group {
        group: "crew".into(),
        pane: Pane::Conversation("general".into()),
    };
    assert_eq!(
        bench.groups().place(),
        Some(&general),
        "nobody would see it"
    );
    bench.key(Key::Escape);
    bench.settle();
    bench.keys(Modifiers::ALT, Key::ArrowDown);
    bench.settle();
    bench.assert_writing("Message #trail-maps", NORMAL);
}

#[test]
fn pointing_at_something_in_the_frame_moves_nothing() {
    for scene in ["home", "groups.call-away", "settings", "groups.dm"] {
        let mut bench = window(NORMAL);
        bench.scene(scene);
        let before = written(&bench);
        assert!(before.len() > 10, "{scene}");
        let controls = bench.seen().filter(|seen| seen.control);
        let controls = controls.filter(|seen| !Part::Page.holds(seen));
        let places: Vec<_> = controls
            .map(|c| (c.name.clone(), c.rect.center()))
            .collect();
        for (name, at) in places {
            bench.point_at(at);
            bench.step(vec![]);
            assert_eq!(written(&bench), before, "{name} on {scene}");
        }
    }
}

/// Two of these pieces of text that lie over each other. Each comes with its
/// place and its clip rectangle.
pub(super) fn overlap(
    texts: impl IntoIterator<Item = (String, Rect, Rect)>,
) -> Option<(String, String)> {
    let texts: Vec<_> = texts
        .into_iter()
        .map(|(text, rect, clip)| (text, rect.intersect(clip)))
        .filter(|(text, rect)| !text.trim().is_empty() && rect.is_positive())
        .collect();
    for (at, (one, a)) in texts.iter().enumerate() {
        for (other, b) in &texts[at + 1..] {
            let both = a.intersect(*b);
            if both.width() > 1.0 && both.height() > 4.0 {
                return Some((one.clone(), other.clone()));
            }
        }
    }
    None
}

#[test]
fn long_names_and_crowds_stay_inside_the_frame() {
    for size in [SMALL, NORMAL] {
        for scene in [
            "home",
            "home.many-friends",
            "groups.long-names",
            "groups.long-names.call-away",
            "groups.long-names.home",
            "groups.long-names.settings-overview",
            "groups.crowd",
            "groups.crowd.many-friends.home",
        ] {
            let mut bench = window(size);
            bench.scene(scene);
            let mut texts = bench.texts();
            texts.retain(|(_, rect, _)| rect.left() < 304.0);
            assert!(texts.len() > 10, "{scene} at {size:?}");
            assert_eq!(overlap(texts), None, "{scene} at {size:?}");
            for (text, rect, clip) in bench.texts() {
                let shown = rect.intersect(clip);
                if shown.is_positive() && rect.left() < 304.0 && rect.top() > 44.0 {
                    assert!(rect.right() < 304.0, "{text:?} on {scene} at {size:?}");
                }
            }
            // The call and you never leave the window.
            let foot = bench.get("Copy friend code").rect;
            assert!(foot.bottom() < size.y, "{scene} at {size:?}");
            if scene.contains("call-away") || scene.contains("crowd") {
                let leave = bench.get("Leave call").rect;
                assert!(leave.bottom() < foot.top(), "{scene} at {size:?}");
            }
        }
    }
}

#[test]
fn the_title_bar_names_the_place_and_ends_before_the_search() {
    let named = |bench: &Bench<Window>| {
        let search = bench.get("Search").rect;
        let bar = Rect::from_min_max(egui::pos2(0.0, 0.0), search.right_bottom());
        let mut texts = bench.texts().into_iter().filter(|(_, rect, clip)| {
            let shown = rect.intersect(*clip);
            shown.is_positive() && bar.intersects(shown) && rect.left() < search.left()
        });
        let Some((name, rect, _)) = texts.next() else {
            return String::new();
        };
        assert!(rect.right() < search.left(), "{name:?}");
        assert!(texts.next().is_none(), "it stands there alone");
        name
    };
    for (scene, name) in [
        ("home", "Home"),
        ("friends", "Friends"),
        ("video", "Settings"),
        ("groups", "general"),
        ("groups.call", "Lounge"),
        ("groups.dm", "Mara Kovács"),
        ("groups.add", "Add a group"),
        ("groups.settings-members", "Group settings"),
        ("groups.no-channels", "Weekend crew"),
        ("groups.voice-only", "Lounge"),
        ("room.empty", "Room"),
    ] {
        let mut bench = window(NORMAL);
        bench.scene(scene);
        assert_eq!(named(&bench), name);
    }
    let mut bench = window(SMALL);
    bench.scene("groups.long-names");
    assert!(named(&bench).starts_with("cabin-weekend-in-september-"));
    // The first run is nowhere yet.
    let mut bench = window(NORMAL);
    bench.scene("onboarding");
    assert!(!bench.has("Search"));
    let bar = |(_, rect, _): &(String, Rect, Rect)| rect.center().y < 44.0;
    assert!(!bench.texts().iter().any(bar));
}

#[test]
fn home_its_sidebar_and_the_rail_count_the_same_things() {
    let mut bench = window(NORMAL);
    bench.scene("home");
    let agree = |bench: &Bench<Window>, count: u32| {
        assert_eq!(calls(bench, Part::Sidebar), count);
        let home = match count {
            0 => "Home".to_owned(),
            count => format!("Home, {count} new for you"),
        };
        assert_eq!(tile(bench, "Home"), home);
    };
    // A friend request, a message request and two messages.
    agree(&bench, 4);
    let request = |bench: &Bench<Window>| {
        let mut rows = bench.seen().filter(|seen| Part::Sidebar.holds(seen));
        let row = rows.find(|seen| seen.name == "Ren Aoki");
        row.and_then(|seen| seen.description.clone())
    };
    let waits = Some("Message request, 1 new for you".to_owned());
    assert_eq!(request(&bench), waits);
    push(&mut bench, |roster| {
        roster.retain(|group| group.id != "dm-ren")
    });
    assert_eq!(request(&bench), None);
    agree(&bench, 3);
    let muted = |roster: &mut Vec<GroupSnapshot>| {
        let mara = roster.iter_mut().find(|group| group.id == "dm-mara");
        let channel = &mut mara.expect("in the demo").channels[0];
        channel.notification_mode = Some(clarity_protocol::NotificationMode::Muted);
    };
    push(&mut bench, muted);
    agree(&bench, 1);
    bench.state().presence_view.requests.clear();
    bench.settle();
    agree(&bench, 0);
}

#[test]
fn home_is_marked_while_a_friend_has_a_room_open_unless_a_number_stands_there() {
    let mut bench = window(NORMAL);
    let marked = |bench: &Bench<Window>| {
        let green = Palette::clarity().green;
        let rail = |shape: &egui::epaint::RectShape| shape.rect.center().x < 64.0;
        let mut boxes = bench.boxes().into_iter().filter(rail);
        boxes.any(|shape| shape.fill == green)
    };
    bench.scene("groups");
    assert_eq!(tile(&bench, "Home"), HOME);
    assert!(!marked(&bench), "the number is more important");
    bench.scene("answered.groups.read");
    const MARA: &str = "Home, Mara Kovács has a room open";
    for (screen, name) in [
        (Screen::Groups, MARA),
        (Screen::Settings, MARA),
        (Screen::Home, "Home"),
        (Screen::Friends, "Home"),
    ] {
        bench.state().go(screen);
        bench.settle();
        assert_eq!(tile(&bench, "Home"), name, "{screen:?}");
        assert_eq!(marked(&bench), name == MARA, "{screen:?}");
    }

    let friends = &mut bench.state().presence_view.friends;
    let mut room = friends[&Person::Mara.code()].hosting.clone();
    let theirs = room.as_mut().expect("open in the demo");
    theirs.viewer_url = "https://clarity.example/r/OTHERROOM#key".into();
    let priya = friends.get_mut(&Person::Priya.code());
    priya.expect("a friend").hosting = room;
    bench.state().go(Screen::Groups);
    bench.settle();
    assert_eq!(tile(&bench, "Home"), "Home, 2 friends have a room open");
    // You are in the room of Mara.
    bench.watch("idle");
    assert_eq!(tile(&bench, "Home"), "Home, Priya Nair has a room open");
    bench.scene("offline");
    assert_eq!(tile(&bench, "Home"), "Home");
}

#[test]
fn home_is_marked_while_a_room_that_you_left_is_still_open() {
    let mut bench = window(NORMAL);
    bench.scene("answered.groups.read");
    let left = crate::room::demo::left_room();
    bench.state().left_rooms.add(left.clone(), Instant::now());
    bench.settle();
    const OPEN: &str = "Home, your room is still open";
    for (screen, name) in [
        (Screen::Groups, OPEN),
        (Screen::Friends, OPEN),
        // It leads the page there.
        (Screen::Home, "Home"),
    ] {
        bench.state().go(screen);
        bench.settle();
        assert_eq!(tile(&bench, "Home"), name, "{screen:?}");
    }
    bench.state().go(Screen::Groups);
    bench.state().left_rooms.forget(&left);
    bench.settle();
    assert_eq!(tile(&bench, "Home"), "Home, Mara Kovács has a room open");
}

#[test]
fn a_muted_channel_counts_in_the_sidebar_and_not_in_the_rail() {
    let mut bench = window(NORMAL);
    bench.scene("groups");
    let about =
        |bench: &Bench<Window>, name: &str| control(bench, Part::Sidebar, name).description.clone();
    assert_eq!(about(&bench, "general").as_deref(), Some("2 unread"));
    assert_eq!(
        about(&bench, "trail-maps").as_deref(),
        Some("1 new for you")
    );
    let quiet = "Muted, 12 unread, 1 mention";
    assert_eq!(about(&bench, "photos").as_deref(), Some(quiet));
    assert_eq!(tile(&bench, "Weekend crew"), "Weekend crew, 1 new for you");
    push(&mut bench, |roster| {
        let loud = &mut roster[0].channels[..2];
        loud.iter_mut().for_each(|channel| {
            channel.notification_mode = Some(clarity_protocol::NotificationMode::Muted);
        });
    });
    assert_eq!(tile(&bench, "Weekend crew"), "Weekend crew");
    let maps = about(&bench, "trail-maps");
    assert!(maps.is_some_and(|maps| maps.ends_with(" unread, 1 mention")));
}

#[test]
fn the_call_stands_above_your_name_on_every_screen_and_its_words_lead_back() {
    let mut place = None;
    for scene in [
        "home",
        "friends",
        "settings",
        "groups.dm",
        "groups.studio",
        "groups.settings-members",
    ] {
        let mut bench = window(SMALL);
        bench.scene("call-away");
        bench.scene(scene);
        let card = bench.get("Connected");
        assert_eq!(card.description.as_deref(), Some("Lounge, Weekend crew"));
        let card = card.rect;
        assert_eq!(*place.get_or_insert(card), card, "it does not move");
        let you = control(&bench, Part::Sidebar, "Copy friend code");
        assert!(card.bottom() < you.rect.top());
        bench.click("Connected");
        bench.settle();
        assert!(bench.state().on_screen(Screen::Groups));
        let call = Place::Group {
            group: "crew".into(),
            pane: Pane::Voice("lounge".into()),
        };
        assert_eq!(bench.groups().place(), Some(&call), "from {scene}");
    }
}

#[test]
fn one_thing_leads_back_to_a_room_wherever_you_are() {
    let mut bench = window(NORMAL);
    bench.watch("idle");
    let name = "Mara Kovács's room";
    for scene in ["home", "friends", "settings", "groups", "groups.dm"] {
        bench.scene(scene);
        let rows = bench
            .seen()
            .filter(|seen| seen.control && seen.name == name);
        let rows: Vec<_> = rows.filter(|row| Part::Sidebar.holds(row)).collect();
        assert_eq!(rows.len(), 1, "{scene}");
        bench.click_in(Part::Sidebar, name);
        assert!(bench.state().on_screen(Screen::Room), "from {scene}");
    }
}

/// The room as the sidebar has it: its name, and how it stands.
fn room(bench: &Bench<Window>, name: &str) -> String {
    let row = control(bench, Part::Sidebar, name);
    row.description.clone().unwrap_or_default()
}

#[test]
fn a_watched_room_has_the_name_of_its_host_and_says_how_it_stands() {
    let mara = "Mara Kovács's room";
    for (scene, name, about) in [
        ("connecting", mara, "Joining…"),
        ("awaiting", mara, "Waiting to be let in"),
        ("idle", mara, "Not sharing"),
        ("away", mara, "Presenter is away"),
        ("live", mara, "Watching"),
        ("signaling", mara, "Can't reach the server"),
        ("recovering", mara, "Reconnecting…"),
        ("rejected", mara, "Not let in"),
        ("ended", mara, "Room ended"),
    ] {
        let mut bench = window(NORMAL);
        bench.watch(scene);
        assert_eq!(room(&bench, name), about, "{scene}");
        let title = bench
            .texts()
            .into_iter()
            .find(|(_, rect, _)| rect.top() < 44.0);
        assert_eq!(title.expect("a title").0, name, "{scene}");
    }
}

#[test]
fn a_friends_room_offers_to_join_only_while_you_are_not_in_it() {
    let joins = |bench: &Bench<Window>| {
        let buttons = bench.seen().filter(|seen| Part::Sidebar.holds(seen));
        let joins = |seen: &&Seen| seen.name == "Join Mara Kovács's room";
        buttons.filter(joins).count()
    };
    let mut bench = window(NORMAL);
    assert_eq!(joins(&bench), 1);
    bench.watch("idle");
    assert_eq!(joins(&bench), 0);
    bench.keys(Modifiers::COMMAND, Key::K);
    bench.write("mara's room");
    bench.settle();
    assert!(!bench.has("Join Mara Kovács's room"));
    bench.key(Key::Escape);
    // After a no it can be tried again.
    bench.watch("rejected");
    assert_eq!(joins(&bench), 1);
}

#[test]
fn a_right_click_on_a_tile_opens_the_menu_of_that_group() {
    let mut bench = window(NORMAL);
    right_click(&mut bench, Part::Rail, "Weekend crew, 1 new for you");
    assert!(bench.has("Invite people"));
    assert!(!bench.has("Leave group"), "an owner gives it away first");
    bench.key(Key::Escape);
    bench.settle();
    assert!(!bench.has("Invite people"));
    assert!(bench.state().on_screen(Screen::Home));
    // The same from the keyboard.
    bench.focus("Studio North, 2 new for you");
    bench.keys(Modifiers::SHIFT, Key::F10);
    bench.settle();
    assert!(bench.has("Leave group"));
    bench.click("Group settings");
    bench.settle();
    assert!(bench.state().on_screen(Screen::Groups));
    assert_eq!(bench.groups().open_group_id(), Some("studio"));
    assert!(bench.has("Back to Studio North"));
    bench.click("Back to Studio North");
    bench.settle();
    bench.assert_writing("Message #announcements", NORMAL);
}

#[test]
fn a_channel_is_named_beside_the_conversation_and_opens_once_it_is_there() {
    let mut bench = window(SMALL);
    bench.scene("groups.general");
    bench.write("half a sentence");
    bench.click_in(Part::Sidebar, "Add a text channel");
    bench.settle();
    assert_eq!(bench.focused(), "Channel name");
    bench.write("plans");
    let button = bench.get("Add channel").rect;
    bench.key(Key::Enter);
    bench.settle();
    assert_eq!(bench.get("Add channel").rect, button, "nothing moves");
    // Impatience adds one channel, not two.
    bench.key(Key::Enter);
    bench.settle();
    assert_eq!(creations(&mut bench), ["plans"]);
    bench.groups().answer(Err(GroupError::Conflict));
    bench.settle();
    let taken = "There is already a channel with this name.";
    assert!(bench.has(taken));
    // The cursor is back at the end of the name.
    bench.write("-2026");
    bench.settle();
    assert_eq!(bench.draft("Channel name"), "plans-2026");
    assert!(!bench.has(taken));
    bench.key(Key::Enter);
    bench.settle();
    assert_eq!(creations(&mut bench), ["plans-2026"]);
    made(&mut bench, "plans-2026", ChannelKind::Text);
    assert!(!bench.has("Add channel"));
    bench.assert_writing("Message #plans-2026", SMALL);
    assert!(bench.groups().has_draft("crew", "general"));

    // Nobody is taken to a voice channel, because that would join a call.
    let place = bench.groups().place().cloned();
    bench.focus("Add a voice channel");
    bench.key(Key::Enter);
    bench.settle();
    bench.write("Kitchen");
    bench.key(Key::Enter);
    bench.settle();
    made(&mut bench, "Kitchen", ChannelKind::Voice);
    assert!(!bench.has("Add channel"));
    assert!(bench.has("Kitchen"));
    assert_eq!(bench.groups().place(), place.as_ref());
    assert_eq!(bench.focused(), "Add a voice channel");
}

#[test]
fn the_quick_reactions_are_chosen_where_they_are_used() {
    let mut bench = window(NORMAL);
    bench.scene("groups.general");
    let message = bench.text("Who's bringing games?");
    bench.point_at(message.center());
    bench.settle();
    assert!(bench.has("Thumbs up") && !bench.has("Party popper"));
    bench.click("Add reaction");
    bench.settle();
    bench.click("Edit");
    bench.settle();
    assert_eq!(bench.focused(), "Done");
    // What is typed goes to the search, and Enter fills a place.
    let add = |bench: &mut Bench<Window>, word: &str| {
        bench.write(word);
        bench.settle();
        bench.key(Key::Enter);
        bench.settle();
        bench.key(Key::Escape);
        bench.settle();
    };
    add(&mut bench, "party popper");
    bench.click("Take out Thumbs up");
    bench.settle();
    let chosen = |bench: &mut Bench<Window>| bench.state().store.settings.quick_reactions.clone();
    assert_eq!(chosen(&mut bench), ["❤️", "😂", "🎉"]);
    for word in ["birthday cake", "hiking boot", "rocket"] {
        assert_eq!(
            bench.has("Five is the most. Take one out first."),
            word == "rocket"
        );
        add(&mut bench, word);
    }
    // The free place was the first one, and there is none for the sixth.
    assert_eq!(chosen(&mut bench), ["🎂", "❤️", "😂", "🎉", "🥾"]);
    bench.click("Done");
    bench.settle();
    assert_eq!(bench.focused(), "Edit");
    bench.key(Key::Escape);
    bench.settle();
    bench.point_at(message.center());
    bench.settle();
    assert!(!bench.has("Thumbs up") && bench.has("Party popper"));
}

/// The names of the channels that the server was asked to add and did not
/// answer yet.
fn creations(bench: &mut Bench<Window>) -> Vec<String> {
    let sent = bench.groups().sent().into_iter();
    sent.filter_map(|command| match command {
        GroupCommand::CreateChannel { name, .. } => Some(name),
        _ => None,
    })
    .collect()
}

/// The server adds the channel it was asked for last.
fn made(bench: &mut Bench<Window>, name: &str, kind: ChannelKind) {
    let mut groups = bench.groups().roster().to_vec();
    let mut channel = groups[0].channels[0].clone();
    channel.id = format!("id of {name}");
    channel.name = name.into();
    channel.kind = kind;
    groups[0].channels.push(channel);
    bench.groups().answer(Ok(GroupReply::Snapshot { groups }));
    bench.settle();
}

#[test]
fn a_new_channel_that_is_cancelled_leaves_nothing_behind() {
    let mut bench = window(NORMAL);
    bench.scene("groups.general");
    for (way, cancel) in [
        ("Esc", (|b| b.key(Key::Escape)) as Way),
        ("Cancel", |b| b.click("Cancel")),
    ] {
        bench.focus("Add a text channel");
        bench.key(Key::Enter);
        bench.settle();
        assert_eq!(bench.draft("Channel name"), "", "{way}");
        bench.write("plans");
        bench.key(Key::Enter);
        bench.settle();
        bench.groups().answer(Err(GroupError::LimitReached));
        bench.settle();
        assert!(bench.has("This group has as many channels as it can. Delete one first."));
        cancel(&mut bench);
        bench.settle();
        assert!(!bench.has("Channel name"), "{way}");
        // Nor is the failure told again where channels are looked after.
        bench.scene("groups.settings-channels");
        assert!(!bench.has("That's the limit. Remove something first."));
        bench.key(Key::Escape);
        bench.settle();
    }
}

#[test]
fn whoever_looks_after_a_group_is_offered_its_first_channel_in_a_whole_row() {
    let row = |bench: &Bench<Window>, name: &str| {
        let row = control(bench, Part::Sidebar, name).rect;
        assert!(row.width() > 200.0, "{name}: {row:?}");
    };
    let mut bench = window(NORMAL);
    bench.scene("groups.general");
    push(&mut bench, |groups| groups[0].channels.clear());
    row(&bench, "Add a text channel");
    row(&bench, "Add a voice channel");
    // Calls that nobody can make need no place to make them.
    push(&mut bench, |groups| groups[0].voice_enabled = Some(false));
    row(&bench, "Add a text channel");
    assert!(!bench.has("Voice channels"));
    // Everybody else has nothing to do there.
    let me = bench.state().store.identity.as_ref().expect("signed in");
    let me = me.friend_code();
    push(&mut bench, |groups| {
        groups[0].voice_enabled = Some(true);
        let mut members = groups[0].members.iter_mut();
        members.find(|who| who.code == me).expect("listed").role = GroupRole::Member;
    });
    assert!(bench.has("Text channels"));
    assert!(!bench.has("Voice channels"));
    assert!(!bench.has("Add a text channel"));
}

#[test]
fn choosing_to_add_a_friend_puts_the_cursor_where_their_code_goes() {
    let mut bench = window(NORMAL);
    bench.click_in(Part::Sidebar, "Add a friend");
    bench.settle();
    assert!(bench.state().on_screen(Screen::Friends));
    assert_eq!(bench.focused(), "Friend code");
    // Whoever only looks at the page starts at its top.
    bench.scene("home");
    bench.click_in(Part::Sidebar, "Friends");
    bench.settle();
    assert!(bench.state().on_screen(Screen::Friends));
    assert_ne!(bench.focused(), "Friend code");
}

#[test]
fn the_keyboard_leads_to_the_field_for_a_friend_code_from_everywhere() {
    const SHIFTED: Modifiers = Modifiers::COMMAND.plus(Modifiers::SHIFT);
    type Go = fn(&mut Bench<Window>);
    let ways: [(&str, Go); 4] = [
        ("shortcut", |bench| bench.keys(SHIFTED, Key::A)),
        ("shortcut in the search", |bench| {
            bench.keys(Modifiers::COMMAND, Key::K);
            bench.settle();
            bench.keys(SHIFTED, Key::A);
        }),
        ("add a friend", |bench| bench.palette("add a friend")),
        ("friends", |bench| bench.palette("friends")),
    ];
    for scene in ["home", "friends", "groups.dm"] {
        for (way, go) in &ways {
            let mut bench = window(NORMAL);
            bench.scene(scene);
            go(&mut bench);
            bench.settle();
            assert!(bench.state().on_screen(Screen::Friends), "{way}, {scene}");
            assert_eq!(bench.focused(), "Friend code", "{way}, {scene}");
        }
    }
}

#[test]
fn filled_buttons_and_numbers_end_on_one_edge() {
    let mut bench = window(NORMAL);
    bench.scene("home");
    let red = Palette::clarity().red;
    let mut numbers = bench.boxes();
    numbers.retain(|shape| shape.fill == red);
    for (part, columns) in [(Part::Sidebar, 64.0..304.0), (Part::Page, 304.0..1280.0)] {
        let edge = bench.first_in(part, "Join Mara Kovács's room").rect.right();
        let mut ends: Vec<_> = numbers.iter().map(|shape| shape.rect.right()).collect();
        ends.retain(|end| columns.contains(end));
        assert!(ends.len() > 2 && ends.iter().all(|end| *end == edge));
    }
    for size in [NORMAL, SMALL] {
        let mut bench = window(size);
        bench.scene("friends");
        let [form, row] = ["Send request", "Copy friend code"]
            .map(|name| bench.first_in(Part::Page, name).rect.right());
        assert!((form - row).abs() < 0.01, "{form} and {row}");
    }
}

#[test]
fn a_friend_goes_only_after_yes_and_does_not_come_back_as_a_request() {
    let listed = |bench: &Bench<Window>| {
        let rows = bench.seen().filter(|seen| Part::Sidebar.holds(seen));
        rows.filter(|seen| seen.name == "Priya Nair").count()
    };
    let mut bench = window(NORMAL);
    bench.scene("home");
    for answer in ["Cancel", "Remove Priya Nair"] {
        assert_eq!(listed(&bench), 1);
        right_click(&mut bench, Part::Sidebar, "Priya Nair");
        bench.click("Remove friend");
        bench.settle();
        assert!(bench.has("Remove Priya Nair?"));
        assert_eq!(bench.focused(), "Cancel", "Enter removes nobody");
        bench.click(answer);
        bench.settle();
        assert_eq!(bench.state().overlay, Overlay::None);
    }
    assert_eq!(listed(&bench), 0);
    // Until the server knows, their side still counts as a request.
    let code = Person::Priya.code();
    bench.state().presence_view.requests.push(code);
    bench.settle();
    assert_eq!(tile(&bench, "Home"), "Home, 4 new for you");
}

#[test]
fn a_friend_request_of_yours_is_taken_back_at_once() {
    let mut bench = window(NORMAL);
    let own = bench.state().store.identity.as_ref().expect("signed in");
    let own = own.friend_code();
    let contacts = &mut bench.state().store.contacts;
    let code = Person::Dan.code();
    contacts
        .add(&code, "Dan Reyes", &own)
        .expect("a new friend");
    bench.scene("home");
    right_click(&mut bench, Part::Sidebar, "Dan Reyes");
    bench.click("Cancel request");
    bench.settle();
    assert_eq!(bench.state().overlay, Overlay::None);
    assert!(!bench.has("Dan Reyes"));
}

/// Everybody else in the Lounge, as the sidebar lists them.
fn callers(bench: &Bench<Window>) -> Vec<String> {
    let [lounge, next] =
        ["Lounge", "Movie night"].map(|name| control(bench, Part::Sidebar, name).rect);
    let under = lounge.bottom()..next.top();
    let rows = bench.seen().filter(|seen| {
        Part::Sidebar.holds(seen)
            && seen.control
            && under.contains(&seen.rect.center().y)
            && !seen.name.ends_with("(you)")
    });
    let mut rows: Vec<_> = rows.collect();
    rows.sort_by(|a, b| a.rect.top().total_cmp(&b.rect.top()));
    rows.into_iter().map(|seen| seen.name.clone()).collect()
}

#[test]
fn nobody_disappears_from_a_call_while_you_come_in() {
    let mut bench = window(NORMAL);
    bench.scene("groups");
    let before = callers(&bench);
    assert_eq!(before, ["Mara Kovács", "Dan Reyes", "Priya Nair"]);
    for scene in ["call-joining", "call"] {
        bench.scene(scene);
        assert_eq!(callers(&bench), before, "{scene}");
    }
}

#[test]
fn people_keep_their_places_under_a_channel_whichever_side_knows_of_them_first() {
    let mut bench = window(NORMAL);
    bench.scene("groups.call-away");
    let says = |bench: &mut Bench<Window>, people: &[Person]| {
        let people = people.iter().map(|person| VoicePeer {
            sid: format!("{person:?}"),
            code: person.code(),
            microphone: RemoteMic::Silent,
            screen: RemoteScreen::None,
        });
        let event = VoiceEvent::Roster(people.collect());
        let ctx = bench.ctx.clone();
        bench.groups().call_says(&ctx, vec![event]);
        bench.settle();
    };
    let goes = |bench: &mut Bench<Window>, person: Person, channel: Option<&str>| {
        push(bench, |groups| {
            let mut members = groups[0].members.iter_mut();
            let member = members.find(|who| who.code == person.code());
            member.expect("listed").voice_channel_id = channel.map(Into::into);
        });
    };
    let everyone = ["Mara Kovács", "Dan Reyes", "Priya Nair"];
    // The call has an order of its own, and has not met Dan yet.
    says(&mut bench, &[Person::Priya, Person::Mara]);
    assert_eq!(callers(&bench), everyone);
    says(&mut bench, &[Person::Priya, Person::Dan, Person::Mara]);
    assert_eq!(callers(&bench), everyone);
    // Dan is gone once both say so.
    goes(&mut bench, Person::Dan, None);
    assert_eq!(callers(&bench), everyone);
    says(&mut bench, &[Person::Priya, Person::Mara]);
    assert_eq!(callers(&bench), ["Mara Kovács", "Priya Nair"]);
    // Whoever hears the call is on the list, even if the group has nobody
    // of this code.
    says(&mut bench, &[Person::Noor, Person::Priya, Person::Mara]);
    assert_eq!(callers(&bench).len(), 3);
    assert_eq!(callers(&bench)[..2], ["Mara Kovács", "Priya Nair"]);
}

#[test]
fn the_rail_keeps_room_for_the_groups_until_they_are_known() {
    let add = |bench: &Bench<Window>| control(bench, Part::Rail, "Add a group").rect;
    let mut bench = window(NORMAL);
    let two_groups = add(&bench);
    bench.scene("connecting");
    assert!(bench.groups().tiles().is_empty());
    assert_eq!(add(&bench), two_groups);
    let mut bench = window(NORMAL);
    bench.scene("empty");
    assert!(add(&bench).top() < two_groups.top());
}

#[test]
fn a_new_group_says_where_it_starts_how_others_get_there() {
    let mut bench = window(SMALL);
    bench.scene("groups.chat-alone");
    bench.assert_writing("Message #general", SMALL);
    bench.click("Invite people");
    bench.settle();
    let mut asked = bench.groups().sent().into_iter();
    let code = |command: GroupCommand| matches!(command, GroupCommand::CreateInvite { .. });
    assert!(asked.any(code), "a code is made right away");
    assert!(bench.has("Back to Weekend crew"));
    // Whoever is not alone finds it in the menu of the group.
    let mut bench = window(SMALL);
    bench.scene("groups.chat-empty");
    assert!(!bench.has("Invite people"));
}
