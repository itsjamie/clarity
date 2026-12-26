//! Made-up rooms for screenshots and tests. No server and no capture behind them.

use std::sync::LazyLock;
use std::time::{Duration, Instant};

use clarity_client::signaling::SignalingState;
use clarity_client::viewer::{EndReason, ViewerPhase};
use clarity_client::{ConnectionState, FrameSink, OutgoingAudio, VideoFrame};
use clarity_protocol::SharingState;
use eframe::egui;

use crate::demo_pictures::{self, frame};
use crate::host::{HostEnd, HostEvent, PresenterView, Problem};
use crate::left_room::LeftRoom;
use crate::state::{
    AppState, ChatMessage, ChatOrigin, JoinRequest, RoomCountdown, Screen, Session, ViewerCard,
    push_chat_message,
};
use crate::ui::Motion;
use crate::viewer::ViewerLink;
use crate::watch::{ViewerView, WatchEnd, WatchEvent};

/// A room of yours that you left a moment ago.
pub fn left_room() -> LeftRoom {
    LeftRoom {
        // Nothing here may reach a server.
        server: String::new(),
        room_id: "YCIUG6X8".to_owned(),
        viewer_url: "https://clarity.example/r/YCIUG6X8#secret".to_owned(),
        presenter_secret: secrecy::SecretString::from("demo".to_owned()),
        access_policy: clarity_protocol::RoomAccessPolicy::Public,
        audio_scope: crate::presenter::AudioScope::Off,
        silenced: false,
        profile: clarity_identity::CaptureProfile::Text,
        closes_at: Instant::now() + Duration::from_secs(48),
    }
}

const LONG: &str = "Maximiliana Featherstonehaugh-Cholmondeley of Lower Slaughter";
/// Of people that this app does not know.
const CODES: [&str; 2] = ["clr-Q7F2-XKLM", "clr-4TBR-7HWC"];

/// Displays and windows that do not exist.
#[cfg(windows)]
pub fn source_picker() -> crate::source_picker::SourcePicker {
    let list = crate::share_picker::List::made_up(demo_pictures::sources());
    let policy = clarity_protocol::RoomAccessPolicy::ApprovalRequired;
    crate::source_picker::SourcePicker::made_up(list, policy)
}

