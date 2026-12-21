//! Receive-only voice media. Each remote audio pad owns an independent
//! decoder and volume. No source or capture device is opened here.
use crate::{
    broadcast::CandidateQueue,
    ensure_gstreamer,
    ice::{RelayRotation, ice_endpoints},
    teardown::spawn_teardown,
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

#[derive(Clone)]
pub enum VoiceOutput {
    System,
    Selected(crate::AudioDevice),
    /// Discard decoded audio and report non-silent samples to the test harness.
    Test,
}
pub enum VoiceRxEvent {
    Connected,
    Candidate { line: u32, value: String },
    Audio { track: String, at: Instant },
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
}

impl Mix {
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
    pipeline: gst::Pipeline,
    peer: gst::Element,
    candidates: Mutex<CandidateQueue>,
    negotiation: tokio::sync::Mutex<()>,
    mix: Arc<Mutex<Mix>>,
}

impl VoiceReceiver {
    pub fn new(
        ice: &IceConfiguration,
        output: VoiceOutput,
    ) -> Result<(Self, UnboundedReceiver<VoiceRxEvent>), String> {
        ensure_gstreamer().map_err(|_| "Voice media is unavailable")?;
        let pipeline = gst::Pipeline::new();
        let peer = gst::ElementFactory::make("webrtcbin")
            .property_from_str("bundle-policy", "max-bundle")
            .build()
            .map_err(|_| "WebRTC is unavailable")?;
        if matches!(output, VoiceOutput::Test) {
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
        wire(&peer, &pipeline, output, events, mix.clone());
        let receiver = Self {
            pipeline,
            mix,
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

    /// Local playback only. Use the LiveKit participant SID (the part of
    /// the stream ID before '|'). Zero mutes, one is unity, two is the cap.
    pub fn set_volume(&self, participant_sid: &str, level: f64) {
        self.update_mix(|mix| mix.set_volume(participant_sid, level));
    }

    pub fn set_deafened(&self, deafened: bool) {
        self.update_mix(|mix| mix.set_deafened(deafened));
    }

    fn update_mix(&self, change: impl FnOnce(&mut Mix)) {
        change(&mut self.mix.lock().expect("voice mix"));
        for pad in self.peer.src_pads() {
            if let Some(gain) = self
                .pipeline
                .by_name(&branch_name(&pad))
                .and_then(|e| e.downcast::<gst::Bin>().ok())
                .and_then(|bin| bin.by_name("gain"))
            {
                let sid = owner(&pad);
                gain.set_property("volume", self.mix.lock().expect("voice mix").gain(&sid));
            }
        }
    }

    /// Apply the subscriber's initial offer or a subsequent track change.
    /// The caller discards the entire receiver if negotiation fails or is cancelled.
    pub async fn answer(&self, offer: &str) -> Result<String, String> {
        let _guard = self.negotiation.lock().await;
        let message =
            SDPMessage::parse_buffer(offer.as_bytes()).map_err(|_| "Invalid voice offer")?;
        if message
            .medias()
            .any(|m| !matches!(m.media(), Some("audio" | "application")))
        {
            return Err("Unsupported media in voice offer".into());
        }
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
        answer
            .sdp()
            .as_text()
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
        self.set_deafened(true);
        let pipeline = self.pipeline.clone();
        let peer = self.peer.clone();
        spawn_teardown("voice-subscription", move || {
            let deadline = Instant::now() + Duration::from_secs(3);
            while peer.property::<gstreamer_webrtc::WebRTCICEGatheringState>("ice-gathering-state")
                == gstreamer_webrtc::WebRTCICEGatheringState::Gathering
                && Instant::now() < deadline
            {
                std::thread::sleep(Duration::from_millis(50));
            }
            let _ = pipeline.set_state(gst::State::Null);
        });
    }
}

fn wire(
    peer: &gst::Element,
    pipeline: &gst::Pipeline,
    output: VoiceOutput,
    events: UnboundedSender<VoiceRxEvent>,
    mix: Arc<Mutex<Mix>>,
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
            let _ = tx.send(VoiceRxEvent::Failed);
        }
    });
    peer.connect("on-new-transceiver", false, move |args| {
        let transceiver = args[1].get::<WebRTCRTPTransceiver>().ok()?;
        let opus = gst::Caps::builder("application/x-rtp")
            .field("media", "audio")
            .field("encoding-name", "OPUS")
            .field("clock-rate", 48000i32)
            .build();
        transceiver.set_property("codec-preferences", opus);
        None
    });
    let tx = events.clone();
    let weak = pipeline.downgrade();
    peer.connect_pad_added(move |_, pad| {
        if pad.direction() == gst::PadDirection::Src
            && let Some(pipe) = weak.upgrade()
            && attach(&pipe, pad, &output, tx.clone(), &mix).is_err()
        {
            let _ = tx.send(VoiceRxEvent::Failed);
        }
    });
    let weak = pipeline.downgrade();
    peer.connect_pad_removed(move |_, pad| {
        if let Some(pipe) = weak.upgrade()
            && let Some(branch) = pipe.by_name(&branch_name(pad))
        {
            branch.call_async(move |branch| {
                let _ = branch.set_state(gst::State::Null);
                let _ = pipe.remove(branch);
            });
        }
    });
    pipeline
        .bus()
        .expect("pipeline bus")
        .set_sync_handler(move |_, message| {
            if matches!(message.view(), gst::MessageView::Error(_)) {
                let _ = events.send(VoiceRxEvent::Failed);
            }
            gst::BusSyncReply::Drop
        });
}

fn branch_name(pad: &gst::Pad) -> String {
    format!("receive-{}", pad.name())
}

fn attach(
    pipe: &gst::Pipeline,
    pad: &gst::Pad,
    output: &VoiceOutput,
    events: UnboundedSender<VoiceRxEvent>,
    mix: &Mutex<Mix>,
) -> Result<(), ()> {
    let sink = match output {
        VoiceOutput::Test => "fakesink sync=false async=false",
        VoiceOutput::System => "autoaudiosink",
        VoiceOutput::Selected(_) => crate::voice_devices::SINK,
    };
    let branch=gst::parse::bin_from_description(&format!(
      "queue max-size-time=200000000 leaky=downstream ! rtpopusdepay ! opusdec use-inband-fec=true plc=true ! audioconvert ! audio/x-raw,format=S16LE ! volume name=gain ! audioconvert ! audioresample ! {sink} name=output"
    ),true).map_err(|_|())?;
    if let VoiceOutput::Selected(device) = output {
        device.apply(&branch.by_name("output").ok_or(())?)?;
    }
    branch.set_property("name", branch_name(pad));
    let gain = branch.by_name("gain").ok_or(())?;
    // Meter after the local gain so mute and deafen also suppress activity.
    {
        let track = owner(pad);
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
                {
                    let _ = events.send(VoiceRxEvent::Audio {
                        track: track.clone(),
                        at: now,
                    });
                    *last = Some(now);
                }
                gst::PadProbeReturn::Ok
            });
    }
    pipe.add(&branch).map_err(|_| ())?;
    let sid = owner(pad);
    gain.set_property("volume", mix.lock().expect("voice mix").gain(&sid));
    let sink = branch.static_pad("sink").ok_or(())?;
    pad.link(&sink).map_err(|_| ())?;
    branch.sync_state_with_parent().map_err(|_| ())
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
    #[tokio::test]
    async fn native_voice_decodes_opus_without_opening_audio_devices() {
        use crate::{VoiceInput, VoicePublisher, VoiceTxEvent};
        let ice = IceConfiguration {
            ice_servers: vec![],
            expires_at: String::new(),
        };
        let (subscriber, mut incoming) = VoiceReceiver::new(&ice, VoiceOutput::Test).unwrap();
        let (publisher, mut outgoing) = VoicePublisher::new(&ice, VoiceInput::Test).unwrap();
        let offer = publisher.offer().await.unwrap();
        let answer = subscriber.answer(&offer).await.unwrap();
        assert!(answer.contains("a=recvonly"));
        publisher.answer(&answer).await.unwrap();
        let sid = tokio::time::timeout(Duration::from_secs(12), async {
            loop {
                tokio::select! {
                    event = incoming.recv() => match event.unwrap() {
                        VoiceRxEvent::Candidate { line, value } => publisher.candidate(line, &value),
                        VoiceRxEvent::Connected => {},
                        VoiceRxEvent::Failed => panic!("subscriber failed"),
                        VoiceRxEvent::Audio { track, .. } => break track,
                    },
                    event = outgoing.recv() => match event.unwrap() {
                        VoiceTxEvent::Candidate {line,value}=>subscriber.candidate(line,&value),
                        VoiceTxEvent::Connected=>{},
                        VoiceTxEvent::Failed=>panic!("publisher failed"),
                    }
                }
            }
        }).await.expect("decoded Opus voice");
        assert!(!sid.is_empty());
        async fn audio(rx: &mut UnboundedReceiver<VoiceRxEvent>) {
            loop {
                match rx.recv().await.unwrap() {
                    VoiceRxEvent::Audio { .. } => return,
                    VoiceRxEvent::Failed => panic!("subscriber failed"),
                    _ => {}
                }
            }
        }
        subscriber.set_volume(&sid, 0.0);
        assert!(
            tokio::time::timeout(Duration::from_millis(600), audio(&mut incoming))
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
        drop(subscriber);
        drop(publisher);
        assert!(crate::drain_teardowns(Duration::from_secs(10)));
    }
    #[test]
    fn silence_and_quantization_noise_do_not_count_as_voice() {
        assert!(!audible(&[0, 0, 1, 0, 255, 255]));
        assert!(audible(&i16::MIN.to_le_bytes()));
        assert!(audible(&200i16.to_le_bytes()));
    }
}
