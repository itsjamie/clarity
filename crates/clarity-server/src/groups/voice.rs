//! Private LiveKit admission. Only the SQLite worker grants or changes
//! membership. The proxy consumes an issued ticket exactly once.
use super::peer_routes::RouteCounts;
use super::peer_socket::{Access, Connection, MediaRoom, Viewer};
use super::store::Store;
use anyhow::Context;
use base64::{Engine as _, engine::general_purpose::URL_SAFE_NO_PAD as B64};
use clarity_core::TurnCredentialService;
use clarity_protocol::{GroupCommand, GroupError, GroupReply, code};
use hmac::{Hmac, Mac};
use secrecy::{ExposeSecret, SecretString};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::HashMap,
    net::SocketAddr,
    sync::atomic::{AtomicU64, Ordering::Relaxed},
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
use tokio::sync::Semaphore;
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

#[derive(Clone)]
pub(super) struct Session {
    pub(super) id: Uuid,
    pub(super) end: CancellationToken,
}
impl Session {
    pub(super) fn new() -> Self {
        Self {
            id: Uuid::new_v4(),
            end: CancellationToken::new(),
        }
    }
}

/// Issued tickets accept one matching upgrade before expiry. Connected is
/// terminal until removal. A mismatch leaves the ticket unchanged.
/// Issuance selects and reserves a room under one seats lock. Cleanup
/// cannot retire the last seat and leave a pending grant in its old room.
enum Admission {
    Issued { digest: [u8; 32], until: Instant },
    Connected,
}
impl Admission {
    fn claim(&mut self, hash: &[u8; 32], now: Instant) -> bool {
        if matches!(self, Self::Issued { digest, until } if digest == hash && now < *until) {
            *self = Self::Connected;
            true
        } else {
            false
        }
    }
}
#[derive(Clone)]
pub(super) struct Location {
    pub(super) signer: [u8; 32],
    pub(super) group: String,
    pub(super) channel: String,
}

struct Seat {
    ticket: Admission,
    access: Access,
    media: MediaRoom,
    session: Session,
    stop: CancellationToken,
    signer: [u8; 32],
    acting_for: Option<String>,
    codes: [String; 2],
    command: GroupCommand,
    room: String,
}
impl Seat {
    fn location(&self) -> Option<(String, Location)> {
        let GroupCommand::JoinVoice {
            group_id,
            channel_id,
        } = &self.command
        else {
            return None;
        };
        (self.active() && matches!(self.ticket, Admission::Connected)).then(|| {
            (
                self.codes[0].clone(),
                Location {
                    signer: self.signer,
                    group: group_id.clone(),
                    channel: channel_id.clone(),
                },
            )
        })
    }
    fn active(&self) -> bool {
        !self.session.end.is_cancelled() && !self.stop.is_cancelled()
    }
    fn allowed(&self, store: &Store) -> bool {
        store
            .voice_member(&self.signer, self.acting_for.as_deref(), &self.command)
            .as_ref()
            == Ok(&self.codes[0])
    }
    fn conflicts(&self, other: &Self, blocks: &[(String, String)]) -> bool {
        self.room == other.room
            && blocks.iter().any(|(a, b)| {
                (self.codes.contains(a) && other.codes.contains(b))
                    || (self.codes.contains(b) && other.codes.contains(a))
            })
    }
}
#[derive(Clone)]
pub(crate) struct Voice(Arc<Inner>);
struct Inner {
    changes: super::Changes,
    addr: SocketAddr,
    key: String,
    secret: SecretString,
    turn: Arc<TurnCredentialService>,

    seats: Mutex<HashMap<Uuid, Seat>>,
    budget: Arc<Semaphore>,
    unconfirmed_evictions: AtomicU64,
    client: reqwest::Client,
}

const TASK_BUDGET: usize = 128;
impl Voice {
    pub(super) fn unconfirmed_evictions(&self) -> u64 {
        self.0.unconfirmed_evictions.load(Relaxed)
    }

    pub(super) fn tasks(&self) -> u64 {
        (TASK_BUDGET - self.0.budget.available_permits()) as u64
    }

