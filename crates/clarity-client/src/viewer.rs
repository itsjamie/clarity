use std::sync::Arc;
use std::time::Duration;

use clarity_media::{
    ConnectionState, FrameSink, IceState, NativeHandle, NativeVideoSurface, Playback,
    PlaybackConfig, PlaybackError, PlaybackEvent, StreamStats,
};
use clarity_protocol::{
    ChatMessage, ClientMessage, ErrorCode, IceConfiguration, PROTOCOL_VERSION, RoomSnapshot,
    ServerMessage, SharingState, ViewerState,
};
use secrecy::ExposeSecret;
use tokio::sync::mpsc;
use tokio::time::Instant;

use crate::invite::Invitation;
use crate::presenter::{chat_envelope, queue_chat};
use crate::session_guard::{End, SessionGuard};
use crate::signaling::{
    ResumeOffer, SessionIdentity, SignalingClient, SignalingConfig, SignalingEvent, SignalingState,
    ice_refresh_delay, ice_refresh_retry, new_request_id,
};

/// How long a `Disconnected` connection may sit before the viewer asks the
/// presenter for an ICE restart; short blips recover on their own.
const ICE_RESTART_DEBOUNCE: Duration = Duration::from_secs(3);

/// Minimum spacing between automatic ICE restart requests, so a flapping
/// transport does not stack restarts. A manual request bypasses this.
const ICE_RESTART_MIN_INTERVAL: Duration = Duration::from_secs(5);

/// How long a viewer without a connection waits before asking for another one.
/// A presenter who loads the page again offers one unasked, and when the room
/// closed, the server says so in this time.
const NEW_OFFER_GRACE: Duration = Duration::from_secs(1);

/// Where the viewer stands. Derived from the viewer's admission and its media
/// connection rather than stored, so it cannot disagree with either:
///
/// ```text
/// Connecting        not authenticated yet
/// AwaitingApproval  authenticated; the presenter has not approved this viewer
/// Negotiating       approved; no media connection yet, or one that has never connected
/// Live              approved, and the media connection has connected
/// ```
///
/// `Live` holds through ICE restarts and in-place renegotiations, which reuse
/// the connection, through signaling resumes, and through transient
/// disconnects, which [`ViewerUpdate::Connection`] reports. A rebuilt
/// presenter connection returns to `Negotiating`; a fresh authentication
/// under a new peer id drops the old connection and starts over.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ViewerPhase {
    Connecting,
    AwaitingApproval,
    Negotiating,
    RetryNeeded,
    Live,
}

impl ViewerPhase {
    /// The phase for an admission and the media connection's progress:
    /// `None` without a connection, `Some(established)` with one.
    fn of(admission: &Admission, media: Option<bool>) -> Self {
        match (admission, media) {
            (Admission::Unauthenticated, _) => Self::Connecting,
            (Admission::Pending { .. }, _) => Self::AwaitingApproval,
            (Admission::Approved { .. }, Some(true)) => Self::Live,
            (Admission::Approved { .. }, _) => Self::Negotiating,
        }
    }
}

/// What a host asks the running session to do.
#[derive(Debug)]
pub enum ViewerCommand {
    Point(u16, u16),
    VideoLimit {
        reduced: bool,
    },
    /// Send a chat message to the room.
    Chat(String),
    /// Playback volume, `0.0` (muted) to `1.0`.
    SetVolume(f64),
    /// Rename this viewer for the room and for chat.
    SetDisplayName(String),
    /// Ask the presenter for an ICE restart now. Held until the presenter can
    /// receive it if it is disconnected.
    RestartIce,
    /// Leave the room; only this viewer is removed.
    Leave,
}

/// Progress reports for whatever front end hosts the session.
#[derive(Debug)]
pub enum ViewerUpdate {
    Marker {
        x: u16,
        y: u16,
        name: String,
    },
    Signaling(SignalingState),
    Phase(ViewerPhase),
    SharingState(SharingState),
    /// Server-clock seconds until the room expires, from the latest snapshot.
    RoomExpiry {
        expires_in_seconds: u64,
    },
    PresenterConnected(bool),
    Connection(ConnectionState),
    Ice(IceState),
    Stats(StreamStats),
    /// A chat message from the room, unwrapped from the `ChatMessage`
    /// envelope.
    Chat {
        sender: String,
        text: String,
    },
    /// The native overlay surface video renders on, emitted once per playback
    /// when the requested native path came up. The host positions it with
    /// [`NativeVideoSurface::set_rect`]; without this update, video arrives
    /// through the frame sink instead.
    NativeSurface(Arc<NativeVideoSurface>),
}

/// How a session ended when it ended on the room's terms rather than an error.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EndReason {
    RoomClosed,
    RoomExpired,
    /// The presenter declined this viewer's join request.
    Rejected,
    /// The join request expired before the presenter answered it.
    RequestExpired,
    Kicked,
    /// [`ViewerCommand::Leave`] ended the session.
    Left,
}

#[derive(Debug, thiserror::Error)]
pub enum ViewerError {
    #[error("the room did not accept this invitation: {0}")]
    AuthenticationFailed(String),
    #[error("media playback could not start: {0}")]
    PlaybackStart(#[from] PlaybackError),
    #[error("media playback failed: {0}")]
    Playback(String),
    #[error("signaling ended unexpectedly")]
    SignalingEnded,
}

pub struct ViewerSessionConfig {
    pub invitation: Invitation,
    pub display_name: Option<String>,
    /// Proves this viewer's identity when the room is friends-only; `None`
    /// fails authentication against such rooms.
    pub identity: Option<SessionIdentity>,
    pub force_relay: bool,
    /// Where decoded video is delivered. `Some` renders into the slot as RGBA
    /// (for an in-app display); `None` opens a native window.
    pub frames: Option<FrameSink>,
    /// Window handles for rendering video on a native Wayland subsurface
    /// instead of through `frames`. Keep `frames` set as well: if the overlay
    /// cannot be built, playback falls back to it silently.
    pub native: Option<NativeHandle>,
}

/// How far the server has admitted this viewer.
///
/// ```text
/// Unauthenticated --auth:succeeded-->        Pending | Approved, as the snapshot lists this peer
/// Pending         --viewer:approved (self)--> Approved
/// any             --auth:succeeded-->        Pending | Approved again; under a new peer id the
///                                            old media connection is dropped first
/// ```
#[derive(Debug, Clone, PartialEq, Eq)]
enum Admission {
    Unauthenticated,
    Pending { peer_id: String },
    Approved { peer_id: String },
}

impl Admission {
    fn peer_id(&self) -> Option<&str> {
        match self {
            Self::Unauthenticated => None,
            Self::Pending { peer_id } | Self::Approved { peer_id } => Some(peer_id),
        }
    }

