//! Group publisher with independently gated microphone and screen capture.
mod screen;
pub use screen::{ScreenEncoder, ScreenEncoding, ScreenSender};
mod rate;
use crate::voice_sdp::{self, Endpoint};
use crate::{VoiceProcessing, broadcast::CandidateQueue, ice::ice_endpoints};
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

    pub(crate) fn processing(&self) -> VoiceProcessing {
        match self {
            Self::Microphone { processing, .. } | Self::Test(processing) => *processing,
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
    Candidate { line: u32, value: String },
    Failed,
}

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

/// A screen-first publisher negotiates with synthetic silence in Dormant.
/// An explicit resume installs the requested microphone and becomes Configured.
/// Muting stops the installed element without replacing the negotiated RTP
/// sender. A failed replacement puts the silence back and leaves it Dormant,
/// so a later resume can try again. CaptureGate failure retires either state
/// permanently.
enum Source<E = gst::Element> {
    Dormant { silence: E, input: VoiceInput },
    Configured(E),
}

impl<E> Source<E> {
    /// The silence to replace and the input to replace it with.
    fn requested(&self) -> Option<(&E, &VoiceInput)> {
        match self {
            Self::Dormant { silence, input } => Some((silence, input)),
            Self::Configured(_) => None,
        }
    }

    /// Only Dormant accepts an input, so a microphone is never replaced.
    fn installed(&mut self, source: E) -> bool {
        let dormant = matches!(self, Self::Dormant { .. });
        if dormant {
            *self = Self::Configured(source);
        }
        dormant
    }

    fn element(&self) -> &E {
        match self {
            Self::Dormant { silence, .. } => silence,
            Self::Configured(source) => source,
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

/// The outcome of asking a silent publisher for its microphone. Ready has it
/// running behind a closed gate. InputFailed could not start it, the first
/// time or after a mute, but kept the publisher and any screen share, so
/// another attempt is allowed. Failed
/// means the publisher is retired.
#[derive(Debug, PartialEq, Eq)]
#[must_use]
pub enum Resumed {
    Ready,
    InputFailed,
    Failed,
}

/// Watches a new source while it starts. Idle passes every error on. Opening
/// claims the errors of that one source, and the first moves it to Refused,
/// which keeps claiming them. Finish returns to Idle from either and reports
/// whether the source started without an error.
#[derive(Default, Debug, PartialEq, Eq)]
enum Trial<E = gst::Object> {
    #[default]
    Idle,
    Opening(E),
    Refused(E),
}

impl<E: PartialEq> Trial<E> {
    fn claims(&mut self, source: &E) -> bool {
        *self = match std::mem::take(self) {
            Self::Opening(e) if e == *source => Self::Refused(e),
            other => other,
        };
        matches!(self, Self::Refused(e) if e == source)
    }

    fn finish(&mut self) -> bool {
        matches!(std::mem::take(self), Self::Opening(_))
    }
}

/// Silent starts muted. Only an explicit open can enter Open. Silence
/// returns to Silent without interrupting screen sharing. Failure or
/// retirement permanently closes microphone, screen and application
/// audio together. Late permissions, answers and resumes cannot reopen them.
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
    trial: Mutex<Trial>,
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
        if let Some(src) = message.src()
            && self.trial.lock().expect("input trial").claims(src)
        {
            return;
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

    /// Start a linked source. Its errors only refuse this attempt.
    fn start(&self, source: &gst::Element) -> bool {
        *self.trial.lock().expect("input trial") = Trial::Opening(source.clone().upcast());
        source.set_locked_state(false);
        let started = source.sync_state_with_parent().is_ok();
        let quiet = self.trial.lock().expect("input trial").finish();
        started && quiet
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
        *self.trial.lock().expect("input trial") = Trial::Opening(source.clone().upcast());
        let started = swap_source(&self.bin, silence, &source).is_ok() && {
            source.set_locked_state(false);
            source.sync_state_with_parent().is_ok()
        };
        let quiet = self.trial.lock().expect("input trial").finish();
        if started && quiet {
            return Ok(source);
        }
        // Stopping it can report more errors, which are still its own.
        *self.trial.lock().expect("input trial") = Trial::Opening(source.clone().upcast());
        let restored = swap_source(&self.bin, &source, silence);
        self.trial.lock().expect("input trial").finish();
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
        let source = if dormant {
            "audiotestsrc is-live=true wave=silence"
        } else {
            input.source()
        };
        let chain = input
            .processing()
            .capture_chain(shared.map(|(_, echo)| echo.name.as_str()));
        // RFC 7587 requires a two-channel rtpmap even for a mono input.
        // Isolate source shutdown from a blocked WebRTC sink during negotiation.
        let description = format!(
            "webrtcbin name=peer bundle-policy=max-bundle \
             {source} name=input ! queue name=input_queue max-size-buffers=2 leaky=downstream \
             ! {chain} \
             ! volume name=gain ! opusenc name=voice_encoder audio-type=voice inband-fec=true packet-loss-percentage=10 dtx=true \
             ! rtpopuspay name=voice_pay pt=111 ! application/x-rtp,media=audio,encoding-name=OPUS,clock-rate=48000,encoding-params=(string)2,payload=111 \
             ! peer.sink_0"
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
                })
            })
            .ok_or(START_ERROR)?;
        let peer = pipeline.by_name("peer").ok_or(START_ERROR)?;
        if force_relay {
            peer.set_property_from_str("ice-transport-policy", "relay");
        }
        if matches!(input, VoiceInput::Test(_)) {
            crate::ice::loopback_only(&peer)?;
        }
        let rate = rate::Controller::new(pipeline.by_name("voice_encoder").ok_or(START_ERROR)?);
        let gain = pipeline.by_name("gain").ok_or(START_ERROR)?;
        gain.set_property("mute", true);
        let source = pipeline.by_name("input").ok_or(START_ERROR)?;
        let source = Mutex::new(if dormant {
            Source::Dormant {
                silence: source,
                input,
            }
        } else {
            input.configure(&source).map_err(|_| START_ERROR)?;
            Source::Configured(source)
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
        let capture = Arc::new(Capture {
            bin: pipeline.clone(),
            gain,
            gate: Mutex::default(),
            failures: tx.clone(),
            screens: Mutex::default(),
            trial: Mutex::default(),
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

    /// Request one asynchronous receiver report without delaying microphone controls.
    pub fn sample_bitrate(&self) {
        self.rate.sample(&self.peer);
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
        // A retained sink pad keeps its previous caps after stop.
        // Omit retired sources and give each fresh source its own track ID.
        for media in message.medias_mut() {
            let retired = media.attributes().any(|a| a.key() == "recvonly");
            let mut replacements = Vec::new();
            for (i, attr) in media.attributes().enumerate() {
                if attr.key() != "ssrc" {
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
                    "clarity-h264" | "clarity-screen" => "clarity-screen",
                    "clarity-sound" => "clarity-sound",
                    _ => continue,
                };
                replacements.push((i, Some(format!("{ssrc} msid:{stream} {id}-{ssrc}"))));
            }
            for (i, value) in replacements.into_iter().rev() {
                media.remove_attribute(i as u32).map_err(|_| SDP_ERROR)?;
                if let Some(value) = value {
                    media.add_attribute("ssrc", Some(&value));
                }
            }
        }
        // SPS/PPS travel in-band on every keyframe. Use the interoperable
        // constrained-baseline mapping on the wire. With encoder-specific
        // sprop parameters the SFU can select only VP8 on a mixed offer.
        const BASELINE: &str =
            "102 packetization-mode=1;profile-level-id=42e01f;level-asymmetry-allowed=1";
        for media in message.medias_mut().filter(|m| m.media() == Some("video")) {
            let fmtp = media.attributes().position(|attr| {
                attr.key() == "fmtp" && attr.value().is_some_and(|v| v.starts_with("102 "))
            });
            if let Some(index) = fmtp {
                media
                    .remove_attribute(index as u32)
                    .map_err(|_| SDP_ERROR)?;
                media.add_attribute("fmtp", Some(BASELINE));
            }
        }
        // LiveKit negotiates the bundled video payload map from the first
        // video line, even after it stops. Preserve the active format first
        // and offer the other supported format for future screen switches.
        if let Some(video) = message
            .medias_mut()
            .find(|media| media.media() == Some("video"))
        {
            if !video.formats().any(|pt| pt == "102") && crate::broadcast::group_h264_available() {
                video.add_format("102");
                video.add_attribute("rtpmap", Some("102 H264/90000"));
                video.add_attribute("fmtp", Some(BASELINE));
                video.add_attribute("rtcp-fb", Some("102 nack pli"));
            }
            if !video.formats().any(|pt| pt == "96")
                && gst::ElementFactory::find("vp8enc").is_some()
            {
                video.add_format("96");
                video.add_attribute("rtpmap", Some("96 VP8/90000"));
                video.add_attribute("rtcp-fb", Some("96 nack pli"));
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

    pub fn resume_silent(&self) -> Resumed {
        if !self.capture.change(CaptureGate::Silent) {
            return Resumed::Failed;
        }
        let mut source = self.source.lock().expect("voice input");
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
            source.element().set_locked_state(true);
            if source.element().set_state(gst::State::Null).is_err() {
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
    fn a_trial_claims_only_the_errors_of_its_own_source() {
        let mut trial = Trial::default();
        assert!(!trial.claims(&1));
        assert!(!trial.finish());
        trial = Trial::Opening(1);
        assert!(!trial.claims(&2));
        assert!(trial.finish());
        assert_eq!(trial, Trial::Idle);
        trial = Trial::Opening(1);
        assert!(trial.claims(&1));
        assert!(trial.claims(&1));
        assert!(!trial.claims(&2));
        assert!(!trial.finish());
        assert!(!trial.claims(&1));
    }

    #[tokio::test]
    async fn an_unusable_microphone_restores_silence_and_keeps_the_publisher() {
        let ice = IceConfiguration {
            ice_servers: vec![],
            expires_at: String::new(),
        };
        let missing = VoiceInput::Microphone {
            device: Some(crate::AudioDevice::missing()),
            processing: VoiceProcessing::OFF,
        };
        let (publisher, mut events) =
            VoicePublisher::build(&ice, missing, false, None, true).unwrap();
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
        // The sender still works once an input is available.
        if let Source::Dormant { input, .. } = &mut *publisher.source.lock().unwrap() {
            *input = VoiceInput::TEST;
        }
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
        *publisher.source.lock().unwrap() = Source::Configured(lost.clone());
        for _ in 0..2 {
            assert_eq!(publisher.resume_silent(), Resumed::InputFailed);
            assert_eq!(lost.current_state(), gst::State::Null);
        }
        assert!(
            !std::iter::from_fn(|| events.try_recv().ok())
                .any(|e| matches!(e, VoiceTxEvent::Failed))
        );
        swap_source(&publisher.capture.bin, &lost, &working).unwrap();
        *publisher.source.lock().unwrap() = Source::Configured(working);
        assert_eq!(publisher.resume_silent(), Resumed::Ready);
        assert!(publisher.open_gain());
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
        assert!(publisher.capture.gain.property::<bool>("mute"));
        assert!(!publisher.open_gain());
        assert_eq!(publisher.resume_silent(), Resumed::Failed);
        assert!(publisher.capture.gain.property::<bool>("mute"));
        assert!(
            std::iter::from_fn(|| events.try_recv().ok())
                .any(|e| matches!(e, VoiceTxEvent::Failed))
        );
        drop(publisher);
        assert!(crate::drain_teardowns(Duration::from_secs(10)));
    }
}
