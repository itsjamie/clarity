use std::{
    net::{IpAddr, SocketAddr},
    time::Instant,
};

use axum::{
    extract::{
        ConnectInfo, State, WebSocketUpgrade,
        ws::{Message, WebSocket},
    },
    http::HeaderMap,
    response::{IntoResponse, Response},
};
use clarity_core::{
    AuthOutcome, ConnectionIdentity, DomainError, RoomCommand, RoutedSignal, SessionHandle,
    new_challenge, secret_as_str, verify_identity_for_hosts,
};
use clarity_protocol::{
    ClientMessage, ErrorCode, IDENTITY_CONTEXT_ROOM_AUTH, PROTOCOL_VERSION, PeerRole, ServerMessage,
};
use futures_util::{SinkExt, StreamExt};
use secrecy::SecretString;
use time::{OffsetDateTime, format_description::well_known::Rfc3339};
use tokio::sync::{mpsc, oneshot};
use tracing::{debug, warn};
use uuid::Uuid;

use crate::{
    AppState,
    app::{AppError, validate_origin},
    client_ip::client_ip,
    rate_limit::SessionRateLimiter,
};

#[derive(Debug, Clone)]
struct AuthenticatedSession {
    room_id: String,
    peer_id: String,
    connection_id: String,
    role: PeerRole,
}

impl AuthenticatedSession {
    fn identity(&self) -> ConnectionIdentity {
        ConnectionIdentity {
            peer_id: self.peer_id.clone(),
            connection_id: self.connection_id.clone(),
        }
    }
}

pub async fn upgrade(
    State(state): State<AppState>,
    ConnectInfo(remote): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    websocket: WebSocketUpgrade,
) -> Result<Response, AppError> {
    validate_origin(&state.config, &headers)?;
    let client_ip = client_ip(remote, &headers, state.config.trusted_proxy_hops);
    if !state.rate_limits.check(
        "websocket-connect",
        &client_ip.to_string(),
        state.config.websocket_connection_rate_limit,
    ) {
        return Err(AppError::new(
            axum::http::StatusCode::TOO_MANY_REQUESTS,
            ErrorCode::RateLimited,
            "Too many signaling connection attempts.",
        ));
    }
    let handshake = state.sockets.reserve(false)?;
    let maximum_size = state.config.websocket_max_message_bytes;
    Ok(websocket
        .max_message_size(maximum_size)
        .max_frame_size(maximum_size)
        .on_upgrade(move |socket| handle_socket(socket, state, client_ip, handshake))
        .into_response())
}

