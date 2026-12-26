//! The local viewing session for the GUI: join a friend's room and show its
//! live video in-app.
//!
//! [`ViewerLink`] runs a [`ViewerSession`] whose decoded frames land in a shared
//! [`FrameSink`]. Each frame the render loop calls [`pump`](ViewerLink::pump),
//! which drains session events into [`ViewerView`], through the machine in
//! `crate::watch`. A stage that is on the screen takes the newest frame with
//! [`refresh`](ViewerLink::refresh). Session commands (volume, rename, manual
//! ICE restart) go the other way through [`command`](ViewerLink::command).
//! Dropping the link leaves the room.

use std::sync::Arc;
use std::sync::mpsc::{Receiver, channel};

use clarity_client::invite::parse_invitation;
use clarity_client::signaling::{SessionIdentity, SignalingState};
use clarity_client::viewer::{
    ViewerCommand as SessionCommand, ViewerError, ViewerPhase, ViewerSession, ViewerSessionConfig,
    ViewerUpdate,
};
use clarity_client::{ConnectionState, FrameSink, NativeHandle, NativeVideoSurface};
use clarity_protocol::SharingState;
use tokio::sync::mpsc::{UnboundedSender, unbounded_channel};

use crate::state::{ChatOrigin, RoomCountdown, push_chat_message};
use crate::ui::Motion;
use crate::watch::{ViewerView, WatchEnd, WatchEvent};

enum Event {
    Marker {
        x: u16,
        y: u16,
        name: String,
    },
    Phase(ViewerPhase),
    Connection(ConnectionState),
    Signaling(SignalingState),
    Sharing(SharingState),
    Expiry(u64),
    PresenterConnected(bool),
    Stats {
        bitrate_kbps: Option<u32>,
        round_trip_ms: Option<f64>,
        audio: clarity_client::AudioStats,
        packets_lost: Option<i64>,
        packets_received: Option<u64>,
        fps: Option<f64>,
        codec: Option<String>,
        width: Option<u32>,
        height: Option<u32>,
    },
    Chat {
        sender: String,
        text: String,
    },
    NativeSurface(Arc<NativeVideoSurface>),
    Ended(WatchEnd),
}

/// What the joining side brings to the session: how this viewer introduces
/// itself and proves who it is.
pub struct ViewerConfig {
    /// The name the room and chat see.
    pub display_name: Option<String>,
    /// Proof material for friends-only rooms; `None` cannot join them.
    pub identity: Option<SessionIdentity>,
    /// Route media through the TURN relay even when a direct path exists.
    pub force_relay: bool,
}

pub struct ViewerLink {
    incoming: Receiver<Event>,
    commands: UnboundedSender<SessionCommand>,
    frames: FrameSink,
    /// The native overlay surface, once playback reports one. Video then
    /// renders below the window and the texture path stays idle.
    surface: Option<Arc<NativeVideoSurface>>,
}

impl ViewerLink {
    /// Starts a viewing session for a room's viewer URL on the given runtime.
    /// `native` requests rendering on a Wayland subsurface below the window;
    /// the frame sink stays wired regardless, as the fallback path.
    pub fn start(
        runtime: &tokio::runtime::Handle,
        ctx: &egui::Context,
        viewer_url: &str,
        config: ViewerConfig,
        native: Option<NativeHandle>,
    ) -> Self {
        let (forward, incoming) = channel();
        let (commands, commands_rx) = unbounded_channel();
        let frames: FrameSink = FrameSink::default();
        let repaint = ctx.clone();
        let emit = move |event: Event| {
            let _ = forward.send(event);
            repaint.request_repaint();
        };

        match parse_invitation(viewer_url) {
            Ok(invitation) => {
                let (updates, mut updates_rx) = tokio::sync::mpsc::unbounded_channel();
                let session = {
                    // The session spawns its signaling task, so it must be
                    // created inside the runtime's context.
                    let _guard = runtime.enter();
                    ViewerSession::start(
                        ViewerSessionConfig {
                            invitation,
                            display_name: config.display_name,
                            identity: config.identity,
                            force_relay: config.force_relay,
                            frames: Some(frames.clone()),
                            native,
                        },
                        updates,
                        commands_rx,
                    )
                };
                runtime.spawn(async move {
                    let run = tokio::spawn(session.run());
                    while let Some(update) = updates_rx.recv().await {
                        forward_update(update, &emit);
                    }
                    let end = match run.await {
                        Ok(Ok(end)) => WatchEnd::Room(end),
                        Ok(Err(error)) => explain(&error),
                        Err(_) => {
                            WatchEnd::Failed("Something went wrong in Clarity Share.".to_owned())
                        }
                    };
                    emit(Event::Ended(end));
                });
            }
            Err(_) => {
                emit(Event::Ended(WatchEnd::Refused(
                    "This link doesn't lead to a room. Ask for a new one.".to_owned(),
                )));
            }
        }

        Self {
            incoming,
            commands,
            frames,
            surface: None,
        }
    }