    fn label(&self) -> &'static str {
        match self {
            Self::Unauthenticated => "unauthenticated",
            Self::Pending { .. } => "pending",
            Self::Approved { .. } => "approved",
        }
    }
}

/// The media connection to the presenter. Signaling requests a new offer
/// on resume only without playback, including before first approval.
///
/// ```text
/// None   --offer-->                                Active { established: false }  playback created
/// Active --Connected-->                            Active { established: true }
/// Active --relay install refused-->                AwaitingResume (retire old transport)
/// Active --Closed-->                               None   the presenter went away or gave this
///                                                  connection up, or it broke inside
/// None   --no offer came, see the scheduler-->     AwaitingResume
/// AwaitingResume --old offer-->                    unchanged
/// AwaitingResume --authenticated-->               None (ready for replacement offer)
/// Active --ICE restart or same-session re-offer--> Active, renegotiated in place
/// Active --plain offer, new SDP session id-->      Active { established: false }  playback recreated:
///                                                  the presenter rebuilt its connection
/// Active --auth:succeeded under a new peer id-->   None   the old connection is orphaned
/// Active --session ends | playback fails-->        None
/// ```
enum Media {
    None,
    AwaitingResume,
    Active {
        playback: Playback,
        events: mpsc::UnboundedReceiver<PlaybackEvent>,
        /// The presenter peer this connection runs to: answers, candidates,
        /// and restart requests go here.
        presenter: String,
        /// The SDP origin session id of the last accepted offer; it is stable
        /// across renegotiations of one connection and fresh for a new one.
        session_id: Option<String>,
        /// The connection has reached `Connected` at least once.
        established: bool,
    },
}

impl Media {
    fn authenticated(&mut self) {
        if matches!(self, Self::AwaitingResume) {
            *self = Self::None;
        }
    }

    fn established(&self) -> Option<bool> {
        match self {
            Self::None | Self::AwaitingResume => None,
            Self::Active { established, .. } => Some(*established),
        }
    }
}

/// Whether an offer renegotiates the current connection in place: an ICE
/// restart, or an in-place change (such as the web presenter adding audio at
/// idle -> live) that keeps the SDP session id. Anything else comes from a
/// rebuilt presenter connection, and only that may recreate playback:
/// answering an in-place renegotiation from a fresh transport would hand the
/// presenter's live connection an unusable answer.
fn renegotiates(ice_restart: bool, offered: Option<&str>, current: Option<&str>) -> bool {
    ice_restart || (offered.is_some() && offered == current)
}

/// When this viewer next asks the presenter for an ICE restart, or for another
/// connection once the one it had closed: the web client's
/// `IceRestartScheduler`, plus holding a request the presenter cannot receive.
///
/// ```text
/// Idle      --Failed-->                   Scheduled { at: now + cooldown left }
/// Idle      --Disconnected-->             Scheduled { at: now + max(debounce, cooldown left) }
/// Scheduled --Failed-->                   Scheduled { at: the earlier of the two }
/// Scheduled | Held --Disconnected-->      unchanged
/// Scheduled | Held --Connected-->         Idle
/// Idle | Scheduled | Held --Closed-->     Scheduled { at: now + max(offer grace, cooldown left) }
/// any       --an offer for a new connection--> Idle
/// Scheduled --at, presenter reachable-->  Idle   request sent
/// Scheduled --at, presenter unreachable--> Held
/// Held      --presenter reachable-->      Idle   request sent
/// Held      --presenter reachable, no connection--> Scheduled { at: now + offer grace }
/// Idle      --failure after 3 requests--> Exhausted until manual retry or recovery
/// any       --manual, reachable-->        Idle   request sent, cooldown bypassed
/// any       --manual, unreachable-->      Held
/// ```
///
/// Three requests without a successful connection suspend automatic retries.
/// A manual retry still works. Connected restores the automatic budget.
/// Every request sent starts the cooldown, so a failure inside it is
/// deferred to its end rather than dropped. The presenter is reachable while
/// signaling is connected and the presenter is in the room; a request sent
/// otherwise would be refused or dropped, and nothing would ask again.
#[derive(Debug)]
struct IceRestartScheduler {
    timer: RestartTimer,
    attempts: u8,
    last_request: Option<Instant>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RestartTimer {
    Idle,
    Scheduled { at: Instant },
    Held,
    Exhausted,
}

impl RestartTimer {
    fn label(self) -> &'static str {
        match self {
            Self::Idle => "idle",
            Self::Scheduled { .. } => "scheduled",
            Self::Held => "held",
            Self::Exhausted => "exhausted",
        }
    }
}

impl IceRestartScheduler {
    fn new() -> Self {
        Self {
            timer: RestartTimer::Idle,
            attempts: 0,
            last_request: None,
        }
    }

    fn deadline(&self) -> Option<Instant> {
        match self.timer {
            RestartTimer::Scheduled { at } => Some(at),
            RestartTimer::Idle | RestartTimer::Held | RestartTimer::Exhausted => None,
        }
    }

