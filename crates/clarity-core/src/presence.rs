//! Friend presence: who among a person's mutually-added friends is online and
//! what they are sharing.
//!
//! A connection authenticates as an Ed25519 identity (see [`verify_identity`])
//! and subscribes to a set of friend codes — its contacts. The server reveals a
//! friend's presence to a subscriber only when the interest is **mutual**: both
//! must have added each other. This is what makes "trade codes once and you'll
//! see each other" hold, and it stops a one-sided subscriber from watching
//! someone who never added them back.
//!
//! Concurrency mirrors the room actor: a single task owns [`PresenceState`] and
//! processes [`PresenceCommand`]s serially, so the visibility bookkeeping needs
//! no locks. [`PresenceRegistry`] is the cheap, cloneable handle to it.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64;
use clarity_protocol::{
    ErrorCode, FriendPresence, HostedRoom, PROTOCOL_VERSION, PresenceServerMessage, SharedName,
    SharingState,
};
use rand::RngCore;
use time::OffsetDateTime;
use tokio::sync::{mpsc, oneshot, watch};
use tracing::debug;

use crate::clock::format_time;
use crate::{Audience, Clock};

/// Identifies one presence connection. A single identity may hold several (one
/// per device); it counts as online while any remain.
pub type SessionId = u64;

/// How long an unaccepted friend request stands. Adding a friend is something
/// both people do in the moment; an invite the other side has not answered
/// within this window ages out instead of waiting forever. The clients drop
/// their pending contact on the same clock, so the two sides agree to within
/// the sweep interval. Mutual interest — an accepted request — never expires.
pub const REQUEST_TTL: time::Duration = time::Duration::minutes(10);

/// How long a closed room's id is remembered, so that a hosting announcement
/// which lost the race to the room's close is still dropped. The race spans
/// one hop between two actors; this leaves a wide margin.
const CLOSED_ROOM_RETENTION: time::Duration = time::Duration::minutes(5);

/// One directed edge of standing interest: what `requester` listing `target`
/// as a contact currently means. Each subscribe reconciles it with the
/// reverse edge, so the two edges of a pair always agree on being mutual.
///
/// ```text
/// (none) ---- requester lists target, target does not ---> Requested { since: now }
/// (none) ---- requester lists target, target lists back -> Mutual (both edges)
/// Requested - target lists back -------------------------> Mutual (both edges)
/// Requested - REQUEST_TTL passes (the sweep) ------------> Lapsed
/// Mutual ---- target drops the requester ----------------> Lapsed (target's edge is gone)
/// Lapsed ---- target lists back -------------------------> Mutual (both edges)
/// any ------- requester drops target --------------------> (none)
/// ```
///
/// Only a `Requested` edge younger than [`REQUEST_TTL`] is a friend request,
/// and its reverse edge is always absent. A `Lapsed` edge stays for as long as
/// the requester keeps listing the target and never becomes a request again,
/// so an aged-out invite or an ended friendship cannot resurface when the
/// requester reconnects. Only dropping and re-adding the contact asks anew.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Edge {
    Requested { since: OffsetDateTime },
    Mutual { since: OffsetDateTime },
    Lapsed { since: OffsetDateTime },
}

impl Edge {
    /// The requester lists the target (again). `previous` is the edge it
    /// already had, if any; `reciprocated` is whether the target lists it
    /// back. Re-listing keeps the edge, and a request keeps its clock.
    fn listed(previous: Option<Self>, reciprocated: bool, now: OffsetDateTime) -> Self {
        match (previous, reciprocated) {
            (Some(mutual @ Self::Mutual { .. }), true) => mutual,
            (_, true) => Self::Mutual { since: now },
            (None, false) => Self::Requested { since: now },
            (Some(Self::Mutual { .. }), false) => Self::Lapsed { since: now },
            (Some(edge), false) => edge,
        }
    }

    /// The target listed the requester back: the pair is friends.
    fn reciprocated(self, now: OffsetDateTime) -> Self {
        match self {
            Self::Mutual { .. } => self,
            Self::Requested { .. } | Self::Lapsed { .. } => Self::Mutual { since: now },
        }
    }

    /// The target dropped the requester: a friendship lapses. It does not
    /// fall back to a request.
    fn unreciprocated(self, now: OffsetDateTime) -> Self {
        match self {
            Self::Mutual { .. } => Self::Lapsed { since: now },
            Self::Requested { .. } | Self::Lapsed { .. } => self,
        }
    }

    /// The sweep: an unanswered request lapses once [`REQUEST_TTL`] passes.
    fn aged(self, now: OffsetDateTime) -> Self {
        match self {
            Self::Requested { since } if now - since >= REQUEST_TTL => Self::Lapsed { since: now },
            edge => edge,
        }
    }

    /// Whether the edge shows the target a pending friend request at `now`.
    fn is_request(self, now: OffsetDateTime) -> bool {
        matches!(self, Self::Requested { since } if now - since < REQUEST_TTL)
    }

    const fn name(self) -> &'static str {
        match self {
            Self::Requested { .. } => "requested",
            Self::Mutual { .. } => "mutual",
            Self::Lapsed { .. } => "lapsed",
        }
    }
}

/// One presence connection. A failed enqueue invalidates the incremental
/// view. Wake only this reader to reconnect and request a fresh snapshot.
pub struct PresenceHandle {
    messages: mpsc::Sender<PresenceServerMessage>,
    invalidated: watch::Sender<()>,
}

impl PresenceHandle {
    pub fn new(messages: mpsc::Sender<PresenceServerMessage>) -> (Self, watch::Receiver<()>) {
        let (invalidated, listener) = watch::channel(());
        (
            Self {
                messages,
                invalidated,
            },
            listener,
        )
    }

    fn deliver(&self, message: PresenceServerMessage) {
        if self.messages.try_send(message).is_err() {
            self.invalidated.send_replace(());
        }
    }
}

#[derive(Debug, thiserror::Error)]
pub enum PresenceAuthError {
    #[error("the presence credentials were malformed")]
    Malformed,
    #[error("the presence signature did not verify")]
    BadSignature,
}

/// The presence actor has stopped and can no longer accept lifecycle changes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("presence service unavailable")]
pub struct PresenceUnavailable;

impl PresenceAuthError {
    pub fn code(&self) -> ErrorCode {
        ErrorCode::AuthenticationFailed
    }
}

/// A random challenge for a connecting client to sign, proving it holds the
/// private key behind the public key (and therefore the friend code) it claims.
pub fn new_challenge() -> String {
    let mut bytes = [0u8; 32];
    rand::rngs::OsRng.fill_bytes(&mut bytes);
    BASE64.encode(bytes)
}

/// Verifies a signature over `message` and returns the friend code derived
/// from the public key. The derivation — not the client — decides the code, so
/// a client cannot claim a code that is not its own.
pub fn verify_identity(
    public_key_b64: &str,
    signature_b64: &str,
    message: &str,
) -> Result<String, PresenceAuthError> {
    let public_key = BASE64
        .decode(public_key_b64)
        .map_err(|_| PresenceAuthError::Malformed)?;
    let signature = BASE64
        .decode(signature_b64)
        .map_err(|_| PresenceAuthError::Malformed)?;
    if public_key.len() != 32 {
        return Err(PresenceAuthError::Malformed);
    }
    ring::signature::UnparsedPublicKey::new(&ring::signature::ED25519, &public_key)
        .verify(message.as_bytes(), &signature)
        .map_err(|_| PresenceAuthError::BadSignature)?;
    Ok(clarity_protocol::code::encode(&public_key))
}

/// Verifies a domain-separated identity signature (see
/// [`clarity_protocol::identity_challenge_payload`]) against each host the
/// server answers to, returning the derived friend code on the first match.
/// The host set is the server's public base URL plus its allowed origins, so
/// a signature bound to another server's host never verifies here.
pub fn verify_identity_for_hosts(
    public_key_b64: &str,
    signature_b64: &str,
    context: &str,
    hosts: &[String],
    nonce: &str,
) -> Result<String, PresenceAuthError> {
    let mut outcome = Err(PresenceAuthError::BadSignature);
    for host in hosts {
        let payload = clarity_protocol::identity_challenge_payload(context, host, nonce);
        match verify_identity(public_key_b64, signature_b64, &payload) {
            Ok(code) => return Ok(code),
            Err(error @ PresenceAuthError::Malformed) => return Err(error),
            Err(error) => outcome = Err(error),
        }
    }
    outcome
}

/// A room that somebody has open, and which of their friends are told.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Hosting {
    pub room: HostedRoom,
    pub audience: Audience,
}

struct Session {
    code: String,
    outbound: PresenceHandle,
    subscriptions: HashSet<String>,
    hosting: Option<Hosting>,
}