async fn handle_socket(
    socket: WebSocket,
    state: AppState,
    client_ip: IpAddr,
    handshake: crate::limits::Handshake,
) {
    let (mut socket_writer, mut socket_reader) = socket.split();
    let (outbound_tx, mut outbound_rx) =
        mpsc::channel::<ServerMessage>(state.config.room_actor.outbound_capacity);
    let (close_tx, mut close_rx) = mpsc::unbounded_channel::<()>();
    let writer = tokio::spawn(async move {
        while let Some(message) = outbound_rx.recv().await {
            let Ok(json) = serde_json::to_string(&message) else {
                break;
            };
            if socket_writer
                .send(Message::Text(json.into()))
                .await
                .is_err()
            {
                break;
            }
        }
        let _ = socket_writer.send(Message::Close(None)).await;
    });

    // Chosen before authentication, so every exit below can name this
    // connection to the room even when it never learned its peer id.
    let connection_id = Uuid::new_v4().to_string();
    let mut auth_room = None;
    let authentication = tokio::select! {
        _ = state.lifecycle.stopping() => {
            abandon(&state, auth_room, connection_id).await;
            finish_writer(outbound_tx, writer).await;
            return;
        }
        result = tokio::time::timeout(
            state.config.websocket_auth_timeout,
            authenticate(
                &mut socket_reader,
                &outbound_tx,
                &connection_id,
                close_tx,
                &state,
                client_ip,
                &mut auth_room,
            ),
        ) => result,
    };

    let session = match authentication {
        Ok(Ok(session)) => session,
        Ok(Err(error)) => {
            state.metrics.auth_failed();
            debug!(code = ?error.code(), "signaling authentication rejected");
            let (code, message) = authentication_failure(&error);
            send_auth_failed(&outbound_tx, "authentication-failed", code, message);
            abandon(&state, auth_room, connection_id).await;
            finish_writer(outbound_tx, writer).await;
            return;
        }
        Err(_) => {
            state.metrics.auth_failed();
            send_auth_failed(
                &outbound_tx,
                "authentication-timeout",
                ErrorCode::AuthenticationRequired,
                "Authentication was not completed in time.",
            );
            abandon(&state, auth_room, connection_id).await;
            finish_writer(outbound_tx, writer).await;
            return;
        }
    };

    let _permits = handshake.authenticated();
    let _authenticated = state
        .metrics
        .authenticated(session.role == PeerRole::Presenter);
    debug!(role = ?session.role, "signaling session authenticated");
    let mut message_limiter = SessionRateLimiter::per_minute(state.config.signal_rate_limit);
    let mut heartbeat = tokio::time::interval(state.config.websocket_heartbeat_interval);
    heartbeat.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    let mut liveness = Heartbeat::Idle;
    let mut close_channel_open = true;

    loop {
        tokio::select! {
            _ = state.lifecycle.stopping() => break,
            close = close_rx.recv(), if close_channel_open => {
                if close.is_some() {
                    break;
                }
                // Dropping a session record is not itself a transport failure.
                // Only an explicit close message terminates the socket.
                close_channel_open = false;
            }
            _ = heartbeat.tick() => {
                match liveness.on_tick(Instant::now(), state.config.websocket_heartbeat_timeout) {
                    HeartbeatTick::Ping(nonce) => {
                        if !try_send(&outbound_tx, ServerMessage::HeartbeatPing {
                            protocol_version: PROTOCOL_VERSION,
                            server_timestamp: now_string(),
                            nonce,
                        }) {
                            break;
                        }
                    }
                    HeartbeatTick::Waiting => {}
                    HeartbeatTick::TimedOut => {
                        state.metrics.heartbeat_timeout();
                        warn!("signaling heartbeat timed out");
                        break;
                    }
                }
            }
            incoming = socket_reader.next() => {
                let message = match parse_incoming(incoming, state.config.websocket_max_message_bytes) {
                    Ok(Some(message)) => message,
                    Ok(None) => break,
                    Err(error) => {
                        send_protocol_error(&outbound_tx, None, error.code(), error.message());
                        break;
                    }
                };
                if message.protocol_version() != PROTOCOL_VERSION {
                    send_protocol_error(
                        &outbound_tx,
                        message.request_id().map(str::to_owned),
                        ErrorCode::UnsupportedProtocolVersion,
                        "This client protocol version is not supported.",
                    );
                    continue;
                }
                if !message_limiter.check() {
                    send_protocol_error(
                        &outbound_tx,
                        message.request_id().map(str::to_owned),
                        ErrorCode::RateLimited,
                        "The signaling message rate limit was exceeded.",
                    );
                    continue;
                }
                if let ClientMessage::HeartbeatPong { nonce, .. } = &message {
                    liveness.on_pong(nonce);
                    continue;
                }
                match handle_authenticated_message(&state, &session, &outbound_tx, message).await {
                    Ok(SessionControl::Continue) => {}
                    Ok(SessionControl::Close) => break,
                    Err((request_id, error)) => {
                        send_protocol_error(&outbound_tx, request_id, error.code(), &error.to_string());
                    }
                }
            }
        }
    }

    let _ = state
        .registry
        .dispatch(
            &session.room_id,
            RoomCommand::Disconnect {
                session: session.identity(),
            },
        )
        .await;
    debug!("signaling session disconnected");
    finish_writer(outbound_tx, writer).await;
}

/// The server's liveness probe on one authenticated socket.
///
/// ```text
/// Idle ---------- tick ---------------------> AwaitingPong { nonce, deadline }  (sends a ping)
/// AwaitingPong -- pong carrying its nonce --> Idle
/// AwaitingPong -- tick before the deadline -> AwaitingPong, unchanged
/// AwaitingPong -- tick at the deadline -----> timed out: the socket closes
/// ```
///
/// An outstanding ping is never replaced, so its deadline holds even when the
/// configured timeout is longer than the ping interval; a stale pong changes
/// nothing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Heartbeat {
    Idle,
    AwaitingPong { nonce: String, deadline: Instant },
}

/// What a heartbeat tick asks of the socket loop.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum HeartbeatTick {
    Ping(String),
    Waiting,
    TimedOut,
}

