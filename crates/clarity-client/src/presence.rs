//! Client half of the presence channel.
//!
//! [`PresenceSession`] owns a resilient connection to `/api/v1/presence`: it
//! signs the server's challenge to prove its identity, keeps its contact
//! subscription and hosting announcement applied across reconnects, and streams
//! friends' presence back as [`PresenceEvent`]s. Signing is injected so this
//! crate needs no knowledge of how identities are stored.

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64;
use clarity_protocol::{
    ErrorCode, FriendPresence, HostedRoom, PROTOCOL_VERSION, PresenceClientMessage,
    PresenceServerMessage, SharedName, profile,
};
use futures_util::{SinkExt, StreamExt};
use tokio::net::TcpStream;
use tokio::sync::mpsc;
use tokio::time::Instant;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::handshake::client::Request;
use tokio_tungstenite::tungstenite::http::HeaderValue;
use tokio_tungstenite::tungstenite::http::header::ORIGIN;
use tokio_tungstenite::{MaybeTlsStream, WebSocketStream};
use tracing::instrument::WithSubscriber;

use secrecy::{ExposeSecret, SecretString};

use crate::signaling::{Backoff, server_host, wait_out};
use clarity_protocol::{
    GroupCommand, GroupError, GroupReply, GroupRequest, GroupResponse, GroupResult,
};

pub use crate::signaling::Signer;

/// Value for GROUPS_CREATOR_KEY when this device operates the server.
pub fn group_creator_key(public_key: [u8; 32]) -> String {
    BASE64.encode(public_key)
}

/// Decode a copied group public key, rejecting a truncated friend code.
pub fn group_public_key(value: &str) -> Option<[u8; 32]> {
    BASE64.decode(value.trim()).ok()?.try_into().ok()
}

/// Issue exactly one private-group command on a fresh, dedicated socket.
/// Never replay after timeout. The server may already have committed it.
pub async fn group_command(
    config: PresenceConfig,
    command: GroupCommand,
) -> Result<GroupReply, GroupError> {
    group_command_as(config, None, command).await
}

/// Select a primary membership without changing the key that signs the handshake.
pub async fn group_command_as(
    config: PresenceConfig,
    primary: Option<[u8; 32]>,
    command: GroupCommand,
) -> Result<GroupReply, GroupError> {
    tokio::time::timeout(
        std::time::Duration::from_secs(15),
        group_exchange(config, primary, command)
            .with_subscriber(tracing::subscriber::NoSubscriber::default()),
    )
    .await
    .ok()
    .flatten()
    .unwrap_or(Err(GroupError::Unavailable))
}

async fn group_exchange(
    mut config: PresenceConfig,
    primary: Option<[u8; 32]>,
    command: GroupCommand,
) -> Option<Result<GroupReply, GroupError>> {
    config.url.push_str("?archives=1");
    let mut socket = authenticate_groups(config).await.ok()?;
    Some(
        group_reply(&mut socket, primary, 1, command, None)
            .await
            .map(|answer| answer.result)
            .unwrap_or_else(Err),
    )
}

mod files;
pub use files::{FILE_CAPTION, FileClient, MAX_FILE_BYTES, MAX_MEDIA_BYTES, MediaFile, Moved};
mod links;
pub use links::{Previewed, Redeemed, preview_invitation, redeem_device_link};

/// Why there is no signed-in group socket.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum NoSocket {
    /// The server has no such address. It only gets one when its owner turns
    /// groups on, so this is an answer and not a failure.
    NotEnabled,
    Unavailable,
}

impl From<tokio_tungstenite::tungstenite::Error> for NoSocket {
    fn from(error: tokio_tungstenite::tungstenite::Error) -> Self {
        use tokio_tungstenite::tungstenite::{Error, http::StatusCode};
        match error {
            Error::Http(answer) if answer.status() == StatusCode::NOT_FOUND => Self::NotEnabled,
            _ => Self::Unavailable,
        }
    }
}

async fn authenticate_groups(config: PresenceConfig) -> Result<Socket, NoSocket> {
    authenticate_with_limits(config, None, false).await
}

