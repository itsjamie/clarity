use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use clarity_protocol::{CHAT_MAX_QUEUED_MESSAGES, ChatMessage, IceConfiguration};
use gstreamer as gst;
use gstreamer::prelude::*;
use gstreamer_sdp as gst_sdp;
use gstreamer_webrtc as gst_webrtc;
use tokio::sync::mpsc;

use crate::broadcast::CandidateQueue;
use crate::ice::{RelayRotation, ice_endpoints};
use crate::overlay::{NativeHandle, NativeVideoSurface};
use crate::repair::{self, Pictures};
use crate::stats::{self, StatsBaseline, StreamStats};
use crate::timers::OnTime;

const STATS_INTERVAL: Duration = Duration::from_secs(2);

/// One decoded video frame in tightly-packed RGBA.
#[derive(Clone)]
pub struct VideoFrame {
    pub width: u32,
    pub height: u32,
    pub data: Pixels,
}

/// The `width * height * 4` bytes of a [`VideoFrame`]. They stay in the memory
/// of the pipeline, since copying a 4K picture takes most of the time there is
/// to show it.
#[derive(Clone)]
pub struct Pixels(Arc<dyn AsRef<[u8]> + Send + Sync>);

impl std::ops::Deref for Pixels {
    type Target = [u8];

    fn deref(&self) -> &[u8] {
        (*self.0).as_ref()
    }
}

impl From<Vec<u8>> for Pixels {
    fn from(bytes: Vec<u8>) -> Self {
        Self(Arc::new(bytes))
    }
}

/// Holds the newest decoded frame until its reader takes it. When a
/// [`PlaybackConfig`] carries one, video is decoded into it (as RGBA) instead
/// of opening a window, so a GUI can upload it as a texture.
#[derive(Default)]
pub struct FrameSlot {
    look: Mutex<Look>,
    wake: Mutex<Option<Wake>>,
}

type Wake = Arc<dyn Fn() + Send + Sync>;

/// Whether the reader of a [`FrameSlot`] looks at the picture.
///
/// - Read: it has seen everything. The next frame wakes it.
/// - Unread: a frame waits since then. Newer ones take its place.
/// - Unseen: one has waited for [`Self::PATIENCE`], so nobody looks: the
///   window is hidden, or another page is open. The engine decodes nothing,
///   and what it left here runs as soon as somebody does.
///
/// A frame, a look and [`FrameSlot::clear`] move it. No state is terminal.
#[derive(Default)]
enum Look {
    #[default]
    Read,
    Unread(VideoFrame, Instant),
    Unseen(VideoFrame, Option<Back>),
}

type Back = Box<dyn FnOnce() + Send>;

impl Look {
    /// More than the second between two frames of a window that the system
    /// hardly draws, so that it doesn't stop and start all the time.
    const PATIENCE: Duration = Duration::from_secs(2);

    /// Whether the reader has to be woken.
    fn frame(&mut self, frame: VideoFrame, now: Instant) -> bool {
        let before = std::mem::take(self);
        let wakes = matches!(before, Self::Read);
        *self = match before {
            Self::Read => Self::Unread(frame, now),
            Self::Unread(_, since) if now.duration_since(since) < Self::PATIENCE => {
                Self::Unread(frame, since)
            }
            Self::Unread(..) => Self::Unseen(frame, None),
            Self::Unseen(_, back) => Self::Unseen(frame, back),
        };
        wakes
    }

    fn look(&mut self) -> (Option<VideoFrame>, Option<Back>) {
        match std::mem::take(self) {
            Self::Read => (None, None),
            Self::Unread(frame, _) => (Some(frame), None),
            Self::Unseen(frame, back) => (Some(frame), back),
        }
    }
}

/// Without the picture, which is nobody's business in a log.
impl std::fmt::Debug for FrameSlot {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("FrameSlot").finish_non_exhaustive()
    }
}

pub type FrameSink = Arc<FrameSlot>;

impl FrameSlot {
    fn state(&self) -> MutexGuard<'_, Look> {
        self.look.lock().expect("frame lock")
    }

    /// Takes the frame that came since the last look. Call it only while
    /// somebody sees the picture: it is what keeps the engine decoding.
    pub fn take(&self) -> Option<VideoFrame> {
        let (frame, back) = self.state().look();
        if let Some(back) = back {
            back();
        }
        frame
    }

    /// Drops a frame that must not be shown any more. That is no look.
    pub fn clear(&self) {
        *self.state() = Look::Read;
    }

    /// Whether a frame waits for the reader.
    pub fn is_unread(&self) -> bool {
        !matches!(*self.state(), Look::Read)
    }

    /// Whether to leave the next frames undecoded.
    pub(crate) fn is_unseen(&self) -> bool {
        matches!(*self.state(), Look::Unseen(..))
    }

    /// Runs `back` when somebody looks again, which can be right now.
    pub(crate) fn when_seen(&self, back: impl FnOnce() + Send + 'static) {
        if let Look::Unseen(_, waiting) = &mut *self.state() {
            *waiting = Some(Box::new(back));
            return;
        }
        back();
    }

    /// Replaces the frame, and wakes the reader if it had taken the last one. A
    /// reader that looks away is therefore not woken for every frame.
    pub fn put(&self, frame: VideoFrame) {
        if !self.state().frame(frame, Instant::now()) {
            return;
        }
        let wake = self.wake.lock().expect("wake lock").clone();
        if let Some(wake) = wake {
            wake();
        }
    }

    /// Runs `wake` on a media thread when there is a frame to take. Call it
    /// before you look, or a frame can come in between. Only the last `wake`
    /// counts, so the picture can move to another window.
    pub fn wake_with(&self, wake: impl Fn() + Send + Sync + 'static) {
        *self.wake.lock().expect("wake lock") = Some(Arc::new(wake));
    }
}

#[derive(Clone)]
pub struct PlaybackConfig {
    pub ice: IceConfiguration,
    /// Restrict ICE to relayed candidates. Diagnostic aid, matching the web
    /// client's forced-relay acceptance test; leave off for normal viewing.
    pub force_relay: bool,
    /// Where to deliver decoded video. `Some` renders into the slot as RGBA;
    /// `None` opens a native window (or a fakesink under `CLARITY_MEDIA_HEADLESS`).
    pub frames: Option<FrameSink>,
    /// Window handles for rendering video on a native Wayland subsurface,
    /// bypassing the texture path. Takes precedence over `frames` when the
    /// overlay can be built; on any failure `frames` is the fallback.
    pub native: Option<NativeHandle>,
    /// Where to deliver decoded audio samples (mono f32 at 48 kHz) instead of
    /// an audio device. A test hook: content assertions (is a given tone in
    /// the mix?) read the slot. `None` plays audio normally.
    pub audio_samples: Option<AudioSampleSink>,
}

/// Accumulated decoded audio samples, appended per buffer; the writer caps
/// growth so an unread slot cannot grow without bound.
pub type AudioSampleSink = std::sync::Arc<Mutex<Vec<f32>>>;

/// State of the connection to the presenter, in WebRTC peer-connection terms.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConnectionState {
    New,
    Connecting,
    Connected,
    Disconnected,
    Failed,
    /// Over for good. For a [`Playback`] that means that the presenter closed
    /// it, or that something inside it broke; another one needs a new offer.
    Closed,
}

/// State of ICE connectivity, reported separately from the overall connection
/// so diagnostics can distinguish transport recovery from session failure.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IceState {
    New,
    Checking,
    Connected,
    Completed,
    Disconnected,
    Failed,
    Closed,
}

#[derive(Debug, Clone, PartialEq)]
pub enum PlaybackEvent {
    Marker {
        x: u16,
        y: u16,
        name: String,
    },
    /// The SDP answer to relay to the presenter.
    Answer {
        sdp: String,
    },
    /// A local ICE candidate to relay to the presenter.
    IceCandidate {
        candidate: String,
        sdp_m_line_index: u32,
    },
    ConnectionState(ConnectionState),
    IceState(IceState),
    Stats(StreamStats),
    /// A chat message arrived from the presenter over the data channel.
    Chat {
        text: String,
    },
    /// Playback stopped and will not recover on its own: the pipeline failed,
    /// a decoder was unavailable, or the viewer closed the video window. A
    /// presenter who goes away is `ConnectionState::Closed` instead.
    Ended {
        reason: String,
    },
}

#[derive(Debug, thiserror::Error)]
pub enum PlaybackError {
    #[error("the media runtime could not be initialized: {0}")]
    Init(String),
    #[error(
        "the media component `{0}` is unavailable; install the GStreamer base, good, and bad plugin sets"
    )]
    MissingComponent(&'static str),
    #[error("the media pipeline could not be started: {0}")]
    Start(String),
    #[error("the presenter offer contained SDP the media stack could not parse")]
    InvalidSdp,
}

