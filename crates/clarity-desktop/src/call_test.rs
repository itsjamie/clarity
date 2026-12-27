//! The page of a call in the whole app: what somebody sees there and does with
//! the mouse, the keyboard and a screen reader.
use super::*;
use crate::groups::{CallAct, CallModel, OnAir, Share};
use crate::theme::Palette;
use clarity_client::voice::{RemoteMic, RemoteScreen, VoicePeer};
use clarity_identity::TalkKey;
use egui::{CursorIcon, PointerButton, Pos2, ViewportCommand, accesskit::Role};

/// A display of the usual size.
const LARGE: Vec2 = vec2(1920.0, 1080.0);
const DAN: &str = "Screen of Dan Reyes";
const DAN_SHARES: &str = "Dan Reyes, Mic on, Sharing a screen";

/// The page of the call in one of the demo's scenes.
fn call(size: Vec2, scene: &str) -> Bench<Window> {
    let mut bench = window(size);
    bench.scene(&format!("groups.{scene}"));
    bench
}

impl Bench<Window> {
    /// The control of this name on the page. The sidebar has some of them too.
    #[track_caller]
    fn on_page(&self, name: &str) -> &Seen {
        let mut all: Vec<_> = self
            .seen()
            .filter(|seen| seen.control && seen.name == name && Part::Page.holds(seen))
            .collect();
        assert_eq!(all.len(), 1, "{name:?} among {:?}", self.names());
        all.remove(0)
    }

    /// What stands for a person on the page: a tile, or a place in the bar.
    #[track_caller]
    fn tile(&self, person: &str) -> Seen {
        let mut all = self.seen().filter(|seen| Part::Page.holds(seen));
        let tile = all.find(|seen| seen.control && seen.name.starts_with(person));
        tile.expect("somebody in the call").clone()
    }

    /// Uses it from the keyboard, or as a screen reader does.
    #[track_caller]
    fn press_enter_on(&mut self, name: &str) {
        self.focus(name);
        self.key(Key::Enter);
        self.settle();
    }

    fn model(&mut self) -> CallModel {
        self.groups().call().expect("in a call")
    }

    fn says(&mut self, events: Vec<VoiceEvent>) {
        let ctx = self.ctx.clone();
        self.groups().call_says(&ctx, events);
        self.settle();
    }

    /// Everybody does what they do in this scene of the call.
    fn people(&mut self, scene: &str) {
        let ctx = self.ctx.clone();
        self.groups().call_people(&ctx, scene);
        self.settle();
    }

    /// Where a picture is painted.
    fn painted_at(&self, picture: egui::TextureId) -> Vec<Rect> {
        let shows = |shape: &egui::epaint::RectShape| {
            let brush = shape.brush.as_ref();
            brush.is_some_and(|brush| brush.fill_texture_id == picture)
        };
        let boxes = self.boxes().into_iter().filter(shows);
        boxes.map(|shape| shape.rect).collect()
    }
}

/// Between the header and the controls, beside the sidebar.
fn stage(bench: &Bench<Window>, size: Vec2) -> Rect {
    let header = bench.on_page("Members").rect.center().y + 24.0;
    let bar = bench.on_page("Leave call").rect.center().y - 36.0;
    Rect::from_min_max(egui::pos2(304.0, header), egui::pos2(size.x, bar))
}

#[test]
fn a_watched_screen_fills_the_stage_at_every_size() {
    for size in [NORMAL, SMALL, LARGE] {
        for scene in ["call-watching", "call-screen-paused", "call-crowd-watching"] {
            let bench = call(size, scene);
            let stage = stage(&bench, size);
            let mut screens = bench
                .seen()
                .filter(|seen| seen.name.starts_with("Screen of "))
                .map(|seen| seen.rect);
            let first = screens.next().expect("somebody shares something");
            let all = screens.fold(first, Rect::union);
            let (wide, high) = (all.width() - stage.width(), all.height() - stage.height());
            assert!(stage.expand(1.0).contains_rect(all));
            assert!(
                wide > -1.0 || high > -1.0,
                "{scene}: {all:?} of {stage:?} at {size:?}"
            );
        }
    }
}

/// Every way to give a picture the whole display, and to take it back.
const FILL: [(&str, Way); 5] = [
    ("F11", |b| b.key(Key::F11)),
    ("a double click", |b| {
        let middle = b.get(DAN).rect.center();
        b.click_at(middle);
        b.click_at(middle);
    }),
    ("Enter", |b| b.press_enter_on(DAN)),
    ("the button", |b| {
        let full = b.has("Leave full screen");
        b.click(if full {
            "Leave full screen"
        } else {
            "Full screen"
        });
    }),
    ("the menu", |b| {
        let full = b.has("Leave full screen");
        b.press_at(b.get(DAN).rect.center(), PointerButton::Secondary);
        let label = if full {
            "Leave full screen"
        } else {
            "Full screen"
        };
        b.click_at(b.get_as(Role::MenuItem, label).rect.center());
    }),
];