    fn on_connection(&mut self, state: ConnectionState, now: Instant) {
        match state {
            ConnectionState::Failed => self.schedule(now, Duration::ZERO, true),
            ConnectionState::Disconnected => self.schedule(now, ICE_RESTART_DEBOUNCE, false),
            ConnectionState::Connected => {
                self.attempts = 0;
                self.cancel();
            }
            // What was planned was for the connection that is gone.
            ConnectionState::Closed => {
                self.cancel();
                self.schedule(now, NEW_OFFER_GRACE, false);
            }
            ConnectionState::New | ConnectionState::Connecting => {}
        }
    }

    /// Arms the timer `delay` from now, never inside the cooldown. `advance`
    /// lets it bring an armed timer forward.
    fn schedule(&mut self, now: Instant, delay: Duration, advance: bool) {
        if self.attempts >= 3 {
            // A manual request held for the presenter must still be sent.
            if self.timer != RestartTimer::Held {
                self.set(RestartTimer::Exhausted);
            }
            return;
        }
        let at = now + delay.max(self.cooldown_left(now));
        match self.timer {
            RestartTimer::Idle => self.set(RestartTimer::Scheduled { at }),
            RestartTimer::Scheduled { at: armed } if advance && at < armed => {
                self.set(RestartTimer::Scheduled { at });
            }
            RestartTimer::Scheduled { .. } | RestartTimer::Held | RestartTimer::Exhausted => {}
        }
    }

    fn cooldown_left(&self, now: Instant) -> Duration {
        self.last_request.map_or(Duration::ZERO, |at| {
            ICE_RESTART_MIN_INTERVAL.saturating_sub(now.saturating_duration_since(at))
        })
    }

    /// The scheduled time came. Returns whether to send the request now; one
    /// the presenter cannot receive is held until it can.
    fn on_due(&mut self, now: Instant, reachable: bool) -> bool {
        match self.timer {
            RestartTimer::Scheduled { at } if at <= now => self.fire(now, reachable),
            _ => false,
        }
    }

    /// The presenter became reachable. Returns whether a held request is to
    /// be sent now.
    fn on_reachable(&mut self, now: Instant) -> bool {
        self.timer == RestartTimer::Held && self.fire(now, true)
    }

    /// The presenter became reachable, and there is no connection to restart. A
    /// held request gives the presenter's own offer time to come first.
    fn await_offer(&mut self, now: Instant) {
        if self.timer == RestartTimer::Held {
            self.set(RestartTimer::Scheduled {
                at: now + NEW_OFFER_GRACE,
            });
        }
    }

    /// A request from the person watching: bypasses the cooldown and
    /// replaces anything scheduled. Returns whether to send it now.
    fn request_now(&mut self, now: Instant, reachable: bool) -> bool {
        self.fire(now, reachable)
    }

    fn cancel(&mut self) {
        self.set(RestartTimer::Idle);
    }

    fn fire(&mut self, now: Instant, reachable: bool) -> bool {
        if reachable {
            self.attempts = self.attempts.saturating_add(1);
            self.last_request = Some(now);
            self.set(RestartTimer::Idle);
        } else {
            self.set(RestartTimer::Held);
        }
        reachable
    }

    fn set(&mut self, next: RestartTimer) {
        if self.timer != next {
            tracing::debug!(
                from = self.timer.label(),
                to = next.label(),
                "ice restart request"
            );
        }
        self.timer = next;
    }
}

/// Joins a room as a viewer and renders the presenter's stream until the room
/// ends, the presenter removes the viewer, playback fails, or
/// [`ViewerCommand::Leave`] arrives.
///
/// The session mirrors the web viewer: admission may hold in
/// `AwaitingApproval`; every presenter offer (initial, source change, ICE
/// restart) renegotiates the same playback; signaling drops are ridden out
/// with resume while media keeps flowing, and a resume rejected after the
/// grace window falls back to a fresh join under a new peer id, which drops
/// the orphaned playback and awaits a fresh offer. The viewer's state is an
/// [`Admission`] and a [`Media`]; [`ViewerPhase`] is derived from the two.
pub struct ViewerSession {
    signaling: SignalingClient,
    signaling_events: mpsc::UnboundedReceiver<SignalingEvent>,
    updates: mpsc::UnboundedSender<ViewerUpdate>,
    commands: mpsc::UnboundedReceiver<ViewerCommand>,
    display_name: Option<String>,
    force_relay: bool,
    frames: Option<FrameSink>,
    native: Option<NativeHandle>,
    admission: Admission,
    media: Media,
    /// The phase last reported, so each change is reported exactly once.
    reported_phase: ViewerPhase,
    ice: Option<IceConfiguration>,
    /// Volume to apply to the current and any recreated playback.
    volume: Option<f64>,
    /// Chat sent before playback exists, flushed once it starts.
    pending_chat: Vec<String>,
    restart: IceRestartScheduler,
    /// Signaling is authenticated, so a restart request can leave.
    signaling_connected: bool,
    /// The presenter is in the room, so a restart request can arrive.
    presenter_connected: bool,
    /// Fires shortly before the current ICE configuration's TURN credentials
    /// expire; an `ice:refresh` keeps restarts and rebuilds relay-capable.
    ice_refresh: Option<std::pin::Pin<Box<tokio::time::Sleep>>>,
}

impl ViewerSession {
    pub fn start(
        config: ViewerSessionConfig,
        updates: mpsc::UnboundedSender<ViewerUpdate>,
        commands: mpsc::UnboundedReceiver<ViewerCommand>,
    ) -> Self {
        let authentication = ClientMessage::AuthViewer {
            protocol_version: PROTOCOL_VERSION,
            request_id: new_request_id(),
            room_id: config.invitation.room_id.clone(),
            viewer_secret: config.invitation.secret.expose_secret().to_owned(),
            display_name: config.display_name.clone(),
        };
        let (signaling, signaling_events) = SignalingClient::connect(SignalingConfig {
            url: config.invitation.signaling_url.clone(),
            origin: config.invitation.origin.clone(),
            room_id: config.invitation.room_id.clone(),
            authentication,
            identity: config.identity,
        });
        signaling.set_resume_offer(ResumeOffer::Request);
        Self {
            signaling,
            signaling_events,
            updates,
            commands,
            display_name: config.display_name,
            force_relay: config.force_relay,
            frames: config.frames,
            native: config.native,
            admission: Admission::Unauthenticated,
            media: Media::None,
            reported_phase: ViewerPhase::Connecting,
            ice: None,
            volume: None,
            pending_chat: Vec::new(),
            restart: IceRestartScheduler::new(),
            signaling_connected: false,
            presenter_connected: true,
            ice_refresh: None,
        }
    }