/// Receives one presenter's stream and renders it into a dedicated window.
///
/// Feed remote signals with [`accept_offer`](Self::accept_offer) and
/// [`add_remote_candidate`](Self::add_remote_candidate); everything Playback
/// produces — the answer, local candidates, state changes, statistics — arrives
/// on the event channel returned by [`start`](Self::start). Repeated offers
/// renegotiate the same connection, which is how presenter source changes and
/// ICE restarts arrive. After an `Ended` event the instance only ignores input;
/// recovery is a new `Playback`.
pub struct Playback {
    rotation: RelayRotation,
    pipeline: gst::Pipeline,
    webrtc: gst::Element,
    shared: Arc<Shared>,
    shutdown: Arc<AtomicBool>,
    bus_thread: Option<JoinHandle<()>>,
    _on_time: OnTime,
}

struct Shared {
    events: mpsc::UnboundedSender<PlaybackEvent>,
    /// Remote candidates that arrived before the first remote description.
    /// Both fields are guarded by this one lock so a candidate can never race
    /// past the drain that follows `set-remote-description`.
    queued_candidates: Mutex<CandidateQueue>,
    /// The video size as of the most recently decoded frame, re-read from the
    /// decoded pad's caps per buffer so a mid-stream resolution change shows
    /// up in the next stats report.
    video_size: Mutex<Option<(u32, u32)>>,
    /// Every decoded video frame counts here; the stats reporter derives the
    /// measured frame rate from the counter's delta.
    frames_decoded: AtomicU64,
    fps_baseline: Mutex<Option<FpsBaseline>>,
    codec: Mutex<Option<String>>,
    volume: Mutex<Volume>,
    stats_baseline: Mutex<Option<StatsBaseline>>,
    opus: Mutex<gst::glib::WeakRef<gst::Element>>,
    audio_gaps: Arc<AtomicU64>,
    decoded_audio_buffers: Arc<AtomicU64>,
    /// Decoded frames are written here when set; otherwise video opens a window.
    frames: Option<FrameSink>,
    /// Decoded audio samples land here when set; otherwise audio plays.
    audio_samples: Option<AudioSampleSink>,
    /// The native Wayland overlay, when one was requested and could be built.
    /// Video renders through its sink in preference to `frames`.
    native: Option<Arc<NativeVideoSurface>>,
    /// The chat link to the presenter; see [`ChatLink`].
    chat: Mutex<ChatLink<gst_webrtc::WebRTCDataChannel>>,
    life: Mutex<Life>,
}

/// How far a [`Playback`] has come.
///
/// ```text
/// Open          --the connection is over-->  Closed   reported as `ConnectionState::Closed`
/// Open | Closed --playback fails-->          Ended    reported as `Ended`; terminal
/// ```
///
/// Each is reported once, although several elements tell of the same end. What a
/// connection says of its state after it closed is not reported any more.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
enum Life {
    #[default]
    Open,
    Closed,
    Ended,
}

impl Life {
    /// The connection is in `state` now. Returns whether to report that.
    fn connection(&mut self, state: ConnectionState) -> bool {
        let open = *self == Self::Open;
        if open && state == ConnectionState::Closed {
            *self = Self::Closed;
        }
        open
    }

    /// Playback failed. Returns whether to report that.
    fn end(&mut self) -> bool {
        std::mem::replace(self, Self::Ended) != Self::Ended
    }
}

/// One side of the chat over the presenter's data channel. A viewer has one, and the presenter has
/// one for each viewer.
///
/// ```text
/// Pending(queue) --send-->              Pending(queue + text)   (bounded; the oldest goes first)
/// Pending(queue) --a channel opens-->   Open(channel)           (the queue flushes, in order)
/// Open           --send-->              Open                     (sent at once)
/// Open(channel)  --that channel closes--> Closed
/// Closed         --send-->              Closed                   (dropped)
/// Open | Closed  --a channel opens-->   Open(channel)            (a renegotiated channel takes over)
/// ```
///
/// Mirrors the queue-until-open behaviour of the web app so nothing typed
/// during negotiation is lost. Every transition happens under one lock, so a
/// message sent while the channel opens is either flushed with the queue or
/// sent on the open channel, never stranded in a queue nothing drains.
#[derive(Debug, PartialEq)]
pub(crate) enum ChatLink<C> {
    Pending(VecDeque<String>),
    Open(C),
    Closed,
}

impl<C> Default for ChatLink<C> {
    fn default() -> Self {
        Self::Pending(VecDeque::new())
    }
}

impl<C: Clone + PartialEq> ChatLink<C> {
    /// Queues `text`, or returns the open channel to send it on now.
    pub(crate) fn send(&mut self, text: &str) -> Option<C> {
        match self {
            Self::Pending(queue) => {
                if queue.len() >= CHAT_MAX_QUEUED_MESSAGES {
                    queue.pop_front();
                }
                queue.push_back(text.to_owned());
                None
            }
            Self::Open(channel) => Some(channel.clone()),
            Self::Closed => None,
        }
    }

    /// `channel` opened; returns what queued for it, oldest first.
    pub(crate) fn opened(&mut self, channel: C) -> Vec<String> {
        match std::mem::replace(self, Self::Open(channel)) {
            Self::Pending(queue) => queue.into(),
            Self::Open(_) | Self::Closed => Vec::new(),
        }
    }

    /// `channel` closed; only the open channel's closing ends the link.
    pub(crate) fn closed(&mut self, channel: &C) {
        if matches!(self, Self::Open(open) if open == channel) {
            *self = Self::Closed;
        }
    }

    fn label(&self) -> &'static str {
        match self {
            Self::Pending(_) => "pending",
            Self::Open(_) => "open",
            Self::Closed => "closed",
        }
    }
}

/// The playback level and the element applying it, under one lock so a
/// level set while the audio sink attaches is never lost.
struct Volume {
    level: f64,
    element: Option<gst::Element>,
}

impl Volume {
    fn set(&mut self, level: f64) {
        self.level = level;
        if let Some(element) = &self.element {
            element.set_property("volume", level);
        }
    }

    fn attach(&mut self, element: gst::Element) {
        element.set_property("volume", self.level);
        self.element = Some(element);
    }
}

/// The frame counter reading a previous stats report was derived from.
struct FpsBaseline {
    at: Instant,
    frames: u64,
}

impl Playback {
    pub fn start(
        config: PlaybackConfig,
    ) -> Result<(Self, mpsc::UnboundedReceiver<PlaybackEvent>), PlaybackError> {
        ensure_gstreamer()?;
        for element in ["webrtcbin", "decodebin", "autovideosink", "autoaudiosink"] {
            if gst::ElementFactory::find(element).is_none() {
                return Err(PlaybackError::MissingComponent(element));
            }
        }

        let native = config.native.and_then(|handle| {
            let surface = NativeVideoSurface::create(handle).map(Arc::new);
            if surface.is_none() {
                tracing::warn!(
                    "the native video overlay could not be created; falling back to texture rendering"
                );
            }
            surface
        });

        let (events, receiver) = mpsc::unbounded_channel();
        let shared = Arc::new(Shared {
            events,
            queued_candidates: Mutex::new(CandidateQueue::default()),
            video_size: Mutex::new(None),
            frames_decoded: AtomicU64::new(0),
            fps_baseline: Mutex::new(None),
            codec: Mutex::new(None),
            volume: Mutex::new(Volume {
                level: 1.0,
                element: None,
            }),
            stats_baseline: Mutex::new(None),
            opus: Mutex::default(),
            audio_gaps: Arc::default(),
            decoded_audio_buffers: Arc::default(),
            frames: config.frames.clone(),
            audio_samples: config.audio_samples.clone(),
            native,
            chat: Mutex::new(ChatLink::default()),
            life: Mutex::default(),
        });

        let pipeline = gst::Pipeline::new();
        let webrtc = gst::ElementFactory::make("webrtcbin")
            .name("webrtc")
            .property_from_str("bundle-policy", "max-bundle")
            .build()
            .map_err(|error| PlaybackError::Start(error.to_string()))?;
        if config.force_relay {
            webrtc.set_property_from_str("ice-transport-policy", "relay");
        }
        repair::ask_presenter(&webrtc);
        let endpoints = ice_endpoints(&config.ice);
        endpoints
            .bind_local(&webrtc)
            .map_err(PlaybackError::Start)?;
        if let Some(stun) = &endpoints.stun_server {
            webrtc.set_property("stun-server", stun);
        }
        pipeline
            .add(&webrtc)
            .map_err(|error| PlaybackError::Start(error.to_string()))?;
        let rotation = RelayRotation::install(endpoints, |turn| {
            webrtc.emit_by_name::<bool>("add-turn-server", &[turn])
        });

        Self::wire_ice_candidates(&webrtc, &shared);
        Self::wire_connection_states(&webrtc, &shared);
        Self::wire_incoming_streams(&pipeline, &webrtc, &shared);
        Self::wire_data_channel(&webrtc, &shared);
        Self::wire_display_contexts(&pipeline, &shared);

        pipeline
            .set_state(gst::State::Playing)
            .map_err(|error| PlaybackError::Start(error.to_string()))?;

        let shutdown = Arc::new(AtomicBool::new(false));
        let bus_thread = spawn_bus_thread(&pipeline, &webrtc, &shared, &shutdown)?;

        Ok((
            Self {
                rotation,
                pipeline,
                webrtc,
                shared,
                shutdown,
                bus_thread: Some(bus_thread),
                _on_time: OnTime::new(),
            },
            receiver,
        ))
    }

