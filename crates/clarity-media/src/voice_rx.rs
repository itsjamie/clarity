//! Receive-only voice media. Each remote audio pad owns an independent
//! decoder and volume. No source or capture device is opened here.
use crate::{
    broadcast::CandidateQueue,
    ensure_gstreamer,
    ice::{RelayRotation, ice_endpoints},
    teardown::spawn_teardown,
    voice_tx::Echo,
};
use clarity_protocol::IceConfiguration;
use gstreamer::{self as gst, prelude::*};
use gstreamer_sdp::SDPMessage;
use gstreamer_webrtc::{
    WebRTCPeerConnectionState, WebRTCRTPTransceiver, WebRTCSDPType, WebRTCSessionDescription,
};
use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
use tokio::sync::mpsc::{self, UnboundedReceiver, UnboundedSender};

mod audio;
mod metrics;
mod screens;
use crate::voice_sdp::{self, Endpoint};
use audio::{Binding, Routing};
pub use metrics::{PacketLoss, Quiet, ScreenStats};
use screens::Screens;

#[derive(Clone)]
pub enum VoiceOutput {
    Speakers {
        device: Option<crate::AudioDevice>,
        echo_cancel: bool,
    },
    /// Discard decoded audio and report non-silent samples to the test harness.
    Test { echo_cancel: bool },
}

impl VoiceOutput {
    fn echo(&self) -> bool {
        match self {
            Self::Speakers { echo_cancel, .. } | Self::Test { echo_cancel } => *echo_cancel,
        }
    }

    fn sink(&self) -> &'static str {
        match self {
            Self::Test { .. } => "fakesink sync=false async=false",
            Self::Speakers { device: None, .. } => "autoaudiosink",
            Self::Speakers {
                device: Some(_), ..
            } => crate::voice_devices::SINK,
        }
    }

    fn configure(&self, bin: &gst::Bin) -> Result<(), ()> {
        if let Self::Speakers {
            device: Some(device),
            ..
        } = self
        {
            device.apply(&bin.by_name("output").ok_or(())?)?;
        }
        Ok(())
    }

    fn playback(&self, echo: &Echo) -> Result<gst::Pipeline, ()> {
        let description = format!(
            "audiomixer name=mix force-live=true ignore-inactive-pads=true ! audio/x-raw,format=S16LE,rate=48000,channels=1,layout=interleaved ! webrtcechoprobe name={} ! audioconvert ! audioresample ! {} name=output",
            echo.name,
            self.sink()
        );
        let pipeline = gst::parse::launch(&description)
            .map_err(|_| ())?
            .downcast::<gst::Pipeline>()
            .map_err(|_| ())?;
        self.configure(pipeline.upcast_ref())?;
        // Keep one running time even while the microphone source is stopped.
        pipeline.use_clock(Some(&gst::SystemClock::obtain()));
        Ok(pipeline)
    }
}

pub enum VoiceRxEvent {
    Connected,
    TransportLost,
    Candidate {
        line: u32,
        value: String,
    },
    /// Raw audibility for the synthetic media lab only.
    Audio {
        track: String,
        at: Instant,
    },
    Speech {
        track: String,
        at: Instant,
    },
    Failed,
}

/// Listening applies each participant's gain. Deafen silences existing
/// and future pads without losing changes to individual levels. Undeafen
/// restores them. A new receiver starts listening at unity gain.
#[derive(Default, PartialEq, Eq, Clone, Copy)]
enum OutputMode {
    #[default]
    Listening,
    Deafened,
}

#[derive(Default)]
struct Mix {
    mode: OutputMode,
    levels: HashMap<String, f64>,
    routing: Routing,
    lines: HashMap<u32, (String, String)>,
    sources: std::collections::HashSet<(u32, u32)>,
    bindings: HashMap<String, Binding>,
    microphones: HashMap<String, Arc<Mutex<metrics::Interval>>>,
}

impl Mix {
    fn update(&mut self, change: impl FnOnce(&mut Self)) {
        // A muted pad may keep receiving RTP or stop completely. Before
        // it can become audible again, discard both its accumulated loss
        // and its last sequence number. Preserve continuous listeners.
        for (pad, metrics) in &self.microphones {
            if self.branch_gain(pad) == 0.0 {
                *metrics.lock().expect("microphone stats") = metrics::Interval::default();
            }
        }
        change(self);
    }

    fn sample_speech_loss(&self) -> bool {
        let mut speech_loss = false;
        for (pad, metrics) in &self.microphones {
            let stats = metrics.lock().expect("microphone stats").sample();
            if matches!(self.bindings.get(pad), Some(Binding::Microphone(..)))
                && self.branch_gain(pad) > 0.0
                && stats.loss.is_some_and(|loss| loss.fraction() >= 0.05)
            {
                speech_loss = true;
            }
        }
        speech_loss
    }

    fn gain(&self, sid: &str) -> f64 {
        match self.mode {
            OutputMode::Listening => self.levels.get(sid).copied().unwrap_or(1.0),
            OutputMode::Deafened => 0.0,
        }
    }

    fn set_volume(&mut self, sid: &str, level: f64) {
        if level.is_finite() && !sid.is_empty() && sid.len() <= 128 {
            if level == 1.0 {
                self.levels.remove(sid);
            } else if self.levels.len() < 256 || self.levels.contains_key(sid) {
                self.levels.insert(sid.to_owned(), level.clamp(0.0, 2.0));
            }
        }
    }

    fn set_deafened(&mut self, deafened: bool) {
        self.mode = if deafened {
            OutputMode::Deafened
        } else {
            OutputMode::Listening
        };
    }
}

fn participant(msid: &str) -> &str {
    msid.split_once('|').map_or(msid, |(sid, _)| sid)
}

fn owner(pad: &gst::Pad) -> String {
    pad.property::<Option<String>>("msid")
        .map(|id| participant(&id).to_owned())
        .unwrap_or_else(|| pad.name().into())
}