#[test]
fn full_screen_shows_the_picture_and_nothing_else_until_it_is_left() {
    let escape: (&str, Way) = ("Esc", |b| b.key(Key::Escape));
    for (into, fill) in FILL {
        for (out, leave) in FILL.into_iter().chain([escape]) {
            println!("in with {into}, out with {out}");
            let mut bench = call(NORMAL, "call-watching");
            let before = bench.get(DAN).rect;
            bench.asked();
            fill(&mut bench);
            bench.settle();
            assert_eq!(bench.get(DAN).rect, Rect::from_min_size(Pos2::ZERO, NORMAL));
            assert!(bench.asked().contains(&ViewportCommand::Fullscreen(true)));
            for gone in ["Leave call", "Members", "Search", "Settings", DAN_SHARES] {
                assert!(!bench.has(gone), "{gone}");
            }
            // The pointer must not count as a double click with the way in.
            bench.wait(1.0);
            leave(&mut bench);
            bench.settle();
            assert_eq!(bench.get(DAN).rect, before);
            assert!(bench.asked().contains(&ViewportCommand::Fullscreen(false)));
            assert!(bench.state().on_screen(Screen::Groups));
            assert!(bench.has(DAN_SHARES));
        }
    }
}

#[test]
fn in_full_screen_the_controls_and_the_pointer_leave_until_a_key_or_a_movement() {
    let mut bench = call(NORMAL, "call-watching");
    bench.key(Key::F11);
    bench.settle();
    for control in [
        "Volume of Dan Reyes's screen",
        "Picture quality",
        "Unmute",
        "Leave full screen",
        "Stop watching",
    ] {
        assert!(bench.has(control), "{control}");
    }
    // The dark edge behind the controls is the only gradient there.
    let shows = |bench: &Bench<Window>| !bench.gradients().is_empty();
    let returns: [Way; 2] = [|b| b.key(Key::K), |b| b.point_at(egui::pos2(300.0, 300.0))];
    for back in returns {
        bench.point_at(egui::pos2(500.0, 300.0));
        assert!(shows(&bench));
        bench.wait(3.0);
        assert!(!shows(&bench));
        assert_eq!(bench.cursor(), CursorIcon::None);
        back(&mut bench);
        assert!(shows(&bench));
        assert_ne!(bench.cursor(), CursorIcon::None);
    }
}

#[test]
fn going_somewhere_else_ends_full_screen_and_not_the_call() {
    let mut bench = call(NORMAL, "call-watching");
    bench.key(Key::F11);
    bench.settle();
    bench.asked();
    bench.palette("trail");
    bench.assert_writing("Message #trail-maps", NORMAL);
    assert!(bench.asked().contains(&ViewportCommand::Fullscreen(false)));
    assert_eq!(bench.model().watched().count(), 1);
    // Back on the page the picture has its place among the people.
    bench.groups().open_call();
    bench.settle();
    assert!(bench.has(DAN) && bench.has(DAN_SHARES));
}

#[test]
fn a_screen_in_its_own_window_is_still_part_of_the_call() {
    let tile = "Dan Reyes, Mic on, Sharing a screen, In its own window";
    let mut bench = call(NORMAL, "call-own-window");
    assert!(bench.has(tile));
    bench.press_enter_on(tile);
    for control in [
        "Volume for Dan Reyes",
        "Volume of Dan Reyes's screen",
        "Stop watching",
    ] {
        assert!(bench.has(control), "{control}");
    }
    bench.key(Key::Escape);
    bench.settle();
    bench.press_enter_on("Bring back");
    assert!(bench.has(DAN_SHARES));
    assert!(!bench.has("Bring back to the call"), "the window is gone");
    assert_eq!(bench.focused(), DAN);
    let fills = |bench: &Bench<Window>| {
        let (picture, stage) = (bench.get(DAN).rect, stage(bench, NORMAL));
        stage.width() - picture.width() < 1.0 || stage.height() - picture.height() < 1.0
    };
    assert!(fills(&bench));
}

#[test]
fn the_window_of_a_screen_stays_for_a_pause_and_says_so() {
    const PAUSED: &str = "Screen paused";
    let mut bench = call(NORMAL, "call");
    let frames = clarity_client::FrameSink::default();
    let shares = |paused| {
        let screen = RemoteScreen::Watching {
            startup: Default::default(),
            sid: "screen".into(),
            quality: Default::default(),
            stats: None,
            paused,
            audio: None,
            frames: frames.clone(),
            volume: 100,
        };
        let dan = VoicePeer {
            sid: "Dan".into(),
            code: Person::Dan.code(),
            microphone: RemoteMic::Open,
            screen,
        };
        vec![VoiceEvent::Roster(vec![dan])]
    };
    bench.says(shares(false));
    bench.groups().call_act(CallAct::PopOut("Dan".into()));
    for paused in [true, false] {
        bench.says(shares(paused));
        assert!(bench.has("Bring back to the call"), "paused: {paused}");
        assert_eq!(bench.has(PAUSED), paused, "in the window");
    }
    bench.people("");
    assert!(!bench.has("Bring back to the call"), "that share has ended");
}

#[test]
fn the_focus_goes_where_a_screen_goes() {
    let mut bench = call(NORMAL, "call");
    bench.press_enter_on("Watch");
    let sent = bench.groups().call_sent();
    assert!(matches!(
        sent[..],
        [VoiceCommand::Watch { enable: true, .. }]
    ));
    assert_eq!(bench.focused(), "Watch", "it takes a moment");
    bench.people("watching");
    assert_eq!(bench.focused(), DAN);
    bench.press_enter_on("Stop watching");
    let sent = bench.groups().call_sent();
    assert!(matches!(
        sent[..],
        [VoiceCommand::Watch { enable: false, .. }]
    ));
    bench.people("");
    assert_eq!(bench.focused(), DAN_SHARES);
}