    /// A link to no session, for demo screenshots: commands go nowhere and
    /// no events arrive.
    #[cfg(any(test, debug_assertions))]
    pub fn detached() -> Self {
        let (_, incoming) = channel();
        let (commands, _) = unbounded_channel();
        Self {
            incoming,
            commands,
            frames: FrameSink::default(),
            surface: None,
        }
    }

    /// The same, with what it would send.
    #[cfg(test)]
    pub(crate) fn test_channels() -> (Self, tokio::sync::mpsc::UnboundedReceiver<SessionCommand>) {
        let (commands, sent) = unbounded_channel();
        let link = Self {
            commands,
            ..Self::detached()
        };
        (link, sent)
    }

    /// Sends a command to the running session. Silently dropped once the
    /// session has ended.
    pub fn command(&self, command: SessionCommand) {
        let _ = self.commands.send(command);
    }

    pub fn chat(&self, text: String) {
        self.command(SessionCommand::Chat(text));
    }

    /// Takes the newest frame, and the next one draws the app again. Call it
    /// when the picture is drawn: while nobody looks at it, nothing has to be.
    pub fn refresh(&self, ctx: &egui::Context, picture: &mut Motion) {
        picture.refresh(ctx, &self.frames);
    }

    /// Drains events into `view`. Cheap to call every frame.
    pub fn pump(&mut self, ctx: &egui::Context, view: &mut ViewerView) {
        while let Ok(event) = self.incoming.try_recv() {
            match event {
                Event::Phase(phase) => view.on(WatchEvent::Phase(phase)),
                Event::Connection(state) => view.on(WatchEvent::Connection(state)),
                Event::Signaling(state) => view.on(WatchEvent::Signaling(state)),
                Event::Sharing(sharing) => {
                    if sharing == SharingState::Idle {
                        // A frame of what just ended must not start the next share.
                        self.frames.clear();
                    }
                    view.on(WatchEvent::Sharing(sharing));
                }
                Event::PresenterConnected(connected) => {
                    view.on(WatchEvent::PresenterConnected(connected));
                }
                Event::Expiry(seconds) => {
                    view.countdown = Some(RoomCountdown {
                        seconds,
                        at: std::time::Instant::now(),
                    });
                }
                Event::Stats {
                    bitrate_kbps,
                    round_trip_ms,
                    audio,
                    packets_lost,
                    packets_received,
                    fps,
                    codec,
                    width,
                    height,
                } => {
                    view.bitrate_kbps = bitrate_kbps;
                    view.round_trip_ms = round_trip_ms;
                    view.audio = audio;
                    if view.showing_video()
                        && matches!(
                            view.phase,
                            crate::watch::WatchPhase::Live { recovering: false }
                        )
                    {
                        view.audio_history.record(std::time::Instant::now(), audio);
                    }
                    view.packets_lost = packets_lost;
                    view.packets_received = packets_received;
                    view.fps = fps;
                    view.codec = codec;
                    view.bitrate_history.record(bitrate_kbps.unwrap_or(0));
                    if let (Some(w), Some(h)) = (width, height)
                        && w > 0
                        && h > 0
                        && view.takes_frames()
                    {
                        view.native_size = Some((w, h));
                    }
                }
                Event::Marker { x, y, name } => {
                    view.pointer.point(std::time::Instant::now(), name, x, y);
                    ctx.request_repaint_after(std::time::Duration::from_secs(2));
                }
                Event::Chat { sender, text } => {
                    push_chat_message(&mut view.messages, sender, text, ChatOrigin::Unread);
                }
                Event::NativeSurface(surface) => {
                    self.surface = Some(surface);
                    view.native_video = true;
                }
                Event::Ended(end) => view.on(WatchEvent::Ended(end)),
            }
        }

        if !view.takes_frames() {
            self.frames.clear();
        } else if view.pixels().is_none() {
            // The room is live from the first frame on, whatever page is open.
            self.refresh(ctx, &mut view.picture);
        }
    }