pub struct VoiceReceiver {
    subscription: Option<tokio::sync::OwnedMutexGuard<()>>,
    force_relay: bool,
    echo: Option<Echo>,
    pipeline: gst::Pipeline,
    peer: gst::Element,
    candidates: Mutex<CandidateQueue>,
    negotiation: tokio::sync::Mutex<()>,
    mix: Arc<Mutex<Mix>>,
    screens: Screens,
}

impl VoiceReceiver {
    pub fn new(
        ice: &IceConfiguration,
        output: VoiceOutput,
    ) -> Result<(Self, UnboundedReceiver<VoiceRxEvent>), String> {
        Self::with_relay_policy(ice, output, false)
    }

    /// The same ICE policy applies to every publisher paired with this receiver.
    pub fn with_relay_policy(
        ice: &IceConfiguration,
        output: VoiceOutput,
        force_relay: bool,
    ) -> Result<(Self, UnboundedReceiver<VoiceRxEvent>), String> {
        Self::build(ice, output, force_relay, None)
    }

    /// Keep the call's subscriber lease until background teardown completes.
    /// Independent calls can still receive concurrently.
    pub fn with_subscription(
        ice: &IceConfiguration,
        output: VoiceOutput,
        force_relay: bool,
        lease: tokio::sync::OwnedMutexGuard<()>,
    ) -> Result<(Self, UnboundedReceiver<VoiceRxEvent>), String> {
        Self::build(ice, output, force_relay, Some(lease))
    }

    fn build(
        ice: &IceConfiguration,
        output: VoiceOutput,
        force_relay: bool,
        subscription: Option<tokio::sync::OwnedMutexGuard<()>>,
    ) -> Result<(Self, UnboundedReceiver<VoiceRxEvent>), String> {
        ensure_gstreamer().map_err(|_| "Voice media is unavailable")?;
        let echo = output.echo().then(Echo::new);
        let pipeline = match &echo {
            Some(reference) => output
                .playback(reference)
                .map_err(|_| "Echo cancellation unavailable")?,
            None => gst::Pipeline::new(),
        };
        let peer = gst::ElementFactory::make("webrtcbin")
            .property_from_str("bundle-policy", "max-bundle")
            .build()
            .map_err(|_| "WebRTC is unavailable")?;
        if force_relay {
            peer.set_property_from_str("ice-transport-policy", "relay");
        }
        if matches!(output, VoiceOutput::Test { .. }) {
            crate::ice::loopback_only(&peer)?;
        }
        pipeline
            .add(&peer)
            .map_err(|_| "Cannot initialize voice receiver")?;
        let endpoints = ice_endpoints(ice);
        if let Some(stun) = &endpoints.stun_server {
            peer.set_property("stun-server", stun);
        }
        RelayRotation::install(endpoints, |turn| {
            peer.emit_by_name::<bool>("add-turn-server", &[turn])
        });
        let (events, rx) = mpsc::unbounded_channel();
        let mix = Arc::new(Mutex::new(Mix::default()));
        let screens = Screens::default();
        wire(
            &peer,
            &pipeline,
            output,
            events,
            mix.clone(),
            echo.clone(),
            screens.clone(),
        );
        let receiver = Self {
            subscription,
            force_relay,
            echo,
            pipeline,
            mix,
            screens,
            peer,
            candidates: Mutex::default(),
            negotiation: tokio::sync::Mutex::new(()),
        };
        receiver
            .pipeline
            .set_state(gst::State::Playing)
            .map_err(|_| "Cannot start voice receiver")?;
        Ok((receiver, rx))
    }

    /// Wait for an earlier publisher that was already dropped, such as one
    /// from a push-to-talk press released during setup. Bounded, because
    /// adding a publisher reports a capture that is still in use.
    pub async fn capture_released(&self) {
        if let Some(echo) = &self.echo {
            echo.released(Duration::from_secs(5)).await;
        }
    }

    /// Only an explicit capture action adds a publisher. Echo cancellation
    /// needs this call's playback reference and clock in the same pipeline.
    pub fn publisher(
        &self,
        ice: &IceConfiguration,
        input: crate::VoiceInput,
    ) -> Result<
        (
            crate::VoicePublisher,
            UnboundedReceiver<crate::VoiceTxEvent>,
        ),
        String,
    > {
        crate::VoicePublisher::build(
            ice,
            input,
            self.force_relay,
            self.echo.as_ref().map(|e| (&self.pipeline, e)),
            false,
        )
    }

    /// Negotiate the microphone track using synthetic silence so sharing
    /// never opens a microphone. Explicit unmute can reuse the transport.
    pub fn dormant_publisher(
        &self,
        ice: &IceConfiguration,
        input: crate::VoiceInput,
    ) -> Result<
        (
            crate::VoicePublisher,
            UnboundedReceiver<crate::VoiceTxEvent>,
        ),
        String,
    > {
        crate::VoicePublisher::build(
            ice,
            input,
            self.force_relay,
            self.echo.as_ref().map(|e| (&self.pipeline, e)),
            true,
        )
    }

    /// Local playback only. Use the LiveKit participant SID (the part of
    /// the stream ID before '|'). Zero mutes, one is unity, two is the cap.
    pub fn set_volume(&self, participant_sid: &str, level: f64) {
        self.update_mix(|mix| mix.set_volume(participant_sid, level));
    }

    /// Forget a departing participant's local gain only as part of
    /// retiring their microphone and display audio routes.
    pub fn retire_participant(&self, participant_sid: &str) {
        self.update_mix(|mix| mix.retire_participant(participant_sid));
    }

    pub fn set_deafened(&self, deafened: bool) {
        self.update_mix(|mix| mix.set_deafened(deafened));
    }

    /// Install the selected participant and video track SIDs before requesting
    /// their subscriptions. Removed publications can no longer deliver frames.
    pub fn set_screens(&self, screens: Vec<(String, String, crate::FrameSink)>) {
        self.screens.select(screens);
    }

