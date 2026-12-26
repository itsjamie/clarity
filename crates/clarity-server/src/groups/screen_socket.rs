//! One-use screen control socket bound to the same admission and lifetime
//! as the voice connection. Only availability and watch choices travel here.
use super::{
    screen_demand::{Demand, LegacyEvent},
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
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    net::SocketAddr,
    sync::{Arc, Mutex},
};
use tokio::{
    sync::mpsc,
    time::{interval, timeout},
};
use tokio_util::sync::CancellationToken;
use tracing::instrument::WithSubscriber;
use uuid::Uuid;

#[cfg(test)]
mod tests;

/// Offered can be claimed with the separate credential only before RTC
/// admission. Attached waits for the RTC upgrade. Entering consumes either
/// state once, so a legacy client cannot acquire a second control socket mid-call.
pub(super) enum Access {
    Offered([u8; 32]),
    Attached(Outbox),
    Entered,
}

pub(super) struct Outbox {
    stop: CancellationToken,
    tx: mpsc::Sender<ScreenEvent>,
}

impl Outbox {
    fn send(&self, event: ScreenEvent) {
        if self.tx.try_send(event).is_err() {
            // Missing Stop could leave an upload running.
            self.stop.cancel();
        }
    }
}

impl Access {
    pub(super) fn new(ticket: &str) -> Self {
        Self::Offered(Sha256::digest(ticket).into())
    }

    pub(super) fn claim(
        &mut self,
        digest: &[u8; 32],
        stop: &CancellationToken,
    ) -> Option<mpsc::Receiver<ScreenEvent>> {
        if !matches!(self, Self::Offered(expected) if expected == digest) {
            return None;
        }
        let (tx, rx) = mpsc::channel(96);
        *self = Self::Attached(Outbox {
            tx,
            stop: stop.clone(),
        });
        Some(rx)
    }
}

#[derive(Default)]
struct Room {
    demand: Demand,
    sockets: BTreeMap<String, Outbox>,
}

impl Room {
    fn notify(&self) {
        for (id, socket) in &self.sockets {
            if let Some(layout) = self.demand.update(id) {
                socket.send(layout);
            }
        }
    }
}

#[derive(Default, Clone)]
pub(super) struct ScreenRoom(Arc<Mutex<Room>>);

/// Only an authenticated seat without a screen socket can report LiveKit
/// subscriptions. Requests on a retired seat cannot affect its replacement.
pub(super) struct LegacyViewer {
    room: ScreenRoom,
    id: String,
}

impl LegacyViewer {
    pub(super) fn observe(&self, event: LegacyEvent) {
        let mut room = self.room.0.lock().expect("screen room");
        if room.demand.legacy(&self.id, event) {
            room.notify();
        }
    }
}

impl ScreenRoom {
    pub(super) fn enter(&self, id: Uuid, access: &mut Access) -> Option<LegacyViewer> {
        let mut room = self.0.lock().expect("screen room");
        let current = match std::mem::replace(access, Access::Entered) {
            Access::Offered(_) => false,
            Access::Attached(outbox) => {
                room.sockets.insert(id.to_string(), outbox);
                true
            }
            Access::Entered => return None,
        };
        room.demand.join(&id.to_string(), current);
        room.notify();
        (!current).then(|| LegacyViewer {
            room: self.clone(),
            id: id.to_string(),
        })
    }

    pub(super) fn leave(&self, id: Uuid) {
        let mut room = self.0.lock().expect("screen room");
        room.sockets.remove(&id.to_string());
        room.demand.leave(&id.to_string());
        room.notify();
    }

    fn apply(&self, id: &str, request: ScreenRequest) {
        let mut room = self.0.lock().expect("screen room");
        if room.demand.apply(id, request) {
            room.notify();
        }
    }
}

pub(super) struct Connection {
    pub(super) room: ScreenRoom,
    pub(super) id: String,
    pub(super) stop: CancellationToken,
    pub(super) rx: mpsc::Receiver<ScreenEvent>,
}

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
    voice.attach(&ticket)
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
                        auth.room.apply(&auth.id, request);
                    }
                    _ => return None,
                }
            }
        }
    }
}