/// The presence graph indexes sessions by identity and hosted room. Codes,
/// online-ness, and hosting are derived from the sessions on demand — a code is
/// online exactly while it has a session, which keeps multi-device correct
/// without extra bookkeeping. `last_seen` remembers when an identity's final
/// session dropped; it is in-memory only and lost on restart.
///
/// `standing` records standing interest: requester code → the codes it
/// subscribes to, each as an [`Edge`]. Unlike a session's subscriptions it
/// survives disconnects, so a friend request can still be shown when the
/// target connects after the requester left. Each subscribe replaces the
/// identity's whole entry with the union of its live sessions' sets, so a
/// contact removed while offline is withdrawn on the next connect — a
/// session-diff would let an entry from a dead session linger forever. A
/// request lapses after [`REQUEST_TTL`]; a friendship persists, and when one
/// side ends it the other side's edge lapses, so dropping a friend never
/// resurfaces their interest as a fresh invite, even after a reconnect. Like
/// `last_seen` it is lost on restart: every client resubscribes its full
/// contact set on connect, which restores friendships and requests, but a
/// lapsed edge comes back as a fresh request (telling the two apart would
/// need state the client keeps).
///
/// `names` holds what each identity calls itself, for its friends and for the
/// people it asked to be one. Nobody else is told. It lasts as long as the
/// identity is online or in the offline history, so that a friend who is away
/// and a request from somebody who left still have a name.
///
/// `closed_rooms` remembers rooms the room actors reported closed, so an
/// announcement that arrives after its room's close is dropped. Offline
/// history and closed rooms independently evict the oldest entries at
/// capacity. Forgetting an offline identity also withdraws its requests,
/// drops its name and lapses the other side of its friendships. Live sessions
/// are exempt.
pub struct PresenceState {
    history_limit: usize,
    offline_order: BTreeSet<(OffsetDateTime, String)>,
    closed_order: BTreeSet<(OffsetDateTime, String)>,
    sessions: HashMap<SessionId, Session>,
    by_code: HashMap<String, HashSet<SessionId>>,
    by_room: HashMap<String, HashSet<SessionId>>,
    names: HashMap<String, String>,
    last_seen: HashMap<String, OffsetDateTime>,
    standing: HashMap<String, HashMap<String, Edge>>,
    // Symmetric projection of durable directional blocks. Keep subscriptions
    // and request clocks intact while either side hides the relationship.
    hidden: HashMap<String, HashSet<String>>,
    closed_rooms: HashMap<String, OffsetDateTime>,
}

impl Default for PresenceState {
    fn default() -> Self {
        Self {
            history_limit: 4096,
            offline_order: BTreeSet::new(),
            closed_order: BTreeSet::new(),
            sessions: HashMap::new(),
            by_code: HashMap::new(),
            by_room: HashMap::new(),
            names: HashMap::new(),
            last_seen: HashMap::new(),
            standing: HashMap::new(),
            hidden: HashMap::new(),
            closed_rooms: HashMap::new(),
        }
    }
}

fn remove_index_entry(index: &mut HashMap<String, HashSet<SessionId>>, key: &str, id: SessionId) {
    if let Some(ids) = index.get_mut(key) {
        ids.remove(&id);
        if ids.is_empty() {
            index.remove(key);
        }
    }
}

impl PresenceState {
    fn sessions_for(&self, code: &str) -> impl Iterator<Item = &Session> {
        self.by_code
            .get(code)
            .into_iter()
            .flatten()
            .map(|id| &self.sessions[id])
    }
    pub fn new() -> Self {
        Self::default()
    }

    fn hidden(&self, a: &str, b: &str) -> bool {
        self.hidden.get(a).is_some_and(|peers| peers.contains(b))
    }

    fn replace_blocks(&mut self, blocks: Vec<(String, String)>, now: OffsetDateTime) {
        let mut hidden = HashMap::<String, HashSet<String>>::new();
        for (a, b) in blocks {
            hidden.entry(a.clone()).or_default().insert(b.clone());
            hidden.entry(b).or_default().insert(a);
        }
        let previous = std::mem::replace(&mut self.hidden, hidden);
        let empty = HashSet::new();
        for code in self.by_code.keys() {
            let old = previous.get(code).unwrap_or(&empty);
            let new = self.hidden.get(code).unwrap_or(&empty);
            if old == new {
                continue;
            }
            // Replace the whole cached view, including any stale last-seen
            // timestamps. Coalesce a batch into at most two frames per device.
            if old
                .symmetric_difference(new)
                .any(|peer| self.code_subscribes(code, peer))
            {
                let friends = self
                    .watchers_of(code)
                    .into_iter()
                    .map(|peer| self.presence_of(&peer, code, now))
                    .collect();
                self.send_to_code(code, snapshot(friends, now));
            }
            if old.symmetric_difference(new).any(|peer| {
                // A request past TTL can still be cached before the sweep.
                self.standing
                    .get(peer)
                    .and_then(|targets| targets.get(code))
                    .is_some_and(|edge| matches!(edge, Edge::Requested { .. }))
            }) {
                self.send_to_code(code, self.requests(code, now));
            }
        }
    }

    /// Registers a newly-authenticated connection. A fresh session has no
    /// subscriptions, so it reveals nothing and is revealed to no one until it
    /// subscribes; registration alone therefore notifies nobody.
    pub fn connect(&mut self, id: SessionId, code: String, outbound: PresenceHandle) {
        if let Some(previous) = self.sessions.get(&id) {
            remove_index_entry(&mut self.by_code, &previous.code, id);
            if let Some(hosting) = &previous.hosting {
                remove_index_entry(&mut self.by_room, &hosting.room.room_id, id);
            }
        }
        self.by_code.entry(code.clone()).or_default().insert(id);
        if let Some(at) = self.last_seen.remove(&code) {
            self.offline_order.remove(&(at, code.clone()));
        }
        self.sessions.insert(
            id,
            Session {
                code,
                outbound,
                subscriptions: HashSet::new(),
                hosting: None,
            },
        );
    }

    /// What this identity calls itself from now on, empty for no name. Friends
    /// who see it and people with an open request from it learn a change at
    /// once.
    pub fn rename(&mut self, id: SessionId, name: String, now: OffsetDateTime) {
        let Some(session) = self.sessions.get(&id) else {
            return;
        };
        let code = session.code.clone();
        if self.names.insert(code.clone(), name.clone()) == Some(name) {
            return;
        }
        self.notify_watchers(&code, now);
        let edges = self.standing.get(&code).into_iter().flatten();
        for (target, _) in edges.filter(|(_, edge)| edge.is_request(now)) {
            if *target != code && !self.hidden(&code, target) {
                self.send_to_code(target, self.requests(target, now));
            }
        }
    }

    /// Replaces a session's watch set. Sends the subscriber a snapshot of the
    /// friends now visible to it, and tells each friend whose mutual status with
    /// this identity changed. Also maintains the standing `wants` interest and
    /// keeps everyone's pending-request view current: the subscriber always gets
    /// its own `presence:requests` set, and each target this identity just added
    /// or withdrew from gets its recomputed set.
    pub fn subscribe(&mut self, id: SessionId, codes: Vec<String>, now: OffsetDateTime) {
        let Some(session) = self.sessions.get(&id) else {
            return;
        };
        let code = session.code.clone();
        let previously_visible = self.watchers_of(&code);
        let Some(session) = self.sessions.get_mut(&id) else {
            return;
        };
        session.subscriptions = codes.into_iter().collect();
        let now_visible = self.watchers_of(&code);

        // Standing interest becomes the union of this identity's LIVE
        // sessions' sets, not a diff against this session's previous set: a
        // diff can never withdraw an entry a dead session registered, so a
        // contact removed while offline would leave the target a phantom
        // request until the server restarted. The union keeps multi-device
        // correct (a device dropping a contact another live device still has
        // withdraws nothing), with one accepted wrinkle: a device
        // resubscribing while its sibling is offline narrows the identity's
        // standing set to what the live devices hold, until the sibling
        // reconnects and re-registers its own contacts.
        let union: HashSet<String> = self
            .sessions_for(&code)
            .flat_map(|session| session.subscriptions.iter().cloned())
            .collect();
        let mut old_standing = self.standing.remove(&code).unwrap_or_default();
        let added: Vec<String> = union
            .iter()
            .filter(|target| !old_standing.contains_key(*target))
            .cloned()
            .collect();
        let removed: Vec<String> = old_standing
            .keys()
            .filter(|target| !union.contains(*target))
            .cloned()
            .collect();
        // A dropped contact who still lists this identity keeps a lapsed
        // edge, not a request: unfriending must not invite them back.
        for target in removed.iter().filter(|target| **target != code) {
            self.change_edge(target, &code, |edge| edge.unreciprocated(now));
        }
        if !union.is_empty() {
            // A re-listed target keeps its edge, so a client reconnecting can
            // neither keep an unanswered invite alive past the TTL nor turn a
            // lapsed one back into a request; only a genuinely new add asks.
            let mut fresh: HashMap<String, Edge> = HashMap::with_capacity(union.len());
            for target in union {
                let reciprocated = target != code
                    && self
                        .standing
                        .get(&target)
                        .is_some_and(|edges| edges.contains_key(&code));
                let previous = old_standing.remove(&target);
                let edge = Edge::listed(previous, reciprocated, now);
                if previous.map(Edge::name) != Some(edge.name()) {
                    debug!(
                        from = previous.map_or("none", Edge::name),
                        to = edge.name(),
                        "friend edge changed"
                    );
                }
                if reciprocated {
                    self.change_edge(&target, &code, |edge| edge.reciprocated(now));
                }
                fresh.insert(target, edge);
            }
            self.standing.insert(code.clone(), fresh);
        }

        let friends: Vec<FriendPresence> = now_visible
            .iter()
            .map(|peer| self.presence_of(peer, &code, now))
            .collect();
        self.send_to_code(&code, snapshot(friends, now));
        self.send_to_code(&code, self.requests(&code, now));

        // Peers whose view of this identity changed: newly-mutual peers learn it
        // is here; no-longer-mutual peers see it drop away.
        for peer in now_visible.union(&previously_visible) {
            let presence = if self.mutual(&code, peer) {
                self.presence_of(&code, peer, now)
            } else {
                self.offline_presence(&code, now)
            };
            self.send_to_code(peer, update(presence, now));
        }

        // Targets this identity just added or withdrew from: their pending set
        // may have gained or lost this code, so push the recomputed set.
        for target in added.iter().chain(&removed) {
            if target != &code && !self.hidden(&code, target) {
                self.send_to_code(target, self.requests(target, now));
            }
        }
    }