    /// Drain interval diagnostics and flag any audible microphone with
    /// at least five percent packet loss. Screens use publication IDs.
    pub fn screen_stats(&self) -> (bool, Vec<(String, ScreenStats)>) {
        let speech_loss = self.mix.lock().expect("voice mix").sample_speech_loss();
        (speech_loss, self.screens.stats())
    }

    /// Switch to exact LiveKit publication routing. Pass the complete
    /// microphone and selected display audio lists, each keyed by participant
    /// and track SID. Display audio volume is percent, independent of speech.
    pub fn set_audio_routes(
        &self,
        microphones: Vec<(String, String)>,
        screens: Vec<(String, String, u16)>,
    ) {
        self.update_mix(|mix| {
            mix.routing = Routing::Group {
                microphones,
                screens,
            }
        });
    }

    fn update_mix(&self, change: impl FnOnce(&mut Mix)) {
        self.mix.lock().expect("voice mix").update(change);
        for pad in self.peer.src_pads() {
            if let Some(gain) = self
                .pipeline
                .by_name(&branch_name(&pad))
                .and_then(|e| e.downcast::<gst::Bin>().ok())
                .and_then(|bin| bin.by_name("gain"))
            {
                let name = pad.name();
                let mix = self.mix.lock().expect("voice mix");
                gain.set_property("volume", mix.branch_gain(name.as_str()));
            }
        }
    }

    /// Apply the subscriber's initial offer or a subsequent track change.
    /// The caller discards the entire receiver if negotiation fails or is cancelled.
    pub async fn answer(&self, offer: &str) -> Result<String, String> {
        let _guard = self.negotiation.lock().await;
        let mut message =
            SDPMessage::parse_buffer(offer.as_bytes()).map_err(|_| "Invalid voice offer")?;
        if message
            .medias()
            .any(|m| !matches!(m.media(), Some("audio" | "application" | "video")))
        {
            return Err("Unsupported media in voice offer".into());
        }
        self.screens.offer(&message);
        self.update_mix(|mix| mix.offer(&message));
        let parked = if voice_sdp::legacy() {
            voice_sdp::transport_offer(&mut message, Endpoint::Subscriber)?
        } else {
            Vec::new()
        };
        let offer = WebRTCSessionDescription::new(WebRTCSDPType::Offer, message);
        self.apply("set-remote-description", &offer).await?;
        {
            let mut queue = self.candidates.lock().expect("voice candidates");
            for (line, value) in queue.drain() {
                self.add_candidate(line, &value);
            }
        }
        let (promise, result) = gst::Promise::new_future();
        self.peer
            .emit_by_name::<()>("create-answer", &[&None::<gst::Structure>, &promise]);
        let answer = tokio::time::timeout(Duration::from_secs(5), result)
            .await
            .map_err(|_| "Voice answer timed out")?
            .ok()
            .flatten()
            .and_then(|s| s.get::<WebRTCSessionDescription>("answer").ok())
            .ok_or("Cannot answer voice offer")?;
        self.apply("set-local-description", &answer).await?;
        if parked.is_empty() {
            return answer
                .sdp()
                .as_text()
                .map_err(|_| "Cannot serialize voice answer".into());
        }
        let mut wire = answer.sdp().to_owned();
        voice_sdp::answer(&parked, &mut wire, Endpoint::Subscriber)?;
        wire.as_text()
            .map_err(|_| "Cannot serialize voice answer".into())
    }

    async fn apply(
        &self,
        action: &str,
        description: &WebRTCSessionDescription,
    ) -> Result<(), String> {
        let (promise, result) = gst::Promise::new_future();
        self.peer
            .emit_by_name::<()>(action, &[description, &promise]);
        match tokio::time::timeout(Duration::from_secs(5), result)
            .await
            .map_err(|_| "Voice description timed out")?
        {
            Ok(None) => Ok(()),
            Ok(Some(reply)) if !reply.has_field("error") => Ok(()),
            _ => Err("Cannot apply voice description".into()),
        }
    }

    pub fn candidate(&self, line: u32, value: &str) {
        if value.trim().is_empty() {
            return;
        }
        let mut queue = self.candidates.lock().expect("voice candidates");
        if let Some((index, candidate)) = queue.accept(line, value.to_owned()) {
            self.add_candidate(index, &candidate);
        }
    }

    fn add_candidate(&self, line: u32, value: &str) {
        self.peer
            .emit_by_name::<()>("add-ice-candidate", &[&line, &value]);
    }
}

impl Drop for VoiceReceiver {
    fn drop(&mut self) {
        self.set_screens(Vec::new());
        self.set_deafened(true);
        let pipeline = self.pipeline.clone();
        let peer = self.peer.clone();
        let shared = self.echo.as_ref().map(|echo| echo.teardown.clone());
        let subscription = self.subscription.take();
        spawn_teardown("voice-subscription", move || {
            let deadline = Instant::now() + Duration::from_secs(3);
            while peer.property::<gstreamer_webrtc::WebRTCICEGatheringState>("ice-gathering-state")
                == gstreamer_webrtc::WebRTCICEGatheringState::Gathering
                && Instant::now() < deadline
            {
                std::thread::sleep(Duration::from_millis(50));
            }
            let _guard = shared
                .as_ref()
                .map(|lock| lock.lock().expect("echo teardown"));
            let _ = pipeline.set_state(gst::State::Null);
            drop(peer);
            drop(pipeline);
            drop(subscription);
        });
    }
}