async fn authenticate_with_limits(
    config: PresenceConfig,
    limits: Option<tokio_tungstenite::tungstenite::protocol::WebSocketConfig>,
    alerts: bool,
) -> Result<Socket, NoSocket> {
    const FAILED: NoSocket = NoSocket::Unavailable;
    let mut request = build_request(&config).map_err(|_| FAILED)?;
    if alerts {
        // Older hosts ignore the header and retain ordinary roster updates.
        request
            .headers_mut()
            .insert("x-clarity-alerts", HeaderValue::from_static("1"));
    }
    let (mut socket, _) =
        tokio_tungstenite::connect_async_with_config(request, limits, false).await?;
    let Some(PresenceServerMessage::Challenge {
        nonce,
        protocol_version: PROTOCOL_VERSION,
        ..
    }) = recv(&mut socket).await
    else {
        return Err(FAILED);
    };
    let payload = clarity_protocol::identity_challenge_payload(
        clarity_protocol::IDENTITY_CONTEXT_GROUPS,
        &server_host(&config.url),
        &nonce,
    );
    send(
        &mut socket,
        &PresenceClientMessage::Hello {
            protocol_version: PROTOCOL_VERSION,
            public_key: BASE64.encode(&config.public_key),
            signature: BASE64.encode((config.sign)(payload.as_bytes())),
        },
    )
    .await?;
    match recv(&mut socket).await {
        Some(PresenceServerMessage::Ready {
            code,
            protocol_version: PROTOCOL_VERSION,
            ..
        }) if code == clarity_protocol::code::encode(&config.public_key) => Ok(socket),
        _ => Err(FAILED),
    }
}

fn group_close(message: Message) -> GroupError {
    match message {
        Message::Close(Some(frame)) if matches!(u16::from(frame.code), 4003 | 1008) => {
            GroupError::Forbidden
        }
        _ => GroupError::Unavailable,
    }
}

/// The answer to one command, and what the server says beside it.
struct Answer {
    result: Result<GroupReply, GroupError>,
    can_create: Option<bool>,
    /// The server knows links into groups and codes for devices.
    links: bool,
}

// An outer error ends the socket. An ordinary command denial does not.
async fn group_reply(
    socket: &mut Socket,
    primary: Option<[u8; 32]>,
    request_id: u32,
    command: GroupCommand,
    push: Option<&(dyn Fn(Vec<clarity_protocol::GroupSnapshot>) + Sync)>,
) -> Result<Answer, GroupError> {
    let lost = GroupError::Unavailable;
    let request = GroupRequest {
        request_id,
        acting_for: primary.map(group_creator_key),
        command,
    };
    socket
        .send(Message::text(
            serde_json::to_string(&request).map_err(|_| lost)?,
        ))
        .await
        .map_err(|_| lost)?;
    loop {
        match socket.next().await.ok_or(lost)?.map_err(|_| lost)? {
            Message::Ping(_) | Message::Pong(_) => continue,
            Message::Text(text) => {
                let response: GroupResponse = serde_json::from_str(&text).map_err(|_| lost)?;
                if response.request_id == 0
                    && let Some(push) = push
                {
                    let GroupResult::Ok {
                        reply: GroupReply::Snapshot { groups },
                    } = response.result
                    else {
                        return Err(lost);
                    };
                    push(groups);
                    continue;
                }
                if response.request_id != request.request_id {
                    return Err(lost);
                }
                return Ok(Answer {
                    result: match response.result {
                        GroupResult::Ok { reply } => Ok(reply),
                        GroupResult::Error { error } => Err(error),
                    },
                    can_create: response.can_create_group,
                    links: response.links == Some(true),
                });
            }
            other => return Err(group_close(other)),
        }
    }
}

mod liveness;
use liveness::Pulse;
mod group_session;
pub use group_session::{GroupSession, SessionEnd};

/// Presence connection health. Each state is reported once, on entry:
///
/// ```text
/// Connecting   --handshake done-->                 Connected     (the backoff resets)
/// Connecting | Connected --dial failed / socket lost--> Reconnecting
/// Reconnecting --backoff over | hurry, handshake done-->   Connected
/// Reconnecting --backoff over | hurry, redial failed-->    Reconnecting  (not reported again)
/// Connecting | Reconnecting --identity or protocol version refused--> Failed (terminal)
/// (unusable URL or origin)                         Failed        (terminal)
/// any          --stop-->                           Closed        (terminal)
/// ```
///
/// Subscriptions and announcements made while reconnecting update what the
/// next connection applies; they never cut the backoff short. Only
/// [`PresenceSession::hurry`] does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PresenceState {
    Connecting,
    Connected,
    Reconnecting,
    Closed,
    Failed,
}

