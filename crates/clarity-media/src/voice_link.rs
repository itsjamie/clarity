//! Direct group media, one transport per publisher, listener and source.
//! Native capture is encoded once. Before the SFU transport can see RTP,
//! a pad probe distributes packets to the selected peers. STUN, DTLS, SDP
//! and ICE don't need any of the caller's audio or screen content.
use crate::{
    FrameSink, ScreenStats, VoiceReceiver, VoiceRxEvent,
    broadcast::CandidateQueue,
    ice::{ice_endpoints, local_only, loopback_only},
    teardown::spawn_teardown,
    voice_rx::{peer::Listener, transport_events},
    voice_tx::rate::Report,
};
use clarity_protocol::{IceConfiguration, PeerSource};
use gstreamer::{self as gst, prelude::*};
use gstreamer_sdp::SDPMessage;
use gstreamer_webrtc::{self as rtc, WebRTCSessionDescription};
use std::{
    sync::{Arc, Mutex, Weak},
    time::Duration,
};
use tokio::sync::mpsc;

mod picture;
#[cfg(test)]
mod tests;

const FAILED: &str = "Direct media could not start";
type Events = mpsc::UnboundedReceiver<VoiceRxEvent>;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Track {
    Mic,
    Screen,
    Sound,
}

fn track(pad: &gst::Pad) -> Option<Track> {
    match pad.property::<Option<String>>("msid").as_deref()? {
        "clarity-voice" => Some(Track::Mic),
        "clarity-screen" | "clarity-av1" => Some(Track::Screen),
        "clarity-sound" => Some(Track::Sound),
        _ => None,
    }
}

struct Feed {
    track: Track,
    app: gst::Element,
}

impl Feed {
    fn push(&self, packet: &gst::Buffer) {
        // Keep the encoded payload and RTP clock. The destination has its
        // own pipeline clock, starting at the beginning of this subscription.
        let mut copy = packet.clone();
        let data = copy.make_mut();
        data.set_pts(None);
        data.set_dts(None);
        let _: gst::FlowReturn = self.app.emit_by_name("push-buffer", &[&copy]);
    }
}

#[derive(Default)]
struct Targets {
    forward: Vec<Track>,
    peers: Vec<Weak<Feed>>,
    pictures: picture::Requests,
}

/// The default plan sends nothing. A server route opens only the named
/// sources. A direct sender owns its input feeds until drop. Dropping
/// the plan permanently closes the path to the server on every pad.
pub struct PeerOutputs {
    targets: Arc<Mutex<Targets>>,
    publisher: gst::glib::WeakRef<gst::Element>,
}

impl PeerOutputs {
    pub(crate) fn install(publisher: &gst::Element) -> Result<Self, String> {
        let targets = Arc::new(Mutex::new(Targets::default()));
        for pad in publisher.sink_pads() {
            inspect(&pad, Arc::downgrade(&targets)).ok_or(FAILED)?;
        }
        let weak = Arc::downgrade(&targets);
        publisher.connect_pad_added(move |_, pad| {
            if pad.direction() == gst::PadDirection::Sink {
                inspect(pad, weak.clone()).expect("RTP routing probe");
            }
        });
        Ok(Self {
            targets,
            publisher: publisher.downgrade(),
        })
    }

    pub fn forward(&self, sources: &[PeerSource]) {
        let mut targets = self.targets.lock().expect("media plan");
        targets.forward.clear();
        for source in sources {
            match source {
                PeerSource::Microphone => targets.forward.push(Track::Mic),
                PeerSource::Screen { sound, .. } => {
                    targets.forward.push(Track::Screen);
                    if *sound {
                        targets.forward.push(Track::Sound);
                    }
                }
            }
        }
    }

    fn input(&self, kind: Track) -> Option<(gst::Pad, gst::Caps)> {
        let pad = self
            .publisher
            .upgrade()?
            .sink_pads()
            .into_iter()
            .find(|p| p.is_linked() && track(p) == Some(kind))?;
        Some((pad.peer()?, pad.current_caps()?))
    }

    fn register(&self, feeds: &[Arc<Feed>]) {
        let mut targets = self.targets.lock().expect("media plan");
        targets.peers.retain(|f| f.strong_count() != 0);
        targets.peers.extend(feeds.iter().map(Arc::downgrade));
    }
}

fn inspect(pad: &gst::Pad, targets: Weak<Mutex<Targets>>) -> Option<gst::PadProbeId> {
    pad.add_probe(
        gst::PadProbeType::BUFFER | gst::PadProbeType::BUFFER_LIST,
        move |pad, info| {
            let (Some(targets), Some(kind)) = (targets.upgrade(), track(pad)) else {
                return gst::PadProbeReturn::Drop;
            };
            let (forward, peers) = {
                let targets = targets.lock().expect("media plan");
                (
                    targets.forward.contains(&kind),
                    targets
                        .peers
                        .iter()
                        .filter_map(Weak::upgrade)
                        .filter(|feed| feed.track == kind)
                        .collect::<Vec<_>>(),
                )
            };
            for feed in peers {
                if let Some(packet) = info.buffer() {
                    feed.push(packet);
                } else if let Some(list) = info.buffer_list() {
                    for packet in list.iter_owned() {
                        feed.push(&packet);
                    }
                }
            }
            if forward {
                gst::PadProbeReturn::Ok
            } else {
                gst::PadProbeReturn::Drop
            }
        },
    )
}

