//! The Room screen inside the whole app: what every state says and offers, by mouse, by keyboard and
//! at every size. The rooms are the demo's, with no server and no capture behind them.
use super::*;
use crate::host::{HostEnd, HostEvent, PickFailure, PresenterView, Problem};
use crate::placement::Placement;
use crate::presenter::PresenterLink;
use crate::viewer::ViewerLink;
use crate::volume::Volume;
use crate::watch::{ViewerView, WatchEnd, WatchEvent};
use clarity_client::presenter::PresenterCommand;
use clarity_client::viewer::{EndReason, ViewerCommand};
use clarity_protocol::{CHAT_MAX_TEXT_CHARACTERS, RoomAccessPolicy, SharingState};
use egui::{CursorIcon, Event, PointerButton, Pos2, ViewportCommand, accesskit::Role, pos2};
use tokio::sync::mpsc::UnboundedReceiver;

/// Where the page starts: right of the rail and the sidebar, below the title bar and the header.
const PAGE: Pos2 = pos2(304.0, 92.0);
const PANEL: f32 = 300.0;
const MINIMUM: Vec2 = vec2(940.0, 480.0);
const COMPOSER: &str = "Message the room";
/// The button that opens the panel.
const OPENER: &str = "Chat and people";
/// The picture of a watched room.
const SCREEN: &str = "Screen of Mara Kovács";

/// Every stage that the demo has.
const HOSTED: [&str; 21] = [
    "creating",
    "unanswered",
    "idle",
    "picking",
    "starting",
    "first",
    "live",
    "alone",
    "paused",
    "reconnecting",
    "problem",
    "kept",
    "requests",
    "crowd",
    "long",
    "closing",
    "ended",
    "expired",
    "unconfirmed",
    "gone",
    "failed",
];
const WATCHED: [&str; 20] = [
    "connecting",
    "awaiting",
    "idle",
    "starting",
    "live",
    "paused",
    "away",
    "server",
    "trouble",
    "recovering",
    "offline",
    "lost",
    "rejected",
    "unanswered",
    "removed",
    "expired",
    "refused",
    "gone",
    "broken",
    "ended",
];

impl Bench<Window> {
    /// Hosts a room at the stage that `scene` names. Returns what its session is told.
    fn host(&mut self, scene: &str) -> UnboundedReceiver<PresenterCommand> {
        let ctx = self.ctx.clone();
        let app = &mut self.state.app;
        app.seed_demo_presenter(&ctx, scene);
        let runtime = app.runtime().expect("a runtime");
        let profile = app.state.store.settings.capture_profile;
        let (mut link, told) = PresenterLink::test_channels(&runtime, &ctx, profile);
        let Session::Hosting { link: demo, .. } = &mut app.state.session else {
            panic!("the demo hosts a room")
        };
        link.server = demo.server.take();
        link.access_policy = demo.access_policy;
        link.audio_scope = demo.audio_scope.clone();
        link.source_label = std::mem::take(&mut demo.source_label);
        *demo = link;
        self.settle();
        told
    }

    /// Watches one. Returns what its session is told.
    fn attend(&mut self, scene: &str) -> UnboundedReceiver<ViewerCommand> {
        self.watch(scene);
        let (link, told) = ViewerLink::test_channels();
        let Session::Watching { link: demo, .. } = &mut self.state().session else {
            panic!("the demo watches a room")
        };
        *demo = link;
        told
    }

    fn hosting(&mut self) -> &mut PresenterView {
        match &mut self.state().session {
            Session::Hosting { view, .. } => view,
            _ => panic!("hosts no room"),
        }
    }

    fn watching(&mut self) -> &mut ViewerView {
        self.state().session.watching_mut().expect("watches a room")
    }

    fn theatre(&mut self, on: bool) {
        self.state().room.placement = match on {
            true => Placement::Theatre,
            false => Placement::Stage,
        };
        self.settle();
    }

    /// The picture has the window to itself.
    fn alone(&mut self) -> bool {
        self.state().room_alone()
    }

    /// The controls show over the picture. The shade behind them is the only gradient as wide as
    /// the window.
    fn shows_controls(&self) -> bool {
        let wide = |shade: &Rect| shade.width() >= self.size.x;
        self.gradients().iter().any(wide)
    }

    fn press(&mut self, key: Key) {
        self.key(key);
        self.settle();
    }

    /// The panel over a picture with the window to itself. Nothing else floats there.
    #[track_caller]
    fn card(&self) -> Rect {
        let card = egui::CornerRadius::same(crate::theme::SHEET_RADIUS);
        let mut edges = self.boxes_over_picture();
        edges.retain(|shape| shape.corner_radius == card && !shape.stroke.is_empty());
        let [edge] = &edges[..] else {
            panic!("only the panel floats: {edges:?}");
        };
        edge.rect
    }

    fn drag(&mut self, from: Pos2, to: Pos2) {
        let button = |pos, pressed| Event::PointerButton {
            pos,
            button: PointerButton::Primary,
            pressed,
            modifiers: Modifiers::NONE,
        };
        self.point_at(from);
        self.step(vec![button(from, true)]);
        self.point_at(to);
        self.step(vec![button(to, false)]);
        self.settle();
    }

    /// Clicks and waits long enough that the next click is not the second half of a double click.
    #[track_caller]
    fn choose(&mut self, name: &str) {
        self.click(name);
        self.wait(1.0);
        self.settle();
    }

    fn paints(&self, words: &str) -> bool {
        self.texts().iter().any(|(text, ..)| text == words)
    }

    /// What can be used below the header and left of the panel, in reading order.
    fn offers(&self) -> String {
        let right = self.size.x - PANEL;
        let mut found: Vec<_> = self
            .seen()
            .filter(|seen| {
                let at = seen.rect.center();
                seen.control && seen.enabled && at.x > PAGE.x && at.x < right && at.y > PAGE.y
            })
            .map(|seen| {
                let line = seen.rect.center().y.round();
                (line, seen.rect.left(), seen.name.as_str())
            })
            .collect();
        found.sort_by(|a, b| a.partial_cmp(b).expect("numbers"));
        let names: Vec<_> = found.into_iter().map(|(.., name)| name).collect();
        names.join(", ")
    }

    /// Nothing on the page is cut, or under something else.
    #[track_caller]
    fn assert_tidy(&self, what: &str) {
        self.assert_no_id_clash();
        let window = Rect::from_min_size(Pos2::ZERO, self.size);
        let left = if self.state.app.state.room_alone() {
            0.0
        } else {
            PAGE.x
        };
        // Lists in the panel scroll, and so may their first and last line be cut.
        let panel = self.size.x - PANEL - 13.0;
        // Controls lie over the picture.
        let controls: Vec<_> = self
            .seen()
            .filter(|seen| seen.control && seen.name != SCREEN)
            .filter(|seen| seen.rect.left() >= left && seen.visible.is_positive())
            .collect();
        for (at, one) in controls.iter().enumerate() {
            let whole = one.visible.intersect(window).expand(0.5);
            let fits = if one.rect.left() < panel {
                whole.contains_rect(one.rect)
            } else {
                whole.x_range().contains(one.rect.left())
                    && whole.x_range().contains(one.rect.right())
            };
            assert!(
                fits,
                "{what}: {} at {:?} is cut to {whole:?}",
                one.name, one.rect
            );
            for other in &controls[at + 1..] {
                let shared = one.visible.intersect(other.visible);
                assert!(
                    shared.width() <= 1.0 || shared.height() <= 1.0,
                    "{what}: {} and {} overlap",
                    one.name,
                    other.name
                );
            }
        }
        for (text, rect, clip) in self.texts() {
            let ours = (left..panel).contains(&rect.left());
            assert!(
                !ours || clip.expand(0.5).contains_rect(rect),
                "{what}: {text:?} at {rect:?} is cut to {clip:?}"
            );
        }
        // Only what people type can be longer than its place.
        let ours = |text: &String| !text.contains("Featherstonehaugh");
        let short = self.shortened().into_iter().find(ours);
        assert_eq!(short, None, "{what}");
    }
}

const HOST_BAR: &str = "Pause, Change source, Pointers, Sound, Quality, Stop sharing";

#[test]
fn every_state_of_your_room_says_one_thing_and_offers_what_applies() {
    let asked = format!("Decline Priya, Let in Priya, {HOST_BAR}");
    let kept = format!("Dismiss, {HOST_BAR}");
    let many = format!("Show who wants to join, {HOST_BAR}");
    let live = "Sharing Display 1";
    // The state in the header, whether it is live, the message on the stage, and what to do there.
    let states: [(&str, &str, bool, &str, &str); 21] = [
        ("creating", "", false, "Opening your room…", "Cancel"),
        ("unanswered", "", false, "Opening your room…", "Cancel"),
        (
            "idle",
            "Not sharing",
            false,
            "Share your screen",
            "Share screen, Copy invite link",
        ),
        (
            "picking",
            "Not sharing",
            false,
            "Choose what to share",
            "Cancel",
        ),
        (
            "starting",
            "Not sharing",
            false,
            "Starting to share…",
            "Cancel",
        ),
        ("first", live, false, "Waiting for the picture…", HOST_BAR),
        ("live", live, true, "", &asked),
        ("alone", live, true, "", HOST_BAR),
        (
            "paused",
            "Paused",
            false,
            "Sharing is paused",
            "Resume, Change source, Pointers, Sound, Quality, Stop sharing",
        ),
        ("reconnecting", live, false, "", HOST_BAR),
        (
            "problem",
            "Not sharing",
            false,
            "The shared window closed",
            "Share screen, Copy invite link",
        ),
        ("kept", live, true, "", &kept),
        ("requests", live, true, "", &many),
        // The room is full, so nobody can be let in.
        (
            "crowd",
            live,
            true,
            "",
            &asked.replace("Let in Priya, ", ""),
        ),
        ("long", live, true, "", ""),
        ("closing", "", false, "Closing your room…", ""),
        ("ended", "", false, "This room has ended", "Back to Home"),
        (
            "expired",
            "",
            false,
            "This room's time is up",
            "Back to Home",
        ),
        (
            "unconfirmed",
            "",
            false,
            "The room may still be open",
            "Back to Home",
        ),
        (
            "gone",
            "",
            false,
            "The server lost this room",
            "Back to Home",
        ),
        (
            "failed",
            "",
            false,
            "Couldn't open the room",
            "Try again, Back to Home",
        ),
    ];
    assert_eq!(states.map(|(scene, ..)| scene), HOSTED);
    let mut bench = window(NORMAL);
    for (scene, header, is_live, stage, offers) in states {
        bench.host(scene);
        assert_eq!(bench.paints("LIVE"), is_live, "{scene}");
        if !header.is_empty() {
            assert_eq!(bench.get(header).role, Role::Status, "{scene}");
        }
        let picture = bench.pictures().len();
        assert_eq!(picture, usize::from(stage.is_empty()), "{scene}");
        assert!(stage.is_empty() || bench.paints(stage), "{scene}");
        // Of the two in "long", one has a name that fills several lines here.
        if scene != "long" {
            assert_eq!(bench.offers(), offers, "{scene}");
        }
        // Whoever can't be reached is not written to.
        let open = !matches!(
            scene,
            "creating"
                | "unanswered"
                | "closing"
                | "ended"
                | "expired"
                | "unconfirmed"
                | "gone"
                | "failed"
        );
        assert_eq!(bench.has(COMPOSER), open, "{scene}");
        assert_eq!(bench.has("Room options"), open, "{scene}");
        bench.assert_no_id_clash();
    }
}

const WATCH_BAR: &str = "Mute this screen, Volume of Mara Kovács's screen, Picture quality, \
                         Picture size, Pointer, Full screen, Open in a window, Leave room";

#[test]
fn without_the_server_a_room_says_so_and_nothing_that_nobody_knows() {
    use clarity_client::presence::PresenceState;
    let mut bench = window(NORMAL);
    bench.watch("live");
    assert!(bench.paints("5 here · 3h 12m left"));
    let lost = PresenceLinkState::Running(PresenceState::Reconnecting);
    bench.state().presence_view.link = lost;
    bench.settle();
    assert!(bench.paints("3h 12m left"), "people may come and go");
    bench.state().presence_view.link = PresenceLinkState::Running(PresenceState::Connected);
    for scene in ["server", "offline"] {
        bench.watch(scene);
        assert!(bench.paints("3h 12m left"), "{scene}: the same server");
        assert!(bench.paints("Can't reach the server"), "{scene}");
        assert!(bench.paints("Trying again…"), "{scene}");
        assert!(!bench.has("Try again"), "{scene}: nothing can answer");
    }
    bench.watch("trouble");
    let watching = format!("{} You can keep watching.", state::UNREACHABLE);
    assert!(bench.has(&watching));

    bench.host("reconnecting");
    let watched = format!(
        "{} Whoever is watching still sees your screen.",
        state::UNREACHABLE
    );
    assert!(bench.has(&watched));
    bench.hosting().viewers.clear();
    bench.settle();
    assert!(bench.has(state::UNREACHABLE), "{:?}", bench.names());
    // On the way back into a room that was left.
    bench.host("unanswered");
    assert!(bench.has(state::UNREACHABLE), "{:?}", bench.names());
    assert!(bench.paints("Opening your room…"));
}