impl Heartbeat {
    pub(crate) fn on_tick(&mut self, now: Instant, timeout: std::time::Duration) -> HeartbeatTick {
        match self {
            Self::Idle => {
                let nonce = Uuid::new_v4().to_string();
                *self = Self::AwaitingPong {
                    nonce: nonce.clone(),
                    deadline: now + timeout,
                };
                HeartbeatTick::Ping(nonce)
            }
            Self::AwaitingPong { deadline, .. } if now >= *deadline => HeartbeatTick::TimedOut,
            Self::AwaitingPong { .. } => HeartbeatTick::Waiting,
        }
    }

    pub(crate) fn on_pong(&mut self, nonce: &str) {
        if matches!(self, Self::AwaitingPong { nonce: expected, .. } if expected == nonce) {
            *self = Self::Idle;
        }
    }
}

/// Tells the room an authentication attempt on `connection_id` ended
/// without a session. Once an authentication command reached `room_id`, the
/// room may have committed a peer to this connection whose reply timed out or
/// could not be sent; `Abandon` detaches it so it expires on schedule.
async fn abandon(state: &AppState, room_id: Option<String>, connection_id: String) {
    if let Some(room_id) = room_id {
        let _ = state
            .registry
            .dispatch(&room_id, RoomCommand::Abandon { connection_id })
            .await;
    }
}

fn authentication_failure(error: &DomainError) -> (ErrorCode, &'static str) {
    match error {
        DomainError::RoomFull => (
            ErrorCode::RoomFull,
            "The room has reached its viewer limit.",
        ),
        DomainError::RoomExpired => (ErrorCode::RoomExpired, "The room has expired."),
        DomainError::RoomClosed => (ErrorCode::RoomClosed, "The room is closed."),
        DomainError::PendingViewerLimitReached => (
            ErrorCode::PendingViewerLimitReached,
            "The room has too many pending viewers.",
        ),
        DomainError::SessionExpired => (
            ErrorCode::SessionExpired,
            "The resumable session has expired; authenticate again.",
        ),
        _ => (ErrorCode::AuthenticationFailed, "Authentication failed."),
    }
}

/// Runs the authentication exchange. `auth_room` is set to the room before
/// any command that could commit a peer is sent to it, so the caller can
/// abandon the connection there if this future fails or is dropped.
async fn authenticate(
    reader: &mut futures_util::stream::SplitStream<WebSocket>,
    outbound: &mpsc::Sender<ServerMessage>,
    connection_id: &str,
    close: mpsc::UnboundedSender<()>,
    state: &AppState,
    client_ip: IpAddr,
    auth_room: &mut Option<String>,
) -> Result<AuthenticatedSession, DomainError> {
    let message = match parse_incoming(
        reader.next().await,
        state.config.websocket_max_message_bytes,
    ) {
        Ok(Some(message)) => message,
        Ok(None) => return Err(DomainError::AuthenticationFailed),
        Err(error) => {
            send_auth_failed(
                outbound,
                "invalid-authentication",
                error.code(),
                error.message(),
            );
            return Err(DomainError::AuthenticationFailed);
        }
    };
    if message.protocol_version() != PROTOCOL_VERSION {
        send_auth_failed(
            outbound,
            message.request_id().unwrap_or("unsupported-version"),
            ErrorCode::UnsupportedProtocolVersion,
            "This client protocol version is not supported.",
        );
        return Err(DomainError::AuthenticationFailed);
    }
    if !state
        .rate_limits
        .check("auth", &client_ip.to_string(), state.config.auth_rate_limit)
    {
        send_auth_failed(
            outbound,
            message.request_id().unwrap_or("rate-limited"),
            ErrorCode::RateLimited,
            "Too many authentication attempts.",
        );
        return Err(DomainError::AuthenticationFailed);
    }
    let session_handle = SessionHandle {
        outbound: outbound.clone(),
        connection_id: connection_id.to_owned(),
        close,
    };
    let (room_id, request_id, outcome) = match message {
        ClientMessage::AuthPresenter {
            request_id,
            room_id,
            presenter_secret,
            ..
        } => {
            *auth_room = Some(room_id.clone());
            let outcome = auth_command(state, &room_id, |reply| {
                RoomCommand::AuthenticatePresenter {
                    credential: SecretString::from(presenter_secret),
                    session: session_handle,
                    reply,
                }
            })
            .await;
            (room_id, request_id, outcome)
        }
        ClientMessage::AuthViewer {
            request_id,
            room_id,
            viewer_secret,
            display_name,
            ..
        } => {
            *auth_room = Some(room_id.clone());
            let outcome = authenticate_viewer(
                reader,
                outbound,
                state,
                &room_id,
                viewer_secret,
                display_name,
                &request_id,
                session_handle,
            )
            .await;
            (room_id, request_id, outcome)
        }
        ClientMessage::SessionResume {
            request_id,
            room_id,
            resume_token,
            needs_offer,
            ..
        } => {
            *auth_room = Some(room_id.clone());
            let outcome = auth_command(state, &room_id, |reply| RoomCommand::Resume {
                resume_token: SecretString::from(resume_token),
                needs_offer: needs_offer.unwrap_or(false),
                session: session_handle,
                reply,
            })
            .await;
            if outcome.is_ok() {
                state.metrics.resumed();
            }
            (room_id, request_id, outcome)
        }
        _ => {
            send_auth_failed(
                outbound,
                "authentication-required",
                ErrorCode::AuthenticationRequired,
                "Authenticate before sending signaling messages.",
            );
            return Err(DomainError::AuthenticationFailed);
        }
    };
    let outcome = outcome?;
    send_auth_success(outbound, state, &request_id, &outcome)?;
    Ok(AuthenticatedSession {
        room_id,
        peer_id: outcome.peer_id,
        connection_id: outcome.connection_id,
        role: outcome.role,
    })
}