struct Sender {
    pipe: gst::Pipeline,
    feeds: Vec<Arc<Feed>>,
    stats: Arc<Mutex<Option<Report>>>,
    last: Mutex<Option<u32>>,
}

impl Drop for Sender {
    fn drop(&mut self) {
        self.feeds.clear();
        let pipe = self.pipe.clone();
        spawn_teardown("group-peer-sender", move || {
            let _ = pipe.set_state(gst::State::Null);
        });
    }
}

enum Role {
    Sender(Sender),
    Listener(Listener),
}

pub struct PeerTransport {
    role: Role,
    peer: gst::Element,
    candidates: Mutex<CandidateQueue>,
    source: PeerSource,
}

fn transport(ice: &IceConfiguration, test: bool) -> Result<gst::Element, String> {
    let peer = gst::ElementFactory::make("webrtcbin")
        .property_from_str("bundle-policy", "max-bundle")
        .build()
        .map_err(|_| FAILED)?;
    if test || local_only() {
        loopback_only(&peer)?;
    }
    let endpoints = ice_endpoints(ice);
    if let Some(stun) = endpoints.stun_server {
        peer.set_property("stun-server", stun);
    }
    for turn in endpoints.turn_servers {
        peer.emit_by_name::<bool>("add-turn-server", &[&turn]);
    }
    Ok(peer)
}

impl PeerTransport {
    pub fn listen(
        receiver: &VoiceReceiver,
        ice: &IceConfiguration,
        participant: &str,
        source: &PeerSource,
        test: bool,
    ) -> Result<(Self, Events), String> {
        let peer = transport(ice, test)?;
        let (tx, rx) = mpsc::unbounded_channel();
        let listener = receiver.listen_to_peer(&peer, participant, source, test, tx)?;
        Ok((
            Self {
                role: Role::Listener(listener),
                peer,
                candidates: Mutex::default(),
                source: source.clone(),
            },
            rx,
        ))
    }

    pub fn send(
        outputs: &PeerOutputs,
        ice: &IceConfiguration,
        source: &PeerSource,
        test: bool,
    ) -> Result<(Self, Events), String> {
        let peer = transport(ice, test)?;
        let pipe = gst::Pipeline::new();
        pipe.add(&peer).map_err(|_| FAILED)?;
        let mut sender = Sender {
            pipe,
            feeds: Vec::new(),
            stats: Arc::default(),
            last: Mutex::default(),
        };
        let (tx, rx) = mpsc::unbounded_channel();
        transport_events(&peer, &tx);
        sender
            .pipe
            .bus()
            .ok_or(FAILED)?
            .set_sync_handler(move |_, message| {
                if matches!(message.view(), gst::MessageView::Error(_)) {
                    let _ = tx.send(VoiceRxEvent::Failed);
                }
                gst::BusSyncReply::Drop
            });
        let tracks: &[Track] = match source {
            PeerSource::Microphone => &[Track::Mic],
            PeerSource::Screen { sound: false, .. } => &[Track::Screen],
            PeerSource::Screen { sound: true, .. } => &[Track::Screen, Track::Sound],
        };
        for &kind in tracks {
            let (input, caps) = outputs.input(kind).ok_or(FAILED)?;
            let app = gst::parse::launch("appsrc is-live=true format=time do-timestamp=true max-bytes=0 max-buffers=256 leaky-type=downstream")
                .map_err(|_| FAILED)?;
            app.set_property("caps", &caps);
            sender.pipe.add(&app).map_err(|_| FAILED)?;
            let pad = peer.request_pad_simple("sink_%u").ok_or(FAILED)?;
            pad.set_property(
                "msid",
                if kind == Track::Mic {
                    "voice"
                } else {
                    "screen"
                },
            );
            let transceiver = pad.property::<rtc::WebRTCRTPTransceiver>("transceiver");
            transceiver.set_property("direction", rtc::WebRTCRTPTransceiverDirection::Sendonly);
            transceiver.set_property("do-nack", kind == Track::Screen);
            transceiver.set_property("codec-preferences", &caps);
            app.static_pad("src")
                .ok_or(FAILED)?
                .link(&pad)
                .map_err(|_| FAILED)?;
            let feed = Arc::new(Feed { track: kind, app });
            if kind == Track::Screen {
                picture::bridge(&peer, &feed, &input, &outputs.targets)?;
            }
            sender.feeds.push(feed);
        }
        sender
            .pipe
            .set_state(gst::State::Playing)
            .map_err(|_| FAILED)?;
        outputs.register(&sender.feeds);
        Ok((
            Self {
                role: Role::Sender(sender),
                peer,
                candidates: Mutex::default(),
                source: source.clone(),
            },
            rx,
        ))
    }

