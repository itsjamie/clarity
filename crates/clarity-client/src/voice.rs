//! Group LiveKit signaling over a Clarity-controlled group lease.
//! A call owns its sockets and media, including during negotiation.
use crate::presence::{GroupSession, PresenceConfig};
pub use clarity_media::{
    AudioDevice, MicTest, SpeakerTest, TestSound, VoiceDevices, VoiceInput, VoiceOutput,
    VoiceProcessing,
};
use clarity_media::{Resumed, VoicePublisher, VoiceReceiver, VoiceRxEvent, VoiceTxEvent};
use clarity_protocol::{GroupCommand, GroupReply, IceConfiguration, MediaPreference};
use futures_util::{SinkExt, StreamExt};
use livekit_protocol::{
    self as lk, SignalTarget, signal_request::Message as Out, signal_response::Message as In,
};
use prost::Message as _;
use std::{
    collections::BTreeMap,
    sync::{Arc, Mutex, Weak},
    time::Duration,
};
use tokio::{
    net::TcpStream,
    runtime::Handle,
    sync::{mpsc, oneshot, watch},
    task::JoinHandle,
    time::{Instant, timeout},
};
use tokio_tungstenite::{
    MaybeTlsStream, WebSocketStream,
    tungstenite::{Message, client::IntoClientRequest, http::header::ORIGIN},
};
use tracing::instrument::WithSubscriber;

type Socket = WebSocketStream<MaybeTlsStream<TcpStream>>;
mod audio;
mod screen_channel;
use screen_channel::{Catalog, Control};
mod recovery;
use crate::session_guard::Sample;
pub use recovery::VoiceEnd;
use recovery::{Failure, Recovery};
type Result<T> = std::result::Result<T, Failure>;
const LOST: Failure = Failure::Transport;
const INVALID: Failure = Failure::Stop("unexpected voice signal");
const WAIT: Duration = Duration::from_secs(15);

mod audience;
mod share;
pub use clarity_media::ScreenEncoding;
use share::Share;
pub use share::{ShareAudio, ShareNotice, ShareStatus, SoundGone, share_applications};
mod quality;
pub use clarity_media::{PacketLoss, ScreenStats};
pub use quality::ScreenQuality;
mod peers;
use peers::PeerCall;
pub use peers::VoiceRouting;
mod screens;
pub use screens::{FirstFrame, RefreshAttempt, RemoteScreen, WATCH_LIMIT};
mod press;
use press::Transmission;
pub use press::{VoicePress, VoiceRelease, voice_press};

pub enum VoiceCommand {
    /// Apply this call's routing choice to both directions and all sources.
    Server(bool),
    /// Share this. It takes the place of what is shared, whose viewers go on
    /// watching unless the encoding needs another codec.
    Share {
        source: Box<crate::SourceConfig>,
        motion: bool,
        audio: ShareAudio,
        encoding: ScreenEncoding,
    },
    PauseShare(bool),
    StopShare,
    Watch {
        peer: VoicePeer,
        enable: bool,
    },
    ScreenQuality {
        peer: VoicePeer,
        save: bool,
    },
    ScreenVolume {
        peer: VoicePeer,
        percent: u16,
    },
    Hold(VoicePress),
    Unmute,
    Mute,
    Deafen(bool),
    Volume {
        peer: VoicePeer,
        level: f64,
    },
}

#[derive(Clone, PartialEq, Eq)]
pub struct VoicePeer {
    pub sid: String,
    pub code: String,
    /// Latest advertised microphone publication. A listen-only
    /// participant and a muted publication are both silent.
    pub microphone: RemoteMic,
    pub screen: RemoteScreen,
}

impl VoicePeer {
    // A publication update must not invalidate a pending volume command.
    pub fn same_participant(&self, other: &Self) -> bool {
        self.sid == other.sid && self.code == other.code
    }
}

/// A participant starts Silent. Each full participant update replaces
/// the previous state. Only an unmuted audio microphone is Open. Removal
/// or departure retires the participant and its publication state.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RemoteMic {
    Silent,
    Open,
}

fn microphone(track: &lk::TrackInfo) -> bool {
    track.source() == lk::TrackSource::Microphone && track.r#type == i32::from(lk::TrackType::Audio)
}

impl RemoteMic {
    fn from_tracks(tracks: &[lk::TrackInfo]) -> Self {
        if tracks.iter().any(|t| microphone(t) && !t.muted) {
            Self::Open
        } else {
            Self::Silent
        }
    }
}
impl std::fmt::Debug for VoicePeer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("VoicePeer { .. }")
    }
}

struct Roster {
    catalog: Catalog,
    local: String,
    peers: std::collections::BTreeMap<String, (VoicePeer, Vec<String>)>,
}
impl Roster {
    fn peer(&self, sid: &str) -> Option<&VoicePeer> {
        self.peers.get(sid).map(|(peer, _)| peer)
    }

    /// A fresh connection starts empty. Join and participant updates replace
    /// each listed peer's publications. Subscribe only to new microphone
    /// SIDs, even when muted. LiveKit retires subscriptions on unpublish
    /// or departure. A signaling failure discards the entire roster.
    fn update(&mut self, participants: Vec<lk::ParticipantInfo>) -> Vec<String> {
        let mut subscribe = Vec::new();
        for participant in participants {
            let sid = &participant.sid;
            if sid == &self.local || sid.is_empty() || sid.len() > 128 {
                continue;
            }
            if participant.state() == lk::participant_info::State::Disconnected {
                self.catalog.leave(sid);
                self.peers.remove(sid);
            } else if let Some(code) = clarity_protocol::code::normalize(&participant.name)
                && (self.peers.len() < 128 || self.peers.contains_key(sid))
            {
                let tracks: Vec<_> = participant
                    .tracks
                    .iter()
                    .filter(|t| microphone(t) && !t.sid.is_empty() && t.sid.len() <= 128)
                    .map(|t| t.sid.clone())
                    .collect();
                for track in &tracks {
                    if !self
                        .peers
                        .get(sid)
                        .is_some_and(|(_, prior)| prior.contains(track))
                    {
                        subscribe.push(track.clone());
                    }
                }
                let screen = self.catalog.update(
                    &participant,
                    self.peers.get(sid).map(|(peer, _)| peer),
                    &code,
                );
                self.peers.insert(
                    sid.clone(),
                    (
                        VoicePeer {
                            sid: sid.clone(),
                            code,
                            screen,
                            microphone: RemoteMic::from_tracks(&participant.tracks),
                        },
                        tracks,
                    ),
                );
            }
        }
        subscribe
    }

    fn snapshot(&self) -> Vec<VoicePeer> {
        self.peers.values().map(|(peer, _)| peer.clone()).collect()
    }

    async fn reconcile_screens(
        &self,
        socket: &mut Socket,
        receiver: &VoiceReceiver,
        prior: Vec<String>,
    ) -> Result<()> {
        self.routes(receiver);
        let current = self.screen_tracks();
        for (subscribe, from, other) in [(false, &prior, &current), (true, &current, &prior)] {
            let changed = from
                .iter()
                .filter(|id| !other.contains(id))
                .cloned()
                .collect();
            subscriptions(socket, changed, subscribe).await?;
        }
        for request in self.restored_layers(&prior) {
            send(socket, request).await?;
        }
        Ok(())
    }
}

async fn subscriptions(
    socket: &mut Socket,
    track_sids: Vec<String>,
    subscribe: bool,
) -> Result<()> {
    if !track_sids.is_empty() {
        send(
            socket,
            Out::Subscription(lk::UpdateSubscription {
                track_sids,
                subscribe,
                ..Default::default()
            }),
        )
        .await?;
    }
    Ok(())
}

/// Subscribers to the local video in this call's authorized route plan.
/// The desktop resolves connection IDs against its roster. Diagnostics
/// report only the count, never the video or participant IDs.
#[derive(Clone, PartialEq, Eq)]
pub struct ScreenAudience {
    pub video: String,
    pub viewers: Vec<String>,
}

impl std::fmt::Debug for ScreenAudience {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ScreenAudience")
            .field("count", &self.viewers.len())
            .finish()
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum VoiceEvent {
    Audience(ScreenAudience),
    Sharing(ShareStatus),
    ShareNotice(ShareNotice),
    /// A relay-only candidate was signaled. This does not imply ICE success.
    PublisherRelayCandidate,
    SubscriberRelayCandidate,
    Recovering,
    RestoredDeafened,
    Connected,
    Publishing,
    Muted,
    Speech {
        peer: VoicePeer,
        at: std::time::Instant,
    },
    /// The others can hear this person speak.
    OwnSpeech {
        at: std::time::Instant,
    },
    /// Audibility on a selected display track in the synthetic lab.
    ScreenSound,
    Audio {
        peer: VoicePeer,
        at: std::time::Instant,
    },
    Deafened,
    Listening,
    Roster(Vec<VoicePeer>),
    /// The microphone did not start, or it stopped while it was open.
    InputFailed,
    /// The chosen speakers are gone or refuse. The call goes on in silence.
    SpeakersGone,
    /// They play again, or others do that were chosen since.
    SpeakersBack,
    AudioUnavailable,
    Ended(VoiceEnd),
}

// Only a weak reference crosses into the UI. A synchronous gain cut
// must not wait for SDP, ICE or a blocked signaling write.
#[derive(Clone, Default)]
struct MicGate(Arc<Mutex<Binding<Weak<VoicePublisher>>>>);

/// Vacant accepts the first gated publisher. Bound can be replaced on
/// reconnect. Retired is terminal, including for late capture setup.
#[derive(Default)]
enum Binding<T> {
    #[default]
    Vacant,
    Bound(T),
    Retired,
}

impl<T> Binding<T> {
    fn bind(&mut self, value: T) -> bool {
        if matches!(self, Self::Retired) {
            return false;
        }
        *self = Self::Bound(value);
        true
    }
    fn retire(&mut self) -> Option<T> {
        match std::mem::replace(self, Self::Retired) {
            Self::Bound(value) => Some(value),
            _ => None,
        }
    }
}
impl MicGate {
    fn silence(&self) {
        if let Binding::Bound(weak) = &*self.0.lock().expect("voice gate")
            && let Some(publisher) = weak.upgrade()
        {
            publisher.silence()
        }
    }
    fn bind(&self, media: &Arc<VoicePublisher>) -> bool {
        self.0
            .lock()
            .expect("voice gate")
            .bind(Arc::downgrade(media))
    }
    fn retire(&self) {
        let prior = self.0.lock().expect("voice gate").retire();
        if let Some(publisher) = prior.and_then(|p| p.upgrade()) {
            publisher.retire();
        }
    }
}

// The command port is handed to the UI only with the matching ICE event.
// A queued unmute or key press cannot cross a transport generation.
enum Delivery {
    Event(Box<VoiceEvent>),
    Ready(mpsc::UnboundedSender<VoiceCommand>, Hearing),
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Hearing {
    #[default]
    Listening,
    Deafened,
}

/// One listener's committed microphone sliders. The desktop and its worker
/// share these across calls. Local mute and screen audio never go here.
#[derive(Clone, Default)]
pub struct VoiceVolumes(Arc<Mutex<BTreeMap<String, u16>>>);

impl VoiceVolumes {
    /// Seed this account before its first call.
    pub fn restore(&self, saved: &BTreeMap<String, u16>) {
        let mut volumes = self.0.lock().expect("voice volumes");
        if volumes.is_empty() {
            volumes.clone_from(saved);
        }
    }

