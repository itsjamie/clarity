//! A separate, authenticated control socket for direct WebRTC. No credentials
//! in URLs, no signaling history and no address or SDP in diagnostics.
use super::{
    peer_routes::{Effect, RouteCounts, Routes},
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
use clarity_protocol::{
    ErrorCode, MediaPreference, PeerEvent, PeerRequest, ScreenEvent, ScreenRequest,
};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    net::SocketAddr,
    sync::{Arc, Mutex},
    time::Instant,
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

/// One grant offers either the peer protocol or the previous screen-only
/// protocol. The first valid hello selects one of them. RTC admission consumes
/// the choice once. Entered is terminal, even for a client with no control socket.
pub(super) enum Access {
    Offered([u8; 32]),
    Attached(MediaPreference, Outbox<PeerEvent>),
    Screens(Outbox<ScreenEvent>),
    Entered,
}

pub(super) struct Outbox<T> {
    pub(super) stop: CancellationToken,
    pub(super) tx: mpsc::Sender<T>,
}

impl<T> Outbox<T> {
    pub(super) fn send(&self, event: T) {
        if self.tx.try_send(event).is_err() {
            // A missed plan could keep an obsolete connection or upload alive.
            self.stop.cancel();
        }
    }
}

impl Access {
    pub(super) fn new(ticket: &str) -> Self {
        Self::Offered(Sha256::digest(ticket).into())
    }

    fn attach<T>(
        &mut self,
        digest: &[u8; 32],
        stop: &CancellationToken,
        select: impl FnOnce(Outbox<T>) -> Self,
    ) -> Option<mpsc::Receiver<T>> {
        if !matches!(self, Self::Offered(expected) if expected == digest) {
            return None;
        }
        let (tx, rx) = mpsc::channel(96);
        *self = select(Outbox {
            tx,
            stop: stop.clone(),
        });
        Some(rx)
    }

    pub(super) fn claim(
        &mut self,
        digest: &[u8; 32],
        preference: MediaPreference,
        stop: &CancellationToken,
    ) -> Option<mpsc::Receiver<PeerEvent>> {
        self.attach(digest, stop, |outbox| Self::Attached(preference, outbox))
    }

    pub(super) fn claim_screen(
        &mut self,
        digest: &[u8; 32],
        stop: &CancellationToken,
    ) -> Option<mpsc::Receiver<ScreenEvent>> {
        self.attach(digest, stop, Self::Screens)
    }
}

#[derive(Default)]
struct Room {
    routes: Routes,
    sockets: BTreeMap<String, Outbox<PeerEvent>>,
    // A screen-only client has no peer negotiation. Each protocol sees
    // members using the other as LiveKit-only viewers.
    demand: Demand,
    screens: BTreeMap<String, Outbox<ScreenEvent>>,
}

impl Room {
    fn notify_screens(&self) {
        for (id, socket) in &self.screens {
            if let Some(update) = self.demand.update(id) {
                socket.send(update);
            }
        }
    }

    fn notify(&mut self, now: Instant) {
        self.routes.rebuild(now, || Uuid::new_v4().to_string());
        for (id, socket) in &self.sockets {
            if let Some(layout) = self.routes.layout(id) {
                socket.send(layout);
            }
        }
    }
}

#[derive(Default, Clone)]
pub(super) struct MediaRoom(Arc<Mutex<Room>>);

/// Each admitted RTC connection reports subscriptions only to the protocol
/// for which it lacks a control socket. An old seat cannot affect a new one.
pub(super) struct Viewer {
    room: MediaRoom,
    id: String,
}

impl Viewer {
    pub(super) fn observe(&self, data: &[u8], read: fn(&[u8]) -> Option<LegacyEvent>) {
        // The common all-peer case needs no inspection of LiveKit frames.
        let (peers, screens) = {
            let room = self.room.0.lock().expect("media room");
            (
                !room.sockets.is_empty() && !room.sockets.contains_key(&self.id),
                !room.screens.is_empty() && !room.screens.contains_key(&self.id),
            )
        };
        if !peers && !screens {
            return;
        }
        let Some(event) = read(data) else { return };
        let mut room = self.room.0.lock().expect("media room");
        if peers && room.routes.legacy(&self.id, &event) {
            room.notify(Instant::now());
        }
        if screens && room.demand.legacy(&self.id, &event) {
            room.notify_screens();
        }
    }
}

impl MediaRoom {
    pub(super) fn count_into(&self, totals: &mut RouteCounts) {
        self.0.lock().expect("media room").routes.count_into(totals);
    }

    pub(super) fn enter(&self, id: Uuid, access: &mut Access) -> Option<Viewer> {
        let mut room = self.0.lock().expect("media room");
        let preference = match std::mem::replace(access, Access::Entered) {
            Access::Offered(_) => None,
            Access::Attached(preference, outbox) => {
                room.sockets.insert(id.to_string(), outbox);
                Some(preference)
            }
            Access::Screens(outbox) => {
                room.screens.insert(id.to_string(), outbox);
                None
            }
            Access::Entered => return None,
        };
        let screen_control = room.screens.contains_key(&id.to_string());
        room.demand.join(&id.to_string(), screen_control);
        room.notify_screens();
        room.routes.join(&id.to_string(), preference);
        room.notify(Instant::now());
        Some(Viewer {
            room: self.clone(),
            id: id.to_string(),
        })
    }

    pub(super) fn leave(&self, id: Uuid) {
        let mut room = self.0.lock().expect("media room");
        room.screens.remove(&id.to_string());
        room.demand.leave(&id.to_string());
        room.notify_screens();
        room.sockets.remove(&id.to_string());
        room.routes.leave(&id.to_string());
        room.notify(Instant::now());
    }

    pub(super) fn apply_screen(&self, id: &str, request: ScreenRequest) {
        let mut room = self.0.lock().expect("media room");
        if room.demand.apply(id, request) {
            room.notify_screens();
        }
    }

    fn apply(&self, id: &str, request: PeerRequest) {
        let mut room = self.0.lock().expect("media room");
        let now = Instant::now();
        match room.routes.handle(id, request, now) {
            Effect::None => {}
            Effect::Layout => room.notify(now),
            Effect::To(other, message) => {
                if let Some(socket) = room.sockets.get(&other) {
                    socket.send(message);
                }
            }
        }
    }
}

pub(super) struct Connection<T = PeerEvent> {
    pub(super) room: MediaRoom,
    pub(super) id: String,
    pub(super) stop: CancellationToken,
    pub(super) rx: mpsc::Receiver<T>,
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
        "peer-connect",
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
    let max = state.config.websocket_max_message_bytes.min(64 * 1024);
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
    let PeerRequest::Hello { ticket, preference } = serde_json::from_str(&frame).ok()? else {
        return None;
    };
    voice.attach(&ticket, |access, digest, stop| {
        access.claim(digest, preference, stop)
    })
}

async fn write(socket: &mut WebSocket, event: PeerEvent) -> Option<()> {
    let frame = serde_json::to_string(&event).ok()?;
    socket.send(Message::Text(frame.into())).await.ok()
}

async fn run(mut socket: WebSocket, mut auth: Connection, state: &AppState) -> Option<()> {
    let config = &state.config;
    let wait = config.websocket_heartbeat_timeout;
    let idle = config.websocket_heartbeat_interval + wait;
    let mut ping = interval(config.websocket_heartbeat_interval);
    let mut expires = tokio::time::Instant::now() + idle;
    let mut signaling = SessionRateLimiter::per_minute(config.signal_rate_limit.saturating_mul(4));
    let mut controls = SessionRateLimiter::per_minute(config.signal_rate_limit);
    timeout(
        wait,
        write(
            &mut socket,
            PeerEvent::Welcome {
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
                        let request: PeerRequest = serde_json::from_str(&frame).ok()?;
                        let limiter = match request {
                            PeerRequest::Signal { .. } | PeerRequest::Feedback { .. } => &mut signaling,
                            PeerRequest::Hello { .. } => return None,
                            _ => &mut controls,
                        };
                        if !limiter.check() { return None; }
                        auth.room.apply(&auth.id, request);
                    }
                    _ => return None,
                }
            }
        }
    }
}