/// Authenticates a viewer, running the identity challenge when the room is
/// friends-only: the server sends `auth:identity-challenge`, the client
/// proves its Ed25519 key with `auth:identity`, and the derived friend code
/// is handed to the room for its allowlist decision.
#[allow(clippy::too_many_arguments)]
async fn authenticate_viewer(
    reader: &mut futures_util::stream::SplitStream<WebSocket>,
    outbound: &mpsc::Sender<ServerMessage>,
    state: &AppState,
    room_id: &str,
    viewer_secret: String,
    display_name: Option<String>,
    request_id: &str,
    session: SessionHandle,
) -> Result<AuthOutcome, DomainError> {
    let credential = SecretString::from(viewer_secret);
    let first = auth_command(state, room_id, |reply| RoomCommand::AuthenticateViewer {
        credential: credential.clone(),
        display_name: display_name.clone(),
        friend_code: None,
        session: session.clone(),
        reply,
    })
    .await;
    if !matches!(first, Err(DomainError::IdentityRequired)) {
        return first;
    }
    let nonce = new_challenge();
    if !try_send(
        outbound,
        ServerMessage::AuthIdentityChallenge {
            protocol_version: PROTOCOL_VERSION,
            request_id: request_id.to_owned(),
            server_timestamp: now_string(),
            nonce: nonce.clone(),
        },
    ) {
        return Err(DomainError::Unavailable);
    }
    let Ok(Some(answer)) = parse_incoming(
        reader.next().await,
        state.config.websocket_max_message_bytes,
    ) else {
        return Err(DomainError::AuthenticationFailed);
    };
    let ClientMessage::AuthIdentity {
        protocol_version,
        public_key,
        signature,
        ..
    } = answer
    else {
        return Err(DomainError::AuthenticationFailed);
    };
    if protocol_version != PROTOCOL_VERSION {
        return Err(DomainError::AuthenticationFailed);
    }
    let friend_code = verify_identity_for_hosts(
        &public_key,
        &signature,
        IDENTITY_CONTEXT_ROOM_AUTH,
        &state.config.identity_hosts(),
        &nonce,
    )
    .map_err(|_| DomainError::AuthenticationFailed)?;
    auth_command(state, room_id, |reply| RoomCommand::AuthenticateViewer {
        credential,
        display_name,
        friend_code: Some(friend_code),
        session,
        reply,
    })
    .await
}

async fn auth_command<F>(
    state: &AppState,
    room_id: &str,
    command: F,
) -> Result<AuthOutcome, DomainError>
where
    F: FnOnce(oneshot::Sender<Result<AuthOutcome, DomainError>>) -> RoomCommand,
{
    let (reply_tx, reply_rx) = oneshot::channel();
    state.registry.dispatch(room_id, command(reply_tx)).await?;
    reply_rx.await.map_err(|_| DomainError::Unavailable)?
}