#[test]
fn every_state_of_a_watched_room_says_one_thing_and_offers_what_applies() {
    let watching = format!("{SCREEN}, {WATCH_BAR}");
    // Nobody points at a picture that stands still.
    let stands = WATCH_BAR.replace("Pointer, ", "");
    let again = format!("{SCREEN}, Try again, {stands}");
    let still = format!("{SCREEN}, {stands}");
    // The state in the sidebar, the message on the stage, and what to do there.
    let states: [(&str, &str, &str, &str); 20] = [
        ("connecting", "Joining…", "Joining the room…", "Cancel"),
        (
            "awaiting",
            "Waiting to be let in",
            "Waiting to be let in",
            "Cancel",
        ),
        (
            "idle",
            "Not sharing",
            "Waiting for Mara Kovács to share",
            "Leave room",
        ),
        (
            "starting",
            "Starting…",
            "Waiting for the picture…",
            "Leave room",
        ),
        ("live", "Watching", "", &watching),
        ("paused", "Paused", "Sharing is paused", "Leave room"),
        (
            "away",
            "Presenter is away",
            "Mara Kovács is away",
            "Leave room",
        ),
        (
            "server",
            "Can't reach the server",
            "Can't reach the server",
            "Leave room",
        ),
        ("trouble", "Can't reach the server", "", &watching),
        ("recovering", "Reconnecting…", "Reconnecting…", &again),
        (
            "offline",
            "Can't reach the server",
            "Can't reach the server",
            &still,
        ),
        (
            "lost",
            "Picture lost",
            "The picture didn't come back",
            "Try again, Leave room",
        ),
        (
            "rejected",
            "Not let in",
            "You weren't let in",
            "Back to Home",
        ),
        (
            "unanswered",
            "Nobody answered",
            "Nobody answered",
            "Ask again, Back to Home",
        ),
        ("removed", "Removed", "You were removed", "Back to Home"),
        (
            "expired",
            "Room ended",
            "This room's time is up",
            "Back to Home, Message Mara Kovács",
        ),
        (
            "refused",
            "Couldn't join",
            "Couldn't join this room",
            "Back to Home",
        ),
        (
            "gone",
            "Stopped working",
            "The server lost this room",
            "Back to Home, Message Mara Kovács",
        ),
        (
            "broken",
            "Stopped working",
            "The room stopped working",
            "Try again, Back to Home",
        ),
        (
            "ended",
            "Room ended",
            "This room has ended",
            "Back to Home, Message Mara Kovács",
        ),
    ];
    assert_eq!(states.map(|(scene, ..)| scene), WATCHED);
    let mut bench = window(NORMAL);
    for (scene, sidebar, stage, offers) in states {
        bench.watch(scene);
        assert_eq!(bench.paints("LIVE"), scene == "live", "{scene}");
        assert!(bench.text(sidebar).right() < PAGE.x, "{scene}");
        assert!(stage.is_empty() || bench.paints(stage), "{scene}");
        assert_eq!(bench.offers(), offers, "{scene}");
        let picture = matches!(scene, "live" | "trouble" | "recovering" | "offline");
        assert_eq!(bench.pictures().len(), usize::from(picture), "{scene}");
        let inside = !matches!(
            scene,
            "connecting"
                | "awaiting"
                | "rejected"
                | "unanswered"
                | "removed"
                | "expired"
                | "refused"
                | "gone"
                | "broken"
                | "ended"
        );
        assert_eq!(bench.has(COMPOSER), inside, "{scene}");
        bench.assert_no_id_clash();
    }
}

#[test]
fn everything_fits_at_every_size() {
    let sizes = [
        MINIMUM,
        SMALL,
        vec2(1099.0, 620.0),
        vec2(1100.0, 620.0),
        NORMAL,
        vec2(1920.0, 1080.0),
        vec2(2560.0, 1440.0),
    ];
    for size in sizes {
        let mut bench = window(size);
        for (hosted, scene) in HOSTED
            .map(|scene| (true, scene))
            .into_iter()
            .chain(WATCHED.map(|scene| (false, scene)))
        {
            match hosted {
                true => drop(bench.host(scene)),
                false => bench.watch(scene),
            }
            for theatre in [false, true] {
                bench.theatre(theatre);
                bench.assert_tidy(&format!("{scene} at {size:?}, theatre {theatre}"));
                let opener = [OPENER, "Chat and stats"];
                if let Some(name) = opener.into_iter().find(|name| bench.has(name)) {
                    bench.choose(name);
                    let on = bench.get(name).on;
                    bench.assert_tidy(&format!("{scene} at {size:?} with the panel {on:?}"));
                }
            }
        }
    }
}

#[test]
fn a_long_answer_from_the_server_stays_in_the_window() {
    let answer = "A friends-only room needs between one and sixty-four friend codes. ".repeat(4);
    for size in [SMALL, NORMAL] {
        let mut bench = window(size);
        bench.host("creating");
        let failed = HostEnd::CreateFailed(answer.clone());
        bench.hosting().on(HostEvent::Ended(failed));
        bench.settle();
        bench.assert_tidy("a room that didn't open");
        bench.host("live");
        let refused = Problem::refused(answer.clone());
        bench.hosting().on(HostEvent::ShareFailed(refused));
        bench.settle();
        bench.assert_tidy("a share that didn't start");
        for end in [WatchEnd::Refused, WatchEnd::Failed] {
            bench.watch("connecting");
            bench.watching().on(WatchEvent::Ended(end(answer.clone())));
            bench.settle();
            bench.assert_tidy("a room that can't be joined");
        }
    }
}

/// As on Linux without the desktop portal. A call says the same.
#[test]
fn a_desktop_that_shares_no_screens_says_what_helps() {
    let gap = crate::share_check::Gap::Desktop;
    let mut bench = window(NORMAL);
    bench.host("idle");
    bench.hosting().on(HostEvent::Share);
    let ticket = bench.hosting().picking_ticket().expect("a pick");
    let result = Err(PickFailure::Failed(Problem::gap(&gap)));
    bench.hosting().on(HostEvent::Picked { ticket, result });
    bench.settle();
    let [why, help] = gap.words();
    bench.text(why.trim_end_matches('.'));
    bench.text(help);
    assert!(bench.has("Share screen"), "to try again once it is there");
}

#[test]
fn without_friends_a_new_room_asks_who_comes_in() {
    let access = |friends: bool| {
        let mut bench = window(NORMAL);
        if !friends {
            bench.state().store.contacts = Default::default();
        }
        bench.keys(Modifiers::COMMAND, Key::N);
        bench.settle();
        let access = bench.state().new_room_access;
        assert!(bench.paints(access.label()));
        bench.choose("Create room");
        // No server answers here, so the dialog stays. It asks for nothing else.
        assert_eq!(bench.state().overlay, Overlay::Create);
        access
    };
    assert_eq!(access(true), RoomAccess::FriendsOnly);
    assert_eq!(access(false), RoomAccess::AskFirst);
}

#[test]
fn the_bar_drops_words_before_it_gets_too_narrow() {
    for scale in [1.0, 1.25, 1.5] {
        let mut bench = window(SMALL);
        bench.scale = scale;
        for width in (940..1500).step_by(20) {
            bench.size.x = width as f32;
            for (hosted, scene, end) in [
                (true, "alone", "Stop sharing"),
                (true, "paused", "Stop sharing"),
                (false, "live", "Leave room"),
                (false, "paused", "Leave room"),
            ] {
                match hosted {
                    true => drop(bench.host(scene)),
                    false => bench.watch(scene),
                }
                bench.assert_tidy(&format!("{scene}, {end} at {width} and scale {scale}"));
                assert!(bench.paints(end), "the red button keeps its words");
            }
        }
    }
}

#[test]
fn stop_is_in_reach_with_any_tab_and_in_theatre_at_every_scale() {
    for scale in [1.0, 1.25, 1.5] {
        for tab in ["Chat", "Stats"] {
            for theatre in [false, true] {
                for keyboard in [false, true] {
                    let mut bench = window(SMALL);
                    bench.scale = scale;
                    let mut told = bench.host("live");
                    bench.choose(OPENER);
                    bench.choose(tab);
                    bench.theatre(theatre);
                    let messages = bench.hosting().messages.len();
                    let what = format!("{tab}, theatre {theatre}, scale {scale}");
                    bench.assert_tidy(&what);
                    if keyboard {
                        for _ in 0..60 {
                            if bench.focused() == "Stop sharing" {
                                break;
                            }
                            bench.key(Key::Tab);
                        }
                        assert_eq!(bench.focused(), "Stop sharing", "{what}");
                        bench.press(Key::Enter);
                    } else {
                        bench.choose("Stop sharing");
                    }
                    assert!(matches!(told.try_recv(), Ok(PresenterCommand::StopShare)));
                    assert!(told.try_recv().is_err(), "{what}: nothing else");
                    bench.hosting().on(HostEvent::Sharing(SharingState::Idle));
                    bench.settle();
                    assert!(bench.hosting().open().is_some(), "the room goes on");
                    assert_eq!(bench.hosting().messages.len(), messages);
                    assert!(!bench.alone(), "there is nothing to look at");
                    if !theatre {
                        assert_eq!(bench.get(tab).on, Some(true));
                    }
                }
            }
        }
    }
}

#[test]
fn escape_closes_an_open_popover_and_leaves_theatre_alone() {
    let popovers = [
        (true, "Sound", "Share sound"),
        (true, "Quality", "Save bandwidth"),
        (false, "Picture quality", "Save bandwidth"),
        (false, "Picture size", "Actual size"),
    ];
    for (hosted, opener, inside) in popovers {
        let mut bench = window(NORMAL);
        match hosted {
            true => drop(bench.host("alone")),
            false => bench.watch("live"),
        }
        bench.theatre(true);
        bench.choose(opener);
        assert!(bench.has(inside), "{opener} opens");
        bench.press(Key::Escape);
        assert!(!bench.has(inside), "{opener} closes");
        assert!(bench.alone(), "only {opener} closes");
        assert_eq!(bench.focused(), opener);
        bench.press(Key::Escape);
        assert!(!bench.alone());
        assert!(bench.state().on_screen(Screen::Room));
    }
}

/// Their edges let through what is below, and that would be the video.
#[test]
fn no_picture_shows_in_the_edge_of_what_lies_over_it() {
    let filled = |bench: &Bench<Window>, bounds: Rect| {
        bench.boxes_over_picture().iter().any(|shape| {
            shape.fill.is_opaque() && shape.stroke.is_empty() && shape.rect.contains_rect(bounds)
        })
    };
    let mut bench = window(SMALL);
    bench.host("live");
    bench.choose(OPENER);
    let [picture] = bench.pictures()[..] else {
        panic!("one picture plays");
    };
    let panel = picture.with_min_x(bench.size.x - PANEL);
    assert!(filled(&bench, panel), "the panel");
    bench.theatre(true);
    let card = bench.card();
    assert!(filled(&bench, card), "{card}");
}

#[test]
fn the_chat_over_a_picture_moves_by_its_grip_and_covers_no_controls() {
    for size in [NORMAL, SMALL] {
        for (hosted, end) in [(true, "Stop sharing"), (false, "Leave room")] {
            let mut bench = window(size);
            match hosted {
                true => drop(bench.host("alone")),
                false => bench.watch("live"),
            }
            bench.theatre(true);
            bench.choose("Chat");
            let start = bench.card();
            assert_eq!(start.height(), 420.0, "it leaves most of the picture free");
            let grip = |bench: &Bench<Window>| bench.card().center_top() + vec2(0.0, 8.0);
            let by = vec2(-120.0, -40.0);
            let from = grip(&bench);
            bench.drag(from, from + by);
            assert_eq!(bench.card(), start.translate(by));
            assert!(bench.get(COMPOSER).rect.right() < start.right() - 100.0);
            // As far as the mouse goes, in every direction.
            for corner in [vec2(-1.0, -1.0), vec2(1.0, -1.0), vec2(1.0, 1.0)] {
                let from = grip(&bench);
                bench.drag(from, from + corner * 3000.0);
                let what = format!("{end} at {size:?}, to {corner:?}");
                bench.assert_tidy(&what);
                let card = bench.card();
                for name in [end, "Search", "Leave theatre"] {
                    let control = bench.get(name).rect;
                    assert!(!card.intersects(control), "{what}: {name} is free");
                }
            }
            assert_eq!(bench.card(), start, "back in its corner");
            let from = grip(&bench);
            bench.drag(from, from + by);
            bench.theatre(false);
            bench.theatre(true);
            assert_eq!(bench.card(), start.translate(by), "it stays there");
        }
    }
}

#[test]
fn the_mouse_cursor_stays_over_the_chat_and_goes_over_the_picture() {
    let mut bench = window(NORMAL);
    bench.watch("live");
    bench.theatre(true);
    bench.choose("Chat");
    let grip = bench.card().center_top() + vec2(0.0, 8.0);
    bench.drag(grip, grip - vec2(500.0, 0.0));
    let card = bench.card();
    let left = pos2(card.left() - 40.0, card.center().y);
    let right = pos2(card.right() + 40.0, card.center().y);
    let below = pos2(card.center().x, bench.size.y - 20.0);
    for (at, hidden) in [
        (card.center(), false),
        (left, true),
        (right, true),
        (below, true),
    ] {
        bench.point_at(at);
        bench.wait(3.0);
        bench.settle();
        assert!(!bench.has("Search"), "nobody uses the controls");
        assert_eq!(bench.cursor() == CursorIcon::None, hidden, "{at}");
    }
    bench.point_at(card.center_top() + vec2(0.0, 8.0));
    bench.settle();
    assert_eq!(bench.cursor(), CursorIcon::Grab);
}