    /// Install any changed relay credentials before answering an ICE restart.
    pub fn prepare_restart(&mut self, ice: &IceConfiguration) -> bool {
        self.rotation.apply(&ice_endpoints(ice), &self.webrtc)
    }

    /// Applies a presenter offer and produces an `Answer` event. Queued remote
    /// candidates are flushed once the offer is applied.
    pub fn accept_offer(&self, sdp: &str) -> Result<(), PlaybackError> {
        let message = gst_sdp::SDPMessage::parse_buffer(sdp.as_bytes())
            .map_err(|_| PlaybackError::InvalidSdp)?;
        let preferences = preferences_from_offer(&message, &renderable_encodings());
        let offer =
            gst_webrtc::WebRTCSessionDescription::new(gst_webrtc::WebRTCSDPType::Offer, message);
        let webrtc = self.webrtc.clone();
        let shared = Arc::clone(&self.shared);
        let applied = gst::Promise::with_change_func(move |reply| {
            if reply.is_err() {
                end(&shared, "the presenter offer could not be applied");
                return;
            }
            {
                let mut queue = shared.queued_candidates.lock().expect("candidate lock");
                for (mline, candidate) in queue.drain() {
                    webrtc.emit_by_name::<()>("add-ice-candidate", &[&mline, &candidate]);
                }
            }
            apply_codec_preferences(&webrtc, &preferences);
            let answer_webrtc = webrtc.clone();
            let answer_shared = Arc::clone(&shared);
            let answered = gst::Promise::with_change_func(move |reply| {
                let answer = match reply {
                    Ok(Some(structure)) => structure
                        .get::<gst_webrtc::WebRTCSessionDescription>("answer")
                        .ok(),
                    _ => None,
                };
                let Some(answer) = answer else {
                    end(
                        &answer_shared,
                        "an answer to the presenter offer could not be created",
                    );
                    return;
                };
                match answer.sdp().as_text() {
                    Ok(text) if advertises_unsupported_video(&text) => {
                        end(
                            &answer_shared,
                            "the presenter requires unsupported H.264 or H.265 video",
                        );
                    }
                    Ok(text) => {
                        answer_webrtc.emit_by_name::<()>(
                            "set-local-description",
                            &[&answer, &None::<gst::Promise>],
                        );
                        let _ = answer_shared
                            .events
                            .send(PlaybackEvent::Answer { sdp: text });
                    }
                    Err(_) => end(&answer_shared, "the local answer could not be serialized"),
                }
            });
            webrtc.emit_by_name::<()>("create-answer", &[&None::<gst::Structure>, &answered]);
        });
        self.webrtc
            .emit_by_name::<()>("set-remote-description", &[&offer, &applied]);
        Ok(())
    }

    /// Send a transient pointer only when the channel is already open.
    pub fn point(&self, x: u16, y: u16) {
        self.send_stage(clarity_protocol::StageSignal::Point { x, y });
    }

    pub fn request_video_limit(&self, reduced: bool) {
        self.send_stage(clarity_protocol::StageSignal::VideoLimit { reduced });
    }

    fn send_stage(&self, signal: clarity_protocol::StageSignal) {
        let channel = match &*self.shared.chat.lock().expect("chat lock") {
            ChatLink::Open(channel) => channel.clone(),
            _ => return,
        };
        if let Ok(text) = serde_json::to_string(&signal) {
            crate::broadcast::send_chat_string(Some(&channel), &text);
        }
    }

    /// Sends a chat message to the presenter. Messages sent before the data
    /// channel is open are queued and flushed on open, so nothing typed
    /// during negotiation is lost; once the channel has closed they are
    /// dropped (see [`ChatLink`]).
    pub fn send_chat(&self, text: &str) {
        if ChatMessage::from_json(text).is_none() {
            tracing::warn!("dropping an invalid outbound chat payload");
            return;
        }
        let channel = {
            let mut chat = self.shared.chat.lock().expect("chat lock");
            if matches!(*chat, ChatLink::Closed) {
                tracing::debug!("dropping a chat message: the presenter's channel closed");
            }
            chat.send(text)
        };
        if let Some(channel) = channel {
            crate::broadcast::send_chat_string(Some(&channel), text);
        }
    }

    /// Receives the presenter's chat channel and reports its messages. Only
    /// the channel labelled `chat` is adopted, matching the web viewer's
    /// label filter; anything else is ignored.
    fn wire_data_channel(webrtc: &gst::Element, shared: &Arc<Shared>) {
        let shared = Arc::clone(shared);
        webrtc.connect("on-data-channel", false, move |values| {
            let Ok(channel) = values[1].get::<gst_webrtc::WebRTCDataChannel>() else {
                return None;
            };
            if channel.label().as_deref() != Some(crate::broadcast::CHAT_CHANNEL_LABEL) {
                return None;
            }
            let events = shared.events.clone();
            channel.connect_on_message_string(move |_channel, message| {
                if let Some(text) = message
                    && text.len() < 1024
                    && let Ok(clarity_protocol::StageSignal::Marker { x, y, name }) =
                        serde_json::from_str(text)
                    && name.chars().count() <= 48
                {
                    let _ = events.send(PlaybackEvent::Marker { x, y, name });
                } else if let Some(text) = message
                    && ChatMessage::from_json(text).is_some()
                {
                    let _ = events.send(PlaybackEvent::Chat {
                        text: text.to_owned(),
                    });
                }
            });
            let open_shared = Arc::clone(&shared);
            channel.connect_on_open(move |channel| chat_opened(&open_shared.chat, channel));
            let close_shared = Arc::clone(&shared);
            channel.connect_on_close(move |channel| {
                let mut chat = close_shared.chat.lock().expect("chat lock");
                let from = chat.label();
                chat.closed(channel);
                if chat.label() != from {
                    tracing::debug!(from, to = chat.label(), "chat link");
                }
            });
            // The channel may already be open by the time it is announced;
            // flush anything queued rather than waiting for an open that
            // already happened. A second flush for the same open finds the
            // queue already drained.
            if channel.ready_state() == gst_webrtc::WebRTCDataChannelState::Open {
                chat_opened(&shared.chat, &channel);
            }
            None
        });
    }

    /// Accepts a remote ICE candidate, in any order relative to the offer.
    pub fn add_remote_candidate(&self, sdp_m_line_index: u32, candidate: &str) {
        if candidate.trim().is_empty() {
            return;
        }
        let mut queue = self
            .shared
            .queued_candidates
            .lock()
            .expect("candidate lock");
        if let Some((mline, candidate)) = queue.accept(sdp_m_line_index, candidate.to_owned()) {
            self.webrtc
                .emit_by_name::<()>("add-ice-candidate", &[&mline, &candidate]);
        }
    }

    /// Sets playback volume in `0.0..=1.0`. Takes effect immediately, or as
    /// soon as the stream provides audio.
    pub fn set_volume(&self, level: f64) {
        self.shared
            .volume
            .lock()
            .expect("volume lock")
            .set(level.clamp(0.0, 1.0));
    }

    pub fn close(mut self) {
        self.shutdown_internal();
    }

    fn shutdown_internal(&mut self) {
        // Repeated shutdown (close followed by drop) is a no-op.
        let Some(bus_thread) = self.bus_thread.take() else {
            return;
        };
        let webrtc = self.webrtc.clone();
        let pipeline = self.pipeline.clone();
        let shutdown = Arc::clone(&self.shutdown);
        // Tearing the pipeline down while ICE gathering is active races inside
        // the platform WebRTC stack and corrupts the heap (observed as
        // free(): invalid pointer in libnice). Let gathering settle first,
        // bounded so an unresponsive STUN server cannot stall shutdown — and
        // on a background thread, so close() and drop return promptly to the
        // caller (typically the GUI thread).
        crate::teardown::spawn_teardown("clarity-media-playback-teardown", move || {
            let deadline = Instant::now() + Duration::from_secs(5);
            while webrtc.property::<gst_webrtc::WebRTCICEGatheringState>("ice-gathering-state")
                == gst_webrtc::WebRTCICEGatheringState::Gathering
                && Instant::now() < deadline
            {
                std::thread::sleep(Duration::from_millis(50));
            }
            shutdown.store(true, Ordering::SeqCst);
            let _ = pipeline.set_state(gst::State::Null);
            let _ = bus_thread.join();
        });
    }

    fn wire_ice_candidates(webrtc: &gst::Element, shared: &Arc<Shared>) {
        let shared = Arc::clone(shared);
        webrtc.connect("on-ice-candidate", false, move |values| {
            let Ok(mline) = values[1].get::<u32>() else {
                return None;
            };
            let Ok(candidate) = values[2].get::<String>() else {
                return None;
            };
            if !candidate.trim().is_empty() {
                let _ = shared.events.send(PlaybackEvent::IceCandidate {
                    candidate,
                    sdp_m_line_index: mline,
                });
            }
            None
        });
    }