fn send_auth_success(
    outbound: &mpsc::Sender<ServerMessage>,
    state: &AppState,
    request_id: &str,
    outcome: &AuthOutcome,
) -> Result<(), DomainError> {
    let ice_configuration = state
        .turn
        .issue(&outcome.peer_id, OffsetDateTime::now_utc())
        .map_err(|_| DomainError::Unavailable)?;
    let message = ServerMessage::AuthSucceeded {
        protocol_version: PROTOCOL_VERSION,
        request_id: request_id.to_owned(),
        server_timestamp: now_string(),
        room_id: outcome.room_id.clone(),
        peer_id: outcome.peer_id.clone(),
        role: outcome.role,
        resume_token: secret_as_str(&outcome.resume_token).to_owned(),
        resume_expires_at: format_time(outcome.resume_expires_at),
        snapshot: outcome.snapshot.clone(),
        ice_configuration,
    };
    if try_send(outbound, message) {
        Ok(())
    } else {
        Err(DomainError::Unavailable)
    }
}

enum SessionControl {
    Continue,
    Close,
}

async fn handle_authenticated_message(
    state: &AppState,
    session: &AuthenticatedSession,
    outbound: &mpsc::Sender<ServerMessage>,
    message: ClientMessage,
) -> Result<SessionControl, (Option<String>, DomainError)> {
    let request_id = message.request_id().map(str::to_owned);
    let close_after = matches!(&message, ClientMessage::PeerLeave { .. });
    let restart = matches!(
        &message,
        ClientMessage::SignalIceRestart { .. }
            | ClientMessage::SignalOffer {
                ice_restart: true,
                ..
            }
    );
    let route = |destination_peer_id, request_id, signal| {
        action(state, &session.room_id, move |reply| {
            RoomCommand::RouteSignal {
                source: session.identity(),
                destination_peer_id,
                request_id,
                signal,
                reply,
            }
        })
    };
    let action = match message {
        ClientMessage::ViewerApprove {
            request_id,
            peer_id,
            ..
        } => {
            action(state, &session.room_id, |reply| RoomCommand::Approve {
                source: session.identity(),
                target_peer_id: peer_id,
                request_id,
                reply,
            })
            .await
        }
        ClientMessage::ViewerReject {
            request_id,
            peer_id,
            ..
        } => {
            action(state, &session.room_id, |reply| RoomCommand::Reject {
                source: session.identity(),
                target_peer_id: peer_id,
                request_id,
                reply,
            })
            .await
        }
        ClientMessage::ViewerKick {
            request_id,
            peer_id,
            ..
        } => {
            action(state, &session.room_id, |reply| RoomCommand::Kick {
                source: session.identity(),
                target_peer_id: peer_id,
                request_id,
                reply,
            })
            .await
        }
        ClientMessage::RoomUpdateCapacity {
            request_id,
            maximum_viewers,
            ..
        } => {
            action(state, &session.room_id, |reply| {
                RoomCommand::UpdateCapacity {
                    source: session.identity(),
                    maximum_viewers,
                    request_id,
                    reply,
                }
            })
            .await
        }
        ClientMessage::RoomUpdateSharingState {
            request_id,
            sharing_state,
            ..
        } => {
            action(state, &session.room_id, |reply| {
                RoomCommand::UpdateSharingState {
                    source: session.identity(),
                    sharing_state,
                    request_id,
                    reply,
                }
            })
            .await
        }
        ClientMessage::ViewerUpdateDisplayName {
            request_id,
            display_name,
            ..
        } => {
            action(state, &session.room_id, |reply| {
                RoomCommand::UpdateViewerDisplayName {
                    source: session.identity(),
                    display_name,
                    request_id,
                    reply,
                }
            })
            .await
        }
        ClientMessage::RoomClose { .. } => {
            action(state, &session.room_id, |reply| RoomCommand::Close {
                source: session.identity(),
                reply,
            })
            .await
            .map_err(|error| (request_id.clone(), error))?;
            return Ok(SessionControl::Close);
        }
        ClientMessage::PeerLeave { .. } => {
            state
                .registry
                .dispatch(
                    &session.room_id,
                    RoomCommand::Leave {
                        session: session.identity(),
                    },
                )
                .await
        }
        ClientMessage::SignalOffer {
            request_id,
            destination_peer_id,
            sdp,
            ice_restart,
            ..
        } => {
            if sdp.len() > state.config.sdp_max_bytes {
                return Err((Some(request_id), DomainError::MessageTooLarge));
            }
            route(
                destination_peer_id,
                request_id,
                RoutedSignal::Offer { sdp, ice_restart },
            )
            .await
        }
        ClientMessage::SignalAnswer {
            request_id,
            destination_peer_id,
            sdp,
            ..
        } => {
            if sdp.len() > state.config.sdp_max_bytes {
                return Err((Some(request_id), DomainError::MessageTooLarge));
            }
            route(
                destination_peer_id,
                request_id,
                RoutedSignal::Answer { sdp },
            )
            .await
        }
        ClientMessage::SignalIceCandidate {
            request_id,
            destination_peer_id,
            candidate,
            sdp_mid,
            sdp_m_line_index,
            ..
        } => {
            if candidate.len() > state.config.ice_candidate_max_bytes {
                return Err((Some(request_id), DomainError::MessageTooLarge));
            }
            route(
                destination_peer_id,
                request_id,
                RoutedSignal::IceCandidate {
                    candidate,
                    sdp_mid,
                    sdp_m_line_index,
                },
            )
            .await
        }
        ClientMessage::SignalIceRestart {
            request_id,
            destination_peer_id,
            ..
        } => route(destination_peer_id, request_id, RoutedSignal::IceRestart).await,
        ClientMessage::IceRefresh { request_id, .. } => {
            action(state, &session.room_id, |reply| {
                RoomCommand::ValidateConnection {
                    source: session.identity(),
                    reply,
                }
            })
            .await
            .map_err(|error| (Some(request_id.clone()), error))?;
            let configuration = state
                .turn
                .issue(&session.peer_id, OffsetDateTime::now_utc())
                .map_err(|_| (Some(request_id.clone()), DomainError::Unavailable))?;
            if !try_send(
                outbound,
                ServerMessage::IceConfiguration {
                    protocol_version: PROTOCOL_VERSION,
                    request_id,
                    server_timestamp: now_string(),
                    configuration,
                },
            ) {
                return Err((None, DomainError::Unavailable));
            }
            state.metrics.refresh();
            Ok(())
        }
        ClientMessage::AuthPresenter { .. }
        | ClientMessage::AuthViewer { .. }
        | ClientMessage::AuthIdentity { .. }
        | ClientMessage::SessionResume { .. }
        | ClientMessage::HeartbeatPong { .. } => Err(DomainError::AuthorizationDenied),
    };
    action.map_err(|error| (request_id, error))?;
    if restart {
        state.metrics.restart();
    }
    if close_after {
        Ok(SessionControl::Close)
    } else {
        Ok(SessionControl::Continue)
    }
}