    /// Copy the sliders back to the profile only after a change.
    pub fn changes(&self, saved: Option<&BTreeMap<String, u16>>) -> Option<BTreeMap<String, u16>> {
        let volumes = self.0.lock().expect("voice volumes");
        let same = saved.map_or(volumes.is_empty(), |saved| saved == &*volumes);
        (!same).then(|| volumes.clone())
    }

    pub fn percent(&self, code: &str) -> u16 {
        self.0
            .lock()
            .expect("voice volumes")
            .get(code)
            .copied()
            .filter(|v| *v <= 200)
            .unwrap_or(100)
    }

    pub fn set(&self, code: &str, percent: u16) {
        let mut saved = self.0.lock().expect("voice volumes");
        if percent == 100 {
            saved.remove(code);
        } else {
            saved.insert(code.to_owned(), percent.min(200));
        }
    }
}

#[derive(Default)]
struct Playback {
    hearing: Hearing,
    preference: MediaPreference,
    routing: VoiceRouting,
    volumes: VoiceVolumes,
    /// The effective level (including local mute) for this exact participant.
    levels: BTreeMap<String, (String, f64)>,
}

impl Playback {
    fn remember(&mut self, command: &VoiceCommand) {
        match command {
            VoiceCommand::Server(server) => self.preference = peers::preference(*server),
            VoiceCommand::Deafen(value) => {
                self.hearing = if *value {
                    Hearing::Deafened
                } else {
                    Hearing::Listening
                }
            }
            VoiceCommand::Volume { peer, level }
                if self.levels.len() < 128 || self.levels.contains_key(&peer.sid) =>
            {
                self.levels
                    .insert(peer.sid.clone(), (peer.code.clone(), *level));
            }
            _ => {}
        }
    }

    fn level(&self, peer: &VoicePeer) -> f64 {
        self.levels
            .get(&peer.sid)
            .filter(|(code, _)| *code == peer.code)
            .map_or_else(
                || f64::from(self.volumes.percent(&peer.code)) / 100.0,
                |(_, level)| *level,
            )
    }

    /// Install new speakers before subscribing. A replaced SID loses its old
    /// mix even if its new owner has the usual 100% level.
    fn reconcile(&mut self, roster: &Roster) -> Vec<(String, f64)> {
        let mut changes = Vec::new();
        self.levels.retain(|sid, _| roster.peer(sid).is_some());
        for (sid, (peer, _)) in &roster.peers {
            let prior = self.levels.get(sid);
            if prior.is_some_and(|(code, _)| *code == peer.code) {
                continue;
            }
            let level = self.level(peer);
            if prior.is_some() || level != 1.0 {
                changes.push((sid.clone(), level));
            }
            if level == 1.0 {
                self.levels.remove(sid);
            } else {
                self.levels.insert(sid.clone(), (peer.code.clone(), level));
            }
        }
        changes
    }
}

#[derive(Clone, Copy)]
enum Admission {
    Fresh,
    Switching,
}

impl Admission {
    /// How long to wait before repeating a refused first admission, if at
    /// all. A switch can meet its own old seat once. Any join can find the
    /// channel briefly unavailable while the server evicts someone who just
    /// left, which settles in about a second. Each kind of refusal has its own
    /// allowance, since a switch can meet both. Recovery has its own backoff.
    fn retry(
        self,
        recovery: Recovery,
        error: clarity_protocol::GroupError,
        earlier: &[clarity_protocol::GroupError],
    ) -> Option<Duration> {
        use clarity_protocol::GroupError::{Conflict, Unavailable};
        if !matches!(recovery, Recovery::Joining) {
            return None;
        }
        match (self, error, earlier.iter().filter(|e| **e == error).count()) {
            (Self::Switching, Conflict, 0) => Some(Duration::from_millis(500)),
            (_, Unavailable, attempt @ 0..3) => {
                Some(Duration::from_millis(500) * (attempt as u32 + 1))
            }
            _ => None,
        }
    }
}

struct Events<F> {
    subscriber: Arc<tokio::sync::Mutex<()>>,
    admission: Admission,
    recovery: Mutex<Recovery>,
    playback: Arc<Mutex<Playback>>,
    gate: MicGate,
    tx: mpsc::UnboundedSender<Delivery>,
    wake: F,
}
impl<F: Fn()> Events<F> {
    fn emit(&self, event: VoiceEvent) {
        self.deliver(Delivery::Event(Box::new(event)));
    }
    /// Report a capture that could not start. The call keeps listening.
    fn not_opened(&self, dormant: bool, share: &mut Share) {
        if dormant {
            *share = Share::Idle;
            self.emit(VoiceEvent::Sharing(ShareStatus::Failed));
        } else {
            self.emit(VoiceEvent::InputFailed);
        }
    }
    fn deliver(&self, event: Delivery) {
        if self.tx.send(event).is_ok() {
            (self.wake)();
        }
    }
}

/// One desktop's voice controls. Keep this across Leave and Join. The weak
/// reference expires with the last worker or subscriber teardown and never
/// keeps a call, account, microphone or output alive.
#[derive(Default)]
pub struct VoiceLine {
    subscriber: Weak<tokio::sync::Mutex<()>>,
    preference: MediaPreference,
    pub volumes: VoiceVolumes,
}

impl VoiceLine {
    /// The persisted server preference is applied before any media can start.
    pub fn prefer_server(&mut self, server: bool) {
        self.preference = peers::preference(server);
    }

    fn subscriber(
        &mut self,
        previous: Option<&VoiceCall>,
    ) -> (Arc<tokio::sync::Mutex<()>>, Admission) {
        let prior = previous
            .map(|call| call.subscriber.clone())
            .or_else(|| self.subscriber.upgrade());
        let (subscriber, admission) = match prior {
            Some(lock) => (lock, Admission::Switching),
            None => (Arc::default(), Admission::Fresh),
        };
        self.subscriber = Arc::downgrade(&subscriber);
        (subscriber, admission)
    }
}

/// One handle per call. Its private event stream cannot feed a later call.
pub struct VoiceCall {
    subscriber: Arc<tokio::sync::Mutex<()>>,
    gate: MicGate,
    playback: Arc<Mutex<Playback>>,
    /// Permission for the current unmute. Dropping it revokes that unmute.
    unmuted: Mutex<Option<VoiceRelease>>,
    commands: Option<mpsc::UnboundedSender<VoiceCommand>>,
    /// The newest choice counts, also for the next connection.
    devices: watch::Sender<audio::Choice>,
    events: mpsc::UnboundedReceiver<Delivery>,
    task: JoinHandle<()>,
}

impl Drop for VoiceCall {
    fn drop(&mut self) {
        self.gate.retire();
        self.task.abort();
    }
}

impl VoiceCall {
    pub fn start(
        rt: &Handle,
        config: PresenceConfig,
        primary: Option<[u8; 32]>,
        group_id: String,
        channel_id: String,
        (input, output): (VoiceInput, VoiceOutput),
        wake: impl Fn() + Send + Sync + 'static,
    ) -> Self {
        Self::replace(
            rt,
            config,
            primary,
            (group_id, channel_id),
            (input, output),
            None,
            wake,
        )
    }

    /// Synchronously revoke capture. The new worker waits for the previous
    /// worker to exit before dialing. No identity, event stream, shortcut or
    /// participant mix is inherited. Only deafen carries across channels.
    pub fn replace(
        rt: &Handle,
        config: PresenceConfig,
        primary: Option<[u8; 32]>,
        destination: (String, String),
        devices: (VoiceInput, VoiceOutput),
        previous: Option<Self>,
        wake: impl Fn() + Send + Sync + 'static,
    ) -> Self {
        Self::join_on(
            (rt, &mut VoiceLine::default()),
            config,
            primary,
            destination,
            devices,
            previous,
            wake,
        )
    }

    /// Join or switch on a persistent line. A fresh join shares only the
    /// shutdown barrier with a call that is still retiring.
    pub fn join_on(
        (rt, line): (&Handle, &mut VoiceLine),
        config: PresenceConfig,
        primary: Option<[u8; 32]>,
        (group_id, channel_id): (String, String),
        devices: (VoiceInput, VoiceOutput),
        previous: Option<Self>,
        wake: impl Fn() + Send + Sync + 'static,
    ) -> Self {
        let (subscriber, admission) = line.subscriber(previous.as_ref());
        let hearing = match &previous {
            Some(call) => {
                call.gate.retire();
                call.task.abort();
                call.playback.lock().expect("playback").hearing
            }
            None => Hearing::Listening,
        };
        let (tx, rx) = mpsc::unbounded_channel();
        let gate = MicGate::default();
        let playback = Arc::new(Mutex::new(Playback {
            hearing,
            preference: line.preference,
            volumes: line.volumes.clone(),
            ..Default::default()
        }));
        let events = Events {
            subscriber: subscriber.clone(),
            admission,
            tx,
            wake,
            gate: gate.clone(),
            playback: playback.clone(),
            recovery: Mutex::default(),
        };
        let (devices, choices) = watch::channel(devices);
        let task = rt.spawn(async move {
            if let Some(mut old) = previous
                && timeout(WAIT, &mut old.task).await.is_err()
            {
                events.emit(VoiceEvent::Ended(VoiceEnd::NotConnected));
                return;
            }
            let mut devices = audio::Devices::new(choices);
            // Tungstenite trace can include complete requests and SDP.
            let reason = supervise(config, primary, group_id, channel_id, &mut devices, &events)
                .with_subscriber(tracing::subscriber::NoSubscriber::default())
                .await;
            tracing::debug!(reason = reason.reason(), "voice ended");
            events.gate.silence();
            events.emit(if reason == Failure::Audio {
                VoiceEvent::AudioUnavailable
            } else {
                VoiceEvent::Ended(events.recovery.lock().expect("recovery").end())
            });
        });
        Self {
            subscriber,
            gate,
            unmuted: Mutex::default(),
            commands: None,
            devices,
            events: rx,
            playback,
            task,
        }
    }

    /// Use these from now on. The call goes on meanwhile. An open microphone
    /// stays open, and a closed one stays closed.
    pub fn use_devices(&self, devices: (VoiceInput, VoiceOutput)) {
        self.devices.send_if_modified(|current| {
            let changed = *current != devices;
            *current = devices;
            changed
        });
    }

    fn accept(&mut self, delivery: Delivery) -> VoiceEvent {
        match delivery {
            Delivery::Ready(port, hearing) => {
                self.commands = Some(port);
                match hearing {
                    Hearing::Listening => VoiceEvent::Connected,
                    Hearing::Deafened => VoiceEvent::RestoredDeafened,
                }
            }
            Delivery::Event(event) => {
                let event = *event;
                if matches!(
                    event,
                    VoiceEvent::Recovering | VoiceEvent::AudioUnavailable | VoiceEvent::Ended(_)
                ) {
                    self.commands = None;
                }
                event
            }
        }
    }

    pub async fn recv(&mut self) -> Option<VoiceEvent> {
        let delivery = self.events.recv().await?;
        Some(self.accept(delivery))
    }

    pub fn try_recv(&mut self) -> std::result::Result<VoiceEvent, mpsc::error::TryRecvError> {
        let delivery = self.events.try_recv()?;
        Ok(self.accept(delivery))
    }