    pub(super) fn route_counts(&self) -> RouteCounts {
        // Every seat in a room shares its plan. Snapshot the distinct rooms
        // and release the admission lock before examining any routes.
        let rooms: HashMap<_, _> = self
            .0
            .seats
            .lock()
            .expect("voice seats")
            .values()
            .filter(|seat| seat.active() && matches!(seat.ticket, Admission::Connected))
            .map(|seat| (seat.room.clone(), seat.media.clone()))
            .collect();
        let mut counts = RouteCounts::default();
        for room in rooms.values() {
            room.count_into(&mut counts);
        }
        counts
    }

    pub(super) fn changes(&self) -> super::Changes {
        self.0.changes.clone()
    }
    pub(super) fn roster(&self) -> HashMap<String, Location> {
        self.0
            .seats
            .lock()
            .expect("voice seats")
            .values()
            .filter_map(Seat::location)
            .collect()
    }

    pub(super) fn from_env(turn: Arc<TurnCredentialService>) -> anyhow::Result<Option<Self>> {
        let Some(raw) = std::env::var_os("VOICE_ADDRESS").filter(|s| !s.is_empty()) else {
            return Ok(None);
        };
        let addr = raw.to_str().context("Invalid VOICE_ADDRESS")?.parse()?;
        Self::new(
            addr,
            std::env::var("VOICE_API_KEY")?,
            std::env::var("VOICE_API_SECRET")?,
            turn,
        )
        .map(Some)
    }
    pub(super) fn new(
        addr: SocketAddr,
        key: String,
        secret: String,
        turn: Arc<TurnCredentialService>,
    ) -> anyhow::Result<Self> {
        anyhow::ensure!(
            addr.ip().is_loopback() && addr.port() != 0,
            "Voice signaling must be private on loopback"
        );
        anyhow::ensure!(
            !key.is_empty() && secret.len() >= 32,
            "Invalid voice credentials"
        );
        Ok(Self(Arc::new(Inner {
            changes: Default::default(),
            addr,
            key,
            secret: secret.into(),
            turn,

            seats: Mutex::default(),
            budget: Arc::new(Semaphore::new(TASK_BUDGET)),
            unconfirmed_evictions: AtomicU64::new(0),
            // Plain HTTP on loopback, so no certificates are loaded.
            client: reqwest::Client::builder()
                .tls_built_in_root_certs(false)
                .no_proxy()
                .redirect(reqwest::redirect::Policy::none())
                .timeout(Duration::from_millis(650))
                .build()?,
        })))
    }
    pub(super) fn address(&self) -> SocketAddr {
        self.0.addr
    }
    fn sign(&self, mut claims: Value) -> String {
        claims["iss"] = json!(self.0.key);
        claims["exp"] = json!(time::OffsetDateTime::now_utc().unix_timestamp() + 30);
        let body = format!(
            "{}.{}",
            B64.encode(br#"{"alg":"HS256","typ":"JWT"}"#),
            B64.encode(claims.to_string())
        );
        let mut mac = Hmac::<Sha256>::new_from_slice(self.0.secret.expose_secret().as_bytes())
            .expect("HMAC key");
        mac.update(body.as_bytes());
        format!("{body}.{}", B64.encode(mac.finalize().into_bytes()))
    }
    // Filter to an unused random name. Never fetch or log the live room list.
    // The shared client disables proxies and redirects and bounds the whole RPC.
    pub(crate) async fn control_available(&self) -> bool {
        let token = self.sign(json!({"video":{"roomList":true}}));
        let Ok(mut response) = self
            .0
            .client
            .post(format!(
                "http://{}/twirp/livekit.RoomService/ListRooms",
                self.address()
            ))
            .bearer_auth(token)
            .json(&json!({"names":[Uuid::new_v4().to_string()]}))
            .send()
            .await
        else {
            return false;
        };
        if response.status() != reqwest::StatusCode::OK {
            return false;
        }
        let mut body = Vec::new();
        loop {
            match response.chunk().await {
                Ok(Some(chunk)) if body.len() + chunk.len() <= 1024 => {
                    body.extend_from_slice(&chunk)
                }
                Ok(None) => break,
                _ => return false,
            }
        }
        serde_json::from_slice::<Value>(&body)
            .is_ok_and(|v| v == json!({"rooms":[]}) || v == json!({}))
    }

    pub(super) fn attach<T>(
        &self,
        ticket: &str,
        claim: impl Fn(
            &mut Access,
            &[u8; 32],
            &CancellationToken,
        ) -> Option<tokio::sync::mpsc::Receiver<T>>,
    ) -> Option<Connection<T>> {
        let digest = Sha256::digest(ticket).into();
        let mut seats = self.0.seats.lock().expect("voice seats");
        seats.iter_mut().find_map(|(id, seat)| {
            if !seat.active()
                || !matches!(seat.ticket, Admission::Issued { until, .. } if Instant::now() < until)
            {
                return None;
            }
            let rx = claim(&mut seat.access, &digest, &seat.stop)?;
            Some(Connection {
                id: id.to_string(),
                room: seat.media.clone(),
                stop: seat.stop.clone(),
                rx,
            })
        })
    }

    pub(super) fn authorize(&self, token: &str) -> Option<(CancellationToken, Viewer)> {
        let hash = Sha256::digest(token).into();
        let mut seats = self.0.seats.lock().expect("voice seats");
        seats.iter_mut().find_map(|(id, s)| {
            if !s.active() || !s.ticket.claim(&hash, Instant::now()) {
                return None;
            }
            let viewer = s.media.enter(*id, &mut s.access)?;
            self.0.changes.notify();
            Some((s.stop.clone(), viewer))
        })
    }
    fn credentials(&self, id: Uuid) -> Result<clarity_protocol::IceConfiguration, GroupError> {
        self.0
            .turn
            .issue(&id.to_string(), time::OffsetDateTime::now_utc())
            .map_err(|_| GroupError::Unavailable)
    }
    // Only a consumed grant on this exact socket can renew. Recheck the
    // signer, selected account, channel and membership on the SQLite worker.
    pub(super) fn refresh(
        &self,
        store: &Store,
        session: &Session,
        signer: &[u8; 32],
        acting_for: Option<&str>,
    ) -> Result<GroupReply, GroupError> {
        let seats = self.0.seats.lock().expect("voice seats");
        let (id, _) = seats
            .iter()
            .find(|(_, seat)| {
                seat.session.id == session.id
                    && seat.active()
                    && matches!(seat.ticket, Admission::Connected)
                    && &seat.signer == signer
                    && seat.acting_for.as_deref() == acting_for
                    && seat.allowed(store)
            })
            .ok_or(GroupError::Forbidden)?;
        Ok(GroupReply::VoiceRefreshed {
            ice: self.credentials(*id)?,
            server_timestamp: crate::presence_ws::now_string(),
        })
    }
    pub(super) fn leave(&self, session: &Session) {
        self.0.seats.lock().expect("voice seats").retain(|_, s| {
            if s.session.id == session.id {
                s.stop.cancel();
                matches!(s.ticket, Admission::Connected)
            } else {
                true
            }
        });
    }
    pub(super) fn revalidate(&self, store: &Store) {
        let mut seats = self.0.seats.lock().expect("voice seats");
        if seats.is_empty() {
            return;
        }
        let blocks = store.blocks().ok();
        // Both sides of a new block must observe the same occupancy,
        // regardless of which session is cancelled first.
        let active: Vec<_> = seats.values().filter(|s| s.active()).collect();
        for seat in &active {
            if !seat.allowed(store)
                || blocks.as_ref().is_none_or(|list| {
                    active
                        .iter()
                        .any(|s| s.session.id != seat.session.id && seat.conflicts(s, list))
                })
            {
                seat.session.end.cancel();
                seat.stop.cancel();
            }
        }
        seats.retain(|_, s| s.active() || matches!(s.ticket, Admission::Connected));
    }
    pub(super) fn join(
        &self,
        store: &Store,
        session: Session,
        signer: [u8; 32],
        acting_for: Option<String>,
        command: GroupCommand,
        rt: &tokio::runtime::Handle,
    ) -> Result<GroupReply, GroupError> {
        self.leave(&session);
        let account = store.voice_member(&signer, acting_for.as_deref(), &command)?;
        let GroupCommand::JoinVoice {
            group_id,
            channel_id,
        } = &command
        else {
            return Err(GroupError::Invalid);
        };
        let id = Uuid::new_v4();
        let ice = self.credentials(id)?;
        let blocks = store.blocks().map_err(|_| GroupError::Unavailable)?;
        let permit = self
            .0
            .budget
            .clone()
            .try_acquire_owned()
            .map_err(|_| GroupError::LimitReached)?;
        // Cleanup runs concurrently with the serial database worker. Keep
        // the lock through insertion so an eviction cannot finish and erase
        // the last evidence of a retired room while signing the ticket.
        let mut seats = self.0.seats.lock().expect("voice seats");
        let (room, media) = {
            let live = seats.values().find(|s| s.active() && s.command == command);
            match live {
                Some(s) if seats.values().any(|x| x.room == s.room && !x.active()) => {
                    return Err(GroupError::Unavailable);
                }
                Some(s) => (s.room.clone(), s.media.clone()),
                None => (Uuid::new_v4().to_string(), MediaRoom::default()),
            }
        };
        let token = self.sign(json!({
            "sub": id.to_string(), "name": account,
            "video": {
                "roomJoin": true, "room": room, "canSubscribe": true,
                "canPublish": true, "canPublishSources": ["microphone", "screen_share", "screen_share_audio"],
                "canPublishData": false, "canUpdateOwnMetadata": false
            }
        }));
        let peer_ticket = Uuid::new_v4().to_string();
        let reply = GroupReply::VoiceJoined {
            // Both names refer to the same one-use credential. A caller
            // can claim only one protocol before RTC admission.
            peer_ticket: Some(peer_ticket.clone()),
            screen_ticket: Some(peer_ticket.clone()),
            ice: Some(ice),
            server_timestamp: Some(crate::presence_ws::now_string()),
            group_id: group_id.clone(),
            channel_id: channel_id.clone(),
            token: token.clone(),
        };
        let stop = CancellationToken::new();
        let until = Instant::now() + Duration::from_secs(30);
        let seat = Seat {
            access: Access::new(&peer_ticket),
            media: media.clone(),
            ticket: Admission::Issued {
                digest: Sha256::digest(token).into(),
                until,
            },
            session: session.clone(),
            stop: stop.clone(),
            signer,
            acting_for,
            codes: [account, code::encode(&signer)],
            room: room.clone(),
            command,
        };
        if session.end.is_cancelled()
            || seats
                .values()
                .any(|s| s.active() && s.conflicts(&seat, &blocks))
        {
            return Err(GroupError::Forbidden);
        }
        if seats
            .values()
            .any(|s| s.active() && s.codes[0] == seat.codes[0])
        {
            return Err(GroupError::Conflict);
        }
        if seats.len() >= 64 || seats.values().filter(|s| s.room == room).count() >= 10 {
            return Err(GroupError::LimitReached);
        }
        // A socket may have closed during signing.
        if seats.values().any(|s| s.room == room && !s.active()) {
            return Err(GroupError::Unavailable);
        }
        seats.insert(id, seat);
        drop(seats);
        let voice = self.clone();
        rt.spawn(async move {
            let _permit = permit;
            let expiry = async {
                tokio::time::sleep_until(until.into()).await;
                let connected = voice
                    .0
                    .seats
                    .lock()
                    .expect("voice seats")
                    .get(&id)
                    .is_some_and(|s| matches!(s.ticket, Admission::Connected));
                if connected {
                    std::future::pending::<()>().await;
                }
            };
            tokio::select! {
                _ = session.end.cancelled() => {},
                _ = stop.cancelled() => {},
                _ = expiry => {},
            }
            stop.cancel();
            let claimed = voice
                .0
                .seats
                .lock()
                .expect("voice seats")
                .get(&id)
                .is_some_and(|s| matches!(s.ticket, Admission::Connected));
            if claimed {
                media.leave(id);
                voice.0.changes.notify();
            }
            let removed = !claimed || voice.remove(&room, id).await;
            let mut seats = voice.0.seats.lock().expect("voice seats");
            seats.remove(&id);
            if !removed {
                // One per claimed grant after all attempts, including peers
                // retired when the first failed eviction closes their room.
                voice.0.unconfirmed_evictions.fetch_add(1, Relaxed);
                for seat in seats.values().filter(|s| s.room == room) {
                    seat.stop.cancel();
                }
            }
        });
        Ok(reply)
    }
    pub(super) async fn shutdown(&self) {
        for seat in self.0.seats.lock().expect("voice seats").values() {
            seat.stop.cancel();
        }
        // The worker has stopped granting. All permits return after eviction.
        if tokio::time::timeout(
            Duration::from_secs(4),
            self.0.budget.acquire_many(TASK_BUDGET as u32),
        )
        .await
        .is_err()
        {
            tracing::warn!("Voice cleanup timed out");
        }
    }
    async fn remove(&self, room: &str, id: Uuid) -> bool {
        // A cancellation can race an in-flight upgrade. Retry absent participants
        // as well as transport failures. Identities are unique per admission.
        for delay in [0, 200, 850] {
            tokio::time::sleep(Duration::from_millis(delay)).await;
            let token = self.sign(json!({"video":{"roomAdmin":true,"room":room}}));
            let result = self
                .0
                .client
                .post(format!(
                    "http://{}/twirp/livekit.RoomService/RemoveParticipant",
                    self.address()
                ))
                .bearer_auth(token)
                .json(&json!({"room":room,"identity":id.to_string()}))
                .send()
                .await;
            if let Ok(response) = result {
                if response.status().is_success() {
                    return true;
                }
                // A graceful SDK departure can beat the RPC. Only trust
                // Twirp's explicit absence after the upgrade race window.
                if delay == 850
                    && response.status() == reqwest::StatusCode::NOT_FOUND
                    && response
                        .json::<Value>()
                        .await
                        .is_ok_and(|v| v["code"] == "not_found")
                {
                    return true;
                }
            }
        }
        tracing::warn!("Voice eviction could not be confirmed");
        false
    }
}

#[test]
fn only_the_first_matching_unexpired_ticket_connects() {
    let now = Instant::now();
    let mut ticket = Admission::Issued {
        digest: [1; 32],
        until: now + Duration::from_secs(1),
    };
    assert!(!ticket.claim(&[2; 32], now));
    assert!(ticket.claim(&[1; 32], now));
    assert!(!ticket.claim(&[1; 32], now));
    let mut expired = Admission::Issued {
        digest: [1; 32],
        until: now,
    };
    assert!(!expired.claim(&[1; 32], now));
}

#[tokio::test]
async fn control_probe_requires_authorization_and_an_empty_filtered_response() {
    use axum::{
        Json, Router,
        http::{HeaderMap, StatusCode},
        routing::post,
    };
    let turn = Arc::new(TurnCredentialService::new(clarity_core::TurnConfig {
        urls: Vec::new(),
        shared_secret: "test".to_owned().into(),
        credential_ttl: time::Duration::hours(1),
    }));
    for (status, response, expected) in [
        (StatusCode::OK, json!({"rooms":[]}), true),
        (StatusCode::UNAUTHORIZED, json!({}), false),
        (
            StatusCode::OK,
            json!({"rooms":[{"name":"unexpected"}]}),
            false,
        ),
        (StatusCode::OK, json!({"padding":"x".repeat(2048)}), false),
    ] {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let voice = Voice::new(
            listener.local_addr().unwrap(),
            "test".into(),
            "s".repeat(32),
            turn.clone(),
        )
        .unwrap();
        let route = post(
            move |headers: HeaderMap, Json(request): Json<Value>| async move {
                assert!(
                    headers["authorization"]
                        .to_str()
                        .unwrap()
                        .starts_with("Bearer ")
                );
                assert_eq!(request["names"].as_array().unwrap().len(), 1);
                assert!(Uuid::parse_str(request["names"][0].as_str().unwrap()).is_ok());
                (status, Json(response))
            },
        );
        let app = Router::new().route("/twirp/livekit.RoomService/ListRooms", route);
        // Serve one request at a time on a fresh listener.
        let task = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        assert_eq!(voice.control_available().await, expected);
        task.abort();
        let _ = task.await;
    }
}
