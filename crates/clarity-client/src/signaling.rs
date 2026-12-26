use std::collections::VecDeque;
use std::sync::Arc;
use std::time::Duration;

use crate::rooms::ServerEndpoints;
use crate::session_guard::Sample;
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64;
use clarity_protocol::{ClientMessage, ErrorCode, PROTOCOL_VERSION, ServerMessage};
use futures_util::{SinkExt, StreamExt};
use secrecy::{ExposeSecret, SecretString};
use tokio::net::TcpStream;
use tokio::sync::{mpsc, watch};
use tokio::time::Instant;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::handshake::client::Request;
use tokio_tungstenite::tungstenite::http::HeaderValue;
use tokio_tungstenite::tungstenite::http::header::ORIGIN;
use tokio_tungstenite::{MaybeTlsStream, WebSocketStream};

const PROBE_AFTER: Duration = Duration::from_secs(30);
const PROBE_TIMEOUT: Duration = Duration::from_secs(10);

/// One instance per socket. Authentication enters Listening. Any validated
/// server message postpones a probe while listening. After 30 quiet seconds
/// request fresh ICE credentials and require a matching reply within 10s.
/// Other messages cannot postpone the deadline. Lost ends this socket only.
enum LinkWatch {
    Authenticating,
    Listening(Sample),
    Probing { sent: Sample, request: String },
    Lost,
}

impl LinkWatch {
    fn received(&mut self, message: &ServerMessage, now: Sample) {
        match self {
            Self::Authenticating if matches!(message, ServerMessage::AuthSucceeded { .. }) => {
                *self = Self::Listening(now);
            }
            Self::Listening(last) => *last = now,
            Self::Probing { sent, request } => {
                if sent.elapsed(now) >= PROBE_TIMEOUT {
                    *self = Self::Lost;
                } else if matches!(message,
                    ServerMessage::IceConfiguration { request_id, .. }
                    | ServerMessage::Error { request_id: Some(request_id), .. } if request_id == request)
                {
                    *self = Self::Listening(now);
                }
            }
            Self::Authenticating | Self::Lost => {}
        }
    }

    fn check(&mut self, now: Sample, request: impl FnOnce() -> String) -> Option<ClientMessage> {
        match self {
            Self::Listening(last) if last.elapsed(now) >= PROBE_AFTER => {
                let request_id = request();
                *self = Self::Probing {
                    sent: now,
                    request: request_id.clone(),
                };
                Some(ClientMessage::IceRefresh {
                    protocol_version: PROTOCOL_VERSION,
                    request_id,
                })
            }
            Self::Probing { sent, .. } if sent.elapsed(now) >= PROBE_TIMEOUT => {
                *self = Self::Lost;
                None
            }
            _ => None,
        }
    }
}

/// Signs a challenge with the local identity's private key, returning the
/// 64-byte Ed25519 signature. Injected so this crate needs no knowledge of how
/// identities are stored.
pub type Signer = Arc<dyn Fn(&[u8]) -> [u8; 64] + Send + Sync>;

/// Proof material for rooms that require an identity (friends-only rooms).
/// The signaling client answers the server's `auth:identity-challenge` with it
/// during authentication.
#[derive(Clone)]
pub struct SessionIdentity {
    /// The 32-byte Ed25519 public key.
    pub public_key: Vec<u8>,
    pub sign: Signer,
}

/// Mirrors the web client's signaling states so both clients describe
/// connection health in the same vocabulary. Each state is reported once, on
/// entry:
///
/// ```text
/// Connecting      the first dial
/// Authenticating  a socket is open and its authentication (resume or fresh) is in flight
/// Connected       authenticated; sends go straight out
/// Reconnecting    the link dropped; waiting out the backoff and redialing
/// Closed          terminal: the session was ended on purpose
/// Failed          terminal: the configuration is unusable, or the server
///                 rejected the session's own credentials
/// ```
///
/// A redial that fails keeps the link `Reconnecting` and is not reported
/// again. Every new socket's authentication is: a resume the server rejects
/// is followed directly by a second `Authenticating` for the fresh attempt.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SignalingState {
    Connecting,
    Authenticating,
    Connected,
    Reconnecting,
    Closed,
    Failed,
}

impl SignalingState {
    /// Whether the server is out of reach from here on. None changes nothing:
    /// a socket that opens is no answer yet, and may well be lost again.
    pub fn server_lost(self) -> Option<bool> {
        match self {
            Self::Reconnecting => Some(true),
            Self::Connected => Some(false),
            Self::Connecting | Self::Authenticating | Self::Closed | Self::Failed => None,
        }
    }
}

#[derive(Debug)]
pub enum SignalingEvent {
    State(SignalingState),
    Message(Box<ServerMessage>),
}

#[derive(Clone)]
pub struct SignalingConfig {
    pub url: String,
    /// Origin header for the upgrade request; the server rejects upgrades
    /// without an allowlisted origin.
    pub origin: String,
    pub room_id: String,
    pub authentication: ClientMessage,
    /// Answers the identity challenge friends-only rooms issue during
    /// authentication. Without one, such rooms fail authentication.
    pub identity: Option<SessionIdentity>,
}

enum Command {
    ResumeForOffer,
    Send(Box<ClientMessage>),
    Disconnect { send_leave: bool },
}