/// On Linux the system can play the video on a surface below the window, which leaves its place open.
#[test]
fn only_the_place_of_a_native_video_is_open() {
    for (size, scale) in [(SMALL, 1.5), (NORMAL, 1.0), (vec2(1920.0, 1080.0), 1.25)] {
        let mut bench = window(size);
        bench.scale = scale;
        bench.watch("live");
        let view = bench.watching();
        view.native_video = true;
        view.native_size = Some((1280, 720));
        view.picture = Default::default();
        for theatre in [false, true] {
            bench.theatre(theatre);
            // Until the controls over the picture are gone.
            bench.wait(3.0);
            bench.settle();
            let place = bench.watching().stage_rect.expect("the video has a place");
            assert!((place.aspect_ratio() - 16.0 / 9.0).abs() < 0.01, "{place}");
            assert_eq!(
                theatre,
                place.width() >= size.x - 1.0 || place.height() >= size.y - 1.0
            );
            bench.assert_open_only(place);
        }
        bench.theatre(false);
        bench
            .watching()
            .on(WatchEvent::Sharing(SharingState::Paused));
        bench.settle();
        bench.assert_open_only(Rect::NOTHING);
        bench.watching().on(WatchEvent::Sharing(SharingState::Live));
        bench.state().go(Screen::Home);
        bench.settle();
        bench.assert_open_only(Rect::NOTHING);
    }
}

#[test]
fn escape_closes_the_panel_over_the_stage_before_theatre() {
    let mut bench = window(NORMAL);
    bench.watch("live");
    bench.theatre(true);
    bench.choose("Chat");
    assert_eq!(bench.focused(), COMPOSER);
    bench.write("half a sentence");
    bench.press(Key::Escape);
    assert!(!bench.has(COMPOSER));
    assert!(bench.alone());
    assert_eq!(bench.focused(), "Chat", "back to what opened it");
    bench.press(Key::Escape);
    assert!(!bench.alone());
    assert_eq!(bench.draft(COMPOSER), "half a sentence");

    let mut bench = window(SMALL);
    bench.watch("live");
    bench.choose(OPENER);
    assert_eq!(bench.focused(), COMPOSER);
    bench.press(Key::Escape);
    assert!(!bench.has(COMPOSER));
    assert_eq!(bench.focused(), OPENER, "back to what opened it");
    bench.press(Key::Escape);
    assert!(bench.state().on_screen(Screen::Room), "a page is no layer");
}

#[test]
fn the_name_editor_opens_in_a_small_window_and_takes_one_escape() {
    const EDITOR: &str = "Your name in this room";
    let mut bench = window(SMALL);
    let mut told = bench.attend("live");
    bench.choose(OPENER);
    bench.choose("People");
    bench.choose("Change your name");
    assert!(bench.get(EDITOR).focused, "ready to type");
    bench.assert_no_id_clash();
    bench.press(Key::Escape);
    assert!(!bench.has(EDITOR));
    assert!(bench.has("Close panel"), "the panel under it stays");
    assert_eq!(bench.focused(), "Change your name");
    // The next one is not swallowed.
    bench.press(Key::Escape);
    assert!(!bench.has("Close panel"));
    assert!(told.try_recv().is_err());

    bench.choose(OPENER);
    bench.choose("Change your name");
    bench.keys(Modifiers::COMMAND, Key::A);
    bench.write("Ada");
    bench.press(Key::Enter);
    assert!(!bench.has(EDITOR));
    assert!(matches!(told.try_recv(), Ok(ViewerCommand::SetDisplayName(name)) if name == "Ada"));
    assert!(bench.paints("Ada") && bench.paints("(you)"));
}

#[test]
fn a_message_that_is_too_long_stays_in_the_field_and_says_by_how_much() {
    let mut bench = window(NORMAL);
    let mut told = bench.host("live");
    let long = "x".repeat(CHAT_MAX_TEXT_CHARACTERS + 2);
    bench.click(COMPOSER);
    bench.write(&long);
    bench.settle();
    assert!(bench.has("Too long by 2. Shorten it to send it."));
    assert!(!bench.has("Send"));
    bench.press(Key::Enter);
    assert_eq!(bench.draft(COMPOSER), long);
    assert!(told.try_recv().is_err());
    assert_eq!(bench.focused(), COMPOSER);
    bench.press(Key::Backspace);
    assert!(bench.has("Too long by 1. Shorten it to send it."));
    bench.press(Key::Backspace);
    bench.press(Key::Enter);
    assert_eq!(bench.draft(COMPOSER), "");
    assert!(
        matches!(told.try_recv(), Ok(PresenterCommand::Chat(text)) if long.starts_with(&text) && text.len() == CHAT_MAX_TEXT_CHARACTERS)
    );
}

#[test]
fn a_new_share_never_starts_under_the_last_picture() {
    let mut bench = window(NORMAL);
    bench.host("alone");
    assert_eq!(bench.pictures().len(), 1);
    bench.hosting().on(HostEvent::Sharing(SharingState::Idle));
    bench.settle();
    bench.hosting().on(HostEvent::Sharing(SharingState::Live));
    bench.settle();
    assert!(bench.pictures().is_empty());
    assert!(!bench.paints("LIVE"));

    bench.watch("live");
    assert_eq!(bench.pictures().len(), 1);
    bench.watching().on(WatchEvent::Sharing(SharingState::Idle));
    bench.settle();
    bench.watching().on(WatchEvent::Sharing(SharingState::Live));
    bench.settle();
    assert!(bench.pictures().is_empty());
    assert!(!bench.paints("LIVE"));
    assert!(bench.paints("Waiting for the picture…"));
    assert!(!bench.paints("Watching"), "nor does the sidebar say so");
}

#[test]
fn the_controls_in_theatre_leave_and_return_without_moving_the_picture() {
    for hosted in [true, false] {
        let mut bench = window(NORMAL);
        let control = match hosted {
            true => {
                bench.host("alone");
                "Stop sharing"
            }
            false => {
                bench.watch("live");
                "Leave room"
            }
        };
        bench.point_at(pos2(600.0, 300.0));
        bench.theatre(true);
        let picture = bench.pictures();
        let whole = Rect::from_min_size(Pos2::ZERO, NORMAL);
        assert!(
            (picture[0].width() - whole.width()).abs() < 1.0,
            "as big as it gets"
        );
        assert!(bench.shows_controls() && bench.has("Search"));
        bench.wait(3.0);
        bench.settle();
        assert!(!bench.shows_controls(), "nobody uses them");
        assert!(!bench.has("Search"), "the title bar goes with them");
        assert_eq!(bench.cursor(), CursorIcon::None);
        assert_eq!(bench.pictures(), picture);
        bench.point_at(pos2(620.0, 310.0));
        bench.settle();
        assert!(bench.shows_controls() && bench.has("Search"));
        assert_eq!(bench.pictures(), picture);
        // As in a call they leave from under a mouse that rests on them, because it is often still
        // there after the click that brought the picture here. An open menu holds them.
        let on_it = bench.get(control).rect.center();
        bench.point_at(on_it);
        for _ in 0..5 {
            bench.wait(1.0);
        }
        assert!(!bench.shows_controls());
        bench.choose(if hosted { "Sound" } else { "Picture quality" });
        for _ in 0..5 {
            bench.wait(1.0);
        }
        assert!(bench.shows_controls());
    }
}

#[test]
fn a_message_from_theatre_does_not_bring_the_controls_back() {
    let mut bench = window(NORMAL);
    bench.watch("live");
    bench.theatre(true);
    bench.choose("Chat");
    bench.wait(3.0);
    bench.settle();
    assert!(!bench.shows_controls());
    bench.write("looks good");
    bench.key(Key::Backspace);
    bench.settle();
    assert!(!bench.shows_controls(), "whoever writes looks at the text");
    assert_eq!(bench.draft(COMPOSER), "looks goo");
}

#[test]
fn the_title_bar_goes_with_the_controls_even_when_nothing_else_moves() {
    let mut bench = window(NORMAL);
    bench.host("alone");
    bench.theatre(true);
    assert!(bench.shows_controls() && bench.has("Search"));
    bench.wait(3.0);
    while bench.moving {
        bench.step(vec![]);
    }
    assert!(!bench.shows_controls() && !bench.has("Search"));
    // Without a picture there is nothing that they could cover.
    bench.host("paused");
    bench.theatre(true);
    bench.wait(3.0);
    bench.settle();
    assert!(bench.paints("Resume") && bench.has("Search"));
}

#[test]
fn t_turns_theatre_on_only_where_there_is_a_picture_and_never_while_typing() {
    let mut bench = window(NORMAL);
    bench.host("idle");
    bench.press(Key::T);
    assert!(!bench.alone(), "there is nothing to look at");
    bench.host("alone");
    bench.click(COMPOSER);
    bench.press(Key::T);
    assert!(!bench.alone(), "that is a letter");
    bench.press(Key::Escape);
    bench.press(Key::T);
    assert!(bench.alone());
    bench.press(Key::T);
    assert!(!bench.alone());
}

#[test]
fn full_screen_ends_in_every_way_that_people_try() {
    let ways: [(&str, Way); 7] = [
        ("Esc", |b| b.press(Key::Escape)),
        ("T", |b| b.press(Key::T)),
        ("F11", |b| b.press(Key::F11)),
        ("its button", |b| b.choose("Leave full screen")),
        ("another page", |b| {
            b.state().go(Screen::Home);
            b.settle();
        }),
        ("the end of the share", |b| {
            b.watching().on(WatchEvent::Sharing(SharingState::Idle));
            b.settle();
        }),
        ("the end of the room", |b| {
            let end = clarity_client::viewer::EndReason::RoomClosed;
            let end = crate::watch::WatchEnd::Room(end);
            b.watching().on(WatchEvent::Ended(end));
            b.settle();
        }),
    ];
    for (how, leave) in ways {
        let mut bench = window(NORMAL);
        bench.watch("live");
        bench.asked();
        bench.choose("Full screen");
        assert_eq!(bench.asked(), [ViewportCommand::Fullscreen(true)]);
        assert!(!bench.has("Search"), "a full display has no title bar");
        leave(&mut bench);
        assert_eq!(bench.asked(), [ViewportCommand::Fullscreen(false)], "{how}");
        bench.state().go(Screen::Room);
        bench.settle();
        assert!(!bench.alone(), "{how}");
    }
}

#[test]
fn a_picture_offers_the_same_in_a_room_as_in_a_call() {
    let mut bench = window(NORMAL);
    let mut told = bench.attend("live");
    let ways: [Way; 2] = [
        |b| {
            let middle = b.get(SCREEN).rect.center();
            b.press_at(middle, PointerButton::Secondary);
            b.settle();
        },
        |b| {
            b.focus(SCREEN);
            b.keys(Modifiers::SHIFT, Key::F10);
            b.settle();
        },
    ];
    for open in ways {
        open(&mut bench);
        for words in ["Full screen", "Open in a window", "Leave room"] {
            assert!(bench.get_as(Role::MenuItem, words).enabled, "{words}");
        }
        let save = bench.get_as(Role::MenuItemCheckBox, "Save bandwidth").rect;
        bench.click_at(save.center());
        bench.settle();
        assert!(matches!(
            told.try_recv(),
            Ok(ViewerCommand::VideoLimit { .. })
        ));
        assert!(told.try_recv().is_err(), "a menu is no place to point at");
    }
    bench.focus(SCREEN);
    bench.press(Key::Space);
    assert!(!bench.alone(), "nobody can pause it");
    bench.press(Key::Enter);
    assert_eq!(bench.state().room.placement, Placement::Full);
}

/// Embedded, or it would open a second window.
fn popped_out(size: Vec2) -> Bench<Window> {
    let mut bench = window(size);
    bench.ctx.set_embed_viewports(true);
    bench.watch("live");
    bench.choose("Open in a window");
    bench
}

const AWAY: &str = "This screen is in its own window";

#[test]
fn a_room_in_its_own_window_leaves_the_page_and_comes_back() {
    let mut bench = popped_out(NORMAL);
    assert!(bench.paints(AWAY));
    assert_eq!(bench.pictures().len(), 1, "it plays once");
    for gone in ["Theatre", "Open in a window"] {
        assert!(!bench.has(gone), "{gone}");
    }
    assert!(bench.has(COMPOSER), "the chat stays");
    for key in [Key::T, Key::F11] {
        bench.press(key);
        assert!(bench.paints(AWAY), "{key:?} is for a picture on the page");
    }
    // It stays open wherever its user goes.
    bench.state().go(Screen::Home);
    bench.settle();
    assert_eq!(bench.pictures().len(), 1);
    bench.choose("Bring back to the room");
    assert!(bench.state().on_screen(Screen::Room));
    assert_eq!(bench.state().room.placement, Placement::Stage);
    assert_eq!(bench.focused(), SCREEN);
    bench.choose("Open in a window");
    bench.press(Key::Tab);
    bench.focus("Bring back");
    bench.press(Key::Enter);
    assert!(!bench.paints(AWAY));
    assert_eq!(bench.focused(), SCREEN);
}

#[test]
fn the_window_of_a_room_stays_for_a_pause_and_goes_with_the_share() {
    let mut bench = popped_out(NORMAL);
    let share = |bench: &mut Bench<Window>, state| {
        bench.watching().on(WatchEvent::Sharing(state));
        bench.settle();
    };
    share(&mut bench, SharingState::Paused);
    assert!(bench.paints(AWAY));
    assert!(bench.paints("Sharing is paused"), "in the window");
    share(&mut bench, SharingState::Live);
    assert!(bench.paints(AWAY));
    share(&mut bench, SharingState::Idle);
    assert!(!bench.paints(AWAY));
    assert!(bench.paints("Waiting for Mara Kovács to share"));
    share(&mut bench, SharingState::Live);
    assert!(!bench.paints(AWAY), "the next one starts on the page");
}

#[test]
fn f11_fills_the_display_only_where_there_is_a_picture_to_watch() {
    let mut bench = window(NORMAL);
    let told = |bench: &mut Bench<Window>| {
        bench.asked();
        bench.press(Key::F11);
        bench.asked()
    };
    bench.watch("idle");
    assert_eq!(told(&mut bench), []);
    bench.host("alone");
    assert_eq!(told(&mut bench), [], "you see your own screen anyway");
    bench.watch("live");
    bench.click(COMPOSER);
    assert_eq!(told(&mut bench), [ViewportCommand::Fullscreen(true)]);
}