fn wire(
    peer: &gst::Element,
    pipeline: &gst::Pipeline,
    output: VoiceOutput,
    events: UnboundedSender<VoiceRxEvent>,
    mix: Arc<Mutex<Mix>>,
    echo: Option<Echo>,
    screens: Screens,
) {
    let tx = events.clone();
    peer.connect("on-ice-candidate", false, move |args| {
        let line = args[1].get::<u32>().ok()?;
        let value = args[2].get::<String>().ok()?;
        if !value.trim().is_empty() {
            let _ = tx.send(VoiceRxEvent::Candidate { line, value });
        }
        None
    });
    let tx = events.clone();
    peer.connect_notify(Some("connection-state"), move |peer, _| {
        if peer.property::<WebRTCPeerConnectionState>("connection-state")
            == WebRTCPeerConnectionState::Connected
        {
            let _ = tx.send(VoiceRxEvent::Connected);
        }
        if matches!(
            peer.property::<WebRTCPeerConnectionState>("connection-state"),
            WebRTCPeerConnectionState::Disconnected
                | WebRTCPeerConnectionState::Failed
                | WebRTCPeerConnectionState::Closed
        ) {
            let _ = tx.send(VoiceRxEvent::TransportLost);
        }
    });
    peer.connect("on-new-transceiver", false, move |args| {
        let transceiver = args[1].get::<WebRTCRTPTransceiver>().ok()?;
        let mut caps = gst::Caps::builder("application/x-rtp")
            .field("media", "audio")
            .field("encoding-name", "OPUS")
            .field("clock-rate", 48000i32)
            .build();
        screens::append_codecs(caps.make_mut());
        transceiver.set_property("codec-preferences", caps);
        None
    });
    let tx = events.clone();
    let weak = pipeline.downgrade();
    let removed_mix = mix.clone();
    peer.connect_pad_added(move |_, pad| {
        if pad.direction() == gst::PadDirection::Src
            && let Some(pipe) = weak.upgrade()
            && screens
                .attach(&pipe, pad)
                .unwrap_or_else(|| attach(&pipe, pad, &output, tx.clone(), &mix))
                .is_err()
        {
            let _ = tx.send(VoiceRxEvent::Failed);
        }
    });
    let weak = pipeline.downgrade();
    peer.connect_pad_removed(move |_, pad| {
        let name = pad.name();
        {
            let mut mix = removed_mix.lock().expect("voice mix");
            mix.bindings.remove(name.as_str());
            mix.microphones.remove(name.as_str());
        }
        if let Some(pipe) = weak.upgrade()
            && let Some(branch) = pipe.by_name(&branch_name(pad))
        {
            branch.call_async(move |branch| detach(&pipe, branch));
        }
    });
    let weak = pipeline.downgrade();
    pipeline
        .bus()
        .expect("pipeline bus")
        .set_sync_handler(move |_, message| {
            // Adding a decoder or the mic changes the latency of the
            // shared graph. Recalculate outside the streaming callback.
            if echo.is_some()
                && matches!(message.view(), gst::MessageView::Latency(_))
                && let Some(pipe) = weak.upgrade()
            {
                pipe.call_async(|pipeline| {
                    let _ = pipeline.recalculate_latency();
                });
            }
            if matches!(message.view(), gst::MessageView::Error(_))
                && !echo.as_ref().is_some_and(|e| e.forward(message))
            {
                let _ = events.send(VoiceRxEvent::Failed);
            }
            gst::BusSyncReply::Drop
        });
}

fn link_mixer(pipe: &gst::Pipeline, branch: &gst::Bin) -> Result<(), ()> {
    let src = branch.static_pad("src").ok_or(())?;
    let mixer = pipe.by_name("mix").ok_or(())?;
    let pad = mixer.request_pad_simple("sink_%u").ok_or(())?;
    src.link(&pad)
        .map(|_| ())
        .map_err(|_| mixer.release_request_pad(&pad))
}

fn detach(pipe: &gst::Pipeline, branch: &gst::Element) {
    let _ = branch.set_state(gst::State::Null);
    if let Some(src) = branch.static_pad("src")
        && let Some(pad) = src.peer()
        && let Some(mixer) = pad.parent_element()
    {
        let _ = src.unlink(&pad);
        mixer.release_request_pad(&pad);
    }
    let _ = pipe.remove(branch);
}

fn branch_name(pad: &gst::Pad) -> String {
    format!("receive-{}", pad.name())
}

fn attach(
    pipe: &gst::Pipeline,
    pad: &gst::Pad,
    output: &VoiceOutput,
    events: UnboundedSender<VoiceRxEvent>,
    mix: &Arc<Mutex<Mix>>,
) -> Result<(), ()> {
    let branch = decoder(output)?;
    branch.set_property("name", branch_name(pad));
    let gain = branch.by_name("gain").ok_or(())?;
    let line = pad
        .property::<WebRTCRTPTransceiver>("transceiver")
        .property::<u32>("mlineindex");
    let participant = owner(pad);
    let name = pad.name().to_string();
    let counter = Arc::new(Mutex::new(metrics::Interval::default()));
    {
        let mut mix = mix.lock().expect("voice mix");
        let binding = mix.binding(line, participant.clone());
        mix.bindings.insert(name.clone(), binding);
        mix.microphones.insert(name.clone(), counter.clone());
        gain.set_property("volume", mix.branch_gain(&name));
    }
    metrics::probe(pad, move |packet| {
        counter.lock().expect("microphone stats").packet(packet)
    });
    // Ask who owns the pad for each report. The answer can change.
    let owner = |speech_only: bool| {
        let (mix, name) = (mix.clone(), name.clone());
        move || {
            let mix = mix.lock().expect("voice mix");
            let (id, speech) = mix.bindings.get(&name)?.monitor()?;
            (speech || !speech_only).then(|| id.to_owned())
        }
    };
    crate::voice_speech::monitor(&branch, owner(true), events.clone())?;
    if matches!(output, VoiceOutput::Test { .. }) {
        monitor_audio(&gain, owner(false), events)?;
    }
    let packets = branch
        .by_name("packets")
        .and_then(|e| e.static_pad("sink"))
        .ok_or(())?;
    let routes = mix.clone();
    let (output_gain, pad_name) = (gain.clone(), name.clone());
    metrics::probe(&packets, move |packet| {
        let mut mix = routes.lock().expect("voice mix");
        if let Some(level) = mix.packet(&pad_name, line, packet.ssrc, &participant) {
            output_gain.set_property("volume", level);
        }
    });
    publish(pipe, &branch, &gain, mix, &name)?;
    let sink = branch.static_pad("sink").ok_or(())?;
    pad.link(&sink).map_err(|_| ())?;
    if output.echo() {
        link_mixer(pipe, &branch)?;
    }
    branch.sync_state_with_parent().map_err(|_| ())
}