/// Owns the signaling WebSocket for one session: authentication, session
/// resume across reconnects, heartbeat replies, identity challenges, and
/// bounded exponential backoff. Server messages and state changes arrive on
/// the event channel; heartbeats and identity challenges are answered
/// internally and never surface.
///
/// A resume rejected by the server (grace window passed, or the peer already
/// pruned) falls back to the original authentication within the media
/// session's grace period. A rejection of original credentials is final, as in the
/// web client: retrying would only meet the same refusal.
///
/// Messages carrying user intent (approvals, kicks, room close, sharing
/// state, display name) sent while the connection is down are queued and
/// replayed once authentication completes. Reactive signaling traffic
/// (offers, answers, candidates) is dropped instead — the triggering server
/// message will not arrive again until after the session resumes. Neither
/// kind cuts a reconnect backoff short.
pub struct SignalingClient {
    resume_offer: watch::Sender<ResumeOffer>,
    commands: mpsc::UnboundedSender<Command>,
}

/// Projection of viewer media for the next handshake. Only a viewer
/// without playback requests an offer. The server gates it on approval.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum ResumeOffer {
    Request,
    Skip,
}

impl SignalingClient {
    pub fn connect(config: SignalingConfig) -> (Self, mpsc::UnboundedReceiver<SignalingEvent>) {
        let (events, event_receiver) = mpsc::unbounded_channel();
        let (commands, command_receiver) = mpsc::unbounded_channel();
        let (resume_offer, offer) = watch::channel(ResumeOffer::Skip);
        tokio::spawn(run(config, command_receiver, events, offer));
        (
            Self {
                commands,
                resume_offer,
            },
            event_receiver,
        )
    }

    /// Connects to a room as its presenter, which the secret proves.
    pub(crate) fn connect_presenter(
        server: ServerEndpoints,
        room_id: String,
        presenter_secret: &SecretString,
    ) -> (Self, mpsc::UnboundedReceiver<SignalingEvent>) {
        Self::connect(SignalingConfig {
            url: server.signaling_url,
            origin: server.origin,
            authentication: ClientMessage::AuthPresenter {
                protocol_version: PROTOCOL_VERSION,
                request_id: new_request_id(),
                room_id: room_id.clone(),
                presenter_secret: presenter_secret.expose_secret().to_owned(),
            },
            room_id,
            identity: None,
        })
    }

    pub(crate) fn set_resume_offer(&self, offer: ResumeOffer) {
        self.resume_offer.send_replace(offer);
    }

    /// Retire this link without leaving. The next resume requests a fresh
    /// presenter transport for the existing admission.
    pub(crate) fn resume_for_offer(&self) {
        self.set_resume_offer(ResumeOffer::Request);
        let _ = self.commands.send(Command::ResumeForOffer);
    }

    pub fn send(&self, message: ClientMessage) {
        let _ = self.commands.send(Command::Send(Box::new(message)));
    }

    /// Ends the session permanently. With `send_leave`, announces departure so
    /// the server releases this peer immediately instead of waiting out the
    /// resume grace window.
    pub fn disconnect(&self, send_leave: bool) {
        let _ = self.commands.send(Command::Disconnect { send_leave });
    }
}

pub fn new_request_id() -> String {
    uuid::Uuid::new_v4().to_string()
}

/// How long before its expiry an ICE configuration is refreshed, so an ICE
/// restart or rebuild never gathers relay candidates with expired TURN
/// credentials.
const ICE_REFRESH_LEAD: time::Duration = time::Duration::seconds(60);

/// The retry cadence when the expiry is unreadable or a refresh went
/// unanswered.
const ICE_REFRESH_RETRY: std::time::Duration = std::time::Duration::from_secs(60);

/// How long it is from one timestamp of the server to a later one, so that the
/// local clock does not matter.
pub(crate) fn server_time_between(now: &str, later: &str) -> Option<time::Duration> {
    let parse = |value: &str| {
        time::OffsetDateTime::parse(value, &time::format_description::well_known::Rfc3339).ok()
    };
    Some(parse(later)? - parse(now)?)
}

/// Local clock skew cannot defer refresh past expiry. Short leases refresh
/// halfway through.
pub(crate) fn ice_refresh_delay(server_timestamp: &str, expires_at: &str) -> Duration {
    let Some(lifetime) = server_time_between(server_timestamp, expires_at) else {
        return ICE_REFRESH_RETRY;
    };
    let until = lifetime - ICE_REFRESH_LEAD.min(lifetime / 2);
    Duration::try_from(until)
        .unwrap_or_default()
        .max(Duration::from_secs(1))
}

/// A retry timer for a refresh that got no `ice:configuration` back.
pub(crate) fn ice_refresh_retry() -> std::time::Duration {
    ICE_REFRESH_RETRY
}

/// The `host[:port]` an identity challenge signature is bound to, from the
/// URL this client dialed. Default ports are omitted, matching the server's
/// canonicalization of its public base URL and allowed origins (see
/// [`clarity_protocol::identity_challenge_payload`]).
pub(crate) fn server_host(url: &str) -> String {
    url::Url::parse(url)
        .ok()
        .and_then(|url| {
            url.host_str().map(|host| match url.port() {
                Some(port) => format!("{host}:{port}"),
                None => host.to_owned(),
            })
        })
        .unwrap_or_default()
}

// Cargo enables a single provider. Rustls selects it automatically unless
// the embedding application already installed its own.
#[tokio::test]
async fn native_tls_starts_a_handshake_without_explicit_provider_selection() {
    use tokio::io::AsyncReadExt;
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let server = async {
        let (mut stream, _) = listener.accept().await.unwrap();
        assert_eq!(stream.read_u8().await.unwrap(), 22); // TLS handshake record
    };
    let client = tokio_tungstenite::connect_async(format!("wss://{address}/"));
    tokio::time::timeout(Duration::from_secs(10), async {
        let ((), result) = tokio::join!(server, client);
        assert!(result.is_err()); // The fixture closes before sending a certificate.
    })
    .await
    .unwrap();
}