    pub fn routing(&self) -> (bool, VoiceRouting) {
        let playback = self.playback.lock().expect("voice playback");
        (
            playback.preference == MediaPreference::Server,
            playback.routing,
        )
    }

    /// The effective level, falling back to the slider for this friend code.
    pub fn level(&self, peer: &VoicePeer) -> f64 {
        self.playback.lock().expect("voice playback").level(peer)
    }

    /// An undeliverable mute must terminate the call. The port is unbounded
    /// because renewing access can hold the worker for seconds, and only
    /// one person's input feeds it. The gate silences a mute without waiting,
    /// and revoking the permission stops a worker that is still opening the
    /// device from raising the gain again.
    pub fn send(&self, command: VoiceCommand) -> bool {
        let silences = matches!(command, VoiceCommand::Mute | VoiceCommand::Deafen(true));
        if silences {
            self.unmuted.lock().expect("unmute permission").take();
            self.gate.silence();
        }
        let command = match command {
            VoiceCommand::Unmute => {
                let (release, press) = voice_press();
                *self.unmuted.lock().expect("unmute permission") = Some(release);
                VoiceCommand::Hold(press)
            }
            other => other,
        };
        let port = self.commands.as_ref().filter(|port| !port.is_closed());
        // A volume chosen while the connection drops applies after recovery.
        if port.is_some() || matches!(command, VoiceCommand::Volume { .. }) {
            self.playback
                .lock()
                .expect("voice playback")
                .remember(&command);
        }
        if let Some(port) = port
            && port.send(command).is_ok()
        {
            return true;
        }
        if self.commands.is_some() && !silences {
            // The UI has not drained Recovering yet. Never replay a stale
            // press on the replacement connection.
            true
        } else {
            self.gate.retire();
            self.task.abort();
            false
        }
    }
}

async fn supervise(
    config: PresenceConfig,
    primary: Option<[u8; 32]>,
    group_id: String,
    channel_id: String,
    devices: &mut audio::Devices,
    events: &Events<impl Fn() + Sync>,
) -> Failure {
    loop {
        let expire = async {
            loop {
                let Some(left) = events.recovery.lock().expect("recovery").budget() else {
                    return std::future::pending::<()>().await;
                };
                if left.is_zero() {
                    return;
                }
                tokio::time::sleep(left.min(Duration::from_secs(1))).await;
            }
        };
        let failure = tokio::select! {
            biased;
            _ = expire => Failure::Stop("voice recovery expired"),
            result = run(config.clone(), primary, group_id.clone(), channel_id.clone(), devices, events) =>
                result.err().unwrap_or(INVALID),
        };
        events.gate.silence();
        let delay = events
            .recovery
            .lock()
            .expect("recovery")
            .interrupted(failure, Sample::now());
        let Some(delay) = delay else { return failure };
        events.emit(VoiceEvent::Recovering);
        tokio::time::sleep(delay).await;
        if !events
            .recovery
            .lock()
            .expect("recovery")
            .begin(Sample::now())
        {
            return Failure::Stop("voice recovery expired");
        }
    }
}

async fn run(
    config: PresenceConfig,
    primary: Option<[u8; 32]>,
    group_id: String,
    channel_id: String,
    devices: &mut audio::Devices,
    events: &Events<impl Fn() + Sync>,
) -> Result<()> {
    let mut url = url::Url::parse(&config.url).map_err(|_| INVALID)?;
    // Wait before admission so a fresh seat and token cannot expire while
    // the previous subscriber retires its WebRTC/SCTP association.
    let lease = timeout(WAIT, events.subscriber.clone().lock_owned())
        .await
        .map_err(|_| LOST)?;
    let origin = config.origin.clone();
    let groups = GroupSession::start(&Handle::current(), config, primary, || {});
    let request = || async {
        let (tx, rx) = oneshot::channel();
        groups.submit(
            GroupCommand::JoinVoice {
                group_id: group_id.clone(),
                channel_id: channel_id.clone(),
            },
            tx,
        )?;
        rx.await
            .unwrap_or(Err(clarity_protocol::GroupError::Unavailable))
    };
    let join = async {
        // Socket teardown and the new admission travel on independent
        // connections. Only retry a seat that has yet to clear, never a denial.
        let mut refused = Vec::new();
        loop {
            let result = request().await;
            let Err(error) = &result else { return result };
            let recovery = *events.recovery.lock().expect("recovery");
            let Some(delay) = events.admission.retry(recovery, *error, &refused) else {
                return result;
            };
            refused.push(*error);
            tokio::time::sleep(delay).await;
        }
    };
    let admitted = match timeout(WAIT, join).await.map_err(|_| LOST)? {
        Err(clarity_protocol::GroupError::Unavailable) => {
            // The server said so, or its answer was lost with the session.
            let busy = Failure::Denied(clarity_protocol::GroupError::Unavailable);
            return Err(explained(&groups, busy).await);
        }
        answer => answer.map_err(Failure::Denied)?,
    };
    let GroupReply::VoiceJoined {
        token,
        peer_ticket,
        screen_ticket,
        server_timestamp,
        ice: Some(ice),
        group_id: g,
        channel_id: c,
        ..
    } = admitted
    else {
        return Err(Failure::Stop("voice admission failed"));
    };
    if g != group_id || c != channel_id {
        return Err(INVALID);
    }
    let refresh_at = Instant::now()
        + crate::signaling::ice_refresh_delay(
            server_timestamp.as_deref().unwrap_or_default(),
            &ice.expires_at,
        );
    url.set_path("/api/v1/voice/rtc");
    url.set_query(None);
    url.query_pairs_mut()
        .append_pair("access_token", &token)
        .append_pair("protocol", "12")
        .append_pair("auto_subscribe", "0");
    let mut req = url.as_str().into_client_request().map_err(|_| INVALID)?;
    req.headers_mut()
        .insert(ORIGIN, origin.parse().map_err(|_| INVALID)?);
    let connected = async {
        let preference = events.playback.lock().expect("voice playback").preference;
        let routing = match grant(peer_ticket, screen_ticket, preference)? {
            Grant::Peers(ticket) => Signaling::Peers(Box::new(
                timeout(
                    WAIT,
                    peers::Pending::open(url.clone(), &origin, ticket, preference),
                )
                .await
                .map_err(|_| LOST)??,
            )),
            Grant::Screens(ticket) => Signaling::Forwarded {
                control: Some(Box::new(Control::open(url.clone(), &origin, ticket).await?)),
                audience: audience::Audience::default(),
            },
            Grant::Legacy => Signaling::Forwarded {
                control: None,
                audience: audience::Audience::default(),
            },
        };
        let (mut socket, _) = timeout(WAIT, tokio_tungstenite::connect_async(req))
            .await
            .map_err(|_| LOST)?
            .map_err(|err| match err {
                tokio_tungstenite::tungstenite::Error::Http(response)
                    if response.status().is_client_error() && response.status().as_u16() != 429 =>
                {
                    Failure::Stop("voice proxy refused connection")
                }
                _ => LOST,
            })?;
        let In::Join(join) = timeout(WAIT, receive(&mut socket))
            .await
            .map_err(|_| LOST)??
        else {
            return Err(Failure::Stop("voice join rejected"));
        };
        if !join.subscriber_primary || join.participant.is_none() {
            return Err(Failure::Stop("unsupported voice transport"));
        }
        let output = devices.begin();
        let force_relay = join
            .client_configuration
            .is_some_and(|c| c.force_relay() == lk::ClientConfigSetting::Enabled)
            || (output == VoiceOutput::Test && std::env::var_os("CLARITY_VOICE_RELAY").is_some());
        let local = join.participant.ok_or(INVALID)?;
        let mut roster = Roster {
            local: local.sid,
            catalog: Catalog::Tracks,
            peers: Default::default(),
        };
        let routing = match routing {
            Signaling::Peers(pending) => {
                let mut peers = timeout(
                    WAIT,
                    pending.start(
                        &local.identity,
                        ice.clone(),
                        refresh_at,
                        output == VoiceOutput::Test,
                    ),
                )
                .await
                .map_err(|_| LOST)??;
                peers.update(&mut roster, join.other_participants);
                peers.report(events);
                Signaling::Peers(Box::new(peers))
            }
            Signaling::Forwarded { control, audience } => {
                if let Some(screens) = &control {
                    if screens.identity != local.identity {
                        return Err(INVALID);
                    }
                    roster.catalog = Catalog::with_offers();
                }
                events.playback.lock().expect("voice playback").routing = VoiceRouting::Legacy;
                subscriptions(&mut socket, roster.update(join.other_participants), true).await?;
                Signaling::Forwarded { control, audience }
            }
        };
        events.emit(VoiceEvent::Roster(roster.snapshot()));
        drive(
            &mut socket,
            ice,
            (devices, output, lease),
            events,
            roster,
            &groups,
            (force_relay, routing),
        )
        .await
    };
    let result = tokio::select! {
        biased;
        reason = groups.closed() => return Err(Failure::closed(reason)),
        result = connected => result,
    };
    if result == Err(LOST) {
        // Eviction closes both sockets. Drop media first, then allow a
        // concurrent Groups policy close to win over RTC transport loss.
        events.gate.silence();
        return Err(explained(&groups, LOST).await);
    }
    result
}

/// The end of the group session explains a failure better than the failure
/// itself does. It can arrive a moment later.
async fn explained(groups: &GroupSession, failure: Failure) -> Failure {
    match timeout(Duration::from_millis(500), groups.closed()).await {
        Ok(reason) => Failure::closed(reason),
        Err(_) => failure,
    }
}

async fn receive(socket: &mut Socket) -> Result<In> {
    loop {
        match socket.next().await {
            Some(Ok(Message::Binary(data))) => {
                return lk::SignalResponse::decode(data)
                    .ok()
                    .and_then(|s| s.message)
                    .ok_or(INVALID);
            }
            Some(Ok(Message::Ping(_) | Message::Pong(_))) => continue,
            _ => return Err(LOST),
        }
    }
}
async fn send(socket: &mut Socket, message: Out) -> Result<()> {
    let bytes = lk::SignalRequest {
        message: Some(message),
    }
    .encode_to_vec();
    timeout(
        Duration::from_secs(3),
        socket.send(Message::Binary(bytes.into())),
    )
    .await
    .map_err(|_| LOST)?
    .map_err(|_| LOST)
}

fn trickle(target: SignalTarget, line: u32, value: String, force_relay: bool) -> Result<Out> {
    if force_relay {
        let mut fields = value.split_ascii_whitespace().skip(6);
        if fields.next() != Some("typ") || fields.next() != Some("relay") {
            return Err(Failure::Stop("unexpected direct candidate"));
        }
    }
    Ok(Out::Trickle(lk::TrickleRequest {
        candidate_init: serde_json::json!({"candidate":value,"sdpMLineIndex":line}).to_string(),
        target: target.into(),
        r#final: false,
    }))
}

fn track_id(sdp: &str) -> Option<String> {
    sdp.lines()
        .filter_map(|l| l.strip_prefix("a="))
        .find_map(|line| {
            let (_, id) = line.split_once("msid:clarity-voice ")?;
            Some(id.split_whitespace().next()?.to_owned())
        })
}

/// After explicit unmute opens a microphone the publisher sends
/// AddTrack. Only the matching acknowledgment moves Announcing to Offered.
/// Answer starts Connecting. Publisher ICE activates the publication. Mute moves Active to Silent, unmute
/// resumes it. Unmute during a silent negotiation waits for it to finish.
/// Cancellation during negotiation keeps the track silent. Each Active
/// period ends in one Muted or InputFailed event. A request that ended before
/// its track was Active gets one of them once the negotiation is done. A mute
/// or a lost microphone that finds the track silent or still negotiating adds
/// none, so it cannot answer a later unmute. A microphone that fails keeps both
/// transports, and any other error drops them. There is no automatic microphone
/// restart.
enum Publication {
    Announcing {
        cid: String,
        offer: String,
        deadline: Instant,
    },
    Offered {
        sid: String,
        deadline: Instant,
    },
    Connecting {
        sid: String,
        deadline: Instant,
    },
    Active {
        sid: String,
    },
    Silent {
        sid: String,
    },
}
impl Publication {
    fn published(&mut self, id: &str, sid: String) -> Result<String> {
        let Self::Announcing {
            cid,
            offer,
            deadline,
        } = self
        else {
            return Err(INVALID);
        };
        if cid != id || sid.is_empty() {
            return Err(INVALID);
        }
        let sdp = std::mem::take(offer);
        *self = Self::Offered {
            sid,
            deadline: *deadline,
        };
        Ok(sdp)
    }
    fn answered(&mut self) -> Result<()> {
        let Self::Offered { sid, deadline } = self else {
            return Err(INVALID);
        };
        *self = Self::Connecting {
            sid: std::mem::take(sid),
            deadline: *deadline,
        };
        Ok(())
    }
    fn activate(&mut self) -> Result<()> {
        let Self::Connecting { sid, .. } = self else {
            return Err(INVALID);
        };
        *self = Self::Active {
            sid: std::mem::take(sid),
        };
        Ok(())
    }
    fn mute(&mut self, muted: bool) -> Result<String> {
        let sid = match (&*self, muted) {
            (Self::Active { sid }, true) | (Self::Silent { sid }, false) => sid.clone(),
            _ => return Err(INVALID),
        };
        *self = if muted {
            Self::Silent { sid: sid.clone() }
        } else {
            Self::Active { sid: sid.clone() }
        };
        Ok(sid)
    }
    /// End an Active period. None means there was no open track to close.
    fn close(&mut self) -> Option<String> {
        self.mute(true).ok()
    }
}

/// The media server names the reconnections it wants, for example after a
/// failed negotiation or before a restart. Every other Leave is a removal.
fn left(leave: &lk::LeaveRequest) -> Failure {
    use lk::leave_request::Action;
    if leave.can_reconnect || matches!(leave.action(), Action::Resume | Action::Reconnect) {
        LOST
    } else {
        Failure::Removed
    }
}

/// Fresh relay settings for capture and new peer connections. A busy
/// server can be retried without tearing down existing transports.
fn renewed(
    reply: std::result::Result<GroupReply, clarity_protocol::GroupError>,
) -> Result<Option<(IceConfiguration, Instant)>> {
    match reply.map_err(Failure::Denied) {
        Ok(GroupReply::VoiceRefreshed {
            ice,
            server_timestamp,
        }) => {
            let delay = crate::signaling::ice_refresh_delay(&server_timestamp, &ice.expires_at);
            Ok(Some((ice, Instant::now() + delay)))
        }
        Ok(_) => Err(Failure::Stop("voice renewal denied")),
        Err(busy) if busy.passes() => Ok(None),
        Err(reason) => Err(reason),
    }
}

struct Sender {
    mode: Transmission,
    media: Arc<VoicePublisher>,
    events: mpsc::UnboundedReceiver<VoiceTxEvent>,
    state: Publication,
}

impl Sender {
    /// True only if this closed an open microphone, which the UI must hear.
    async fn mute(&mut self, socket: &mut Socket) -> Result<bool> {
        // Disabling push-to-talk and clicking Mute can race key release.
        if matches!(self.state, Publication::Silent { .. })
            || matches!(self.mode, Transmission::Dormant)
        {
            return Ok(false);
        }
        self.mode = Transmission::Cancelled;
        self.media.set_muted(true);
        let Some(sid) = self.state.close() else {
            // Finish pending negotiation silently, even after undeafen.
            return Ok(false);
        };
        send(socket, Out::Mute(lk::MuteTrackRequest { sid, muted: true })).await?;
        Ok(true)
    }
    /// The microphone is gone or refuses. True only if this closed an open
    /// one, which the UI must hear.
    async fn lose(&mut self, socket: &mut Socket) -> Result<bool> {
        if matches!(self.state, Publication::Active { .. }) {
            return self.mute(socket).await;
        }
        self.media.set_muted(true);
        self.mode.fail();
        Ok(false)
    }
    /// The negotiation is done. Returns the answer to the request that waited
    /// for it. A track for a screen alone was announced silent and has none.
    async fn settle(
        &mut self,
        socket: &mut Socket,
        microphone_there: bool,
    ) -> std::result::Result<Option<VoiceEvent>, Failure> {
        self.state.activate()?;
        if self.mode.open(&self.media) {
            return Ok(Some(VoiceEvent::Publishing));
        }
        if matches!(self.mode, Transmission::Dormant) {
            self.media.set_muted(true);
            self.state.mute(true)?;
            return Ok(None);
        }
        let mode = std::mem::replace(&mut self.mode, Transmission::Cancelled);
        self.mute(socket).await?;
        Ok(Some(match mode {
            Transmission::Queued(next) if microphone_there => self.resume(socket, *next).await?,
            Transmission::Queued(_) | Transmission::Failed => VoiceEvent::InputFailed,
            _ => VoiceEvent::Muted,
        }))
    }
    /// Reopen the microphone on a settled, silent sender. The event tells the
    /// UI the outcome. Muted means the request ended first. InputFailed means
    /// the microphone could not start. Both leave the sender silent and any
    /// share running, so another request can try again.
    async fn resume(
        &mut self,
        socket: &mut Socket,
        mode: Transmission,
    ) -> std::result::Result<VoiceEvent, Failure> {
        if !mode.allowed() {
            return Ok(VoiceEvent::Muted);
        }
        match self.media.resume_silent() {
            Resumed::Ready => {}
            Resumed::InputFailed => return Ok(VoiceEvent::InputFailed),
            Resumed::Failed => return Err(Failure::Audio),
        }
        if !mode.open(&self.media) {
            self.media.set_muted(true);
            return Ok(VoiceEvent::Muted);
        }
        let sid = self.state.mute(false)?;
        self.mode = mode;
        send(
            socket,
            Out::Mute(lk::MuteTrackRequest { sid, muted: false }),
        )
        .await?;
        Ok(VoiceEvent::Publishing)
    }
    /// Follow another choice, or the loss of the microphone. True if one that
    /// was open is not any more, which the UI must hear.
    async fn follow(&mut self, socket: &mut Socket, change: audio::Microphone) -> Result<bool> {
        let lost = match change {
            audio::Microphone::Use(input) => match self.media.use_input(input) {
                Resumed::Ready => false,
                Resumed::InputFailed => true,
                Resumed::Failed => return Err(Failure::Audio),
            },
            audio::Microphone::Gone => self.media.captures(),
        };
        Ok(lost && self.lose(socket).await?)
    }
    async fn next(&mut self) -> Result<Input> {
        let receive = async {
            let event = match self.state {
                Publication::Announcing { deadline, .. }
                | Publication::Connecting { deadline, .. }
                | Publication::Offered { deadline, .. } => {
                    tokio::time::timeout_at(deadline, self.events.recv())
                        .await
                        .map_err(|_| "publisher timeout")?
                }
                _ => self.events.recv().await,
            };
            Ok(Input::Publisher(event.ok_or(LOST)?))
        };
        tokio::select! {
            biased;
            _ = self.mode.released() => Ok(Input::Release),
            event = receive => event,
        }
    }
}

/// Joining waits for subscriber ICE. Connected starts Listening. Unmute or
/// a screen share can create a sender. Screen-only starts silent.
/// Leave, eviction and media errors terminate
/// this instance. The next instance always starts with a new ticket.
enum Call<T> {
    Joining(Instant),
    Listening,
    Sending(T),
    Deafened,
    Paused(T),
}
impl<T> Call<T> {
    fn connected(&mut self) -> bool {
        if matches!(self, Self::Joining(_)) {
            *self = Self::Listening;
            true
        } else {
            false
        }
    }
    fn deafen(&mut self, deafen: bool) -> Result<()> {
        *self = match (std::mem::replace(self, Self::Listening), deafen) {
            (Self::Listening, true) => Self::Deafened,
            (Self::Sending(tx), true) => Self::Paused(tx),
            (Self::Paused(tx), false) => Self::Sending(tx),
            (Self::Deafened, false) => Self::Listening,
            (previous, _) => {
                *self = previous;
                return Err(INVALID);
            }
        };
        Ok(())
    }
}
impl Call<Box<Sender>> {
    fn sender(&mut self) -> Result<&mut Sender> {
        match self {
            Self::Sending(sender) | Self::Paused(sender) => Ok(sender),
            _ => Err(INVALID),
        }
    }
    async fn next(&mut self) -> Result<Input> {
        match self {
            Self::Sending(sender) | Self::Paused(sender) => sender.next().await,
            Self::Joining(at) => {
                tokio::time::sleep_until(*at).await;
                Err(LOST)
            }
            Self::Listening | Self::Deafened => std::future::pending().await,
        }
    }
}

/// Ready sends one ping on the next tick. Waiting requires that ping's
/// echoed timestamp before the deadline. Stale pongs do nothing and
/// timeout is terminal, even if unrelated messages keep arriving. Time the
/// loop spends handling input extends the deadline, because a pong that has
/// already arrived cannot be read meanwhile.
#[derive(Default)]
enum Heartbeat {
    #[default]
    Ready,
    Waiting {
        stamp: i64,
        deadline: Instant,
    },
}
impl Heartbeat {
    fn tick(&mut self, now: Instant, stamp: i64) -> Result<Option<Out>> {
        match self {
            Self::Ready => {
                *self = Self::Waiting {
                    stamp,
                    deadline: now + WAIT,
                };
                Ok(Some(Out::PingReq(lk::Ping {
                    timestamp: stamp,
                    rtt: 0,
                })))
            }
            Self::Waiting { deadline, .. } if now >= *deadline => Err(LOST),
            _ => Ok(None),
        }
    }
    fn extend(&mut self, handled: Duration) {
        if let Self::Waiting { deadline, .. } = self {
            *deadline += handled;
        }
    }
    fn pong(&mut self, now: Instant, echo: i64) {
        if matches!(self, Self::Waiting{stamp,deadline} if *stamp==echo && now<*deadline) {
            *self = Self::Ready;
        }
    }
}

/// One grant selects one control protocol for the lifetime of the call.
/// Peers takes precedence when both tickets are offered. Older servers
/// require explicit forwarding permission before any RTC connection opens.
/// A reconnect starts with a fresh grant and the current preference.
#[derive(Debug, PartialEq, Eq)]
enum Grant {
    Peers(String),
    Screens(String),
    Legacy,
}

fn grant(
    peer: Option<String>,
    screens: Option<String>,
    preference: MediaPreference,
) -> Result<Grant> {
    match (peer, screens, preference) {
        (Some(ticket), _, _) => Ok(Grant::Peers(ticket)),
        (None, _, MediaPreference::Automatic) => Err(Failure::ForwardingRequired),
        (None, Some(ticket), MediaPreference::Server) => Ok(Grant::Screens(ticket)),
        (None, None, MediaPreference::Server) => Ok(Grant::Legacy),
    }
}

/// The grant fixes the control protocol. The pending peer socket becomes
/// active only for a matching RTC identity. Forwarded calls use LiveKit's
/// audience reports and, where available, a screen catalog. Leaving or
/// transport loss retires the whole session, including pending callbacks.
enum Signaling<T> {
    Peers(Box<T>),
    Forwarded {
        control: Option<Box<Control>>,
        audience: audience::Audience,
    },
}

impl Signaling<PeerCall> {
    fn forwarded(&self) -> bool {
        matches!(self, Self::Forwarded { .. })
    }