    fn guard_ended(&mut self, end: End) -> Result<EndReason, ViewerError> {
        match end {
            End::Expired => Ok(self.finish(EndReason::RoomExpired, false)),
            End::Unreachable => {
                self.drop_media();
                self.signaling.disconnect(false);
                Err(ViewerError::SignalingEnded)
            }
        }
    }

    pub async fn run(mut self) -> Result<EndReason, ViewerError> {
        let mut guard = SessionGuard::new();
        loop {
            let delay = match guard.check() {
                Ok(delay) => delay,
                Err(end) => return self.guard_ended(end),
            };
            let playback_event = async {
                match &mut self.media {
                    Media::Active { events, .. } => events.recv().await,
                    Media::None | Media::AwaitingResume => std::future::pending().await,
                }
            };
            let ice_refresh_due = async {
                match &mut self.ice_refresh {
                    Some(sleep) => sleep.as_mut().await,
                    None => std::future::pending().await,
                }
            };
            let restart_at = self.restart.deadline();
            let restart_due = async move {
                match restart_at {
                    Some(at) => tokio::time::sleep_until(at).await,
                    None => std::future::pending().await,
                }
            };
            tokio::select! {
                () = tokio::time::sleep(delay) => continue,
                command = self.commands.recv() => {
                    let Some(command) = command else {
                        return Ok(self.finish(EndReason::Left, true));
                    };
                    if let Some(end) = self.handle_command(command) {
                        return Ok(end);
                    }
                }
                () = ice_refresh_due => {
                    self.signaling.send(ClientMessage::IceRefresh {
                        protocol_version: PROTOCOL_VERSION,
                        request_id: new_request_id(),
                    });
                    // Retry cadence until the refreshed configuration arrives
                    // and re-arms the timer from its expiry.
                    self.ice_refresh = Some(Box::pin(tokio::time::sleep(ice_refresh_retry())));
                }
                () = restart_due => {
                    if self.restart.on_due(Instant::now(), self.presenter_reachable()) {
                        self.request_connection();
                    }
                }
                event = playback_event => {
                    if let Some(event) = event
                        && let Some(outcome) = self.handle_playback(event)?
                    {
                        return Ok(outcome);
                    }
                }
                event = self.signaling_events.recv() => {
                    let Some(event) = event else {
                        return self.guard_ended(End::Unreachable);
                    };
                    if let Err(end) = guard.observe(&event) {
                        return self.guard_ended(end);
                    }
                    match event {
                        SignalingEvent::State(state) => {
                            self.signaling_connected = state == SignalingState::Connected;
                            self.release_restart();
                            let _ = self.updates.send(ViewerUpdate::Signaling(state));
                        }
                        SignalingEvent::Message(message) => {
                            if let Some(outcome) = self.handle_message(*message)? {
                                return Ok(outcome);
                            }
                        }
                    }
                }
            }
        }
    }

    fn handle_command(&mut self, command: ViewerCommand) -> Option<EndReason> {
        match command {
            ViewerCommand::VideoLimit { reduced } => {
                if let Media::Active { playback, .. } = &self.media {
                    playback.request_video_limit(reduced);
                }
            }
            ViewerCommand::Point(x, y) => {
                if let Media::Active { playback, .. } = &self.media {
                    playback.point(x, y)
                }
            }
            ViewerCommand::Chat(text) => {
                let sender = self
                    .display_name
                    .clone()
                    .unwrap_or_else(|| "Viewer".to_owned());
                if let Some(envelope) = chat_envelope(&sender, &text) {
                    match &self.media {
                        Media::Active { playback, .. } => playback.send_chat(&envelope),
                        Media::None | Media::AwaitingResume => {
                            queue_chat(&mut self.pending_chat, envelope)
                        }
                    }
                } else {
                    tracing::warn!("dropping an oversized outbound chat message");
                }
            }
            ViewerCommand::SetVolume(level) => {
                self.volume = Some(level);
                if let Media::Active { playback, .. } = &self.media {
                    playback.set_volume(level);
                }
            }
            ViewerCommand::SetDisplayName(name) => {
                self.display_name = Some(name.clone());
                self.signaling.send(ClientMessage::ViewerUpdateDisplayName {
                    protocol_version: PROTOCOL_VERSION,
                    request_id: new_request_id(),
                    display_name: Some(name),
                });
            }
            ViewerCommand::RestartIce => {
                if self.restart.timer == RestartTimer::Exhausted
                    && let Media::Active { established, .. } = &mut self.media
                {
                    *established = false;
                }
                let can_ask = match self.media {
                    Media::Active { .. } => true,
                    Media::None => matches!(self.admission, Admission::Approved { .. }),
                    Media::AwaitingResume => false,
                };
                if can_ask
                    && self
                        .restart
                        .request_now(Instant::now(), self.presenter_reachable())
                {
                    self.request_connection();
                }
                self.update_phase();
            }
            ViewerCommand::Leave => return Some(self.finish(EndReason::Left, true)),
        }
        None
    }