    fn wire_connection_states(webrtc: &gst::Element, shared: &Arc<Shared>) {
        let connection_shared = Arc::clone(shared);
        webrtc.connect_notify(Some("connection-state"), move |element, _| {
            use gst_webrtc::WebRTCPeerConnectionState as S;
            let state = match element.property::<S>("connection-state") {
                S::New => ConnectionState::New,
                S::Connecting => ConnectionState::Connecting,
                S::Connected => ConnectionState::Connected,
                S::Disconnected => ConnectionState::Disconnected,
                S::Failed => ConnectionState::Failed,
                S::Closed => ConnectionState::Closed,
                _ => return,
            };
            report_connection(&connection_shared, state);
        });
        let ice_shared = Arc::clone(shared);
        webrtc.connect_notify(Some("ice-connection-state"), move |element, _| {
            use gst_webrtc::WebRTCICEConnectionState as S;
            let state = match element.property::<S>("ice-connection-state") {
                S::New => IceState::New,
                S::Checking => IceState::Checking,
                S::Connected => IceState::Connected,
                S::Completed => IceState::Completed,
                S::Disconnected => IceState::Disconnected,
                S::Failed => IceState::Failed,
                S::Closed => IceState::Closed,
                _ => return,
            };
            let _ = ice_shared.events.send(PlaybackEvent::IceState(state));
        });
    }

    /// Answers `NeedContext` requests for the Wayland display handle. These
    /// must be answered synchronously — by the time the message reaches the
    /// async bus loop the sink has already given up and opened its own display
    /// connection — so this is a sync handler. It passes every other message
    /// through untouched, which keeps the existing `timed_pop` bus thread
    /// working as before.
    fn wire_display_contexts(pipeline: &gst::Pipeline, shared: &Arc<Shared>) {
        let Some(surface) = shared.native.clone() else {
            return;
        };
        let Some(bus) = pipeline.bus() else {
            return;
        };
        bus.set_sync_handler(move |_, message| {
            if let gst::MessageView::NeedContext(need) = message.view()
                && let Some(context) = surface.context_for(need.context_type())
                && let Some(element) = message
                    .src()
                    .and_then(|source| source.downcast_ref::<gst::Element>())
            {
                element.set_context(context);
                return gst::BusSyncReply::Drop;
            }
            gst::BusSyncReply::Pass
        });
    }

    /// The native overlay surface video renders on, when one exists. The GUI
    /// uses it to position the video inside the window.
    pub fn native_surface(&self) -> Option<Arc<NativeVideoSurface>> {
        self.shared.native.clone()
    }

    fn wire_incoming_streams(
        pipeline: &gst::Pipeline,
        webrtc: &gst::Element,
        shared: &Arc<Shared>,
    ) {
        let pipeline_weak = pipeline.downgrade();
        let shared = Arc::clone(shared);
        webrtc.connect_pad_added(move |_, pad| {
            if pad.direction() != gst::PadDirection::Src {
                return;
            }
            let Some(pipeline) = pipeline_weak.upgrade() else {
                return;
            };
            let codec = pad.current_caps().and_then(|caps| {
                let rtp = caps.structure(0)?;
                let video = rtp.get::<&str>("media") == Ok("video");
                rtp.get::<String>("encoding-name").ok().filter(|_| video)
            });
            let video = codec.is_some();
            if video {
                *shared.codec.lock().expect("codec lock") = codec;
            }
            if let Err(reason) = attach_stream(&pipeline, pad, video, &shared) {
                end(&shared, &reason);
            }
        });
    }
}

impl Drop for Playback {
    fn drop(&mut self) {
        self.shutdown_internal();
    }
}

/// Moves the chat link onto `channel` and flushes what queued for it, in
/// order. Sends happen outside the lock: nothing is held while calling into
/// the data channel.
pub(crate) fn chat_opened(
    chat: &Mutex<ChatLink<gst_webrtc::WebRTCDataChannel>>,
    channel: &gst_webrtc::WebRTCDataChannel,
) {
    let queued = {
        let mut chat = chat.lock().expect("chat lock");
        let from = chat.label();
        let queued = chat.opened(channel.clone());
        if from != "open" {
            tracing::debug!(from, to = "open", queued = queued.len(), "chat link");
        }
        queued
    };
    for text in queued {
        crate::broadcast::send_chat_string(Some(channel), &text);
    }
}

/// Feeds one incoming RTP stream through `decodebin` into a rendering chain.
fn attach_stream(
    pipeline: &gst::Pipeline,
    pad: &gst::Pad,
    video: bool,
    shared: &Arc<Shared>,
) -> Result<(), String> {
    let decode = gst::ElementFactory::make("decodebin")
        .build()
        .map_err(|error| error.to_string())?;
    // A presenter begins with a whole picture by itself.
    let pictures = Pictures::new(repair::PATIENCE);
    {
        let pipeline_weak = pipeline.downgrade();
        let shared = Arc::clone(shared);
        let weak = Arc::downgrade(&shared);
        let colors = crate::colors::Assumed::in_a_room(pad);

        let pictures = pictures.clone();
        decode
            .downcast_ref::<gst::Bin>()
            .expect("decodebin")
            .connect_deep_element_added(move |_, _, child| {
                colors.prepare(child);
                let Some(factory) = child.factory() else {
                    return;
                };
                if factory.name() == "opusdec" {
                    child.set_property("plc", true);
                    child.set_property("use-inband-fec", true);
                    if let Some(shared) = weak.upgrade() {
                        *shared.opus.lock().expect("opus lock") = child.downgrade();
                    }
                }
                let video = gst::ElementFactoryType::DECODER | gst::ElementFactoryType::MEDIA_VIDEO;
                if factory.has_type(video)
                    && let Some(input) = child.static_pad("sink")
                {
                    pictures.guard(&input);
                }
            });
        decode.connect_pad_added(move |_, decoded_pad| {
            let Some(pipeline) = pipeline_weak.upgrade() else {
                return;
            };
            if let Err(reason) = attach_sink(&pipeline, decoded_pad, &shared) {
                end(&shared, &reason);
            }
        });
    }
    pipeline.add(&decode).map_err(|error| error.to_string())?;
    decode
        .sync_state_with_parent()
        .map_err(|error| error.to_string())?;
    let sink = decode
        .static_pad("sink")
        .ok_or("the decoder is missing its input")?;
    if video {
        // The native overlay shows frames by itself, so nobody takes them.
        let frames = shared.frames.clone().filter(|_| shared.native.is_none());
        pictures.watch(&sink, frames);
    }
    pad.link(&sink)
        .map_err(|_| "the incoming stream could not reach the decoder".to_owned())?;
    Ok(())
}

/// Renders one decoded stream: video into the playback window, audio through
/// the default output with a volume stage.
fn attach_sink(
    pipeline: &gst::Pipeline,
    pad: &gst::Pad,
    shared: &Arc<Shared>,
) -> Result<(), String> {
    let caps = pad
        .current_caps()
        .ok_or("a decoded stream arrived without a format")?;
    let media = caps
        .structure(0)
        .ok_or("a decoded stream arrived without a format")?;
    let elements: Vec<gst::Element> = if media.name().starts_with("video/") {
        let width = media.get::<i32>("width").ok();
        let height = media.get::<i32>("height").ok();
        if let (Some(width), Some(height)) = (width, height) {
            *shared.video_size.lock().expect("format lock") =
                Some((width.max(0) as u32, height.max(0) as u32));
        }
        // Truthful statistics: count every decoded frame and re-read the caps
        // it arrived under, so the reported resolution and frame rate are what
        // is actually being rendered — a presenter's mid-stream source change
        // included — not the one-shot values negotiation produced.
        let probe_shared = Arc::clone(shared);
        pad.add_probe(gst::PadProbeType::BUFFER, move |pad, _| {
            if probe_shared.frames_decoded.fetch_add(1, Ordering::Relaxed) == 0
                && let Ok(text) = serde_json::to_string(&clarity_protocol::StageSignal::FirstFrame)
            {
                let channel = probe_shared.chat.lock().expect("chat lock").send(&text);
                if let Some(channel) = channel {
                    crate::broadcast::send_chat_string(Some(&channel), &text);
                }
            }
            if let Some(caps) = pad.current_caps()
                && let Some(video) = caps.structure(0)
                && let (Ok(width), Ok(height)) =
                    (video.get::<i32>("width"), video.get::<i32>("height"))
            {
                *probe_shared.video_size.lock().expect("format lock") =
                    Some((width.max(0) as u32, height.max(0) as u32));
            }
            gst::PadProbeReturn::Ok
        });
        // The overlay's single waylandsink can serve one stream; a further
        // video stream on the same connection (renegotiation) falls back to
        // the texture or window path instead of failing the pipeline.
        let native_sink = shared
            .native
            .as_ref()
            .map(|surface| surface.sink())
            .filter(|sink| sink.parent().is_none());
        match (native_sink, &shared.frames) {
            (Some(native), _) => vec![
                build_element("queue")?,
                // Negotiation safety: waylandsink still takes NV12/I420
                // directly, making the convert element passthrough.
                build_element("videoconvert")?,
                native,
            ],
            (None, Some(sink)) => vec![
                build_element("queue")?,
                build_element("videoconvert")?,
                frame_appsink(sink.clone())?,
            ],
            (None, None) => ["queue", "videoconvert", video_sink_name()]
                .into_iter()
                .map(build_element)
                .collect::<Result<_, _>>()?,
        }
    } else if media.name().starts_with("audio/") {
        let gaps = Arc::clone(&shared.audio_gaps);
        let decoded = Arc::clone(&shared.decoded_audio_buffers);
        let last = Mutex::new(None);
        pad.add_probe(gst::PadProbeType::BUFFER, move |_, _| {
            decoded.fetch_add(1, Ordering::Relaxed);
            let now = Instant::now();
            if last
                .lock()
                .expect("audio gap lock")
                .replace(now)
                .is_some_and(|t| now.duration_since(t) > Duration::from_millis(200))
            {
                gaps.fetch_add(1, Ordering::Relaxed);
            }
            gst::PadProbeReturn::Ok
        });
        if let Some(samples) = &shared.audio_samples {
            // The content-assertion tap: decoded audio, normalized to mono
            // f32 at 48 kHz, accumulates in the slot instead of playing.
            vec![
                build_element("queue")?,
                build_element("audioconvert")?,
                build_element("audioresample")?,
                audio_sample_appsink(samples.clone())?,
            ]
        } else {
            let chain = [
                "queue",
                "audioconvert",
                "audioresample",
                "volume",
                audio_sink_name(),
            ]
            .into_iter()
            .map(build_element)
            .collect::<Result<Vec<_>, _>>()?;
            shared
                .volume
                .lock()
                .expect("volume lock")
                .attach(chain[3].clone());
            chain
        }
    } else {
        return Ok(());
    };

    pipeline
        .add_many(&elements)
        .map_err(|error| error.to_string())?;
    gst::Element::link_many(&elements).map_err(|error| error.to_string())?;
    for element in elements.iter().rev() {
        element
            .sync_state_with_parent()
            .map_err(|error| error.to_string())?;
    }
    let first = elements
        .first()
        .and_then(|element| element.static_pad("sink"))
        .ok_or("the rendering chain is missing its input")?;
    pad.link(&first)
        .map_err(|_| "the decoded stream could not reach the renderer".to_owned())?;
    Ok(())
}