#[test]
fn a_screen_that_arrives_late_leaves_the_focus_with_what_was_chosen_since() {
    let mut bench = call(NORMAL, "call");
    bench.press_enter_on("Watch");
    bench.focus("Audio settings");
    bench.settle();
    bench.people("watching");
    assert_eq!(bench.focused(), "Audio settings");
    // Or much later.
    let mut bench = call(NORMAL, "call");
    bench.press_enter_on("Watch");
    bench.wait(5.0);
    bench.people("watching");
    assert_ne!(bench.focused(), DAN);
}

#[test]
fn every_button_below_the_stage_has_a_picture_of_its_own() {
    for scene in ["call", "call-talking", "call-deafened", "call-sharing"] {
        let bench = call(NORMAL, scene);
        let line = bench.on_page("Leave call").rect;
        let buttons: Vec<_> = bench
            .seen()
            .filter(|seen| seen.control && seen.rect.size() == line.size())
            .filter(|seen| seen.rect.top() == line.top())
            .collect();
        assert_eq!(buttons.len(), 5, "{scene}");
        let icons: std::collections::HashSet<_> = buttons
            .iter()
            .map(|button| {
                let mut inside = bench.boxes().into_iter();
                let icon = inside.find_map(|shape| {
                    let brush = shape.brush.as_ref()?;
                    let place = button.rect.contains_rect(shape.rect);
                    place.then_some(brush.fill_texture_id)
                });
                icon.expect("an icon")
            })
            .collect();
        assert_eq!(icons.len(), 5, "two look the same in {scene}");
    }
}

/// What stands beside the call, if anything does.
fn panel(bench: &Bench<Window>, size: Vec2) -> Option<Rect> {
    let fill = Palette::clarity().panel;
    let mut boxes = bench.boxes().into_iter().filter(|it| it.fill == fill);
    let panel = boxes.find(|it| it.rect.right() == size.x && it.rect.left() > 304.0);
    panel.map(|panel| panel.rect)
}

#[test]
fn the_panel_beside_a_call_starts_at_the_line_of_the_header() {
    for (size, scene) in [
        (NORMAL, "call"),
        (NORMAL, "call-members"),
        (SMALL, "call.call-chat"),
        (LARGE, "call"),
    ] {
        let bench = call(size, scene);
        let header = bench.on_page("Members").rect.center().y + 24.0;
        let panel = panel(&bench, size).expect("a panel");
        assert!((panel.top() - header).abs() < 1.0, "{scene} at {size:?}");
        assert_eq!(panel.bottom(), size.y);
        assert!(bench.on_page("Leave call").rect.right() < panel.left());
    }
}

#[test]
fn what_you_share_is_in_front_of_you_wherever_there_is_room() {
    for (size, scene, least) in [
        (LARGE, "call-sharing", 380.0),
        (NORMAL, "call-sharing", 250.0),
        (SMALL, "call-sharing", 200.0),
        (NORMAL, "call-crowd.call-sharing", 250.0),
        // Beside or below somebody else's screen, instead of your face.
        (NORMAL, "call-watching.call-sharing", 48.0),
        (SMALL, "call-watching.call-sharing", 48.0),
        (LARGE, "call-watching.call-sharing", 60.0),
    ] {
        let mut bench = call(size, scene);
        let model = bench.model();
        assert_eq!((model.share, model.on_air), (Share::Live, OnAir::Live));
        let preview = model.preview.expect("what the others see");
        let shown = bench.painted_at(preview.id());
        assert_eq!(shown.len(), 1, "{scene} at {size:?}");
        assert!(shown[0].width() >= least, "{scene} at {size:?}: {shown:?}");
        assert!((shown[0].aspect_ratio() - 16.0 / 9.0).abs() < 0.05);
        assert!(bench.has("Stop sharing") || bench.on_page("Stop sharing").enabled);
        assert!(bench.has("Sharing your screen"), "at the top of the window");
    }
}

#[test]
fn the_screen_audience_reports_watchers_instead_of_everybody_in_the_call() {
    for size in [SMALL, NORMAL] {
        let mut bench = call(size, "call-watching.call-sharing");
        let model = bench.model();
        assert!(model.people.len() > 1);
        assert_eq!(model.audience, None);
        bench.press_enter_on("Viewers");
        assert!(bench.has("Viewer list unavailable on this server."));
        bench.key(Key::Escape);
        let update = |viewers| {
            VoiceEvent::Audience(clarity_client::voice::ScreenAudience {
                video: "my-video".into(),
                viewers,
            })
        };
        bench.says(vec![update(vec![])]);
        assert!(bench.has("0 watching"));
        let dan = model.watched().next().expect("watching Dan").0;
        bench.says(vec![update(vec![dan.id.clone()])]);
        let watchers = bench.on_page("1 watching");
        assert_eq!(
            watchers.description.as_deref(),
            Some("Watching your screen · Dan Reyes")
        );
        assert!(!watchers.rect.intersects(bench.on_page("Members").rect));
        bench.press_enter_on("1 watching");
        assert!(bench.has("Watching your screen"));
        bench.key(Key::Escape);
        bench.says(vec![VoiceEvent::Recovering]);
        assert!(bench.model().audience.is_none());
        assert!(!bench.has("1 watching"));
    }
}