type Socket = WebSocketStream<MaybeTlsStream<TcpStream>>;

/// Reconnect pacing shared by the signaling and presence loops: the web
/// client's curve ([`reconnect_delay`]), one step further for each failed
/// attempt and back to the start once a handshake completes.
#[derive(Debug, Default)]
pub(crate) struct Backoff {
    attempt: u32,
}

impl Backoff {
    /// When the next attempt may start: one step further up the curve,
    /// measured from `now`.
    pub(crate) fn next(&mut self, now: Instant, jitter: f64) -> Instant {
        let delay = reconnect_delay(self.attempt, jitter);
        self.attempt = self.attempt.saturating_add(1);
        now + delay
    }

    /// A handshake completed: the next outage starts again from the
    /// shortest delay.
    pub(crate) fn reset(&mut self) {
        self.attempt = 0;
    }
}

/// Waits until `until` while still serving commands. Only `serve` ends the wait
/// early, by returning `false`, and so does a closed command channel. Returns
/// whether the wait ran to its deadline.
pub(crate) async fn wait_out<C>(
    until: Instant,
    commands: &mut mpsc::UnboundedReceiver<C>,
    mut serve: impl FnMut(C) -> bool,
) -> bool {
    let deadline = tokio::time::sleep_until(until);
    tokio::pin!(deadline);
    loop {
        tokio::select! {
            () = &mut deadline => return true,
            command = commands.recv() => {
                if !command.is_some_and(&mut serve) {
                    return false;
                }
            }
        }
    }
}

enum Outcome {
    Stopped {
        send_leave: bool,
    },
    ConnectionLost,
    /// The server rejected this connection's `session:resume` (expired grace
    /// window or a pruned peer); reconnect immediately with fresh credentials.
    ResumeRejected,
    /// The server rejected the original credentials. Terminal.
    Rejected,
}

/// Whether a message carries user intent that must survive an outage, as
/// opposed to reactive signaling that is only meaningful in the moment.
fn is_user_intent(message: &ClientMessage) -> bool {
    matches!(
        message,
        ClientMessage::RoomClose { .. }
            | ClientMessage::RoomUpdateSharingState { .. }
            | ClientMessage::RoomUpdateCapacity { .. }
            | ClientMessage::ViewerUpdateDisplayName { .. }
            | ClientMessage::ViewerApprove { .. }
            | ClientMessage::ViewerReject { .. }
            | ClientMessage::ViewerKick { .. }
    )
}

/// Where the signaling link stands. Each transition reports the
/// [`SignalingState`] in the right-hand column as it enters a state:
///
/// ```text
/// Connecting       --socket open-->           Authenticating { resuming }  Authenticating
/// Connecting       --dial failed-->           Backoff { until }            Reconnecting
/// Backoff          --until passed, socket open--> Authenticating { resuming } Authenticating
/// Backoff          --until passed, dial failed--> Backoff { later until }  (not reported again)
/// Authenticating   --auth:succeeded-->        Connected                    Connected
/// Authenticating { resuming: true }  --auth:failed | session_expired--> redial at once
///                                       with the original credentials (resume token dropped)
/// Authenticating { resuming: false } --auth:failed-->  Failed              Failed (terminal)
/// Authenticating | Connected --socket lost or resume for offer--> Backoff { until } Reconnecting
/// any              --disconnect-->            Closed                       Closed (terminal)
/// ```
///
/// Sends never move the link, so none cuts a backoff short. Before a socket
/// is open, user intent is queued and reactive traffic dropped. While
/// authenticating, intent is queued and reactive traffic is held for this
/// socket, since the server reads anything sent mid-authentication as the
/// authentication reply. Once connected, everything is written at once.
/// `auth:succeeded` resets the backoff and replays the queue, intent first,
/// then the held traffic; held traffic dies with its socket.
#[derive(Debug)]
enum Link {
    Connecting,
    Backoff {
        until: Instant,
    },
    Authenticating {
        resuming: bool,
        held: Vec<ClientMessage>,
    },
    Connected,
    Closed,
    Failed,
}

/// What a server message did to an authentication in flight.
#[derive(Debug, PartialEq)]
enum AuthStep {
    /// Nothing: ordinary traffic, or no authentication in flight.
    Unchanged,
    /// Authenticated. `flush` is queued intent, then held traffic, to be
    /// written now in that order.
    Succeeded { flush: Vec<ClientMessage> },
    /// The resume was refused: redial at once with the original credentials.
    ResumeRejected,
    /// The original credentials were refused. Terminal.
    Rejected,
}

/// The signaling link's state machine, free of I/O: [`run`] dials, reads
/// and writes, and feeds what happened back in. See [`Link`].
#[derive(Debug)]
struct Machine {
    link: Link,
    backoff: Backoff,
    resume_token: Option<String>,
    /// User intent awaiting an authenticated connection, oldest first.
    pending: VecDeque<ClientMessage>,
}

impl Machine {
    fn new() -> Self {
        Self {
            link: Link::Connecting,
            backoff: Backoff::default(),
            resume_token: None,
            pending: VecDeque::new(),
        }
    }

    fn state(&self) -> SignalingState {
        match self.link {
            Link::Connecting => SignalingState::Connecting,
            Link::Backoff { .. } => SignalingState::Reconnecting,
            Link::Authenticating { .. } => SignalingState::Authenticating,
            Link::Connected => SignalingState::Connected,
            Link::Closed => SignalingState::Closed,
            Link::Failed => SignalingState::Failed,
        }
    }