#[test]
fn whoever_asks_to_come_in_is_seen_from_every_page_and_answered_on_home() {
    const ASKS: &str = "Priya wants to join your room";
    let mut bench = window(NORMAL);
    let mut told = bench.host("live");
    let row = |bench: &Bench<Window>| {
        let row = bench.get("Your room");
        row.description.clone().unwrap_or_default()
    };
    for screen in [
        Screen::Groups,
        Screen::Settings,
        Screen::Friends,
        Screen::Home,
    ] {
        bench.state().go(screen);
        bench.settle();
        let says = row(&bench);
        let expected = ["Somebody wants to join", "1 new for you"];
        assert!(expected.iter().all(|it| says.contains(it)), "{says}");
    }
    let home = |bench: &Bench<Window>| {
        let names = bench.names();
        names.iter().any(|name| name.starts_with("Home, "))
    };
    assert!(bench.has(ASKS) && home(&bench));
    bench.choose("Let in Priya");
    let sent = told.try_recv();
    assert!(matches!(sent, Ok(PresenterCommand::ApproveViewer(id)) if id == "p1"));
    assert!(!bench.has(ASKS));
    assert!(bench.state().on_screen(Screen::Home));
    let says = row(&bench);
    assert!(
        says.starts_with("Sharing, ") && !says.contains("new"),
        "{says}"
    );
}

#[test]
fn a_screen_reader_hears_who_is_at_the_door_before_the_answers() {
    let mut bench = window(NORMAL);
    bench.host("live");
    let order = |bench: &Bench<Window>, asks: &str| {
        let names = bench.names();
        let row = [asks, "Decline Priya", "Let in Priya"];
        let at = row.map(|name| names.iter().position(|seen| *seen == name));
        assert!(at[0].is_some() && at.is_sorted(), "{names:?}");
        for button in &row[1..] {
            assert_eq!(
                bench.get(button).description.as_deref(),
                Some(crate::room::Caller::UNKNOWN)
            );
        }
    };
    order(&bench, "Priya wants to join");
    bench.theatre(true);
    order(&bench, "Priya wants to join");
    bench.state().go(Screen::Home);
    bench.settle();
    order(&bench, "Priya wants to join your room");
}

#[test]
fn the_pointer_and_the_size_say_what_does_the_same_without_them() {
    let mut bench = window(NORMAL);
    bench.attend("live");
    let says =
        |bench: &Bench<Window>, name| bench.get(name).description.clone().unwrap_or_default();
    assert!(says(&bench, "Pointer").contains("Holding Shift does the same"));
    for (size, how) in [
        ("Fit", "Click the screen"),
        ("Fill", "press F"),
        ("Actual size", "press F"),
    ] {
        bench.click("Picture size");
        bench.settle();
        bench.click(size);
        bench.settle();
        let says = says(&bench, "Picture size");
        assert!(
            says.contains(how) && says.contains("Click"),
            "{size}: {says}"
        );
    }
    bench.click("Pointer");
    bench.settle();
    assert_eq!(
        says(&bench, "Picture size"),
        "Press F to fit.",
        "a click points now"
    );
}

#[test]
fn home_answers_one_person_at_a_time_and_says_when_nobody_else_fits() {
    let mut bench = window(NORMAL);
    let mut told = bench.host("long");
    bench.state().go(Screen::Home);
    bench.settle();
    let first = bench.hosting().open().expect("open").requests[0].clone();
    let name = first.name.expect("a name");
    let at = bench.get(&format!("Decline {name}")).rect.center();
    // The second click of a double click lands on the next one.
    bench.click_at(at);
    bench.settle();
    assert!(bench.get("Decline Priya").rect.contains(at));
    bench.click_at(at);
    bench.settle();
    let sent = told.try_recv();
    assert!(matches!(sent, Ok(PresenterCommand::RejectViewer(id)) if id == first.peer_id));
    assert!(told.try_recv().is_err() && bench.has("Decline Priya"));

    bench.host("crowd");
    bench.state().go(Screen::Home);
    bench.settle();
    let row = bench.get("Priya wants to join your room");
    assert_eq!(row.description.as_deref(), Some(crate::room::FULL));
    assert!(!bench.get("Let in Priya").enabled && bench.get("Decline Priya").enabled);

    // Many of them would push everything else away.
    let mut told = bench.host("requests");
    bench.state().go(Screen::Home);
    bench.settle();
    assert!(bench.has("5 people want to join your room") && !bench.has("Let in Priya"));
    bench.choose("Show who wants to join");
    assert!(bench.state().on_screen(Screen::Room));
    bench.choose("Let in Priya");
    assert!(matches!(told.try_recv(), Ok(PresenterCommand::ApproveViewer(id)) if id == "p0"));
}

#[test]
fn somebody_at_the_door_is_told_outside_the_window_unless_that_is_switched_off() {
    let mut bench = window(NORMAL);
    let now = std::time::Instant::now();
    let _told = bench.host("live");
    let mut rings = |in_front, wanted| {
        bench.state().store.settings.notify_requests = wanted;
        bench.state().door_rings(in_front, now)
    };
    assert!(!rings(true, true), "the window shows it");
    assert!(!rings(false, false));
    assert!(rings(false, true));
    assert!(!rings(false, true), "once");
    bench.hosting().on(HostEvent::Ended(HostEnd::Closed));
    assert!(!bench.state().door_rings(false, now));
    assert_eq!(bench.state().doorbell, crate::notice::Doorbell::Quiet);
}

#[test]
fn a_guest_who_leaves_never_passes_a_click_on_to_the_next_one() {
    for theatre in [false, true] {
        let mut bench = window(SMALL);
        let mut told = bench.host("long");
        bench.theatre(theatre);
        let first = bench.hosting().open().expect("open").requests[0].clone();
        let name = first.name.expect("a name");
        let at = bench.get(&format!("Let in {name}")).rect.center();
        let click = |pressed| Event::PointerButton {
            pos: at,
            button: PointerButton::Primary,
            pressed,
            modifiers: Modifiers::NONE,
        };
        bench.point_at(at);
        bench.step(vec![click(true)]);
        bench
            .hosting()
            .on(HostEvent::RequestGone(first.peer_id.clone()));
        bench.state().answer_request(first.peer_id, true);
        bench.step(vec![click(false)]);
        assert!(told.try_recv().is_err());
        bench.settle();
        assert_eq!(bench.get("Let in Priya").rect.center().y, at.y);
        bench.wait(1.0);
        bench.choose("Let in Priya");
        assert!(matches!(told.try_recv(), Ok(PresenterCommand::ApproveViewer(id)) if id == "p2"));
        // An answer counts once.
        bench.state().answer_request("p2".into(), false);
        assert!(told.try_recv().is_err());
        assert!(!bench.has("Let in Priya"));
    }
}

#[test]
fn a_double_click_answers_one_person() {
    let mut bench = window(NORMAL);
    let mut told = bench.host("long");
    let at = bench.get("Let in Priya").rect.center();
    let above = pos2(at.x, at.y - 48.0);
    bench.click_at(above);
    bench.click_at(above);
    assert!(matches!(told.try_recv(), Ok(PresenterCommand::ApproveViewer(id)) if id == "p1"));
    assert!(told.try_recv().is_err());
    assert!(bench.has("Let in Priya"), "Priya still waits");
}

#[test]
fn the_keyboard_goes_on_to_the_next_person_and_then_back_to_the_room() {
    let mut bench = window(NORMAL);
    let mut told = bench.host("long");
    for _ in 0..60 {
        if bench.focused().starts_with("Let in ") {
            break;
        }
        bench.key(Key::Tab);
    }
    assert_ne!(bench.focused(), "Let in Priya", "the first one first");
    bench.press(Key::Enter);
    assert_eq!(bench.focused(), "Let in Priya");
    bench.press(Key::Enter);
    assert_eq!(bench.focused(), OPENER);
    for expected in ["p1", "p2"] {
        assert!(
            matches!(told.try_recv(), Ok(PresenterCommand::ApproveViewer(id)) if id == expected)
        );
    }
}

#[test]
fn the_keyboard_reaches_every_answer_in_a_long_list_of_requests() {
    let mut bench = window(MINIMUM);
    let mut told = bench.host("requests");
    let open = "Show who wants to join";
    let close = "Hide who wants to join";
    assert_eq!(bench.get(open).expanded, Some(false));
    bench.focus(open);
    bench.press(Key::Enter);
    assert_eq!(bench.focused(), close);
    assert_eq!(bench.get(close).expanded, Some(true));
    assert_eq!(
        bench.get("Let in Tom").description.as_deref(),
        Some("clr-Q7F2-XKLM"),
        "someone with a code who isn't a friend"
    );
    for who in ["Priya", "Tom", "Noor", "Ivan", "Lena"] {
        for action in ["Decline", "Let in"] {
            bench.press(Key::Tab);
            let name = format!("{action} {who}");
            assert_eq!(bench.focused(), name);
            bench.wait(0.3);
            bench.settle();
            let button = bench.get(&name);
            assert!(
                button.visible.expand(0.5).contains_rect(button.rect),
                "{button:?}"
            );
        }
    }
    bench.press(Key::Enter);
    assert!(matches!(told.try_recv(), Ok(PresenterCommand::ApproveViewer(id)) if id == "p4"));
    assert!(told.try_recv().is_err());
    assert_eq!(bench.focused(), "Let in Ivan");
}

#[test]
fn many_requests_take_one_line_until_they_are_wanted() {
    let mut bench = window(SMALL);
    let mut told = bench.host("requests");
    assert!(bench.has("5 people want to join"));
    assert!(!bench.has("Let in Priya"));
    let closed = bench.pictures()[0];
    bench.choose("Show who wants to join");
    assert!(bench.has("Let in Priya"));
    let open = bench.pictures()[0];
    assert!(open.height() > 150.0, "the picture stays worth looking at");
    assert!(open.height() < closed.height());
    bench.choose("Decline Priya");
    assert!(matches!(told.try_recv(), Ok(PresenterCommand::RejectViewer(id)) if id == "p0"));
    bench.choose("Hide who wants to join");
    assert!(!bench.has("Let in Tom"));
}

#[test]
fn a_full_room_says_so_instead_of_dropping_an_answer() {
    let mut bench = window(NORMAL);
    let mut told = bench.host("crowd");
    let full = "The room is full. You can let people in after someone leaves.";
    assert!(bench.has(full));
    assert!(!bench.get("Let in Priya").enabled);
    bench.hosting().viewers.remove("Bea");
    bench.settle();
    assert!(!bench.has(full));
    bench.choose("Let in Priya");
    assert!(matches!(told.try_recv(), Ok(PresenterCommand::ApproveViewer(id)) if id == "p1"));
}

#[test]
fn people_go_by_the_name_they_have_in_this_app() {
    let mut bench = window(NORMAL);
    bench.host("alone");
    let mut ask = |peer_id: &str, name: &str, code: Option<String>| {
        let request = state::JoinRequest {
            peer_id: peer_id.into(),
            name: Some(name.into()),
            friend_code: code,
        };
        bench.hosting().on(HostEvent::JoinRequested(request));
    };
    // Anyone can type any name. The server vouches for a code.
    ask("p1", "Your boss", Some(Person::Mara.code()));
    ask("p2", "Mara Kovács", None);
    bench.settle();
    assert!(!bench.has("Let in Your boss"));
    let mut rows: Vec<_> = bench
        .seen()
        .filter(|seen| seen.name == "Let in Mara Kovács")
        .map(|seen| seen.rect.center().y)
        .collect();
    rows.sort_by(f32::total_cmp);
    assert_eq!(rows.len(), 2);
    let friend = bench.text("Friend").center().y;
    assert!((friend - rows[0]).abs() < 8.0);
    // Nothing vouches for the other, which the row says to whoever wonders.
    let texts = bench.texts();
    let marked = texts.iter().filter(|(text, ..)| text == "Friend").count();
    assert_eq!(marked, 1);
    let asks = texts.iter().filter(|(text, ..)| text == "wants to join");
    let asks: Vec<_> = asks.map(|(_, rect, _)| rect.center()).collect();
    let hint = |bench: &mut Bench<Window>, at: Pos2| {
        bench.point_at(at);
        bench.wait(1.0);
        bench.step(vec![]);
        bench.paints("Anyone with the link can ask, under any name.")
    };
    for at in asks {
        let typed = (at.y - rows[1]).abs() < 8.0;
        assert_eq!(hint(&mut bench, at), typed, "{at:?}");
    }
    // Once inside they are still the same person.
    let boss = state::ViewerCard {
        name: "Your boss".into(),
        friend_code: Some(Person::Mara.code()),
        connected: true,
        ..Default::default()
    };
    bench.hosting().viewers.insert("p1".into(), boss);
    for tab in ["People", "Stats"] {
        bench.choose(tab);
        let listed = |name: &str| {
            let panel = bench.size.x - PANEL;
            let texts = bench.texts();
            texts
                .iter()
                .any(|(text, rect, _)| text == name && rect.left() > panel)
        };
        assert!(listed("Mara Kovács"), "{tab}");
        assert!(!listed("Your boss"), "{tab}");
    }
}