    // PeerOutputs owns the downstream gates for individual paths. Earlier
    // servers have only one output and gate it at the source instead.
    fn screen_open(&self, share: &Share) -> bool {
        match self {
            Self::Peers(_) => true,
            Self::Forwarded { audience, .. } => audience.watching(share.video_sid()),
        }
    }

    async fn next(&mut self, groups: &GroupSession) -> Result<ControlEvent> {
        match self {
            Self::Peers(peers) => peers::next(peers, groups).await.map(ControlEvent::Peer),
            Self::Forwarded {
                control: Some(screens),
                ..
            } => screens.update().await.map(ControlEvent::Offers),
            Self::Forwarded { control: None, .. } => std::future::pending().await,
        }
    }
}

enum ControlEvent {
    Peer(peers::Update),
    Offers(Vec<clarity_protocol::ScreenOffer>),
}

enum Input {
    Offers(Vec<clarity_protocol::ScreenOffer>),
    Tick,
    Feedback,
    RestoreScreens,
    Release,
    Opened(Box<share::Opened<clarity_media::ScreenSender, clarity_media::ScreenSource>>),
    Command(VoiceCommand),
    Devices(audio::Event),
    Publisher(VoiceTxEvent),
    Subscriber(VoiceRxEvent),
    Signal(Box<In>),
}

/// Follow the person's choice and what is connected, in the speakers and in the
/// microphone if there is one.
async fn follow_devices(
    event: audio::Event,
    (devices, receiver): (&mut audio::Devices, &VoiceReceiver),
    (call, socket): (&mut Call<Box<Sender>>, &mut Socket),
    events: &Events<impl Fn() + Sync>,
) -> Result<()> {
    let open = |output: &VoiceOutput| receiver.use_output(output).is_ok();
    let (microphone, said) = devices.apply(event, open);
    said.into_iter().for_each(|event| events.emit(event));
    if let Some(change) = microphone
        && let Ok(sender) = call.sender()
        && sender.follow(socket, change).await?
    {
        events.emit(VoiceEvent::InputFailed);
    }
    Ok(())
}

/// Right before anybody can be heard: another choice that waits comes first,
/// and the microphone has to be there. Finding it can take a moment, in which
/// the request can end. Returns the answer to one that has to stay closed. The
/// request is the sender's own unless it is given.
async fn refusal(
    mut request: Option<&mut Transmission>,
    (devices, receiver): (&mut audio::Devices, &VoiceReceiver),
    (call, socket): (&mut Call<Box<Sender>>, &mut Socket),
    events: &Events<impl Fn() + Sync>,
) -> Result<Option<VoiceEvent>> {
    let mut looked = false;
    loop {
        let event = if devices.choice_waits() {
            audio::Event::Chosen
        } else if devices.microphone_there() {
            return Ok(None);
        } else if looked {
            return Ok(Some(VoiceEvent::InputFailed));
        } else {
            let request = match &mut request {
                Some(request) => request,
                None => &mut call.sender()?.mode,
            };
            tokio::select! {
                biased;
                () = request.released() => return Ok(Some(VoiceEvent::Muted)),
                event = devices.look() => event,
            }
        };
        looked = matches!(event, audio::Event::Looked(_));
        follow_devices(event, (devices, receiver), (call, socket), events).await?;
    }
}

async fn drive(
    socket: &mut Socket,
    ice: IceConfiguration,
    (devices, output, lease): (
        &mut audio::Devices,
        VoiceOutput,
        tokio::sync::OwnedMutexGuard<()>,
    ),
    events: &Events<impl Fn() + Sync>,
    mut roster: Roster,
    groups: &GroupSession,
    (force_relay, mut routing): (bool, Signaling<PeerCall>),
) -> Result<()> {
    let (receiver, mut incoming) =
        VoiceReceiver::with_subscription(&ice, output, force_relay, lease)
            .map_err(|_| Failure::Audio)?;
    // Do not play a single frame before restored preferences are installed.
    receiver.set_deafened(true);
    if routing.forwarded() {
        roster.routes(&receiver);
    }
    let (port, mut commands) = mpsc::unbounded_channel();
    let mut call = Call::<Box<Sender>>::Joining(Instant::now() + WAIT);
    let mut share = Share::Idle;
    let mut heartbeat = Heartbeat::default();
    let mut feedback = tokio::time::interval(Duration::from_secs(2));
    feedback.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    let mut ping = tokio::time::interval(Duration::from_secs(5));
    ping.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    let mut woke = Instant::now();
    'drive: loop {
        if let Signaling::Peers(peers) = &mut routing {
            peers
                .reconcile(
                    socket,
                    &receiver,
                    &roster,
                    &call,
                    share.peer_screen(),
                    events,
                )
                .await?;
        } else if let Signaling::Forwarded { audience, .. } = &mut routing {
            audience.retain_video(share.video_sid());
        }
        // Direct ICE, level and speech events can be frequent in a busy
        // call. Only a new layout changes the playback routes.
        let input = loop {
            heartbeat.extend(woke.elapsed());
            break tokio::select! {
                _ = ping.tick() => Input::Tick,
                _ = feedback.tick() => Input::Feedback,
                // Recompute after every roster change. Nothing spawned here can
                // outlive a pause, unwatch or replacement subscription.
                _ = async {
                    match roster.next_screen_refresh() {
                        Some(until) => tokio::time::sleep_until(until).await,
                        None => std::future::pending().await,
                    }
                } => Input::RestoreScreens,
                command = commands.recv() => Input::Command(command.ok_or(LOST)?),
                event = call.next() => event?,
                event = devices.next() => Input::Devices(event),
                opened = share.opened() => Input::Opened(Box::new(opened)),
                event = incoming.recv() => Input::Subscriber(event.ok_or(LOST)?),
                signal = receive(socket) => Input::Signal(Box::new(signal?)),
                event = routing.next(groups) => {
                    woke = Instant::now();
                    match event? {
                        ControlEvent::Peer(update) => {
                            let Signaling::Peers(peers) = &mut routing else { return Err(INVALID) };
                            if peers.handle(update, &mut roster, events).await? {
                                continue 'drive;
                            }
                            continue;
                        }
                        ControlEvent::Offers(screens) => Input::Offers(screens),
                    }
                },
            };
        };
        woke = Instant::now();
        match input {
            Input::Offers(screens) => {
                let prior = roster.screen_tracks();
                roster.offers(screens);
                roster.reconcile_screens(socket, &receiver, prior).await?;
                events.emit(VoiceEvent::Roster(roster.snapshot()));
            }
            Input::Opened(opened) => match *opened {
                share::Opened::First(result) => {
                    let status = share.announce(socket, result).await?;
                    events.emit(VoiceEvent::Sharing(status));
                }
                share::Opened::Next(source) => {
                    let media = &call.sender()?.media;
                    let watched = routing.screen_open(&share);
                    if !share.change(socket, media, source, watched).await? {
                        events.emit(VoiceEvent::ShareNotice(ShareNotice::NotChanged));
                    }
                    events.emit(VoiceEvent::Sharing(share.status()));
                }
            },
            Input::RestoreScreens => {
                let prior = roster.screen_tracks();
                if roster.restore_due_screens(Instant::now()) {
                    if routing.forwarded() { roster.reconcile_screens(socket, &receiver, prior).await?; }
                    events.emit(VoiceEvent::Roster(roster.snapshot()));
                }
            }
            Input::Feedback => {
                if share.expired(Instant::now()) {
                    return Err(LOST);
                }
                if share.lost() {
                    share.stop(socket, &mut call).await?;
                    events.emit(VoiceEvent::ShareNotice(ShareNotice::SourceGone));
                    events.emit(VoiceEvent::Sharing(share.status()));
                }
                let (mut speech, mut readings) = receiver.screen_stats();
                if let Signaling::Peers(peers) = &mut routing {
                    peers.sample(&mut speech, &mut readings).await?;
                }
                let prior = roster.screen_tracks();
                let (changed, requests) = roster.sample_screens(speech, &readings, Instant::now());
                if routing.forwarded() {
                    if prior != roster.screen_tracks() {
                        roster.reconcile_screens(socket, &receiver, prior).await?;
                    }
                    for request in requests {
                        send(socket, request).await?;
                    }
                }
                if changed {
                    events.emit(VoiceEvent::Roster(roster.snapshot()));
                }
                if let Call::Sending(sender) = &call
                    && matches!(sender.state, Publication::Active { .. })
                {
                    sender.media.sample_bitrate();
                }
            }
            Input::Tick => {
                let now = time::OffsetDateTime::now_utc().unix_timestamp_nanos() / 1_000_000;
                if let Some(packet) = heartbeat.tick(Instant::now(), now as i64)? {
                    send(socket, packet).await?;
                }
            }
            Input::Command(command) => match command {
                VoiceCommand::Server(server) => {
                    if let Signaling::Peers(peers) = &mut routing {
                        peers.prefer(server).await?;
                    }
                }
                VoiceCommand::StopShare => {
                    share.stop(socket, &mut call).await?;
                    events.emit(VoiceEvent::Sharing(share.status()));
                }
                VoiceCommand::PauseShare(paused) => {
                    let watched = routing.screen_open(&share);
                    if let Some((tracks, track)) = share.pause(paused) {
                        track.pause(paused || !watched);
                        for request in tracks.mutes(paused) {
                            send(socket, request).await?;
                        }
                    }
                    events.emit(VoiceEvent::Sharing(share.status()));
                }
                command @ (VoiceCommand::Hold(_) | VoiceCommand::Share { .. }) => {
                    let dormant = matches!(command, VoiceCommand::Share { .. });
                    let mut mode = match command {
                        VoiceCommand::Share { source, motion, audio, encoding } => {
                            let request = share::Request { source, motion, audio, encoding };
                            if !matches!(share, Share::Idle) {
                                share.another(socket, &call.sender()?.media, request).await?;
                                events.emit(VoiceEvent::Sharing(share.status()));
                                continue;
                            }
                            share = Share::Waiting(request);
                            events.emit(VoiceEvent::Sharing(ShareStatus::Starting));
                            if let Ok(sender) = call.sender() {
                                if matches!(sender.state, Publication::Active { .. } | Publication::Silent { .. }) {
                                    let status = share.start(&sender.media)?;
                                    events.emit(VoiceEvent::Sharing(status));
                                }
                                continue;
                            }
                            Transmission::Dormant
                        }
                        VoiceCommand::Hold(press) => Transmission::Held(press),
                        _ => unreachable!(),
                    };
                    if !dormant && !mode.allowed() {
                        events.emit(VoiceEvent::Muted);
                        continue;
                    }
                    if let Call::Sending(sender) = &mut call {
                        // This can overtake the release of the press before it.
                        // An active sender drains no queue, so settle it first.
                        if matches!(sender.state, Publication::Active { .. })
                            && !sender.mode.allowed()
                            && sender.mute(socket).await?
                        {
                            events.emit(VoiceEvent::Muted);
                        }
                        if matches!(sender.state, Publication::Silent { .. }) {
                            let refused = refusal(
                                Some(&mut mode),
                                (devices, &receiver),
                                (&mut call, socket),
                                events,
                            );
                            let answer = match refused.await? {
                                Some(refused) => refused,
                                None => call.sender()?.resume(socket, mode).await?,
                            };
                            events.emit(answer);
                        } else if !sender.mode.queue(mode) {
                            events.emit(VoiceEvent::Muted);
                        }
                        continue;
                    }
                    if !(matches!(call, Call::Listening) || dormant && matches!(call, Call::Deafened)) {
                        return Err(INVALID);
                    }
                    // A listener can wait hours before first speaking. Recheck
                    // membership and request fresh TURN credentials before capture.
                    let (tx, rx) = oneshot::channel();
                    groups
                        .submit(GroupCommand::RefreshVoice, tx)
                        .map_err(|_| LOST)?;
                    let reply = timeout(WAIT, rx).await.map_err(|_| LOST)?.map_err(|_| LOST)?;
                    let Some((ice, refresh_at)) = renewed(reply)? else {
                        events.not_opened(dormant, &mut share);
                        continue;
                    };
                    receiver.capture_released().await;
                    if !dormant && !mode.allowed() {
                        events.emit(VoiceEvent::Muted);
                        continue;
                    }
                    if !dormant
                        && let Some(refused) = refusal(
                            Some(&mut mode),
                            (devices, &receiver),
                            (&mut call, socket),
                            events,
                        )
                        .await?
                    {
                        events.emit(refused);
                        continue;
                    }
                    let publisher = if dormant {
                        receiver.dormant_publisher(&ice, devices.input())
                    } else {
                        receiver.publisher(&ice, devices.input())
                    };
                    let Ok((media, rx)) = publisher else {
                        events.not_opened(dormant, &mut share);
                        continue;
                    };
                    let media = Arc::new(media);
                    if let Signaling::Peers(peers) = &mut routing {
                        peers.bind(&media, ice, refresh_at)?;
                    }
                    if !events.gate.bind(&media) {
                        return Err(Failure::Stop("voice retired"));
                    }
                    let offer = tokio::select! {
                        biased;
                        _ = mode.released() => {
                            events.emit(VoiceEvent::Muted);
                            continue;
                        }
                        result = media.offer() => result,
                    };
                    let Ok(offer) = offer else {
                        events.not_opened(dormant, &mut share);
                        continue;
                    };
                    if !dormant && !mode.allowed() {
                        events.emit(VoiceEvent::Muted);
                        continue;
                    }
                    let cid = track_id(&offer).ok_or("missing microphone track")?;
                    send(
                        socket,
                        Out::AddTrack(lk::AddTrackRequest {
                            cid: cid.clone(),
                            name: "microphone".into(),
                            muted: dormant,
                            r#type: lk::TrackType::Audio.into(),
                            source: lk::TrackSource::Microphone.into(),
                            disable_red: true,
                            ..Default::default()
                        }),
                    )
                    .await?;
                    let sender = Box::new(Sender {
                        mode,
                        media,
                        events: rx,
                        state: Publication::Announcing {
                            cid,
                            offer,
                            deadline: Instant::now() + WAIT,
                        },
                    });
                    call = if matches!(call, Call::Deafened) {
                        Call::Paused(sender)
                    } else {
                        Call::Sending(sender)
                    };
                }
                VoiceCommand::Watch { peer, enable } => {
                    let prior = roster.screen_tracks();
                    if let Some(sid) = roster.watch(&peer, enable) {
                        if let Signaling::Forwarded { control, .. } = &mut routing {
                            if let Some(control) = control {
                                control.select(&roster).await?;
                            }
                            roster.reconcile_screens(socket, &receiver, prior).await?;
                            if enable && let Some(video) = roster.catalog.video(&sid) {
                                // The SFU can remember a cap after unsubscribing.
                                send(socket, ScreenQuality::Auto.request(video.into())).await?;
                            }
                        }
                        events.emit(VoiceEvent::Roster(roster.snapshot()));
                    }
                }
                VoiceCommand::ScreenQuality { peer, save } => {
                    if let Some(request) = roster.quality(&peer, save) {
                        if routing.forwarded() { send(socket, request).await?; }
                        events.emit(VoiceEvent::Roster(roster.snapshot()));
                    }
                }
                VoiceCommand::ScreenVolume { peer, percent } => {
                    if roster.screen_volume(&peer, percent) {
                        if routing.forwarded() { roster.routes(&receiver); }
                        events.emit(VoiceEvent::Roster(roster.snapshot()));
                    }
                }
                VoiceCommand::Volume { peer, level } => {
                    if roster
                        .peer(&peer.sid)
                        .is_some_and(|current| current.same_participant(&peer))
                    {
                        receiver.set_volume(&peer.sid, level)
                    }
                }
                VoiceCommand::Deafen(value) => {
                    if value
                        && let Call::Sending(sender) = &mut call
                    {
                        sender.mute(socket).await?;
                    }
                    call.deafen(value)?;
                    receiver.set_deafened(value);
                    events.emit(if value {
                        VoiceEvent::Deafened
                    } else {
                        VoiceEvent::Listening
                    });
                }
                // The handle turns this into Hold with its own permission.
                VoiceCommand::Unmute => return Err(INVALID),
                VoiceCommand::Mute => {
                    // A key release may have closed the microphone and said
                    // so while this request was on its way. A cancelled
                    // unmute may never have made a sender.
                    if let Ok(sender) = call.sender()
                        && sender.mute(socket).await?
                    {
                        events.emit(VoiceEvent::Muted);
                    }
                }
            },
            Input::Devices(event) => {
                follow_devices(event, (devices, &receiver), (&mut call, socket), events).await?;
            }
            Input::Release => {
                let sender = call.sender()?;
                if matches!(sender.state, Publication::Active { .. }) {
                    sender.mute(socket).await?;
                    events.emit(VoiceEvent::Muted);
                } else {
                    // Finish the announced track silently. It may be reused
                    // only after a fresh intentional key press.
                    sender.mode = Transmission::Cancelled;
                    sender.media.set_muted(true);
                }
            }
            Input::Publisher(event) => match event {
                VoiceTxEvent::Candidate { line, value } => {
                    send(
                        socket,
                        trickle(SignalTarget::Publisher, line, value, force_relay)?,
                    )
                    .await?;
                    if force_relay {
                        events.emit(VoiceEvent::PublisherRelayCandidate);
                    }
                }
                VoiceTxEvent::Connected => {
                    let sender = call.sender()?;
                    if matches!(sender.state, Publication::Active { .. } | Publication::Silent { .. }) {
                        continue;
                    }
                    let refused = if sender.mode.waits() {
                        refusal(None, (devices, &receiver), (&mut call, socket), events).await?
                    } else {
                        None
                    };
                    let sender = call.sender()?;
                    let there = refused != Some(VoiceEvent::InputFailed);
                    if !there {
                        sender.lose(socket).await?;
                    }
                    if let Some(answer) = sender.settle(socket, there).await? {
                        events.emit(answer);
                    }
                    if matches!(share, Share::Waiting(..)) {
                        let status = share.start(&sender.media)?;
                        events.emit(VoiceEvent::Sharing(status));
                    }
                }
                VoiceTxEvent::Speech { at } => events.emit(VoiceEvent::OwnSpeech { at }),
                VoiceTxEvent::InputLost => {
                    let sender = call.sender()?;
                    // Another one was chosen since, and runs.
                    if !sender.media.captures() && sender.lose(socket).await? {
                        events.emit(VoiceEvent::InputFailed);
                    }
                }
                VoiceTxEvent::TransportLost => return Err(LOST),
                VoiceTxEvent::Failed => return Err(Failure::Audio),
            },
            Input::Subscriber(event) => match event {
                VoiceRxEvent::Candidate { line, value } => {
                    send(
                        socket,
                        trickle(SignalTarget::Subscriber, line, value, force_relay)?,
                    )
                    .await?;
                    if force_relay {
                        events.emit(VoiceEvent::SubscriberRelayCandidate);
                    }
                }
                VoiceRxEvent::Connected => {
                    if call.connected() {
                        events
                            .recovery
                            .lock()
                            .expect("recovery")
                            .connected(Sample::now())?;
                        let hearing = {
                            let mut playback = events.playback.lock().expect("voice playback");
                            playback.reconcile(&roster);
                            for (sid, (_, level)) in &playback.levels {
                                receiver.set_volume(sid, *level);
                            }
                            playback.hearing
                        };
                        if hearing == Hearing::Deafened {
                            call.deafen(true)?;
                        }
                        receiver.set_deafened(hearing == Hearing::Deafened);
                        events.deliver(Delivery::Ready(port.clone(), hearing));
                    }
                }
                VoiceRxEvent::Speech { track, at } => {
                    if let Some(peer) = roster.peer(&track) {
                        events.emit(VoiceEvent::Speech {
                            peer: peer.clone(),
                            at,
                        });
                    }
                }
                VoiceRxEvent::Audio { track, at } => {
                    if let Some(peer) = roster.peer(&track) {
                        events.emit(VoiceEvent::Audio {
                            peer: peer.clone(),
                            at,
                        });
                    } else if match &routing {
                        Signaling::Peers(peers) => peers.hearing_screen(&track),
                        Signaling::Forwarded { .. } => roster.peers.values().any(|(peer, _)| {
                            matches!(&peer.screen, RemoteScreen::Watching { audio: Some(id), .. } if id == &track)
                        }),
                    } {
                        events.emit(VoiceEvent::ScreenSound);
                    }
                }
                VoiceRxEvent::SpeakersLost(id) => {
                    // Earlier ones have nothing more to say.
                    if id == receiver.speakers()
                        && let Some(event) =
                            devices.lost(|output| receiver.use_output(output).is_ok())
                    {
                        events.emit(event);
                    }
                }
                VoiceRxEvent::TransportLost => return Err(LOST),
                VoiceRxEvent::Failed => return Err(Failure::Audio),
            },
            Input::Signal(signal) => match *signal {
                In::SubscribedQualityUpdate(update) => {
                    if let Signaling::Forwarded { audience, .. } = &mut routing {
                        audience.feedback(share.video_sid(), &update, !roster.peers.is_empty());
                        audience.apply(&share);
                    }
                }
                In::PongResp(response) => {
                    heartbeat.pong(Instant::now(), response.last_ping_timestamp)
                }
                In::Update(update) => {
                    for p in &update.participants {
                        if p.state() == lk::participant_info::State::Disconnected {
                            receiver.retire_participant(&p.sid);
                        }
                    }
                    let forwarded = match &mut routing {
                        Signaling::Peers(peers) => {
                            peers.update(&mut roster, update.participants);
                            None
                        }
                        Signaling::Forwarded { audience, .. } => {
                            let prior = roster.screen_tracks();
                            // A local publication update says nothing about the next batch of viewers.
                            let remote = update.participants.iter().any(|p| p.sid != roster.local);
                            let microphones = roster.update(update.participants);
                            if remote && audience.roster(!roster.peers.is_empty()) {
                                audience.apply(&share);
                            }
                            Some((prior, microphones))
                        }
                    };
                    // Apply the mix before either route can subscribe to a new microphone.
                    let changes = events.playback.lock().expect("voice playback").reconcile(&roster);
                    for (sid, level) in changes {
                        receiver.set_volume(&sid, level);
                    }
                    if let Some((prior, microphones)) = forwarded {
                        roster.reconcile_screens(socket, &receiver, prior).await?;
                        subscriptions(socket, microphones, true).await?;
                    }
                    events.emit(VoiceEvent::Roster(roster.snapshot()));
                }
                In::Offer(offer) => {
                    let sdp = receiver
                        .answer(&offer.sdp)
                        .await
                        .map_err(|_| "subscriber offer rejected")?;
                    send(
                        socket,
                        Out::Answer(lk::SessionDescription {
                            r#type: "answer".into(),
                            sdp,
                            id: offer.id,
                            ..Default::default()
                        }),
                    )
                    .await?;
                }
                In::TrackPublished(track) => {
                    let sid = track.track.ok_or(INVALID)?.sid;
                    if matches!(share, Share::Announcing { .. }) {
                        send(socket, share.published(&track.cid, sid)?).await?;
                    } else {
                        let sdp = call.sender()?.state.published(&track.cid, sid)?;
                        share::send_offer(socket, sdp).await?;
                    }
                }
                In::Answer(answer) => {
                    let sender = call.sender()?;
                    let screen = matches!(share, Share::Offered { .. } | Share::Removing { .. });
                    if !screen {
                        sender.state.answered()?;
                    }
                    sender.media.answer(&answer.sdp).await.map_err(|_| "publisher answer rejected")?;
                    if screen {
                        let watched = routing.screen_open(&share);
                        if let Some(tx) = share.answered()? {
                            share.remove(socket, &sender.media, tx, None).await?;
                        } else if let Share::Live(_, tx) = &mut share {
                            tx.pause(!watched);
                            tx.begin();
                        } else if matches!(share, Share::Waiting(_)) {
                            share.start(&sender.media)?;
                        }
                        events.emit(VoiceEvent::Sharing(share.status()));
                    }
                }
                In::Trickle(t) if !t.candidate_init.is_empty() => {
                    let init: serde_json::Value =
                        serde_json::from_str(&t.candidate_init).map_err(|_| INVALID)?;
                    let Some(value) = init["candidate"].as_str().filter(|v| !v.is_empty()) else {
                        continue;
                    };
                    let line = u32::try_from(init["sdpMLineIndex"].as_u64().unwrap_or(0))
                        .map_err(|_| INVALID)?;
                    match SignalTarget::try_from(t.target).map_err(|_| INVALID)? {
                        SignalTarget::Subscriber => receiver.candidate(line, value),
                        SignalTarget::Publisher => call.sender()?.media.candidate(line, value),
                    }
                }
                In::TrackUnpublished(track) if !track.track_sid.is_empty() && !share.owns(&track.track_sid) &&
                    matches!(&call.sender()?.state, Publication::Active{sid}|Publication::Silent{sid} if sid != &track.track_sid) => {}
                In::Leave(leave) => return Err(left(&leave)),
                In::TrackUnpublished(_) | In::Mute(_) => return Err(Failure::Removed),
                _ => {}
            },
        }
    }
}

#[cfg(test)]
mod worker_test;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_an_explicit_server_choice_allows_older_voice_grants() {
        for preference in [MediaPreference::Automatic, MediaPreference::Server] {
            for previous in [None, Some("screen".to_owned())] {
                assert_eq!(
                    grant(Some("peer".into()), previous, preference),
                    Ok(Grant::Peers("peer".into()))
                );
            }
        }
        for previous in [None, Some("screen".to_owned())] {
            assert_eq!(
                grant(None, previous, MediaPreference::Automatic),
                Err(Failure::ForwardingRequired)
            );
        }
        assert_eq!(
            grant(None, Some("screen".into()), MediaPreference::Server),
            Ok(Grant::Screens("screen".into()))
        );
        assert_eq!(
            grant(None, None, MediaPreference::Server),
            Ok(Grant::Legacy)
        );
    }

