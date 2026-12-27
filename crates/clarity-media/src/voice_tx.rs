//! Group publisher with independently gated microphone and screen capture.
mod screen;
pub(crate) use screen::sound_source;
pub use screen::{
    ScreenEncoder, ScreenEncoding, ScreenSender, ScreenSource, ScreenTracks, SoundChange,
};
pub(crate) mod rate;
use crate::voice_sdp::{self, Endpoint};
use crate::{VoiceProcessing, broadcast::CandidateQueue, ice::ice_endpoints, repair::Again};
use clarity_protocol::IceConfiguration;
use gstreamer::{self as gst, prelude::*};
use gstreamer_sdp::SDPMessage;
use gstreamer_webrtc::{self as rtc, WebRTCSessionDescription};
use std::{
    sync::{Arc, Mutex, Weak},
    time::{Duration, Instant},
};
use tokio::sync::mpsc;

#[derive(Clone, PartialEq, Eq)]
pub enum VoiceInput {
    Microphone {
        device: Option<crate::AudioDevice>,
        processing: VoiceProcessing,
    },
    Test(VoiceProcessing),
}

impl VoiceInput {
    pub const DEFAULT: Self = Self::Microphone {
        device: None,
        processing: VoiceProcessing::OFF,
    };
    pub const TEST: Self = Self::Test(VoiceProcessing::OFF);

    /// As far as this computer can do it.
    pub(crate) fn processing(&self) -> VoiceProcessing {
        match self {
            Self::Microphone { processing, .. } | Self::Test(processing) => {
                processing.within(VoiceProcessing::available())
            }
        }
    }

    fn same_source(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Microphone { device: a, .. }, Self::Microphone { device: b, .. }) => a == b,
            (Self::Test(_), Self::Test(_)) => true,
            _ => false,
        }
    }

    pub(crate) fn source(&self) -> &'static str {
        match self {
            Self::Test(_) => "audiotestsrc is-live=true volume=0.15",
            _ if cfg!(windows) => "wasapi2src low-latency=true",
            _ => "pulsesrc",
        }
    }

    pub(crate) fn configure(&self, source: &gst::Element) -> Result<(), ()> {
        if let Self::Microphone {
            device: Some(device),
            ..
        } = self
        {
            device.apply(source)?;
        }
        Ok(())
    }
}

pub enum VoiceTxEvent {
    Connected,
    TransportLost,
    Candidate {
        line: u32,
        value: String,
    },
    /// This person speaks, and the others can hear it.
    Speech {
        at: Instant,
    },
    /// The open microphone failed or was unplugged. It is silent, and the
    /// caller stops it unless another one runs by now.
    InputLost,
    Failed,
}

/// Nothing to hear, but the sender can be negotiated with it.
const SILENCE: &str = "audiotestsrc is-live=true wave=silence";

/// One publisher created on explicit unmute or share. Each has its own ICE queue and event
/// stream so a retired microphone cannot report candidates into a new call.
pub struct VoicePublisher {
    shared_teardown: Option<Arc<Mutex<()>>>,
    rate: rate::Controller,
    capture: Arc<Capture>,
    peer: gst::Element,
    source: Mutex<Source>,
    candidates: Mutex<CandidateQueue>,
}

/// The microphone that was chosen, and the element in its place.
///
/// - Dormant: silence stands in for it. A screen-first publisher negotiates
///   with that, and a microphone chosen during the call starts here.
/// - Configured: it is installed. Muting stops its element without replacing
///   the negotiated RTP sender.
///
/// An explicit resume installs the chosen microphone and becomes Configured.
/// If it cannot start, the silence comes back and it stays Dormant, so a later
/// resume can try again. Choosing another one makes it Dormant again. The same
/// one with other processing stays as it is. CaptureGate failure retires either
/// state permanently.
enum Source<E = gst::Element> {
    Dormant { silence: E, input: VoiceInput },
    Configured { source: E, input: VoiceInput },
}

impl<E> Source<E> {
    /// The silence to replace and the input to replace it with.
    fn requested(&self) -> Option<(&E, &VoiceInput)> {
        match self {
            Self::Dormant { silence, input } => Some((silence, input)),
            Self::Configured { .. } => None,
        }
    }

    /// Only Dormant accepts an element for its microphone.
    fn installed(&mut self, source: E) -> bool {
        let Self::Dormant { input, .. } = self else {
            return false;
        };
        let input = input.clone();
        *self = Self::Configured { source, input };
        true
    }

    /// Returns the element of the microphone that has to go, if there is one.
    fn choose(&mut self, next: VoiceInput, silence: impl FnOnce() -> E) -> Option<E> {
        match self {
            Self::Configured { input, .. } if !input.same_source(&next) => {
                let dormant = Self::Dormant {
                    silence: silence(),
                    input: next,
                };
                match std::mem::replace(self, dormant) {
                    Self::Configured { source, .. } => Some(source),
                    Self::Dormant { .. } => None,
                }
            }
            Self::Dormant { input, .. } | Self::Configured { input, .. } => {
                *input = next;
                None
            }
        }
    }

    fn element(&self) -> &E {
        match self {
            Self::Dormant { silence, .. } => silence,
            Self::Configured { source, .. } => source,
        }
    }

    fn input(&self) -> &VoiceInput {
        match self {
            Self::Dormant { input, .. } | Self::Configured { input, .. } => input,
        }
    }
}

/// Put one stopped source in front of the queue in place of another. Locked,
/// so the new one starts only when asked to.
fn swap_source(bin: &gst::Bin, old: &gst::Element, new: &gst::Element) -> Result<(), ()> {
    let queue = bin.by_name("input_queue").ok_or(())?;
    old.set_locked_state(true);
    old.set_state(gst::State::Null).map_err(|_| ())?;
    if old.parent().is_some() {
        old.unlink(&queue);
        bin.remove(old).map_err(|_| ())?;
    }
    new.set_locked_state(true);
    bin.add(new).map_err(|_| ())?;
    new.link(&queue).map_err(|_| ())
}

/// Put another element between the microphone and its gain. Nothing may pass
/// meanwhile.
fn swap_processing(bin: &gst::Bin, description: &str) -> Option<()> {
    let next = gst::parse::launch(description).ok()?;
    let old = bin.by_name("processing")?;
    let (sink, src) = (old.static_pad("sink")?, old.static_pad("src")?);
    let (before, after) = (sink.peer()?, src.peer()?);
    before.unlink(&sink).ok()?;
    src.unlink(&after).ok()?;
    let _ = old.set_state(gst::State::Null);
    bin.remove(&old).ok()?;
    bin.add(&next).ok()?;
    before.link(&next.static_pad("sink")?).ok()?;
    next.static_pad("src")?.link(&after).ok()?;
    next.sync_state_with_parent().ok()
}

/// The outcome of asking a publisher for its microphone. Ready has it running,
/// and never opens the gate by itself. InputFailed could not start it, the
/// first time, after a mute or after another choice, but kept the publisher and
/// any screen share, so another attempt is allowed. Failed means the publisher
/// is retired.
#[derive(Debug, PartialEq, Eq)]
#[must_use]
pub enum Resumed {
    Ready,
    InputFailed,
    Failed,
}

/// What an error of the microphone's own element means. Any other error in
/// this publisher is not for this to judge.
///
/// - Idle: there was no microphone yet.
/// - Opening: an error refuses this attempt and moves to Refused.
/// - Refused: more errors of the same attempt add nothing.
/// - Running: an error means the microphone is lost. That is reported once and
///   moves to Stopped.
/// - Stopped: it was stopped, replaced or lost. What it still says while it
///   closes means nothing.
///
/// Opening another one starts over from any state.
#[derive(Default, Debug, PartialEq, Eq)]
enum Watch<E = gst::Object> {
    #[default]
    Idle,
    Opening(E),
    Refused(E),
    Running(E),
    Stopped(E),
}