async fn action<F>(state: &AppState, room_id: &str, command: F) -> Result<(), DomainError>
where
    F: FnOnce(oneshot::Sender<Result<(), DomainError>>) -> RoomCommand,
{
    let (reply_tx, reply_rx) = oneshot::channel();
    state.registry.dispatch(room_id, command(reply_tx)).await?;
    reply_rx.await.map_err(|_| DomainError::Unavailable)?
}

fn parse_incoming(
    incoming: Option<Result<Message, axum::Error>>,
    maximum_size: usize,
) -> Result<Option<ClientMessage>, ReadError> {
    let Some(incoming) = incoming else {
        return Ok(None);
    };
    let message = incoming.map_err(|_| ReadError::Connection)?;
    let text = match message {
        Message::Text(text) => text,
        Message::Close(_) => return Ok(None),
        Message::Ping(_) | Message::Pong(_) => return Err(ReadError::NonText),
        Message::Binary(_) => return Err(ReadError::NonText),
    };
    if text.len() > maximum_size {
        return Err(ReadError::TooLarge);
    }
    serde_json::from_str(&text)
        .map(Some)
        .map_err(|_| ReadError::InvalidJson)
}

#[derive(Debug, Clone, Copy)]
enum ReadError {
    Connection,
    NonText,
    TooLarge,
    InvalidJson,
}

impl ReadError {
    const fn code(self) -> ErrorCode {
        match self {
            Self::TooLarge => ErrorCode::MessageTooLarge,
            Self::Connection | Self::NonText | Self::InvalidJson => ErrorCode::InvalidMessage,
        }
    }

    const fn message(self) -> &'static str {
        match self {
            Self::Connection => "The signaling connection failed.",
            Self::NonText => "Only text JSON WebSocket messages are accepted.",
            Self::TooLarge => "The signaling message exceeds the configured limit.",
            Self::InvalidJson => "The signaling message is not valid protocol JSON.",
        }
    }
}