#[test]
fn answering_two_people_with_the_same_name_distinguishes_a_friend_from_a_guest() {
    let mut bench = window(MINIMUM);
    let mut told = bench.host("alone");
    for (peer_id, code) in [("friend", Some(Person::Mara.code())), ("guest", None)] {
        bench
            .hosting()
            .on(HostEvent::JoinRequested(state::JoinRequest {
                peer_id: peer_id.into(),
                name: Some("Mara Kovács".into()),
                friend_code: code,
            }));
    }
    bench.settle();
    let warning = "Anyone with the link can ask, under any name.";
    for action in ["Let in Mara Kovács", "Decline Mara Kovács"] {
        let mut answers: Vec<_> = bench.seen().filter(|seen| seen.name == action).collect();
        answers.sort_by(|a, b| a.rect.top().total_cmp(&b.rect.top()));
        assert_eq!(answers.len(), 2);
        assert_eq!(
            answers[0].description,
            Some(format!("Friend, {}", Person::Mara.code()))
        );
        assert_eq!(answers[1].description.as_deref(), Some(warning));
    }
    assert!(bench.paints("Unverified"));
    bench.assert_tidy("a friend and a guest at the door");
    for _ in 0..60 {
        bench.press(Key::Tab);
        if bench.focused() == "Decline Mara Kovács" && bench.paints(warning) {
            break;
        }
    }
    assert_eq!(bench.focused(), "Decline Mara Kovács");
    assert!(bench.paints(warning));
    bench.press(Key::Enter);
    assert!(matches!(told.try_recv(), Ok(PresenterCommand::RejectViewer(id)) if id == "guest"));
    assert!(told.try_recv().is_err());
}

#[test]
fn admission_actions_identify_same_named_friends_and_pending_contacts_in_the_room_and_on_home() {
    let mut bench = window(NORMAL);
    bench.host("alone");
    let first = Person::Mara.code();
    let second = Person::Priya.code();
    let pending = Person::Dan.code();
    let store = &mut bench.state().store;
    let own = store.identity.as_ref().unwrap().friend_code();
    store.contacts.rename(&first, "Mara");
    store.contacts.rename(&second, "Mara");
    store.contacts.add(&pending, "Mara", &own).unwrap();
    for (index, code) in [&first, &second, &pending].into_iter().enumerate() {
        bench
            .hosting()
            .on(HostEvent::JoinRequested(state::JoinRequest {
                peer_id: format!("p{index}"),
                name: Some("Mara".into()),
                friend_code: Some(code.clone()),
            }));
    }
    let expected = [
        format!("Friend, {first}"),
        format!("Friend, {second}"),
        pending,
    ];
    for screen in [Screen::Room, Screen::Home] {
        bench.state().go(screen);
        bench.settle();
        for action in ["Let in Mara", "Decline Mara"] {
            let descriptions: Vec<_> = bench
                .seen()
                .filter(|seen| seen.name == action)
                .map(|seen| seen.description.as_deref().unwrap())
                .collect();
            assert_eq!(
                descriptions.len(),
                expected.len(),
                "{action}: {descriptions:?}"
            );
            for detail in &expected {
                assert!(
                    descriptions.contains(&detail.as_str()),
                    "{action}: {descriptions:?}"
                );
            }
        }
    }
}

#[test]
fn after_a_friends_room_you_can_write_to_them() {
    let mut bench = window(NORMAL);
    bench.watch("expired");
    bench.choose("Message Mara Kovács");
    assert!(bench.state().session.is_none());
    assert!(bench.state().on_screen(Screen::Groups));
    assert!(
        bench.has("Message Mara Kovács"),
        "the composer of that chat"
    );
    // Two buttons never lead to the same place.
    bench.watch("expired");
    bench.state().go(Screen::Groups);
    bench.state().go(Screen::Room);
    bench.settle();
    assert_eq!(bench.offers(), "Back to conversation");
}

#[test]
fn what_others_write_in_a_room_is_said_out_loud_for_a_moment() {
    let mut bench = window(NORMAL);
    bench.watch("live");
    assert!(bench.has("Message the room"));
    assert_eq!(bench.spoken(), [""; 0], "it was there before");
    let write = |bench: &mut Bench<Window>, from: &str, text: &str, origin| {
        let messages = &mut bench.watching().messages;
        state::push_chat_message(messages, from.into(), text.into(), origin);
        bench.settle();
    };
    let unread = state::ChatOrigin::Unread;
    write(&mut bench, "You", "Mine", state::ChatOrigin::Sent);
    assert_eq!(bench.spoken(), [""; 0]);
    write(&mut bench, "Guest", "hello", unread);
    assert_eq!(bench.spoken(), ["Guest: hello"]);
    write(&mut bench, "Guest", "anyone?", unread);
    assert_eq!(bench.spoken(), ["Guest: anyone?"], "each one once");
    bench.wait(4.1);
    assert_eq!(bench.spoken(), [""; 0]);
    // What came while the chat was closed is said when it opens again.
    bench.choose(OPENER);
    assert!(!bench.has("Message the room"));
    for _ in 0..4 {
        write(&mut bench, "Guest", "hm", unread);
    }
    bench.choose(OPENER);
    assert_eq!(bench.spoken(), ["4 new messages"]);
}

#[test]
fn unread_messages_wait_until_someone_sees_them() {
    for theatre in [false, true] {
        let mut bench = window(SMALL);
        bench.watch("live");
        bench.theatre(theatre);
        let opener = if theatre { "Chat" } else { OPENER };
        let messages = &mut bench.watching().messages;
        let unread = state::ChatOrigin::Unread;
        state::push_chat_message(messages, "Guest".into(), "hello".into(), unread);
        bench.settle();
        let unread = |bench: &mut Bench<Window>| bench.state().session.chat_label();
        assert_eq!(unread(&mut bench), "Chat (1)", "the panel is closed");
        assert!(bench.paints("1"), "the button says so");
        bench.in_front = false;
        bench.choose(opener);
        assert_eq!(
            unread(&mut bench),
            "Chat (1)",
            "another window has the focus"
        );
        bench.state().open_join();
        bench.in_front = true;
        bench.settle();
        assert_eq!(unread(&mut bench), "Chat (1)", "it is behind a dialog");
        bench.press(Key::Escape);
        assert_eq!(unread(&mut bench), "Chat");
    }
}

#[test]
fn technical_facts_are_in_stats_and_access_is_in_the_details() {
    let mut bench = window(NORMAL);
    let mut told = bench.host("live");
    let everywhere = |bench: &Bench<Window>| -> Vec<String> {
        bench.texts().into_iter().map(|(text, ..)| text).collect()
    };
    let technical = |words: &String| {
        ["AV1", "VP8", "Mb/s", "kbps", "YCIUG6X8", "secret"]
            .iter()
            .any(|term| words.contains(term))
    };
    assert!(!everywhere(&bench).iter().any(technical));
    bench.choose("People");
    assert!(!everywhere(&bench).iter().any(technical));
    for words in ["3 here", "Good connection", "Weak connection"] {
        assert!(bench.paints(words), "{words}");
    }
    bench.choose("Stats");
    assert!(everywhere(&bench).iter().any(|words| words.contains("AV1")));
    bench.state().room.report = Some(Ok("C:\\report.json".to_owned()));
    bench.settle();
    assert!(bench.spoken().contains(&"Saved to C:\\report.json"));
    bench.choose("Room options");
    bench.choose("Room details");
    for words in ["Only people you let in", "YCIUG6X8"] {
        assert!(bench.paints(words), "{words}");
    }
    // The key of the room is in the link, which is copied and never shown.
    assert!(
        !everywhere(&bench)
            .iter()
            .any(|words| words.contains("secret"))
    );
    bench.press(Key::Escape);
    bench.choose("Copy invite link");
    assert_eq!(
        bench.copied(),
        Some("https://clarity.example/r/YCIUG6X8#secret")
    );
    assert!(told.try_recv().is_err());
}

#[test]
fn the_screen_audience_lists_connected_viewers_and_keeps_mute_separate() {
    for size in [SMALL, NORMAL] {
        let mut bench = window(size);
        let _told = bench.host("live");
        let watchers = bench.get("2 watching");
        assert_eq!(
            watchers.description.as_deref(),
            Some("Watching your screen · Ade Okafor, June Tan")
        );
        assert!(
            !watchers
                .rect
                .intersects(bench.get("Mute room notifications").rect)
        );
        bench.choose("2 watching");
        assert!(bench.has("Watching your screen"));
        assert!(bench.paints("Ade Okafor") && bench.paints("June Tan"));
        bench.press(Key::Escape);
        bench.hosting().viewers.get_mut("v2").unwrap().connected = false;
        bench.settle();
        assert_eq!(
            bench.get("1 watching").description.as_deref(),
            Some("Watching your screen · June Tan")
        );
        bench.choose("Mute room notifications");
        assert!(bench.has("Unmute room notifications"));
        assert!(bench.has("1 watching"));
        bench.hosting().viewers.clear();
        bench.settle();
        bench.choose("0 watching");
        assert!(bench.has("Nobody is watching your screen."));
        bench.press(Key::Escape);
        bench.attend("live");
        assert!(bench.has("Mute room notifications"));
        assert!(!bench.has("0 watching"));
    }
}

#[test]
fn the_header_of_your_room_says_who_can_join() {
    let policies = [
        (RoomAccessPolicy::Public, "Anyone with the link"),
        (RoomAccessPolicy::ApprovalRequired, "You let people in"),
        (RoomAccessPolicy::FriendsOnly, "Friends only"),
    ];
    let mut bench = window(NORMAL);
    let mut small = window(SMALL);
    let hosted = |bench: &mut Bench<Window>, policy| {
        bench.host("live");
        let Session::Hosting { link, .. } = &mut bench.state().session else {
            panic!("hosts a room")
        };
        link.access_policy = policy;
        bench.settle();
    };
    for (policy, words) in policies {
        let name = format!("Access: {words}");
        hosted(&mut bench, policy);
        assert!(bench.paints(words), "{words}");
        bench.choose(&name);
        assert!(bench.has("Room details"), "{words}");
        // The words go before the number of people, and the icon stays.
        small.point_at(Pos2::ZERO);
        hosted(&mut small, policy);
        assert!(!small.paints(words), "{words}");
        assert!(small.paints("3 here"), "{words}");
        let icon = small.get(&name).rect.center();
        small.point_at(icon);
        small.wait(1.0);
        small.settle();
        assert!(small.paints(words), "{words} in the tooltip");
    }
    for scene in HOSTED {
        bench.host(scene);
        let can_join = bench.hosting().can_chat();
        assert_eq!(bench.has("Access: You let people in"), can_join, "{scene}");
    }
    bench.attend("live");
    assert!(!bench.names().iter().any(|name| name.starts_with("Access")));
}

/// Just then people want to copy a link from the chat, or to find out what went wrong.
#[test]
fn a_room_that_ended_keeps_its_chat_and_its_stats() {
    let last = "Can you open the second sheet?";
    for (size, hosts) in [
        (NORMAL, true),
        (NORMAL, false),
        (SMALL, true),
        (SMALL, false),
    ] {
        let what = format!("{size:?}, {hosts}");
        let mut bench = window(size);
        match hosts {
            true => drop(bench.host("live")),
            false => bench.watch("live"),
        }
        if size == SMALL {
            bench.choose(OPENER);
        }
        assert!(bench.paints(last), "{what}");
        if hosts {
            bench.hosting().on(HostEvent::Ended(HostEnd::Closed));
        } else {
            let end = WatchEnd::Room(EndReason::RoomClosed);
            bench.watching().on(WatchEvent::Ended(end));
        }
        bench.settle();
        assert!(bench.paints("This room has ended"), "{what}");
        assert!(bench.paints(last), "{what}: the chat stays open");
        // Nobody is there to write to.
        for gone in [COMPOSER, "People", OPENER] {
            assert!(!bench.has(gone), "{what}: {gone}");
        }
        bench.choose("Stats");
        assert!(bench.has("Save report"), "{what}");
        assert_eq!(bench.paints("June Tan"), hosts, "{what}: for each viewer");
        bench.choose("Chat and stats");
        assert!(!bench.has("Save report"), "{what}: it closes as before");
        bench.assert_tidy(&what);
    }
}

#[test]
fn an_ended_room_opens_nothing_by_itself_and_has_nothing_for_whoever_never_got_in() {
    let mut bench = window(NORMAL);
    bench.watch("live");
    bench.watching().messages.clear();
    let end = WatchEnd::Room(EndReason::RoomClosed);
    bench.watching().on(WatchEvent::Ended(end));
    bench.settle();
    assert!(
        !bench.has("Save report"),
        "the chat was open, and it was empty"
    );
    bench.choose("Stats");
    assert!(bench.has("Save report"));

    for scene in [
        "connecting",
        "awaiting",
        "rejected",
        "unanswered",
        "refused",
    ] {
        bench.watch(scene);
        for name in [OPENER, "Chat and stats", "Chat", "Stats"] {
            assert!(!bench.has(name), "{scene}: {name}");
        }
    }
}

#[cfg(windows)]
#[test]
fn a_press_of_quick_share_does_what_is_missing_or_says_why_it_cannot() {
    use crate::quick_share::Press;
    const QUESTION: Press = Press::Refuse("Answer the question in Clarity Share first.");
    const WATCHING: Press = Press::Refuse("Leave the room you're watching first.");
    const BUSY: Press = Press::Refuse("Clarity Share is still busy. Try again in a moment.");
    const LOST: Press = Press::Refuse(state::UNREACHABLE);
    let mut bench = window(NORMAL);
    assert_eq!(Press::now(bench.state()), Press::Share);
    for (scene, press) in [
        ("creating", BUSY),
        ("unanswered", LOST),
        ("idle", Press::Share),
        ("problem", Press::Share),
        ("picking", BUSY),
        ("starting", BUSY),
        ("live", Press::Copy),
        ("paused", Press::Copy),
        ("reconnecting", LOST),
        ("closing", BUSY),
        ("ended", Press::Share),
        ("failed", Press::Share),
    ] {
        let _told = bench.host(scene);
        assert_eq!(Press::now(bench.state()), press, "{scene}");
        bench.state().overlay = Overlay::None;
    }
    for (scene, press) in [
        ("connecting", WATCHING),
        ("live", WATCHING),
        ("ended", Press::Share),
    ] {
        bench.watch(scene);
        assert_eq!(Press::now(bench.state()), press, "{scene}");
    }
    for question in [Overlay::Create, Overlay::SourcePicker(Default::default())] {
        bench.state().overlay = question;
        assert_eq!(Press::now(bench.state()), QUESTION);
    }
    bench.state().open_palette();
    assert_eq!(Press::now(bench.state()), Press::Share);
}