fn build_element(name: &'static str) -> Result<gst::Element, String> {
    gst::ElementFactory::make(name)
        .build()
        .map_err(|_| format!("the media component `{name}` is unavailable"))
}

/// An `appsink` that converts each frame to RGBA and stores the latest one in
/// `sink`, keeping only the newest so a slow UI never backs the pipeline up.
/// Shared with the broadcast's presenter self-preview branch.
/// The audio counterpart of [`frame_appsink`]: accumulates decoded samples as
/// mono f32 at 48 kHz, capped at thirty seconds so an unread slot stays
/// bounded.
fn audio_sample_appsink(sink: AudioSampleSink) -> Result<gst::Element, String> {
    const CAP_SAMPLES: usize = 48_000 * 30;
    let appsink = gst::ElementFactory::make("appsink")
        .build()
        .map_err(|_| "the media component `appsink` is unavailable".to_owned())?;
    let caps = gst::Caps::builder("audio/x-raw")
        .field("format", "F32LE")
        .field("rate", 48_000)
        .field("channels", 1)
        .build();
    appsink.set_property("caps", &caps);
    appsink.set_property("emit-signals", true);
    appsink.set_property("sync", false);
    appsink.connect("new-sample", false, move |values| {
        let this = values[0].get::<gst::Element>().ok()?;
        let sample = this.emit_by_name::<gst::Sample>("pull-sample", &[]);
        if let Some(buffer) = sample.buffer()
            && let Ok(map) = buffer.map_readable()
        {
            let mut samples = sink.lock().expect("audio sample lock");
            if samples.len() < CAP_SAMPLES {
                samples.extend(
                    map.as_slice()
                        .as_chunks::<4>()
                        .0
                        .iter()
                        .copied()
                        .map(f32::from_le_bytes),
                );
            }
        }
        Some(gst::FlowReturn::Ok.to_value())
    });
    Ok(appsink)
}

pub(crate) fn frame_appsink(sink: FrameSink) -> Result<gst::Element, String> {
    frame_callback(move |frame| sink.put(frame))
}

pub(crate) fn frame_callback(
    deliver: impl Fn(VideoFrame) + Send + Sync + 'static,
) -> Result<gst::Element, String> {
    let appsink = gst::ElementFactory::make("appsink")
        .build()
        .map_err(|_| "the media component `appsink` is unavailable".to_owned())?;
    let caps = gst::Caps::builder("video/x-raw")
        .field("format", "RGBA")
        .build();
    appsink.set_property("caps", &caps);
    appsink.set_property("emit-signals", true);
    appsink.set_property("sync", false);
    appsink.set_property("max-buffers", 1u32);
    appsink.set_property("drop", true);
    appsink.connect("new-sample", false, move |values| {
        let this = values[0].get::<gst::Element>().ok()?;
        let sample = this.emit_by_name::<gst::Sample>("pull-sample", &[]);
        if let Some(frame) = frame_from_sample(&sample) {
            deliver(frame);
        }
        Some(gst::FlowReturn::Ok.to_value())
    });
    Ok(appsink)
}

/// A raw RGBA sample as a [`VideoFrame`] that keeps the buffer alive.
pub(crate) fn frame_from_sample(sample: &gst::Sample) -> Option<VideoFrame> {
    let structure = sample.caps()?.structure(0)?;
    let side = |name| u32::try_from(structure.get::<i32>(name).ok()?).ok();
    let bytes = sample.buffer_owned()?.into_mapped_buffer_readable().ok()?;
    Some(VideoFrame {
        width: side("width")?,
        height: side("height")?,
        data: Pixels(Arc::new(bytes)),
    })
}

/// Unit tests always use null sinks. Other builds can request the same
/// behavior at startup with `CLARITY_MEDIA_HEADLESS`.
fn headless() -> bool {
    // Parallel unit tests must not mutate the environment while GStreamer reads it.
    cfg!(test) || std::env::var_os("CLARITY_MEDIA_HEADLESS").is_some()
}

fn video_sink_name() -> &'static str {
    if headless() {
        "fakesink"
    } else {
        "autovideosink"
    }
}

fn audio_sink_name() -> &'static str {
    if headless() {
        "fakesink"
    } else {
        "autoaudiosink"
    }
}

/// Codecs this installation can both depayload and decode. Both halves of the
/// chain are required: a decoder without its RTP depayloader (or vice versa)
/// still fails the pipeline.
fn renderable_encodings() -> std::collections::HashSet<&'static str> {
    let available = |name: &str| gst::ElementFactory::find(name).is_some();
    let candidates: [(&str, &str, &[&str]); 4] = [
        ("VP8", "rtpvp8depay", &["vp8dec"]),
        ("VP9", "rtpvp9depay", &["vp9dec"]),
        ("AV1", "rtpav1depay", &["vaav1dec", "dav1ddec", "av1dec"]),
        ("OPUS", "rtpopusdepay", &["opusdec"]),
    ];
    // Test hook: encodings listed in CLARITY_DECODE_DENY (comma-separated)
    // are treated as undecodable, standing in for a viewer without those
    // plugins so codec fallback is testable on a fully-equipped machine.
    let denied = std::env::var("CLARITY_DECODE_DENY").unwrap_or_default();
    let denied: Vec<String> = denied
        .split(',')
        .map(|name| name.trim().to_ascii_uppercase())
        .filter(|name| !name.is_empty())
        .collect();
    candidates
        .into_iter()
        .filter(|(encoding, depayloader, decoders)| {
            !denied.iter().any(|name| name == encoding)
                && available(depayloader)
                && decoders.iter().any(|decoder| available(decoder))
        })
        .map(|(encoding, _, _)| encoding)
        .collect()
}

/// Per-m-line transceiver codec preferences: the offer's codecs filtered to
/// what this installation can render, in the offer's own order. Codec choice
/// belongs to the presenter — the viewer only removes what it cannot decode,
/// so the answer never re-ranks the presenter's preference. Auxiliary RTP
/// mechanisms (retransmission and FEC) pass through when offered. `None` for
/// an m-line whose codecs are all unrenderable, leaving default negotiation to
/// fail with a diagnosable missing-plugin error rather than rejecting the
/// stream silently.
pub(crate) const TWCC_EXTENSION_URI: &str =
    "http://www.ietf.org/id/draft-holmer-rmcat-transport-wide-cc-extensions-01";

/// The id under which this m-line offers an extension of the RTP header, if
/// the local RTP stack has the element that serves it.
fn offered_extension(media: &gst_sdp::SDPMediaRef, element: &str, wanted: &str) -> Option<String> {
    gst::ElementFactory::find(element)?;
    media.attributes().find_map(|attribute| {
        if attribute.key() != "extmap" {
            return None;
        }
        let (id, uri) = attribute.value()?.split_once(' ')?;
        if uri.trim() != wanted {
            return None;
        }
        // Strip an RFC 8285 direction suffix such as "2/recvonly".
        Some(id.split('/').next().unwrap_or(id).to_owned())
    })
}