/// A level change only reaches branches already in the pipeline. One made
/// while this branch was being built must be read again once it is there.
fn publish(
    pipe: &gst::Pipeline,
    branch: &gst::Bin,
    gain: &gst::Element,
    mix: &Mutex<Mix>,
    name: &str,
) -> Result<(), ()> {
    pipe.add(branch).map_err(|_| ())?;
    let mix = mix.lock().expect("voice mix");
    gain.set_property("volume", mix.branch_gain(name));
    Ok(())
}

fn decoder(output: &VoiceOutput) -> Result<gst::Bin, ()> {
    let tail = if output.echo() {
        r#"audioresample ! capsfilter caps="audio/x-raw,format=S16LE,rate=48000,channels=1,layout=interleaved""#
            .to_owned()
    } else {
        format!("audioresample ! {} name=output", output.sink())
    };
    // A clocked speaker can wait longer than 80 ms for its first buffer.
    // Dropping PCM during that wait creates timestamp gaps that keep the
    // sink waiting. Let the speaker pace decoding. The bounded RTP queue
    // still isolates WebRTC and a stalled mixer input must not block peers.
    let playback = if output.echo() {
        "queue max-size-time=80000000 leaky=downstream"
    } else {
        "queue max-size-time=80000000"
    };
    let branch = gst::parse::bin_from_description(
        &format!(
            "queue max-size-time=200000000 leaky=downstream ! rtpopusdepay name=packets ! \
             opusdec use-inband-fec=true plc=true ! audioconvert ! audio/x-raw,format=S16LE ! \
             volume name=gain ! tee name=tracks tracks. ! {} \
             tracks. ! {playback} ! audioconvert ! {tail}",
            crate::voice_speech::BRANCH
        ),
        true,
    )
    .map_err(|_| ())?;
    if !output.echo() {
        output.configure(&branch)?;
    }
    Ok(branch)
}

fn monitor_audio(
    gain: &gst::Element,
    owner: impl Fn() -> Option<String> + Send + Sync + 'static,
    events: UnboundedSender<VoiceRxEvent>,
) -> Result<(), ()> {
    let reports = Mutex::new(None);
    gain.static_pad("src")
        .ok_or(())?
        .add_probe(gst::PadProbeType::BUFFER, move |_, info| {
            let now = Instant::now();
            let mut last = reports.lock().expect("voice sample clock");
            if last.is_none_or(|t| now.duration_since(t) >= Duration::from_millis(250))
                && let Some(buffer) = info.buffer()
                && let Ok(map) = buffer.map_readable()
                && audible(map.as_slice())
                && let Some(track) = owner()
            {
                let _ = events.send(VoiceRxEvent::Audio { track, at: now });
                *last = Some(now);
            }
            gst::PadProbeReturn::Ok
        })
        .ok_or(())?;
    Ok(())
}