/// A room can be open for seconds before what the press shares is on. Another window may have the
/// focus by then.
#[cfg(windows)]
#[test]
fn a_press_while_the_one_before_is_at_work_shares_nothing_else() {
    use crate::quick_share::{Awaits, Press};
    let mut bench = window(NORMAL);
    let since = Awaits::Sound(std::time::Instant::now());
    for (scene, awaits, press) in [
        ("creating", Awaits::Share, Press::Wait),
        ("idle", Awaits::Share, Press::Wait),
        ("picking", Awaits::Share, Press::Wait),
        ("starting", Awaits::Share, Press::Wait),
        ("live", since, Press::Wait),
        // The one before says no more than this until the server is back.
        (
            "unanswered",
            Awaits::Share,
            Press::Refuse(state::UNREACHABLE),
        ),
        ("reconnecting", since, Press::Refuse(state::UNREACHABLE)),
    ] {
        let _told = bench.host(scene);
        bench.state().overlay = Overlay::None;
        if let Session::Hosting { link, .. } = &mut bench.state().session {
            link.awaits = awaits;
        }
        assert_eq!(Press::now(bench.state()), press, "{scene}");
    }
}

#[cfg(windows)]
#[test]
fn notification_sounds_follow_listening_and_capture_without_unmuting_anything() {
    use crate::{host::RoomSound, presenter::AudioScope};
    let silent = |bench: &Bench<Window>| {
        let app = &bench.state.app;
        crate::notification_sound::quiet(&app.state, &app.groups).is_some()
    };
    for (scene, quiet) in [
        ("call", false), // The microphone starts muted, the speakers do not.
        ("call-deafened", true),
        ("call-joining", true),
        ("call-reconnecting", true),
        ("record-running", true),
        ("record-look", false),
    ] {
        let mut bench = window(NORMAL);
        bench.scene(&format!("groups.{scene}"));
        assert_eq!(silent(&bench), quiet, "{scene}");
    }
    let mut bench = window(NORMAL);
    bench.watch("live");
    for volume in [Volume::Muted(80), Volume::Playing(0), Volume::Dragging(0)] {
        bench.watching().volume = volume;
        assert!(silent(&bench));
        crate::notification_sound::preview(
            &mut bench.state.app.state,
            &bench.state.app.groups,
            &bench.ctx,
        );
        assert!(!bench.state().tray.sounds.busy());
        assert_eq!(bench.watching().volume, volume);
    }
    bench.watching().volume = Volume::Playing(20);
    assert!(!silent(&bench));
    let _told = bench.host("live");
    let Session::Hosting { link, view } = &mut bench.state().session else {
        unreachable!()
    };
    link.audio_scope = AudioScope::All;
    view.sound = RoomSound::default();
    assert!(silent(&bench), "the notice would go to the audience");
    bench.hosting().sound = RoomSound::Off;
    assert!(!silent(&bench), "sharing only a picture");
    let Session::Hosting { link, view } = &mut bench.state().session else {
        unreachable!()
    };
    link.audio_scope = AudioScope::Filtered;
    view.sound = RoomSound::default();
    assert!(
        !silent(&bench),
        "Clarity is excluded from application capture"
    );
}

#[cfg(windows)]
#[test]
fn live_room_viewer_sounds_default_on_without_balloon_spam_and_follow_the_bell() {
    use crate::{
        audience::AudienceChange::*,
        notification_sound::{Alert, Sounds},
    };
    let mut bench = window(NORMAL);
    let _told = bench.host("live");
    let (tray, said) = crate::tray::Tray::overheard();
    let app = &mut bench.state.app;
    let ctx = &bench.ctx;
    app.state.tray = tray;
    assert!(!app.state.store.settings.notify_viewers);
    crate::tray::pump(&mut app.state, &mut app.groups, ctx);
    assert!(matches!(
        app.state.tray.sounds,
        Sounds::Waiting {
            alert: Alert::RoomViewer(Started),
            ..
        }
    ));
    app.state.tray.sounds.room_changed();
    if let Session::Hosting { view, .. } = &mut app.state.session {
        view.viewers.remove("v1");
    }
    crate::tray::pump(&mut app.state, &mut app.groups, ctx);
    assert!(matches!(
        app.state.tray.sounds,
        Sounds::Waiting {
            alert: Alert::RoomViewer(Stopped),
            ..
        }
    ));
    assert!(said().is_empty());
    bench.choose("Mute room notifications");
    assert!(!bench.state().tray.sounds.busy());
    bench.hosting().viewers.clear();
    let app = &mut bench.state.app;
    app.state.store.settings.notify_viewers = true;
    crate::tray::pump(&mut app.state, &mut app.groups, &bench.ctx);
    assert!(!app.state.tray.sounds.busy());
    assert!(said().is_empty());
    bench.choose("Unmute room notifications");
    let app = &mut bench.state.app;
    crate::tray::pump(&mut app.state, &mut app.groups, &bench.ctx);
    assert!(
        !app.state.tray.sounds.busy(),
        "unmute never replays a departure"
    );
    assert!(said().is_empty());
}

#[cfg(windows)]
#[test]
fn notification_sounds_coalesce_without_swallowing_tray_notices() {
    use crate::notification_sound::{self, Alert, Sounds};
    let mut bench = window(NORMAL);
    let _told = bench.host("live");
    let (tray, said) = crate::tray::Tray::overheard();
    let app = &mut bench.state.app;
    let ctx = &bench.ctx;
    app.state.tray = tray;
    app.state.store.settings.notify_viewers = true;
    // This test exercises optional room balloons while no screen is live.
    let Session::Hosting { view, .. } = &mut app.state.session else {
        unreachable!()
    };
    view.on(crate::host::HostEvent::Sharing(
        clarity_protocol::SharingState::Idle,
    ));
    notification_sound::sync(&mut app.state, &app.groups);
    crate::tray::pump(&mut app.state, &mut app.groups, ctx);
    assert!(matches!(
        app.state.tray.sounds,
        Sounds::Waiting {
            alert: Alert::Joined,
            ..
        }
    ));
    let Session::Hosting { view, .. } = &mut app.state.session else {
        unreachable!()
    };
    view.viewers.clear();
    crate::tray::pump(&mut app.state, &mut app.groups, ctx);
    assert!(matches!(
        app.state.tray.sounds,
        Sounds::Waiting {
            alert: Alert::Joined,
            ..
        }
    ));
    assert_eq!(
        said(),
        ["A viewer joined your room.", "A viewer left your room."]
    );
    notification_sound::drive(&mut app.state, &app.groups, ctx);
    assert!(matches!(app.state.tray.sounds, Sounds::Ready));
    app.state.store.settings.group_alerts = clarity_identity::GroupAlerts::Enabled;
    app.tell(Notice::Messages);
    assert!(matches!(
        app.state.tray.sounds,
        Sounds::Waiting {
            alert: Alert::Notice(Notice::Messages),
            ..
        }
    ));
    app.state
        .set_group_alerts(clarity_identity::GroupAlerts::Quiet);
    notification_sound::drive(&mut app.state, &app.groups, ctx);
    assert!(!app.state.tray.sounds.busy());
    assert_eq!(said(), [Notice::Messages.words()]);
}

/// Whoever presses it looks at another app.
#[cfg(windows)]
#[test]
fn a_press_of_quick_share_that_can_do_nothing_says_why_outside_the_window() {
    let mut bench = window(NORMAL);
    let (tray, said) = crate::tray::Tray::overheard();
    bench.state().tray = tray;
    bench.watch("live");
    bench.online(|app, ctx, _| app.quick_share(ctx, 0));
    assert_eq!(said(), ["Leave the room you're watching first."]);
}

/// The window says it, too, so whoever looks at it needs nothing else.
#[cfg(windows)]
#[test]
fn how_a_share_ended_is_told_outside_the_window_to_whoever_looks_elsewhere() {
    use clarity_client::voice::ShareNotice;
    for in_front in [true, false] {
        let mut bench = window(NORMAL);
        let (tray, said) = crate::tray::Tray::overheard();
        bench.state().tray = tray;
        bench.in_front = in_front;
        let hears = |notice: Notice| match in_front {
            true => vec![],
            false => vec![notice.words().to_owned()],
        };
        let _told = bench.host("live");
        if let Session::Hosting { link, .. } = &bench.state().session {
            link.test_end(HostEnd::Expired);
        }
        bench.settle();
        assert_eq!(said(), hears(Notice::ShareEnded), "with the room");
        for (event, notice) in [
            (VoiceEvent::Recovering, Notice::ShareEnded),
            (
                VoiceEvent::ShareNotice(ShareNotice::SourceGone),
                Notice::SourceGone,
            ),
        ] {
            bench.scene("groups.call-sharing");
            let ctx = bench.ctx.clone();
            bench.groups().call_says(&ctx, vec![event]);
            bench.settle();
            assert_eq!(said(), hears(notice), "in the call");
        }
    }
}

#[cfg(windows)]
#[test]
fn a_press_after_stop_sharing_goes_on_in_the_same_room() {
    let waits = |bench: &mut Bench<Window>| match &bench.state().session {
        Session::Hosting { link, .. } => link.awaits != Default::default(),
        _ => panic!("hosts no room"),
    };
    let mut bench = window(NORMAL);
    let _told = bench.host("idle");
    let press = |bench: &mut Bench<Window>| {
        // There is no such display, so nothing of this computer is captured.
        let nowhere = clarity_client::CaptureTarget::Display(1);
        bench.state().quick_share(nowhere, "Display 1".into());
    };
    press(&mut bench);
    assert!(bench.state().starting.is_none(), "no other room opens");
    assert!(bench.hosting().picking_ticket().is_some());
    assert!(bench.state().overlay.is_none(), "nobody has to choose");
    assert!(waits(&mut bench), "the link follows the picture");
    // Whoever gives up here shares by hand the next time.
    bench.state().stop_share();
    assert!(!waits(&mut bench));
}

#[test]
fn a_question_about_the_room_goes_away_with_it() {
    let mut bench = window(NORMAL);
    for open in ["Room details", "Leave room", "Close room"] {
        bench.host("live");
        bench.choose("Room options");
        bench.choose(open);
        assert!(bench.state().room.sheet != Default::default(), "{open}");
        bench.hosting().on(HostEvent::Ended(HostEnd::Expired));
        bench.settle();
        assert!(bench.state().room.sheet == Default::default(), "{open}");
    }
}

#[test]
fn someone_is_removed_only_after_yes() {
    let mut bench = window(NORMAL);
    let mut told = bench.host("live");
    let ask = |bench: &mut Bench<Window>| {
        bench.choose("Options for June Tan");
        bench.choose("Remove June Tan");
        assert!(bench.has("Remove June Tan?"));
    };
    bench.choose("People");
    ask(&mut bench);
    bench.press(Key::Escape);
    assert!(!bench.has("Remove June Tan?"));
    assert!(told.try_recv().is_err());
    // June leaves while the question is open.
    ask(&mut bench);
    let june = bench.hosting().viewers.remove("v1").expect("June is here");
    bench.settle();
    assert!(!bench.has("Remove June Tan?"));
    bench.hosting().viewers.insert("v1".into(), june);
    bench.settle();
    ask(&mut bench);
    bench.choose("Remove June Tan");
    assert!(matches!(told.try_recv(), Ok(PresenterCommand::KickViewer(id)) if id == "v1"));
    assert!(told.try_recv().is_err());
}

#[test]
fn removing_someone_by_keyboard_stays_among_the_people() {
    for leaves in [false, true] {
        let mut bench = window(NORMAL);
        let mut told = bench.host("live");
        bench.choose("People");
        while bench.focused() != "Options for June Tan" {
            bench.press(Key::Tab);
        }
        for key in [Key::Enter, Key::Enter] {
            bench.press(key);
        }
        assert_eq!(bench.focused(), "Cancel");
        // The server is quick, or June is quicker: the row goes with the question.
        if !leaves {
            bench.press(Key::Tab);
            bench.key(Key::Enter);
            assert!(told.try_recv().is_ok());
        }
        bench.hosting().viewers.remove("v1");
        bench.settle();
        assert!(!bench.has("Remove June Tan?") && !bench.has("Options for June Tan"));
        assert_eq!(bench.focused(), "Change your name");
    }
}

#[test]
fn removing_someone_says_how_they_can_come_back() {
    use clarity_protocol::RoomAccessPolicy::*;
    for (policy, words) in [
        (
            Public,
            "They stop watching, but can come back with the invite link.",
        ),
        (
            ApprovalRequired,
            "They stop watching, and have to ask to come back.",
        ),
        (FriendsOnly, "They stop watching, but can join again."),
    ] {
        let mut bench = window(NORMAL);
        bench.host("live");
        let Session::Hosting { link, .. } = &mut bench.state().session else {
            panic!("hosts no room")
        };
        link.access_policy = policy;
        bench.choose("People");
        bench.choose("Options for June Tan");
        bench.choose("Remove June Tan");
        assert!(bench.has(words), "{policy:?}");
    }
}

#[test]
fn a_paused_room_is_silent_and_says_so_everywhere() {
    let mut bench = window(NORMAL);
    bench.host("paused");
    assert!(bench.paints("Nobody sees or hears anything until you resume."));
    bench.choose("People");
    let own = bench
        .texts()
        .into_iter()
        .filter(|(text, ..)| text == "Paused");
    assert_eq!(own.count(), 2, "in the header and beside your name");
    assert!(!bench.paints("Sharing"));
    // A last measurement must not say that something can be heard.
    let tone = clarity_client::OutgoingAudio::TestTone { dbfs: -20 };
    bench.hosting().sound.measured(tone);
    bench.choose("Sound");
    assert!(bench.paints("The others hear nothing while sharing is paused."));
    assert!(!bench.has("Sound level"));
}