fn preferences_from_offer(
    offer: &gst_sdp::SDPMessage,
    renderable: &std::collections::HashSet<&'static str>,
) -> Vec<Option<gst::Caps>> {
    const AUXILIARY: [&str; 3] = ["RTX", "RED", "ULPFEC"];
    offer
        .medias()
        .map(|media| {
            let media_kind = media.media()?.to_owned();
            // Browsers only send transport-wide feedback — the input to their fast
            // bandwidth ramp — when the answer negotiates its extension;
            // `a=rtcp-fb transport-cc` alone is not enough. The other one says
            // which colors a picture has.
            let extensions = [
                ("rtphdrexttwcc", TWCC_EXTENSION_URI),
                (crate::colors::NOTE, crate::colors::NOTE_URI),
            ];
            let extensions: Vec<_> = extensions
                .into_iter()
                .filter_map(|(element, uri)| Some((offered_extension(media, element, uri)?, uri)))
                .collect();
            let mut seen: Vec<String> = Vec::new();
            let mut codecs: Vec<gst::Structure> = Vec::new();
            let mut auxiliaries: Vec<gst::Structure> = Vec::new();
            for format in media.formats() {
                let Ok(payload_type) = format.parse::<i32>() else {
                    continue;
                };
                let Some(format_caps) = media.caps_from_media(payload_type) else {
                    continue;
                };
                let Some(rtp) = format_caps.structure(0) else {
                    continue;
                };
                let Ok(encoding) = rtp.get::<&str>("encoding-name") else {
                    continue;
                };
                let encoding = encoding.to_ascii_uppercase();
                let auxiliary = AUXILIARY.contains(&encoding.as_str());
                if seen.contains(&encoding)
                    || (!auxiliary && !renderable.contains(encoding.as_str()))
                {
                    continue;
                }
                let mut structure = gst::Structure::builder("application/x-rtp")
                    .field("media", &media_kind)
                    .field("encoding-name", &encoding);
                if let Ok(clock_rate) = rtp.get::<i32>("clock-rate") {
                    structure = structure.field("clock-rate", clock_rate);
                }
                for (id, uri) in extensions.iter().filter(|_| !auxiliary) {
                    structure = structure.field(format!("extmap-{id}"), *uri);
                }
                if auxiliary {
                    auxiliaries.push(structure.build());
                } else {
                    codecs.push(structure.build());
                }
                seen.push(encoding);
            }
            // Auxiliaries only make sense alongside a codec they can assist.
            if codecs.is_empty() {
                return None;
            }
            let mut caps = gst::Caps::new_empty();
            {
                let caps = caps.get_mut().expect("caps are not yet shared");
                for structure in codecs.into_iter().chain(auxiliaries) {
                    caps.append_structure(structure);
                }
            }
            Some(caps)
        })
        .collect()
}

// With no common codec, an unset preference lets webrtcbin answer with a
// system codec. Check the generated answer before committing or sending it.
fn advertises_unsupported_video(sdp: &str) -> bool {
    sdp.lines().any(|line| {
        line.starts_with("a=rtpmap:")
            && line.split_ascii_whitespace().nth(1).is_some_and(|codec| {
                codec.split('/').next().is_some_and(|name| {
                    ["H264", "H265", "HEVC"]
                        .iter()
                        .any(|blocked| name.eq_ignore_ascii_case(blocked))
                })
            })
    })
}

fn apply_codec_preferences(webrtc: &gst::Element, preferences: &[Option<gst::Caps>]) {
    for index in 0..i32::try_from(preferences.len()).unwrap_or(0) {
        let Some(transceiver) = webrtc
            .emit_by_name::<Option<gst_webrtc::WebRTCRTPTransceiver>>("get-transceiver", &[&index])
        else {
            break;
        };
        let mline = transceiver.property::<u32>("mlineindex");
        if let Some(Some(caps)) = preferences.get(mline as usize) {
            transceiver.set_property("codec-preferences", caps);
        }
    }
}

fn spawn_bus_thread(
    pipeline: &gst::Pipeline,
    webrtc: &gst::Element,
    shared: &Arc<Shared>,
    shutdown: &Arc<AtomicBool>,
) -> Result<JoinHandle<()>, PlaybackError> {
    let bus = pipeline
        .bus()
        .ok_or_else(|| PlaybackError::Start("the pipeline has no message bus".into()))?;
    let webrtc = webrtc.clone();
    let shared = Arc::clone(shared);
    let shutdown = Arc::clone(shutdown);
    std::thread::Builder::new()
        .name("clarity-media-bus".into())
        .spawn(move || {
            let mut last_stats = Instant::now();
            // Human descriptions from `missing-plugin` messages; they precede
            // the generic pipeline error and name what to install.
            let mut missing_plugins: Vec<String> = Vec::new();
            while !shutdown.load(Ordering::SeqCst) {
                if let Some(message) = bus.timed_pop(gst::ClockTime::from_mseconds(250)) {
                    use gst::MessageView;
                    match message.view() {
                        MessageView::Element(element) => {
                            if let Some(structure) = element.structure()
                                && structure.name() == "missing-plugin"
                                && let Ok(description) = structure.get::<String>("name")
                            {
                                missing_plugins.push(description);
                            }
                        }
                        // The presenter's goodbye arrives as an error of the
                        // data channel, and so does a connection that broke.
                        MessageView::Error(error) if is_within(message.src(), &webrtc) => {
                            tracing::info!(
                                error = %error.error(),
                                debug = ?error.debug(),
                                "the connection to the presenter is over"
                            );
                            report_connection(&shared, ConnectionState::Closed);
                        }
                        MessageView::Error(error) => {
                            let mut reason = format!("media pipeline error: {}", error.error());
                            if !missing_plugins.is_empty() {
                                reason.push_str(&format!(
                                    " (missing: {})",
                                    missing_plugins.join(", ")
                                ));
                            } else if let Some(debug) = error.debug() {
                                reason.push_str(&format!(" ({debug})"));
                            }
                            end(&shared, &reason);
                            return;
                        }
                        // Everything played here comes from the connection, so
                        // nothing but its end can end the streams.
                        MessageView::Eos(_) => {
                            report_connection(&shared, ConnectionState::Closed);
                        }
                        _ => {}
                    }
                }
                if last_stats.elapsed() >= STATS_INTERVAL {
                    last_stats = Instant::now();
                    request_stats(&webrtc, &shared);
                }
            }
        })
        .map_err(|error| PlaybackError::Start(error.to_string()))
}

fn request_stats(webrtc: &gst::Element, shared: &Arc<Shared>) {
    let shared = Arc::clone(shared);
    let queues = stats::queues(webrtc);
    let promise = gst::Promise::with_change_func(move |reply| {
        let Ok(Some(report)) = reply else {
            return;
        };
        let mut parsed = stats::parse_report(report, &queues);
        if let Some(decoder) = shared.opus.lock().expect("opus lock").upgrade() {
            parsed.audio.gaps = Some(shared.audio_gaps.load(Ordering::Relaxed));
            parsed.audio.decoded_buffers =
                Some(shared.decoded_audio_buffers.load(Ordering::Relaxed));
            let counters = decoder.property::<gst::Structure>("stats");
            parsed.audio.concealed_samples = stats::get_u64(&counters, "plc-num-samples");
        }
        let bitrate = parsed.bytes_received.and_then(|bytes| {
            let mut baseline = shared.stats_baseline.lock().expect("stats lock");
            let bitrate = stats::bitrate_kbps(baseline.as_ref(), bytes);
            *baseline = Some(StatsBaseline {
                at: Instant::now(),
                bytes_received: bytes,
            });
            bitrate
        });
        let size = *shared.video_size.lock().expect("format lock");
        // The measured frame rate: decoded frames since the previous report,
        // over the elapsed time. Honest by construction — a paused or stalled
        // stream reports zero rather than the negotiated nominal rate, and one
        // that nobody looks at reports none.
        let unseen = shared.frames.as_ref().is_some_and(|f| f.is_unseen());
        let frames = shared.frames_decoded.load(Ordering::Relaxed);
        let frames_per_second = {
            let mut baseline = shared.fps_baseline.lock().expect("fps lock");
            let fps = baseline.as_ref().and_then(|previous| {
                let elapsed = previous.at.elapsed().as_secs_f64();
                (elapsed > 0.0).then(|| frames.saturating_sub(previous.frames) as f64 / elapsed)
            });
            *baseline = Some(FpsBaseline {
                at: Instant::now(),
                frames,
            });
            fps.filter(|_| !unseen)
        };
        let _ = shared.events.send(PlaybackEvent::Stats(StreamStats {
            audio: parsed.audio,
            bitrate_kbps: bitrate,
            packets_lost: parsed.packets_lost,
            packets_received: parsed.packets_received,
            round_trip_ms: parsed.round_trip_ms,
            width: size.map(|(width, _)| width),
            height: size.map(|(_, height)| height),
            frames_per_second,
            codec: shared.codec.lock().expect("codec lock").clone(),
        }));
    });
    webrtc.emit_by_name::<()>("get-stats", &[&None::<gst::Pad>, &promise]);
}