    /// Rewrites the standing edge `requester → target`, if there is one.
    fn change_edge(&mut self, requester: &str, target: &str, change: impl FnOnce(Edge) -> Edge) {
        let Some(edge) = self
            .standing
            .get_mut(requester)
            .and_then(|edges| edges.get_mut(target))
        else {
            return;
        };
        let next = change(*edge);
        if next.name() != edge.name() {
            debug!(from = edge.name(), to = next.name(), "friend edge changed");
        }
        *edge = next;
    }

    /// Updates what this identity is sharing and tells its visible friends.
    pub fn announce(&mut self, id: SessionId, hosting: Option<Hosting>, now: OffsetDateTime) {
        let Some(session) = self.sessions.get_mut(&id) else {
            return;
        };
        // The verified announce and the room's close reach this actor along
        // different paths in no fixed order; a close that got here first
        // wins, so friends are never shown a room that has already ended.
        if let Some(previous) = &session.hosting {
            remove_index_entry(&mut self.by_room, &previous.room.room_id, id);
        }
        session.hosting =
            hosting.filter(|hosting| !self.closed_rooms.contains_key(&hosting.room.room_id));
        if let Some(hosting) = &session.hosting {
            self.by_room
                .entry(hosting.room.room_id.clone())
                .or_default()
                .insert(id);
        }
        let code = session.code.clone();
        self.notify_watchers(&code, now);
    }

    /// Drops a connection. If it was the identity's last, its friends see it go
    /// offline; otherwise they see its possibly-changed presence.
    pub fn disconnect(&mut self, id: SessionId, now: OffsetDateTime) {
        let Some(session) = self.sessions.remove(&id) else {
            return;
        };
        let code = session.code;
        remove_index_entry(&mut self.by_code, &code, id);
        if let Some(hosting) = &session.hosting {
            remove_index_entry(&mut self.by_room, &hosting.room.room_id, id);
        }
        if !self.online(&code) {
            self.last_seen.insert(code.clone(), now);
            self.offline_order.insert((now, code.clone()));
            if self.offline_order.len() > self.history_limit
                && let Some((_, oldest)) = self.offline_order.pop_first()
            {
                self.last_seen.remove(&oldest);
                self.names.remove(&oldest);
                for (target, edge) in self.standing.remove(&oldest).unwrap_or_default() {
                    self.change_edge(&target, &oldest, |reverse| reverse.unreciprocated(now));
                    if edge.is_request(now)
                        && self.online(&target)
                        && !self.hidden(&oldest, &target)
                    {
                        self.send_to_code(&target, self.requests(&target, now));
                    }
                }
            }
        }
        for peer in self.watchers_including(&code, &session.subscriptions) {
            let presence = if self.mutual(&code, &peer) {
                self.presence_of(&code, &peer, now)
            } else {
                self.offline_presence(&code, now)
            };
            self.send_to_code(&peer, update(presence, now));
        }
    }

    /// Applies an authoritative viewer-count and sharing-state change to every
    /// session hosting `room_id`, and tells the hosts' visible friends.
    pub fn room_updated(
        &mut self,
        room_id: &str,
        viewer_count: u32,
        sharing_state: SharingState,
        now: OffsetDateTime,
    ) {
        let mut hosts = HashSet::new();
        for id in self.by_room.get(room_id).into_iter().flatten() {
            let session = self.sessions.get_mut(id).expect("indexed host session");
            let hosting = session.hosting.as_mut().expect("indexed hosted room");
            hosting.room.viewer_count = viewer_count;
            hosting.room.sharing_state = sharing_state;
            hosts.insert(session.code.clone());
        }
        for code in hosts {
            self.notify_watchers(&code, now);
        }
    }

    /// Clears the hosting state of every session hosting `room_id` (the room
    /// closed or expired) and tells the hosts' visible friends. The room is
    /// remembered as closed for [`CLOSED_ROOM_RETENTION`], so an announcement
    /// for it that arrives late is dropped.
    pub fn room_closed(&mut self, room_id: &str, now: OffsetDateTime) {
        if let Some(at) = self.closed_rooms.insert(room_id.to_owned(), now) {
            self.closed_order.remove(&(at, room_id.to_owned()));
        }
        self.closed_order.insert((now, room_id.to_owned()));
        if self.closed_order.len() > self.history_limit
            && let Some((_, oldest)) = self.closed_order.pop_first()
        {
            self.closed_rooms.remove(&oldest);
        }
        let mut hosts = HashSet::new();
        for id in self.by_room.remove(room_id).into_iter().flatten() {
            let session = self.sessions.get_mut(&id).expect("indexed host session");
            session.hosting = None;
            hosts.insert(session.code.clone());
        }
        for code in hosts {
            self.notify_watchers(&code, now);
        }
    }

    fn notify_watchers(&self, code: &str, now: OffsetDateTime) {
        for peer in self.watchers_of(code) {
            self.send_to_code(&peer, update(self.presence_of(code, &peer, now), now));
        }
    }

    /// Codes that can currently see `code` — those mutually subscribed with it.
    fn watchers_of(&self, code: &str) -> HashSet<String> {
        self.sessions_for(code)
            .flat_map(|session| &session.subscriptions)
            .filter(|peer| {
                peer.as_str() != code
                    && !self.hidden(code, peer)
                    && self.code_subscribes(peer, code)
            })
            .cloned()
            .collect()
    }

    /// Watchers of `code`, plus peers that a now-removed session's subscriptions
    /// meant could see it — so a disconnect still reaches a peer this identity
    /// just stopped being mutual with.
    fn watchers_including(&self, code: &str, removed_subs: &HashSet<String>) -> HashSet<String> {
        let mut watchers = self.watchers_of(code);
        for peer in removed_subs {
            if peer != code && !self.hidden(code, peer) && self.code_subscribes(peer, code) {
                watchers.insert(peer.clone());
            }
        }
        watchers
    }

    fn mutual(&self, a: &str, b: &str) -> bool {
        self.code_subscribes(a, b) && self.code_subscribes(b, a)
    }

    fn code_subscribes(&self, code: &str, target: &str) -> bool {
        self.sessions_for(code)
            .any(|session| session.subscriptions.contains(target))
    }

    fn online(&self, code: &str) -> bool {
        self.by_code.contains_key(code)
    }

    /// The room `code` has open, if `friend` may hear of it.
    fn hosting_of(&self, code: &str, friend: &str) -> Option<HostedRoom> {
        self.sessions_for(code)
            .filter_map(|session| session.hosting.as_ref())
            .find(|hosting| hosting.audience.includes(friend))
            .map(|hosting| hosting.room.clone())
    }

    /// `code` as `friend` sees it.
    fn presence_of(&self, code: &str, friend: &str, now: OffsetDateTime) -> FriendPresence {
        FriendPresence {
            code: code.to_owned(),
            name: self.names.get(code).cloned(),
            online: self.online(code),
            hosting: self.hosting_of(code, friend),
            last_seen_seconds_ago: self.last_seen_seconds_ago(code, now),
        }
    }

    fn offline_presence(&self, code: &str, now: OffsetDateTime) -> FriendPresence {
        FriendPresence {
            code: code.to_owned(),
            name: self.names.get(code).cloned(),
            online: false,
            hosting: None,
            last_seen_seconds_ago: self.last_seen_seconds_ago(code, now),
        }
    }

    /// The codes whose edge to `code` is a live request — its pending friend
    /// requests. Judged on `standing` (not live sessions), so a request stands
    /// while the requester is offline and clears the moment `code` subscribes
    /// back, online or not. The scan over all standing entries is
    /// proportional to the identities with contacts, which the subscription
    /// cap keeps bounded. Sorted, so pushes are deterministic.
    fn requests_of(&self, code: &str, now: OffsetDateTime) -> Vec<String> {
        let mut codes: Vec<String> = self
            .standing
            .iter()
            .filter(|(requester, targets)| {
                requester.as_str() != code
                    && !self.hidden(code, requester)
                    && targets.get(code).is_some_and(|edge| edge.is_request(now))
            })
            .map(|(requester, _)| requester.clone())
            .collect();
        codes.sort();
        codes
    }

    /// The pending friend requests of `code`, with the names of the people
    /// who sent them.
    fn requests(&self, code: &str, now: OffsetDateTime) -> PresenceServerMessage {
        let codes = self.requests_of(code, now);
        let names = codes.iter().filter_map(|code| {
            let name = self.names.get(code).filter(|name| !name.is_empty())?;
            Some(SharedName {
                code: code.clone(),
                name: name.clone(),
            })
        });
        PresenceServerMessage::Requests {
            protocol_version: PROTOCOL_VERSION,
            server_timestamp: format_time(now),
            names: Some(names.collect()),
            codes,
        }
    }