    fn handle_message(&mut self, message: ServerMessage) -> Result<Option<EndReason>, ViewerError> {
        match message {
            ServerMessage::AuthSucceeded {
                server_timestamp,
                peer_id,
                snapshot,
                ice_configuration,
                ..
            } => {
                if self
                    .admission
                    .peer_id()
                    .is_some_and(|known| known != peer_id)
                {
                    // A fresh authentication replaced an expired resume: the
                    // old media connection is orphaned, so drop it and await
                    // a fresh offer, as the web viewer does.
                    tracing::info!("rejoined under a new peer id; dropping the orphaned stream");
                    self.drop_media();
                }
                self.ice_refresh = Some(Box::pin(tokio::time::sleep(ice_refresh_delay(
                    &server_timestamp,
                    &ice_configuration.expires_at,
                ))));
                self.ice = Some(ice_configuration);
                self.media.authenticated();
                let approved = find_self(&snapshot, &peer_id)
                    .is_some_and(|viewer| viewer.viewer_state == Some(ViewerState::Approved));
                self.set_admission(if approved {
                    Admission::Approved { peer_id }
                } else {
                    Admission::Pending { peer_id }
                });
                self.report_snapshot(&snapshot);
            }
            ServerMessage::RoomSnapshot { snapshot, .. } => self.report_snapshot(&snapshot),
            ServerMessage::RoomSharingStateUpdated { sharing_state, .. } => {
                let _ = self.updates.send(ViewerUpdate::SharingState(sharing_state));
            }
            ServerMessage::ViewerApproved { peer_id, .. } => {
                if self.admission.peer_id() == Some(peer_id.as_str()) {
                    self.set_admission(Admission::Approved { peer_id });
                }
            }
            ServerMessage::ViewerRejected {
                peer_id,
                request_id,
                ..
            } => {
                if self.admission.peer_id() == Some(peer_id.as_str()) {
                    let reason = rejection_reason(request_id.as_deref());
                    return Ok(Some(self.finish(reason, false)));
                }
            }
            ServerMessage::ViewerKicked { peer_id, .. } => {
                if self.admission.peer_id() == Some(peer_id.as_str()) {
                    return Ok(Some(self.finish(EndReason::Kicked, false)));
                }
            }
            ServerMessage::SignalOffer {
                source_peer_id,
                sdp,
                ice_restart,
                ..
            } => {
                let session_id = sdp_session_id(&sdp).map(str::to_owned);
                let in_place = match &self.media {
                    Media::Active {
                        session_id: current,
                        ..
                    } => renegotiates(ice_restart, session_id.as_deref(), current.as_deref()),
                    Media::None => false,
                    Media::AwaitingResume => return Ok(None),
                };
                if !in_place {
                    self.drop_media();
                } else if ice_restart
                    && let (Media::Active { playback, .. }, Some(ice)) =
                        (&mut self.media, &self.ice)
                    && !playback.prepare_restart(ice)
                {
                    self.drop_media();
                    self.request_connection();
                    return Ok(None);
                }
                self.ensure_media(source_peer_id, session_id)?
                    .accept_offer(&sdp)?;
                self.update_phase();
            }
            ServerMessage::SignalIceCandidate {
                candidate,
                sdp_m_line_index,
                ..
            } => {
                if let Media::Active { playback, .. } = &self.media {
                    playback
                        .add_remote_candidate(u32::from(sdp_m_line_index.unwrap_or(0)), &candidate);
                }
            }
            ServerMessage::IceConfiguration {
                configuration,
                server_timestamp,
                ..
            } => {
                self.ice_refresh = Some(Box::pin(tokio::time::sleep(ice_refresh_delay(
                    &server_timestamp,
                    &configuration.expires_at,
                ))));
                self.ice = Some(configuration);
            }
            ServerMessage::PresenterDisconnected { .. } => {
                self.presenter_connected = false;
                let _ = self.updates.send(ViewerUpdate::PresenterConnected(false));
            }
            ServerMessage::PresenterResumed { .. } => {
                self.presenter_connected = true;
                self.release_restart();
                let _ = self.updates.send(ViewerUpdate::PresenterConnected(true));
            }
            ServerMessage::RoomClosed { .. } => {
                return Ok(Some(self.finish(EndReason::RoomClosed, false)));
            }
            ServerMessage::RoomExpired { .. } => {
                return Ok(Some(self.finish(EndReason::RoomExpired, false)));
            }
            ServerMessage::AuthFailed { message, .. } => {
                self.drop_media();
                return Err(ViewerError::AuthenticationFailed(message));
            }
            ServerMessage::Error { code, message, .. } => match code {
                ErrorCode::RoomClosed => {
                    return Ok(Some(self.finish(EndReason::RoomClosed, false)));
                }
                ErrorCode::RoomExpired => {
                    return Ok(Some(self.finish(EndReason::RoomExpired, false)));
                }
                // A rejected message (a stale destination, a rate limit) is
                // not the end of the session.
                _ => tracing::warn!(?code, %message, "the server rejected a message"),
            },
            _ => {}
        }
        Ok(None)
    }

    fn handle_playback(&mut self, event: PlaybackEvent) -> Result<Option<EndReason>, ViewerError> {
        match event {
            PlaybackEvent::Answer { sdp } => {
                if let Some(destination) = self.presenter() {
                    self.signaling.send(ClientMessage::SignalAnswer {
                        protocol_version: PROTOCOL_VERSION,
                        request_id: new_request_id(),
                        destination_peer_id: destination,
                        sdp,
                    });
                }
            }
            PlaybackEvent::IceCandidate {
                candidate,
                sdp_m_line_index,
            } => {
                if let Some(destination) = self.presenter() {
                    self.signaling.send(ClientMessage::SignalIceCandidate {
                        protocol_version: PROTOCOL_VERSION,
                        request_id: new_request_id(),
                        destination_peer_id: destination,
                        candidate,
                        sdp_mid: None,
                        sdp_m_line_index: Some(u16::try_from(sdp_m_line_index).unwrap_or(u16::MAX)),
                    });
                }
            }
            PlaybackEvent::ConnectionState(state) => {
                if state == ConnectionState::Connected
                    && let Media::Active { established, .. } = &mut self.media
                {
                    *established = true;
                }
                // Nobody closes this side while it is watched, so the presenter
                // did, or it broke. That is not the end of the room.
                if state == ConnectionState::Closed {
                    self.drop_media();
                }
                // A failure this side sees asks the presenter to restart (the
                // presenter may not observe the same failure, so the request
                // covers an asymmetric break); a disconnect, which often heals
                // on its own, asks only after the debounce.
                self.restart.on_connection(state, Instant::now());
                self.update_phase();
                let _ = self.updates.send(ViewerUpdate::Connection(state));
            }
            PlaybackEvent::IceState(state) => {
                let _ = self.updates.send(ViewerUpdate::Ice(state));
            }
            PlaybackEvent::Stats(stats) => {
                let _ = self.updates.send(ViewerUpdate::Stats(stats));
            }
            PlaybackEvent::Marker { x, y, name } => {
                let _ = self.updates.send(ViewerUpdate::Marker { x, y, name });
            }
            PlaybackEvent::Chat { text } => match ChatMessage::from_json(&text) {
                Some(chat) => {
                    let _ = self.updates.send(ViewerUpdate::Chat {
                        sender: chat.sender,
                        text: chat.text,
                    });
                }
                None => {
                    tracing::warn!("dropping a chat payload that is not a ChatMessage envelope");
                }
            },
            PlaybackEvent::Ended { reason } => {
                self.drop_media();
                self.signaling.disconnect(true);
                return Err(ViewerError::Playback(reason));
            }
        }
        Ok(None)
    }