/// "Sound" was a sentence to read. Only a pause could end what the others heard.
#[test]
fn the_switch_ends_the_sound_at_once_and_brings_it_back() {
    let mut bench = window(NORMAL);
    let mut told = bench.host("live");
    let hears = |bench: &Bench<Window>| bench.get("Sound").description.clone().unwrap();
    assert_eq!(hears(&bench), "The others hear Player and Browser.");
    let wide = bench.get("Sound").rect;
    bench.choose("Sound");
    assert!(bench.has("Sound level"));
    bench.choose("Share sound");
    assert!(matches!(
        told.try_recv(),
        Ok(PresenterCommand::HoldAudio(true))
    ));
    assert_eq!(hears(&bench), "The others hear nothing of what you share.");
    assert_eq!(bench.get("Share sound").on, Some(false));
    assert!(!bench.has("Sound level"));
    assert_eq!(bench.get("Sound").rect, wide, "nothing moves");
    bench.choose("Share sound");
    assert!(matches!(
        told.try_recv(),
        Ok(PresenterCommand::HoldAudio(false))
    ));
    assert!(told.try_recv().is_err());
}

#[test]
fn a_room_that_was_opened_without_sound_has_no_switch_for_it() {
    let mut bench = window(NORMAL);
    bench.host("live");
    let Session::Hosting { link, view } = &mut bench.state().session else {
        panic!("hosts no room")
    };
    link.audio_scope = crate::presenter::AudioScope::Off;
    view.sound.measured(clarity_client::OutgoingAudio::Off);
    bench.choose("Sound");
    assert!(bench.paints("The others hear nothing of what you share."));
    assert!(bench.has("Set when you create a room."));
    assert!(!bench.has("Share sound") && !bench.has("Sound level"));
}

#[test]
fn a_share_without_the_sound_that_was_wanted_says_so_until_somebody_has_read_it() {
    const WORDS: &str = "Shared without sound. Change the source to add it.";
    let mut bench = window(SMALL);
    bench.host("alone");
    let none = || clarity_client::OutgoingAudio::Unavailable("no device".to_owned());
    assert!(!bench.has(WORDS));
    bench.hosting().sound.measured(none());
    bench.settle();
    for theatre in [false, true] {
        bench.theatre(theatre);
        assert!(bench.paints(WORDS), "theatre {theatre}");
        assert_eq!(bench.get(WORDS).role, Role::Status);
        bench.assert_tidy("without sound");
    }
    bench.theatre(false);
    bench.choose("Dismiss");
    assert!(!bench.has(WORDS));
    // The control goes on saying it.
    assert_eq!(bench.get("Sound").description.as_deref(), Some(WORDS));
    bench.hosting().on(HostEvent::Sharing(SharingState::Live));
    bench.hosting().sound.measured(none());
    bench.settle();
    assert!(!bench.has(WORDS), "the same source is not told twice");
}

#[test]
fn leaving_your_room_asks_when_somebody_would_notice_and_closes_nothing() {
    const BODY: &str = "The room stays open for 60 seconds, so you can come back.";
    let mut bench = window(NORMAL);
    let left = |bench: &mut Bench<Window>| {
        let rooms = &bench.state().left_rooms;
        rooms.open(std::time::Instant::now()).count()
    };
    let leave = |bench: &mut Bench<Window>| {
        bench.choose("Room options");
        bench.choose("Leave room");
    };
    // Whoever opened a room from a conversation finds the way back on Home as well.
    bench.scene("groups");
    let _told = bench.host("idle");
    leave(&mut bench);
    assert!(bench.state().session.is_none() && bench.state().on_screen(Screen::Home));
    assert_eq!(left(&mut bench), 1);

    for (scene, body) in [
        ("live", format!("Sharing stops. {BODY}")),
        ("paused", format!("Sharing stops. {BODY}")),
        ("problem", BODY.to_owned()),
    ] {
        let mut told = bench.host(scene);
        leave(&mut bench);
        assert!(bench.has("Leave your room?") && bench.has(&body), "{scene}");
        bench.choose("Cancel");
        assert!(bench.state().session.hosting().is_some(), "{scene}");
        leave(&mut bench);
        bench.choose("Leave room");
        assert!(bench.state().on_screen(Screen::Home), "{scene}");
        // It just goes, and the server keeps the room.
        use tokio::sync::mpsc::error::TryRecvError;
        assert!(matches!(told.try_recv(), Err(TryRecvError::Disconnected)));
        assert_eq!(left(&mut bench), 1, "{scene}: the same room");
    }
}

#[test]
fn a_room_is_only_left_while_something_leads_back() {
    let mut bench = window(NORMAL);
    let _told = bench.host("live");
    bench.choose("Room options");
    bench.choose("Leave room");
    // It took too long to answer, and the server gives up on this app.
    bench.hosting().grace = Some(std::time::Duration::ZERO);
    bench.settle();
    assert!(!bench.has("Leave your room?"));
    bench.choose("Room options");
    assert!(bench.has("Close room") && !bench.has("Leave room"));
}

#[test]
fn closing_a_room_asks_first_and_then_leaves_nothing_to_use() {
    let mut bench = window(NORMAL);
    let mut told = bench.host("live");
    let ask = |bench: &mut Bench<Window>| {
        bench.choose("Room options");
        bench.choose("Close room");
        assert!(bench.has("Close this room?"));
    };
    ask(&mut bench);
    bench.choose("Cancel");
    assert!(told.try_recv().is_err());
    ask(&mut bench);
    bench.choose("Close room");
    assert!(matches!(told.try_recv(), Ok(PresenterCommand::CloseRoom)));
    assert_eq!(bench.offers(), "");
    assert!(bench.paints("Closing your room…") && !bench.paints("LIVE"));
    assert!(bench.pictures().is_empty());
}

#[test]
fn saving_bandwidth_is_for_the_connection_in_use() {
    let mut bench = window(NORMAL);
    let mut told = bench.host("alone");
    bench.choose("Quality");
    for on in [true, false] {
        bench.choose("Save bandwidth");
        assert!(matches!(
            told.try_recv(),
            Ok(PresenterCommand::LimitVideo { reduced }) if reduced == on
        ));
        assert!(told.try_recv().is_err());
    }
    let mut told = bench.attend("live");
    bench.choose("Picture quality");
    for on in [true, false] {
        bench.choose("Save bandwidth");
        assert!(matches!(
            told.try_recv(),
            Ok(ViewerCommand::VideoLimit { reduced }) if reduced == on
        ));
        assert!(told.try_recv().is_err());
    }
}

#[test]
fn a_computer_that_cannot_share_says_so_before_the_click() {
    let mut bench = window(NORMAL);
    let mut told = bench.host("idle");
    bench.scene("unavailable");
    assert!(bench.paints("Screen sharing isn't available on this computer"));
    assert_eq!(bench.offers(), "Check again");
    assert!(bench.has(COMPOSER), "the room itself works");
    bench.choose("Check again");
    assert_eq!(bench.offers(), "Share screen, Copy invite link");
    assert!(told.try_recv().is_err());
}

#[test]
fn a_click_on_the_picture_zooms_and_with_the_pointer_shows_the_place() {
    let mut bench = window(NORMAL);
    let mut told = bench.attend("live");
    let whole = bench.pictures()[0];
    let at = whole.center() + vec2(40.0, 20.0);
    bench.click_at(at);
    bench.wait(1.0);
    assert!(bench.pictures()[0].width() > whole.width(), "actual size");
    bench.click_at(at);
    bench.wait(1.0);
    assert_eq!(bench.pictures()[0], whole);
    assert!(
        told.try_recv().is_err(),
        "looking closer is nobody's business"
    );
    bench.choose("Pointer");
    bench.click_at(whole.center());
    bench.settle();
    let Ok(ViewerCommand::Point(x, y)) = told.try_recv() else {
        panic!("nobody sees the pointer")
    };
    let middle = i32::from(u16::MAX / 2);
    assert!((i32::from(x) - middle).abs() < 100 && (i32::from(y) - middle).abs() < 100);
    assert_eq!(bench.pictures()[0], whole, "the picture stays");
}

#[test]
fn the_volume_belongs_to_the_picture_and_mute_remembers_it() {
    let mut bench = window(NORMAL);
    let mut told = bench.attend("live");
    let mut volume = || match told.try_recv() {
        Ok(ViewerCommand::SetVolume(volume)) => volume,
        _ => panic!("the session is told"),
    };
    bench.choose("Mute this screen");
    assert_eq!(volume(), 0.0);
    bench.choose("Unmute this screen");
    assert_eq!(volume(), 1.0);
    let slider = bench.get("Volume of Mara Kovács's screen").rect;
    bench.click_at(slider.center());
    bench.settle();
    assert!((0.4..0.6).contains(&volume()));
}

#[test]
fn a_watched_room_goes_by_its_presenter_in_every_part_of_the_window() {
    let mut bench = window(NORMAL);
    bench.watch("live");
    let name = "Mara Kovács's room";
    let places: Vec<_> = bench
        .texts()
        .into_iter()
        .filter(|(text, ..)| text == name)
        .map(|(_, rect, _)| rect.center())
        .collect();
    let within = |x: std::ops::Range<f32>, y: std::ops::Range<f32>| {
        places
            .iter()
            .any(|at| x.contains(&at.x) && y.contains(&at.y))
    };
    assert!(within(0.0..300.0, 0.0..44.0), "the title bar: {places:?}");
    assert!(within(64.0..304.0, 44.0..800.0), "the sidebar: {places:?}");
    assert!(within(304.0..1280.0, 44.0..92.0), "the header: {places:?}");
    // Mara is in the list of friends too, but this room is where the user is.
    assert!(!bench.has("Join Mara Kovács's room"));
    let on_home = |bench: &mut Bench<Window>| {
        bench.state().go(Screen::Home);
        bench.settle();
        let on_page = |rect: &Rect| rect.left() > PAGE.x && rect.top() > 44.0;
        let texts = bench.texts().into_iter();
        let mut rooms = texts.filter(|(text, rect, _)| text == name && on_page(rect));
        let line = rooms.next().expect("the room").1.center().y;
        let beside = |seen: &&Seen| seen.control && (seen.rect.center().y - line).abs() < 20.0;
        let page = bench.seen().filter(|seen| Part::Page.holds(seen));
        let button = page
            .filter(beside)
            .max_by(|a, b| a.rect.left().total_cmp(&b.rect.left()));
        button.expect("a way in").name.clone()
    };
    assert_eq!(on_home(&mut bench), "Open Mara Kovács's room");
    bench.watch("ended");
    // Only a room that goes on counts.
    assert_eq!(on_home(&mut bench), "Join Mara Kovács's room");
}

#[test]
fn the_title_bar_leaves_the_word_to_the_room_you_look_at() {
    let mut bench = window(NORMAL);
    bench.host("alone");
    let pill = "Sharing your screen";
    assert!(!bench.has(pill), "the header says it");
    bench.theatre(true);
    assert!(bench.has(pill), "theatre has no header");
    bench.theatre(false);
    bench.state().go(Screen::Home);
    bench.settle();
    bench.choose(pill);
    assert!(bench.state().on_screen(Screen::Room));
}

#[test]
fn leaving_a_room_goes_back_to_where_it_was_joined() {
    for (scene, button) in [
        ("awaiting", "Cancel"),
        ("rejected", "Back to conversation"),
        ("idle", "Leave room"),
        ("live", "Leave room"),
    ] {
        let mut bench = window(SMALL);
        bench.click_in(Part::Rail, "Weekend crew, 1 new for you");
        bench.watch(scene);
        bench.choose(button);
        assert!(bench.state().session.is_none(), "{scene}");
        assert!(bench.state().on_screen(Screen::Groups), "{scene}");
        assert_eq!(bench.state().room_return, state::RoomReturn::Home);
    }
}

#[test]
fn without_a_room_the_keyboard_can_open_or_join_one() {
    for button in ["Create a room", "Join with a link or code"] {
        let mut bench = window(SMALL);
        bench.state().go(Screen::Room);
        bench.settle();
        for _ in 0..60 {
            if bench.focused() == button {
                break;
            }
            bench.key(Key::Tab);
        }
        assert_eq!(bench.focused(), button);
        bench.press(Key::Enter);
        assert!(bench.get_as(Role::Dialog, button).enabled);
        bench.press(Key::Escape);
        assert!(bench.state().overlay.is_none());
        assert_eq!(bench.focused(), button, "focus goes back");
    }
}

#[test]
fn a_quiet_room_draws_only_when_something_changes() {
    let mut bench = window(NORMAL);
    let rests = |bench: &mut Bench<Window>, scene: &str| {
        bench.settle();
        bench.settle();
        assert!(!bench.moving, "{scene} asks for frame after frame");
    };
    // A picture draws the app when it changes, and no more than that.
    for scene in ["idle", "picking", "live", "paused", "ended"] {
        bench.host(scene);
        rests(&mut bench, scene);
    }
    for scene in ["awaiting", "idle", "live", "paused", "away", "ended"] {
        bench.watch(scene);
        rests(&mut bench, scene);
    }
}

#[test]
fn a_word_for_a_part_of_the_room_names_nothing_else() {
    let mut bench = window(NORMAL);
    bench.watch("live");
    for token in [
        "people",
        "stats",
        "panel",
        "details",
        "close",
        "remove",
        "theatre",
        "own-window",
    ] {
        assert!(!SCENES.contains(&token), "{token} is a page of the groups");
        assert!(bench.state().apply_scene(token), "{token}");
        assert!(bench.state().on_screen(Screen::Room), "{token}");
    }
}