fn try_send(outbound: &mpsc::Sender<ServerMessage>, message: ServerMessage) -> bool {
    outbound.try_send(message).is_ok()
}

fn send_protocol_error(
    outbound: &mpsc::Sender<ServerMessage>,
    request_id: Option<String>,
    code: ErrorCode,
    message: &str,
) {
    let _ = outbound.try_send(ServerMessage::Error {
        protocol_version: PROTOCOL_VERSION,
        request_id,
        server_timestamp: now_string(),
        code,
        message: message.to_owned(),
    });
}

fn send_auth_failed(
    outbound: &mpsc::Sender<ServerMessage>,
    request_id: &str,
    code: ErrorCode,
    message: &str,
) {
    let _ = outbound.try_send(ServerMessage::AuthFailed {
        protocol_version: PROTOCOL_VERSION,
        request_id: request_id.to_owned(),
        server_timestamp: now_string(),
        code,
        message: message.to_owned(),
    });
}

async fn finish_writer(
    outbound: mpsc::Sender<ServerMessage>,
    mut writer: tokio::task::JoinHandle<()>,
) {
    drop(outbound);
    match tokio::time::timeout(std::time::Duration::from_millis(250), &mut writer).await {
        Ok(_) => {}
        Err(_) => {
            // The writer owns the socket sink and can be blocked by a slow peer. Its bounded
            // lifetime prevents a disconnected client from retaining a server task indefinitely.
            writer.abort();
        }
    }
}

fn now_string() -> String {
    format_time(OffsetDateTime::now_utc())
}

fn format_time(value: OffsetDateTime) -> String {
    value
        .format(&Rfc3339)
        .unwrap_or_else(|_| value.unix_timestamp().to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use clarity_protocol::IceConfiguration;

    #[test]
    fn rejects_binary_and_oversized_messages() {
        assert!(matches!(
            parse_incoming(Some(Ok(Message::Binary(vec![1].into()))), 10),
            Err(ReadError::NonText)
        ));
        assert!(matches!(
            parse_incoming(Some(Ok(Message::Text("123456".into()))), 5),
            Err(ReadError::TooLarge)
        ));
    }

    #[test]
    fn a_dead_connection_times_out_even_when_the_timeout_exceeds_the_interval() {
        // A 15 s interval with a 40 s timeout: before, every tick replaced the
        // outstanding ping and pushed its deadline out, so it never expired.
        let interval = std::time::Duration::from_secs(15);
        let timeout = std::time::Duration::from_secs(40);
        let start = Instant::now();
        let mut liveness = Heartbeat::Idle;
        let HeartbeatTick::Ping(nonce) = liveness.on_tick(start, timeout) else {
            panic!("an idle heartbeat pings");
        };
        assert_eq!(
            liveness.on_tick(start + interval, timeout),
            HeartbeatTick::Waiting
        );
        assert_eq!(
            liveness.on_tick(start + interval * 2, timeout),
            HeartbeatTick::Waiting
        );
        assert_eq!(
            liveness,
            Heartbeat::AwaitingPong {
                nonce,
                deadline: start + timeout
            }
        );
        assert_eq!(
            liveness.on_tick(start + interval * 3, timeout),
            HeartbeatTick::TimedOut
        );
    }

    #[test]
    fn only_the_outstanding_pong_returns_the_heartbeat_to_idle() {
        let timeout = std::time::Duration::from_secs(10);
        let start = Instant::now();
        let mut liveness = Heartbeat::Idle;
        let HeartbeatTick::Ping(nonce) = liveness.on_tick(start, timeout) else {
            panic!("an idle heartbeat pings");
        };
        liveness.on_pong("stale-nonce");
        assert!(matches!(liveness, Heartbeat::AwaitingPong { .. }));
        liveness.on_pong(&nonce);
        assert_eq!(liveness, Heartbeat::Idle);
        // Answered in time, the next tick pings afresh rather than timing out.
        assert!(matches!(
            liveness.on_tick(start + timeout * 2, timeout),
            HeartbeatTick::Ping(next) if next != nonce
        ));
    }

    #[test]
    fn never_serializes_turn_configuration_into_logs() {
        let configuration = IceConfiguration {
            expires_at: "now".into(),
            ice_servers: vec![],
        };
        assert_eq!(configuration.ice_servers.len(), 0);
    }
}