    #[tokio::test]
    async fn immediate_rejoin_waits_even_when_only_the_teardown_worker_owns_the_lease() {
        let mut line = VoiceLine::default();
        let (first, admission) = line.subscriber(None);
        assert!(matches!(admission, Admission::Fresh));
        let retiring = first.lock_owned().await;
        let (rejoin, admission) = line.subscriber(None);
        assert!(matches!(admission, Admission::Switching));
        assert!(rejoin.try_lock().is_err());
        // A cancelled join must not break the next join's barrier.
        drop(rejoin);
        let (again, _) = line.subscriber(None);
        assert!(again.try_lock().is_err());
        assert!(VoiceLine::default().subscriber(None).0.try_lock().is_ok());
        drop(retiring);
        assert!(again.try_lock().is_ok());
        drop(again);
        assert!(matches!(line.subscriber(None).1, Admission::Fresh));
    }

    #[test]
    fn voice_switch_only_retries_conflict_on_the_first_admission() {
        use clarity_protocol::GroupError::{Conflict, Forbidden};
        let half = Duration::from_millis(500);
        let switching = Admission::Switching;
        let joining = Recovery::Joining;
        assert_eq!(switching.retry(joining, Conflict, &[]), Some(half));
        assert_eq!(switching.retry(joining, Conflict, &[Conflict]), None);
        assert_eq!(Admission::Fresh.retry(joining, Conflict, &[]), None);
        assert_eq!(switching.retry(Recovery::Online, Conflict, &[]), None);
        assert_eq!(switching.retry(joining, Forbidden, &[]), None);
    }