#[test]
fn your_own_screen_can_be_changed_from_its_tile_while_you_watch_another() {
    let mut bench = call(NORMAL, "call-watching.call-sharing");
    let me = bench.state().own_display_name();
    let tile = bench.tile(&format!("{me}, "));
    let sharing = "You're sharing Display 1, with sound from Music.";
    assert_eq!(tile.description.as_deref(), Some(sharing));
    bench.press_enter_on(&tile.name);
    assert!(bench.has("You're sharing Display 1,") && bench.has("with sound from Music."));
    bench.click("Pause");
    let sent = bench.groups().call_sent();
    assert!(matches!(sent[..], [VoiceCommand::PauseShare(true)]));
    bench.click("Change source");
    bench.settle();
    assert!(bench.has("Share something else"), "the picker is open");
    let sound = bench.get_as(Role::ComboBox, "Sound");
    assert_eq!(sound.value.as_deref(), Some("Music"), "still wanted");
    assert_eq!(bench.model().share, Share::Live, "nothing has changed");
}

#[test]
fn whoever_was_talking_is_told_that_they_came_back_muted() {
    const LOST: &str = "Nobody can hear you until the connection is back.";
    const BACK: &str = "You're back, and muted.";
    let back = || {
        let mut bench = call(NORMAL, "call-talking");
        bench.says(vec![VoiceEvent::Recovering]);
        assert!(bench.has(LOST) && bench.has("Reconnecting…"));
        bench.says(vec![VoiceEvent::Connected]);
        bench.people("");
        assert!(bench.has(BACK) && !bench.has(LOST));
        bench.groups().call_sent();
        bench
    };
    let mut bench = back();
    bench.click_in(Part::Page, "Unmute");
    let sent = bench.groups().call_sent();
    assert!(matches!(sent[..], [VoiceCommand::Unmute]));
    assert!(!bench.has(BACK));
    let mut bench = back();
    bench.click("Dismiss");
    bench.settle();
    assert!(!bench.has(BACK));
    assert!(bench.groups().call_sent().is_empty(), "still muted");
    let mut bench = back();
    bench.click_in(Part::Page, "Deafen");
    assert!(!bench.has(BACK));
    // Somebody who was muted knows that.
    let mut bench = call(NORMAL, "call");
    bench.says(vec![VoiceEvent::Recovering]);
    assert!(!bench.has(LOST) && bench.has("Reconnecting…"));
    bench.says(vec![VoiceEvent::Connected]);
    assert!(!bench.has(BACK));
}

/// What the sidebar says about the call, on any page.
#[track_caller]
fn assert_panel(bench: &Bench<Window>, words: &str) {
    let place = bench.first_in(Part::Sidebar, words).description.as_deref();
    assert_eq!(place, Some("Lounge, Weekend crew"), "{words}");
}

#[test]
fn the_sidebar_says_on_every_page_that_nobody_hears_you() {
    let mut bench = call(NORMAL, "call-talking");
    bench.palette("trail");
    assert_panel(&bench, "Connected");
    bench.says(vec![VoiceEvent::Recovering]);
    assert_panel(&bench, "Reconnecting…");
    bench.says(vec![VoiceEvent::Connected]);
    assert_panel(&bench, "You're back, and muted");
    bench.click_in(Part::Sidebar, "Unmute");
    assert_panel(&bench, "Connected");
    bench.says(vec![VoiceEvent::InputFailed]);
    assert_panel(&bench, "Microphone not working");
}

/// Sharing can start from the sidebar on any page, and fail there.
#[test]
fn the_sidebar_says_on_every_page_that_sharing_went_another_way() {
    use clarity_client::voice::{ShareNotice, ShareStatus};
    for (scene, words) in [
        ("call-share-failed", "Sharing failed"),
        ("call-share-gone", "Sharing ended"),
        ("call-share-lost", "Sharing ended"),
        ("call-share-kept", "Sharing didn't change"),
    ] {
        let mut bench = call(NORMAL, scene);
        bench.palette("trail");
        assert!(!bench.has("Dismiss"), "another page");
        assert_panel(&bench, words);
        bench.click_in(Part::Sidebar, words);
        bench.settle();
        bench.click("Dismiss");
        bench.settle();
        // It was read.
        assert_panel(&bench, "Connected");
    }
    // That nobody hears you is more urgent.
    let mut bench = call(NORMAL, "call-talking");
    bench.says(vec![VoiceEvent::Sharing(ShareStatus::Failed)]);
    bench.says(vec![VoiceEvent::Recovering, VoiceEvent::Connected]);
    assert_panel(&bench, "You're back, and muted");
    bench.click_in(Part::Sidebar, "Unmute");
    assert_panel(&bench, "Sharing failed");
    // A notice about nothing changes nothing.
    let mut bench = call(NORMAL, "call");
    bench.says(vec![VoiceEvent::ShareNotice(ShareNotice::SourceGone)]);
    assert_panel(&bench, "Connected");
}