#[derive(Debug, Clone)]
pub enum PresenceEvent {
    State(PresenceState),
    /// The friend code the server derived from this identity's key.
    Ready {
        code: String,
    },
    /// The full set of currently-visible friends, on (re)subscribe.
    Snapshot(Vec<FriendPresence>),
    /// One friend's presence changed.
    Update(FriendPresence),
    /// The full set of codes that added this identity and are waiting for it
    /// to add them back — its incoming friend requests. Replaces any previous
    /// set. `names` has the names they chose, for those who have one.
    Requests {
        codes: Vec<String>,
        names: Vec<SharedName>,
    },
}

#[derive(Clone)]
pub struct PresenceConfig {
    /// WebSocket URL of the presence endpoint, e.g. `ws://host/api/v1/presence`.
    pub url: String,
    pub origin: String,
    /// The 32-byte Ed25519 public key.
    pub public_key: Vec<u8>,
    pub sign: Signer,
}

/// A hosting announcement: the room to show friends plus the presenter secret
/// that proves this session hosts it. The secret goes only to the server,
/// which drops unproven announcements; it is never forwarded to friends.
#[derive(Clone)]
pub struct HostingAnnouncement {
    pub room: HostedRoom,
    pub presenter_secret: SecretString,
}

enum Command {
    Subscribe { codes: Vec<String>, name: String },
    Announce(Option<HostingAnnouncement>),
    Hurry,
    Stop,
}

/// Handle to a running presence connection. Dropping it does not stop the
/// session; call [`stop`](Self::stop).
pub struct PresenceSession {
    commands: mpsc::UnboundedSender<Command>,
    worker: tokio::task::AbortHandle,
}

impl PresenceSession {
    pub fn connect(config: PresenceConfig) -> (Self, mpsc::UnboundedReceiver<PresenceEvent>) {
        let (events, event_receiver) = mpsc::unbounded_channel();
        let (commands, command_receiver) = mpsc::unbounded_channel();
        let worker = tokio::spawn(run(config, command_receiver, events)).abort_handle();
        (Self { commands, worker }, event_receiver)
    }

    /// Replaces the watched set of friend codes (typically the contact list)
    /// and what friends call this person. The part of `name` that can be
    /// shared is sent, see [`profile::shareable`].
    pub fn subscribe(&self, codes: Vec<String>, name: &str) {
        let name = profile::shareable(name);
        let _ = self.commands.send(Command::Subscribe { codes, name });
    }

    /// Announces the room being hosted now, or `None` when not sharing.
    pub fn announce(&self, hosting: Option<HostingAnnouncement>) {
        let _ = self.commands.send(Command::Announce(hosting));
    }

    /// Tries a lost connection again now: somebody asked for it, or the server
    /// can be reached again. Changes nothing while it is connected.
    pub fn hurry(&self) {
        let _ = self.commands.send(Command::Hurry);
    }

    pub fn stop(&self) {
        let _ = self.commands.send(Command::Stop);
    }

    /// Permanently retire a superseded signer, including a pending dial or
    /// handshake that cannot yet receive a graceful stop command. The event
    /// stream ends without a final status. Discard its queued events.
    pub fn retire(&self) {
        self.worker.abort();
    }
}

type Socket = WebSocketStream<MaybeTlsStream<TcpStream>>;

enum Outcome {
    Stopped,
    ConnectionLost,
    /// The server refused this identity or protocol version; reconnecting
    /// would only meet the same answer.
    Rejected(String),
}

/// State carried across reconnects so a fresh connection re-establishes the
/// same subscription, name and hosting announcement. There is no name until
/// the first subscription brings one.
struct Applied {
    codes: Vec<String>,
    name: Option<String>,
    hosting: Option<HostingAnnouncement>,
}