/// Whether `object` is `element` or inside it. What fails outside of the
/// connection is what decodes and plays on this computer.
fn is_within(object: Option<&gst::Object>, element: &gst::Element) -> bool {
    std::iter::successors(object.cloned(), |object| object.parent())
        .any(|object| &object == element.upcast_ref::<gst::Object>())
}

fn report_connection(shared: &Shared, state: ConnectionState) {
    if shared.life.lock().expect("life lock").connection(state) {
        let _ = shared.events.send(PlaybackEvent::ConnectionState(state));
    }
}

fn end(shared: &Shared, reason: &str) {
    if shared.life.lock().expect("life lock").end() {
        let _ = shared.events.send(PlaybackEvent::Ended {
            reason: reason.to_owned(),
        });
    }
}

/// Initialize plugins once without opening a capture device or a room.
pub fn ensure_gstreamer() -> Result<(), PlaybackError> {
    static INIT: OnceLock<Result<(), String>> = OnceLock::new();
    crate::plugins::settled();
    INIT.get_or_init(|| {
        gst::init().map_err(|error| error.to_string())?;
        // Registered once, here, rather than as part of a plugin: the
        // OnceLock guarantees this body runs at most once even if
        // `ensure_gstreamer` is called from many places concurrently.
        crate::gcc::register().map_err(|error| error.to_string())
    })
    .clone()
    .map_err(PlaybackError::Init)
}

/// What a new session of this peer expects, in bit/s.
#[cfg(test)]
pub(crate) fn expected_bandwidth(webrtc: &gst::Element) -> f64 {
    let session = gst::ElementFactory::make("rtpsession").build().unwrap();
    let peer = webrtc.downcast_ref::<gst::Bin>().unwrap();
    peer.add(&session).unwrap();
    session.property("bandwidth")
}

#[cfg(test)]
mod tests {
    use super::*;

    const OFFER: &str = "v=0\r\n\
        o=- 0 0 IN IP4 127.0.0.1\r\n\
        s=-\r\n\
        t=0 0\r\n\
        m=video 9 UDP/TLS/RTP/SAVPF 45 98 96 97\r\n\
        a=rtpmap:45 AV1/90000\r\n\
        a=rtpmap:98 VP9/90000\r\n\
        a=rtpmap:96 VP8/90000\r\n\
        a=rtpmap:97 rtx/90000\r\n\
        m=audio 9 UDP/TLS/RTP/SAVPF 111\r\n\
        a=rtpmap:111 opus/48000/2\r\n";

    fn encodings(caps: &gst::Caps) -> Vec<String> {
        caps.iter()
            .map(|s| s.get::<&str>("encoding-name").expect("has encoding").into())
            .collect()
    }

    #[test]
    fn a_life_reports_its_connection_until_that_closes_and_each_end_once() {
        let mut life = Life::default();
        assert!(life.connection(ConnectionState::Connected));
        assert!(life.connection(ConnectionState::Failed));
        assert!(life.connection(ConnectionState::Closed));
        assert_eq!(life, Life::Closed);
        assert!(!life.connection(ConnectionState::Closed), "the same end");
        assert!(!life.connection(ConnectionState::Failed), "an echo of it");
        assert!(life.end(), "what plays here can still fail");
        assert!(!life.end());
        assert!(!life.connection(ConnectionState::Closed));
        assert_eq!(life, Life::Ended);

        let mut life = Life::Open;
        assert!(life.end());
        assert_eq!(life, Life::Ended);
    }

    /// Before, a browser that closed its side ended the session here with
    /// "the video stopped working on this computer".
    #[tokio::test]
    async fn a_connection_that_breaks_is_closed_and_only_a_broken_player_ends() {
        let Ok((playback, mut events)) = Playback::start(PlaybackConfig {
            ice: IceConfiguration {
                expires_at: "2026-01-01T00:00:00Z".into(),
                ice_servers: vec![],
            },
            force_relay: false,
            frames: None,
            native: None,
            audio_samples: None,
        }) else {
            // A machine without the media runtime cannot run this test.
            return;
        };
        let mut next = async || {
            let event = tokio::time::timeout(Duration::from_secs(10), async {
                loop {
                    let event = events.recv().await.expect("playback stays");
                    if matches!(
                        event,
                        PlaybackEvent::ConnectionState(_) | PlaybackEvent::Ended { .. }
                    ) {
                        break event;
                    }
                }
            });
            event.await.expect("the end is reported")
        };
        let inside = playback
            .webrtc
            .downcast_ref::<gst::Bin>()
            .and_then(|bin| bin.children().into_iter().next())
            .expect("the connection has parts");
        gst::element_error!(
            inside,
            gst::ResourceError::Write,
            ("simulated: SCTP association went into error state")
        );
        let closed = PlaybackEvent::ConnectionState(ConnectionState::Closed);
        assert_eq!(next().await, closed);

        // The streams end with it, which is no news. A window that is closed is.
        let bus = playback.pipeline.bus().expect("a bus");
        let _ = bus.post(gst::message::Eos::builder().src(&playback.pipeline).build());
        let sink = gst::ElementFactory::make("fakesink").build().expect("sink");
        playback.pipeline.add(&sink).expect("the sink is added");
        gst::element_error!(
            sink,
            gst::ResourceError::NotFound,
            ("the window was closed")
        );
        let PlaybackEvent::Ended { reason } = next().await else {
            panic!("the end of the streams was reported again");
        };
        assert!(reason.contains("the window was closed"), "{reason}");
        playback.close();
    }

    #[test]
    fn a_room_holds_no_request_for_a_picture_back() {
        let (playback, _events) = Playback::start(PlaybackConfig {
            ice: IceConfiguration {
                expires_at: "2026-01-01T00:00:00Z".into(),
                ice_servers: vec![],
            },
            force_relay: false,
            frames: Some(FrameSink::default()),
            native: None,
            audio_samples: None,
        })
        .unwrap();
        assert!(expected_bandwidth(&playback.webrtc) > 1e7);
        playback.close();
    }

    fn frame(value: u8) -> VideoFrame {
        VideoFrame {
            width: 1,
            height: 1,
            data: vec![value; 4].into(),
        }
    }

    #[test]
    fn a_frame_wakes_its_reader_once_until_the_reader_takes_it() {
        let slot = FrameSink::default();
        let wakes = Arc::new(AtomicU64::new(0));
        let count = || wakes.load(Ordering::Relaxed);
        slot.put(frame(1));
        let counter = wakes.clone();
        slot.wake_with(move || {
            counter.fetch_add(1, Ordering::Relaxed);
        });
        // The first look comes after this and finds the frame that is there.
        slot.put(frame(2));
        assert_eq!(count(), 0);
        assert_eq!(*slot.take().unwrap().data, [2; 4]);
        for value in 3..6 {
            slot.put(frame(value));
        }
        assert_eq!(count(), 1, "nobody took the frame in between");
        assert_eq!(*slot.take().unwrap().data, [5; 4]);
        slot.put(frame(6));
        assert_eq!(count(), 2);
    }

    #[test]
    fn a_picture_that_nobody_took_for_two_seconds_is_unseen_until_somebody_looks() {
        let start = Instant::now();
        let at = |ms| start + Duration::from_millis(ms);
        let mut look = Look::default();
        assert!(look.frame(frame(1), at(0)));
        assert!(!look.frame(frame(2), at(1999)));
        let (seen, _) = look.look();
        assert_eq!(*seen.unwrap().data, [2; 4], "just in time");
        assert!(look.frame(frame(3), at(2000)));
        assert!(!look.frame(frame(4), at(3999)));
        assert!(matches!(look, Look::Unread(..)));
        assert!(!look.frame(frame(5), at(4000)));
        let Look::Unseen(_, back) = &mut look else {
            panic!("nobody looks any more");
        };
        *back = Some(Box::new(|| {}));
        // One that was in the decoder until now.
        assert!(!look.frame(frame(6), at(4001)));
        let (seen, back) = look.look();
        assert_eq!(*seen.unwrap().data, [6; 4]);
        assert!(back.is_some());
        assert!(matches!(look.look(), (None, None)));
        assert!(look.frame(frame(7), at(9000)), "it wakes the reader again");
    }

    #[test]
    fn what_the_engine_left_runs_once_when_somebody_looks_and_not_for_a_discarded_picture() {
        let slot = FrameSink::default();
        let runs = Arc::new(AtomicU64::new(0));
        let count = || runs.load(Ordering::Relaxed);
        let leave = || {
            let runs = runs.clone();
            slot.when_seen(move || {
                runs.fetch_add(1, Ordering::Relaxed);
            });
        };
        let hide = || *slot.state() = Look::Unseen(frame(1), None);
        leave();
        assert_eq!(count(), 1, "somebody looks already");
        hide();
        leave();
        assert!(slot.is_unseen());
        slot.clear();
        assert!(!slot.is_unseen() && !slot.is_unread());
        assert_eq!(count(), 1);
        hide();
        leave();
        assert!(slot.take().is_some());
        assert_eq!(count(), 2);
        assert!(slot.take().is_none());
        assert_eq!(count(), 2);
    }