    /// The instant the next dial must wait for, while backing off.
    fn backoff_until(&self) -> Option<Instant> {
        match self.link {
            Link::Backoff { until } => Some(until),
            _ => None,
        }
    }

    /// A socket opened: returns the authentication to send on it, a resume
    /// while a token is held. Always a newly entered state.
    fn opened(&mut self, config: &SignalingConfig, offer: ResumeOffer) -> ClientMessage {
        let authentication = match &self.resume_token {
            Some(token) => ClientMessage::SessionResume {
                protocol_version: PROTOCOL_VERSION,
                request_id: new_request_id(),
                room_id: config.room_id.clone(),
                resume_token: token.clone(),
                needs_offer: (offer == ResumeOffer::Request).then_some(true),
            },
            None => config.authentication.clone(),
        };
        self.enter(Link::Authenticating {
            resuming: self.resume_token.is_some(),
            held: Vec::new(),
        });
        authentication
    }

    /// The dial failed or the socket dropped: back off before the next dial.
    /// Returns whether this entered the backoff, and so is news; a failed
    /// redial only pushes the deadline out.
    fn lost(&mut self, now: Instant, jitter: f64) -> bool {
        let entered = !matches!(self.link, Link::Backoff { .. });
        let until = self.backoff.next(now, jitter);
        self.enter(Link::Backoff { until });
        entered
    }

    fn close(&mut self) {
        self.enter(Link::Closed);
    }

    /// Routes one outgoing message. `Some` is to be written now; anything
    /// else was queued, held, or dropped.
    fn send(&mut self, message: ClientMessage) -> Option<ClientMessage> {
        match &mut self.link {
            Link::Connected => Some(message),
            Link::Authenticating { held, .. } if !is_user_intent(&message) => {
                held.push(message);
                None
            }
            Link::Connecting | Link::Backoff { .. } | Link::Authenticating { .. } => {
                if is_user_intent(&message) {
                    self.pending.push_back(message);
                }
                None
            }
            Link::Closed | Link::Failed => None,
        }
    }

    /// Takes back messages that could not be written: intent returns to the
    /// head of the queue in its original order, reactive traffic is dropped.
    fn unsent(&mut self, messages: impl IntoIterator<Item = ClientMessage>) {
        let intent: Vec<ClientMessage> = messages.into_iter().filter(is_user_intent).collect();
        for message in intent.into_iter().rev() {
            self.pending.push_front(message);
        }
    }

    /// Reacts to a server message; only an authentication in flight cares.
    fn on_server(&mut self, message: &ServerMessage) -> AuthStep {
        let Link::Authenticating { resuming, held } = &mut self.link else {
            return AuthStep::Unchanged;
        };
        let resuming = *resuming;
        match message {
            ServerMessage::AuthSucceeded { resume_token, .. } => {
                let held = std::mem::take(held);
                self.resume_token = Some(resume_token.clone());
                self.backoff.reset();
                self.enter(Link::Connected);
                let mut flush: Vec<ClientMessage> = self.pending.drain(..).collect();
                flush.extend(held);
                AuthStep::Succeeded { flush }
            }
            ServerMessage::AuthFailed { .. }
            | ServerMessage::Error {
                code: ErrorCode::SessionExpired,
                ..
            } if resuming => {
                self.resume_token = None;
                AuthStep::ResumeRejected
            }
            ServerMessage::AuthFailed { .. } => {
                self.resume_token = None;
                self.enter(Link::Failed);
                AuthStep::Rejected
            }
            _ => AuthStep::Unchanged,
        }
    }

    fn enter(&mut self, next: Link) {
        let from = self.state();
        self.link = next;
        tracing::debug!(?from, to = ?self.state(), "signaling link");
    }
}

async fn run(
    config: SignalingConfig,
    mut commands: mpsc::UnboundedReceiver<Command>,
    events: mpsc::UnboundedSender<SignalingEvent>,
    offer: watch::Receiver<ResumeOffer>,
) {
    let Ok(request) = build_request(&config) else {
        emit_state(&events, SignalingState::Failed);
        return;
    };
    let mut machine = Machine::new();
    emit_state(&events, machine.state());
    loop {
        if let Some(until) = machine.backoff_until() {
            let waited = wait_out(until, &mut commands, |command| match command {
                Command::Send(message) => {
                    machine.send(*message);
                    true
                }
                Command::Disconnect { .. } => false,
                Command::ResumeForOffer => true, // already redialing
            })
            .await;
            if !waited {
                machine.close();
                emit_state(&events, machine.state());
                return;
            }
        }
        let outcome = match tokio::time::timeout(
            Duration::from_secs(15),
            tokio_tungstenite::connect_async(request.clone()),
        )
        .await
        {
            Ok(Ok((mut socket, _))) => {
                let authentication = machine.opened(&config, *offer.borrow());
                emit_state(&events, machine.state());
                let outcome = if send_message(&mut socket, &authentication).await.is_ok() {
                    drive(&mut socket, &mut commands, &events, &config, &mut machine).await
                } else {
                    Outcome::ConnectionLost
                };
                match outcome {
                    Outcome::Stopped { send_leave } => {
                        if send_leave {
                            let leave = ClientMessage::PeerLeave {
                                protocol_version: PROTOCOL_VERSION,
                                request_id: new_request_id(),
                            };
                            let _ = send_message(&mut socket, &leave).await;
                        }
                        let _ = tokio::time::timeout(PROBE_TIMEOUT, socket.close(None)).await;
                    }
                    Outcome::Rejected => {
                        let _ = tokio::time::timeout(PROBE_TIMEOUT, socket.close(None)).await;
                    }
                    Outcome::ConnectionLost | Outcome::ResumeRejected => {}
                }
                outcome
            }
            _ => Outcome::ConnectionLost,
        };
        match outcome {
            Outcome::Stopped { .. } => {
                machine.close();
                emit_state(&events, machine.state());
                return;
            }
            // `drive` reported Failed ahead of the auth:failed itself.
            Outcome::Rejected => return,
            Outcome::ResumeRejected => {
                tracing::info!("the resumable session expired; authenticating from scratch");
            }
            Outcome::ConnectionLost => {
                if machine.lost(Instant::now(), rand::random::<f64>()) {
                    emit_state(&events, machine.state());
                }
            }
        }
    }
}