#[derive(Debug, PartialEq, Eq)]
enum Complaint {
    Meaningless,
    Lost,
}

impl<E: PartialEq> Watch<E> {
    /// None if the error comes from something else.
    fn error(&mut self, source: &E) -> Option<Complaint> {
        let (next, complaint) = match std::mem::take(self) {
            Self::Opening(e) if e == *source => (Self::Refused(e), Some(Complaint::Meaningless)),
            Self::Running(e) if e == *source => (Self::Stopped(e), Some(Complaint::Lost)),
            Self::Refused(e) if e == *source => (Self::Refused(e), Some(Complaint::Meaningless)),
            Self::Stopped(e) if e == *source => (Self::Stopped(e), Some(Complaint::Meaningless)),
            other => (other, None),
        };
        *self = next;
        complaint
    }

    /// The attempt is over. True if nothing went wrong and it runs now.
    fn opened(&mut self, started: bool) -> bool {
        let (next, runs) = match std::mem::take(self) {
            Self::Opening(e) if started => (Self::Running(e), true),
            Self::Opening(e) | Self::Refused(e) => (Self::Stopped(e), false),
            other => (other, false),
        };
        *self = next;
        runs
    }

    /// True if it ran until now.
    fn stop(&mut self) -> bool {
        let ran = matches!(self, Self::Running(_));
        *self = match std::mem::take(self) {
            Self::Opening(e) | Self::Refused(e) | Self::Running(e) | Self::Stopped(e) => {
                Self::Stopped(e)
            }
            Self::Idle => Self::Idle,
        };
        ran
    }
}

/// Silent starts muted. Only an explicit open can enter Open. Silence
/// returns to Silent without interrupting screen sharing, and so does a lost
/// microphone. Failure or retirement permanently closes microphone, screen and
/// application audio together. Late permissions, answers and resumes cannot
/// reopen them.
#[derive(Default, Debug, PartialEq, Eq)]
enum CaptureGate {
    #[default]
    Silent,
    Open,
    Failed,
}

impl CaptureGate {
    fn set(&mut self, next: Self) -> bool {
        if *self == Self::Failed {
            return false;
        }
        *self = next;
        true
    }
}

struct Capture {
    gain: gst::Element,
    gate: Mutex<CaptureGate>,
    bin: gst::Bin,
    failures: mpsc::UnboundedSender<VoiceTxEvent>,
    screens: Mutex<Vec<Weak<screen::Branch>>>,
    /// Packets that are sent again are part of the rate of the newest screen.
    screen_rate: Mutex<Option<screen::Rate>>,
    again: Arc<Again>,
    watch: Mutex<Watch>,
    /// What the microphone's sound should go through, until it does.
    processing: Arc<Mutex<Option<VoiceProcessing>>>,
    /// Hears what the speakers play.
    reference: Option<String>,
}

impl Capture {
    fn change(&self, next: CaptureGate) -> bool {
        let mut gate = self.gate.lock().expect("microphone gate");
        if !gate.set(next) {
            return false;
        }
        self.gain.set_property("mute", *gate != CaptureGate::Open);
        if *gate == CaptureGate::Failed {
            let screens = self.screens.lock().expect("screen branches");
            for branch in screens.iter().filter_map(Weak::upgrade) {
                branch.close();
            }
        }
        true
    }

    // Screen encoders share the transport, but their failures belong only
    // to the branch that posted them. Retired branches cannot stop a new one.
    fn bus_error(&self, message: &gst::MessageRef) {
        let complaint = message
            .src()
            .and_then(|src| self.watch.lock().expect("input watch").error(src));
        match complaint {
            Some(Complaint::Meaningless) => return,
            Some(Complaint::Lost) => {
                // Its own thread says so, which cannot stop it. The caller does.
                if self.change(CaptureGate::Silent) {
                    let _ = self.failures.send(VoiceTxEvent::InputLost);
                }
                return;
            }
            None => {}
        }
        if let Some(src) = message.src()
            && self
                .screens
                .lock()
                .expect("screen branches")
                .iter()
                .filter_map(Weak::upgrade)
                .any(|branch| branch.report(src))
        {
            return;
        }
        self.fail();
    }

    fn watch(&self, change: impl FnOnce(&mut Watch) -> bool) -> bool {
        change(&mut self.watch.lock().expect("input watch"))
    }

    fn open(&self, source: &gst::Element) {
        *self.watch.lock().expect("input watch") = Watch::Opening(source.clone().upcast());
    }

    fn entry(&self) -> Option<gst::Pad> {
        self.bin.by_name("input_queue")?.static_pad("sink")
    }

    /// The encoder keeps sound that does not fill a packet yet. Once a
    /// microphone stopped, that has to leave right away. Together with the
    /// next words it would tell listeners that all of them come late.
    fn send_rest(&self) {
        if let Some(entry) = self.entry()
            && let Some(segment) = entry.sticky_event::<gst::event::Segment>(0)
        {
            // Whatever belongs to the one before it is finished first.
            let _ = entry.send_event(gst::event::Segment::new(segment.segment()));
        }
    }

    /// Start a linked source. Its errors only refuse this attempt.
    fn start(&self, source: &gst::Element) -> bool {
        self.open(source);
        source.set_locked_state(false);
        let started = source.sync_state_with_parent().is_ok();
        self.watch(|watch| watch.opened(started))
    }

    /// Put the microphone's sound through this from the next buffer on. The
    /// microphone stays open, and the newest wish wins.
    fn process(&self, wanted: VoiceProcessing) {
        let Some(pad) = self
            .bin
            .by_name("input_queue")
            .and_then(|queue| queue.static_pad("src"))
        else {
            return;
        };
        *self.processing.lock().expect("voice processing") = Some(wanted);
        let (bin, processing) = (self.bin.downgrade(), self.processing.clone());
        let reference = self.reference.clone();
        pad.add_probe(gst::PadProbeType::IDLE, move |_, _| {
            // The microphone's thread and the caller's can both get here. The
            // second one waits, or both would take the same elements apart.
            let mut newest = processing.lock().expect("voice processing");
            if let Some(wanted) = newest.take()
                && let Some(bin) = bin.upgrade()
                && swap_processing(&bin, &wanted.element(reference.as_deref())).is_none()
            {
                tracing::warn!("a microphone keeps its earlier processing");
            }
            gst::PadProbeReturn::Remove
        });
    }

    /// Start the requested input in place of the silence. Its errors end
    /// only this attempt, which then puts the silence back.
    fn try_input(
        &self,
        silence: &gst::Element,
        input: &VoiceInput,
    ) -> Result<gst::Element, Resumed> {
        let source = gst::parse::launch(input.source()).map_err(|_| Resumed::InputFailed)?;
        input
            .configure(&source)
            .map_err(|()| Resumed::InputFailed)?;
        self.open(&source);
        let started = swap_source(&self.bin, silence, &source).is_ok() && {
            source.set_locked_state(false);
            source.sync_state_with_parent().is_ok()
        };
        if self.watch(|watch| watch.opened(started)) {
            return Ok(source);
        }
        // Stopping it can report more errors, which mean nothing any more.
        let restored = swap_source(&self.bin, &source, silence);
        Err(if restored.is_ok() {
            Resumed::InputFailed
        } else {
            Resumed::Failed
        })
    }

    fn fail(&self) {
        if self.change(CaptureGate::Failed) {
            let _ = self.failures.send(VoiceTxEvent::Failed);
        }
    }
}

/// The shared bus belongs to playback. Forward capture failures only to
/// the owner of this bin, even if an old sender is still tearing down.
#[derive(Clone)]
pub(crate) struct Echo {
    pub(crate) name: String,
    // Only background workers take this lock. Removing the capture bin
    // must not race the parent pipeline's transition to Null.
    pub(crate) teardown: Arc<Mutex<()>>,
    publisher: Arc<Mutex<Weak<Capture>>>,
}