#[test]
fn whoever_is_deafened_reads_what_to_do_before_they_can_talk() {
    let mut bench = call(NORMAL, "call-deafened");
    assert!(!bench.on_page("Undeafen to talk").enabled);
    bench.click_in(Part::Page, "Audio settings");
    bench.click("Push to talk");
    bench.key(Key::Escape);
    bench.settle();
    assert!(!bench.on_page("Undeafen to talk").enabled);
    assert!(!bench.has("Hold F8 to talk"), "the key does nothing now");
    bench.click_in(Part::Page, "Undeafen");
    bench.says(vec![VoiceEvent::Listening]);
    bench.on_page("Hold F8 to talk");
}

#[test]
fn a_share_that_did_not_work_or_ended_says_so_until_it_is_read() {
    for (scene, words, button, picker) in [
        (
            "call-share-failed",
            "Your screen couldn't be shared. Try again or pick another.",
            "Share screen",
            "Share your screen",
        ),
        (
            "call-share-gone",
            "What you shared was closed, so sharing ended.",
            "Share screen",
            "Share your screen",
        ),
        (
            "call-share-lost",
            "The connection was lost, so sharing ended.",
            "Share screen",
            "Share your screen",
        ),
        (
            "call-share-kept",
            "That couldn't be shared, so nothing changed. Pick something else.",
            "Change source",
            "Share something else",
        ),
    ] {
        for size in [NORMAL, SMALL] {
            let mut bench = call(size, scene);
            let on_air = bench.model().on_air;
            assert!(bench.has(words));
            bench.click("Dismiss");
            bench.settle();
            assert!(!bench.has(words));
            assert_eq!(bench.model().on_air, on_air);
            let mut bench = call(size, scene);
            bench.click_in(Part::Page, button);
            assert!(bench.has(picker), "{scene} offers another one");
        }
    }
}

#[test]
fn whoever_shared_when_the_connection_was_lost_is_told_that_it_ended() {
    const ENDED: &str = "The connection was lost, so sharing ended.";
    let mut bench = call(NORMAL, "call-sharing");
    bench.says(vec![VoiceEvent::Recovering]);
    assert!(bench.has(ENDED), "right away");
    assert!(!bench.has("Dismiss"), "it waits for the connection");
    assert_eq!(bench.model().on_air, OnAir::No);
    // Another attempt that fails changes nothing about it.
    bench.says(vec![VoiceEvent::Recovering]);
    bench.says(vec![VoiceEvent::Connected]);
    assert!(bench.has(ENDED));
    bench.click("Dismiss");
    bench.settle();
    assert!(!bench.has(ENDED));
    // Whoever shared nothing has nothing to read.
    let mut bench = call(NORMAL, "call");
    bench.says(vec![VoiceEvent::Recovering, VoiceEvent::Connected]);
    assert!(!bench.has(ENDED));
}

#[test]
fn a_tile_opens_the_card_with_the_volume_in_every_usual_way() {
    const MARA: &str = "Mara Kovács, ";
    let ways: [(&str, Way); 4] = [
        ("a click", |b| b.click_at(b.tile(MARA).rect.center())),
        ("a right click", |b| {
            b.press_at(b.tile(MARA).rect.center(), PointerButton::Secondary);
        }),
        ("Enter", |b| b.press_enter_on(&b.tile(MARA).name)),
        ("Shift+F10", |b| {
            b.focus(&b.tile(MARA).name);
            b.keys(Modifiers::SHIFT, Key::F10);
        }),
    ];
    for scene in ["call", "call-watching", "call-crowd-watching"] {
        for size in [NORMAL, LARGE] {
            for (how, open) in ways {
                let mut bench = call(size, scene);
                let name = bench.tile(MARA).name;
                open(&mut bench);
                bench.settle();
                let volume = bench.has("Volume for Mara Kovács");
                assert!(volume, "{how} in {scene} at {size:?}");
                bench.key(Key::Escape);
                bench.settle();
                assert!(!bench.has("Volume for Mara Kovács"));
                assert_eq!(bench.focused(), name, "after {how}");
            }
        }
    }
}

#[test]
fn the_card_of_a_person_leaves_the_controls_of_the_call_in_sight() {
    for scene in ["call-pair", "call-quiet", "call-crowd"] {
        for size in [NORMAL, LARGE] {
            let mut bench = call(size, scene);
            let mara = bench.tile("Mara Kovács, ");
            bench.click_at(mara.rect.center());
            bench.settle();
            assert!(bench.has("Volume for Mara Kovács"));
            let raised = |shape: &egui::epaint::RectShape| {
                shape.fill == Palette::clarity().raised && shape.rect.width() > 320.0
            };
            // What is in front comes last.
            let card = bench.boxes().into_iter().rfind(raised);
            let card = card.expect("the card").rect;
            assert!(card.top() > mara.rect.center().y, "below the name");
            let controls = bench.on_page("Leave call").rect;
            assert!(card.bottom() < controls.top(), "{scene} at {size:?}");
        }
    }
}