    fn presenter(&self) -> Option<String> {
        match &self.media {
            Media::Active { presenter, .. } => Some(presenter.clone()),
            Media::None | Media::AwaitingResume => None,
        }
    }

    /// A restart request reaches the presenter only while signaling is up and
    /// the presenter is in the room.
    fn presenter_reachable(&self) -> bool {
        self.signaling_connected && self.presenter_connected
    }

    /// Sends a held request once the presenter can receive it.
    fn release_restart(&mut self) {
        if !self.presenter_reachable() {
            return;
        }
        let now = Instant::now();
        if matches!(self.media, Media::None) {
            self.restart.await_offer(now);
        } else if self.restart.on_reachable(now) {
            self.request_connection();
        }
    }

    /// Asks the presenter to restart the connection, or to offer another one if
    /// there is none.
    fn request_connection(&mut self) {
        match &self.media {
            Media::Active { presenter, .. } => {
                self.signaling.send(ClientMessage::SignalIceRestart {
                    protocol_version: PROTOCOL_VERSION,
                    request_id: new_request_id(),
                    destination_peer_id: presenter.clone(),
                });
            }
            Media::None => {
                self.media = Media::AwaitingResume;
                self.signaling.resume_for_offer();
                self.update_phase();
            }
            Media::AwaitingResume => {}
        }
    }

    /// The playback for an offer from `presenter`, created when there is
    /// none; an existing one is renegotiated in place.
    fn ensure_media(
        &mut self,
        presenter: String,
        session_id: Option<String>,
    ) -> Result<&Playback, ViewerError> {
        match &mut self.media {
            Media::Active {
                presenter: current,
                session_id: current_session,
                ..
            } => {
                *current = presenter;
                if session_id.is_some() {
                    *current_session = session_id;
                }
            }
            Media::AwaitingResume => unreachable!("offers are ignored until resume"),
            Media::None => {
                let ice = self.ice.clone().ok_or_else(|| {
                    ViewerError::Playback("an offer arrived before the ICE configuration".into())
                })?;
                let (playback, events) = Playback::start(PlaybackConfig {
                    ice,
                    force_relay: self.force_relay,
                    frames: self.frames.clone(),
                    native: self.native,
                    audio_samples: None,
                })?;
                if let Some(surface) = playback.native_surface() {
                    let _ = self.updates.send(ViewerUpdate::NativeSurface(surface));
                }
                if let Some(level) = self.volume {
                    playback.set_volume(level);
                }
                for envelope in self.pending_chat.drain(..) {
                    playback.send_chat(&envelope);
                }
                self.signaling.set_resume_offer(ResumeOffer::Skip);
                self.media = Media::Active {
                    playback,
                    events,
                    presenter,
                    session_id,
                    established: false,
                };
            }
        }
        let Media::Active { playback, .. } = &self.media else {
            unreachable!("media was just ensured");
        };
        Ok(playback)
    }

    fn report_snapshot(&mut self, snapshot: &RoomSnapshot) {
        let _ = self
            .updates
            .send(ViewerUpdate::SharingState(snapshot.sharing_state));
        let _ = self.updates.send(ViewerUpdate::RoomExpiry {
            expires_in_seconds: snapshot.expires_in_seconds,
        });
        self.presenter_connected = snapshot.presenter_connected;
        self.release_restart();
        let _ = self.updates.send(ViewerUpdate::PresenterConnected(
            snapshot.presenter_connected,
        ));
    }

    fn set_admission(&mut self, admission: Admission) {
        if self.admission != admission {
            tracing::debug!(
                from = self.admission.label(),
                to = admission.label(),
                "viewer admission"
            );
            self.admission = admission;
        }
        self.update_phase();
    }

    /// Reports the phase derived from the current admission and media, when
    /// it changed.
    fn update_phase(&mut self) {
        let phase = if self.restart.timer == RestartTimer::Exhausted
            && matches!(self.admission, Admission::Approved { .. })
        {
            ViewerPhase::RetryNeeded
        } else {
            ViewerPhase::of(&self.admission, self.media.established())
        };
        if self.reported_phase != phase {
            tracing::debug!(from = ?self.reported_phase, to = ?phase, "viewer phase");
            self.reported_phase = phase;
            let _ = self.updates.send(ViewerUpdate::Phase(phase));
        }
    }

    fn finish(&mut self, reason: EndReason, announce_leave: bool) -> EndReason {
        self.drop_media();
        self.signaling.disconnect(announce_leave);
        reason
    }

    /// Closes the playback, if any; a pending restart request goes with it.
    fn drop_media(&mut self) {
        if let Media::Active {
            playback, events, ..
        } = std::mem::replace(&mut self.media, Media::None)
        {
            self.signaling.set_resume_offer(ResumeOffer::Request);
            drop(events);
            playback.close();
        }
        self.restart.cancel();
    }
}