/// A hosted room, in the state that `scene` names: `creating`, `unanswered` (going back without the
/// server), `idle`, `picking`, `starting`, `live`, `first` (no picture yet), `alone`, `paused`,
/// `reconnecting`, `problem` (the capture stopped), `kept` (another source failed), `unheard` (the
/// source has no sound), `requests`, `crowd` (the room is full), `long`, `closing`, `ended`,
/// `expired`, `unconfirmed`, `gone` or `failed`.
pub fn presenter_view(scene: &str) -> PresenterView {
    let mut view = PresenterView::creating(6_000);
    if scene == "unanswered" {
        view.on(HostEvent::Reconnecting(Some(Instant::now())));
    }
    if matches!(scene, "creating" | "unanswered") {
        return view;
    }
    if scene == "failed" {
        view.on(HostEvent::Ended(HostEnd::CreateFailed(
            "The server didn't answer. Check your internet connection.".to_owned(),
        )));
        return view;
    }
    view.on(HostEvent::Opened {
        room_id: "YCIUG6X8".to_owned(),
        viewer_url: "https://clarity.example/r/YCIUG6X8#secret".to_owned(),
        presenter_secret: secrecy::SecretString::from("demo".to_owned()),
        starts: false,
    });
    view.countdown = Some(countdown());
    view.grace = Some(Duration::from_secs(60));
    if scene == "alone" {
        view.on(HostEvent::Sharing(SharingState::Live));
        return view;
    }
    view.messages = messages("Jamie");
    match scene {
        "idle" => return view,
        "picking" => {
            view.on(HostEvent::Share);
            return view;
        }
        "starting" => {
            view.on(HostEvent::Share);
            let ticket = view.picking_ticket().expect("a pick");
            view.on(HostEvent::Picked {
                ticket,
                result: Ok(()),
            });
            return view;
        }
        _ => {}
    }
    view.viewers
        .insert("v1".to_owned(), viewer("June Tan", 2_100, 6_000, "AV1"));
    let slow = ViewerCard {
        round_trip_ms: Some(96.0),
        packets_lost: Some(1_400),
        ..viewer("Ade Okafor", 1_450, 2_500, "VP8")
    };
    view.viewers.insert("v2".to_owned(), slow);
    // A minute of samples, so that the graph has a shape.
    let now = Instant::now();
    for i in 0..60u32 {
        if let Some(at) = now.checked_sub(Duration::from_secs((60 - i).into())) {
            let wave = ((i as f32 / 6.0).sin() * 800.0) as i32;
            view.bitrate_history
                .record_at(at, (3_400 + wave).max(0) as u32);
        }
    }
    view.on(HostEvent::Sharing(SharingState::Live));
    view.sound.measured(OutgoingAudio::Applications {
        sources: vec!["Player".to_owned(), "Browser".to_owned()],
        missing: 0,
        dbfs: -23,
    });
    let request = |peer_id: &str, name: &str, code: Option<&str>| {
        HostEvent::JoinRequested(JoinRequest {
            peer_id: peer_id.to_owned(),
            name: Some(name.to_owned()),
            friend_code: code.map(str::to_owned),
        })
    };
    match scene {
        "live" | "closing" => {
            view.on(request("p1", "Priya", None));
        }
        // The server knows who somebody is only where they prove it.
        "requests" => {
            let people = [
                ("Priya", None),
                ("Tom", Some(CODES[0])),
                ("Noor", None),
                ("Ivan", None),
                ("Lena", None),
            ];
            for (index, (name, code)) in people.into_iter().enumerate() {
                view.on(request(&format!("p{index}"), name, code));
            }
        }
        "long" => {
            view.viewers
                .insert("v3".to_owned(), viewer(LONG, 2_000, 6_000, "VP9"));
            view.on(request("p1", LONG, Some(CODES[1])));
            view.on(request("p2", "Priya", None));
        }
        "crowd" => {
            let names = [
                "Bea", "Chidi", "Elif", "Farid", "Greta", "Hugo", "Iris", "Kofi",
            ];
            for name in names {
                let card = viewer(name, 1_800, 6_000, "VP9");
                view.viewers.insert(name.to_owned(), card);
            }
            let lines = [
                "That works.",
                "One second.",
                "Which one do you mean?",
                "The blue route.",
            ];
            for index in 0..60 {
                let (from, text) = (names[index % 5].into(), lines[index % 4].into());
                push_chat_message(&mut view.messages, from, text, ChatOrigin::Read);
            }
            view.on(request("p1", "Priya", None));
        }
        _ => {}
    }
    match scene {
        "paused" => {
            view.on(HostEvent::Sharing(SharingState::Paused));
        }
        "unheard" => {
            let none = OutgoingAudio::Unavailable("no audio device".to_owned());
            view.sound.measured(none);
        }
        "reconnecting" => {
            view.on(HostEvent::Reconnecting(Some(Instant::now())));
        }
        "problem" => {
            view.on(HostEvent::Sharing(SharingState::Idle));
            view.on(HostEvent::CaptureLost("The shared window closed."));
        }
        "kept" => {
            view.on(HostEvent::Share);
            let ticket = view.picking_ticket().expect("a pick");
            let failure = Problem::refused("capture refused: 0x80070005".to_owned());
            view.on(HostEvent::Picked {
                ticket,
                result: Err(crate::host::PickFailure::Failed(failure)),
            });
        }
        "closing" => {
            view.on(HostEvent::Close);
            view.on(HostEvent::Sharing(SharingState::Idle));
        }
        "ended" => {
            view.on(HostEvent::Ended(HostEnd::Closed));
        }
        "expired" => {
            view.on(HostEvent::Ended(HostEnd::Expired));
        }
        "unconfirmed" => {
            view.on(HostEvent::Ended(HostEnd::CloseUnconfirmed));
        }
        "gone" => {
            view.on(HostEvent::Ended(HostEnd::Lost));
        }
        _ => {}
    }
    view
}