async fn drive(
    socket: &mut Socket,
    commands: &mut mpsc::UnboundedReceiver<Command>,
    events: &mpsc::UnboundedSender<SignalingEvent>,
    config: &SignalingConfig,
    machine: &mut Machine,
) -> Outcome {
    let mut watch = LinkWatch::Authenticating;
    let mut check = tokio::time::interval(Duration::from_secs(1));
    check.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    loop {
        tokio::select! {
            _ = check.tick() => {
                if let Some(probe) = watch.check(Sample::now(), new_request_id)
                    && send_message(socket, &probe).await.is_err() {
                    return Outcome::ConnectionLost;
                }
                if matches!(watch, LinkWatch::Lost) {
                    return Outcome::ConnectionLost;
                }
            }
            command = commands.recv() => match command {
                None => return Outcome::Stopped { send_leave: false },
                Some(Command::Disconnect { send_leave }) => return Outcome::Stopped { send_leave },
                Some(Command::ResumeForOffer) => return Outcome::ConnectionLost,
                Some(Command::Send(message)) => {
                    if let Some(message) = machine.send(*message)
                        && send_message(socket, &message).await.is_err()
                    {
                        machine.unsent([message]);
                        return Outcome::ConnectionLost;
                    }
                }
            },
            frame = socket.next() => {
                let Some(Ok(frame)) = frame else {
                    return Outcome::ConnectionLost;
                };
                let Message::Text(text) = frame else {
                    continue;
                };
                let Ok(message) = serde_json::from_str::<ServerMessage>(text.as_str()) else {
                    tracing::warn!("received a message that does not match the protocol");
                    return Outcome::ConnectionLost;
                };
                watch.received(&message, Sample::now());
                if matches!(watch, LinkWatch::Lost) {
                    return Outcome::ConnectionLost;
                }
                match &message {
                    ServerMessage::HeartbeatPing { nonce, .. } => {
                        let pong = ClientMessage::HeartbeatPong {
                            protocol_version: PROTOCOL_VERSION,
                            nonce: nonce.clone(),
                        };
                        if send_message(socket, &pong).await.is_err() {
                            return Outcome::ConnectionLost;
                        }
                        continue;
                    }
                    ServerMessage::AuthIdentityChallenge { nonce, .. } => {
                        // Answered internally, like heartbeats; the whole
                        // exchange must finish within the server's auth
                        // timeout, so signing happens right here.
                        let Some(identity) = &config.identity else {
                            tracing::warn!(
                                "the room requires a proven identity but none was configured"
                            );
                            continue;
                        };
                        let payload = clarity_protocol::identity_challenge_payload(
                            clarity_protocol::IDENTITY_CONTEXT_ROOM_AUTH,
                            &server_host(&config.url),
                            nonce,
                        );
                        let reply = ClientMessage::AuthIdentity {
                            protocol_version: PROTOCOL_VERSION,
                            request_id: new_request_id(),
                            public_key: BASE64.encode(&identity.public_key),
                            signature: BASE64.encode((identity.sign)(payload.as_bytes())),
                        };
                        if send_message(socket, &reply).await.is_err() {
                            return Outcome::ConnectionLost;
                        }
                        continue;
                    }
                    _ => {}
                }
                match machine.on_server(&message) {
                    AuthStep::Unchanged => {}
                    AuthStep::Succeeded { flush } => {
                        emit_state(events, machine.state());
                        let mut sent = 0;
                        for queued in &flush {
                            if send_message(socket, queued).await.is_err() {
                                break;
                            }
                            sent += 1;
                        }
                        if sent < flush.len() {
                            machine.unsent(flush.into_iter().skip(sent));
                            return Outcome::ConnectionLost;
                        }
                    }
                    AuthStep::ResumeRejected => return Outcome::ResumeRejected,
                    AuthStep::Rejected => {
                        emit_state(events, machine.state());
                        let _ = events.send(SignalingEvent::Message(Box::new(message)));
                        return Outcome::Rejected;
                    }
                }
                let _ = events.send(SignalingEvent::Message(Box::new(message)));
            }
        }
    }
}

async fn send_message(
    socket: &mut Socket,
    message: &ClientMessage,
) -> Result<(), tokio_tungstenite::tungstenite::Error> {
    let json = serde_json::to_string(message).expect("client messages always serialize");
    tokio::time::timeout(PROBE_TIMEOUT, socket.send(Message::text(json)))
        .await
        .map_err(|_| std::io::Error::from(std::io::ErrorKind::TimedOut))?
}

fn build_request(config: &SignalingConfig) -> Result<Request, ()> {
    let mut request = config.url.as_str().into_client_request().map_err(|_| ())?;
    let origin = HeaderValue::from_str(&config.origin).map_err(|_| ())?;
    request.headers_mut().insert(ORIGIN, origin);
    Ok(request)
}

