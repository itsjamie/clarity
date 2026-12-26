//! Receive-only voice media. Each remote audio pad owns an independent
//! decoder and volume. No source or capture device is opened here.
use crate::{
    broadcast::CandidateQueue,
    ensure_gstreamer,
    ice::{RelayRotation, ice_endpoints},
    teardown::spawn_teardown,
    timers::OnTime,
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
mod follow;
mod guests;
mod hold;
#[cfg(test)]
mod listen_test;
mod metrics;
mod output;
pub(crate) mod peer;
mod screens;
use crate::voice_sdp::{self, Endpoint};
use audio::{Binding, Routing};
use follow::Follow;
pub(crate) use guests::CallMix;
use guests::Listed;
#[cfg(test)]
pub(crate) use guests::tests::EmptyCall;
pub use metrics::{PacketLoss, Quiet, ScreenStats};
pub(crate) use output::PCM;
use output::Speakers;
pub use output::{SpeakersId, VoiceOutput};
use screens::Screens;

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
    /// A microphone heard at its place on the playback clock.
    Speech {
        track: String,
        at: Instant,
    },
    /// These speakers failed or were unplugged. The call goes on without.
    SpeakersLost(SpeakersId),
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
    echo: Echo,
    speakers: Speakers,
    pipeline: gst::Pipeline,
    peer: gst::Element,
    candidates: Mutex<CandidateQueue>,
    negotiation: tokio::sync::Mutex<()>,
    mix: Arc<Mutex<Mix>>,
    screens: Screens,
    listed: Listed,
    _on_time: OnTime,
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
        let echo = Echo::new();
        let (pipeline, speakers) = output
            .playback(&echo)
            .map_err(|()| "Audio output unavailable")?;
        let peer = gst::ElementFactory::make("webrtcbin")
            .property_from_str("bundle-policy", "max-bundle")
            .build()
            .map_err(|_| "WebRTC is unavailable")?;
        if force_relay {
            peer.set_property_from_str("ice-transport-policy", "relay");
        }
        if output == VoiceOutput::Test || crate::ice::local_only() {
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
        let listed = Listed::new(&pipeline, &speakers, output.clone());

        let sources = screens.clone();
        crate::repair::ask_media_server(&peer, move |source| sources.sends(source));
        wire(
            &peer,
            &pipeline,
            output,
            events,
            mix.clone(),
            (echo.clone(), speakers.clone()),
            screens.clone(),
        );
        let receiver = Self {
            subscription,
            force_relay,
            echo,
            speakers,
            pipeline,
            mix,
            screens,
            peer,
            candidates: Mutex::default(),
            negotiation: tokio::sync::Mutex::new(()),
            listed,
            _on_time: OnTime::new(),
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
        self.echo.released(Duration::from_secs(5)).await;
    }

    /// Play through these from now on. The call goes on meanwhile.
    pub fn use_output(&self, output: &VoiceOutput) -> Result<SpeakersId, String> {
        let speakers = self
            .speakers
            .replace(output)
            .map_err(|()| "Audio output unavailable")?;
        self.listed.moved(output);
        Ok(speakers)
    }

    /// The speakers chosen last.
    pub fn speakers(&self) -> SpeakersId {
        self.speakers.current()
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
            Some((&self.pipeline, &self.echo)),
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
            Some((&self.pipeline, &self.echo)),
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

    /// What decodes the first selected screen, if anything does.
    #[cfg(test)]
    pub(crate) fn screen_decoder(&self) -> Option<gst::Pipeline> {
        self.screens.decoder()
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
        update_gains(&self.peer, &self.pipeline, &self.mix);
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
        let shared = self.echo.teardown.clone();
        let subscription = self.subscription.take();
        spawn_teardown("voice-subscription", move || {
            let deadline = Instant::now() + Duration::from_secs(3);
            while peer.property::<gstreamer_webrtc::WebRTCICEGatheringState>("ice-gathering-state")
                == gstreamer_webrtc::WebRTCICEGatheringState::Gathering
                && Instant::now() < deadline
            {
                std::thread::sleep(Duration::from_millis(50));
            }
            let _guard = shared.lock().expect("echo teardown");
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
    (echo, speakers): (Echo, Speakers),
    screens: Screens,
) {
    receive_tracks(peer, pipeline, output, events.clone(), mix, screens);
    wire_bus(pipeline, echo, speakers, events);
}

pub(crate) fn transport_events(peer: &gst::Element, events: &UnboundedSender<VoiceRxEvent>) {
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
}

fn receive_tracks(
    peer: &gst::Element,
    pipeline: &gst::Pipeline,
    output: VoiceOutput,
    events: UnboundedSender<VoiceRxEvent>,
    mix: Arc<Mutex<Mix>>,
    screens: Screens,
) {
    transport_events(peer, &events);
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
    let rtp = peer.downcast_ref::<gst::Bin>();
    if let Some(rtp) = rtp.and_then(|peer| peer.by_name("rtpbin")) {
        let mix = mix.clone();
        rtp.connect("new-jitterbuffer", false, move |args| {
            let queue = args[1].get::<gst::Element>().ok()?;
            let source = args[3].get::<u32>().ok()?;
            let mix = mix.lock().expect("voice mix");
            if mix.sources.iter().any(|(_, sound)| *sound == source) {
                follow::start_short(&queue);
            }
            None
        });
    }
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
    peer.connect_pad_removed(move |peer, pad| {
        let name = pad.name();
        {
            let mut mix = removed_mix.lock().expect("voice mix");
            mix.bindings.remove(name.as_str());
            mix.microphones.remove(name.as_str());
        }
        if let Some(pipe) = weak.upgrade()
            && let Some(branch) = pipe.by_name(&format!("receive-{}-{}", peer.name(), pad.name()))
        {
            branch.call_async(move |branch| detach(&pipe, branch));
        }
    });
}

fn wire_bus(
    pipeline: &gst::Pipeline,
    echo: Echo,
    speakers: Speakers,
    events: UnboundedSender<VoiceRxEvent>,
) {
    let weak = pipeline.downgrade();
    pipeline
        .bus()
        .expect("pipeline bus")
        .set_sync_handler(move |_, message| {
            match message.view() {
                // Speakers say how long they need once they know. Everything
                // else in this pipeline changes it, too. Recalculate outside
                // the streaming callback.
                gst::MessageView::Latency(_) => {
                    if let Some(pipe) = weak.upgrade() {
                        pipe.call_async(|pipeline| {
                            let _ = pipeline.recalculate_latency();
                        });
                    }
                }
                gst::MessageView::Warning(warning)
                    if warning.error().is::<gst::ResourceError>() =>
                {
                    if let Some(id) = speakers.sent(message) {
                        let _ = events.send(VoiceRxEvent::SpeakersLost(id));
                    }
                }
                gst::MessageView::Error(_) if !echo.forward(message) => {
                    let _ = events.send(VoiceRxEvent::Failed);
                }
                _ => {}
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

/// Takes a branch out of a call that may be ending. The pipeline must not start
/// it again on its way to a stop. Nor may the branch wait for room in the mixer,
/// which gets none any more then, while the pipeline waits for the branch.
fn detach(pipe: &gst::Pipeline, branch: &gst::Element) {
    branch.set_locked_state(true);
    let src = branch.static_pad("src");
    if let Some(src) = &src {
        src.push_event(gst::event::FlushStart::new());
    }
    let _ = branch.set_state(gst::State::Null);
    if let Some(src) = src
        && let Some(pad) = src.peer()
        && let Some(mixer) = pad.parent_element()
    {
        let _ = src.unlink(&pad);
        mixer.release_request_pad(&pad);
    }
    let _ = pipe.remove(branch);
}

fn branch_name(pad: &gst::Pad) -> String {
    let parent = pad.parent_element().map(|p| p.name()).unwrap_or_default();
    format!("receive-{parent}-{}", pad.name())
}

fn update_gains(peer: &gst::Element, pipeline: &gst::Pipeline, mix: &Mutex<Mix>) {
    for pad in peer.src_pads() {
        if let Some(gain) = pipeline
            .by_name(&branch_name(&pad))
            .and_then(|e| e.downcast::<gst::Bin>().ok())
            .and_then(|bin| bin.by_name("gain"))
        {
            let mix = mix.lock().expect("voice mix");
            gain.set_property("volume", mix.branch_gain(pad.name().as_str()));
        }
    }
}

fn attach(
    pipe: &gst::Pipeline,
    pad: &gst::Pad,
    output: &VoiceOutput,
    events: UnboundedSender<VoiceRxEvent>,
    mix: &Arc<Mutex<Mix>>,
) -> Result<(), ()> {
    let branch = decoder()?;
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
    let stats = counter.clone();
    metrics::probe(pad, move |packet| {
        stats.lock().expect("microphone stats").packet(packet)
    });
    let route = audio::MonitorRoute::install(&branch)?;
    let owner = |speech_only: bool| {
        let (mix, name, counter) = (mix.clone(), name.clone(), counter.clone());
        let route = route.clone();
        move || {
            let mix = mix.lock().expect("voice mix");
            if !Arc::ptr_eq(mix.microphones.get(&name)?, &counter) {
                return None;
            }
            let (id, speech) = mix.bindings.get(&name)?.monitor()?;
            ((!speech_only || (speech && route.current())) && mix.branch_gain(&name) > 0.0)
                .then(|| id.to_owned())
        }
    };
    let heard = events.clone();
    crate::voice_speech::monitor(&branch, owner(true), move |track, at| {
        let _ = heard.send(VoiceRxEvent::Speech { track, at });
    })?;
    if *output == VoiceOutput::Test {
        monitor_audio(&gain, owner(false), events)?;
    }
    let packets = branch
        .by_name("packets")
        .and_then(|e| e.static_pad("sink"))
        .ok_or(())?;
    let routes = mix.clone();
    let (output_gain, pad_name) = (gain.clone(), name.clone());
    let decoded = gain.static_pad("src").ok_or(())?;
    let voice = Follow::default();
    let follow = voice.clone();
    metrics::probe(&packets, move |packet| {
        let mut mix = routes.lock().expect("voice mix");
        if let Some(level) = mix.packet(&pad_name, line, packet.ssrc, &participant) {
            let marker = route.changed();
            output_gain.set_property("volume", level);
            follow.start_over();
            drop(mix);
            decoded.push_event(marker);
        }
    });
    publish(pipe, &branch, &gain, mix, &name)?;
    voice.connect(pipe, pad, &branch)?;
    let sink = branch.static_pad("sink").ok_or(())?;
    pad.link(&sink).map_err(|_| ())?;
    link_mixer(pipe, &branch)?;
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

/// One voice on its way to the mixer. The first queue keeps a slow decoder
/// from holding up the network, and takes everything that waited for a lost
/// packet at once. The one before the mixer has room for the longest hold,
/// which the mixer itself does not. Split the meter off *after* Follow
/// discarded late frames and assigned playback times on the mixed pad.
/// Only the meter waits for the clock. Its bounded queue cannot stall
/// playback, including while the user listens to several people.
fn decoder() -> Result<gst::Bin, ()> {
    gst::parse::bin_from_description(
        &format!(
            "queue max-size-time=500000000 leaky=downstream ! rtpopusdepay name=packets ! \
             opusdec use-inband-fec=true plc=true ! audioconvert ! audio/x-raw,format=S16LE ! \
             volume name=gain ! queue max-size-time=500000000 leaky=downstream ! audioconvert ! \
             audioresample ! capsfilter name=mixed caps=\"{}\" ! tee name=tracks \
             tracks. ! queue max-size-time=500000000 leaky=downstream ! clocksync ! {} \
             tracks. ! identity silent=true",
            output::PCM,
            crate::voice_speech::METER,
        ),
        true,
    )
    .map_err(|_| ())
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
            let branch = decoder().unwrap();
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
    async fn voices_are_mixed_without_opening_audio_devices_and_respect_local_mute() {
        loopback(false, false).await;
    }

    #[tokio::test]
    async fn screen_first_publisher_sends_voice_only_after_explicit_unmute() {
        loopback(false, true).await;
    }

    #[test]
    fn the_mix_combines_ten_tones_and_releases_every_input() {
        ensure_gstreamer().unwrap();
        let (pipe, _speakers) = VoiceOutput::Test.playback(&Echo::new()).unwrap();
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
        pipe.by_name("played")
            .unwrap()
            .static_pad("src")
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
            // Two channels of 480 samples. One is enough to look at.
            if frame.len() < 1920 {
                continue;
            }
            heard_all = (4..14).all(|cycles| {
                let mut a = 0.0;
                let mut b = 0.0;
                let left = frame[..1920].as_chunks::<4>().0.iter();
                for (index, bytes) in left.map(|both| [both[0], both[1]]).enumerate() {
                    let value = f64::from(i16::from_le_bytes(bytes));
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
        // Only the silence that keeps the mixer going stays.
        assert_eq!(pipe.by_name("mix").unwrap().sink_pads().len(), 1);
    }

    #[test]
    fn the_sound_of_a_shared_app_reaches_the_speakers_in_stereo() {
        ensure_gstreamer().unwrap();
        let (pipe, _speakers) = VoiceOutput::Test.playback(&Echo::new()).unwrap();
        let app = gst::parse::bin_from_description(
            "audiotestsrc is-live=true samplesperbuffer=480 freq=880 volume=0.4 \
             ! audio/x-raw,channels=1 ! audioconvert mix-matrix=\"<<(float)1.0>, <(float)0.0>>\" \
             ! audio/x-raw,rate=48000,channels=2,channel-mask=(bitmask)0x3 \
             ! opusenc bitrate=96000 ! rtpopuspay pt=111",
            true,
        )
        .unwrap();
        let branch = decoder().unwrap();
        pipe.add_many([&app, &branch]).unwrap();
        app.link(&branch).unwrap();
        link_mixer(&pipe, &branch).unwrap();
        let (tx, rx) = std::sync::mpsc::sync_channel(8);
        let played = pipe.by_name("played").unwrap().static_pad("src").unwrap();
        played
            .add_probe(gst::PadProbeType::BUFFER, move |_, info| {
                let peaks = info.buffer().and_then(|buffer| {
                    let map = buffer.map_readable().ok()?;
                    let mut peaks = [0u16; 2];
                    for both in map.as_slice().as_chunks::<4>().0 {
                        let both = [[both[0], both[1]], [both[2], both[3]]];
                        for (peak, bytes) in peaks.iter_mut().zip(both) {
                            *peak = i16::from_le_bytes(bytes).unsigned_abs().max(*peak);
                        }
                    }
                    Some(peaks)
                });
                let _ = peaks.map(|peaks| tx.try_send(peaks));
                gst::PadProbeReturn::Ok
            })
            .unwrap();
        pipe.set_state(gst::State::Playing).unwrap();
        let heard = std::iter::from_fn(|| rx.recv_timeout(Duration::from_secs(4)).ok())
            .take(400)
            .find(|[left, right]| left.max(right) > &8_000);
        for branch in [&app, &branch] {
            detach(&pipe, branch.upcast_ref());
        }
        pipe.set_state(gst::State::Null).unwrap();
        let [left, right] = heard.expect("the tone");
        assert!(right < left / 20, "left {left}, right {right}");
    }

    #[test]
    fn a_call_holds_no_request_for_a_picture_back() {
        let ice = IceConfiguration {
            ice_servers: vec![],
            expires_at: String::new(),
        };
        let (receiver, _events) = VoiceReceiver::new(&ice, VoiceOutput::Test).unwrap();
        assert!(crate::playback::expected_bandwidth(&receiver.peer) > 1e7);
    }

    #[tokio::test]
    async fn switching_waits_for_subscriber_teardown_after_the_worker_drops_its_receiver() {
        let subscription = Arc::new(tokio::sync::Mutex::new(()));
        let ice = IceConfiguration {
            ice_servers: vec![],
            expires_at: String::new(),
        };
        let (receiver, _) = VoiceReceiver::with_subscription(
            &ice,
            VoiceOutput::Test,
            false,
            subscription.clone().lock_owned().await,
        )
        .unwrap();
        let pipeline = receiver.pipeline.clone();
        let teardown = receiver.echo.teardown.clone();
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
            let (receiver, mut incoming) = VoiceReceiver::new(&ice, VoiceOutput::Test).unwrap();
            // Alternate echo alone with everything a call does by default.
            let input = VoiceInput::Test(crate::VoiceProcessing {
                echo_cancellation: true,
                noise_suppression: round % 2 == 1,
                automatic_gain: round % 2 == 1,
            });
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
                            _ => panic!("subscriber failed"),
                        },
                        event = outgoing.recv() => match event.unwrap() {
                            VoiceTxEvent::Candidate { line, value } => receiver.candidate(line, &value),
                            VoiceTxEvent::Connected => {}
                            _ => panic!("publisher failed"),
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
        loopback(true, false).await;
    }

    #[tokio::test]
    async fn a_new_speaker_is_heard_on_a_media_line_someone_else_used() {
        use crate::{VoiceInput, VoicePublisher, VoiceTxEvent};
        let ice = IceConfiguration {
            ice_servers: vec![],
            expires_at: String::new(),
        };
        let (subscriber, mut incoming) = VoiceReceiver::new(&ice, VoiceOutput::Test).unwrap();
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
                            _ => panic!("publisher failed"),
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

    async fn loopback(loss: bool, dormant: bool) {
        use crate::{VoiceInput, VoicePublisher, VoiceTxEvent};
        let ice = IceConfiguration {
            ice_servers: vec![],
            expires_at: String::new(),
        };
        let (subscriber, mut incoming) = VoiceReceiver::new(&ice, VoiceOutput::Test).unwrap();
        let (heard, mut playback) = mpsc::channel(1);
        subscriber
            .pipeline
            .by_name("played")
            .unwrap()
            .static_pad("src")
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
                        VoiceRxEvent::Audio { track, .. } => {
                            assert!(allowed);
                            break track;
                        },
                        _ => panic!("subscriber failed"),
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
                        _ => panic!("publisher failed"),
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
        tokio::time::timeout(Duration::from_secs(3), playback.recv())
            .await
            .expect("mixed output")
            .unwrap();
        subscriber.set_volume(&sid, 0.0);
        while let Ok(event) = incoming.try_recv() {
            assert!(!matches!(event, VoiceRxEvent::Failed));
        }
        assert!(
            tokio::time::timeout(Duration::from_millis(600), audio(&mut incoming))
                .await
                .is_err()
        );
        let _ = playback.try_recv();
        assert!(
            tokio::time::timeout(Duration::from_millis(300), playback.recv())
                .await
                .is_err()
        );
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
        tokio::time::timeout(Duration::from_secs(3), playback.recv())
            .await
            .expect("mixed output resumes")
            .unwrap();
        // Other processing, then another microphone, while someone speaks.
        let (before, _) = publisher.chain_for_test();
        for (input, another) in [
            (VoiceInput::Test(crate::VoiceProcessing::available()), false),
            (VoiceInput::TEST, true),
        ] {
            if another {
                publisher.pretend_another_microphone();
            }
            let cleans = !another && crate::VoiceProcessing::supported();
            assert_eq!(publisher.use_input(input), crate::Resumed::Ready);
            tokio::time::sleep(Duration::from_millis(300)).await;
            let (source, element) = publisher.chain_for_test();
            assert_eq!(source != before, another);
            assert_eq!(element, if cleans { "webrtcdsp" } else { "identity" });
            assert!(publisher.captures());
            let _ = playback.try_recv();
            tokio::time::timeout(Duration::from_secs(3), playback.recv())
                .await
                .expect("the voice goes on")
                .unwrap();
        }
        change_speakers(&subscriber, &mut incoming).await;
        drop(publisher);
        share_the_pipeline(&subscriber, &ice, &mut incoming).await;
        drop(subscriber);
        assert!(crate::drain_teardowns(Duration::from_secs(10)));
    }

    /// Every change takes over while the voices go on, and only the newest
    /// speakers are listened to.
    async fn change_speakers(
        subscriber: &VoiceReceiver,
        incoming: &mut UnboundedReceiver<VoiceRxEvent>,
    ) {
        let feed = subscriber.pipeline.by_name("played").unwrap();
        let feed = feed.static_pad("src").unwrap();
        let playing = || feed.peer().unwrap().parent_element().unwrap();
        let first = playing();
        let before = subscriber.speakers();
        // Two choices at once. The second counts.
        subscriber.use_output(&VoiceOutput::Silent).unwrap();
        let chosen = subscriber.use_output(&VoiceOutput::Test).unwrap();
        assert_ne!(before, chosen);
        assert_eq!(subscriber.speakers(), chosen);
        tokio::time::timeout(Duration::from_secs(3), async {
            let speakers = || {
                let all = subscriber.pipeline.children().into_iter();
                all.filter(|e| e.factory().is_some_and(|f| f.name() == "fakesink"))
                    .filter(|e| e.name() != "reference")
                    .count()
            };
            while playing() == first || speakers() > 1 {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await
        .expect("the speakers before are gone");
        assert_eq!(first.current_state(), gst::State::Null);
        let next = playing();
        let complaint = |sink: &gst::Element| {
            let late = gst::message::Warning::builder(gst::ResourceError::Write, "gone");
            subscriber.speakers.sent(&late.src(sink).build())
        };
        assert_eq!(complaint(&first), None, "that is about nobody now");
        assert_eq!(complaint(&next), Some(chosen));
        gst::element_warning!(next, gst::StreamError::Format, ("not about the device"));
        gst::element_warning!(next, gst::ResourceError::Write, ("synthetic loss"));
        let mut lost = Vec::new();
        while let Ok(event) = incoming.try_recv() {
            match event {
                VoiceRxEvent::SpeakersLost(id) => lost.push(id),
                VoiceRxEvent::Failed => panic!("losing speakers ends nothing"),
                _ => {}
            }
        }
        assert_eq!(lost, [chosen]);
        let (heard, mut played) = mpsc::channel(1);
        next.static_pad("sink")
            .unwrap()
            .add_probe(gst::PadProbeType::BUFFER, move |_, _| {
                let _ = heard.try_send(());
                gst::PadProbeReturn::Ok
            });
        tokio::time::timeout(Duration::from_secs(3), played.recv())
            .await
            .expect("the new speakers play")
            .unwrap();
    }

    /// The microphone lives beside the voices, one at a time.
    async fn share_the_pipeline(
        subscriber: &VoiceReceiver,
        ice: &IceConfiguration,
        incoming: &mut UnboundedReceiver<VoiceRxEvent>,
    ) {
        use crate::{VoiceInput, VoiceProcessing, VoiceTxEvent};
        subscriber.capture_released().await;
        let input = VoiceInput::Test(VoiceProcessing::available());
        let (local, mut messages) = subscriber.publisher(ice, input).unwrap();
        assert!(local.offer().await.unwrap().contains("m=audio"));
        assert!(subscriber.publisher(ice, VoiceInput::TEST).is_err());
        if VoiceProcessing::echo_supported() {
            let dsp = subscriber.pipeline.by_name("processing").unwrap();
            assert!(dsp.property::<bool>("echo-cancel"));
            assert_eq!(dsp.property::<String>("probe"), subscriber.echo.name);
        }
        let mic = subscriber.pipeline.by_name("input").unwrap();
        assert!(local.open_gain());
        gst::element_error!(mic, gst::ResourceError::Read, ("synthetic capture loss"));
        assert!(!local.captures());
        assert!(
            subscriber
                .pipeline
                .by_name("gain")
                .unwrap()
                .property::<bool>("mute")
        );
        assert!(
            std::iter::from_fn(|| messages.try_recv().ok())
                .any(|event| matches!(event, VoiceTxEvent::InputLost))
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
            let (retry, _) = subscriber.publisher(ice, VoiceInput::TEST).unwrap();
            assert!(retry.offer().await.unwrap().contains("m=audio"));
            drop(retry);
        }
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
            let branch = decoder().unwrap();
            branch
                .by_name("gain")
                .unwrap()
                .set_property("volume", if muted { 0.0f64 } else { 1.0 });
            let out = gst::ElementFactory::make("fakesink")
                .property("sync", false)
                .build()
                .unwrap();
            let (events, mut reports) = mpsc::unbounded_channel();
            crate::voice_speech::monitor(
                &branch,
                || Some("test".into()),
                move |track, at| {
                    let _ = events.send(VoiceRxEvent::Speech { track, at });
                },
            )
            .unwrap();
            pipe.add_many([source.upcast_ref(), branch.upcast_ref(), &out])
                .unwrap();
            source.link(&branch).unwrap();
            branch.link(&out).unwrap();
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