    /// Lapses requests older than [`REQUEST_TTL`] and pushes the emptied
    /// request sets to affected targets that are online, so an invite whose
    /// sender never returned still disappears on time. A lapsed edge is kept
    /// while its requester still lists the target, so a later reconnect does
    /// not reissue the invite; friendships are left alone. Driven by the
    /// registry's periodic sweep; `requests_of` filters by age anyway, so the
    /// sweep only affects when the withdrawal becomes visible.
    pub fn expire_requests(&mut self, now: OffsetDateTime) {
        let mut affected: HashSet<String> = HashSet::new();
        for (requester, targets) in &mut self.standing {
            for (target, edge) in targets.iter_mut() {
                let next = edge.aged(now);
                if next != *edge {
                    debug!(from = edge.name(), to = next.name(), "friend edge changed");
                    *edge = next;
                    if !self
                        .hidden
                        .get(requester)
                        .is_some_and(|peers| peers.contains(target))
                    {
                        affected.insert(target.clone());
                    }
                }
            }
        }
        for target in affected {
            self.send_to_code(&target, self.requests(&target, now));
        }
    }

    /// Forgets closed rooms older than [`CLOSED_ROOM_RETENTION`]. Room ids are
    /// never reused, so a forgotten one cannot be announced validly again.
    pub fn forget_closed_rooms(&mut self, now: OffsetDateTime) {
        while self
            .closed_order
            .first()
            .is_some_and(|(at, _)| now - *at >= CLOSED_ROOM_RETENTION)
        {
            if let Some((_, oldest)) = self.closed_order.pop_first() {
                self.closed_rooms.remove(&oldest);
            }
        }
    }

    /// Seconds since the identity's last session dropped; `None` while online
    /// or when it has not been seen since the server started.
    fn last_seen_seconds_ago(&self, code: &str, now: OffsetDateTime) -> Option<u64> {
        if self.online(code) {
            return None;
        }
        self.last_seen
            .get(code)
            .map(|at| u64::try_from((now - *at).whole_seconds()).unwrap_or(0))
    }

    fn send_to_code(&self, code: &str, message: PresenceServerMessage) {
        for session in self.sessions_for(code) {
            session.outbound.deliver(message.clone());
        }
    }
}

fn snapshot(friends: Vec<FriendPresence>, now: OffsetDateTime) -> PresenceServerMessage {
    PresenceServerMessage::Snapshot {
        protocol_version: PROTOCOL_VERSION,
        server_timestamp: format_time(now),
        friends,
    }
}

fn update(friend: FriendPresence, now: OffsetDateTime) -> PresenceServerMessage {
    PresenceServerMessage::Update {
        protocol_version: PROTOCOL_VERSION,
        server_timestamp: format_time(now),
        friend,
    }
}

/// A command to the presence actor.
enum PresenceCommand {
    ReplaceBlocks {
        blocks: Vec<(String, String)>,
        applied: oneshot::Sender<()>,
    },
    Connect {
        id: SessionId,
        code: String,
        outbound: PresenceHandle,
    },
    Subscribe {
        id: SessionId,
        codes: Vec<String>,
        name: Option<String>,
    },
    Announce {
        id: SessionId,
        hosting: Option<Hosting>,
    },
    RoomUpdated {
        room_id: String,
        viewer_count: u32,
        sharing_state: SharingState,
    },
    RoomClosed {
        room_id: String,
    },
    Disconnect {
        id: SessionId,
    },
    /// The periodic sweep; see [`PresenceState::expire_requests`] and
    /// [`PresenceState::forget_closed_rooms`].
    Expire,
    Shutdown,
}

/// A cheap, cloneable handle to the presence actor.
#[derive(Clone)]
pub struct PresenceRegistry {
    commands: mpsc::Sender<PresenceCommand>,
    next_id: Arc<AtomicU64>,
}

impl PresenceRegistry {
    /// Queue startup policy before exposing the registry to any connections.
    /// FIFO ordering ensures that no client can observe an empty policy.
    pub fn initialize_blocks(
        &self,
        blocks: Vec<(String, String)>,
    ) -> Result<(), PresenceUnavailable> {
        let (applied, _) = oneshot::channel();
        self.commands
            .try_send(PresenceCommand::ReplaceBlocks { blocks, applied })
            .map_err(|_| PresenceUnavailable)
    }

    /// Replace the entire durable block projection and acknowledge only once
    /// the actor has applied it and queued affected clients' fresh views.
    pub async fn replace_blocks(
        &self,
        blocks: Vec<(String, String)>,
    ) -> Result<(), PresenceUnavailable> {
        let (applied, ready) = oneshot::channel();
        self.commands
            .send(PresenceCommand::ReplaceBlocks { blocks, applied })
            .await
            .map_err(|_| PresenceUnavailable)?;
        ready.await.map_err(|_| PresenceUnavailable)
    }

    pub fn new(clock: Arc<dyn Clock>) -> Self {
        Self::with_history_limit(clock, 4096)
    }

    pub fn with_history_limit(clock: Arc<dyn Clock>, history_limit: usize) -> Self {
        let (commands, receiver) = mpsc::channel(256);
        tokio::spawn(run_presence_actor(receiver, clock, history_limit));
        Self {
            commands,
            next_id: Arc::new(AtomicU64::new(1)),
        }
    }

    /// Registers a verified connection and returns its session id. The caller
    /// pairs this with [`disconnect`](Self::disconnect) on teardown.
    pub async fn connect(
        &self,
        code: String,
        outbound: PresenceHandle,
    ) -> Result<SessionId, PresenceUnavailable> {
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        self.commands
            .send(PresenceCommand::Connect { id, code, outbound })
            .await
            .map_err(|_| PresenceUnavailable)?;
        Ok(id)
    }

    /// Replaces a session's watch set, and what the identity calls itself
    /// unless `name` is absent. Check the name before, see
    /// [`clarity_protocol::profile::parse`].
    pub async fn subscribe(
        &self,
        id: SessionId,
        codes: Vec<String>,
        name: Option<String>,
    ) -> Result<(), PresenceUnavailable> {
        self.commands
            .send(PresenceCommand::Subscribe { id, codes, name })
            .await
            .map_err(|_| PresenceUnavailable)
    }

    pub async fn announce(
        &self,
        id: SessionId,
        hosting: Option<Hosting>,
    ) -> Result<(), PresenceUnavailable> {
        self.commands
            .send(PresenceCommand::Announce { id, hosting })
            .await
            .map_err(|_| PresenceUnavailable)
    }

    /// Pushes an authoritative room update to every host of `room_id`.
    pub async fn room_updated(
        &self,
        room_id: String,
        viewer_count: u32,
        sharing_state: SharingState,
    ) -> Result<(), PresenceUnavailable> {
        self.commands
            .send(PresenceCommand::RoomUpdated {
                room_id,
                viewer_count,
                sharing_state,
            })
            .await
            .map_err(|_| PresenceUnavailable)
    }

    /// Clears the hosting state of every host of `room_id`.
    pub async fn room_closed(&self, room_id: String) -> Result<(), PresenceUnavailable> {
        self.commands
            .send(PresenceCommand::RoomClosed { room_id })
            .await
            .map_err(|_| PresenceUnavailable)
    }

    pub async fn disconnect(&self, id: SessionId) -> Result<(), PresenceUnavailable> {
        self.commands
            .send(PresenceCommand::Disconnect { id })
            .await
            .map_err(|_| PresenceUnavailable)
    }

    pub async fn shutdown(&self) {
        let _ = self.commands.send(PresenceCommand::Shutdown).await;
        self.commands.closed().await;
    }
}