/// Why a `viewer:rejected` for this viewer ended the session. A presenter's
/// rejection always carries the request id of its `viewer:reject`; the server
/// expiring an unanswered request sends none.
fn rejection_reason(request_id: Option<&str>) -> EndReason {
    match request_id {
        Some(_) => EndReason::Rejected,
        None => EndReason::RequestExpired,
    }
}

/// The `<sess-id>` field of the SDP origin (`o=`) line, or `None` when the
/// SDP has no parseable origin.
fn sdp_session_id(sdp: &str) -> Option<&str> {
    sdp.lines()
        .find_map(|line| line.strip_prefix("o="))
        .and_then(|origin| origin.split_whitespace().nth(1))
}

fn find_self<'a>(
    snapshot: &'a RoomSnapshot,
    peer_id: &str,
) -> Option<&'a clarity_protocol::PeerSnapshot> {
    snapshot
        .pending_viewers
        .iter()
        .chain(snapshot.approved_viewers.iter())
        .find(|viewer| viewer.peer_id == peer_id)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn seconds(value: f64) -> Duration {
        Duration::from_secs_f64(value)
    }

    #[test]
    fn transport_replacement_waits_for_a_successful_resume() {
        let mut media = Media::AwaitingResume;
        assert_eq!(media.established(), None);
        media.authenticated();
        assert!(matches!(media, Media::None));
        media.authenticated();
        assert!(matches!(media, Media::None));
    }

    #[test]
    fn the_phase_follows_admission_and_the_media_connection() {
        let pending = Admission::Pending {
            peer_id: "self".into(),
        };
        let approved = Admission::Approved {
            peer_id: "self".into(),
        };
        assert_eq!(
            ViewerPhase::of(&Admission::Unauthenticated, None),
            ViewerPhase::Connecting
        );
        assert_eq!(
            ViewerPhase::of(&pending, None),
            ViewerPhase::AwaitingApproval
        );
        assert_eq!(ViewerPhase::of(&approved, None), ViewerPhase::Negotiating);
        assert_eq!(
            ViewerPhase::of(&approved, Some(false)),
            ViewerPhase::Negotiating
        );
        assert_eq!(ViewerPhase::of(&approved, Some(true)), ViewerPhase::Live);
    }

    /// An ICE restart or same-session re-offer keeps the established
    /// connection, so the phase stays `Live` while video plays. Before, every
    /// offer set `Negotiating`, and nothing set `Live` again unless the
    /// connection happened to leave and re-enter `Connected`.
    #[test]
    fn only_a_rebuilt_presenter_connection_replaces_playback() {
        assert!(renegotiates(true, Some("2"), Some("1")), "an ICE restart");
        assert!(renegotiates(false, Some("1"), Some("1")), "same session");
        assert!(!renegotiates(false, Some("2"), Some("1")), "a rebuild");
        assert!(!renegotiates(false, None, None), "no origin to compare");
        assert!(!renegotiates(false, Some("1"), None));
    }

    #[test]
    fn persistent_failure_caps_restarts_until_connected_but_allows_manual_retry() {
        let mut scheduler = IceRestartScheduler::new();
        let mut now = Instant::now();
        for _ in 0..3 {
            scheduler.on_connection(ConnectionState::Failed, now);
            assert!(scheduler.on_due(now, true));
            now += ICE_RESTART_MIN_INTERVAL;
        }
        scheduler.on_connection(ConnectionState::Failed, now);
        assert_eq!(scheduler.deadline(), None);
        assert_eq!(scheduler.timer, RestartTimer::Exhausted);
        assert!(!scheduler.request_now(now, false));
        scheduler.on_connection(ConnectionState::Disconnected, now);
        assert_eq!(scheduler.timer, RestartTimer::Held);
        assert!(scheduler.on_reachable(now));
        scheduler.on_connection(ConnectionState::Failed, now);
        assert_eq!(scheduler.timer, RestartTimer::Exhausted);
        assert!(scheduler.request_now(now, true));
        assert_eq!(scheduler.timer, RestartTimer::Idle);
        scheduler.on_connection(ConnectionState::Connected, now);
        now += ICE_RESTART_MIN_INTERVAL;
        scheduler.on_connection(ConnectionState::Failed, now);
        assert!(scheduler.on_due(now, true));
    }

    #[test]
    fn a_failure_asks_at_once_and_a_disconnect_after_the_debounce() {
        let t0 = Instant::now();
        let mut scheduler = IceRestartScheduler::new();
        scheduler.on_connection(ConnectionState::Disconnected, t0);
        assert_eq!(scheduler.deadline(), Some(t0 + ICE_RESTART_DEBOUNCE));
        assert!(!scheduler.on_due(t0 + seconds(2.9), true), "not due yet");
        assert!(scheduler.on_due(t0 + ICE_RESTART_DEBOUNCE, true));
        assert_eq!(scheduler.deadline(), None);

        let mut scheduler = IceRestartScheduler::new();
        scheduler.on_connection(ConnectionState::Failed, t0);
        assert_eq!(scheduler.deadline(), Some(t0));
    }

    #[test]
    fn a_failure_brings_a_pending_disconnect_check_forward() {
        let t0 = Instant::now();
        let mut scheduler = IceRestartScheduler::new();
        scheduler.on_connection(ConnectionState::Disconnected, t0);
        scheduler.on_connection(ConnectionState::Failed, t0 + seconds(1.0));
        assert_eq!(scheduler.deadline(), Some(t0 + seconds(1.0)));
        scheduler.on_connection(ConnectionState::Disconnected, t0 + seconds(1.5));
        assert_eq!(
            scheduler.deadline(),
            Some(t0 + seconds(1.0)),
            "a later disconnect does not push it back"
        );
    }

    /// A one-sided break that fails again inside the cooldown is asked about
    /// when the cooldown ends. Before, the request was dropped and never
    /// repeated.
    #[test]
    fn a_failure_during_the_cooldown_is_deferred_not_dropped() {
        let t0 = Instant::now();
        let mut scheduler = IceRestartScheduler::new();
        scheduler.on_connection(ConnectionState::Failed, t0);
        assert!(scheduler.on_due(t0, true));

        scheduler.on_connection(ConnectionState::Failed, t0 + seconds(2.0));
        assert_eq!(scheduler.deadline(), Some(t0 + ICE_RESTART_MIN_INTERVAL));
        assert!(scheduler.on_due(t0 + ICE_RESTART_MIN_INTERVAL, true));

        scheduler.on_connection(ConnectionState::Disconnected, t0 + seconds(6.0));
        assert_eq!(
            scheduler.deadline(),
            Some(t0 + ICE_RESTART_MIN_INTERVAL + ICE_RESTART_MIN_INTERVAL),
            "the cooldown outlasts the debounce here"
        );
    }

    /// A debounce armed by a disconnect that healed must not fire into a
    /// later episode. Before, the spawned timer outlived the reconnect.
    #[test]
    fn reconnecting_cancels_a_scheduled_request() {
        let t0 = Instant::now();
        let mut scheduler = IceRestartScheduler::new();
        scheduler.on_connection(ConnectionState::Disconnected, t0);
        scheduler.on_connection(ConnectionState::Connected, t0 + seconds(1.0));
        assert_eq!(scheduler.deadline(), None);
        assert!(!scheduler.on_due(t0 + ICE_RESTART_DEBOUNCE, true));

        scheduler.on_connection(ConnectionState::Disconnected, t0 + seconds(2.0));
        assert_eq!(
            scheduler.deadline(),
            Some(t0 + seconds(2.0) + ICE_RESTART_DEBOUNCE),
            "a new episode gets the full debounce"
        );
        scheduler.on_connection(ConnectionState::Closed, t0 + seconds(3.0));
        assert_eq!(
            scheduler.deadline(),
            Some(t0 + seconds(3.0) + NEW_OFFER_GRACE),
            "the old connection needs nothing, but a new one may have to be asked for"
        );
        scheduler.cancel();
        assert_eq!(scheduler.deadline(), None, "an offer came by itself");
    }

    /// Before, a presenter who loaded the page again ended the session of
    /// everyone who watched with the desktop app.
    #[test]
    fn a_closed_connection_is_asked_for_again_when_no_offer_comes() {
        let t0 = Instant::now();
        let mut scheduler = IceRestartScheduler::new();
        scheduler.on_connection(ConnectionState::Closed, t0);
        assert!(!scheduler.on_due(t0 + seconds(0.9), true), "not due yet");
        assert!(!scheduler.on_due(t0 + NEW_OFFER_GRACE, false));
        assert_eq!(scheduler.timer, RestartTimer::Held, "the presenter is away");

        // Back again, usually with an offer. The request is for when none comes.
        let back = t0 + seconds(8.0);
        scheduler.await_offer(back);
        assert_eq!(scheduler.deadline(), Some(back + NEW_OFFER_GRACE));
        scheduler.await_offer(back + seconds(0.5));
        assert_eq!(
            scheduler.deadline(),
            Some(back + NEW_OFFER_GRACE),
            "every sign of life is not a new wait"
        );
        assert!(scheduler.on_due(back + NEW_OFFER_GRACE, true));

        // One that closes each time is not asked for without end.
        let mut now = back + NEW_OFFER_GRACE;
        for _ in 0..2 {
            scheduler.on_connection(ConnectionState::Closed, now);
            assert_eq!(scheduler.deadline(), Some(now + ICE_RESTART_MIN_INTERVAL));
            now += ICE_RESTART_MIN_INTERVAL;
            assert!(scheduler.on_due(now, true));
        }
        scheduler.on_connection(ConnectionState::Closed, now);
        assert_eq!(scheduler.timer, RestartTimer::Exhausted);
        assert!(scheduler.request_now(now, true), "by hand it still works");
    }

    /// A request due while the presenter cannot receive it waits for the
    /// presenter instead of being refused and forgotten.
    #[test]
    fn a_request_the_presenter_cannot_receive_is_held_until_it_can() {
        let t0 = Instant::now();
        let mut scheduler = IceRestartScheduler::new();
        scheduler.on_connection(ConnectionState::Failed, t0);
        assert!(!scheduler.on_due(t0, false));
        assert_eq!(scheduler.timer, RestartTimer::Held);
        scheduler.on_connection(ConnectionState::Failed, t0 + seconds(1.0));
        assert_eq!(scheduler.timer, RestartTimer::Held, "still held");
        assert!(scheduler.on_reachable(t0 + seconds(9.0)));
        assert_eq!(scheduler.timer, RestartTimer::Idle);
        assert!(!scheduler.on_reachable(t0 + seconds(9.5)), "sent once");

        scheduler.on_connection(ConnectionState::Failed, t0 + seconds(20.0));
        assert!(!scheduler.on_due(t0 + seconds(20.0), false));
        scheduler.on_connection(ConnectionState::Connected, t0 + seconds(21.0));
        assert!(
            !scheduler.on_reachable(t0 + seconds(22.0)),
            "a recovered connection needs no restart"
        );
    }

    #[test]
    fn an_unanswered_request_that_expires_is_not_reported_as_declined() {
        assert_eq!(rejection_reason(Some("reject-1")), EndReason::Rejected);
        assert_eq!(rejection_reason(None), EndReason::RequestExpired);
    }

    #[test]
    fn a_manual_request_bypasses_the_cooldown() {
        let t0 = Instant::now();
        let mut scheduler = IceRestartScheduler::new();
        scheduler.on_connection(ConnectionState::Failed, t0);
        assert!(scheduler.on_due(t0, true));
        assert!(scheduler.request_now(t0 + seconds(1.0), true));
        scheduler.on_connection(ConnectionState::Disconnected, t0 + seconds(1.0));
        assert!(
            scheduler.request_now(t0 + seconds(1.5), true),
            "and replaces the scheduled check"
        );
        assert_eq!(scheduler.deadline(), None);
        assert!(!scheduler.request_now(t0 + seconds(2.0), false));
        assert_eq!(scheduler.timer, RestartTimer::Held);
    }
}