/// Windows has no dialog of its own for this, so the app lists what can be shared.
#[cfg(windows)]
mod picker {
    use super::*;

    /// Opens it the way people do, and then swaps the list, so that no test ever prints what is
    /// open on this computer.
    fn open(bench: &mut Bench<Window>) {
        bench.key(Key::Enter);
        let state = bench.state();
        assert!(matches!(state.overlay, Overlay::SourcePicker(_)));
        state.overlay = Overlay::SourcePicker(crate::room::demo::source_picker());
        bench.settle();
    }

    #[test]
    fn the_keyboard_opens_it_and_leaves_without_a_capture() {
        let mut bench = window(MINIMUM);
        let mut told = bench.host("idle");
        for _ in 0..60 {
            if bench.focused() == "Share screen" {
                break;
            }
            bench.key(Key::Tab);
        }
        assert_eq!(bench.focused(), "Share screen");
        open(&mut bench);
        bench.assert_no_id_clash();
        for words in ["Cancel", "Only people you let in can watch."] {
            assert!(bench.has(words), "{words}");
        }
        assert!(!bench.get("Start sharing").enabled, "nothing is chosen yet");
        let screen = "Display 2, 1920 × 1080 · 60 Hz";
        for _ in 0..30 {
            if bench.focused() == screen {
                break;
            }
            bench.key(Key::Tab);
        }
        assert_eq!(bench.focused(), screen);
        bench.press(Key::Enter);
        assert_eq!(bench.get(screen).on, Some(true));
        assert_eq!(bench.focused(), "Start sharing");
        for name in ["Start sharing", screen] {
            let item = bench.get(name);
            assert!(
                item.visible.expand(0.5).contains_rect(item.rect),
                "{name}: {item:?}"
            );
        }
        bench.press(Key::Escape);
        assert!(bench.state().overlay.is_none());
        let share = bench.hosting().open().expect("open").share;
        assert_eq!(share, crate::host::Share::Idle);
        assert!(told.try_recv().is_err());
    }
}

fn says(messages: &mut Vec<state::ChatMessage>, link: &str) {
    let (from, text) = ("June Tan".into(), format!("see {link}"));
    state::push_chat_message(messages, from, text, state::ChatOrigin::Read);
}

#[test]
fn a_link_in_the_chat_of_a_room_stays_what_it_is_while_older_messages_go() {
    let page = |n: usize| format!("https://a.example/{n}");
    let mut bench = window(NORMAL);
    bench.watch("live");
    // No more are kept.
    (0..200).for_each(|n| says(&mut bench.watching().messages, &page(n)));
    bench.settle();
    bench.focus(&page(199));
    says(&mut bench.watching().messages, &page(200));
    bench.settle();
    assert_eq!(bench.focused(), page(199));
    bench.key(Key::Enter);
    assert_eq!(bench.opened(), [page(199)]);
    bench.assert_no_id_clash();
}

#[test]
fn a_link_to_another_room_on_the_server_of_this_one_is_a_button() {
    let other = "https://clarity.example/r/OTHER234#k";
    let mut bench = window(NORMAL);
    bench.watch("live");
    says(&mut bench.watching().messages, other);
    bench.settle();
    bench.click("Join room");
    let join = state::SessionStart::Join(other.into());
    assert_eq!(bench.state().starting, state::Starting::Asked(join));

    let mut bench = window(NORMAL);
    let _told = bench.host("live");
    says(&mut bench.hosting().messages, other);
    bench.settle();
    bench.click("Join room");
    bench.settle();
    // The own room has to end first.
    assert!(matches!(bench.state().overlay, state::Overlay::Busy(_)));
}

/// While it only says why it ended, it is in nobody's way.
#[test]
fn an_ended_room_is_replaced() {
    let replaced = |bench: &mut Bench<Window>| {
        let (group, channel) = ("friends", "lounge");
        let call = state::Start::Call { group, channel };
        let role = bench.state().session.role();
        state::decide(role, state::CallRole::None, call) == state::Decision::Proceed
    };
    let mut bench = window(NORMAL);
    let ends = ["ended", "expired", "unconfirmed", "left", "gone", "failed"];
    for scene in HOSTED {
        bench.host(scene);
        assert_eq!(replaced(&mut bench), ends.contains(&scene), "{scene}");
    }
    let ends = [
        "rejected",
        "unanswered",
        "removed",
        "expired",
        "refused",
        "gone",
        "broken",
        "ended",
    ];
    for scene in WATCHED {
        bench.watch(scene);
        assert_eq!(replaced(&mut bench), ends.contains(&scene), "{scene}");
    }
}

/// There is nothing to join, and the key of a room is never shown.
#[test]
fn the_link_to_the_room_one_is_in_can_only_be_copied() {
    for hosts in [false, true] {
        let mut bench = window(NORMAL);
        let link = if hosts {
            bench.host("live");
            bench.hosting().open().expect("open").viewer_url.clone()
        } else {
            bench.watch("live");
            bench.watching().url.clone()
        };
        let messages = match hosts {
            true => &mut bench.hosting().messages,
            false => &mut bench.watching().messages,
        };
        says(messages, &link);
        bench.settle();
        let shown = bench.texts().into_iter().map(|(text, ..)| text);
        let shown = shown.collect::<Vec<_>>().join("\n");
        assert!(!shown.contains("Join room") && !shown.contains("secret"));
        // The host has another one in the header.
        let copy = bench.seen().find(|seen| {
            let below = seen.rect.top() > PAGE.y;
            below && seen.name == "Copy invite link"
        });
        let copy = copy.expect("a button in the chat").rect.center();
        bench.click_at(copy);
        assert_eq!(bench.copied(), Some(&*link));

        // In a conversation it leads back to the room.
        bench.state().go(Screen::Home);
        bench.state().join_room(link);
        bench.settle();
        assert!(bench.state().on_screen(Screen::Room) && bench.state().overlay.is_none());
    }
}

#[test]
fn a_long_chat_draws_only_what_is_near_and_nobody_can_tell() {
    let [read_out, others] = [true, false].map(|read_out| {
        let mut bench = window(NORMAL);
        bench.watch("live");
        for n in 0..150 {
            let from = ["June Tan", "Sam"][n / 4 % 2];
            let text = format!("line {n} {}", "and more ".repeat(n % 30));
            let messages = &mut bench.watching().messages;
            state::push_chat_message(messages, from.into(), text, state::ChatOrigin::Read);
        }
        bench.settle();
        if !read_out {
            bench.ctx.disable_accesskit();
        }
        let panel = Rect::from_min_max(pos2(NORMAL.x - PANEL, 0.0), NORMAL.to_pos2());
        let seen = [0.0, -300.0, -900.0, 400.0, -20_000.0].map(|down| {
            bench.scroll(panel.center(), down);
            let mut texts = bench.texts();
            texts.retain(|(_, at, view)| view.intersect(panel).intersects(*at));
            texts
        });
        (seen, bench.widgets())
    });
    assert_eq!(read_out.0, others.0);
    assert!(others.1 < read_out.1 / 2, "{} {}", others.1, read_out.1);
}

#[test]
fn joining_a_room_again_keeps_your_name_there_and_what_you_were_writing() {
    let mut bench = window(NORMAL);
    bench.watch("broken");
    let link = bench.watching().url.clone();
    bench.watching().chat_draft = "Can you go back one".to_owned();
    bench.watching().volume = Volume::Muted(40);
    bench.state().room.name = Some("A guest".to_owned());
    let mut again = ViewerView::joining(&link);
    assert_eq!(
        bench.state().return_to(&mut again).as_deref(),
        Some("A guest")
    );
    assert_eq!(again.title(), "Mara Kovács's room");
    assert_eq!(again.chat_draft, "Can you go back one");
    assert_eq!(again.volume, Volume::Muted(40));
    // Another room learns nothing of it.
    let mut other = ViewerView::joining("https://clarity.example/r/OTHER234#k");
    assert_eq!(bench.state().return_to(&mut other), None);
    assert_eq!((other.presenter, other.chat_draft.as_str()), (None, ""));
    assert_eq!(other.volume, Volume::default());
}

/// What happens in a room: before, a control that has the keyboard, after, and what has it then.
const HAPPENS: [(&str, &str, &str, &str); 19] = [
    // It stays with everything that is still there, whatever appears before it.
    ("idle", "Chat and people", "live", "Chat and people"),
    ("live", "Chat and people", "idle", "Chat and people"),
    ("idle", "Room options", "live", "Room options"),
    ("live", "Room options", "problem", "Room options"),
    ("live", "Stop sharing", "requests", "Stop sharing"),
    (
        "live",
        "Options for June Tan",
        "crowd",
        "Options for June Tan",
    ),
    ("live", "Pause", "paused", "Resume"),
    // It goes on to the next step, or to something harmless.
    ("live", "Stop sharing", "idle", "Share screen"),
    ("idle", "Share screen", "problem", "Share screen"),
    ("idle", "Share screen", "starting", "Chat and people"),
    ("idle", "Copy invite link", "live", "Chat and people"),
    ("live", "Pause", "ended", "Back to Home"),
    ("live", "Pause", "closing", ""),
    // Nobody types into a button.
    ("live", COMPOSER, "ended", ""),
    ("live", COMPOSER, "requests", COMPOSER),
    ("live", "People", "requests", "People"),
    ("live", "People", "ended", "Back to Home"),
    ("alone", "Copy invite link", "live", "Copy invite link"),
    ("live", "Theatre", "paused", "Theatre"),
];

#[test]
fn the_keyboard_stays_with_its_control_or_goes_on_to_the_next_step() {
    let mut bench = window(NORMAL);
    for (before, control, after, next) in HAPPENS {
        let _told = bench.host(after);
        let opening = crate::room::demo::presenter_view("creating");
        let view = std::mem::replace(bench.hosting(), opening);
        let _told = bench.host(before);
        if control.starts_with("Options for") {
            bench.choose("People");
        }
        bench.focus(control);
        assert_eq!(bench.focused(), control);
        *bench.hosting() = view;
        bench.settle();
        assert_eq!(bench.focused(), next, "{control}: {before} to {after}");
    }
    for (before, control, after, next) in [
        ("connecting", "Cancel", "awaiting", "Cancel"),
        ("awaiting", "Cancel", "idle", "Chat and people"),
        ("starting", "Chat and people", "live", "Chat and people"),
        ("live", "Mute this screen", "trouble", "Mute this screen"),
        ("live", "Mute this screen", "paused", "Chat and people"),
        ("live", "Mute this screen", "lost", "Try again"),
        ("live", "Mute this screen", "ended", "Back to Home"),
        ("live", SCREEN, "trouble", SCREEN),
        ("live", SCREEN, "lost", "Try again"),
        ("live", COMPOSER, "ended", ""),
    ] {
        bench.watch(after);
        let view = std::mem::replace(bench.watching(), ViewerView::joining("https://example.org"));
        bench.watch(before);
        bench.focus(control);
        assert_eq!(bench.focused(), control);
        *bench.watching() = view;
        bench.settle();
        assert_eq!(bench.focused(), next, "{control}: {before} to {after}");
    }
}

#[test]
fn a_menu_of_the_room_stays_open_while_the_room_changes() {
    let mut bench = window(NORMAL);
    let _told = bench.host("live");
    let view = std::mem::replace(
        bench.hosting(),
        crate::room::demo::presenter_view("creating"),
    );
    let _told = bench.host("idle");
    bench.choose("Room options");
    *bench.hosting() = view;
    bench.settle();
    assert!(bench.paints("LIVE"));
    assert!(bench.has("Room details"), "{:?}", bench.names());
}

#[test]
fn after_a_room_is_closed_by_keyboard_the_way_home_has_the_keyboard() {
    let mut bench = window(NORMAL);
    let _told = bench.host("live");
    bench.focus("Room options");
    bench.press(Key::Enter);
    for name in ["Room details", "Leave room", "Close room"] {
        assert_eq!(bench.focused(), name);
        bench.press(match name {
            "Close room" => Key::Enter,
            _ => Key::ArrowDown,
        });
    }
    assert_eq!(bench.focused(), "Cancel");
    bench.press(Key::Tab);
    bench.press(Key::Enter);
    assert!(bench.paints("Closing your room…"));
    bench.wait(2.0);
    bench.hosting().on(HostEvent::Ended(HostEnd::Closed));
    bench.settle();
    assert_eq!(bench.focused(), "Back to Home");
}

#[test]
fn an_answer_at_the_door_is_for_the_person_it_names() {
    let mut bench = window(NORMAL);
    let mut told = bench.host("live");
    let ask = |bench: &mut Bench<Window>, name: &str| {
        let request = state::JoinRequest {
            peer_id: name.to_lowercase(),
            name: Some(name.to_owned()),
            friend_code: None,
        };
        bench.hosting().on(HostEvent::JoinRequested(request));
        bench.settle();
    };
    ask(&mut bench, "Noor");
    bench.focus("Let in Noor");
    // Priya, who asked first, gives up. Everyone behind moves up.
    let first = bench.hosting().open().expect("open").requests[0]
        .peer_id
        .clone();
    bench.hosting().on(HostEvent::RequestGone(first));
    bench.settle();
    assert_eq!(bench.focused(), "Let in Noor");
    ask(&mut bench, "Sam");
    // A screen reader presses a button without moving the focus there.
    bench.focus("Room options");
    bench.invoke("Let in Noor");
    bench.settle();
    assert!(matches!(
        told.try_recv(),
        Ok(PresenterCommand::ApproveViewer(id)) if id == "noor"
    ));
    assert_eq!(bench.focused(), "Let in Sam");
}