    /// A look asks at once, because a still screen sends hardly anything. After a pause nothing is
    /// left of what a look would do, and the next packet asks.
    #[test]
    fn a_room_asks_for_a_whole_frame_after_a_look_and_after_a_pause() {
        ensure_gstreamer().unwrap();
        let counter = || Arc::new(AtomicU64::new(0));
        let (decoded, asked) = (counter(), counter());
        let count = decoded.clone();
        let input = gst::Pad::builder(gst::PadDirection::Sink)
            .chain_function(move |_, _, _| {
                count.fetch_add(1, Ordering::Relaxed);
                Ok(gst::FlowSuccess::Ok)
            })
            .build();
        let count = asked.clone();
        let output = gst::Pad::builder(gst::PadDirection::Src)
            .event_function(move |_, _, event| {
                if event
                    .structure()
                    .is_some_and(|s| s.name() == "GstForceKeyUnit")
                {
                    count.fetch_add(1, Ordering::Relaxed);
                }
                true
            })
            .build();
        output.link(&input).unwrap();
        input.set_active(true).unwrap();
        output.set_active(true).unwrap();
        output.push_event(gst::event::StreamStart::new("video"));
        let caps = gst::Caps::new_empty_simple("video/x-vp8");
        output.push_event(gst::event::Caps::new(&caps));
        let time = gst::FormattedSegment::<gst::ClockTime>::new();
        output.push_event(gst::event::Segment::new(&time));

        // Each packet holds a frame here, so one pad stands for both ends of the depayloader.
        let frames = FrameSink::default();
        let pictures = Pictures::new(repair::PATIENCE);
        pictures.watch(&input, Some(frames.clone()));
        pictures.guard(&input);
        let requests = || asked.swap(0, Ordering::Relaxed);
        let decodes = |whole: bool| {
            // A single buffer must pass both the RTP probe and VP8 header check.
            // The sequence and timestamp bytes encode the sync word and 320x240.
            let mut frame =
                gst::Buffer::from_slice([128u8, 96, 0, 0x9d, 1, 0x2a, 64, 1, 240, 0, 0, 1]);
            if !whole {
                let frame = frame.get_mut().unwrap();
                frame.set_flags(gst::BufferFlags::DELTA_UNIT);
            }
            output.push(frame).unwrap();
            decoded.swap(0, Ordering::Relaxed) == 1
        };
        assert!(decodes(true) && decodes(false));
        for pause in [false, true] {
            *frames.state() = Look::Unseen(frame(1), None);
            assert!(!decodes(true));
            if pause {
                frames.clear();
                assert_eq!(requests(), 0);
                assert!(!decodes(false));
            } else {
                assert_eq!(requests(), 0);
                frames.take();
            }
            assert_eq!(requests(), 1);
            assert!(!decodes(false));
            assert!(decodes(true) && decodes(false));
        }
    }

    /// A look asks at once, because a still screen sends hardly anything. After a pause nothing is
    /// left of what a look would do.
    #[test]
    fn a_picture_that_moved_wakes_only_its_new_reader() {
        let slot = FrameSink::default();
        let wakes: Arc<Mutex<Vec<&str>>> = Arc::default();
        for reader in ["app", "own window", "app again"] {
            let seen = wakes.clone();
            slot.wake_with(move || seen.lock().unwrap().push(reader));
            slot.take();
            slot.put(frame(0));
        }
        assert_eq!(*wakes.lock().unwrap(), ["app", "own window", "app again"]);
    }

    #[test]
    fn a_frame_stays_in_the_memory_of_the_pipeline() {
        ensure_gstreamer().unwrap();
        let buffer = gst::Buffer::from_slice(vec![7_u8; 2 * 3 * 4]);
        let place = buffer.map_readable().unwrap().as_ptr();
        let caps = gst::Caps::builder("video/x-raw")
            .field("format", "RGBA")
            .field("width", 2)
            .field("height", 3)
            .build();
        let sample = gst::Sample::builder().buffer(&buffer).caps(&caps).build();
        let frame = frame_from_sample(&sample).unwrap();
        drop((sample, buffer));
        assert_eq!((frame.width, frame.height), (2, 3));
        assert_eq!(frame.data.as_ptr(), place);
        assert_eq!(*frame.data, [7; 24]);
    }

    #[test]
    fn preferences_follow_the_offer_order_and_drop_unrenderable_codecs() {
        if ensure_gstreamer().is_err() {
            return;
        }
        let offer = gst_sdp::SDPMessage::parse_buffer(OFFER.as_bytes()).expect("offer parses");

        // Everything renderable: the presenter's AV1-first order is preserved.
        let all = ["AV1", "VP9", "VP8", "OPUS"].into_iter().collect();
        let preferences = preferences_from_offer(&offer, &all);
        assert_eq!(preferences.len(), 2);
        assert_eq!(
            encodings(preferences[0].as_ref().expect("video caps")),
            ["AV1", "VP9", "VP8", "RTX"]
        );
        assert_eq!(
            encodings(preferences[1].as_ref().expect("audio caps")),
            ["OPUS"]
        );

        // AV1 unrenderable: it is filtered out, the rest keep the offer order.
        let without_av1 = ["VP9", "VP8", "OPUS"].into_iter().collect();
        let preferences = preferences_from_offer(&offer, &without_av1);
        assert_eq!(
            encodings(preferences[0].as_ref().expect("video caps")),
            ["VP9", "VP8", "RTX"]
        );

        // Nothing renderable on an m-line: no preference is imposed at all.
        let audio_only = ["OPUS"].into_iter().collect();
        let preferences = preferences_from_offer(&offer, &audio_only);
        assert!(preferences[0].is_none());
        assert!(preferences[1].is_some());
    }

    #[test]
    fn system_codec_fallback_rejects_h264_and_hevc() {
        assert!(advertises_unsupported_video(
            "m=video 9 RTP/AVP 102\r\na=rtpmap:102 h264/90000\r\n"
        ));
        assert!(advertises_unsupported_video("a=rtpmap:103 H265/90000\r\n"));
        assert!(advertises_unsupported_video("a=rtpmap:104 hevc/90000\r\n"));
        assert!(!advertises_unsupported_video("a=rtpmap:102 AV1/90000\r\n"));
    }

    #[test]
    fn chat_sent_before_the_channel_opens_flushes_in_order_on_open() {
        let mut link = ChatLink::<u32>::default();
        assert_eq!(link.send("first"), None);
        assert_eq!(link.send("second"), None);
        assert_eq!(link.opened(7), ["first", "second"]);
        assert_eq!(link, ChatLink::Open(7));
        assert_eq!(link.send("third"), Some(7), "sent at once once open");
        assert!(link.opened(7).is_empty(), "a second open flushes nothing");
    }

    /// The race this closes: a message sent while the channel opened could
    /// see it not yet open, miss the flush, and be queued after it, where
    /// nothing would ever drain it. With one state every send lands on one
    /// side of the transition.
    #[test]
    fn a_message_sent_around_the_open_is_never_stranded() {
        let mut queued_first = ChatLink::<u32>::default();
        assert_eq!(queued_first.send("racing"), None);
        assert_eq!(queued_first.opened(1), ["racing"]);

        let mut opened_first = ChatLink::<u32>::default();
        assert!(opened_first.opened(1).is_empty());
        assert_eq!(opened_first.send("racing"), Some(1));
    }

    #[test]
    fn the_chat_queue_is_bounded_and_keeps_the_newest() {
        let mut link = ChatLink::<u32>::default();
        for index in 0..CHAT_MAX_QUEUED_MESSAGES + 3 {
            link.send(&index.to_string());
        }
        let flushed = link.opened(1);
        assert_eq!(flushed.len(), CHAT_MAX_QUEUED_MESSAGES);
        assert_eq!(flushed[0], "3", "the oldest went first");
    }

    #[test]
    fn a_closed_chat_link_drops_messages_until_a_channel_opens() {
        let mut link = ChatLink::<u32>::default();
        link.opened(1);
        link.closed(&2);
        assert_eq!(
            link,
            ChatLink::Open(1),
            "another channel closing changes nothing"
        );
        link.closed(&1);
        assert_eq!(link, ChatLink::Closed);
        assert_eq!(link.send("late"), None);
        assert_eq!(
            link,
            ChatLink::Closed,
            "nothing queues behind a closed link"
        );
        assert!(link.opened(3).is_empty());
        assert_eq!(link.send("again"), Some(3));
    }

    /// The race this closes: a level set while the audio sink attached could
    /// be read before it was stored and the element stored after, losing it.
    #[test]
    fn a_volume_set_before_or_after_the_sink_attaches_applies() {
        if ensure_gstreamer().is_err() {
            return;
        }
        let element = || {
            gst::ElementFactory::make("volume")
                .build()
                .expect("volume is available")
        };
        let mut volume = Volume {
            level: 1.0,
            element: None,
        };
        volume.set(0.25);
        let early = element();
        volume.attach(early.clone());
        assert_eq!(early.property::<f64>("volume"), 0.25);
        volume.set(0.5);
        assert_eq!(early.property::<f64>("volume"), 0.5);
    }
}