/// Reports each [`PresenceState`] once, on entry: re-entering the state last
/// reported (a failed redial while already reconnecting) says nothing new.
struct Reporter<'a> {
    events: &'a mpsc::UnboundedSender<PresenceEvent>,
    last: PresenceState,
}

impl<'a> Reporter<'a> {
    fn start(events: &'a mpsc::UnboundedSender<PresenceEvent>) -> Self {
        emit(events, PresenceState::Connecting);
        Self {
            events,
            last: PresenceState::Connecting,
        }
    }

    fn enter(&mut self, state: PresenceState) {
        if self.last != state {
            tracing::debug!(from = ?self.last, to = ?state, "presence state");
            self.last = state;
            emit(self.events, state);
        }
    }
}

async fn run(
    config: PresenceConfig,
    mut commands: mpsc::UnboundedReceiver<Command>,
    events: mpsc::UnboundedSender<PresenceEvent>,
) {
    let Ok(request) = build_request(&config) else {
        emit(&events, PresenceState::Failed);
        return;
    };
    let public_key = BASE64.encode(&config.public_key);
    let mut applied = Applied {
        codes: Vec::new(),
        name: None,
        hosting: None,
    };
    let mut backoff = Backoff::default();
    let mut report = Reporter::start(&events);
    loop {
        if let Ok((mut socket, _)) = tokio_tungstenite::connect_async(request.clone()).await {
            match session(
                &mut socket,
                &config,
                &public_key,
                &mut applied,
                &mut commands,
                &mut backoff,
                &mut report,
            )
            .await
            {
                Outcome::Stopped => {
                    let _ = socket.close(None).await;
                    report.enter(PresenceState::Closed);
                    return;
                }
                Outcome::Rejected(message) => {
                    tracing::warn!(%message, "the presence server refused this client; not reconnecting");
                    let _ = socket.close(None).await;
                    report.enter(PresenceState::Failed);
                    return;
                }
                Outcome::ConnectionLost => {}
            }
        }
        report.enter(PresenceState::Reconnecting);
        let until = backoff.next(Instant::now(), rand::random::<f64>());
        let mut hurry = false;
        let waited = wait_out(until, &mut commands, |command| match command {
            Command::Stop => false,
            Command::Hurry => {
                hurry = true;
                false
            }
            // Keep the intended state current while offline; it is applied
            // on the next successful connection.
            Command::Subscribe { codes, name } => {
                (applied.codes, applied.name) = (codes, Some(name));
                true
            }
            Command::Announce(hosting) => {
                applied.hosting = hosting;
                true
            }
        })
        .await;
        if !waited && !hurry {
            report.enter(PresenceState::Closed);
            return;
        }
    }
}

/// Whether a handshake error refuses this client outright: a signature the
/// server cannot verify, or a protocol version it does not speak.
fn refuses_client(code: &ErrorCode) -> bool {
    matches!(
        code,
        ErrorCode::AuthenticationFailed | ErrorCode::UnsupportedProtocolVersion
    )
}