#[test]
fn the_voice_slider_and_channel_reach_the_profile_even_when_the_person_is_muted() {
    let mut bench = call(NORMAL, "call");
    bench.press_enter_on("Mara Kovács, Speaking");
    bench.focus("Volume for Mara Kovács");
    bench.key(Key::ArrowLeft);
    bench.settle();
    assert_eq!(
        bench.get("Volume for Mara Kovács").value.as_deref(),
        Some("95%")
    );
    bench.click("Mute for me");
    bench.settle();
    let store = &bench.state().store;
    let listener = store.identity.as_ref().unwrap().friend_code();
    let saved = Store::open_in(store.dir()).unwrap().settings;
    let prefs = &saved.group_preferences[&listener];
    assert_eq!(prefs.volumes[&Person::Mara.code()], 95);
    assert_eq!(
        prefs.channels[&saved.signaling_server]["crew"],
        clarity_identity::ChannelChoice::Voice("lounge".into())
    );
}

#[test]
fn the_card_of_a_person_mutes_them_for_you_alone() {
    let mut bench = call(NORMAL, "call");
    bench.press_enter_on("Mara Kovács, Speaking");
    bench.click("Mute for me");
    let sent = bench.groups().call_sent();
    assert!(matches!(
        sent[..],
        [VoiceCommand::Volume { level: 0.0, .. }]
    ));
    bench.settle();
    assert!(bench.has("Mara Kovács, Mic on, Muted for you"));
    bench.click("Unmute for me");
    let sent = bench.groups().call_sent();
    assert!(matches!(
        sent[..],
        [VoiceCommand::Volume { level: 1.0, .. }]
    ));
}

#[test]
fn push_to_talk_can_be_switched_on_while_talking_and_says_what_to_hold() {
    for size in [NORMAL, SMALL] {
        let mut bench = call(size, "call-talking");
        bench.click_in(Part::Page, "Audio settings");
        bench.click("Push to talk");
        bench.settle();
        let sent = bench.groups().call_sent();
        assert!(matches!(
            sent[..],
            [VoiceCommand::Unmute, VoiceCommand::Mute]
        ));
        bench.says(vec![VoiceEvent::Muted]);
        bench.key(Key::Escape);
        bench.settle();
        // On the button, and in words where everybody sees them.
        let button = bench.on_page("Hold F8 to talk").clone();
        assert!(!button.enabled, "a click opens nothing");
        let words = bench.text("Hold F8 to talk");
        assert!(Rect::from_min_size(Pos2::ZERO, size).contains_rect(words));
        assert!(!words.intersects(button.rect));
    }
}

#[test]
fn audio_settings_offer_the_microphone_and_the_speakers_and_lead_to_the_rest() {
    let mut bench = call(NORMAL, "call");
    bench.click_in(Part::Page, "Audio settings");
    for device in ["Microphone", "Speakers"] {
        let value = bench.on_page(device).value.as_deref();
        assert_eq!(value, Some("System default"));
    }
    bench.click("All audio settings");
    bench.settle();
    assert!(bench.state().on_screen(Screen::Settings));
    assert_eq!(bench.state().settings.section, SettingsSection::VoiceAudio);
    assert!(bench.groups().call().is_some());
}

/// What the profile holds after a restart.
fn saved(bench: &mut Bench<Window>) -> clarity_identity::Audio {
    let folder = bench.state().store.dir().to_owned();
    let store = clarity_identity::Store::open_in(folder).expect("a profile");
    store.settings.audio
}

#[test]
fn a_device_chosen_during_a_call_is_used_at_once_and_after_a_restart() {
    let mut bench = call(NORMAL, "call");
    let before = bench.groups().call_devices();
    assert!(before.speakers.is_none());
    bench.click_in(Part::Page, "Audio settings");
    bench.click_in(Part::Page, "Speakers");
    bench.click("Headset");
    bench.settle();
    let now = bench.groups().call_devices();
    assert_eq!(now.speakers.as_ref().map(|d| &*d.name), Some("Headset"));
    assert_eq!(now.microphone, before.microphone);
    assert_eq!(saved(&mut bench), now);
}

#[test]
fn push_to_talk_stays_for_the_next_call_and_after_a_restart() {
    let mut bench = call(NORMAL, "call");
    bench.click_in(Part::Page, "Audio settings");
    bench.click("Push to talk");
    bench.key(Key::Escape);
    bench.settle();
    assert_eq!(saved(&mut bench).push_to_talk, TalkKey::InApp);
    bench.click_in(Part::Page, "Leave call");
    bench.settle();
    assert!(bench.groups().call().is_none());
    bench.scene("groups.call");
    bench.on_page("Hold F8 to talk");
    // The settings show the same choice, and the call follows them.
    bench.state().open_settings(SettingsSection::VoiceAudio);
    bench.settle();
    bench.click("Push to talk");
    bench.settle();
    assert_eq!(saved(&mut bench).push_to_talk, TalkKey::Off);
    assert!(bench.has("Unmute") && !bench.has("Hold F8 to talk"));
}

#[test]
fn a_shortcut_the_system_refuses_says_so_where_the_user_talks() {
    const REFUSED: &str = "Hold F8 in Clarity Share to talk";
    for size in [NORMAL, SMALL] {
        let mut bench = call(size, "push-to-talk-refused.call");
        assert!(!bench.on_page(REFUSED).enabled, "a click opens nothing");
        let words = bench.text(REFUSED);
        assert!(Rect::from_min_size(Pos2::ZERO, size).contains_rect(words));
        bench.hold(Key::F8);
        let sent = bench.groups().call_sent();
        assert!(matches!(sent[..], [VoiceCommand::Hold(_)]));
    }
}