    #[test]
    fn a_switch_can_meet_an_eviction_and_its_own_old_seat() {
        use clarity_protocol::GroupError::{Conflict, Unavailable};
        let half = Duration::from_millis(500);
        let retry =
            |error, earlier: &[_]| Admission::Switching.retry(Recovery::Joining, error, earlier);
        assert_eq!(retry(Conflict, &[Unavailable]), Some(half));
        assert_eq!(retry(Unavailable, &[Conflict]), Some(half));
        assert_eq!(retry(Conflict, &[Unavailable, Conflict]), None);
    }

    #[test]
    fn a_first_join_waits_for_a_channel_to_settle_after_someone_leaves() {
        use clarity_protocol::GroupError::{Forbidden, RateLimited, Unavailable};
        for admission in [Admission::Fresh, Admission::Switching] {
            let delays: Vec<_> = (0..5)
                .map_while(|n| {
                    admission.retry(Recovery::Joining, Unavailable, &vec![Unavailable; n])
                })
                .collect();
            assert_eq!(delays, [500, 1000, 1500].map(Duration::from_millis));
            assert_eq!(admission.retry(Recovery::Online, Unavailable, &[]), None);
            for error in [Forbidden, RateLimited] {
                assert_eq!(admission.retry(Recovery::Joining, error, &[]), None);
            }
        }
    }