    pub fn playback(&self, deafened: bool, level: f64, display: Option<(&str, FrameSink, u16)>) {
        if let Role::Listener(listener) = &self.role {
            listener.playback(deafened, level, display);
        }
    }

    pub fn screen_stats(&self) -> (bool, Vec<(String, ScreenStats)>) {
        match &self.role {
            Role::Listener(listener) => listener.stats(),
            Role::Sender(_) => (false, vec![]),
        }
    }

    /// Read only fresh RTCP report blocks for this connection's primary
    /// source. Schedule the next read without blocking the audio controls.
    pub fn upload_limited(&self) -> Option<bool> {
        let Role::Sender(sender) = &self.role else {
            return None;
        };
        let caps = self.peer.static_pad("sink_0")?.current_caps()?;
        let ssrc = caps.structure(0)?.get::<u32>("ssrc").ok()?;
        let result = sender.stats.lock().expect("peer feedback").take();
        let stats = sender.stats.clone();
        let promise = gst::Promise::with_change_func(move |reply| {
            if let Ok(Some(reply)) = reply
                && let Some(report) = Report::parse(reply, ssrc)
            {
                *stats.lock().expect("peer feedback") = Some(report);
            }
        });
        self.peer
            .emit_by_name::<()>("get-stats", &[&None::<gst::Pad>, &promise]);
        let result = result?;
        let mut last = sender.last.lock().expect("peer feedback");
        if let Some(prior) = *last {
            let delta = result.highest.wrapping_sub(prior);
            if delta == 0 || delta >= 1 << 31 {
                return None;
            }
        }
        *last = Some(result.highest);
        Some(result.loss >= 13)
    }

    pub fn candidate(&self, line: u32, value: String) {
        if let Some((line, value)) = self
            .candidates
            .lock()
            .expect("peer ICE")
            .accept(line, value)
        {
            self.peer
                .emit_by_name::<()>("add-ice-candidate", &[&line, &value]);
        }
    }

    async fn apply(&self, signal: &str, sdp: &WebRTCSessionDescription) -> Result<(), String> {
        let (promise, reply) = gst::Promise::new_future();
        self.peer.emit_by_name::<()>(signal, &[sdp, &promise]);
        let response = tokio::time::timeout(Duration::from_secs(5), reply)
            .await
            .map_err(|_| FAILED)?
            .map_err(|_| FAILED)?;
        if response.is_some_and(|r| r.has_field("error")) {
            return Err(FAILED.into());
        }
        Ok(())
    }

    async fn local(&self, kind: &str) -> Result<String, String> {
        let (promise, reply) = gst::Promise::new_future();
        self.peer.emit_by_name::<()>(
            &format!("create-{kind}"),
            &[&None::<gst::Structure>, &promise],
        );
        let description = tokio::time::timeout(Duration::from_secs(5), reply)
            .await
            .map_err(|_| FAILED)?
            .map_err(|_| FAILED)?
            .ok_or(FAILED)?
            .get::<WebRTCSessionDescription>(kind)
            .map_err(|_| FAILED)?;
        self.apply("set-local-description", &description).await?;
        description.sdp().as_text().map_err(|_| FAILED.into())
    }

    pub async fn offer(&self) -> Result<String, String> {
        if !matches!(self.role, Role::Sender(_)) {
            return Err(FAILED.into());
        }
        // The first caps carry the SSRC used for feedback and stream mapping.
        tokio::time::timeout(Duration::from_secs(4), async {
            while self
                .peer
                .sink_pads()
                .iter()
                .any(|pad| pad.current_caps().is_none())
            {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .map_err(|_| FAILED)?;
        self.local("offer").await
    }

    pub async fn describe(&self, sdp: &str) -> Result<Option<String>, String> {
        let message = SDPMessage::parse_buffer(sdp.as_bytes()).map_err(|_| FAILED)?;
        if !message
            .medias()
            .map(|m| m.media().unwrap_or_default())
            .eq(self.source.media_lines().iter().copied())
        {
            return Err(FAILED.into());
        }
        let kind = match &self.role {
            Role::Sender(_) => rtc::WebRTCSDPType::Answer,
            Role::Listener(listener) => {
                listener.offer(&message);
                rtc::WebRTCSDPType::Offer
            }
        };
        self.apply(
            "set-remote-description",
            &WebRTCSessionDescription::new(kind, message),
        )
        .await?;
        for (line, value) in self.candidates.lock().expect("peer ICE").drain() {
            self.peer
                .emit_by_name::<()>("add-ice-candidate", &[&line, &value]);
        }
        match self.role {
            Role::Sender(_) => Ok(None),
            Role::Listener(_) => self.local("answer").await.map(Some),
        }
    }
}