#[test]
fn a_call_follows_the_settings_page_while_it_goes_on() {
    let mut bench = call(NORMAL, "call");
    assert!(bench.groups().call_devices().noise_suppression);
    bench.state().open_settings(SettingsSection::VoiceAudio);
    bench.settle();
    bench.click("Noise suppression");
    bench.settle();
    let now = bench.groups().call_devices();
    assert!(!now.noise_suppression && now.echo_cancellation);
    assert_eq!(saved(&mut bench), now);
}

#[test]
fn a_call_without_speakers_goes_on_and_says_so_until_they_play_again() {
    let mut bench = call(NORMAL, "call-talking");
    assert!(!bench.has(NO_SOUND));
    bench.says(vec![VoiceEvent::SpeakersGone]);
    assert!(bench.has(NO_SOUND));
    assert_panel(&bench, "No sound");
    bench.on_page("Mute");
    // Whoever is somewhere else still learns it from the sidebar.
    bench.click_in(Part::Sidebar, "general");
    assert!(!bench.has(NO_SOUND));
    assert_panel(&bench, "No sound");
    bench.click_in(Part::Sidebar, "No sound");
    bench.settle();
    assert!(bench.has(NO_SOUND));
    bench.says(vec![VoiceEvent::SpeakersBack]);
    assert!(!bench.has(NO_SOUND));
    assert_panel(&bench, "Connected");
}

const NO_SOUND: &str = "Your speakers aren't working, so you can't hear anyone.";
const NO_MIC: &str = "Your microphone isn't working. You can still listen.";

/// The headset was both, and its battery is empty.
#[test]
fn a_call_that_lost_both_devices_does_not_contradict_itself() {
    let mut bench = call(NORMAL, "call-talking");
    bench.says(vec![VoiceEvent::InputFailed]);
    assert!(bench.has(NO_MIC));
    bench.says(vec![VoiceEvent::SpeakersGone]);
    assert!(bench.has(NO_SOUND) && bench.has("Your microphone isn't working."));
    assert!(!bench.has(NO_MIC));
    // Read, but still true.
    bench.click_in(Part::Page, "Dismiss");
    assert!(!bench.has(NO_SOUND) && !bench.has(NO_MIC));
    bench.click_in(Part::Page, "Dismiss");
    assert!(!bench.has("Your microphone isn't working."));
    assert_panel(&bench, "No sound");
    bench.says(vec![VoiceEvent::SpeakersBack]);
    assert_panel(&bench, "Connected");
}

#[test]
fn a_microphone_that_failed_can_be_put_right_with_push_to_talk_too() {
    let failed = |push_to_talk: bool| {
        let mut bench = call(NORMAL, "call");
        if push_to_talk {
            bench.state().store.settings.audio.push_to_talk = TalkKey::InApp;
            bench.settle();
            bench.hold(Key::F8);
            let sent = bench.groups().call_sent();
            assert!(matches!(sent[..], [VoiceCommand::Hold(_)]));
        } else {
            bench.click_in(Part::Page, "Unmute");
        }
        bench.says(vec![VoiceEvent::InputFailed]);
        assert!(bench.has(NO_MIC));
        bench
    };
    let mut bench = failed(false);
    bench.groups().call_sent();
    bench.click_in(Part::Page, "Try again");
    assert!(matches!(
        bench.groups().call_sent()[..],
        [VoiceCommand::Unmute]
    ));
    let mut bench = failed(true);
    assert!(!bench.has("Try again"), "that is what the key is for");
    bench.click_in(Part::Page, "Choose microphone");
    assert!(bench.state().on_screen(Screen::Settings));
    let mut bench = failed(true);
    bench.click("Dismiss");
    bench.settle();
    assert!(!bench.has(NO_MIC));
}

#[test]
fn the_page_forgets_the_microphone_that_failed_when_another_is_chosen() {
    let mut bench = call(NORMAL, "call-failed");
    assert!(bench.has(NO_MIC));
    bench.groups().call_sent();
    bench.click_in(Part::Page, "Audio settings");
    bench.click_in(Part::Page, "Microphone");
    bench.click("Headset");
    bench.key(Key::Escape);
    bench.settle();
    assert!(!bench.has(NO_MIC), "nobody has tried this one");
    bench.on_page("Unmute");
    assert!(
        bench.groups().call_sent().is_empty(),
        "and nothing opens it"
    );
}

/// Nothing else of the call is in sight there.
#[test]
fn a_picture_that_hides_the_call_still_says_when_a_device_is_lost() {
    for size in [NORMAL, SMALL, LARGE] {
        let mut bench = call(size, "call-full");
        assert!(!bench.has(NO_SOUND) && bench.has("Leave full screen"));
        bench.says(vec![VoiceEvent::SpeakersGone]);
        let words = bench.text(NO_SOUND);
        assert!(Rect::from_min_size(Pos2::ZERO, size).contains_rect(words));
        assert!(words.bottom() < bench.get("Leave full screen").rect.top());
        bench.click("Dismiss");
        bench.settle();
        assert!(!bench.has(NO_SOUND) && bench.has("Leave full screen"));
    }
    let mut bench = call(NORMAL, "call-talking.call-full");
    bench.says(vec![VoiceEvent::InputFailed]);
    assert!(bench.has(NO_MIC));
    bench.says(vec![VoiceEvent::SpeakersGone]);
    bench.click("Choose speakers");
    bench.settle();
    assert!(!bench.has("Leave full screen"));
    assert!(bench.state().on_screen(Screen::Settings));
    assert_eq!(bench.state().settings.section, SettingsSection::VoiceAudio);
    assert!(bench.groups().call().is_some(), "the call goes on");
}