fn emit_state(events: &mpsc::UnboundedSender<SignalingEvent>, state: SignalingState) {
    let _ = events.send(SignalingEvent::State(state));
}

/// Same backoff curve as the web client: 500ms doubling to a 10s cap, scaled
/// by ±25% jitter.
pub(crate) fn reconnect_delay(attempt: u32, jitter: f64) -> Duration {
    let base = (500_u64 * 2_u64.pow(attempt.min(5))).min(10_000);
    let jitter = jitter.clamp(0.0, 1.0);
    Duration::from_millis((base as f64 * (0.75 + jitter * 0.5)).round() as u64)
}

#[cfg(test)]
mod tests {
    use super::*;
    use clarity_protocol::{
        IceConfiguration, PeerRole, RoomAccessPolicy, RoomLifecycle, RoomSnapshot, SharingState,
    };

    #[test]
    fn refresh_is_relative_to_server_time_even_for_short_leases() {
        let server = "2000-01-01T00:00:00Z";
        assert_eq!(
            ice_refresh_delay(server, "2000-01-01T01:00:00Z"),
            Duration::from_secs(3540)
        );
        assert_eq!(
            ice_refresh_delay(server, "2000-01-01T00:00:30Z"),
            Duration::from_secs(15)
        );
        assert_eq!(ice_refresh_delay(server, server), Duration::from_secs(1));
        assert_eq!(ice_refresh_delay("invalid", server), ICE_REFRESH_RETRY);
    }

    #[test]
    fn reconnect_delay_matches_the_web_backoff_curve() {
        assert_eq!(reconnect_delay(0, 0.0), Duration::from_millis(375));
        assert_eq!(reconnect_delay(0, 1.0), Duration::from_millis(625));
        assert_eq!(reconnect_delay(3, 0.5), Duration::from_millis(4000));
        assert_eq!(reconnect_delay(5, 0.5), Duration::from_millis(10_000));
        assert_eq!(reconnect_delay(50, 0.5), Duration::from_millis(10_000));
        assert_eq!(reconnect_delay(50, 9.0), Duration::from_millis(12_500));
    }

    #[test]
    fn user_intent_messages_are_queued_reactive_signaling_is_not() {
        let intent = ClientMessage::ViewerApprove {
            protocol_version: PROTOCOL_VERSION,
            request_id: new_request_id(),
            peer_id: "peer".into(),
        };
        assert!(is_user_intent(&intent));
        let reactive = ClientMessage::SignalIceRestart {
            protocol_version: PROTOCOL_VERSION,
            request_id: new_request_id(),
            destination_peer_id: "peer".into(),
        };
        assert!(!is_user_intent(&reactive));
    }

    fn config() -> SignalingConfig {
        SignalingConfig {
            url: "ws://127.0.0.1:1/api/v1/ws".into(),
            origin: "http://127.0.0.1:1".into(),
            room_id: "room-1".into(),
            authentication: ClientMessage::AuthViewer {
                protocol_version: PROTOCOL_VERSION,
                request_id: "auth-1".into(),
                room_id: "room-1".into(),
                viewer_secret: "secret".into(),
                display_name: None,
            },
            identity: None,
        }
    }

    fn intent(peer: &str) -> ClientMessage {
        ClientMessage::ViewerApprove {
            protocol_version: PROTOCOL_VERSION,
            request_id: new_request_id(),
            peer_id: peer.into(),
        }
    }

    fn reactive(peer: &str) -> ClientMessage {
        ClientMessage::SignalIceRestart {
            protocol_version: PROTOCOL_VERSION,
            request_id: new_request_id(),
            destination_peer_id: peer.into(),
        }
    }

    fn auth_succeeded(resume_token: &str) -> ServerMessage {
        ServerMessage::AuthSucceeded {
            protocol_version: PROTOCOL_VERSION,
            request_id: "auth-1".into(),
            server_timestamp: "2026-01-01T00:00:00Z".into(),
            room_id: "room-1".into(),
            peer_id: "peer-1".into(),
            role: PeerRole::Viewer,
            resume_token: resume_token.into(),
            resume_expires_at: "2026-01-01T01:00:00Z".into(),
            snapshot: RoomSnapshot {
                room_id: "room-1".into(),
                lifecycle: RoomLifecycle::Open,
                sharing_state: SharingState::Idle,
                access_policy: RoomAccessPolicy::Public,
                maximum_viewers: 10,
                expires_at: "2026-01-01T01:00:00Z".into(),
                expires_in_seconds: 3_600,
                presenter_connected: true,
                pending_viewers: vec![],
                approved_viewers: vec![],
            },
            ice_configuration: IceConfiguration {
                expires_at: "2026-01-01T01:00:00Z".into(),
                ice_servers: vec![],
            },
        }
    }

    fn auth_failed() -> ServerMessage {
        ServerMessage::AuthFailed {
            protocol_version: PROTOCOL_VERSION,
            request_id: "auth-1".into(),
            server_timestamp: "2026-01-01T00:00:00Z".into(),
            code: ErrorCode::AuthenticationFailed,
            message: "rejected".into(),
        }
    }

    fn peer_of(message: &ClientMessage) -> &str {
        match message {
            ClientMessage::ViewerApprove { peer_id, .. } => peer_id,
            ClientMessage::SignalIceRestart {
                destination_peer_id,
                ..
            } => destination_peer_id,
            other => panic!("unexpected message {other:?}"),
        }
    }

    /// A machine that authenticated once and then lost its socket.
    fn backing_off() -> Machine {
        let mut machine = Machine::new();
        machine.opened(&config(), ResumeOffer::Skip);
        machine.on_server(&auth_succeeded("resume-1"));
        assert!(machine.lost(Instant::now(), 0.5));
        machine
    }