impl Echo {
    pub(crate) fn new() -> Self {
        use std::sync::atomic::{AtomicU64, Ordering};
        static NEXT: AtomicU64 = AtomicU64::new(1);
        Self {
            name: format!("clarity_echo_{}", NEXT.fetch_add(1, Ordering::Relaxed)),
            teardown: Default::default(),
            publisher: Default::default(),
        }
    }

    /// Dropping a publisher finishes on a background worker, which can wait
    /// seconds for ICE. Until then its capture keeps the echo probe.
    pub(crate) async fn released(&self, limit: Duration) {
        let _ = tokio::time::timeout(limit, async {
            while self.publisher.lock().expect("capture").strong_count() > 0 {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await;
    }

    pub(crate) fn forward(&self, message: &gst::MessageRef) -> bool {
        if let Some(owner) = self.publisher.lock().expect("capture").upgrade()
            && let Some(src) = message.src()
            && (src == owner.bin.upcast_ref::<gst::Object>() || src.has_as_ancestor(&owner.bin))
        {
            owner.bus_error(message);
            return true;
        }
        false
    }
}

const START_ERROR: &str = "Voice capture unavailable";
const SDP_ERROR: &str = "Voice negotiation failed";

impl VoicePublisher {
    /// Before offering a group publisher, gate its RTP by the current
    /// viewer plan. SDP and ICE still negotiate the standby SFU transport.
    pub fn peer_outputs(&self) -> Result<crate::PeerOutputs, String> {
        crate::PeerOutputs::install(&self.peer)
    }

    pub fn new(
        ice: &IceConfiguration,
        input: VoiceInput,
    ) -> Result<(Self, mpsc::UnboundedReceiver<VoiceTxEvent>), String> {
        let pair = Self::new_gated(ice, input)?;
        if !pair.0.open_gain() {
            return Err(START_ERROR.into());
        }
        Ok(pair)
    }

    /// Negotiate with silent buffers until the caller confirms that the
    /// original capture permission is still live.
    pub fn new_gated(
        ice: &IceConfiguration,
        input: VoiceInput,
    ) -> Result<(Self, mpsc::UnboundedReceiver<VoiceTxEvent>), String> {
        Self::build(ice, input, false, None, false)
    }

    pub(crate) fn build(
        ice: &IceConfiguration,
        input: VoiceInput,
        force_relay: bool,
        shared: Option<(&gst::Pipeline, &Echo)>,
        dormant: bool,
    ) -> Result<(Self, mpsc::UnboundedReceiver<VoiceTxEvent>), String> {
        crate::ensure_gstreamer().map_err(|_| START_ERROR)?;
        let source = if dormant { SILENCE } else { input.source() };
        let chain = input
            .processing()
            .capture_chain(shared.map(|(_, echo)| echo.name.as_str()));
        // RFC 7587 requires a two-channel rtpmap even for a mono input.
        // Isolate source shutdown from a blocked WebRTC sink during negotiation.
        let description = format!(
            "webrtcbin name=peer bundle-policy=max-bundle \
             {source} name=input ! queue name=input_queue max-size-buffers=2 leaky=downstream \
             ! {chain} \
             ! volume name=gain ! tee name=spoken ! opusenc name=voice_encoder audio-type=voice inband-fec=true packet-loss-percentage=10 dtx=true \
             ! rtpopuspay name=voice_pay pt=111 ! application/x-rtp,media=audio,encoding-name=OPUS,clock-rate=48000,encoding-params=(string)2,payload=111 \
             ! peer.sink_0 \
             spoken. ! {}",
            crate::voice_speech::capture()
        );
        let pipeline = if shared.is_some() {
            gst::parse::bin_from_description(&description, false).map_err(|_| START_ERROR)?
        } else {
            let standalone = gst::parse::launch(&description)
                .map_err(|_| START_ERROR)?
                .downcast::<gst::Pipeline>()
                .map_err(|_| START_ERROR)?;
            standalone.use_clock(Some(&gst::SystemClock::obtain()));
            standalone.upcast::<gst::Bin>()
        };
        // A leaky queue still serializes allocation queries behind RTP.
        // Before the answer arrives that can leave the source waiting on
        // webrtcbin while mute waits for the source task to stop. Raw mic
        // audio needs no downstream pool. Answer with the default allocator.
        pipeline
            .by_name("input_queue")
            .and_then(|queue| queue.static_pad("sink"))
            .and_then(|pad| {
                pad.add_probe(gst::PadProbeType::QUERY_DOWNSTREAM, |_, info| {
                    if info
                        .query()
                        .is_some_and(|q| matches!(q.view(), gst::QueryView::Allocation(_)))
                    {
                        gst::PadProbeReturn::Handled
                    } else {
                        gst::PadProbeReturn::Ok
                    }
                })?;
                // A microphone that fails says its stream is over. The
                // sender's is not, because another one can take its place.
                pad.add_probe(gst::PadProbeType::EVENT_DOWNSTREAM, |_, info| {
                    if info
                        .event()
                        .is_some_and(|e| e.type_() == gst::EventType::Eos)
                    {
                        // The Rust probe consumes this event. Returning Drop
                        // makes GStreamer 1.22 unref the cleared event again.
                        gst::PadProbeReturn::Handled
                    } else {
                        gst::PadProbeReturn::Ok
                    }
                })
            })
            .ok_or(START_ERROR)?;
        let peer = pipeline.by_name("peer").ok_or(START_ERROR)?;
        let again = Again::new();
        again.watch(&peer);
        if force_relay {
            peer.set_property_from_str("ice-transport-policy", "relay");
        }
        if matches!(input, VoiceInput::Test(_)) || crate::ice::local_only() {
            crate::ice::loopback_only(&peer)?;
        }
        let rate = rate::Controller::new(pipeline.by_name("voice_encoder").ok_or(START_ERROR)?);
        let gain = pipeline.by_name("gain").ok_or(START_ERROR)?;
        gain.set_property("mute", true);
        let source = pipeline.by_name("input").ok_or(START_ERROR)?;
        let watch = if dormant {
            Watch::Idle
        } else {
            input.configure(&source).map_err(|_| START_ERROR)?;
            Watch::Running(source.clone().upcast())
        };
        let source = Mutex::new(if dormant {
            Source::Dormant {
                silence: source,
                input,
            }
        } else {
            Source::Configured { source, input }
        });
        let pad = peer.static_pad("sink_0").ok_or(START_ERROR)?;
        pad.set_property("msid", "clarity-voice");
        pad.property::<rtc::WebRTCRTPTransceiver>("transceiver")
            .set_property("direction", rtc::WebRTCRTPTransceiverDirection::Sendonly);
        let endpoints = ice_endpoints(ice);
        if let Some(stun) = endpoints.stun_server {
            peer.set_property("stun-server", stun);
        }
        for turn in endpoints.turn_servers {
            peer.emit_by_name::<bool>("add-turn-server", &[&turn]);
        }
        let (tx, rx) = mpsc::unbounded_channel();
        let spoken = tx.clone();
        crate::voice_speech::monitor(
            &pipeline,
            || Some(()),
            move |(), at| {
                let _ = spoken.send(VoiceTxEvent::Speech { at });
            },
        )
        .map_err(|()| START_ERROR)?;
        let capture = Arc::new(Capture {
            bin: pipeline.clone(),
            gain,
            gate: Mutex::default(),
            failures: tx.clone(),
            screens: Mutex::default(),
            screen_rate: Mutex::default(),
            again,
            watch: Mutex::new(watch),
            processing: Arc::default(),
            reference: shared.map(|(_, echo)| echo.name.clone()),
        });
        if let Some((parent, echo)) = shared {
            {
                let mut owner = echo.publisher.lock().expect("capture");
                if owner.upgrade().is_some() {
                    return Err(START_ERROR.into());
                }
                *owner = Arc::downgrade(&capture);
            }
            parent.add(&pipeline).map_err(|_| START_ERROR)?;
        } else {
            let owner = Arc::downgrade(&capture);
            pipeline
                .bus()
                .ok_or(START_ERROR)?
                .set_sync_handler(move |_, msg| {
                    if matches!(
                        msg.view(),
                        gst::MessageView::Error(_) | gst::MessageView::Eos(_)
                    ) && let Some(capture) = owner.upgrade()
                    {
                        capture.bus_error(msg);
                    }
                    gst::BusSyncReply::Drop
                });
        }
        let candidates = tx.clone();
        let states = tx.clone();
        peer.connect_notify(Some("connection-state"), move |peer, _| {
            use rtc::WebRTCPeerConnectionState::*;
            let event = match peer.property::<rtc::WebRTCPeerConnectionState>("connection-state") {
                Connected => VoiceTxEvent::Connected,
                Disconnected | Failed | Closed => VoiceTxEvent::TransportLost,
                _ => return,
            };
            let _ = states.send(event);
        });
        peer.connect("on-ice-candidate", false, move |args| {
            let line = args[1].get::<u32>().ok()?;
            let value = args[2].get::<String>().ok()?;
            if !value.is_empty() {
                let _ = candidates.send(VoiceTxEvent::Candidate { line, value });
            }
            None
        });
        let publisher = Self {
            shared_teardown: shared.map(|(_, echo)| echo.teardown.clone()),
            rate,
            capture,
            peer,
            source,
            candidates: Mutex::default(),
        };
        if shared.is_some() {
            pipeline.sync_state_with_parent().map_err(|_| START_ERROR)?;
        } else {
            pipeline
                .set_state(gst::State::Playing)
                .map_err(|_| START_ERROR)?;
        }
        Ok((publisher, rx))
    }

    /// Request one asynchronous receiver report without delaying microphone
    /// controls, and leave the encoder of a screen what repairs don't take.
    pub fn sample_bitrate(&self) {
        self.rate.sample(&self.peer);
        self.capture.make_room();
    }

    /// The next choice then replaces the one that runs, although both are
    /// synthetic.
    #[cfg(test)]
    pub(crate) fn pretend_another_microphone(&self) {
        if let Source::Configured { input, .. } = &mut *self.source.lock().unwrap() {
            *input = VoiceInput::Microphone {
                device: Some(crate::AudioDevice::missing()),
                processing: input.processing(),
            };
        }
    }

    /// Which element makes the sound, and which one cleans it.
    #[cfg(test)]
    pub(crate) fn chain_for_test(&self) -> (gst::Element, String) {
        let cleans = self.capture.bin.by_name("processing").unwrap();
        let source = self.source.lock().unwrap().element().clone();
        (source, cleans.factory().unwrap().name().to_string())
    }

    #[cfg(test)]
    pub(crate) async fn exercise_loss(&self) {
        let pay = self
            .capture
            .bin
            .by_name("voice_pay")
            .unwrap()
            .static_pad("src")
            .unwrap();
        let encoder = self.capture.bin.by_name("voice_encoder").unwrap();
        // Measure encoded payload directly before the RTP drop probe.
        let payload = async || {
            let bytes = Arc::new(std::sync::atomic::AtomicU64::new(0));
            let total = bytes.clone();
            let pad = encoder.static_pad("src").unwrap();
            let sample = pad
                .add_probe(gst::PadProbeType::BUFFER, move |_, info| {
                    if let Some(buffer) = info.buffer() {
                        total.fetch_add(buffer.size() as u64, std::sync::atomic::Ordering::Relaxed);
                    }
                    gst::PadProbeReturn::Ok
                })
                .unwrap();
            let start = Instant::now();
            tokio::time::sleep(Duration::from_secs(2)).await;
            pad.remove_probe(sample);
            bytes.load(std::sync::atomic::Ordering::Relaxed) as f64 * 8.0
                / start.elapsed().as_secs_f64()
        };
        assert_eq!(encoder.property::<i32>("bitrate"), 32_000);
        let start = Instant::now();
        let count = std::sync::atomic::AtomicU32::new(0);
        let probe = pay
            .add_probe(gst::PadProbeType::BUFFER, move |_, _| {
                if count
                    .fetch_add(1, std::sync::atomic::Ordering::Relaxed)
                    .is_multiple_of(5)
                {
                    gst::PadProbeReturn::Drop
                } else {
                    gst::PadProbeReturn::Ok
                }
            })
            .unwrap();
        let wait_for = async |target| {
            loop {
                self.sample_bitrate();
                tokio::time::sleep(Duration::from_secs(2)).await;
                if encoder.property::<i32>("bitrate") == target {
                    break;
                }
            }
        };
        tokio::time::timeout(Duration::from_secs(30), wait_for(16_000))
            .await
            .expect("loss should reduce Opus bitrate");
        let cut = start.elapsed();
        let low = payload().await;
        pay.remove_probe(probe);
        let restored = Instant::now();
        tokio::time::timeout(Duration::from_secs(75), wait_for(32_000))
            .await
            .expect("clean path should restore Opus bitrate");
        let rise = restored.elapsed();
        let high = payload().await;
        println!(
            "Opus payload {low:.0} bps under loss after {cut:?}, {high:.0} bps on recovery after {rise:?}"
        );
        assert!(low > 0.0 && high > low * 1.25);
    }

    pub async fn offer(&self) -> Result<String, String> {
        // Wait for the first actual RTP caps so the offer includes SSRC and msid.
        let pad = self.peer.static_pad("sink_0").ok_or(START_ERROR)?;
        tokio::time::timeout(Duration::from_secs(5), async {
            while pad.current_caps().is_none() {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .map_err(|_| START_ERROR)?;
        let (promise, reply) = gst::Promise::new_future();
        self.peer
            .emit_by_name::<()>("create-offer", &[&None::<gst::Structure>, &promise]);
        let offer = tokio::time::timeout(Duration::from_secs(5), reply)
            .await
            .map_err(|_| SDP_ERROR)?
            .map_err(|_| SDP_ERROR)?
            .ok_or(SDP_ERROR)?
            .get::<WebRTCSessionDescription>("offer")
            .map_err(|_| SDP_ERROR)?;
        let mut message = offer.sdp().to_owned();
        let before = self
            .peer
            .property::<Option<WebRTCSessionDescription>>("local-description");
        voice_sdp::keep_repairs(&mut message, before.as_ref().map(|before| before.sdp()))?;
        // A retained sink pad keeps its previous caps after stop.
        // Omit retired sources and give each fresh source its own track ID.
        // What sends it again comes after it and belongs to the same track.
        for media in message.medias_mut() {
            let retired = media.attributes().any(|a| a.key() == "recvonly");
            let fresh = media.attribute_val("ssrc").unwrap_or_default();
            let fresh = fresh.split(' ').next().unwrap_or_default().to_owned();
            let mut replacements = Vec::new();
            for (i, attr) in media.attributes().enumerate() {
                if !matches!(attr.key(), "ssrc" | "ssrc-group") {
                    continue;
                }
                let value = attr.value().unwrap_or_default();
                if retired {
                    replacements.push((i, None));
                    continue;
                }
                let Some((ssrc, msid)) = value.split_once(" msid:") else {
                    continue;
                };
                let Some((source, id)) = msid.split_once(' ') else {
                    continue;
                };
                let stream = match source {
                    "clarity-av1" | "clarity-screen" => "clarity-screen",
                    "clarity-sound" => "clarity-sound",
                    _ => continue,
                };
                replacements.push((i, Some(format!("{ssrc} msid:{stream} {id}-{fresh}"))));
            }
            for (i, value) in replacements.into_iter().rev() {
                media.remove_attribute(i as u32).map_err(|_| SDP_ERROR)?;
                if let Some(value) = value {
                    media.add_attribute("ssrc", Some(&value));
                }
            }
        }
        // LiveKit negotiates the bundled video payload map from the first
        // video line, even after it stops. Preserve the active format first
        // and offer the other supported format for future screen switches.
        if let Some(video) = message
            .medias_mut()
            .find(|media| media.media() == Some("video"))
        {
            for (codec, format, again) in voice_sdp::SCREENS {
                let usable = match codec {
                    "AV1" => crate::broadcast::group_av1_available(),
                    _ => gst::ElementFactory::find("vp8enc").is_some(),
                };
                if !usable || video.formats().any(|pt| pt == format) {
                    continue;
                }
                video.add_format(format);
                video.add_attribute("rtpmap", Some(&format!("{format} {codec}/90000")));
                video.add_attribute("rtcp-fb", Some(&format!("{format} nack")));
                video.add_attribute("rtcp-fb", Some(&format!("{format} nack pli")));
                video.add_format(again);
                video.add_attribute("rtpmap", Some(&format!("{again} rtx/90000")));
                video.add_attribute("fmtp", Some(&format!("{again} apt={format}")));
            }
        }
        let wire = message.as_text().map_err(|_| SDP_ERROR.to_string())?;
        if voice_sdp::legacy() {
            voice_sdp::transport_offer(&mut message, Endpoint::Publisher)?;
        }
        let offer = WebRTCSessionDescription::new(rtc::WebRTCSDPType::Offer, message);
        self.describe("set-local-description", &offer).await?;
        Ok(wire)
    }

    async fn describe(
        &self,
        signal: &str,
        description: &WebRTCSessionDescription,
    ) -> Result<(), String> {
        let (promise, reply) = gst::Promise::new_future();
        self.peer
            .emit_by_name::<()>(signal, &[description, &promise]);
        let response = tokio::time::timeout(Duration::from_secs(5), reply)
            .await
            .map_err(|_| SDP_ERROR)?
            .map_err(|_| SDP_ERROR)?;
        if response.is_some_and(|r| r.has_field("error")) {
            return Err(SDP_ERROR.into());
        }
        Ok(())
    }

    pub async fn answer(&self, answer: &str) -> Result<(), String> {
        let mut sdp = SDPMessage::parse_buffer(answer.as_bytes()).map_err(|_| SDP_ERROR)?;
        if voice_sdp::legacy()
            && let Some(offer) = self
                .peer
                .property::<Option<WebRTCSessionDescription>>("pending-local-description")
        {
            voice_sdp::answer(
                &voice_sdp::publisher_lines(offer.sdp()),
                &mut sdp,
                Endpoint::Publisher,
            )?;
        }
        let description = WebRTCSessionDescription::new(rtc::WebRTCSDPType::Answer, sdp);
        self.describe("set-remote-description", &description)
            .await?;
        for (line, value) in self.candidates.lock().expect("voice ICE").drain() {
            self.peer
                .emit_by_name::<()>("add-ice-candidate", &[&line, &value]);
        }
        Ok(())
    }

    pub fn candidate(&self, line: u32, value: &str) {
        if !value.trim().is_empty()
            && let Some((line, value)) = self
                .candidates
                .lock()
                .expect("voice ICE")
                .accept(line, value.into())
        {
            self.peer
                .emit_by_name::<()>("add-ice-candidate", &[&line, &value]);
        }
    }

    /// Silence immediately even if signaling is waiting on a reply.
    pub fn silence(&self) {
        self.capture.change(CaptureGate::Silent);
    }

    /// Permanently disable this publisher before switching or leaving.
    pub fn retire(&self) {
        self.capture.change(CaptureGate::Failed);
    }

    pub fn open_gain(&self) -> bool {
        self.capture.change(CaptureGate::Open)
    }

    /// True while the microphone's element runs, heard or not.
    pub fn captures(&self) -> bool {
        matches!(
            *self.capture.watch.lock().expect("input watch"),
            Watch::Running(_)
        )
    }

    /// Lose the synthetic microphone like one that is unplugged, for tests of
    /// a whole call.
    #[doc(hidden)]
    pub fn unplug_test_input(&self) {
        let source = self.source.lock().expect("voice input");
        if !matches!(source.input(), VoiceInput::Test(_)) {
            return;
        }
        let element = source.element().clone();
        drop(source);
        gst::element_error!(element, gst::ResourceError::Read, ("unplugged"));
    }

    /// Use this microphone from now on, or the same one with other
    /// processing. This opens nothing that was closed. An open microphone
    /// stays open, because the person who opened it chose the next one, and a
    /// mute meanwhile still closes it. If the new one cannot start, the caller
    /// has to mute.
    pub fn use_input(&self, next: VoiceInput) -> Resumed {
        if *self.capture.gate.lock().expect("microphone gate") == CaptureGate::Failed {
            return Resumed::Failed;
        }
        let Ok(silence) = gst::parse::launch(SILENCE) else {
            return Resumed::InputFailed;
        };
        let mut source = self.source.lock().expect("voice input");
        if source.input().processing() != next.processing() {
            self.capture.process(next.processing());
        }
        let Some(old) = source.choose(next, || silence.clone()) else {
            return Resumed::Ready;
        };
        let ran = self.capture.watch(Watch::stop);
        if swap_source(&self.capture.bin, &old, &silence).is_err() {
            self.capture.fail();
            return Resumed::Failed;
        }
        self.capture.send_rest();
        if ran {
            self.install(&mut source)
        } else {
            Resumed::Ready
        }
    }

    pub fn resume_silent(&self) -> Resumed {
        if !self.capture.change(CaptureGate::Silent) {
            return Resumed::Failed;
        }
        self.install(&mut self.source.lock().expect("voice input"))
    }

    /// Start the chosen microphone, in place of the silence if there is any.
    fn install(&self, source: &mut Source) -> Resumed {
        let replaced = source
            .requested()
            .map(|(silence, input)| self.capture.try_input(silence, input));
        match replaced {
            Some(Ok(input)) => {
                source.installed(input);
                return Resumed::Ready;
            }
            Some(Err(Resumed::InputFailed)) => return Resumed::InputFailed,
            Some(Err(_)) => {
                self.capture.fail();
                return Resumed::Failed;
            }
            None => {}
        }
        // The device can be gone or taken by now. Keep its element stopped
        // for the next attempt instead of ending the call.
        let element = source.element();
        if self.capture.start(element) {
            return Resumed::Ready;
        }
        element.set_locked_state(true);
        if element.set_state(gst::State::Null).is_err() {
            self.capture.fail();
            return Resumed::Failed;
        }
        Resumed::InputFailed
    }

    /// Gate any in-flight buffers before releasing the capture device. Only
    /// the source stops, so resuming keeps the negotiated RTP sender alive.
    pub fn set_muted(&self, muted: bool) {
        if muted {
            self.silence();
            let source = self.source.lock().expect("voice input");
            self.capture.watch(Watch::stop);
            source.element().set_locked_state(true);
            if source.element().set_state(gst::State::Null).is_ok() {
                self.capture.send_rest();
            } else {
                source.element().set_locked_state(false);
                self.capture.fail();
            }
        } else if self.resume_silent() == Resumed::Ready {
            self.open_gain();
        }
    }
}

impl Drop for VoicePublisher {
    fn drop(&mut self) {
        self.retire();
        self.set_muted(true);
        let capture = self.capture.clone();
        let peer = self.peer.clone();
        let shared = self.shared_teardown.take();
        crate::teardown::spawn_teardown("clarity-voice-publisher", move || {
            let deadline = Instant::now() + Duration::from_secs(3);
            while peer.property::<rtc::WebRTCICEGatheringState>("ice-gathering-state")
                == rtc::WebRTCICEGatheringState::Gathering
                && Instant::now() < deadline
            {
                std::thread::sleep(Duration::from_millis(50));
            }
            let _guard = shared
                .as_ref()
                .map(|lock| lock.lock().expect("echo teardown"));
            capture.bin.set_locked_state(true);
            let _ = capture.bin.set_state(gst::State::Null);
            if let Some(parent) = capture
                .bin
                .parent()
                .and_then(|p| p.downcast::<gst::Pipeline>().ok())
            {
                let _ = parent.remove(&capture.bin);
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn device_loss_is_terminal_even_for_late_permissions() {
        use CaptureGate::*;
        let mut gate = CaptureGate::default();
        assert_eq!(gate, Silent);
        assert!(gate.set(Silent));
        assert!(gate.set(Open));
        assert_eq!(gate, Open);
        assert!(gate.set(Open));
        assert!(gate.set(Silent));
        assert_eq!(gate, Silent);
        for mut gate in [Open, Silent] {
            assert!(gate.set(Failed));
            for next in [Open, Silent, Failed] {
                assert!(!gate.set(next));
                assert_eq!(gate, Failed);
            }
        }
    }

    #[tokio::test]
    async fn sharing_before_unmute_does_not_construct_the_selected_input() {
        let ice = IceConfiguration {
            ice_servers: vec![],
            expires_at: String::new(),
        };
        let (publisher, _) =
            VoicePublisher::build(&ice, VoiceInput::DEFAULT, false, None, true).unwrap();
        let offer = publisher.offer().await.unwrap();
        assert!(offer.contains("msid:clarity-voice "));
        publisher.set_muted(true);
        publisher.retire();
        assert_eq!(publisher.resume_silent(), Resumed::Failed);
        let source = publisher.source.lock().unwrap();
        assert!(matches!(*source, Source::Dormant { .. }));
        assert_eq!(source.element().factory().unwrap().name(), "audiotestsrc");
        assert_eq!(source.element().current_state(), gst::State::Null);
    }

    fn missing() -> VoiceInput {
        VoiceInput::Microphone {
            device: Some(crate::AudioDevice::missing()),
            processing: VoiceProcessing::OFF,
        }
    }

    #[test]
    fn a_dormant_source_accepts_one_input() {
        let mut source = Source::Dormant {
            silence: 1,
            input: VoiceInput::TEST,
        };
        assert_eq!(source.element(), &1);
        assert!(matches!(source.requested(), Some((1, VoiceInput::Test(_)))));
        assert!(source.installed(2));
        assert_eq!(source.element(), &2);
        assert!(source.requested().is_none());
        assert!(!source.installed(3));
        assert_eq!(source.element(), &2);
    }

    #[test]
    fn only_another_microphone_replaces_the_installed_one() {
        let quiet = VoiceInput::Test(VoiceProcessing {
            noise_suppression: true,
            ..VoiceProcessing::OFF
        });
        let mut source = Source::Dormant {
            silence: 1,
            input: VoiceInput::DEFAULT,
        };
        // Nothing is installed yet, so only the choice changes.
        assert_eq!(source.choose(VoiceInput::TEST, || unreachable!()), None);
        assert!(source.requested() == Some((&1, &VoiceInput::TEST)));
        assert!(source.installed(2));
        assert_eq!(source.choose(quiet.clone(), || unreachable!()), None);
        assert_eq!(source.element(), &2);
        assert!(*source.input() == quiet);
        assert_eq!(source.choose(missing(), || 3), Some(2));
        assert!(source.requested() == Some((&3, &missing())));
    }

    #[tokio::test]
    async fn rapid_mute_releases_the_source_without_waiting_for_a_remote_answer() {
        let ice = IceConfiguration {
            ice_servers: vec![],
            expires_at: String::new(),
        };
        let (publisher, _events) =
            VoicePublisher::build(&ice, VoiceInput::TEST, false, None, true).unwrap();
        publisher.offer().await.unwrap();
        publisher.set_muted(true);
        for _ in 0..12 {
            publisher.set_muted(false);
            let source = publisher.source.lock().unwrap().element().clone();
            assert_eq!(source.current_state(), gst::State::Playing);
            // Give the source thread a chance to start its allocation query.
            tokio::time::sleep(Duration::from_millis(5)).await;
            publisher.set_muted(true);
            assert_eq!(source.current_state(), gst::State::Null);
            assert!(publisher.capture.gain.property::<bool>("mute"));
        }
    }

    #[tokio::test]
    async fn explicit_unmute_replaces_silence_once_and_retains_the_negotiated_sender() {
        let ice = IceConfiguration {
            ice_servers: vec![],
            expires_at: String::new(),
        };
        let (publisher, _) =
            VoicePublisher::build(&ice, VoiceInput::TEST, false, None, true).unwrap();
        publisher.offer().await.unwrap();
        publisher.set_muted(true);
        let silence = publisher.source.lock().unwrap().element().clone();
        let sender = publisher.peer.static_pad("sink_0").unwrap();
        assert_eq!(publisher.resume_silent(), Resumed::Ready);
        let source = publisher.source.lock().unwrap().element().clone();
        assert_ne!(source, silence);
        assert!(silence.parent().is_none());
        assert_eq!(source.current_state(), gst::State::Playing);
        assert!(publisher.capture.gain.property::<bool>("mute"));
        assert!(publisher.open_gain());
        publisher.set_muted(true);
        assert_eq!(source.current_state(), gst::State::Null);
        assert_eq!(publisher.resume_silent(), Resumed::Ready);
        assert_eq!(source, *publisher.source.lock().unwrap().element());
        assert_eq!(sender, publisher.peer.static_pad("sink_0").unwrap());
    }

    #[test]
    fn a_running_microphone_is_lost_once_and_a_stopped_one_never() {
        use Complaint::*;
        let mut watch = Watch::default();
        assert_eq!(watch.error(&1), None);
        assert!(!watch.stop());
        assert_eq!(watch, Watch::Idle);
        watch = Watch::Opening(1);
        assert_eq!(watch.error(&2), None);
        assert!(watch.opened(true));
        assert_eq!(watch, Watch::Running(1));
        assert_eq!(watch.error(&2), None);
        assert_eq!(watch.error(&1), Some(Lost));
        assert_eq!(watch.error(&1), Some(Meaningless));
        assert!(!watch.stop());
        watch = Watch::Running(1);
        assert!(watch.stop());
        assert_eq!(watch.error(&1), Some(Meaningless));
        assert_eq!(watch, Watch::Stopped(1));
        assert!(!watch.stop());
        assert!(!watch.opened(true));
    }

    #[test]
    fn an_error_while_a_microphone_opens_only_refuses_that_attempt() {
        let mut watch = Watch::Opening(1);
        assert_eq!(watch.error(&1), Some(Complaint::Meaningless));
        assert_eq!(watch.error(&1), Some(Complaint::Meaningless));
        assert_eq!(watch.error(&2), None);
        assert_eq!(watch, Watch::Refused(1));
        // The element may claim it started all the same.
        assert!(!watch.opened(true));
        assert_eq!(watch, Watch::Stopped(1));
        for mut unopened in [Watch::Opening(1), Watch::Refused(1)] {
            assert!(!unopened.stop());
            assert_eq!(unopened, Watch::Stopped(1));
        }
        watch = Watch::Opening(1);
        assert!(!watch.opened(false));
        assert_eq!(watch, Watch::Stopped(1));
        watch = Watch::Opening(2);
        assert_eq!(watch.error(&1), None);
    }

    #[tokio::test]
    async fn an_unusable_microphone_restores_silence_and_keeps_the_publisher() {
        let ice = IceConfiguration {
            ice_servers: vec![],
            expires_at: String::new(),
        };
        let (publisher, mut events) =
            VoicePublisher::build(&ice, missing(), false, None, true).unwrap();
        publisher.offer().await.unwrap();
        publisher.set_muted(true);
        let silence = publisher.source.lock().unwrap().element().clone();
        for _ in 0..2 {
            assert_eq!(publisher.resume_silent(), Resumed::InputFailed);
            let source = publisher.source.lock().unwrap();
            assert!(matches!(*source, Source::Dormant { .. }));
            assert_eq!(*source.element(), silence);
            assert_eq!(silence.current_state(), gst::State::Null);
            assert!(silence.static_pad("src").unwrap().is_linked());
        }
        assert!(
            !std::iter::from_fn(|| events.try_recv().ok())
                .any(|e| matches!(e, VoiceTxEvent::Failed))
        );
        // The sender still works once another microphone is chosen, and
        // choosing it opens nothing.
        assert_eq!(publisher.use_input(VoiceInput::TEST), Resumed::Ready);
        assert!(!publisher.captures());
        assert_eq!(publisher.resume_silent(), Resumed::Ready);
        assert!(publisher.open_gain());
    }

    #[tokio::test]
    async fn a_microphone_lost_while_muted_only_refuses_the_unmute() {
        let ice = IceConfiguration {
            ice_servers: vec![],
            expires_at: String::new(),
        };
        let (publisher, mut events) =
            VoicePublisher::build(&ice, VoiceInput::TEST, false, None, true).unwrap();
        publisher.offer().await.unwrap();
        publisher.set_muted(true);
        assert_eq!(publisher.resume_silent(), Resumed::Ready);
        publisher.set_muted(true);
        // Stand in for a configured device that has since been unplugged.
        let working = publisher.source.lock().unwrap().element().clone();
        let lost = gst::parse::launch(VoiceInput::DEFAULT.source()).unwrap();
        crate::AudioDevice::missing().apply(&lost).unwrap();
        swap_source(&publisher.capture.bin, &working, &lost).unwrap();
        let configured = |source| Source::Configured {
            source,
            input: VoiceInput::TEST,
        };
        *publisher.source.lock().unwrap() = configured(lost.clone());
        for _ in 0..2 {
            assert_eq!(publisher.resume_silent(), Resumed::InputFailed);
            assert_eq!(lost.current_state(), gst::State::Null);
        }
        assert!(
            !std::iter::from_fn(|| events.try_recv().ok())
                .any(|e| matches!(e, VoiceTxEvent::Failed))
        );
        swap_source(&publisher.capture.bin, &lost, &working).unwrap();
        *publisher.source.lock().unwrap() = configured(working);
        assert_eq!(publisher.resume_silent(), Resumed::Ready);
        assert!(publisher.open_gain());
    }

    /// A connected publisher whose open microphone is a synthetic one, but
    /// was chosen by the name of a device that does not exist.
    async fn open_microphone() -> (VoicePublisher, mpsc::UnboundedReceiver<VoiceTxEvent>) {
        let ice = IceConfiguration {
            ice_servers: vec![],
            expires_at: String::new(),
        };
        let (publisher, events) = VoicePublisher::new(&ice, VoiceInput::TEST).unwrap();
        publisher.offer().await.unwrap();
        publisher.pretend_another_microphone();
        assert!(publisher.captures());
        (publisher, events)
    }

    fn muted(publisher: &VoicePublisher) -> bool {
        publisher.capture.gain.property::<bool>("mute")
    }

    /// What the publisher makes of an error, without acting on it.
    fn complaint(publisher: &VoicePublisher, error: &gst::Message) -> Option<Complaint> {
        let mut watch = publisher.capture.watch.lock().unwrap();
        watch.error(error.src().unwrap())
    }

    fn failures(events: &mut mpsc::UnboundedReceiver<VoiceTxEvent>) -> usize {
        std::iter::from_fn(|| events.try_recv().ok())
            .filter(|e| matches!(e, VoiceTxEvent::Failed | VoiceTxEvent::InputLost))
            .count()
    }

    #[tokio::test]
    async fn an_open_microphone_stays_open_when_another_one_is_chosen() {
        let (publisher, mut events) = open_microphone().await;
        let before = publisher.source.lock().unwrap().element().clone();
        assert_eq!(publisher.use_input(VoiceInput::TEST), Resumed::Ready);
        let after = publisher.source.lock().unwrap().element().clone();
        assert_ne!(before, after);
        assert_eq!(before.current_state(), gst::State::Null);
        assert_eq!(after.current_state(), gst::State::Playing);
        assert!(publisher.captures() && !muted(&publisher));
        // The one before may still complain about being closed.
        let error = gst::message::Error::builder(gst::ResourceError::Read, "synthetic late error");
        assert_eq!(complaint(&publisher, &error.src(&before).build()), None);
        assert!(publisher.captures() && !muted(&publisher));
        assert_eq!(failures(&mut events), 0);
    }

    #[tokio::test]
    async fn a_mute_while_another_microphone_opens_wins() {
        let (publisher, _events) = open_microphone().await;
        // The gate closes at once, wherever the change is.
        publisher.silence();
        assert_eq!(publisher.use_input(VoiceInput::TEST), Resumed::Ready);
        assert!(publisher.captures());
        assert!(muted(&publisher));
        publisher.set_muted(true);
        assert!(!publisher.captures());
        assert_eq!(publisher.use_input(missing()), Resumed::Ready);
        assert!(!publisher.captures(), "a closed microphone stays closed");
    }

    #[tokio::test]
    async fn a_chosen_microphone_that_cannot_start_leaves_the_next_choice_possible() {
        let (publisher, mut events) = open_microphone().await;
        let element = publisher.source.lock().unwrap().element().clone();
        *publisher.source.lock().unwrap() = Source::Configured {
            source: element,
            input: VoiceInput::TEST,
        };
        assert_eq!(publisher.use_input(missing()), Resumed::InputFailed);
        assert!(!publisher.captures());
        assert_eq!(failures(&mut events), 0);
        assert_eq!(publisher.use_input(VoiceInput::TEST), Resumed::Ready);
        assert!(!publisher.captures());
        assert_eq!(publisher.resume_silent(), Resumed::Ready);
        assert!(publisher.captures());
    }

    /// An open synthetic microphone that somebody listens to. Without that
    /// nothing leaves the encoder.
    async fn heard_microphone() -> (
        VoicePublisher,
        mpsc::UnboundedReceiver<VoiceTxEvent>,
        crate::VoiceReceiver,
    ) {
        let ice = IceConfiguration {
            ice_servers: vec![],
            expires_at: String::new(),
        };
        let (publisher, mut events) = VoicePublisher::new(&ice, VoiceInput::TEST).unwrap();
        let (listener, mut answers) =
            crate::VoiceReceiver::new(&ice, crate::VoiceOutput::Test).unwrap();
        let offer = publisher.offer().await.unwrap();
        let answer = listener.answer(&offer).await.unwrap();
        publisher.answer(&answer).await.unwrap();
        tokio::time::timeout(Duration::from_secs(12), async {
            loop {
                tokio::select! {
                    event = events.recv() => match event.unwrap() {
                        VoiceTxEvent::Candidate { line, value } => listener.candidate(line, &value),
                        VoiceTxEvent::Connected => break,
                        _ => panic!("the publisher failed"),
                    },
                    event = answers.recv() => match event.unwrap() {
                        crate::VoiceRxEvent::Candidate { line, value } => {
                            publisher.candidate(line, &value);
                        }
                        crate::VoiceRxEvent::Failed => panic!("the listener failed"),
                        _ => {}
                    },
                }
            }
        })
        .await
        .expect("a connection on this computer");
        (publisher, events, listener)
    }

    #[tokio::test]
    async fn you_speak_only_while_the_others_can_hear_it() {
        let (publisher, mut events, _listener) = heard_microphone().await;
        let mut speaks = async || {
            let speech = async {
                while !matches!(events.recv().await.unwrap(), VoiceTxEvent::Speech { .. }) {}
            };
            tokio::time::timeout(Duration::from_secs(1), speech)
                .await
                .is_ok()
        };
        assert!(!speaks().await, "a tone is no speech");
        let gain = publisher.capture.bin.by_name("gain").unwrap();
        let mut voice = crate::voice_speech::testing::voice(48_000)
            .into_iter()
            .cycle();
        let voice = Mutex::new(move || voice.next().unwrap());
        gain.static_pad("sink")
            .unwrap()
            .add_probe(gst::PadProbeType::BUFFER, move |_, info| {
                let buffer = info.buffer_mut().unwrap().make_mut();
                let mut next = voice.lock().unwrap();
                for sample in buffer.map_writable().unwrap().as_chunks_mut::<2>().0 {
                    *sample = next().to_le_bytes();
                }
                gst::PadProbeReturn::Ok
            })
            .unwrap();
        assert!(speaks().await);
        publisher.silence();
        // What was said right before can still be on its way.
        let _ = speaks().await;
        assert!(!speaks().await, "nobody hears it");
        assert!(publisher.open_gain());
        assert!(speaks().await);
    }

    /// How late every packet leaves the encoder, in milliseconds after the
    /// sound in it was recorded.
    fn sent(publisher: &VoicePublisher) -> Arc<Mutex<Vec<u64>>> {
        let encoder = publisher.capture.bin.by_name("voice_encoder").unwrap();
        let packets = Arc::new(Mutex::new(Vec::new()));
        let (to, clock) = (packets.clone(), encoder.downgrade());
        encoder
            .static_pad("src")
            .unwrap()
            .add_probe(gst::PadProbeType::BUFFER, move |_, info| {
                let recorded = info.buffer().unwrap().pts().unwrap();
                let now = clock.upgrade().unwrap().current_running_time().unwrap();
                to.lock()
                    .unwrap()
                    .push(now.saturating_sub(recorded).mseconds());
                gst::PadProbeReturn::Ok
            })
            .unwrap();
        packets
    }

    async fn more(packets: &Mutex<Vec<u64>>, count: usize) {
        let goal = packets.lock().unwrap().len() + count;
        tokio::time::timeout(Duration::from_secs(5), async {
            while packets.lock().unwrap().len() < goal {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await
        .expect("no sound is sent");
    }

    /// Longer than anything takes here, and as long as a Bluetooth headset
    /// can need to open.
    const GAP: Duration = Duration::from_millis(600);

    #[tokio::test]
    async fn no_sound_from_before_a_mute_is_sent_with_the_next_words() {
        let (publisher, _events, _listener) = heard_microphone().await;
        let packets = sent(&publisher);
        for _ in 0..3 {
            more(&packets, 5).await;
            publisher.set_muted(true);
            tokio::time::sleep(GAP).await;
            publisher.set_muted(false);
        }
        more(&packets, 5).await;
        let late = *packets.lock().unwrap().iter().max().unwrap();
        assert!(late < 300, "{late} ms");
    }

    #[tokio::test]
    async fn no_sound_of_one_microphone_is_sent_with_that_of_the_next() {
        let (publisher, _events, _listener) = heard_microphone().await;
        let packets = sent(&publisher);
        for _ in 0..3 {
            more(&packets, 5).await;
            // One that never opens leaves a gap of any length.
            assert_eq!(publisher.use_input(missing()), Resumed::InputFailed);
            tokio::time::sleep(GAP).await;
            assert_eq!(publisher.use_input(VoiceInput::TEST), Resumed::Ready);
            assert_eq!(publisher.resume_silent(), Resumed::Ready);
            assert!(publisher.open_gain());
        }
        more(&packets, 5).await;
        let late = *packets.lock().unwrap().iter().max().unwrap();
        assert!(late < 300, "{late} ms");
    }

    #[tokio::test]
    async fn two_changes_of_the_processing_at_once_both_happen() {
        let (publisher, _events, _listener) = heard_microphone().await;
        let packets = sent(&publisher);
        let (done, second) = std::sync::mpsc::channel();
        let (capture, second) = (publisher.capture.clone(), Mutex::new(Some(second)));
        let changes = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let seen = changes.clone();
        // The second one comes while the first has nothing connected.
        publisher.capture.bin.connect_element_added(move |_, _| {
            seen.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            if let Some(second) = second.lock().unwrap().take() {
                let (capture, done) = (capture.clone(), done.clone());
                std::thread::spawn(move || {
                    capture.process(VoiceProcessing::OFF);
                    let _ = done.send(());
                });
                let _ = second.recv_timeout(Duration::from_millis(300));
            }
        });
        publisher.capture.process(VoiceProcessing::OFF);
        tokio::time::timeout(Duration::from_secs(5), async {
            while changes.load(std::sync::atomic::Ordering::Relaxed) < 2 {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await
        .expect("the newer choice was lost");
        more(&packets, 10).await;
    }

    #[tokio::test]
    async fn the_end_of_a_microphone_is_not_the_end_of_the_sender() {
        let (publisher, _events, _listener) = heard_microphone().await;
        let packets = sent(&publisher);
        more(&packets, 2).await;
        let entry = publisher.capture.entry().unwrap();
        assert!(entry.send_event(gst::event::Eos::new()));
        more(&packets, 10).await;
    }

    #[tokio::test]
    async fn synthetic_publisher_offers_one_named_send_only_opus_track() {
        let ice = IceConfiguration {
            ice_servers: vec![],
            expires_at: String::new(),
        };
        let (publisher, mut events) = VoicePublisher::new(&ice, VoiceInput::TEST).unwrap();
        let offer = publisher.offer().await.unwrap();
        assert!(offer.contains("m=audio "));
        assert!(!offer.contains("m=video "));
        assert!(offer.contains("a=sendonly"));
        assert!(offer.to_lowercase().contains("opus/48000/2"));
        assert!(offer.contains("msid:clarity-voice "));
        publisher.set_muted(true);
        assert!(publisher.capture.gain.property::<bool>("mute"));
        let source = publisher.source.lock().unwrap().element().clone();
        assert_eq!(source.current_state(), gst::State::Null);
        publisher.set_muted(false);
        assert!(!publisher.capture.gain.property::<bool>("mute"));
        assert_eq!(source.current_state(), gst::State::Playing);
        gst::element_error!(source, gst::ResourceError::Read, ("synthetic device loss"));
        gst::element_error!(source, gst::ResourceError::Read, ("the same loss again"));
        assert!(publisher.capture.gain.property::<bool>("mute"));
        assert!(!publisher.captures());
        let said: Vec<_> = std::iter::from_fn(|| events.try_recv().ok()).collect();
        let lost = |e: &&VoiceTxEvent| matches!(e, VoiceTxEvent::InputLost);
        assert_eq!(said.iter().filter(lost).count(), 1);
        assert!(!said.iter().any(|e| matches!(e, VoiceTxEvent::Failed)));
        // It can be opened again once it is back.
        publisher.set_muted(true);
        assert_eq!(publisher.resume_silent(), Resumed::Ready);
        assert!(publisher.captures());
        // Anything else that fails ends the publisher for good.
        let encoder = publisher.capture.bin.by_name("voice_encoder").unwrap();
        gst::element_error!(encoder, gst::StreamError::Encode, ("synthetic failure"));
        assert!(!publisher.open_gain());
        assert_eq!(publisher.resume_silent(), Resumed::Failed);
        assert_eq!(publisher.use_input(missing()), Resumed::Failed);
        assert!(publisher.capture.gain.property::<bool>("mute"));
        assert!(
            std::iter::from_fn(|| events.try_recv().ok())
                .any(|e| matches!(e, VoiceTxEvent::Failed))
        );
        drop(publisher);
        assert!(crate::drain_teardowns(Duration::from_secs(10)));
    }
}