/// The window of a screen can be all that somebody has open.
#[test]
fn a_screen_in_its_own_window_says_when_a_device_is_lost() {
    let mut bench = call(NORMAL, "call-talking.call-own-window");
    bench.palette("trail");
    bench.says(vec![VoiceEvent::InputFailed, VoiceEvent::SpeakersGone]);
    assert!(bench.has(NO_SOUND) && bench.has("Your microphone isn't working."));
    bench.groups().call_sent();
    bench.click("Try again");
    assert!(matches!(
        bench.groups().call_sent()[..],
        [VoiceCommand::Unmute]
    ));
    bench.click("Choose speakers");
    bench.settle();
    assert!(bench.state().on_screen(Screen::Settings));
}

#[test]
fn others_can_be_chosen_when_the_speakers_are_gone() {
    let mut bench = call(NORMAL, "call-no-speakers");
    bench.click_in(Part::Page, "Choose speakers");
    assert!(bench.state().on_screen(Screen::Settings));
    assert_eq!(bench.state().settings.section, SettingsSection::VoiceAudio);
    assert!(bench.groups().call().is_some(), "the call goes on");
}

/// Goes once through everything that Tab reaches on the page.
fn stops(bench: &mut Bench<Window>) -> Vec<(String, Rect)> {
    let mut stops: Vec<(String, Rect)> = vec![];
    for _ in 0..80 {
        bench.key(Key::Tab);
        let Some(here) = bench.seen().find(|seen| seen.focused) else {
            continue;
        };
        let here = (here.name.clone(), here.rect);
        if stops.first() == Some(&here) {
            break;
        }
        stops.push(here);
    }
    stops.retain(|(_, rect)| rect.center().x >= 304.0);
    stops
}

#[test]
fn tab_goes_from_left_to_right_through_every_line_of_a_call() {
    for (size, scene) in [
        (NORMAL, "call"),
        (NORMAL, "call-sharing"),
        (NORMAL, "call-watching"),
        (NORMAL, "call-watching.call-sharing"),
        (NORMAL, "call-own-window"),
        (NORMAL, "call-returned"),
        (NORMAL, "call-share-gone"),
        (NORMAL, "call-no-speakers"),
        (NORMAL, "call-picker"),
        (NORMAL, "call-full"),
        (LARGE, "call-crowd-watching"),
        (SMALL, "call-watching"),
        (SMALL, "call-watching.call-chat"),
    ] {
        let mut bench = call(size, scene);
        let stops = stops(&mut bench);
        assert!(stops.len() >= 5, "{scene}: {stops:?}");
        for pair in stops.windows(2) {
            let [(before, one), (after, other)] = pair else {
                unreachable!()
            };
            let line = (one.center().y - other.center().y).abs() < 6.0;
            let apart = !one.intersects(*other);
            if line && apart {
                assert!(
                    one.left() < other.left(),
                    "{after} comes after {before} in {scene}"
                );
            }
        }
    }
}

#[test]
fn nothing_on_the_page_of_a_call_covers_anything_else() {
    // Something lies over the page there on purpose, or it is another page.
    let others = ["call-picker", "call-own-window", "call-full", "call-away"];
    let scenes = SCENES.iter().copied().filter(|scene| {
        scene.starts_with("call") && !others.iter().any(|other| scene.starts_with(other))
    });
    for scene in scenes {
        for size in [NORMAL, SMALL, LARGE] {
            let bench = call(size, scene);
            let end = panel(&bench, size).map_or(size.x, |panel| panel.left());
            let page = Rect::from_x_y_ranges(304.0..=end, 0.0..=size.y);
            let mut all = bench.seen().filter(|seen| Part::Page.holds(seen));
            let bar = all.find(|seen| seen.name == "Leave call");
            let bar = bar.map_or(size.y, |leave| leave.rect.top());
            // The tiles of many people scroll, and some are out of sight.
            let hidden = |seen: &Seen| seen.name.contains(", ") && seen.rect.bottom() > bar;
            let controls: Vec<_> = bench
                .seen()
                .filter(|seen| seen.control && page.intersects(seen.rect.shrink(1.0)))
                .filter(|seen| !hidden(seen))
                .collect();
            for (i, one) in controls.iter().enumerate() {
                let whole = page.expand(1.0).contains_rect(one.rect) || one.rect.right() > end;
                assert!(whole, "{} is cut off in {scene} at {size:?}", one.name);
                for other in &controls[..i] {
                    let (a, b) = (one.rect, other.rect);
                    let inside = a.contains_rect(b.shrink(1.0)) || b.contains_rect(a.shrink(1.0));
                    assert!(
                        inside || !a.shrink(1.0).intersects(b),
                        "{} and {} in {scene} at {size:?}",
                        one.name,
                        other.name
                    );
                }
            }
        }
    }
}