async fn run_presence_actor(
    mut commands: mpsc::Receiver<PresenceCommand>,
    clock: Arc<dyn Clock>,
    history_limit: usize,
) {
    let mut state = PresenceState {
        history_limit,
        ..PresenceState::new()
    };
    // Let the actor own its sweep. A separate timer retaining a command
    // sender would keep the actor alive after its final registry was dropped.
    let mut tick = tokio::time::interval(std::time::Duration::from_secs(30));
    tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    loop {
        let command = tokio::select! {
            command = commands.recv() => match command {
                Some(command) => command,
                None => break,
            },
            _ = tick.tick() => PresenceCommand::Expire,
        };
        let now = clock.now();
        match command {
            PresenceCommand::Connect { id, code, outbound } => state.connect(id, code, outbound),
            PresenceCommand::ReplaceBlocks { blocks, applied } => {
                state.replace_blocks(blocks, now);
                let _ = applied.send(());
            }
            PresenceCommand::Subscribe { id, codes, name } => {
                if let Some(name) = name {
                    state.rename(id, name, now);
                }
                state.subscribe(id, codes, now);
            }
            PresenceCommand::Announce { id, hosting } => state.announce(id, hosting, now),
            PresenceCommand::RoomUpdated {
                room_id,
                viewer_count,
                sharing_state,
            } => state.room_updated(&room_id, viewer_count, sharing_state, now),
            PresenceCommand::RoomClosed { room_id } => state.room_closed(&room_id, now),
            PresenceCommand::Disconnect { id } => state.disconnect(id, now),
            PresenceCommand::Expire => {
                state.expire_requests(now);
                state.forget_closed_rooms(now);
            }
            PresenceCommand::Shutdown => break,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn dropping_the_last_registry_releases_sessions_without_an_explicit_shutdown() {
        let registry = PresenceRegistry::new(Arc::new(crate::SystemClock));
        let (outbound, mut messages) = session();
        registry.connect(A.into(), outbound).await.expect("session");
        drop(registry);
        assert!(
            tokio::time::timeout(std::time::Duration::from_secs(1), messages.recv())
                .await
                .expect("actor released outbound")
                .is_none()
        );
    }

    #[tokio::test]
    async fn registry_waits_for_capacity_instead_of_dropping_lifecycle_commands() {
        let (commands, mut receiver) = mpsc::channel(1);
        let registry = PresenceRegistry {
            commands: commands.clone(),
            next_id: Arc::new(AtomicU64::new(1)),
        };
        commands
            .send(PresenceCommand::Expire)
            .await
            .expect("fill actor queue");
        let (outbound, _outbound_rx) = session();
        let connecting = tokio::spawn({
            let registry = registry.clone();
            async move { registry.connect("clr-AAAA-AAAA".to_owned(), outbound).await }
        });

        tokio::task::yield_now().await;
        assert!(
            !connecting.is_finished(),
            "connect was dropped instead of waiting"
        );
        assert!(matches!(
            receiver.recv().await,
            Some(PresenceCommand::Expire)
        ));
        assert_eq!(connecting.await.expect("connect task"), Ok(1));
        assert!(matches!(
            receiver.recv().await,
            Some(PresenceCommand::Connect { id: 1, .. })
        ));

        drop(receiver);
        assert_eq!(
            registry.subscribe(1, Vec::new(), None).await,
            Err(PresenceUnavailable)
        );
    }

    fn at() -> OffsetDateTime {
        OffsetDateTime::from_unix_timestamp(1_700_000_000).expect("valid time")
    }

    /// A moment past the request TTL, for aging invites out.
    fn past_ttl() -> OffsetDateTime {
        at() + REQUEST_TTL + time::Duration::seconds(1)
    }

    fn session() -> (PresenceHandle, mpsc::Receiver<PresenceServerMessage>) {
        let (tx, rx) = mpsc::channel(16);
        (PresenceHandle::new(tx).0, rx)
    }

    #[test]
    fn missing_an_update_invalidates_only_the_slow_device() {
        let mut state = PresenceState::new();
        let (tx, _rx) = mpsc::channel(1);
        let (slow, stale) = PresenceHandle::new(tx);
        let (tx, mut rx) = mpsc::channel(2);
        let (fast, current) = PresenceHandle::new(tx);
        state.connect(1, A.into(), slow);
        state.connect(2, A.into(), fast);
        state.subscribe(1, vec![], at());
        assert!(stale.has_changed().unwrap());
        assert!(!current.has_changed().unwrap());
        assert!(matches!(
            rx.try_recv(),
            Ok(PresenceServerMessage::Snapshot { .. })
        ));
        assert!(matches!(
            rx.try_recv(),
            Ok(PresenceServerMessage::Requests { .. })
        ));
    }

    #[tokio::test]
    async fn shutdown_waits_for_session_release_even_with_other_handles() {
        let registry = PresenceRegistry::new(Arc::new(crate::SystemClock));
        let (outbound, messages) = session();
        registry.connect(A.into(), outbound).await.unwrap();
        registry.clone().shutdown().await;
        assert!(messages.is_closed());
        assert!(registry.connect(B.into(), session().0).await.is_err());
        registry.shutdown().await;
    }

    /// Drains a receiver into the friend-presences it was told about, last write
    /// per code winning — the net view the connection would hold.
    fn view(rx: &mut mpsc::Receiver<PresenceServerMessage>) -> HashMap<String, FriendPresence> {
        let mut map = HashMap::new();
        while let Ok(message) = rx.try_recv() {
            match message {
                PresenceServerMessage::Snapshot { friends, .. } => {
                    for friend in friends {
                        map.insert(friend.code.clone(), friend);
                    }
                }
                PresenceServerMessage::Update { friend, .. } => {
                    map.insert(friend.code.clone(), friend);
                }
                _ => {}
            }
        }
        map
    }

    /// Drains a receiver into the last pending-request set it was told, `None`
    /// when no requests message arrived. Other message kinds are discarded.
    fn last_requests(rx: &mut mpsc::Receiver<PresenceServerMessage>) -> Option<Vec<String>> {
        let mut last = None;
        while let Ok(message) = rx.try_recv() {
            if let PresenceServerMessage::Requests { codes, .. } = message {
                last = Some(codes);
            }
        }
        last
    }

    const A: &str = "clr-AAAA-AAAA";
    const B: &str = "clr-BBBB-BBBB";

    fn hosting(room_id: &str) -> Hosting {
        Hosting {
            room: HostedRoom {
                room_id: room_id.to_owned(),
                viewer_url: format!("https://host/r/{room_id}#secret"),
                viewer_count: 0,
                sharing_state: SharingState::Live,
            },
            audience: Audience::Friends,
        }
    }

    #[tokio::test]
    async fn startup_blocks_precede_subscriptions_and_refresh_only_changed_views() {
        let registry = PresenceRegistry::new(Arc::new(crate::SystemClock));
        registry
            .initialize_blocks(vec![(A.into(), B.into())])
            .unwrap();
        let (a, mut arx) = session();
        let (b, mut brx) = session();
        let a = registry.connect(A.into(), a).await.unwrap();
        let b = registry.connect(B.into(), b).await.unwrap();
        registry
            .subscribe(a, vec![B.into()], Some("Ada".into()))
            .await
            .unwrap();
        registry.subscribe(b, vec![A.into()], None).await.unwrap();
        registry
            .replace_blocks(vec![(B.into(), A.into())])
            .await
            .unwrap();
        for rx in [&mut arx, &mut brx] {
            assert!(
                matches!(rx.try_recv(), Ok(PresenceServerMessage::Snapshot { friends, .. }) if friends.is_empty())
            );
            assert!(
                matches!(rx.try_recv(), Ok(PresenceServerMessage::Requests { codes, .. }) if codes.is_empty())
            );
            assert!(rx.try_recv().is_err());
        }
        registry.replace_blocks(vec![]).await.unwrap();
        let seen = view(&mut arx).remove(B).unwrap();
        // An older client says nothing about a name.
        assert_eq!((seen.online, seen.name), (true, None));
        let seen = view(&mut brx).remove(A).unwrap();
        assert_eq!((seen.online, seen.name.as_deref()), (true, Some("Ada")));
        registry.shutdown().await;
        assert!(registry.replace_blocks(vec![]).await.is_err());
    }

    #[test]
    fn blocking_hides_hosting_and_disconnect_without_leaking_last_seen() {
        let mut state = PresenceState::new();
        let (a, mut arx) = session();
        let (b, mut brx) = session();
        state.connect(1, A.into(), a);
        state.connect(2, B.into(), b);
        state.subscribe(1, vec![B.into()], at());
        state.subscribe(2, vec![A.into()], at());
        assert!(view(&mut arx)[B].online);
        assert!(view(&mut brx)[A].online);
        state.replace_blocks(vec![(A.into(), B.into())], at());
        for rx in [&mut arx, &mut brx] {
            assert!(
                matches!(rx.try_recv(), Ok(PresenceServerMessage::Snapshot { friends, .. }) if friends.is_empty())
            );
        }
        state.announce(1, Some(hosting("room")), at());
        state.subscribe(1, vec![B.into()], at());
        state.room_updated("room", 1, SharingState::Paused, at());
        state.disconnect(1, at());
        assert!(brx.try_recv().is_err());
        state.subscribe(2, vec![A.into()], at());
        assert!(view(&mut brx).is_empty());
    }

    #[test]
    fn blocking_before_the_expiry_sweep_withdraws_the_cached_request() {
        let mut state = PresenceState::new();
        let (a, _arx) = session();
        let (b, mut brx) = session();
        state.connect(1, A.into(), a);
        state.connect(2, B.into(), b);
        state.subscribe(1, vec![B.into()], at());
        assert_eq!(last_requests(&mut brx), Some(vec![A.into()]));
        state.replace_blocks(vec![(B.into(), A.into())], past_ttl());
        assert_eq!(last_requests(&mut brx), Some(vec![]));
    }

    #[test]
    fn blocks_suppress_pending_requests_until_both_removed_without_extending_ttl() {
        let mut state = PresenceState::new();
        let (a, _arx) = session();
        let (b, mut brx) = session();
        state.connect(1, A.into(), a);
        state.connect(2, B.into(), b);
        state.subscribe(1, vec![B.into()], at());
        assert_eq!(last_requests(&mut brx), Some(vec![A.into()]));
        state.replace_blocks(vec![(A.into(), B.into()), (B.into(), A.into())], at());
        assert_eq!(last_requests(&mut brx), Some(vec![]));
        state.replace_blocks(vec![(B.into(), A.into())], at());
        assert!(brx.try_recv().is_err());
        state.replace_blocks(vec![], at());
        assert_eq!(last_requests(&mut brx), Some(vec![A.into()]));
        state.replace_blocks(vec![(A.into(), B.into())], at());
        assert_eq!(last_requests(&mut brx), Some(vec![]));
        state.expire_requests(past_ttl());
        state.replace_blocks(vec![], past_ttl());
        assert!(brx.try_recv().is_err());
        assert!(state.requests_of(B, past_ttl()).is_empty());
    }

    #[test]
    fn offline_eviction_withdraws_requests_and_preserves_reconnected_identities() {
        let mut state = PresenceState {
            history_limit: 1,
            ..PresenceState::new()
        };
        let (tx, mut rx) = session();
        state.connect(1, A.into(), session().0);
        state.connect(2, B.into(), tx);
        state.subscribe(1, vec![B.into()], at());
        state.disconnect(1, at());
        assert_eq!(last_requests(&mut rx), Some(vec![A.into()]));
        state.connect(3, A.into(), session().0);
        state.rename(3, "Ada".into(), at());
        state.connect(4, "other".into(), session().0);
        state.disconnect(4, at());
        assert!(state.standing.contains_key(A));
        assert!(state.names.contains_key(A));
        state.disconnect(3, at() + time::Duration::seconds(1));
        state.connect(5, "other".into(), session().0);
        state.disconnect(5, at() + time::Duration::seconds(2));
        assert_eq!(last_requests(&mut rx), Some(vec![]));
        assert!(!state.standing.contains_key(A));
        assert!(state.names.is_empty());
        assert_eq!(state.last_seen.len(), 1);
        assert_eq!(state.offline_order.len(), 1);
    }

    #[test]
    fn eviction_lapses_reciprocal_edges_and_bounds_room_tombstones() {
        let mut state = PresenceState {
            history_limit: 1,
            ..PresenceState::new()
        };
        state.connect(1, A.into(), session().0);
        state.connect(2, B.into(), session().0);
        state.subscribe(1, vec![B.into()], at());
        state.subscribe(2, vec![A.into()], at());
        state.disconnect(1, at());
        state.disconnect(2, at() + time::Duration::seconds(1));
        assert!(matches!(state.standing[B][A], Edge::Lapsed { .. }));
        state.room_closed("old", at());
        state.room_closed("new", at() + time::Duration::seconds(1));
        state.room_closed("new", at() + time::Duration::seconds(2));
        assert_eq!(state.closed_order.len(), 1);
        assert!(!state.closed_rooms.contains_key("old"));
        state.forget_closed_rooms(at() + time::Duration::seconds(2) + CLOSED_ROOM_RETENTION);
        assert!(state.closed_rooms.is_empty());
        assert!(state.closed_order.is_empty());
    }

    #[test]
    fn mutual_friends_see_each_other_online() {
        let mut state = PresenceState::new();
        let (a_tx, mut a_rx) = session();
        let (b_tx, mut b_rx) = session();
        state.connect(1, A.to_owned(), a_tx);
        state.connect(2, B.to_owned(), b_tx);

        // A adds B first: not yet mutual, so A sees nobody.
        state.subscribe(1, vec![B.to_owned()], at());
        assert!(view(&mut a_rx).is_empty());
        assert!(view(&mut b_rx).is_empty());

        // B adds A back: now mutual. Each sees the other online.
        state.subscribe(2, vec![A.to_owned()], at());
        let a_view = view(&mut a_rx);
        assert_eq!(a_view.get(B).map(|p| p.online), Some(true));
        let b_view = view(&mut b_rx);
        assert_eq!(b_view.get(A).map(|p| p.online), Some(true));
    }

    #[test]
    fn one_sided_subscription_reveals_a_request_but_no_presence() {
        let mut state = PresenceState::new();
        let (a_tx, mut a_rx) = session();
        let (b_tx, mut b_rx) = session();
        state.connect(1, A.to_owned(), a_tx);
        state.connect(2, B.to_owned(), b_tx);

        // A watches B, but B never adds A.
        state.subscribe(1, vec![B.to_owned()], at());
        assert!(
            view(&mut a_rx).is_empty(),
            "A must not see an unrequited add"
        );
        // B is told who is waiting — that is the friend request — but learns
        // nothing about A's presence until the pair is mutual.
        let mut b_presence = 0;
        let mut b_requests = None;
        while let Ok(message) = b_rx.try_recv() {
            match message {
                PresenceServerMessage::Snapshot { friends, .. } => b_presence += friends.len(),
                PresenceServerMessage::Update { .. } => b_presence += 1,
                PresenceServerMessage::Requests { codes, .. } => b_requests = Some(codes),
                _ => {}
            }
        }
        assert_eq!(b_presence, 0, "B sees no presence from an unrequited add");
        assert_eq!(b_requests, Some(vec![A.to_owned()]));
    }

    /// Drains a receiver into the names in the last pending-request set.
    fn requesters(rx: &mut mpsc::Receiver<PresenceServerMessage>) -> Option<Vec<(String, String)>> {
        let mut last = None;
        while let Ok(message) = rx.try_recv() {
            if let PresenceServerMessage::Requests { names, .. } = message {
                let names = names.expect("this server knows names").into_iter();
                last = Some(names.map(|known| (known.code, known.name)).collect());
            }
        }
        last
    }

    #[test]
    fn a_request_says_who_asks_also_after_they_left() {
        let mut state = PresenceState::new();
        let (b_tx, mut b_rx) = session();
        state.connect(1, A.to_owned(), session().0);
        state.connect(2, B.to_owned(), b_tx);
        state.rename(1, "Ada".into(), at());
        state.subscribe(1, vec![B.to_owned()], at());
        let ada = |name: &str| Some(vec![(A.to_owned(), name.to_owned())]);
        assert_eq!(requesters(&mut b_rx), ada("Ada"));
        // Another name reaches B at once, the same one says nothing.
        state.rename(1, "Ada L".into(), at());
        assert_eq!(requesters(&mut b_rx), ada("Ada L"));
        state.rename(1, "Ada L".into(), at());
        assert!(b_rx.try_recv().is_err());
        // No name leaves the request.
        state.rename(1, String::new(), at());
        assert_eq!(requesters(&mut b_rx), Some(vec![]));
        assert_eq!(state.requests_of(B, at()), [A]);
        state.rename(1, "Ada".into(), at());
        state.disconnect(1, at());
        state.subscribe(2, vec![], at());
        assert_eq!(requesters(&mut b_rx), ada("Ada"));
    }

    #[test]
    fn whoever_asks_learns_no_name_until_they_are_added_back() {
        let mut state = PresenceState::new();
        let (a_tx, mut a_rx) = session();
        state.connect(1, A.to_owned(), a_tx);
        state.connect(2, B.to_owned(), session().0);
        state.rename(2, "Ben".into(), at());
        state.subscribe(1, vec![B.to_owned()], at());
        state.rename(2, "Benjamin".into(), at());
        assert!(view(&mut a_rx).is_empty());
        state.subscribe(2, vec![A.to_owned()], at());
        assert_eq!(view(&mut a_rx)[B].name.as_deref(), Some("Benjamin"));
    }

    #[test]
    fn friends_learn_a_new_name_at_once_and_keep_it_while_away() {
        let mut state = PresenceState::new();
        let (b_tx, mut b_rx) = session();
        state.connect(1, A.to_owned(), session().0);
        state.connect(2, B.to_owned(), b_tx);
        state.subscribe(1, vec![B.to_owned()], at());
        state.subscribe(2, vec![A.to_owned()], at());
        assert_eq!(view(&mut b_rx)[A].name, None);
        state.rename(1, "Ada".into(), at());
        assert_eq!(view(&mut b_rx)[A].name.as_deref(), Some("Ada"));
        state.disconnect(1, at());
        let gone = view(&mut b_rx).remove(A).unwrap();
        assert_eq!((gone.online, gone.name.as_deref()), (false, Some("Ada")));
        // Blocked, nothing gets through any more.
        state.connect(1, A.to_owned(), session().0);
        state.subscribe(1, vec![B.to_owned()], at());
        state.replace_blocks(vec![(A.into(), B.into())], at());
        while b_rx.try_recv().is_ok() {}
        state.rename(1, "Somebody else".into(), at());
        assert!(b_rx.try_recv().is_err());
    }

    #[test]
    fn a_request_waits_for_a_target_that_subscribes_later() {
        let mut state = PresenceState::new();
        let (a_tx, _a_rx) = session();
        state.connect(1, A.to_owned(), a_tx);
        state.subscribe(1, vec![B.to_owned()], at());
        // A leaves; the standing interest survives the disconnect.
        state.disconnect(1, at());

        let (b_tx, mut b_rx) = session();
        state.connect(2, B.to_owned(), b_tx);
        state.subscribe(2, Vec::new(), at());
        assert_eq!(last_requests(&mut b_rx), Some(vec![A.to_owned()]));
    }

    #[test]
    fn adding_back_clears_the_request_on_both_sides() {
        let mut state = PresenceState::new();
        let (a_tx, mut a_rx) = session();
        let (b_tx, mut b_rx) = session();
        state.connect(1, A.to_owned(), a_tx);
        state.connect(2, B.to_owned(), b_tx);

        state.subscribe(1, vec![B.to_owned()], at());
        assert_eq!(last_requests(&mut b_rx), Some(vec![A.to_owned()]));

        // B accepts by adding A: the pair is mutual, so neither side has a
        // pending request any more.
        state.subscribe(2, vec![A.to_owned()], at());
        assert_eq!(last_requests(&mut b_rx), Some(Vec::new()));
        assert_eq!(last_requests(&mut a_rx), Some(Vec::new()));
    }

    #[test]
    fn withdrawing_the_subscription_withdraws_the_request() {
        let mut state = PresenceState::new();
        let (a_tx, _a_rx) = session();
        let (b_tx, mut b_rx) = session();
        state.connect(1, A.to_owned(), a_tx);
        state.connect(2, B.to_owned(), b_tx);

        state.subscribe(1, vec![B.to_owned()], at());
        assert_eq!(last_requests(&mut b_rx), Some(vec![A.to_owned()]));

        // A cancels the invite by resubscribing without B.
        state.subscribe(1, Vec::new(), at());
        assert_eq!(last_requests(&mut b_rx), Some(Vec::new()));
    }

    /// An invite is something done in the moment: unanswered past the TTL,
    /// it no longer greets a target who connects later.
    #[test]
    fn an_unanswered_request_ages_out() {
        let mut state = PresenceState::new();
        let (a_tx, _a_rx) = session();
        state.connect(1, A.to_owned(), a_tx);
        state.subscribe(1, vec![B.to_owned()], at());
        state.disconnect(1, at());

        let (b_tx, mut b_rx) = session();
        state.connect(2, B.to_owned(), b_tx);
        state.subscribe(2, Vec::new(), past_ttl());
        assert_eq!(last_requests(&mut b_rx), Some(Vec::new()));
    }

    /// The sweep pushes the withdrawal to a target already watching, so the
    /// invite disappears on time even though the sender never came back.
    #[test]
    fn the_sweep_withdraws_an_aged_request_live() {
        let mut state = PresenceState::new();
        let (a_tx, _a_rx) = session();
        let (b_tx, mut b_rx) = session();
        state.connect(1, A.to_owned(), a_tx);
        state.connect(2, B.to_owned(), b_tx);
        state.subscribe(1, vec![B.to_owned()], at());
        state.subscribe(2, Vec::new(), at());
        state.disconnect(1, at());
        assert_eq!(last_requests(&mut b_rx), Some(vec![A.to_owned()]));

        state.expire_requests(past_ttl());
        assert_eq!(last_requests(&mut b_rx), Some(Vec::new()));
    }

    /// A reconnect re-asserting the same contact keeps the original clock: a
    /// client cannot keep an unanswered invite alive by resubscribing.
    #[test]
    fn resubscribing_does_not_restart_an_invite_clock() {
        let mut state = PresenceState::new();
        let (a_tx, _a_rx) = session();
        state.connect(1, A.to_owned(), a_tx);
        state.subscribe(1, vec![B.to_owned()], at());
        state.disconnect(1, at());

        let (a_tx, _a_rx) = session();
        state.connect(3, A.to_owned(), a_tx);
        state.subscribe(3, vec![B.to_owned()], past_ttl());

        let (b_tx, mut b_rx) = session();
        state.connect(2, B.to_owned(), b_tx);
        state.subscribe(2, Vec::new(), past_ttl());
        assert_eq!(last_requests(&mut b_rx), Some(Vec::new()));
    }

    /// Mutual interest is a friendship, not a request: the sweep leaves it
    /// alone however old it is, and unfriending later must not resurface the
    /// other side's long-expired interest as a fresh invite.
    #[test]
    fn an_accepted_pair_outlives_the_ttl_and_unfriending_invites_nobody() {
        let mut state = PresenceState::new();
        let (a_tx, mut a_rx) = session();
        let (b_tx, mut b_rx) = session();
        state.connect(1, A.to_owned(), a_tx);
        state.connect(2, B.to_owned(), b_tx);
        state.subscribe(1, vec![B.to_owned()], at());
        state.subscribe(2, vec![A.to_owned()], at());
        state.expire_requests(past_ttl());
        assert_eq!(view(&mut b_rx).get(A).map(|p| p.online), Some(true));

        // A drops B much later; B's interest in A is long past the TTL, so A
        // sees no invite from the friend it just removed.
        state.subscribe(1, Vec::new(), past_ttl());
        assert_eq!(last_requests(&mut a_rx), Some(Vec::new()));
    }

    #[test]
    fn edge_transitions_follow_the_documented_machine() {
        let now = at();
        let later = past_ttl();
        let requested = Edge::listed(None, false, now);
        assert_eq!(requested, Edge::Requested { since: now });
        assert!(requested.is_request(now));
        // Re-listing keeps the request and its clock.
        assert_eq!(Edge::listed(Some(requested), false, later), requested);
        assert!(!requested.is_request(later));

        let lapsed = requested.aged(later);
        assert_eq!(lapsed, Edge::Lapsed { since: later });
        assert_eq!(Edge::listed(Some(lapsed), false, later), lapsed);
        assert!(!lapsed.is_request(later));
        assert_eq!(lapsed.unreciprocated(later), lapsed);

        let mutual = lapsed.reciprocated(later);
        assert_eq!(mutual, Edge::Mutual { since: later });
        assert_eq!(mutual.aged(later + REQUEST_TTL), mutual);
        assert_eq!(Edge::listed(Some(mutual), true, now), mutual);
        assert_eq!(Edge::listed(None, true, now), Edge::Mutual { since: now });
        assert_eq!(mutual.unreciprocated(now), Edge::Lapsed { since: now });
        assert_eq!(
            Edge::listed(Some(mutual), false, now),
            Edge::Lapsed { since: now }
        );
    }

    /// The resurrected-invite regression: B unfriends A, the sweep runs, and
    /// A — still listing B — reconnects. The old store deleted A's aged edge,
    /// so the reconnect looked like a new add and sent B a fresh request from
    /// the friend B had just removed.
    #[test]
    fn an_ended_friendship_is_not_reissued_as_a_request_after_the_sweep() {
        let mut state = PresenceState::new();
        let (a_tx, _a_rx) = session();
        let (b_tx, mut b_rx) = session();
        state.connect(1, A.to_owned(), a_tx);
        state.connect(2, B.to_owned(), b_tx);
        state.subscribe(1, vec![B.to_owned()], at());
        state.subscribe(2, vec![A.to_owned()], at());

        state.subscribe(2, Vec::new(), past_ttl());
        state.expire_requests(past_ttl());
        state.disconnect(1, past_ttl());
        assert_eq!(last_requests(&mut b_rx), Some(Vec::new()));

        let (a_tx, _a_rx) = session();
        state.connect(3, A.to_owned(), a_tx);
        state.subscribe(3, vec![B.to_owned()], past_ttl());
        state.subscribe(2, Vec::new(), past_ttl());
        assert_eq!(last_requests(&mut b_rx), Some(Vec::new()));
    }

    /// Unfriending a new friend (whose interest is younger than the TTL) does
    /// not turn their side of the friendship into an invite either.
    #[test]
    fn unfriending_a_recent_friend_invites_nobody() {
        let mut state = PresenceState::new();
        let (a_tx, _a_rx) = session();
        let (b_tx, mut b_rx) = session();
        state.connect(1, A.to_owned(), a_tx);
        state.connect(2, B.to_owned(), b_tx);
        state.subscribe(1, vec![B.to_owned()], at());
        state.subscribe(2, vec![A.to_owned()], at());

        state.subscribe(2, Vec::new(), at() + time::Duration::minutes(1));
        assert_eq!(last_requests(&mut b_rx), Some(Vec::new()));

        // B changes its mind: A still lists B, so they are friends again at
        // once, with no request on either side.
        state.subscribe(2, vec![A.to_owned()], at() + time::Duration::minutes(2));
        assert_eq!(last_requests(&mut b_rx), Some(Vec::new()));
        assert!(matches!(state.standing[A][B], Edge::Mutual { .. }));
        assert!(matches!(state.standing[B][A], Edge::Mutual { .. }));
    }

    /// A lapsed edge is dropped when its requester drops the contact, so
    /// adding it again later is a genuine new request.
    #[test]
    fn dropping_and_re_adding_a_lapsed_contact_asks_again() {
        let mut state = PresenceState::new();
        let (a_tx, _a_rx) = session();
        let (b_tx, mut b_rx) = session();
        state.connect(1, A.to_owned(), a_tx);
        state.connect(2, B.to_owned(), b_tx);
        state.subscribe(1, vec![B.to_owned()], at());
        state.subscribe(2, Vec::new(), at());
        state.expire_requests(past_ttl());
        assert_eq!(last_requests(&mut b_rx), Some(Vec::new()));

        state.subscribe(1, Vec::new(), past_ttl());
        state.subscribe(1, vec![B.to_owned()], past_ttl());
        assert_eq!(last_requests(&mut b_rx), Some(vec![A.to_owned()]));
    }

    /// The verified announce and the room's close travel different paths to
    /// the presence actor. A close that wins the race must still keep the
    /// dead room from being shown to friends.
    #[test]
    fn an_announce_that_arrives_after_its_room_closed_is_dropped() {
        let mut state = PresenceState::new();
        let (a_tx, _a_rx) = session();
        let (b_tx, mut b_rx) = session();
        state.connect(1, A.to_owned(), a_tx);
        state.connect(2, B.to_owned(), b_tx);
        state.subscribe(1, vec![B.to_owned()], at());
        state.subscribe(2, vec![A.to_owned()], at());
        let _ = view(&mut b_rx);

        state.room_closed("room1", at());
        state.announce(1, Some(hosting("room1")), at());
        assert!(view(&mut b_rx).get(A).is_some_and(|p| p.hosting.is_none()));

        // Another room is announced normally, and the tombstone is forgotten
        // after its retention.
        state.announce(1, Some(hosting("room2")), at());
        assert_eq!(
            view(&mut b_rx).get(A).and_then(|p| p.hosting.clone()),
            Some(hosting("room2").room)
        );
        state.forget_closed_rooms(at() + CLOSED_ROOM_RETENTION);
        assert!(state.closed_rooms.is_empty());
    }

    /// The phantom-invite regression: interest registered by a session that
    /// then disconnects must be withdrawable by a later session of the same
    /// identity. A session-diff can never see the dead session's entries, so
    /// the reconciliation replaces the identity's standing set wholesale.
    #[test]
    fn a_contact_removed_while_offline_withdraws_the_request() {
        let mut state = PresenceState::new();
        let (a_tx, _a_rx) = session();
        state.connect(1, A.to_owned(), a_tx);
        state.subscribe(1, vec![B.to_owned()], at());
        state.disconnect(1, at());

        // A removed B from its contacts while offline, then reconnects and
        // resubscribes without B.
        let (a_tx, _a_rx) = session();
        state.connect(3, A.to_owned(), a_tx);
        state.subscribe(3, Vec::new(), at());

        let (b_tx, mut b_rx) = session();
        state.connect(2, B.to_owned(), b_tx);
        state.subscribe(2, Vec::new(), at());
        assert_eq!(last_requests(&mut b_rx), Some(Vec::new()));
    }

    /// The live variant: B is already connected when A's reconnect withdraws
    /// the dead session's interest, so B must be pushed the emptied set.
    #[test]
    fn a_reconnect_without_the_contact_clears_the_request_live() {
        let mut state = PresenceState::new();
        let (a_tx, _a_rx) = session();
        let (b_tx, mut b_rx) = session();
        state.connect(1, A.to_owned(), a_tx);
        state.connect(2, B.to_owned(), b_tx);
        state.subscribe(1, vec![B.to_owned()], at());
        state.subscribe(2, Vec::new(), at());
        assert_eq!(last_requests(&mut b_rx), Some(vec![A.to_owned()]));

        state.disconnect(1, at());
        let (a_tx, _a_rx) = session();
        state.connect(3, A.to_owned(), a_tx);
        state.subscribe(3, Vec::new(), at());
        assert_eq!(last_requests(&mut b_rx), Some(Vec::new()));
    }

    #[test]
    fn a_late_room_close_only_clears_devices_still_hosting_that_room() {
        let mut state = PresenceState::new();
        let (first, _first_rx) = session();
        let (second, _second_rx) = session();
        state.connect(1, A.to_owned(), first);
        state.connect(2, A.to_owned(), second);
        state.announce(1, Some(hosting("old")), at());
        state.announce(2, Some(hosting("old")), at());
        state.announce(1, Some(hosting("new")), at());
        state.room_updated("old", 3, SharingState::Paused, at());
        state.room_closed("old", at());
        assert_eq!(state.hosting_of(A, B), Some(hosting("new").room));
        state.disconnect(2, at());
        assert!(state.online(A));
        state.disconnect(1, at());
        state.room_updated("new", 1, SharingState::Live, at());
        assert!(state.by_room.is_empty());
        assert!(!state.online(A));
    }

    /// A friend who was left out of a friends-only room sees its host online
    /// and nothing of the room, whichever way the news travels.
    #[test]
    fn a_friends_only_room_is_told_only_to_the_friends_on_its_list() {
        const C: &str = "clr-CCCC-CCCC";
        let mut state = PresenceState::new();
        let (listed, mut listed_rx) = session();
        let (left_out, mut left_out_rx) = session();
        state.connect(1, A.to_owned(), session().0);
        state.connect(2, B.to_owned(), listed);
        state.connect(3, C.to_owned(), left_out);
        state.subscribe(1, vec![B.to_owned(), C.to_owned()], at());
        let mut sees = |state: &mut PresenceState| {
            let [b, c] = [view(&mut listed_rx), view(&mut left_out_rx)].map(|mut friends| {
                let host = friends.remove(A).expect("the host");
                assert!(host.online);
                host.hosting.map(|room| (room.room_id, room.viewer_count))
            });
            // The same again for whoever connects now.
            assert_eq!(state.hosting_of(A, B).is_some(), b.is_some());
            assert_eq!(state.hosting_of(A, C).is_some(), c.is_some());
            (b, c)
        };
        state.announce(
            1,
            Some(Hosting {
                audience: Audience::Listed(HashSet::from([B.to_owned()])),
                ..hosting("room")
            }),
            at(),
        );
        state.subscribe(2, vec![A.to_owned()], at());
        state.subscribe(3, vec![A.to_owned()], at());
        assert_eq!(sees(&mut state), (Some(("room".to_owned(), 0)), None));
        state.room_updated("room", 1, SharingState::Paused, at());
        assert_eq!(sees(&mut state), (Some(("room".to_owned(), 1)), None));
        state.room_closed("room", at());
        assert_eq!(sees(&mut state), (None, None));
    }

    #[test]
    fn hosting_and_disconnect_propagate_to_mutual_friends() {
        let mut state = PresenceState::new();
        let (a_tx, _a_rx) = session();
        let (b_tx, mut b_rx) = session();
        state.connect(1, A.to_owned(), a_tx);
        state.connect(2, B.to_owned(), b_tx);
        state.subscribe(1, vec![B.to_owned()], at());
        state.subscribe(2, vec![A.to_owned()], at());
        let _ = view(&mut b_rx); // drain the initial online update

        // A starts sharing: B sees the hosted room.
        state.announce(1, Some(hosting("room1")), at());
        assert_eq!(
            view(&mut b_rx).get(A).and_then(|p| p.hosting.clone()),
            Some(hosting("room1").room)
        );

        // The room actor reports a change: B sees the authoritative count and
        // sharing state without A re-announcing.
        state.room_updated("room1", 5, SharingState::Paused, at());
        let updated = view(&mut b_rx);
        let hosting = updated
            .get(A)
            .and_then(|p| p.hosting.clone())
            .expect("hosting");
        assert_eq!(hosting.viewer_count, 5);
        assert_eq!(hosting.sharing_state, SharingState::Paused);

        // The room closes: B sees A stop hosting.
        state.room_closed("room1", at());
        let closed = view(&mut b_rx);
        assert!(
            closed
                .get(A)
                .is_some_and(|p| p.hosting.is_none() && p.online)
        );

        // A disconnects: B sees it go offline with a last-seen time.
        state.disconnect(1, at() + time::Duration::seconds(30));
        let gone = view(&mut b_rx);
        assert_eq!(gone.get(A).map(|p| p.online), Some(false));
        // The disconnect update is stamped at the moment it happened.
        assert_eq!(gone.get(A).and_then(|p| p.last_seen_seconds_ago), Some(0));
    }

    #[test]
    fn verify_identity_round_trips_a_real_signature() {
        // Build a keypair with ring and sign a challenge, then verify.
        let rng = ring::rand::SystemRandom::new();
        let pkcs8 = ring::signature::Ed25519KeyPair::generate_pkcs8(&rng).expect("keygen");
        let key_pair =
            ring::signature::Ed25519KeyPair::from_pkcs8(pkcs8.as_ref()).expect("from pkcs8");
        use ring::signature::KeyPair;
        let public_key = BASE64.encode(key_pair.public_key().as_ref());
        let challenge = new_challenge();
        let signature = BASE64.encode(key_pair.sign(challenge.as_bytes()).as_ref());

        let code = verify_identity(&public_key, &signature, &challenge).expect("verifies");
        assert!(code.starts_with("clr-"));
        // A signature over a different challenge must fail.
        assert!(verify_identity(&public_key, &signature, "other").is_err());
    }

    #[test]
    fn host_bound_signatures_verify_only_for_their_host_and_context() {
        use clarity_protocol::{
            IDENTITY_CONTEXT_PRESENCE, IDENTITY_CONTEXT_ROOM_AUTH, identity_challenge_payload,
        };

        let rng = ring::rand::SystemRandom::new();
        let pkcs8 = ring::signature::Ed25519KeyPair::generate_pkcs8(&rng).expect("keygen");
        let key_pair =
            ring::signature::Ed25519KeyPair::from_pkcs8(pkcs8.as_ref()).expect("from pkcs8");
        use ring::signature::KeyPair;
        let public_key = BASE64.encode(key_pair.public_key().as_ref());
        let nonce = new_challenge();
        let payload =
            identity_challenge_payload(IDENTITY_CONTEXT_PRESENCE, "example.test:3000", &nonce);
        let signature = BASE64.encode(key_pair.sign(payload.as_bytes()).as_ref());

        let hosts = vec!["other.test".to_owned(), "example.test:3000".to_owned()];
        let code = verify_identity_for_hosts(
            &public_key,
            &signature,
            IDENTITY_CONTEXT_PRESENCE,
            &hosts,
            &nonce,
        )
        .expect("verifies against its own host");
        assert!(code.starts_with("clr-"));

        // The same signature bound to a host the server does not answer to,
        // or presented in the other context, must fail.
        assert!(
            verify_identity_for_hosts(
                &public_key,
                &signature,
                IDENTITY_CONTEXT_PRESENCE,
                &["evil.test".to_owned()],
                &nonce,
            )
            .is_err()
        );
        assert!(
            verify_identity_for_hosts(
                &public_key,
                &signature,
                IDENTITY_CONTEXT_ROOM_AUTH,
                &hosts,
                &nonce,
            )
            .is_err()
        );
    }
}