    #[test]
    fn viewer_resume_requests_an_offer_only_without_playback() {
        for (offer, expected) in [
            (ResumeOffer::Request, Some(true)),
            (ResumeOffer::Skip, None),
        ] {
            let mut machine = backing_off();
            let ClientMessage::SessionResume { needs_offer, .. } = machine.opened(&config(), offer)
            else {
                panic!("expected resume");
            };
            assert_eq!(needs_offer, expected);
        }
    }

    #[tokio::test]
    async fn silent_socket_probes_then_resumes_without_waiting_for_tcp_close() {
        tokio::time::timeout(Duration::from_secs(60), async {
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            let mut config = config();
            config.url = format!("ws://{}/api/v1/ws", listener.local_addr().unwrap());
            let (client, mut events) = SignalingClient::connect(config);
            let accept = || async {
                tokio_tungstenite::accept_async(listener.accept().await.unwrap().0).await.unwrap()
            };
            let mut first = accept().await;
            first.next().await.unwrap().unwrap();
            first.send(Message::text(serde_json::to_string(&auth_succeeded("resume-1")).unwrap())).await.unwrap();
            while !matches!(events.recv().await.unwrap(), SignalingEvent::State(SignalingState::Connected)) {}
            tokio::time::pause();
            tokio::time::advance(PROBE_AFTER + Duration::from_secs(1)).await;
            tokio::time::resume();
            let frame = first.next().await.unwrap().unwrap();
            assert!(matches!(serde_json::from_str::<ClientMessage>(frame.to_text().unwrap()).unwrap(), ClientMessage::IceRefresh { .. }));
            tokio::time::pause();
            tokio::time::advance(PROBE_TIMEOUT + Duration::from_secs(1)).await;
            tokio::time::resume();
            let mut second = accept().await;
            let frame = second.next().await.unwrap().unwrap();
            assert!(matches!(serde_json::from_str::<ClientMessage>(frame.to_text().unwrap()).unwrap(), ClientMessage::SessionResume { resume_token, .. } if resume_token == "resume-1"));
            second.send(Message::text(serde_json::to_string(&auth_succeeded("resume-2")).unwrap())).await.unwrap();
            while !matches!(events.recv().await.unwrap(), SignalingEvent::State(SignalingState::Connected)) {}
            client.disconnect(false);
        }).await.expect("expected bounded recovery");
    }

    #[tokio::test(start_paused = true)]
    async fn only_the_matching_probe_reply_rearms_the_watch() {
        let mut watch = LinkWatch::Authenticating;
        let check = |watch: &mut LinkWatch| watch.check(Sample::now(), || "probe".into());
        let reply = |id: &str| ServerMessage::IceConfiguration {
            request_id: id.into(),
            server_timestamp: String::new(),
            protocol_version: PROTOCOL_VERSION,
            configuration: IceConfiguration {
                expires_at: String::new(),
                ice_servers: vec![],
            },
        };
        assert!(check(&mut watch).is_none());
        watch.received(&auth_succeeded("resume"), Sample::now());
        tokio::time::advance(PROBE_AFTER / 2).await;
        watch.received(&reply("normal"), Sample::now());
        tokio::time::advance(PROBE_AFTER / 2).await;
        assert!(check(&mut watch).is_none());
        tokio::time::advance(PROBE_AFTER / 2).await;
        assert!(check(&mut watch).is_some());
        watch.received(&reply("probe"), Sample::now());
        assert!(matches!(watch, LinkWatch::Listening(_)));
        tokio::time::advance(PROBE_AFTER).await;
        assert!(check(&mut watch).is_some());
        watch.received(&reply("stale"), Sample::now());
        assert!(matches!(watch, LinkWatch::Probing { .. }));
        tokio::time::advance(PROBE_TIMEOUT).await;
        watch.received(&reply("probe"), Sample::now());
        assert!(matches!(watch, LinkWatch::Lost));
        assert!(check(&mut watch).is_none());
    }

    #[tokio::test]
    async fn exhausted_relay_transport_redials_with_admission_and_requests_an_offer() {
        tokio::time::timeout(Duration::from_secs(8), async {
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            let mut config = config();
            config.url = format!("ws://{}/api/v1/ws", listener.local_addr().unwrap());
            let (client, mut events) = SignalingClient::connect(config);
            let accept = || async {
                tokio_tungstenite::accept_async(listener.accept().await.unwrap().0)
                    .await
                    .unwrap()
            };
            let mut first = accept().await;
            first.next().await.unwrap().unwrap();
            first
                .send(Message::text(
                    serde_json::to_string(&auth_succeeded("resume-1")).unwrap(),
                ))
                .await
                .unwrap();
            while !matches!(
                events.recv().await.unwrap(),
                SignalingEvent::State(SignalingState::Connected)
            ) {}
            client.resume_for_offer();
            let mut second = accept().await;
            let frame = second.next().await.unwrap().unwrap();
            let resumed = serde_json::from_str::<ClientMessage>(frame.to_text().unwrap()).unwrap();
            assert!(matches!(resumed, ClientMessage::SessionResume {
                resume_token,
                needs_offer: Some(true),
                ..
            } if resume_token == "resume-1"));
            client.disconnect(false);
        })
        .await
        .expect("expected the resume handshake");
    }