/// Watches a room, in the state that `scene` names: `connecting`, `awaiting`, `idle`, `starting`,
/// `live`, `paused`, `away` (the presenter is), `server` (it is unreachable), `trouble` (the same
/// over a picture), `recovering`, `offline` (both), `lost`, or an end: `rejected`, `unanswered`,
/// `removed`, `expired`, `refused`, `gone` (from the server), `broken`, `ended`.
pub fn seed_viewer(ctx: &egui::Context, state: &mut AppState, scene: &str) {
    let mut view = ViewerView::joining("https://clarity.example/r/demo-room#secret");
    let share = |view: &mut ViewerView, sharing| view.on(WatchEvent::Sharing(sharing));
    let live = |view: &mut ViewerView| {
        view.on(WatchEvent::Phase(ViewerPhase::Live));
        view.on(WatchEvent::Sharing(SharingState::Live));
        view.picture = picture(ctx);
        view.countdown = Some(countdown());
        view.messages = messages("Jamie");
        view.codec = Some("AV1".to_owned());
        view.fps = Some(60.0);
        view.bitrate_kbps = Some(3_800);
        view.packets_lost = Some(12);
        view.packets_received = Some(48_000);
        let now = Instant::now();
        for i in 0..60u32 {
            if let Some(at) = now.checked_sub(Duration::from_secs((60 - i).into())) {
                let wave = ((i as f32 / 5.0).cos() * 600.0) as i32;
                view.bitrate_history.record_at(at, (3_800 + wave) as u32);
            }
        }
    };
    let inside = |view: &mut ViewerView, sharing| {
        view.on(WatchEvent::Phase(ViewerPhase::Negotiating));
        view.on(WatchEvent::Sharing(sharing));
        view.countdown = Some(countdown());
    };
    let end = |view: &mut ViewerView, end| view.on(WatchEvent::Ended(end));
    match scene {
        "connecting" => {}
        "awaiting" => {
            view.on(WatchEvent::Phase(ViewerPhase::AwaitingApproval));
            share(&mut view, SharingState::Idle);
        }
        "idle" => inside(&mut view, SharingState::Idle),
        "paused" => {
            live(&mut view);
            share(&mut view, SharingState::Paused);
        }
        "starting" => inside(&mut view, SharingState::Live),
        "away" => {
            inside(&mut view, SharingState::Live);
            view.on(WatchEvent::PresenterConnected(false));
        }
        "server" => {
            inside(&mut view, SharingState::Live);
            view.on(WatchEvent::Signaling(SignalingState::Reconnecting));
        }
        "live" => live(&mut view),
        "trouble" | "signaling" => {
            live(&mut view);
            view.on(WatchEvent::Signaling(SignalingState::Reconnecting));
        }
        "recovering" => {
            live(&mut view);
            view.on(WatchEvent::Connection(ConnectionState::Failed));
        }
        "offline" => {
            live(&mut view);
            view.on(WatchEvent::Signaling(SignalingState::Reconnecting));
            view.on(WatchEvent::Connection(ConnectionState::Failed));
        }
        "lost" => {
            live(&mut view);
            view.on(WatchEvent::Phase(ViewerPhase::RetryNeeded));
        }
        "rejected" => end(&mut view, WatchEnd::Room(EndReason::Rejected)),
        "unanswered" => end(&mut view, WatchEnd::Room(EndReason::RequestExpired)),
        "removed" => {
            live(&mut view);
            end(&mut view, WatchEnd::Room(EndReason::Kicked));
        }
        // Nobody wrote anything there.
        "expired" => {
            live(&mut view);
            view.messages.clear();
            end(&mut view, WatchEnd::Room(EndReason::RoomExpired));
        }
        "refused" => end(
            &mut view,
            WatchEnd::Refused("The room may be over, or part of the link is missing.".to_owned()),
        ),
        "gone" => {
            live(&mut view);
            end(&mut view, WatchEnd::Lost);
        }
        "broken" => end(
            &mut view,
            WatchEnd::Failed("Check your internet connection.".to_owned()),
        ),
        _ => {
            live(&mut view);
            end(&mut view, WatchEnd::Room(EndReason::RoomClosed));
        }
    }
    state.set_session(Session::Watching {
        link: ViewerLink::detached(),
        view,
    });
    state.go(Screen::Room);
}

/// What the room shows. The next one of the same moment costs nothing.
pub fn picture(ctx: &egui::Context) -> Motion {
    static HILLS: LazyLock<VideoFrame> =
        LazyLock::new(|| frame((1280, 720), demo_pictures::picture));
    let (frames, mut picture) = (FrameSink::default(), Motion::default());
    frames.put(HILLS.clone());
    picture.refresh(ctx, &frames);
    picture
}

fn countdown() -> RoomCountdown {
    RoomCountdown {
        seconds: 3 * 60 * 60 + 12 * 60 + 30,
        at: Instant::now(),
    }
}

fn messages(own: &str) -> Vec<ChatMessage> {
    let mut messages = vec![];
    for (from, text, origin) in [
        (
            "June Tan",
            "The left column is dropping frames when I scroll.",
            ChatOrigin::Read,
        ),
        (own, "Switching to text mode. Better?", ChatOrigin::Sent),
        (
            "Ade Okafor",
            "Much clearer now, keep it there.",
            ChatOrigin::Read,
        ),
        (
            "Ade Okafor",
            "Can you open the second sheet?",
            ChatOrigin::Read,
        ),
    ] {
        push_chat_message(&mut messages, from.into(), text.into(), origin);
    }
    messages
}

fn viewer(name: &str, kbps: u32, target: u32, codec: &str) -> ViewerCard {
    ViewerCard {
        name: name.to_owned(),
        friend_code: None,
        connected: true,
        bitrate_kbps: Some(kbps),
        round_trip_ms: Some(12.0),
        packets_lost: Some(0),
        packets_sent: Some(100_000),
        audio_target_kbps: Some(128),
        target_kbps: target,
        codec: Some(codec.to_owned()),
    }
}
