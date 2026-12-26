//! One-use screen control socket bound to the same admission and lifetime
//! as the voice connection. Only availability and watch choices travel here.
use super::{
    peer_socket::{Access, Connection as MediaConnection},
    voice::Voice,
};
use crate::{
    AppState,
    app::{AppError, validate_origin},
    client_ip::client_ip,
    rate_limit::SessionRateLimiter,
};
use axum::{
    extract::{
        ConnectInfo, State, WebSocketUpgrade,
        ws::{Message, WebSocket},
    },
    http::{HeaderMap, StatusCode},
    response::Response,
};
use clarity_protocol::{ErrorCode, ScreenEvent, ScreenRequest};
use std::net::SocketAddr;
use tokio::time::{interval, timeout};
use tracing::instrument::WithSubscriber;

#[cfg(test)]
mod tests;

type Connection = MediaConnection<ScreenEvent>;

pub(crate) async fn upgrade(
    State(state): State<AppState>,
    ConnectInfo(remote): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    websocket: WebSocketUpgrade,
) -> Result<Response, AppError> {
    validate_origin(&state.config, &headers)?;
    let ip = client_ip(remote, &headers, state.config.trusted_proxy_hops).to_string();
    if !state.rate_limits.check(
        "screen-connect",
        &ip,
        state.config.websocket_connection_rate_limit,
    ) {
        return Err(AppError::new(
            StatusCode::TOO_MANY_REQUESTS,
            ErrorCode::RateLimited,
            "Too many voice connections.",
        ));
    }
    let voice = state
        .groups
        .as_ref()
        .and_then(|g| g.voice.clone())
        .ok_or_else(|| {
            AppError::new(
                StatusCode::FORBIDDEN,
                ErrorCode::AuthorizationDenied,
                "Voice admission denied.",
            )
        })?;
    let handshake = state.sockets.reserve(false)?;
    let max = state.config.websocket_max_message_bytes.min(1024);
    Ok(websocket
        .max_message_size(max)
        .max_frame_size(max)
        .on_upgrade(move |mut socket| async move {
            let session = async {
                let auth = timeout(
                    state.config.websocket_auth_timeout,
                    hello(&mut socket, voice),
                )
                .await
                .ok()??;
                let _lease = auth.stop.clone().drop_guard();
                let _permit = handshake.authenticated();
                let stop = auth.stop.clone();
                tokio::select! {
                    biased;
                    _ = stop.cancelled() => {}
                    _ = run(socket, auth, &state) => {}
                }
                Some(())
            };
            tokio::select! {
                _ = state.lifecycle.stopping() => {}
                _ = session.with_subscriber(tracing::Dispatch::none()) => {}
            }
        }))
}

async fn hello(socket: &mut WebSocket, voice: Voice) -> Option<Connection> {
    let Message::Text(frame) = socket.recv().await?.ok()? else {
        return None;
    };
    if frame.len() > 256 {
        return None;
    }
    let ScreenRequest::Hello { ticket } = serde_json::from_str(&frame).ok()? else {
        return None;
    };
    voice.attach(&ticket, Access::claim_screen)
}

async fn write(socket: &mut WebSocket, event: ScreenEvent) -> Option<()> {
    let frame = serde_json::to_string(&event).ok()?;
    socket.send(Message::Text(frame.into())).await.ok()
}

async fn run(mut socket: WebSocket, mut auth: Connection, state: &AppState) -> Option<()> {
    let config = &state.config;
    let wait = config.websocket_heartbeat_timeout;
    let idle = config.websocket_heartbeat_interval + wait;
    let mut ping = interval(config.websocket_heartbeat_interval);
    let mut expires = tokio::time::Instant::now() + idle;
    let mut controls = SessionRateLimiter::per_minute(config.signal_rate_limit);
    timeout(
        wait,
        write(
            &mut socket,
            ScreenEvent::Welcome {
                identity: auth.id.clone(),
            },
        ),
    )
    .await
    .ok()??;
    loop {
        tokio::select! {
            _ = tokio::time::sleep_until(expires) => return None,
            _ = ping.tick() => timeout(wait, socket.send(Message::Ping(Default::default()))).await.ok()?.ok()?,
            event = auth.rx.recv() => timeout(wait, write(&mut socket, event?)).await.ok()??,
            incoming = socket.recv() => {
                expires = tokio::time::Instant::now() + idle;
                match incoming?.ok()? {
                    Message::Ping(_) | Message::Pong(_) => {}
                    Message::Text(frame) => {
                        let request: ScreenRequest = serde_json::from_str(&frame).ok()?;
                        if matches!(request, ScreenRequest::Hello { .. }) || !controls.check() { return None; }
                        auth.room.apply_screen(&auth.id, request);
                    }
                    _ => return None,
                }
            }
        }
    }
}