fn audible(pcm: &[u8]) -> bool {
    pcm.as_chunks::<2>()
        .0
        .iter()
        .any(|sample| i16::from_le_bytes(*sample).unsigned_abs() > 128)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn deafen_covers_new_pads_and_restores_individual_levels() {
        let mut mix = Mix::default();
        let sid = participant("PA_1|TR_first");
        assert_eq!(mix.gain(sid), 1.0);
        mix.set_volume(sid, -1.0);
        assert_eq!(mix.gain("PA_1"), 0.0);
        assert_eq!(mix.gain("PA_10"), 1.0);
        mix.set_deafened(true);
        mix.set_volume("PA_2", 0.25);
        assert_eq!(mix.gain("PA_new"), 0.0);
        assert_eq!(mix.gain("PA_2"), 0.0);
        mix.set_deafened(false);
        assert_eq!(mix.gain("PA_2"), 0.25);
        assert_eq!(mix.gain(participant("PA_1|TR_replacement")), 0.0);
        mix.set_volume(sid, 3.0);
        assert_eq!(mix.gain(sid), 2.0);
    }
    #[test]
    fn deafening_while_a_pad_attaches_still_reaches_its_branch() {
        crate::ensure_gstreamer().unwrap();
        let pipe = gst::Pipeline::new();
        let mix = Mutex::new(Mix::default());
        for (index, deafened) in [true, false].into_iter().enumerate() {
            let name = format!("src_{index}");
            let branch = decoder(&VoiceOutput::Test { echo_cancel: false }).unwrap();
            let gain = branch.by_name("gain").unwrap();
            {
                let mut mix = mix.lock().unwrap();
                mix.bindings
                    .insert(name.clone(), Binding::Direct("peer".into()));
                mix.set_deafened(!deafened);
                gain.set_property("volume", mix.branch_gain(&name));
            }
            // The call changes its mind before the branch can be found.
            mix.lock().unwrap().set_deafened(deafened);
            publish(&pipe, &branch, &gain, &mix, &name).unwrap();
            let expected = if deafened { 0.0 } else { 1.0 };
            assert_eq!(gain.property::<f64>("volume"), expected);
        }
    }

    #[tokio::test]
    async fn native_voice_decodes_opus_without_opening_audio_devices() {
        loopback(false, false, false).await;
    }

    #[tokio::test]
    async fn screen_first_publisher_sends_voice_only_after_explicit_unmute() {
        loopback(false, false, true).await;
    }

    #[test]
    fn echo_mix_combines_ten_tones_and_releases_every_input() {
        if !crate::VoiceProcessing::echo_supported() {
            return;
        }
        let pipe = VoiceOutput::Test { echo_cancel: true }
            .playback(&Echo::new())
            .unwrap();
        let mut branches = Vec::new();
        for i in 4..14 {
            let branch = gst::parse::bin_from_description(&format!(
                "audiotestsrc is-live=true samplesperbuffer=480 freq={} volume=0.01 ! audioconvert", i * 100
            ), true).unwrap();
            pipe.add(&branch).unwrap();
            link_mixer(&pipe, &branch).unwrap();
            branches.push(branch);
        }
        let (tx, rx) = std::sync::mpsc::sync_channel(8);
        pipe.by_name("output")
            .unwrap()
            .static_pad("sink")
            .unwrap()
            .add_probe(gst::PadProbeType::BUFFER, move |_, info| {
                if let Some(buffer) = info.buffer()
                    && let Ok(map) = buffer.map_readable()
                {
                    let _ = tx.try_send(map.as_slice().to_vec());
                }
                gst::PadProbeReturn::Ok
            })
            .unwrap();
        pipe.set_state(gst::State::Playing).unwrap();
        let deadline = Instant::now() + Duration::from_secs(4);
        // A 10 ms frame contains an integer number of cycles of each
        // tone. Measure both phases so the sources can start independently.
        let mut heard_all = false;
        while Instant::now() < deadline {
            let Ok(frame) = rx.recv_timeout(deadline.saturating_duration_since(Instant::now()))
            else {
                break;
            };
            if frame.len() < 960 {
                continue;
            }
            heard_all = (4..14).all(|cycles| {
                let mut a = 0.0;
                let mut b = 0.0;
                for (index, bytes) in frame[..960].as_chunks::<2>().0.iter().enumerate() {
                    let value = f64::from(i16::from_le_bytes(*bytes));
                    let phase = std::f64::consts::TAU * cycles as f64 * index as f64 / 480.0;
                    a += value * phase.sin();
                    b += value * phase.cos();
                }
                a.hypot(b) / 240.0 > 150.0
            });
            if heard_all {
                break;
            }
        }
        for branch in branches {
            detach(&pipe, branch.upcast_ref());
        }
        pipe.set_state(gst::State::Null).unwrap();
        assert!(heard_all, "ten frequencies present in one output frame");
        assert!(pipe.by_name("mix").unwrap().sink_pads().is_empty());
    }

    #[tokio::test]
    async fn switching_waits_for_subscriber_teardown_after_the_worker_drops_its_receiver() {
        if !crate::VoiceProcessing::echo_supported() {
            return;
        }
        let subscription = Arc::new(tokio::sync::Mutex::new(()));
        let ice = IceConfiguration {
            ice_servers: vec![],
            expires_at: String::new(),
        };
        let (receiver, _) = VoiceReceiver::with_subscription(
            &ice,
            VoiceOutput::Test { echo_cancel: true },
            false,
            subscription.clone().lock_owned().await,
        )
        .unwrap();
        let pipeline = receiver.pipeline.clone();
        let teardown = receiver.echo.as_ref().unwrap().teardown.clone();
        {
            let _blocked = teardown.lock().unwrap();
            drop(receiver);
            assert!(subscription.try_lock().is_err());
        }
        let _next = tokio::time::timeout(Duration::from_secs(5), subscription.lock())
            .await
            .expect("subscriber lease released");
        assert_eq!(pipeline.current_state(), gst::State::Null);
    }

    #[tokio::test]
    async fn echo_playback_receives_mixed_opus_and_respects_local_mute() {
        if crate::VoiceProcessing::echo_supported() {
            loopback(true, false, false).await;
        }
    }

    #[tokio::test]
    #[ignore = "repeated live echo graph replacement, run alone with the echo plugin"]
    async fn switching_live_echo_calls_releases_every_shared_pipeline() {
        use crate::{VoiceInput, VoiceTxEvent};
        assert!(crate::VoiceProcessing::echo_supported());
        let ice = IceConfiguration {
            ice_servers: vec![],
            expires_at: String::new(),
        };
        let mut retired = Vec::new();
        for round in 0..20 {
            let (receiver, mut incoming) =
                VoiceReceiver::new(&ice, VoiceOutput::Test { echo_cancel: true }).unwrap();
            // Alternate echo alone with the synthetic browser lab's processing.
            let input = if round % 2 == 0 {
                VoiceInput::TEST
            } else {
                VoiceInput::Test(crate::VoiceProcessing {
                    noise_suppression: true,
                    automatic_gain: true,
                })
            };
            let (publisher, mut outgoing) = receiver.publisher(&ice, input).unwrap();
            let offer = publisher.offer().await.unwrap();
            publisher
                .answer(&receiver.answer(&offer).await.unwrap())
                .await
                .unwrap();
            assert!(publisher.open_gain());
            tokio::time::timeout(Duration::from_secs(12), async {
                loop {
                    tokio::select! {
                        event = incoming.recv() => match event.unwrap() {
                            VoiceRxEvent::Candidate { line, value } => publisher.candidate(line, &value),
                            VoiceRxEvent::Connected | VoiceRxEvent::Speech { .. } => {}
                            VoiceRxEvent::Audio { .. } => break,
                            VoiceRxEvent::Failed | VoiceRxEvent::TransportLost => panic!("subscriber failed"),
                        },
                        event = outgoing.recv() => match event.unwrap() {
                            VoiceTxEvent::Candidate { line, value } => receiver.candidate(line, &value),
                            VoiceTxEvent::Connected => {}
                            VoiceTxEvent::Failed | VoiceTxEvent::TransportLost => panic!("publisher failed"),
                        },
                    }
                }
            }).await.expect("decoded live audio before replacement");
            retired.push(receiver.pipeline.downgrade());
            // Start the next call while asynchronous teardown is still in progress.
            // Exercise both orders with each processing configuration.
            if round % 4 < 2 {
                drop(publisher);
                drop(receiver);
            } else {
                drop(receiver);
                drop(publisher);
            }
            println!("Retired live echo call {}", round + 1);
        }
        assert!(crate::drain_teardowns(Duration::from_secs(10)));
        tokio::time::timeout(Duration::from_secs(3), async {
            while retired.iter().any(|pipeline| pipeline.upgrade().is_some()) {
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        })
        .await
        .expect("all playback pipelines released");
    }

    #[tokio::test]
    async fn native_voice_adapts_to_packet_loss_and_recovers() {
        loopback(false, true, false).await;
    }

    #[tokio::test]
    async fn a_new_speaker_is_heard_on_a_media_line_someone_else_used() {
        use crate::{VoiceInput, VoicePublisher, VoiceTxEvent};
        let ice = IceConfiguration {
            ice_servers: vec![],
            expires_at: String::new(),
        };
        let (subscriber, mut incoming) =
            VoiceReceiver::new(&ice, VoiceOutput::Test { echo_cancel: false }).unwrap();
        let (publisher, mut outgoing) = VoicePublisher::new(&ice, VoiceInput::TEST).unwrap();
        let offer = publisher.offer().await.unwrap();
        // Name the track as the SFU would. Only the publication changes.
        let owned = |peer: &str, track: &str| {
            offer
                .lines()
                .filter(|line| !line.contains("msid:"))
                .flat_map(|line| {
                    let name = line
                        .starts_with("a=mid:")
                        .then(|| format!("a=msid:{peer}|x {track}"));
                    [Some(line.to_owned()), name].into_iter().flatten()
                })
                .map(|line| line + "\r\n")
                .collect::<String>()
        };
        assert!(owned("a", "b").contains("a=ssrc:"));
        subscriber.set_audio_routes(vec![("PA_one".into(), "TR_one".into())], vec![]);
        let answer = subscriber.answer(&owned("PA_one", "TR_one")).await.unwrap();
        publisher.answer(&answer).await.unwrap();
        for next in [Some("PA_two"), None] {
            let speaker = if next.is_some() { "PA_one" } else { "PA_two" };
            tokio::time::timeout(Duration::from_secs(12), async {
                loop {
                    tokio::select! {
                        event = incoming.recv() => match event.unwrap() {
                            VoiceRxEvent::Candidate { line, value } => publisher.candidate(line, &value),
                            VoiceRxEvent::Audio { track, .. } if track == speaker => break,
                            VoiceRxEvent::Failed | VoiceRxEvent::TransportLost => panic!("subscriber failed"),
                            _ => {}
                        },
                        event = outgoing.recv() => match event.unwrap() {
                            VoiceTxEvent::Candidate { line, value } => subscriber.candidate(line, &value),
                            VoiceTxEvent::Connected => {}
                            VoiceTxEvent::Failed | VoiceTxEvent::TransportLost => panic!("publisher failed"),
                        },
                    }
                }
            })
            .await
            .unwrap_or_else(|_| panic!("{speaker} was not heard"));
            if let Some(peer) = next {
                subscriber.answer(&owned(peer, "TR_two")).await.unwrap();
                subscriber.set_audio_routes(vec![(peer.into(), "TR_two".into())], vec![]);
            }
        }
        drop(subscriber);
        drop(publisher);
        assert!(crate::drain_teardowns(Duration::from_secs(10)));
    }

    async fn loopback(echo_cancel: bool, loss: bool, dormant: bool) {
        use crate::{VoiceInput, VoicePublisher, VoiceTxEvent};
        let ice = IceConfiguration {
            ice_servers: vec![],
            expires_at: String::new(),
        };
        let (subscriber, mut incoming) =
            VoiceReceiver::new(&ice, VoiceOutput::Test { echo_cancel }).unwrap();
        let (heard, mut playback) = mpsc::channel(1);
        if echo_cancel {
            subscriber
                .pipeline
                .by_name("output")
                .unwrap()
                .static_pad("sink")
                .unwrap()
                .add_probe(gst::PadProbeType::BUFFER, move |_, info| {
                    if let Some(buffer) = info.buffer()
                        && let Ok(map) = buffer.map_readable()
                        && audible(map.as_slice())
                    {
                        let _ = heard.try_send(());
                    }
                    gst::PadProbeReturn::Ok
                })
                .unwrap();
        }
        let (publisher, mut outgoing) = if dormant {
            subscriber.dormant_publisher(&ice, VoiceInput::TEST)
        } else {
            VoicePublisher::new(&ice, VoiceInput::TEST)
        }
        .unwrap();
        let offer = publisher.offer().await.unwrap();
        let answer = subscriber.answer(&offer).await.unwrap();
        assert!(answer.contains("a=recvonly"));
        publisher.answer(&answer).await.unwrap();
        let mut allowed = !dormant;
        let sid = tokio::time::timeout(Duration::from_secs(12), async {
            loop {
                tokio::select! {
                    event = incoming.recv() => match event.unwrap() {
                        VoiceRxEvent::Candidate { line, value } => publisher.candidate(line, &value),
                        VoiceRxEvent::Connected | VoiceRxEvent::Speech { .. } => {},
                        VoiceRxEvent::Failed | VoiceRxEvent::TransportLost => panic!("subscriber failed"),
                        VoiceRxEvent::Audio { track, .. } => {
                            assert!(allowed);
                            break track;
                        },
                    },
                    event = outgoing.recv() => match event.unwrap() {
                        VoiceTxEvent::Candidate {line,value}=>subscriber.candidate(line,&value),
                        VoiceTxEvent::Connected => if !allowed {
                            publisher.set_muted(true);
                            tokio::time::sleep(Duration::from_millis(200)).await;
                            assert!(!std::iter::from_fn(|| incoming.try_recv().ok())
                                .any(|event| matches!(event, VoiceRxEvent::Audio { .. })));
                            assert_eq!(publisher.resume_silent(), crate::Resumed::Ready);
                            assert!(publisher.open_gain());
                            allowed = true;
                        },
                        VoiceTxEvent::Failed | VoiceTxEvent::TransportLost=>panic!("publisher failed"),
                    }
                }
            }
        }).await.expect("decoded Opus voice");
        assert!(!sid.is_empty());
        if loss {
            publisher.exercise_loss().await;
        }
        async fn audio(rx: &mut UnboundedReceiver<VoiceRxEvent>) {
            loop {
                match rx.recv().await.unwrap() {
                    VoiceRxEvent::Audio { .. } => return,
                    VoiceRxEvent::Failed | VoiceRxEvent::TransportLost => {
                        panic!("subscriber failed")
                    }
                    _ => {}
                }
            }
        }
        if echo_cancel {
            tokio::time::timeout(Duration::from_secs(3), playback.recv())
                .await
                .expect("mixed output")
                .unwrap();
        }
        subscriber.set_volume(&sid, 0.0);
        while let Ok(event) = incoming.try_recv() {
            assert!(!matches!(event, VoiceRxEvent::Failed));
        }
        assert!(
            tokio::time::timeout(Duration::from_millis(600), audio(&mut incoming))
                .await
                .is_err()
        );
        if echo_cancel {
            let _ = playback.try_recv();
            assert!(
                tokio::time::timeout(Duration::from_millis(300), playback.recv())
                    .await
                    .is_err()
            );
        }
        subscriber.set_deafened(true);
        subscriber.set_volume(&sid, 1.0);
        assert!(
            tokio::time::timeout(Duration::from_millis(600), audio(&mut incoming))
                .await
                .is_err()
        );
        subscriber.set_deafened(false);
        tokio::time::timeout(Duration::from_secs(3), audio(&mut incoming))
            .await
            .expect("voice resumes");
        if echo_cancel {
            tokio::time::timeout(Duration::from_secs(3), playback.recv())
                .await
                .expect("mixed output resumes")
                .unwrap();
            let (local, mut messages) = subscriber.publisher(&ice, VoiceInput::TEST).unwrap();
            assert!(local.offer().await.unwrap().contains("m=audio"));
            assert!(subscriber.publisher(&ice, VoiceInput::TEST).is_err());
            let dsp = subscriber.pipeline.by_name("processing").unwrap();
            assert!(dsp.property::<bool>("echo-cancel"));
            assert_eq!(
                dsp.property::<String>("probe"),
                subscriber.echo.as_ref().unwrap().name
            );
            let mic = subscriber.pipeline.by_name("input").unwrap();
            assert!(local.open_gain());
            gst::element_error!(mic, gst::ResourceError::Read, ("synthetic capture loss"));
            assert!(!local.open_gain());
            assert!(
                subscriber
                    .pipeline
                    .by_name("gain")
                    .unwrap()
                    .property::<bool>("mute")
            );
            assert!(
                std::iter::from_fn(|| messages.try_recv().ok())
                    .any(|event| matches!(event, VoiceTxEvent::Failed))
            );
            assert!(
                !std::iter::from_fn(|| incoming.try_recv().ok())
                    .any(|event| matches!(event, VoiceRxEvent::Failed))
            );
            drop(local);
            assert!(crate::drain_teardowns(Duration::from_secs(10)));
            assert!(subscriber.pipeline.by_name("processing").is_none());
            assert!(subscriber.pipeline.by_name("mix").is_some());
            // A second press right after the first must not find the
            // microphone still held by the first one's teardown.
            for _ in 0..3 {
                subscriber.capture_released().await;
                let (retry, _) = subscriber.publisher(&ice, VoiceInput::TEST).unwrap();
                assert!(retry.offer().await.unwrap().contains("m=audio"));
                drop(retry);
            }
        }
        drop(subscriber);
        drop(publisher);
        assert!(crate::drain_teardowns(Duration::from_secs(10)));
    }
    #[test]
    #[ignore = "requires CLARITY_TEST_SPEECH_WAV pointing to several seconds of synthesized speech"]
    fn speech_survives_opus_and_disappears_on_local_mute() {
        ensure_gstreamer().unwrap();
        let path = std::env::var("CLARITY_TEST_SPEECH_WAV").unwrap();
        for muted in [false, true] {
            let pipe = gst::Pipeline::new();
            let source = gst::parse::bin_from_description(
                "filesrc name=file ! wavparse ! audioconvert ! audioresample ! audio/x-raw,format=S16LE,rate=48000,channels=1 ! opusenc bitrate=32000 audio-type=voice ! rtpopuspay pt=111 ! identity sync=true",
                true,
            ).unwrap();
            source
                .by_name("file")
                .unwrap()
                .set_property("location", &path);
            let branch = decoder(&VoiceOutput::Test { echo_cancel: false }).unwrap();
            branch
                .by_name("gain")
                .unwrap()
                .set_property("volume", if muted { 0.0f64 } else { 1.0 });
            let (events, mut reports) = mpsc::unbounded_channel();
            crate::voice_speech::monitor(&branch, || Some("test".into()), events).unwrap();
            pipe.add_many([&source, &branch]).unwrap();
            source.link(&branch).unwrap();
            pipe.set_state(gst::State::Playing).unwrap();
            let result = pipe.bus().unwrap().timed_pop_filtered(
                gst::ClockTime::from_seconds(20),
                &[gst::MessageType::Error, gst::MessageType::Eos],
            );
            pipe.set_state(gst::State::Null).unwrap();
            assert_eq!(result.unwrap().type_(), gst::MessageType::Eos);
            let mut count = 0;
            while let Ok(event) = reports.try_recv() {
                assert!(matches!(event, VoiceRxEvent::Speech {track, ..} if track == "test"));
                count += 1;
            }
            println!("muted={muted}, speech reports={count}");
            if muted {
                assert_eq!(count, 0);
            } else {
                assert!(count >= 4);
            }
        }
    }

    #[test]
    fn silence_and_quantization_noise_do_not_count_as_voice() {
        assert!(!audible(&[0, 0, 1, 0, 255, 255]));
        assert!(audible(&i16::MIN.to_le_bytes()));
        assert!(audible(&200i16.to_le_bytes()));
    }
}