    /// Places the native video subsurface under the stage's transparent hole,
    /// in logical points relative to the window's top-left. The surface caches
    /// the rectangle, so calling this every frame is cheap. `None` (no hole
    /// laid out) leaves the last rectangle: opaque chrome covers the video.
    pub fn sync_stage(&self, rect: Option<egui::Rect>) {
        let (Some(surface), Some(rect)) = (&self.surface, rect) else {
            return;
        };
        surface.set_rect(
            rect.left().round() as i32,
            rect.top().round() as i32,
            rect.width().round() as i32,
            rect.height().round() as i32,
        );
    }
}

/// Says in a sentence why a session failed. The log has the technical reason.
fn explain(error: &ViewerError) -> WatchEnd {
    eprintln!("clarity: watching a room failed: {error}");
    match error {
        // The server does not say which: a wrong key and a room for friends
        // look the same from outside.
        ViewerError::AuthenticationFailed(answer) if answer == "Authentication failed." => {
            WatchEnd::Refused(
                "The link may be old, or the room is only for friends. Ask for a new one."
                    .to_owned(),
            )
        }
        ViewerError::AuthenticationFailed(answer) => WatchEnd::Refused(answer.clone()),
        ViewerError::PlaybackStart(error) => {
            WatchEnd::Failed(format!("Video can't play on this computer: {error}."))
        }
        ViewerError::Playback(_) => {
            WatchEnd::Failed("The video stopped working on this computer.".to_owned())
        }
        ViewerError::SignalingEnded => {
            WatchEnd::Failed("The connection to the server was lost and didn't come back.".into())
        }
    }
}

fn forward_update(update: ViewerUpdate, emit: &impl Fn(Event)) {
    match update {
        ViewerUpdate::Phase(phase) => emit(Event::Phase(phase)),
        ViewerUpdate::SharingState(sharing) => emit(Event::Sharing(sharing)),
        ViewerUpdate::RoomExpiry { expires_in_seconds } => {
            emit(Event::Expiry(expires_in_seconds));
        }
        // The session already drives recovery (automatic ICE restarts); this
        // only tells the stage to say so.
        ViewerUpdate::Connection(state) => emit(Event::Connection(state)),
        ViewerUpdate::Stats(stats) => emit(Event::Stats {
            bitrate_kbps: stats.bitrate_kbps,
            round_trip_ms: stats.round_trip_ms,
            audio: stats.audio,
            packets_lost: stats.packets_lost,
            packets_received: stats.packets_received,
            fps: stats.frames_per_second,
            codec: stats.codec,
            width: stats.width,
            height: stats.height,
        }),
        ViewerUpdate::Marker { x, y, name } => emit(Event::Marker { x, y, name }),
        ViewerUpdate::Chat { sender, text } => emit(Event::Chat { sender, text }),
        ViewerUpdate::NativeSurface(surface) => emit(Event::NativeSurface(surface)),
        ViewerUpdate::PresenterConnected(connected) => {
            emit(Event::PresenterConnected(connected));
        }
        ViewerUpdate::Signaling(state) => emit(Event::Signaling(state)),
        ViewerUpdate::Ice(_) => {}
    }
}