    #[test]
    fn a_switched_microphone_rejects_late_capture_and_reconnects() {
        let mut binding = Binding::default();
        assert!(binding.bind(1));
        assert!(binding.bind(2));
        assert_eq!(binding.retire(), Some(2));
        assert!(!binding.bind(3));
        assert_eq!(binding.retire(), None);
        let mut opening = Binding::default();
        assert_eq!(opening.retire(), None);
        assert!(!opening.bind(1));
    }

    #[test]
    fn voice_relay_policy_rejects_direct_candidates_for_both_transports() {
        for target in [SignalTarget::Subscriber, SignalTarget::Publisher] {
            let direct = "candidate:1 1 UDP 42 127.0.0.1 4567 typ host";
            assert!(trickle(target, 0, direct.into(), false).is_ok());
            assert!(trickle(target, 0, direct.into(), true).is_err());
            assert!(trickle(target, 0, format!("{direct} typ relay"), true).is_err());
            assert!(trickle(target, 0, direct.replace("host", "relay"), true).is_ok());
        }
    }

    #[tokio::test(start_paused = true)]
    async fn old_commands_cannot_reach_a_new_transport_and_leave_cancels_redial() {
        let (tx, events) = mpsc::unbounded_channel();
        let (redial, result) = oneshot::channel();
        let mut call = VoiceCall {
            subscriber: Default::default(),
            gate: MicGate::default(),
            playback: Default::default(),
            unmuted: Mutex::default(),
            commands: None,
            devices: watch::channel((VoiceInput::TEST, VoiceOutput::Test)).0,
            events,
            task: tokio::spawn(async move {
                tokio::time::sleep(Duration::from_secs(2)).await;
                let _ = redial.send(());
            }),
        };
        let (old, mut old_rx) = mpsc::unbounded_channel();
        tx.send(Delivery::Ready(old, Hearing::Listening)).unwrap();
        assert_eq!(call.recv().await, Some(VoiceEvent::Connected));
        assert!(call.send(VoiceCommand::Unmute));
        // Muting revokes the unmute before the worker reads either command.
        let Some(VoiceCommand::Hold(press)) = old_rx.recv().await else {
            panic!("unmute carries a permission");
        };
        assert!(press.is_held());
        assert!(call.send(VoiceCommand::Mute));
        assert!(!press.is_held());
        assert!(matches!(old_rx.recv().await, Some(VoiceCommand::Mute)));
        for silence in [VoiceCommand::Mute, VoiceCommand::Deafen(true)] {
            assert!(call.send(VoiceCommand::Unmute));
            let Some(VoiceCommand::Hold(next)) = old_rx.recv().await else {
                panic!("unmute carries a permission");
            };
            assert!(next.is_held());
            assert!(call.send(silence));
            assert!(!next.is_held());
            old_rx.recv().await;
        }
        assert!(call.send(VoiceCommand::Deafen(false)));
        drop(old_rx);
        assert!(call.send(VoiceCommand::Unmute));
        let peer = VoicePeer {
            sid: "sid".into(),
            code: "member".into(),
            microphone: RemoteMic::Open,
            screen: RemoteScreen::None,
        };
        assert!(call.send(VoiceCommand::Volume {
            peer: peer.clone(),
            level: 1.5
        }));
        assert_eq!(call.level(&peer), 1.5);
        // Muting one person for yourself never ends the call.
        assert!(call.send(VoiceCommand::Volume {
            peer: peer.clone(),
            level: 0.0
        }));
        assert_eq!(call.level(&peer), 0.0);
        tx.send(Delivery::Event(Box::new(VoiceEvent::Recovering)))
            .unwrap();
        let (new, mut new_rx) = mpsc::unbounded_channel();
        tx.send(Delivery::Ready(new, Hearing::Deafened)).unwrap();
        assert_eq!(call.try_recv(), Ok(VoiceEvent::Recovering));
        assert!(call.commands.is_none());
        assert_eq!(call.try_recv(), Ok(VoiceEvent::RestoredDeafened));
        assert!(matches!(
            new_rx.try_recv(),
            Err(mpsc::error::TryRecvError::Empty)
        ));
        assert!(call.send(VoiceCommand::Deafen(false)));
        assert!(matches!(
            new_rx.recv().await,
            Some(VoiceCommand::Deafen(false))
        ));
        // The worker can be busy renewing access. No input may end the call.
        for step in 0..500 {
            assert!(call.send(VoiceCommand::Volume {
                peer: peer.clone(),
                level: f64::from(step) / 500.0,
            }));
        }
        assert!(call.send(VoiceCommand::Mute));
        for _ in 0..500 {
            assert!(matches!(new_rx.try_recv(), Ok(VoiceCommand::Volume { .. })));
        }
        assert!(matches!(new_rx.try_recv(), Ok(VoiceCommand::Mute)));
        drop(new_rx);
        assert!(!call.send(VoiceCommand::Mute));
        drop(call);
        tokio::time::advance(Duration::from_secs(3)).await;
        assert!(result.await.is_err());
    }

