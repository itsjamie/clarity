//! Membership is checked inside each transaction. A socket proves a key once
//! but carries no role or cached group grants across requests.
mod activity;
mod device_codes;
mod file_socket;
pub(crate) mod invitation;
mod media_socket;
mod metadata;
mod peer_routes;
pub(crate) mod peer_socket;
mod roster;
mod screen_demand;
pub(crate) mod screen_socket;
pub mod snapshot;
mod store;
mod voice;
pub(crate) mod voice_proxy;
use device_codes::{DeviceCodes, Signer};
use roster::{Changes, Watch};
use voice::{Session, Voice};

use crate::{
    AppState,
    app::{AppError, validate_origin},
    client_ip::client_ip,
    gifs::Gifs,
    presence_ws::{authenticate, now_string},
    ws::{Heartbeat, HeartbeatTick},
};
use anyhow::Context;
use axum::{
    extract::{
        ConnectInfo, State, WebSocketUpgrade,
        ws::{Message, WebSocket},
    },
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use clarity_protocol::{
    ErrorCode, GroupCommand, GroupError, GroupReply, GroupRequest, GroupResponse, GroupResult,
    IDENTITY_CONTEXT_GROUPS, InvitationPreview, PROTOCOL_VERSION, PresenceServerMessage,
};
use std::{
    collections::HashMap,
    net::SocketAddr,
    path::Path,
    sync::{
        Arc, Mutex,
        atomic::{AtomicU64, Ordering::Relaxed},
    },
};
use tokio::sync::{mpsc, oneshot};

/// Standalone authenticated SFU check. No database or listener is opened.
pub async fn probe_voice(config: crate::AppConfig) -> anyhow::Result<()> {
    let turn = Arc::new(clarity_core::TurnCredentialService::new(config.turn));
    let voice = Voice::from_env(turn)?.context("Voice is disabled")?;
    anyhow::ensure!(
        voice.control_available().await,
        "Voice control check failed"
    );
    Ok(())
}

const TRANSFERS: usize = 4;

/// Compose files pass an unset variable as an empty one.
fn history_limit(value: Option<std::ffi::OsString>) -> anyhow::Result<usize> {
    let Some(value) = value.filter(|value| !value.is_empty()) else {
        return Ok(1000);
    };
    value
        .to_str()
        .and_then(|s| s.parse().ok())
        .context("Invalid GROUPS_HISTORY_LIMIT")
}

#[test]
fn an_empty_history_limit_uses_the_default() {
    assert_eq!(history_limit(None).unwrap(), 1000);
    assert_eq!(history_limit(Some("".into())).unwrap(), 1000);
    assert_eq!(history_limit(Some("25".into())).unwrap(), 25);
    assert!(history_limit(Some("many".into())).is_err());
}

#[derive(Default)]
struct Counters {
    rejected: AtomicU64,
    unavailable: AtomicU64,
    expiry_errors: AtomicU64,
    transfers_full: AtomicU64,
    rate_limited: AtomicU64,
}

#[derive(Clone)]
pub(crate) struct Groups {
    creator: [u8; 32],
    counters: Arc<Counters>,
    queue: mpsc::Sender<Job>,
    looks: Arc<tokio::sync::Semaphore>,
    transfers: Arc<tokio::sync::Semaphore>,
    transferring: file_socket::Accounts,
    media: media_socket::Transfers,
    online: Online,
    pub(crate) voice: Option<Voice>,
    pub(crate) gifs: Option<Gifs>,
}

/// Live presence sockets by verified signing key. Concurrent tabs hold
/// separate leases. No status or last-seen timestamp is written to disk.
#[derive(Clone, Default)]
pub(super) struct Online {
    changes: Changes,
    keys: Arc<Mutex<HashMap<[u8; 32], usize>>>,
    // Only the SQLite worker's per-command view carries voice locations.
    voice: HashMap<String, voice::Location>,
    alerts: Option<Arc<roster::Ticket>>,
}

struct Connection {
    online: Online,
    key: [u8; 32],
}

impl Online {
    fn enter(&self, key: [u8; 32]) -> impl Drop + use<> {
        let mut keys = self.keys.lock().expect("online keys");
        let count = keys.entry(key).or_default();
        *count += 1;
        if *count == 1 {
            self.changes.notify();
        }
        Connection {
            online: self.clone(),
            key,
        }
    }

    fn contains(&self, key: &[u8; 32]) -> bool {
        self.keys.lock().expect("online keys").contains_key(key)
    }
}

impl Drop for Connection {
    fn drop(&mut self) {
        let mut keys = self.online.keys.lock().expect("online keys");
        if let Some(count) = keys.get_mut(&self.key) {
            *count -= 1;
            if *count == 0 {
                keys.remove(&self.key);
                self.online.changes.notify();
            }
        }
    }
}

#[test]
fn online_status_ends_when_the_last_matching_socket_drops() {
    let online = Online::default();
    let first = online.enter([1; 32]);
    let second = online.enter([1; 32]);
    drop(first);
    assert!(online.contains(&[1; 32]));
    assert!(!online.contains(&[2; 32]));
    drop(second);
    assert!(!online.contains(&[1; 32]));
}

/// Groups whose jobs wait here for the test.
#[cfg(test)]
fn stalled(limit: usize) -> (Groups, mpsc::Receiver<Job>) {
    let (queue, jobs) = mpsc::channel(limit);
    let groups = Groups {
        creator: [0; 32],
        queue,
        counters: Arc::default(),
        looks: Arc::new(tokio::sync::Semaphore::new(roster::LOOKS)),
        transfers: Arc::new(tokio::sync::Semaphore::new(TRANSFERS)),
        transferring: Default::default(),
        media: media_socket::Transfers::new(0),
        online: Online::default(),
        voice: None,
        gifs: None,
    };
    (groups, jobs)
}

#[tokio::test]
async fn a_change_that_many_follow_leaves_room_in_the_queue() {
    let (groups, _jobs) = stalled(64);
    let session = Session::new();
    let look = |_| groups.look(&session, "private", [1; 32], None, None);
    tokio::select! {
        biased;
        _ = futures_util::future::join_all((0..100).map(look)) => panic!("nobody answers"),
        () = std::future::ready(()) => {}
    }
    assert_eq!(64 - groups.queue.capacity(), roster::LOOKS);
}

#[tokio::test]
async fn group_metrics_remain_available_when_the_worker_stalls_or_stops() {
    let (groups, mut jobs) = stalled(1);
    let session = Session::new();
    let list = || groups.execute(&session, "private", [1; 32], None, GroupCommand::List, None);
    let read = |name| {
        groups
            .metrics()
            .into_iter()
            .find(|(key, _)| *key == name)
            .unwrap()
            .1
    };
    let permit = groups.transfers.try_acquire().unwrap();
    groups.queue.try_send(Job::ExpireFiles).unwrap();
    assert!(matches!(list().await, Err(GroupError::Unavailable)));
    assert_eq!(read("group_queue_rejected_total"), 1);
    assert_eq!(read("group_queue_depth"), 1);
    assert_eq!(read("group_file_transfers"), 1);
    assert_eq!(read("group_worker_up"), 1);
    assert_eq!(read("group_voice_unconfirmed_evictions_total"), 0);
    drop(permit);
    jobs.recv().await.unwrap();
    let (reply, _) = tokio::join!(list(), async {
        let Job::Execute { response, .. } = jobs.recv().await.unwrap() else {
            panic!()
        };
        let _ = response.send(Err(GroupError::Unavailable));
    });
    assert!(matches!(reply, Err(GroupError::Unavailable)));
    assert_eq!(read("group_unavailable_total"), 1);
    assert_eq!(read("group_queue_depth"), 0);
    assert_eq!(read("group_file_transfers"), 0);
    drop(jobs);
    assert_eq!(read("group_worker_up"), 0);
    assert!(matches!(list().await, Err(GroupError::Unavailable)));
    assert_eq!(read("group_queue_rejected_total"), 2);
}

enum Job {
    Transfer {
        job: Box<store::files::Transfer>,
        response: oneshot::Sender<Result<store::files::ResultFrame, GroupError>>,
    },
    ExpireFiles,
    Preview {
        code: String,
        response: oneshot::Sender<Result<InvitationPreview, GroupError>>,
    },
    Media(media_socket::Step),
    Execute {
        session: Session,
        ticket: Option<Arc<roster::Ticket>>,
        code: String,
        acting_for: Option<String>,
        key: [u8; 32],
        command: Box<GroupCommand>,
        response: oneshot::Sender<Result<GroupReply, GroupError>>,
    },
    Shutdown,
}

impl Groups {
    // Never enqueue a database read to diagnose a blocked worker.
    pub(crate) fn metrics(&self) -> [(&'static str, u64); 24] {
        let limit = self.queue.max_capacity();
        let routes = self
            .voice
            .as_ref()
            .map(Voice::route_counts)
            .unwrap_or_default();
        let [gif_requests, gif_errors, gif_bytes] =
            self.gifs.as_ref().map_or([0; 3], Gifs::metrics);
        [
            (
                "group_rate_limited_total",
                self.counters.rate_limited.load(Relaxed),
            ),
            ("group_worker_up", u64::from(!self.queue.is_closed())),
            ("group_queue_capacity", limit as u64),
            ("group_queue_depth", (limit - self.queue.capacity()) as u64),
            (
                "group_queue_rejected_total",
                self.counters.rejected.load(Relaxed),
            ),
            (
                "group_unavailable_total",
                self.counters.unavailable.load(Relaxed),
            ),
            (
                "group_expiry_errors_total",
                self.counters.expiry_errors.load(Relaxed),
            ),
            (
                "group_file_transfers",
                (TRANSFERS - self.transfers.available_permits()) as u64,
            ),
            (
                "group_file_busy_total",
                self.counters.transfers_full.load(Relaxed),
            ),
            ("group_media_transfers", self.media.running()),
            ("group_media_busy_total", self.media.busy()),
            ("group_voice_enabled", u64::from(self.voice.is_some())),
            (
                "group_voice_unconfirmed_evictions_total",
                self.voice.as_ref().map_or(0, Voice::unconfirmed_evictions),
            ),
            (
                "group_voice_tasks",
                self.voice.as_ref().map_or(0, Voice::tasks),
            ),
            ("group_voice_peer_microphone_links", routes.peer_microphones),
            ("group_voice_peer_screen_links", routes.peer_screens),
            ("group_voice_requested_links", routes.requested),
            ("group_voice_capacity_links", routes.capacity),
            ("group_voice_sfu_microphone_sources", routes.sfu_microphones),
            ("group_voice_sfu_screen_sources", routes.sfu_screens),
            ("group_voice_legacy_seats", routes.legacy_seats),
            ("group_gif_requests_total", gif_requests),
            ("group_gif_errors_total", gif_errors),
            ("group_gif_cache_bytes", gif_bytes),
        ]
    }

    async fn submit<T>(
        &self,
        job: Job,
        result: oneshot::Receiver<Result<T, GroupError>>,
    ) -> Result<T, GroupError> {
        if self.queue.try_send(job).is_err() {
            self.counters.rejected.fetch_add(1, Relaxed);
            return Err(GroupError::Unavailable);
        }
        let reply = result.await.unwrap_or(Err(GroupError::Unavailable));
        if matches!(reply, Err(GroupError::Unavailable)) {
            self.counters.unavailable.fetch_add(1, Relaxed);
        }
        reply
    }

    /// The list for a socket that follows it. A change makes that due for all of
    /// them at once, so they take turns and leave room for what people do.
    async fn look(
        &self,
        session: &Session,
        code: &str,
        key: [u8; 32],
        acting_for: Option<String>,
        ticket: Option<&Arc<roster::Ticket>>,
    ) -> Result<GroupReply, GroupError> {
        let _turn = self.looks.acquire().await;
        self.execute(session, code, key, acting_for, GroupCommand::List, ticket)
            .await
    }

    pub(crate) fn connected(&self, public_key: &str) -> Option<impl Drop + use<>> {
        Some(
            self.online
                .enter(STANDARD.decode(public_key).ok()?.try_into().ok()?),
        )
    }

    pub(crate) fn from_env(
        presence: clarity_core::PresenceRegistry,
        turn: Arc<clarity_core::TurnCredentialService>,
    ) -> anyhow::Result<Option<Self>> {
        let Some(key) = std::env::var_os("GROUPS_CREATOR_KEY").filter(|s| !s.is_empty()) else {
            // Turning off management must not silently lift existing blocks.
            if let Some(path) = std::env::var_os("GROUPS_DB_PATH") {
                let path = Path::new(&path);
                if durable_path(path) && path.try_exists()? {
                    let blocks = store::Store::open(path)?.blocks()?;
                    presence
                        .initialize_blocks(blocks)
                        .map_err(|_| anyhow::anyhow!("Cannot initialize presence blocks"))?;
                }
            }
            return Ok(None);
        };
        let path = std::env::var_os("GROUPS_DB_PATH")
            .filter(|s| !s.is_empty())
            .context("Set GROUPS_DB_PATH to a persistent SQLite file")?;
        let key = creator_key(&key.to_string_lossy())?;
        let path = Path::new(&path);
        anyhow::ensure!(
            durable_path(path),
            "GROUPS_DB_PATH must be a persistent filesystem path"
        );
        let gifs = Gifs::new(&std::env::var_os("GROUPS_GIFS").unwrap_or_default())?;
        let groups = Self::open(path, key, presence, Voice::from_env(turn)?)?;
        Ok(Some(Self { gifs, ..groups }))
    }

    /// Whether people can send voice messages, which their browser records.
    pub(crate) fn takes_media(&self) -> bool {
        self.media.limits().is_some()
    }

    pub(crate) fn open(
        path: &Path,
        creator: [u8; 32],
        presence: clarity_core::PresenceRegistry,
        voice: Option<Voice>,
    ) -> anyhow::Result<Self> {
        let hub = voice.clone();
        let media = media_socket::total(std::env::var_os("GROUPS_MEDIA_MB"))?;
        let mut store = store::Store::open(path)?;
        store.configure_history(history_limit(std::env::var_os("GROUPS_HISTORY_LIMIT"))?)?;
        store.expire_files(time::OffsetDateTime::now_utc().unix_timestamp())?;
        store.drop_uploads()?;
        presence
            .initialize_blocks(store.blocks()?)
            .map_err(|_| anyhow::anyhow!("Cannot initialize presence blocks"))?;
        let runtime = tokio::runtime::Handle::current();
        let online = Online {
            changes: hub.as_ref().map(Voice::changes).unwrap_or_default(),
            ..Online::default()
        };
        let active = online.clone();
        let (queue, mut jobs) = mpsc::channel(64);
        let counters = Arc::new(Counters::default());
        let worker = counters.clone();
        let cleanup = queue.downgrade();
        runtime.spawn(async move {
            loop {
                tokio::time::sleep(std::time::Duration::from_secs(60)).await;
                let Some(queue) = cleanup.upgrade() else {
                    break;
                };
                if queue.send(Job::ExpireFiles).await.is_err() {
                    break;
                }
            }
        });
        std::thread::Builder::new()
            .name("groups-sqlite".into())
            .spawn(move || {
                let mut owners = roster::AlertOwners::default();
                let mut readers = activity::Readers::default();
                let mut codes = DeviceCodes::default();
                while let Some(job) = next_job(&mut jobs, &mut store, &worker) {
                    let (session, code, acting_for, key, command, response, ticket) = match job {
                        Job::Shutdown => break,
                        Job::ExpireFiles => {
                            if store
                                .expire_files(time::OffsetDateTime::now_utc().unix_timestamp())
                                .is_err()
                            {
                                worker.expiry_errors.fetch_add(1, Relaxed);
                                tracing::warn!("Attachment expiry failed");
                            }
                            continue;
                        }
                        Job::Preview { code, response } => {
                            let now = time::OffsetDateTime::now_utc().unix_timestamp();
                            let _ = response.send(store.preview(&code, now));
                            continue;
                        }
                        Job::Media(step) => {
                            let now = time::OffsetDateTime::now_utc().unix_timestamp();
                            if let Some(update) = step(&mut store, now) {
                                readers.tell(&update);
                                active.changes.notify();
                            }
                            continue;
                        }
                        Job::Transfer { job, response } => {
                            if !response.is_closed() {
                                let now = time::OffsetDateTime::now_utc().unix_timestamp();
                                let result = store.transfer(*job, now);
                                let _ = response.send(result.map(|(reply, bytes, update)| {
                                    if let Some(update) = update {
                                        readers.tell(&update);
                                        active.changes.notify();
                                    }
                                    (reply, bytes)
                                }));
                            }
                            continue;
                        }
                        Job::Execute {
                            session,
                            ticket,
                            code,
                            acting_for,
                            key,
                            command,
                            response,
                        } => (session, code, acting_for, key, command, response, ticket),
                    };
                    if !response.is_closed() {
                        let command = *command;
                        if matches!(command, GroupCommand::RefreshVoice) {
                            let result =
                                hub.as_ref().ok_or(GroupError::Unavailable).and_then(|v| {
                                    v.refresh(&store, &session, &key, acting_for.as_deref())
                                });
                            let _ = response.send(result);
                            continue;
                        }
                        if matches!(command, GroupCommand::JoinVoice { .. }) {
                            let result =
                                hub.as_ref().ok_or(GroupError::Unavailable).and_then(|v| {
                                    v.join(&store, session, key, acting_for, command, &runtime)
                                });
                            let _ = response.send(result);
                            continue;
                        }
                        let signer = Signer { key, acting_for };
                        if matches!(
                            command,
                            GroupCommand::IssueDeviceLink | GroupCommand::RedeemDeviceLink { .. }
                        ) {
                            let now = std::time::Instant::now();
                            let _ = response.send(codes.execute(&mut store, signer, command, now));
                            continue;
                        }
                        let command = if matches!(command, GroupCommand::LeaveVoice) {
                            if let Some(v) = &hub {
                                v.leave(&session)
                            }
                            GroupCommand::List
                        } else {
                            command
                        };
                        let check = !matches!(
                            command,
                            GroupCommand::List
                                | GroupCommand::History { .. }
                                | GroupCommand::SearchMessages { .. }
                                | GroupCommand::React { .. }
                                | GroupCommand::SetReaction { .. }
                                | GroupCommand::EditMessage { .. }
                                | GroupCommand::DeleteMessage { .. }
                                | GroupCommand::MarkRead { .. }
                                | GroupCommand::PostMessage { .. }
                                | GroupCommand::ListDevices
                                | GroupCommand::ListBlocks
                                | GroupCommand::SetProfile { .. }
                                | GroupCommand::SetNotifications { .. }
                                | GroupCommand::SetPresence { .. }
                        );
                        let notify = check
                            || matches!(
                                command,
                                GroupCommand::SetProfile { .. }
                                    | GroupCommand::SetNotifications { .. }
                                    | GroupCommand::SetPresence { .. }
                                    | GroupCommand::MarkRead { .. }
                            );
                        let now = time::OffsetDateTime::now_utc().unix_timestamp();
                        let result = store.execute_as(
                            &code,
                            &signer.key,
                            signer.acting_for.as_deref(),
                            command,
                            now,
                            &Online {
                                changes: active.changes.clone(),
                                keys: active.keys.clone(),
                                voice: hub.as_ref().map(Voice::roster).unwrap_or_default(),
                                alerts: ticket.clone(),
                            },
                        );
                        // Serialize policy changes with writes. A successful response
                        // means live sessions have also had their visibility updated.
                        let result = result.and_then(|mut commit| {
                            let account: [u8; 32] = match &signer.acting_for {
                                Some(root) => STANDARD
                                    .decode(root)
                                    .ok()
                                    .and_then(|bytes| bytes.try_into().ok())
                                    .ok_or(GroupError::Invalid)?,
                                None => signer.key,
                            };
                            if let Some(update) = &commit.update {
                                readers.tell(update);
                            }
                            // Only a successful, authorized List can claim the
                            // selected account. Use the full key for linked devices.
                            if let Some(ticket) = ticket {
                                if !owners.claim(account, &ticket, &active.changes) {
                                    return Err(GroupError::Conflict);
                                }
                            } else {
                                // A number would wake an alert socket, which reads no pages.
                                let codes = [clarity_protocol::code::encode(&account), code];
                                readers.number(&session, codes, &mut commit.reply);
                            }
                            if notify || commit.update.is_some() {
                                active.changes.notify();
                            }
                            if hub.is_some()
                                && let GroupReply::Snapshot { groups }
                                | GroupReply::InviteCreated { groups, .. } = &mut commit.reply
                            {
                                for group in groups.iter_mut().filter(|g| g.direct.is_none()) {
                                    group.voice_enabled = Some(true);
                                }
                            }
                            if check {
                                codes.revalidate(&store);
                            }
                            if let GroupReply::Devices { link, .. } = &mut commit.reply {
                                *link = codes.shown(&signer.account(), std::time::Instant::now());
                            }
                            if check && let Some(v) = &hub {
                                v.revalidate(&store);
                            }
                            if let Some(blocks) = commit.blocks {
                                runtime
                                    .block_on(presence.replace_blocks(blocks))
                                    .map_err(|_| GroupError::Unavailable)?;
                            }
                            Ok(commit.reply)
                        });
                        let _ = response.send(result);
                    }
                }
                drop(store);
            })?;
        Ok(Self {
            creator,
            queue,
            counters,
            looks: Arc::new(tokio::sync::Semaphore::new(roster::LOOKS)),
            transfers: Arc::new(tokio::sync::Semaphore::new(TRANSFERS)),
            transferring: Default::default(),
            media: media_socket::Transfers::new(media),
            online,
            voice,
            gifs: None,
        })
    }

    pub(crate) async fn shutdown(&self) {
        let _ = self.queue.send(Job::Shutdown).await;
        self.queue.closed().await;
        if let Some(v) = &self.voice {
            v.shutdown().await;
        }
    }

    async fn execute(
        &self,
        session: &Session,
        code: &str,
        key: [u8; 32],
        acting_for: Option<String>,
        command: GroupCommand,
        ticket: Option<&Arc<roster::Ticket>>,
    ) -> Result<GroupReply, GroupError> {
        if matches!(command, GroupCommand::Create { .. }) && key != self.creator {
            return Err(GroupError::Forbidden);
        }
        let (response, result) = oneshot::channel();
        let mut reply = self
            .submit(
                Job::Execute {
                    session: session.clone(),
                    ticket: ticket.cloned(),
                    code: code.to_owned(),
                    acting_for,
                    key,
                    command: Box::new(command),
                    response,
                },
                result,
            )
            .await?;
        if let GroupReply::Snapshot { groups } | GroupReply::InviteCreated { groups, .. } =
            &mut reply
        {
            // Archives too. Their messages can hold GIFs like any others.
            for group in groups {
                group.gifs = self.gifs.as_ref().map(|gifs| gifs.pass().to_owned());
                group.media = self.media.limits();
            }
        }
        Ok(reply)
    }
}

/// Every socket that follows its roster lists it again after a wake-up.
#[tokio::test]
async fn reading_and_repeating_wakes_nobody() {
    let (key, session) = ([1; 32], Session::new());
    let code = clarity_protocol::code::encode(&key);
    let presence = clarity_core::PresenceRegistry::new(Arc::new(clarity_core::SystemClock));
    let groups = Groups::open(Path::new(":memory:"), key, presence, None).unwrap();
    let run = async |command| {
        let before = groups.online.changes.revision();
        let reply = groups.execute(&session, &code, key, None, command, None);
        let reply = reply.await.unwrap();
        (reply, groups.online.changes.revision() != before)
    };
    let name = "Friends".into();
    let created = run(GroupCommand::Create { name }).await;
    let (GroupReply::Snapshot { groups: created }, true) = created else {
        panic!("a new group is news")
    };
    let mut channels = created[0].channels.iter();
    let text = channels.find(|c| c.unread.is_some()).unwrap();
    let (group_id, channel_id) = (created[0].id.clone(), text.id.clone());
    let post = GroupCommand::PostMessage {
        group_id: group_id.clone(),
        channel_id: channel_id.clone(),
        nonce: uuid::Uuid::new_v4().to_string(),
        body: "Friday".into(),
        reply_to: None,
    };
    let (GroupReply::Messages { messages, .. }, true) = run(post.clone()).await else {
        panic!("a new message is news")
    };
    let react = GroupCommand::React {
        group_id: group_id.clone(),
        channel_id: channel_id.clone(),
        message_id: messages[0].id.clone(),
        emoji: "\u{1f44d}".into(),
        active: true,
        before: None,
        query: None,
    };
    let history = GroupCommand::History {
        group_id,
        channel_id,
        before: None,
    };
    for (step, (command, wakes)) in [
        (GroupCommand::List, false),
        (post, false),
        (react.clone(), true),
        (react, false),
        (history, false),
    ]
    .into_iter()
    .enumerate()
    {
        assert_eq!(run(command).await.1, wakes, "step {step}");
    }
    groups.shutdown().await;
}

/// The device that may create groups. Whoever sets up the server copies this
/// by hand, so an error names the setting and says what belongs there.
fn creator_key(value: &str) -> anyhow::Result<[u8; 32]> {
    let key = STANDARD.decode(value.trim()).ok();
    key.and_then(|key| key.try_into().ok()).context(
        "GROUPS_CREATOR_KEY is not a public key. Copy it again from Clarity with \
         \"Copy public key\": 44 characters, the last one is \"=\"",
    )
}

#[test]
fn a_wrongly_copied_creator_key_names_the_setting() {
    let key = STANDARD.encode([7; 32]);
    assert_eq!(creator_key(&key).unwrap(), [7; 32]);
    assert_eq!(creator_key(&format!(" {key}\r\n")).unwrap(), [7; 32]);
    for wrong in [key.trim_end_matches('='), &key[1..], "", "my key", "AAAA"] {
        let error = creator_key(wrong).unwrap_err().to_string();
        assert!(error.contains("GROUPS_CREATOR_KEY"), "{error}");
        assert!(error.contains("44 characters"), "{error}");
        assert!(wrong.is_empty() || !error.contains(wrong), "{error}");
    }
}

/// Before every job, one step of taking away media that has to go. Further
/// steps only while nobody waits, so a large deletion costs a chat message no
/// more than one step.
fn next_job(
    jobs: &mut mpsc::Receiver<Job>,
    store: &mut store::Store,
    counters: &Counters,
) -> Option<Job> {
    loop {
        match store.sweep_media(time::OffsetDateTime::now_utc().unix_timestamp()) {
            Ok(true) => match jobs.try_recv() {
                Err(mpsc::error::TryRecvError::Empty) => continue,
                job => return job.ok(),
            },
            Ok(false) => {}
            // Not logged, because this would repeat with every job.
            Err(_) => {
                counters.expiry_errors.fetch_add(1, Relaxed);
            }
        }
        return jobs.blocking_recv();
    }
}

fn durable_path(path: &Path) -> bool {
    !path.as_os_str().is_empty()
        && path != Path::new(":memory:")
        && !path.as_os_str().as_encoded_bytes().starts_with(b"file:")
}

#[test]
fn deployment_requires_a_file_backed_database() {
    for path in [
        "",
        ":memory:",
        "file::memory:?cache=shared",
        "file:test?mode=memory",
    ] {
        assert!(!durable_path(Path::new(path)));
    }
    assert!(durable_path(Path::new("/data/groups.sqlite3")));
}

pub(crate) async fn upgrade(
    State(state): State<AppState>,
    ConnectInfo(remote): ConnectInfo<SocketAddr>,
    axum::extract::RawQuery(query): axum::extract::RawQuery,
    headers: HeaderMap,
    websocket: WebSocketUpgrade,
) -> Result<Response, AppError> {
    validate_origin(&state.config, &headers)?;
    let ip = client_ip(remote, &headers, state.config.trusted_proxy_hops).to_string();
    if !state.rate_limits.check(
        "groups-connect",
        &ip,
        state.config.websocket_connection_rate_limit,
    ) {
        return Err(AppError::new(
            StatusCode::TOO_MANY_REQUESTS,
            ErrorCode::RateLimited,
            "Too many group connections.",
        ));
    }
    let transfer = query.as_deref() == Some("transfer=1");
    let (watch, archives) = match query.as_deref() {
        Some("watch=roster&archives=1")
            if headers.get("x-clarity-alerts").is_some_and(|v| v == "1") =>
        {
            (Watch::Alerts, true)
        }
        Some("watch=roster&archives=1") => (Watch::Waiting, true),
        Some("watch=roster") => (Watch::Waiting, false),
        Some("archives=1") => (Watch::Disabled, true),
        _ => (Watch::Disabled, false),
    };
    let handshake = state.sockets.reserve(true)?;
    // Leave room for JSON escaping and command metadata around a 3 KiB body.
    let size = state.config.websocket_max_message_bytes.min(8 * 1024);
    Ok(websocket
        .max_message_size(size)
        .max_frame_size(size)
        .on_upgrade(move |socket| async move {
            tokio::select! {
                _ = state.lifecycle.stopping() => {},
                _ = serve(socket, &state, handshake, ip, watch, archives,transfer) => {},
            }
        })
        .into_response())
}

async fn send(
    socket: &mut WebSocket,
    value: impl serde::Serialize,
    timeout: std::time::Duration,
) -> Option<()> {
    let frame = Message::Text(serde_json::to_string(&value).ok()?.into());
    tokio::time::timeout(timeout, socket.send(frame))
        .await
        .ok()?
        .ok()
}

// Older DM clients reject unknown DirectState variants. Project before
// hashing as well as sending, so archive changes never trigger legacy pushes.
fn project_archives(groups: &mut Vec<clarity_protocol::GroupSnapshot>, archives: bool) {
    if !archives {
        groups.retain(|g| {
            !g.direct
                .as_ref()
                .is_some_and(|d| d.state == clarity_protocol::DirectState::Archived)
        });
    }
}

async fn serve(
    mut socket: WebSocket,
    state: &AppState,
    handshake: crate::limits::Handshake,
    ip: String,
    mut watch: Watch,
    archives: bool,
    transfer: bool,
) -> Option<()> {
    let groups = state.groups.as_ref()?;
    let config = &state.config;
    let timeout = config.websocket_heartbeat_timeout;
    let nonce = clarity_core::new_challenge();
    send(
        &mut socket,
        PresenceServerMessage::Challenge {
            protocol_version: PROTOCOL_VERSION,
            server_timestamp: now_string(),
            nonce: nonce.clone(),
        },
        timeout,
    )
    .await?;
    let (code, public_key) = authenticate(
        &mut socket,
        &nonce,
        &config.identity_hosts(),
        IDENTITY_CONTEXT_GROUPS,
        config.websocket_auth_timeout,
    )
    .await
    .ok()?;
    let key = STANDARD.decode(public_key).ok()?.try_into().ok()?;
    let _permits = handshake.authenticated();
    send(
        &mut socket,
        PresenceServerMessage::Ready {
            protocol_version: PROTOCOL_VERSION,
            server_timestamp: now_string(),
            code: code.clone(),
        },
        timeout,
    )
    .await?;

    if transfer {
        return file_socket::serve(socket, groups, state, &ip, key).await;
    }
    let session = Session::new();
    let _guard = session.end.clone().drop_guard();
    let ticket = matches!(watch, Watch::Alerts).then(|| Arc::new(roster::Ticket::default()));
    let interval = config.websocket_heartbeat_interval;
    let mut ping = tokio::time::interval_at(tokio::time::Instant::now() + interval, interval);
    ping.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    let mut heartbeat = Heartbeat::Idle;
    let mut commands = crate::rate_limit::SessionRateLimiter::per_minute(config.signal_rate_limit);
    let changes = &groups.online.changes;
    let mut news = changes.news();
    let mut rested = tokio::time::Instant::now();
    loop {
        let deadline = match &heartbeat {
            Heartbeat::Idle => None,
            Heartbeat::AwaitingPong { deadline, .. } => Some(*deadline),
        };
        let frame = tokio::select! {
            biased;
            _ = session.end.cancelled() => {
                // A policy eviction is terminal, unlike a dropped transport.
                let frame = axum::extract::ws::CloseFrame {
                    code: 4003,
                    reason: "Access changed".into(),
                };
                let _ = tokio::time::timeout(timeout, socket.send(Message::Close(Some(frame)))).await;
                return None;
            }
            _ = async {
                if let Some(at) = deadline {tokio::time::sleep_until(at.into()).await}
                else { std::future::pending::<()>().await }
            } => {
                state.metrics.heartbeat_timeout();
                return None;
            },
            _ = ping.tick() => {
                match heartbeat.on_tick(std::time::Instant::now(), timeout) {
                    HeartbeatTick::Ping(nonce) => {
                        tokio::time::timeout(timeout, socket.send(Message::Ping(nonce.into()))).await.ok()?.ok()?;
                    }
                    HeartbeatTick::Waiting => {}
                    HeartbeatTick::TimedOut => {
                        state.metrics.heartbeat_timeout();
                        return None;
                    }
                }
                continue;
            },
            next = socket.recv() => next?.ok()?,
            _ = watch.outdated(&mut news, rested) => {
                rested = tokio::time::Instant::now() + roster::REST;
                let current = changes.revision();
                let Watch::Following { ref account, .. } = watch else { continue };
                let until = deadline.map(tokio::time::Instant::from_std)
                    .unwrap_or_else(|| tokio::time::Instant::now() + timeout);
                let read = groups.look(&session, &code, key, account.clone(), ticket.as_ref());
                let reply = tokio::time::timeout_at(until, read).await.ok()?;
                match reply {
                    Ok(GroupReply::Snapshot { mut groups }) => {
                        project_archives(&mut groups, archives);
                        let now = std::time::Instant::now();
                        if watch.changed(&groups, current, now) && !session.end.is_cancelled() {
                            let result = GroupResult::Ok { reply: GroupReply::Snapshot { groups } };
                            let frame = GroupResponse { request_id: 0, result, can_create_group: None, links: None };
                            tokio::time::timeout_at(until, send(&mut socket, frame, timeout)).await.ok()??;
                        }
                    }
                    Err(GroupError::Conflict) if ticket.is_some() => {
                        watch.standby(account.clone(), current);
                    }
                    Err(GroupError::Unavailable) => {} // retry after the rest
                    _ => session.end.cancel(),
                }
                continue;
            }
        };
        let text = match frame {
            Message::Text(text) => text,
            Message::Ping(_) => continue,
            Message::Pong(bytes) => {
                if let Ok(nonce) = std::str::from_utf8(&bytes) {
                    heartbeat.on_pong(nonce);
                }
                continue;
            }
            _ => return None,
        };
        let request: GroupRequest = serde_json::from_str(&text).ok()?;
        if ticket.is_some()
            && (!matches!(watch, Watch::Alerts) || !matches!(request.command, GroupCommand::List))
        {
            return None;
        }
        // A queued database command and a backpressured response share
        // the outstanding pong deadline. Dropping the future also closes
        // its oneshot so the worker can skip commands still in the queue.
        let command_deadline = deadline
            .map(tokio::time::Instant::from_std)
            .unwrap_or_else(|| tokio::time::Instant::now() + timeout);
        if request.request_id == 0 && !matches!(watch, Watch::Disabled) {
            return None;
        }
        let respond = async {
            let revision = changes.revision();
            let selected = request.acting_for.clone();
            let can_create_group = Some(selected.is_none() && key == groups.creator);
            let marking = matches!(request.command, GroupCommand::MarkRead { .. });
            let mut result = if commands.check()
                && state
                    .rate_limits
                    .check("group-commands", &ip, config.group_command_rate_limit)
                && (!matches!(
                    request.command,
                    GroupCommand::Recover { .. } | GroupCommand::RedeemDeviceLink { .. }
                ) || state
                    .rate_limits
                    .check("group-recovery", &ip, config.auth_rate_limit))
            {
                groups
                    .execute(
                        &session,
                        &code,
                        key,
                        request.acting_for,
                        request.command,
                        ticket.as_ref(),
                    )
                    .await
            } else {
                groups.counters.rate_limited.fetch_add(1, Relaxed);
                Err(GroupError::RateLimited)
            };
            if let Ok(GroupReply::Snapshot { groups } | GroupReply::InviteCreated { groups, .. }) =
                &mut result
            {
                project_archives(groups, archives);
            }
            if ticket.is_some() && matches!(result, Err(GroupError::Conflict)) {
                watch.standby(selected, revision);
            } else {
                watch.observe(selected, result.as_ref().ok(), revision);
            }
            if marking && matches!(result, Ok(GroupReply::Messages { .. })) {
                watch.marked_read();
            }
            let result = match result {
                Ok(reply) => GroupResult::Ok { reply },
                Err(error) => GroupResult::Error { error },
            };
            send(
                &mut socket,
                GroupResponse {
                    request_id: request.request_id,
                    can_create_group,
                    links: Some(true),
                    result,
                },
                timeout,
            )
            .await
        };
        tokio::select! {
            biased;
            _ = session.end.cancelled() => continue,
            _ = tokio::time::sleep_until(command_deadline) => {
                if deadline.is_some() {state.metrics.heartbeat_timeout();}
                return None;
            }
            sent = respond => sent?,
        };
    }
}