/// A gray square.
#[cfg(test)]
pub(crate) fn test_frame(size: u32) -> clarity_client::VideoFrame {
    clarity_client::VideoFrame {
        width: size,
        height: size,
        data: vec![128; (size * size * 4) as usize].into(),
    }
}

#[cfg(test)]
pub(crate) fn test_picture(size: u32) -> Motion {
    let (frames, mut picture) = (FrameSink::default(), Motion::default());
    frames.put(test_frame(size));
    picture.refresh(&egui::Context::default(), &frames);
    picture
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_frame_from_before_the_stop_never_starts_the_next_share() {
        let ctx = egui::Context::default();
        let (forward, incoming) = channel();
        let mut link = ViewerLink {
            incoming,
            ..ViewerLink::detached()
        };
        let mut view = ViewerView::joining("https://clarity.example/r/ROOM1234#k");
        let receive = |event| forward.send(event).expect("the link listens");
        let frames = link.frames.clone();
        let show = |size| frames.put(test_frame(size));
        receive(Event::Phase(ViewerPhase::Live));
        receive(Event::Sharing(SharingState::Live));
        show(2);
        link.pump(&ctx, &mut view);
        assert_eq!(view.pixels(), Some((2, 2)));
        receive(Event::Sharing(SharingState::Idle));
        link.pump(&ctx, &mut view);
        // One that was still on its way.
        show(2);
        link.pump(&ctx, &mut view);
        assert_eq!(view.pixels(), None);
        // A window in the background handles all of it at once.
        receive(Event::Sharing(SharingState::Live));
        receive(Event::Sharing(SharingState::Idle));
        show(2);
        receive(Event::Sharing(SharingState::Live));
        link.pump(&ctx, &mut view);
        assert_eq!(view.pixels(), None);
        show(4);
        link.pump(&ctx, &mut view);
        assert_eq!(view.pixels(), Some((4, 4)));
    }

    #[test]
    fn a_picture_that_nobody_looks_at_lets_the_app_rest() {
        use std::sync::atomic::{AtomicBool, Ordering};

        let ctx = egui::Context::default();
        let (forward, incoming) = channel();
        let mut link = ViewerLink {
            incoming,
            ..ViewerLink::detached()
        };
        let frames = link.frames.clone();
        let mut view = ViewerView::joining("https://clarity.example/r/ROOM1234#k");
        for event in [
            Event::Phase(ViewerPhase::Live),
            Event::Sharing(SharingState::Live),
        ] {
            forward.send(event).expect("the link listens");
        }
        let woken = Arc::new(AtomicBool::new(false));
        let wake = woken.clone();
        ctx.set_request_repaint_callback(move |_| wake.store(true, Ordering::Relaxed));
        // How large the picture is after the app was drawn, until it rests.
        let mut draw = |looks: bool| {
            for _ in 0..4 {
                let mut output = ctx.run_ui(Default::default(), |ui| {
                    link.pump(ui.ctx(), &mut view);
                    if looks {
                        link.refresh(ui.ctx(), &mut view.picture);
                    }
                });
                output.textures_delta.clear();
            }
            woken.store(false, Ordering::Relaxed);
            view.pixels()
        };
        let wakes = |size| {
            frames.put(test_frame(size));
            woken.swap(false, Ordering::Relaxed)
        };
        assert_eq!(draw(false), None);
        assert!(wakes(2), "the first one says that the room is live");
        assert_eq!(draw(false), Some((2, 2)));
        wakes(4);
        assert_eq!(draw(false), Some((2, 2)));
        assert!(!wakes(4) && !wakes(6), "the last one still waits");
        assert_eq!(draw(true), Some((6, 6)), "back on the page");
        assert!(wakes(6));
    }
}