/// One connection's lifetime: handshake, re-apply intent, then pump.
async fn session(
    socket: &mut Socket,
    config: &PresenceConfig,
    public_key: &str,
    applied: &mut Applied,
    commands: &mut mpsc::UnboundedReceiver<Command>,
    backoff: &mut Backoff,
    report: &mut Reporter<'_>,
) -> Outcome {
    let events = report.events;
    // Challenge → Hello → Ready.
    let Some(PresenceServerMessage::Challenge { nonce, .. }) = recv(socket).await else {
        return Outcome::ConnectionLost;
    };
    let payload = clarity_protocol::identity_challenge_payload(
        clarity_protocol::IDENTITY_CONTEXT_PRESENCE,
        &server_host(&config.url),
        &nonce,
    );
    let signature = BASE64.encode((config.sign)(payload.as_bytes()));
    let hello = PresenceClientMessage::Hello {
        protocol_version: PROTOCOL_VERSION,
        public_key: public_key.to_owned(),
        signature,
    };
    if send(socket, &hello).await.is_err() {
        return Outcome::ConnectionLost;
    }
    match recv(socket).await {
        Some(PresenceServerMessage::Ready { code, .. }) => {
            let _ = events.send(PresenceEvent::Ready { code });
        }
        Some(PresenceServerMessage::Error { code, message, .. }) if refuses_client(&code) => {
            return Outcome::Rejected(message);
        }
        _ => return Outcome::ConnectionLost,
    }
    backoff.reset();
    report.enter(PresenceState::Connected);

    // Re-apply the current intent for this fresh connection.
    if send(socket, &subscribe_message(applied)).await.is_err() {
        return Outcome::ConnectionLost;
    }
    if applied.hosting.is_some()
        && send(socket, &announce_message(applied.hosting.clone()))
            .await
            .is_err()
    {
        return Outcome::ConnectionLost;
    }

    let mut pulse = Pulse::new();
    loop {
        tokio::select! {
            _ = pulse.due() => {
                if !pulse.check(socket).await {
                    return Outcome::ConnectionLost;
                }
            }
            command = commands.recv() => match command {
                None | Some(Command::Stop) => return Outcome::Stopped,
                Some(Command::Hurry) => {}
                Some(Command::Subscribe { codes, name }) => {
                    (applied.codes, applied.name) = (codes, Some(name));
                    if send(socket, &subscribe_message(applied)).await.is_err() {
                        return Outcome::ConnectionLost;
                    }
                }
                Some(Command::Announce(hosting)) => {
                    applied.hosting = hosting;
                    if send(socket, &announce_message(applied.hosting.clone())).await.is_err() {
                        return Outcome::ConnectionLost;
                    }
                }
            },
            frame = socket.next() => {
                let Some(Ok(frame)) = frame else {
                    return Outcome::ConnectionLost;
                };
                pulse.heard();
                let Message::Text(text) = frame else {
                    continue; // ping/pong/binary
                };
                match serde_json::from_str::<PresenceServerMessage>(&text) {
                    Ok(PresenceServerMessage::Snapshot { friends, .. }) => {
                        let _ = events.send(PresenceEvent::Snapshot(friends));
                    }
                    Ok(PresenceServerMessage::Update { friend, .. }) => {
                        let _ = events.send(PresenceEvent::Update(friend));
                    }
                    Ok(PresenceServerMessage::Requests { codes, names, .. }) => {
                        let names = names.unwrap_or_default();
                        let _ = events.send(PresenceEvent::Requests { codes, names });
                    }
                    Ok(_) => {}
                    Err(_) => return Outcome::ConnectionLost,
                }
            }
        }
    }
}

async fn recv(socket: &mut Socket) -> Option<PresenceServerMessage> {
    loop {
        match socket.next().await {
            Some(Ok(Message::Text(text))) => {
                return serde_json::from_str(text.as_str()).ok();
            }
            Some(Ok(_)) => continue, // ping/pong/binary
            _ => return None,
        }
    }
}

async fn send(
    socket: &mut Socket,
    message: &PresenceClientMessage,
) -> Result<(), tokio_tungstenite::tungstenite::Error> {
    let json = serde_json::to_string(message).expect("presence messages always serialize");
    socket.send(Message::text(json)).await
}

fn subscribe_message(applied: &Applied) -> PresenceClientMessage {
    PresenceClientMessage::Subscribe {
        protocol_version: PROTOCOL_VERSION,
        codes: applied.codes.clone(),
        name: applied.name.clone(),
    }
}

fn announce_message(hosting: Option<HostingAnnouncement>) -> PresenceClientMessage {
    let (hosting, presenter_secret) = match hosting {
        Some(announcement) => (
            Some(announcement.room),
            Some(announcement.presenter_secret.expose_secret().to_owned()),
        ),
        None => (None, None),
    };
    PresenceClientMessage::Announce {
        protocol_version: PROTOCOL_VERSION,
        hosting,
        presenter_secret,
    }
}

fn build_request(config: &PresenceConfig) -> Result<Request, ()> {
    let mut request = config.url.as_str().into_client_request().map_err(|_| ())?;
    let origin = HeaderValue::from_str(&config.origin).map_err(|_| ())?;
    request.headers_mut().insert(ORIGIN, origin);
    Ok(request)
}

fn emit(events: &mpsc::UnboundedSender<PresenceEvent>, state: PresenceState) {
    let _ = events.send(PresenceEvent::State(state));
}