    #[test]
    fn the_backoff_climbs_the_curve_and_resets_after_a_handshake() {
        let now = Instant::now();
        let mut backoff = Backoff::default();
        assert_eq!(backoff.next(now, 0.5) - now, Duration::from_millis(500));
        assert_eq!(backoff.next(now, 0.5) - now, Duration::from_millis(1_000));
        assert_eq!(backoff.next(now, 0.5) - now, Duration::from_millis(2_000));
        backoff.reset();
        assert_eq!(backoff.next(now, 0.5) - now, Duration::from_millis(500));
    }

    #[test]
    fn sends_during_backoff_are_queued_or_dropped_and_never_move_the_link() {
        let mut machine = backing_off();
        let until = machine.backoff_until().expect("backing off");
        assert_eq!(machine.send(intent("viewer-1")), None);
        assert_eq!(machine.send(reactive("viewer-1")), None);
        assert_eq!(machine.send(intent("viewer-2")), None);
        assert_eq!(
            machine.backoff_until(),
            Some(until),
            "the deadline is untouched"
        );
        assert_eq!(machine.state(), SignalingState::Reconnecting);
        let queued: Vec<&str> = machine.pending.iter().map(peer_of).collect();
        assert_eq!(queued, ["viewer-1", "viewer-2"], "only intent is kept");
    }

    #[test]
    fn a_failed_redial_stays_in_backoff_and_is_not_reported_again() {
        let mut machine = Machine::new();
        assert_eq!(machine.state(), SignalingState::Connecting);
        let first = Instant::now();
        assert!(machine.lost(first, 0.5), "the first failure is news");
        let until = machine.backoff_until().expect("backing off");
        assert!(!machine.lost(until, 0.5), "a failed redial is not");
        assert!(machine.backoff_until().expect("still backing off") > until);
        assert_eq!(machine.state(), SignalingState::Reconnecting);
    }

    #[test]
    fn a_lost_server_is_back_only_once_it_lets_this_session_in() {
        let mut machine = Machine::new();
        assert_eq!(machine.state().server_lost(), None, "nobody knows yet");
        let now = Instant::now();
        machine.lost(now, 0.5);
        assert_eq!(machine.state().server_lost(), Some(true));
        // A proxy can take the socket while the server behind it is away.
        machine.opened(&config(), ResumeOffer::Skip);
        assert_eq!(machine.state().server_lost(), None, "still lost");
        machine.lost(now, 0.5);
        machine.opened(&config(), ResumeOffer::Skip);
        machine.on_server(&auth_succeeded("resume-1"));
        assert_eq!(machine.state().server_lost(), Some(false));
    }

    #[test]
    fn authentication_replays_queued_intent_before_held_traffic_and_resets_the_backoff() {
        let mut machine = backing_off();
        machine.lost(Instant::now(), 0.5);
        machine.send(intent("queued"));
        let resume = machine.opened(&config(), ResumeOffer::Skip);
        assert!(matches!(
            resume,
            ClientMessage::SessionResume { ref resume_token, .. } if resume_token == "resume-1"
        ));
        assert_eq!(machine.send(reactive("held")), None);
        assert_eq!(machine.send(intent("late")), None);

        let AuthStep::Succeeded { flush } = machine.on_server(&auth_succeeded("resume-2")) else {
            panic!("authentication succeeds");
        };
        let order: Vec<&str> = flush.iter().map(peer_of).collect();
        assert_eq!(order, ["queued", "late", "held"]);
        assert_eq!(machine.state(), SignalingState::Connected);
        assert!(
            machine.send(reactive("now")).is_some(),
            "connected sends go out"
        );

        let now = Instant::now();
        machine.lost(now, 0.5);
        assert_eq!(
            machine.backoff_until().expect("backing off") - now,
            Duration::from_millis(500),
            "the backoff restarted from the bottom of the curve"
        );
    }

    #[test]
    fn a_rejected_resume_falls_back_but_a_rejected_fresh_authentication_is_final() {
        let mut machine = backing_off();
        machine.opened(&config(), ResumeOffer::Skip);
        assert_eq!(machine.on_server(&auth_failed()), AuthStep::ResumeRejected);
        assert_eq!(machine.state(), SignalingState::Authenticating);
        assert!(
            matches!(
                machine.opened(&config(), ResumeOffer::Skip),
                ClientMessage::AuthViewer { .. }
            ),
            "the redial carries the original credentials"
        );

        assert_eq!(machine.on_server(&auth_failed()), AuthStep::Rejected);
        assert_eq!(machine.state(), SignalingState::Failed);
        assert_eq!(machine.send(intent("viewer-1")), None);
        assert!(
            machine.pending.is_empty(),
            "nothing is queued after failing"
        );
    }

    #[test]
    fn an_expired_session_error_rejects_only_a_resume() {
        let expired = ServerMessage::Error {
            protocol_version: PROTOCOL_VERSION,
            request_id: None,
            server_timestamp: "2026-01-01T00:00:00Z".into(),
            code: ErrorCode::SessionExpired,
            message: "expired".into(),
        };
        let mut machine = backing_off();
        machine.opened(&config(), ResumeOffer::Skip);
        assert_eq!(machine.on_server(&expired), AuthStep::ResumeRejected);

        let mut fresh = Machine::new();
        fresh.opened(&config(), ResumeOffer::Skip);
        assert_eq!(fresh.on_server(&expired), AuthStep::Unchanged);
    }

    #[test]
    fn unsent_intent_returns_to_the_head_of_the_queue_in_order() {
        let mut machine = backing_off();
        machine.send(intent("later"));
        machine.unsent([intent("first"), reactive("dropped"), intent("second")]);
        let queued: Vec<&str> = machine.pending.iter().map(peer_of).collect();
        assert_eq!(queued, ["first", "second", "later"]);
    }
}