    #[test]
    fn new_and_reconnected_rosters_subscribe_only_to_remote_microphones() {
        use lk::TrackSource::{Microphone, ScreenShare, ScreenShareAudio};
        use lk::TrackType::{Audio, Video};
        let fresh = || Roster {
            catalog: Default::default(),
            local: "me".into(),
            peers: Default::default(),
        };
        let track = |sid: &str, source: lk::TrackSource, kind: lk::TrackType| lk::TrackInfo {
            sid: sid.into(),
            source: source.into(),
            r#type: kind.into(),
            muted: true,
            ..Default::default()
        };
        let mut participant = lk::ParticipantInfo {
            sid: "remote".into(),
            name: "clr-ABCD-EFGH".into(),
            tracks: vec![
                track("video", ScreenShare, Video),
                track("system", ScreenShareAudio, Audio),
                track("invalid", Microphone, Video),
                track("mic", Microphone, Audio),
            ],
            ..Default::default()
        };
        let mut roster = fresh();
        let local = lk::ParticipantInfo {
            sid: "me".into(),
            ..participant.clone()
        };
        assert_eq!(roster.update(vec![local, participant.clone()]), ["mic"]);
        participant.tracks[3].muted = false;
        assert!(roster.update(vec![participant.clone()]).is_empty());
        assert_eq!(fresh().update(vec![participant.clone()]), ["mic"]);
        participant.tracks.pop();
        assert!(roster.update(vec![participant.clone()]).is_empty());
        participant.tracks.push(track("late", Microphone, Audio));
        assert_eq!(roster.update(vec![participant.clone()]), ["late"]);
        participant.state = lk::participant_info::State::Disconnected.into();
        assert!(roster.update(vec![participant]).is_empty());
        assert!(roster.peer("remote").is_none());
    }

    #[test]
    fn only_live_microphone_publications_open_the_remote_indicator() {
        let mut track = lk::TrackInfo {
            source: lk::TrackSource::Microphone.into(),
            r#type: lk::TrackType::Audio.into(),
            ..Default::default()
        };
        assert_eq!(RemoteMic::from_tracks(&[]), RemoteMic::Silent);
        assert_eq!(
            RemoteMic::from_tracks(std::slice::from_ref(&track)),
            RemoteMic::Open
        );
        track.muted = true;
        assert_eq!(
            RemoteMic::from_tracks(std::slice::from_ref(&track)),
            RemoteMic::Silent
        );
        track.muted = false;
        track.source = lk::TrackSource::ScreenShareAudio.into();
        assert_eq!(RemoteMic::from_tracks(&[track]), RemoteMic::Silent);
    }

    #[test]
    fn saved_sliders_reach_new_and_late_speakers_without_carrying_over_a_local_mute() {
        let mut playback = Playback::default();
        playback.volumes.restore(&BTreeMap::from([
            ("alice".into(), 35),
            ("bob".into(), 0),
            ("corrupt".into(), 201),
        ]));
        let people = |members: &[(&str, &str)]| Roster {
            catalog: Default::default(),
            local: "me".into(),
            peers: members
                .iter()
                .map(|&(sid, code)| {
                    let peer = VoicePeer {
                        sid: sid.into(),
                        code: code.into(),
                        microphone: RemoteMic::Open,
                        screen: RemoteScreen::None,
                    };
                    (sid.into(), (peer, Vec::new()))
                })
                .collect(),
        };
        let first = people(&[("a", "alice"), ("c", "corrupt")]);
        let alice = first.peer("a").unwrap();
        assert_eq!(playback.level(alice), 0.35);
        assert_eq!(playback.reconcile(&first), vec![("a".into(), 0.35)]);
        playback.remember(&VoiceCommand::Volume {
            peer: alice.clone(),
            level: 0.0,
        });
        let late = people(&[("a", "alice"), ("b", "bob")]);
        assert_eq!(playback.reconcile(&late), vec![("b".into(), 0.0)]);
        assert_eq!(playback.level(alice), 0.0);
        assert!(playback.reconcile(&late).is_empty());
        let next = people(&[("a", "new"), ("d", "alice")]);
        assert_eq!(
            playback.reconcile(&next),
            vec![("a".into(), 1.0), ("d".into(), 0.35)]
        );
        playback.volumes.set("alice", 155);
        let next_call = Playback {
            volumes: playback.volumes.clone(),
            ..Playback::default()
        };
        assert_eq!(next_call.level(next.peer("d").unwrap()), 1.55);
        assert_eq!(next_call.level(next.peer("a").unwrap()), 1.0);
    }

    #[test]
    fn only_unchanged_participants_keep_their_levels_across_recovery() {
        let mut playback = Playback::default();
        let peer = |sid: &str, code: &str| VoicePeer {
            sid: sid.into(),
            code: code.into(),
            microphone: RemoteMic::Open,
            screen: RemoteScreen::None,
        };
        let alice = peer("a", "alice");
        for member in [alice.clone(), peer("b", "bob"), peer("c", "cara")] {
            playback.remember(&VoiceCommand::Volume {
                peer: member,
                level: 0.0,
            });
        }
        playback.remember(&VoiceCommand::Deafen(true));
        let roster = Roster {
            catalog: Default::default(),
            local: "me".into(),
            peers: [alice, peer("b", "dan"), peer("d", "cara")]
                .into_iter()
                .map(|p| (p.sid.clone(), (p, Vec::new())))
                .collect(),
        };
        playback.reconcile(&roster);
        assert_eq!(playback.levels.len(), 1);
        assert_eq!(playback.levels["a"].1, 0.0);
        assert!(matches!(playback.hearing, Hearing::Deafened));
        playback.remember(&VoiceCommand::Deafen(false));
        assert!(matches!(playback.hearing, Hearing::Listening));
    }

    #[test]
    fn only_matching_voice_pongs_before_deadline_rearm_the_heartbeat() {
        let mut pulse = Heartbeat::default();
        let now = Instant::now();
        assert!(pulse.tick(now, 13).unwrap().is_some());
        pulse.pong(now, 12);
        assert!(pulse.tick(now, 14).unwrap().is_none());
        pulse.pong(now, 13);
        assert!(pulse.tick(now, 15).unwrap().is_some());
        pulse.pong(now + WAIT, 15);
        assert!(pulse.tick(now + WAIT, 16).is_err());
    }
    #[test]
    fn a_pong_that_waited_for_a_slow_unmute_still_counts() {
        let now = Instant::now();
        let slow = Duration::from_secs(20);
        let mut pulse = Heartbeat::default();
        pulse.extend(slow);
        assert!(pulse.tick(now, 7).unwrap().is_some());
        pulse.extend(slow);
        assert!(pulse.tick(now + slow, 8).unwrap().is_none());
        pulse.pong(now + slow, 7);
        assert!(pulse.tick(now + slow, 9).unwrap().is_some());
        // The server still has to answer in its own time.
        assert!(pulse.tick(now + slow + WAIT, 10).is_err());
    }
    #[test]
    fn publisher_requires_its_own_acknowledgment_and_never_unmutes_on_a_stale_answer() {
        let mut p = Publication::Announcing {
            cid: "id".into(),
            offer: "sdp".into(),
            deadline: Instant::now() + WAIT,
        };
        assert!(p.activate().is_err());
        assert!(p.published("old", "s".into()).is_err());
        assert!(p.published("id", String::new()).is_err());
        assert_eq!(p.published("id", "sid".into()).unwrap(), "sdp");
        assert!(p.mute(false).is_err());
        assert!(p.activate().is_err());
        p.answered().unwrap();
        assert!(p.answered().is_err());
        p.activate().unwrap();
        assert_eq!(p.mute(true).unwrap(), "sid");
        assert!(p.activate().is_err());
        assert_eq!(p.mute(false).unwrap(), "sid");
    }
    #[test]
    fn a_mute_after_a_key_release_closes_nothing_and_stays_unanswered() {
        let mut p = Publication::Announcing {
            cid: "id".into(),
            offer: "sdp".into(),
            deadline: Instant::now() + WAIT,
        };
        assert!(p.close().is_none());
        p.published("id", "sid".into()).unwrap();
        assert!(p.close().is_none());
        p.answered().unwrap();
        assert!(p.close().is_none());
        p.activate().unwrap();
        // The release closes the track. The late Mute finds it silent.
        assert_eq!(p.close().as_deref(), Some("sid"));
        assert!(p.close().is_none());
        p.mute(false).unwrap();
        assert_eq!(p.close().as_deref(), Some("sid"));
    }
    #[test]
    fn a_leave_that_asks_for_a_reconnection_enters_recovery() {
        use lk::leave_request::Action;
        let leave = |can_reconnect, action: Action| {
            left(&lk::LeaveRequest {
                can_reconnect,
                action: action.into(),
                ..Default::default()
            })
        };
        assert_eq!(leave(true, Action::Disconnect), LOST);
        assert_eq!(leave(false, Action::Resume), LOST);
        assert_eq!(leave(false, Action::Reconnect), LOST);
        assert_eq!(leave(false, Action::Disconnect), Failure::Removed);
    }

    #[test]
    fn a_busy_server_fails_only_the_unmute_and_keeps_the_call() {
        use clarity_protocol::GroupError::*;
        for error in [Unavailable, Conflict, RateLimited] {
            assert!(matches!(renewed(Err(error)), Ok(None)));
        }
        assert!(matches!(
            renewed(Err(Forbidden)),
            Err(Failure::Denied(Forbidden))
        ));
        let other = GroupReply::Snapshot { groups: vec![] };
        assert!(matches!(renewed(Ok(other)), Err(Failure::Stop(_))));
        let ice = IceConfiguration {
            ice_servers: vec![],
            expires_at: "soon".into(),
        };
        let reply = GroupReply::VoiceRefreshed {
            ice,
            server_timestamp: "now".into(),
        };
        assert!(matches!(renewed(Ok(reply)), Ok(Some((ice, _))) if ice.expires_at == "soon"));
    }

    #[test]
    fn deafen_keeps_the_existing_sender_and_never_opens_one() {
        let mut call = Call::<u32>::Listening;
        call.deafen(true).unwrap();
        assert!(matches!(call, Call::Deafened));
        assert!(call.deafen(true).is_err());
        call.deafen(false).unwrap();
        assert!(matches!(call, Call::Listening));
        call = Call::Sending(7);
        call.deafen(true).unwrap();
        assert!(matches!(call, Call::Paused(7)));
        call.deafen(false).unwrap();
        assert!(matches!(call, Call::Sending(7)));
    }
    #[test]
    fn only_first_subscriber_connection_reports_listening() {
        let mut call = Call::Joining(Instant::now());
        assert!(call.connected());
        assert!(!call.connected());
        assert!(call.sender().is_err());
    }
}
