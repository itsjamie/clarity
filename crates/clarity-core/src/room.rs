use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
};

use clarity_protocol::{
    ErrorCode, PROTOCOL_VERSION, PeerRole, PeerSnapshot, RoomAccessPolicy, RoomLifecycle,
    RoomSnapshot, ServerMessage, SharingState, ViewerState,
};
use secrecy::SecretString;
use thiserror::Error;
use time::{Duration, OffsetDateTime};
use tokio::sync::{OwnedSemaphorePermit, RwLock, Semaphore, mpsc, oneshot};
use tracing::{debug, warn};

use crate::clock::format_time;
use crate::{Clock, SecretDigest, SecretDigestService, SystemClock};

pub const MAXIMUM_VIEWERS_LIMIT: u8 = 10;
pub const DEFAULT_PUBLIC_VIEWERS: u8 = 10;
pub const DEFAULT_APPROVAL_VIEWERS: u8 = 4;

pub type CommandResult<T = ()> = Result<T, DomainError>;

#[derive(Debug, Error, Clone, PartialEq, Eq)]
pub enum DomainError {
    #[error("authentication failed")]
    AuthenticationFailed,
    #[error("a proven identity is required to join this room")]
    IdentityRequired,
    #[error("the resumable session has expired")]
    SessionExpired,
    #[error("authorization denied")]
    AuthorizationDenied,
    #[error("room is full")]
    RoomFull,
    #[error("Server room capacity reached. Try again later.")]
    RoomCapacityReached,
    #[error("room expired")]
    RoomExpired,
    #[error("room closed")]
    RoomClosed,
    #[error("viewer not found")]
    ViewerNotFound,
    #[error("viewer is not approved")]
    ViewerNotApproved,
    #[error("pending viewer limit reached")]
    PendingViewerLimitReached,
    #[error("invalid destination")]
    InvalidDestination,
    #[error("capacity must be between one and ten")]
    InvalidCapacity,
    #[error("room not found")]
    RoomNotFound,
    #[error("room command channel is unavailable")]
    Unavailable,
    #[error("message exceeds the configured size limit")]
    MessageTooLarge,
}

impl DomainError {
    #[must_use]
    pub const fn code(&self) -> ErrorCode {
        match self {
            Self::AuthenticationFailed => ErrorCode::AuthenticationFailed,
            Self::IdentityRequired => ErrorCode::AuthenticationRequired,
            Self::SessionExpired => ErrorCode::SessionExpired,
            Self::AuthorizationDenied => ErrorCode::AuthorizationDenied,
            Self::RoomFull => ErrorCode::RoomFull,
            Self::RoomCapacityReached => ErrorCode::RateLimited,
            Self::RoomExpired => ErrorCode::RoomExpired,
            Self::RoomClosed => ErrorCode::RoomClosed,
            Self::ViewerNotFound => ErrorCode::ViewerNotFound,
            Self::ViewerNotApproved => ErrorCode::ViewerNotApproved,
            Self::PendingViewerLimitReached => ErrorCode::PendingViewerLimitReached,
            Self::InvalidDestination => ErrorCode::InvalidDestination,
            Self::InvalidCapacity => ErrorCode::InvalidCapacity,
            Self::RoomNotFound => ErrorCode::RoomNotFound,
            Self::Unavailable => ErrorCode::Internal,
            Self::MessageTooLarge => ErrorCode::MessageTooLarge,
        }
    }
}

#[derive(Debug, Clone)]
pub struct RoomActorConfig {
    pub maximum_rooms: usize,
    pub maximum_unclaimed_rooms: usize,
    pub unclaimed_room_ttl: Duration,
    pub maximum_viewers_hard_limit: u8,
    pub maximum_pending_viewers: usize,
    pub pending_viewer_ttl: Duration,
    pub presenter_resume_grace: Duration,
    pub viewer_resume_grace: Duration,
    pub outbound_capacity: usize,
}

impl Default for RoomActorConfig {
    fn default() -> Self {
        Self {
            maximum_rooms: 500,
            maximum_unclaimed_rooms: 128,
            unclaimed_room_ttl: Duration::minutes(2),
            maximum_viewers_hard_limit: MAXIMUM_VIEWERS_LIMIT,
            maximum_pending_viewers: 16,
            pending_viewer_ttl: Duration::minutes(2),
            presenter_resume_grace: Duration::seconds(60),
            viewer_resume_grace: Duration::seconds(60),
            outbound_capacity: 128,
        }
    }
}

#[derive(Debug, Clone)]
pub struct SessionHandle {
    pub outbound: mpsc::Sender<ServerMessage>,
    pub connection_id: String,
    pub close: mpsc::UnboundedSender<()>,
}

/// One concrete transport connection for a peer. Peer ids survive reconnects;
/// connection ids do not, so superseded sockets cannot act as their replacement.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConnectionIdentity {
    pub peer_id: String,
    pub connection_id: String,
}

pub struct AuthOutcome {
    pub room_id: String,
    pub peer_id: String,
    pub connection_id: String,
    pub role: PeerRole,
    pub resume_token: SecretString,
    pub resume_expires_at: OffsetDateTime,
    pub snapshot: RoomSnapshot,
    pub resumed: bool,
}

impl std::fmt::Debug for AuthOutcome {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("AuthOutcome")
            .field("room_id", &self.room_id)
            .field("peer_id", &self.peer_id)
            .field("role", &self.role)
            .field("resume_token", &"[REDACTED]")
            .field("resume_expires_at", &self.resume_expires_at)
            .field("resumed", &self.resumed)
            .finish_non_exhaustive()
    }
}

pub struct CreateRoomOutcome {
    pub room_id: String,
    pub presenter_secret: SecretString,
    pub viewer_secret: SecretString,
    pub expires_at: OffsetDateTime,
    pub maximum_viewers: u8,
    pub access_policy: RoomAccessPolicy,
}

#[derive(Debug)]
pub enum RoutedSignal {
    Offer {
        sdp: String,
        ice_restart: bool,
    },
    Answer {
        sdp: String,
    },
    IceCandidate {
        candidate: String,
        sdp_mid: Option<String>,
        sdp_m_line_index: Option<u16>,
    },
    IceRestart,
}

#[derive(Debug)]
pub enum RoomCommand {
    AuthenticatePresenter {
        credential: SecretString,
        session: SessionHandle,
        reply: oneshot::Sender<CommandResult<AuthOutcome>>,
    },
    AuthenticateViewer {
        credential: SecretString,
        display_name: Option<String>,
        /// The viewer's friend code, verified by the transport via the
        /// identity challenge. Required for friends-only rooms.
        friend_code: Option<String>,
        session: SessionHandle,
        reply: oneshot::Sender<CommandResult<AuthOutcome>>,
    },
    Resume {
        resume_token: SecretString,
        needs_offer: bool,
        session: SessionHandle,
        reply: oneshot::Sender<CommandResult<AuthOutcome>>,
    },
    Approve {
        source: ConnectionIdentity,
        target_peer_id: String,
        request_id: String,
        reply: oneshot::Sender<CommandResult>,
    },
    Reject {
        source: ConnectionIdentity,
        target_peer_id: String,
        request_id: String,
        reply: oneshot::Sender<CommandResult>,
    },
    Kick {
        source: ConnectionIdentity,
        target_peer_id: String,
        request_id: String,
        reply: oneshot::Sender<CommandResult>,
    },
    UpdateCapacity {
        source: ConnectionIdentity,
        maximum_viewers: u8,
        request_id: String,
        reply: oneshot::Sender<CommandResult>,
    },
    UpdateSharingState {
        source: ConnectionIdentity,
        sharing_state: SharingState,
        request_id: String,
        reply: oneshot::Sender<CommandResult>,
    },
    UpdateViewerDisplayName {
        source: ConnectionIdentity,
        display_name: Option<String>,
        request_id: String,
        reply: oneshot::Sender<CommandResult>,
    },
    RouteSignal {
        source: ConnectionIdentity,
        destination_peer_id: String,
        request_id: String,
        signal: RoutedSignal,
        reply: oneshot::Sender<CommandResult>,
    },
    Disconnect {
        session: ConnectionIdentity,
    },
    /// The transport dropped `connection_id` before authentication finished
    /// (it timed out, or the success reply could not be sent). The peer id
    /// may never have reached the transport, so the room finds the peer, if
    /// it committed one, by connection alone and detaches it as on
    /// `Disconnect`.
    Abandon {
        connection_id: String,
    },
    Leave {
        session: ConnectionIdentity,
    },
    Close {
        source: ConnectionIdentity,
        reply: oneshot::Sender<CommandResult>,
    },
    ValidateConnection {
        source: ConnectionIdentity,
        reply: oneshot::Sender<CommandResult>,
    },
    Snapshot {
        reply: oneshot::Sender<RoomSnapshot>,
    },
    /// Checks a presenter credential without creating or touching a session.
    /// Used by the presence channel to prove a hosting announcement comes
    /// from the room's presenter. The answer is who may hear of the room, or
    /// `None` for a wrong credential.
    VerifyPresenter {
        credential: SecretString,
        reply: oneshot::Sender<Option<Audience>>,
    },
    Shutdown,
}

/// Which friends of its presenter may hear that a room is open.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Audience {
    /// All of them. The room lets them in, or lets them ask.
    Friends,
    /// The codes on the list of a friends-only room. It turns everybody else
    /// away, so nobody else is told.
    Listed(HashSet<String>),
}

impl Audience {
    #[must_use]
    pub fn includes(&self, code: &str) -> bool {
        match self {
            Self::Friends => true,
            Self::Listed(codes) => codes.contains(code),
        }
    }
}

/// A peer's signaling link: whether a live transport connection can carry
/// messages to it. It is independent of admission, and it is the only place
/// a connection's outbound queue lives.
///
/// ```text
/// authentication ............................. -> Attached
/// Attached --Disconnect for its connection,
///            or a failed send on its queue ..... -> Detached { since: now, resume_until: now + grace }
/// Attached | Detached --resume, or a fresh
///            presenter authentication ......... -> Attached (the new connection)
/// Detached past resume_until ................. the token no longer resumes: the presenter's
///                                              room closes; a viewer is removed at
///                                              since + 2 × grace
/// ```
///
/// Invariants: only an attached link can send, and only to its own
/// connection, so a superseded socket can neither hear nor act for its
/// replacement. A detached link always carries its deadline, and detaching
/// again never moves it. A token resumes an attached link at any time, since a
/// client can notice a dead socket before the server's heartbeat does.
#[derive(Debug)]
enum Link {
    Attached {
        connection_id: String,
        outbound: mpsc::Sender<ServerMessage>,
        close: mpsc::UnboundedSender<()>,
    },
    Detached {
        since: OffsetDateTime,
        resume_until: OffsetDateTime,
    },
}

impl Link {
    fn attached(session: SessionHandle) -> Self {
        Self::Attached {
            connection_id: session.connection_id,
            outbound: session.outbound,
            close: session.close,
        }
    }

    const fn name(&self) -> &'static str {
        match self {
            Self::Attached { .. } => "attached",
            Self::Detached { .. } => "detached",
        }
    }

    const fn is_attached(&self) -> bool {
        matches!(self, Self::Attached { .. })
    }

    fn is_attached_to(&self, connection: &str) -> bool {
        matches!(self, Self::Attached { connection_id, .. } if connection_id == connection)
    }

    /// `Attached -> Detached`. Returns whether the link changed; a detached
    /// link keeps the deadline it already has.
    fn detach(&mut self, now: OffsetDateTime, grace: Duration) -> bool {
        if !self.is_attached() {
            return false;
        }
        *self = Self::Detached {
            since: now,
            resume_until: now + grace,
        };
        true
    }

    /// `Attached | Detached -> Attached` on `session`. Returns the superseded
    /// link; dropping it releases the old connection's queue.
    fn attach(&mut self, session: SessionHandle) -> Self {
        std::mem::replace(self, Self::attached(session))
    }

    /// Whether a resume token may take this link over at `now`.
    fn resumable(&self, now: OffsetDateTime) -> bool {
        match self {
            Self::Attached { .. } => true,
            Self::Detached { resume_until, .. } => now <= *resume_until,
        }
    }

    /// How long the link has been detached; `None` while attached.
    fn detached_for(&self, now: OffsetDateTime) -> Option<Duration> {
        match self {
            Self::Attached { .. } => None,
            Self::Detached { since, .. } => Some(now - *since),
        }
    }
}

/// Whether a viewer may exchange media with the presenter. It is independent
/// of the link: an approved viewer whose socket dropped is still approved and
/// resumes as such, and only the projection onto the wire's [`ViewerState`]
/// combines the two.
///
/// ```text
/// authentication, public or friends-only room -> Approved
/// authentication, approval-required room ..... -> Pending { requested_at }
/// Pending --presenter approves ............... -> Approved
/// Pending --presenter rejects ................ -> removed (told `ViewerRejected`)
/// Pending --requested_at + pending TTL ....... -> removed (told `ViewerRejected`, no request id)
/// Approved --resume requesting new transport--> ApprovedAwaitingOffer
/// ApprovedAwaitingOffer --notification queued or superseded--> Approved
/// Approved --presenter kicks ................. -> removed (told `ViewerKicked`)
/// ```
///
/// Removal is terminal and drops the record, so `Rejected` and `Kicked` are
/// never stored.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Admission {
    Pending { requested_at: OffsetDateTime },
    Approved,
    ApprovedAwaitingOffer,
}

/// Why the periodic sweep removes a viewer record.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Removal {
    /// The join request outlived the pending-viewer TTL unanswered.
    RequestExpired,
    /// The link stayed detached for twice its resume grace.
    LinkExpired,
}

#[derive(Debug)]
struct PeerSession {
    peer_id: String,
    display_name: Option<String>,
    friend_code: Option<String>,
    joined_at: OffsetDateTime,
    resume_digest: SecretDigest,
    /// How long the resume token outlives a detached link.
    resume_grace: Duration,
    link: Link,
}

impl PeerSession {
    fn detach(&mut self, now: OffsetDateTime) -> bool {
        let detached = self.link.detach(now, self.resume_grace);
        if detached {
            debug!(from = "attached", to = "detached", "peer link changed");
        }
        detached
    }

    fn attach(&mut self, session: SessionHandle) -> Link {
        let superseded = self.link.attach(session);
        debug!(
            from = superseded.name(),
            to = "attached",
            "peer link changed"
        );
        superseded
    }
}

#[derive(Debug)]
struct Viewer {
    peer: PeerSession,
    admission: Admission,
}

impl Viewer {
    const fn is_pending(&self) -> bool {
        matches!(self.admission, Admission::Pending { .. })
    }

    const fn is_approved(&self) -> bool {
        !self.is_pending()
    }

    /// The wire view of admission and link together.
    const fn viewer_state(&self) -> ViewerState {
        match (self.admission, self.peer.link.is_attached()) {
            (Admission::Pending { .. }, _) => ViewerState::Pending,
            (Admission::Approved | Admission::ApprovedAwaitingOffer, true) => ViewerState::Approved,
            (Admission::Approved | Admission::ApprovedAwaitingOffer, false) => {
                ViewerState::Disconnected
            }
        }
    }

    /// Each new socket supersedes the previous socket's transport request.
    fn resume_offer(&mut self, requested: bool) {
        if self.is_approved() {
            self.admission = if requested {
                Admission::ApprovedAwaitingOffer
            } else {
                Admission::Approved
            };
        }
    }

    fn notify_resume(
        &mut self,
        presenter: &mut PeerSession,
        now: OffsetDateTime,
        lost: &mut Vec<String>,
    ) {
        let message = ServerMessage::ViewerResumed {
            needs_offer: (self.admission == Admission::ApprovedAwaitingOffer).then_some(true),
            protocol_version: PROTOCOL_VERSION,
            server_timestamp: format_time(now),
            peer_id: self.peer.peer_id.clone(),
        };
        if try_send(presenter, message, now, lost) {
            self.resume_offer(false);
        }
    }

    /// Why the sweep removes this viewer at `now`, if it does.
    fn expiry(&self, now: OffsetDateTime, pending_ttl: Duration) -> Option<Removal> {
        if let Admission::Pending { requested_at } = self.admission
            && now - requested_at >= pending_ttl
        {
            return Some(Removal::RequestExpired);
        }
        // Keep a detached viewer around for one grace window past its resume
        // expiry, so a late resume gets a precise `SessionExpired` instead of
        // a generic authentication failure.
        self.peer
            .link
            .detached_for(now)
            .is_some_and(|detached| detached >= self.peer.resume_grace * 2)
            .then_some(Removal::LinkExpired)
    }

    fn snapshot(&self) -> PeerSnapshot {
        PeerSnapshot {
            peer_id: self.peer.peer_id.clone(),
            display_name: self.peer.display_name.clone(),
            role: PeerRole::Viewer,
            viewer_state: Some(self.viewer_state()),
            connected: self.peer.link.is_attached(),
            joined_at: format_time(self.peer.joined_at),
            friend_code: self.peer.friend_code.clone(),
        }
    }
}

/// Open rooms become terminally Closed on shutdown, close or presenter grace
/// expiry, and Expired on room TTL or missed first presenter authentication.
/// A viewer cannot claim a room. Once attached, even a detached presenter
/// retains the claim for the lifetime of the room.
pub struct RoomState {
    room_id: String,
    lifecycle: RoomLifecycle,
    sharing_state: SharingState,
    access_policy: RoomAccessPolicy,
    allowed_friend_codes: HashSet<String>,
    maximum_viewers: u8,
    maximum_viewers_hard_limit: u8,
    maximum_pending_viewers: usize,
    pending_viewer_ttl: Duration,
    presenter_resume_grace: Duration,
    viewer_resume_grace: Duration,
    created_at: OffsetDateTime,
    unclaimed_room_ttl: Duration,
    expires_at: OffsetDateTime,
    presenter_digest: SecretDigest,
    viewer_digest: SecretDigest,
    presenter: Option<PeerSession>,
    viewers: HashMap<String, Viewer>,
    /// Peers whose link a failed send detached since the room last told the
    /// others; see [`RoomState::settle_lost_links`].
    lost_links: Vec<String>,
    secrets: Arc<SecretDigestService>,
}

impl std::fmt::Debug for RoomState {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("RoomState")
            .field("room_id", &self.room_id)
            .field("lifecycle", &self.lifecycle)
            .field("sharing_state", &self.sharing_state)
            .field("access_policy", &self.access_policy)
            .field("maximum_viewers", &self.maximum_viewers)
            .field("created_at", &self.created_at)
            .field("expires_at", &self.expires_at)
            .field(
                "presenter_connected",
                &self
                    .presenter
                    .as_ref()
                    .is_some_and(|peer| peer.link.is_attached()),
            )
            .field("viewer_count", &self.viewers.len())
            .finish()
    }
}

impl RoomState {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        room_id: String,
        maximum_viewers: u8,
        access_policy: RoomAccessPolicy,
        allowed_friend_codes: HashSet<String>,
        created_at: OffsetDateTime,
        expires_at: OffsetDateTime,
        presenter_digest: SecretDigest,
        viewer_digest: SecretDigest,
        secrets: Arc<SecretDigestService>,
        config: &RoomActorConfig,
    ) -> CommandResult<Self> {
        if maximum_viewers == 0 || maximum_viewers > config.maximum_viewers_hard_limit {
            return Err(DomainError::InvalidCapacity);
        }
        Ok(Self {
            room_id,
            lifecycle: RoomLifecycle::Open,
            sharing_state: SharingState::Idle,
            access_policy,
            allowed_friend_codes,
            maximum_viewers,
            maximum_viewers_hard_limit: config.maximum_viewers_hard_limit,
            maximum_pending_viewers: config.maximum_pending_viewers,
            pending_viewer_ttl: config.pending_viewer_ttl,
            presenter_resume_grace: config.presenter_resume_grace,
            viewer_resume_grace: config.viewer_resume_grace,
            created_at,
            unclaimed_room_ttl: config.unclaimed_room_ttl,
            expires_at,
            presenter_digest,
            viewer_digest,
            presenter: None,
            viewers: HashMap::new(),
            lost_links: Vec::new(),
            secrets,
        })
    }

    #[must_use]
    pub fn snapshot(&self, now: OffsetDateTime) -> RoomSnapshot {
        let mut pending_viewers = self
            .viewers
            .values()
            .filter(|viewer| viewer.is_pending())
            .map(Viewer::snapshot)
            .collect::<Vec<_>>();
        let mut approved_viewers = self
            .viewers
            .values()
            .filter(|viewer| viewer.is_approved())
            .map(Viewer::snapshot)
            .collect::<Vec<_>>();
        pending_viewers.sort_by(|left, right| left.joined_at.cmp(&right.joined_at));
        approved_viewers.sort_by(|left, right| left.joined_at.cmp(&right.joined_at));
        RoomSnapshot {
            room_id: self.room_id.clone(),
            lifecycle: self.lifecycle,
            sharing_state: self.sharing_state,
            access_policy: self.access_policy,
            maximum_viewers: self.maximum_viewers,
            expires_at: format_time(self.expires_at),
            expires_in_seconds: u64::try_from((self.expires_at - now).whole_seconds()).unwrap_or(0),
            presenter_connected: self
                .presenter
                .as_ref()
                .is_some_and(|peer| peer.link.is_attached()),
            pending_viewers,
            approved_viewers,
        }
    }

    /// Approved viewers, including ones inside their resume grace window.
    #[must_use]
    pub fn approved_viewer_count(&self) -> u32 {
        let count = self
            .viewers
            .values()
            .filter(|viewer| viewer.is_approved())
            .count();
        u32::try_from(count).unwrap_or(u32::MAX)
    }

    #[must_use]
    pub const fn sharing_state(&self) -> SharingState {
        self.sharing_state
    }

    #[must_use]
    pub const fn lifecycle(&self) -> RoomLifecycle {
        self.lifecycle
    }

    fn deadline_reached(&self, now: OffsetDateTime) -> bool {
        now >= self.expires_at
            || (self.presenter.is_none() && now - self.created_at >= self.unclaimed_room_ttl)
    }

    fn ensure_open(&self, now: OffsetDateTime) -> CommandResult {
        if self.deadline_reached(now) || self.lifecycle == RoomLifecycle::Expired {
            return Err(DomainError::RoomExpired);
        }
        if self.lifecycle == RoomLifecycle::Closed {
            return Err(DomainError::RoomClosed);
        }
        Ok(())
    }

    /// Whether `credential` is this room's presenter secret. A pure check: no
    /// session is created or touched.
    #[must_use]
    pub fn verify_presenter(&self, credential: &SecretString) -> bool {
        self.secrets.verify(
            &self.presenter_digest,
            &self.secrets.presenter_digest(credential),
        )
    }

    fn audience(&self) -> Audience {
        match self.access_policy {
            RoomAccessPolicy::Public | RoomAccessPolicy::ApprovalRequired => Audience::Friends,
            RoomAccessPolicy::FriendsOnly => Audience::Listed(self.allowed_friend_codes.clone()),
        }
    }

    fn authenticate_presenter(
        &mut self,
        credential: &SecretString,
        session: SessionHandle,
        now: OffsetDateTime,
    ) -> CommandResult<AuthOutcome> {
        self.ensure_open(now)?;
        if !self.verify_presenter(credential) {
            return Err(DomainError::AuthenticationFailed);
        }
        let resume_token = self.secrets.generate_resume_token();
        let resume_digest = self.secrets.resume_digest(&resume_token);
        let connection_id = session.connection_id.clone();
        // The presenter keeps its peer id across authentications, so viewers'
        // signal routes stay valid; only the link and the token are new.
        let (peer_id, superseded) = if let Some(presenter) = self.presenter.as_mut() {
            presenter.resume_digest = resume_digest;
            (presenter.peer_id.clone(), Some(presenter.attach(session)))
        } else {
            let peer_id = self.secrets.generate_peer_id();
            self.presenter = Some(PeerSession {
                peer_id: peer_id.clone(),
                display_name: None,
                friend_code: None,
                joined_at: now,
                resume_digest,
                resume_grace: self.presenter_resume_grace,
                link: Link::attached(session),
            });
            (peer_id, None)
        };
        if superseded.is_some_and(|link| !link.is_attached()) {
            // A reload, a new tab or a restarted browser inside the grace
            // window: viewers were told the presenter left, so tell them it
            // is back, which also re-enables their ICE recovery.
            self.broadcast_viewers(
                ServerMessage::PresenterResumed {
                    protocol_version: PROTOCOL_VERSION,
                    server_timestamp: format_time(now),
                },
                now,
            );
        }
        self.deliver_pending_offers(now);
        self.reset_sharing(now);
        Ok(AuthOutcome {
            room_id: self.room_id.clone(),
            peer_id,
            connection_id,
            role: PeerRole::Presenter,
            resume_token,
            resume_expires_at: now + self.presenter_resume_grace,
            snapshot: self.snapshot(now),
            resumed: false,
        })
    }

    /// A fresh presenter authentication is a new connection that has
    /// captured nothing yet, so whatever an earlier connection was sharing
    /// ended with it. Viewers hear the change; the presenter reads it from
    /// its authentication snapshot. Resuming keeps the state.
    fn reset_sharing(&mut self, now: OffsetDateTime) {
        if self.sharing_state == SharingState::Idle {
            return;
        }
        debug!(from = ?self.sharing_state, to = ?SharingState::Idle, "sharing state reset by a fresh presenter authentication");
        self.sharing_state = SharingState::Idle;
        self.broadcast_all_viewers(
            ServerMessage::RoomSharingStateUpdated {
                protocol_version: PROTOCOL_VERSION,
                request_id: "presenter-authenticated".to_owned(),
                server_timestamp: format_time(now),
                sharing_state: SharingState::Idle,
            },
            now,
        );
    }

    fn authenticate_viewer(
        &mut self,
        credential: &SecretString,
        display_name: Option<String>,
        friend_code: Option<String>,
        session: SessionHandle,
        now: OffsetDateTime,
    ) -> CommandResult<AuthOutcome> {
        self.ensure_open(now)?;
        if !self
            .secrets
            .verify(&self.viewer_digest, &self.secrets.viewer_digest(credential))
        {
            return Err(DomainError::AuthenticationFailed);
        }
        if self.access_policy == RoomAccessPolicy::FriendsOnly {
            // The transport verified the Ed25519 proof behind this code; the
            // room only decides whether that code is on the allowlist.
            let Some(code) = friend_code.as_deref() else {
                return Err(DomainError::IdentityRequired);
            };
            if !self.allowed_friend_codes.contains(code) {
                return Err(DomainError::AuthenticationFailed);
            }
        }
        // Friends-only admits like Public once the identity is proven.
        let auto_approved = self.access_policy != RoomAccessPolicy::ApprovalRequired;
        if auto_approved {
            if usize::try_from(self.approved_viewer_count()).unwrap_or(usize::MAX)
                >= usize::from(self.maximum_viewers)
            {
                return Err(DomainError::RoomFull);
            }
        } else {
            let pending_count = self
                .viewers
                .values()
                .filter(|viewer| viewer.is_pending())
                .count();
            if pending_count >= self.maximum_pending_viewers {
                return Err(DomainError::PendingViewerLimitReached);
            }
        }
        let peer_id = self.secrets.generate_peer_id();
        let resume_token = self.secrets.generate_resume_token();
        let connection_id = session.connection_id.clone();
        let viewer = Viewer {
            peer: PeerSession {
                peer_id: peer_id.clone(),
                display_name: display_name.and_then(|name| sanitize_display_name(&name)),
                friend_code,
                joined_at: now,
                resume_digest: self.secrets.resume_digest(&resume_token),
                resume_grace: self.viewer_resume_grace,
                link: Link::attached(session),
            },
            admission: if auto_approved {
                Admission::Approved
            } else {
                Admission::Pending { requested_at: now }
            },
        };
        let viewer_snapshot = viewer.snapshot();
        self.viewers.insert(peer_id.clone(), viewer);
        if auto_approved {
            self.send_snapshot_to_presenter(now);
        } else {
            self.send_presenter(
                ServerMessage::ViewerPending {
                    protocol_version: PROTOCOL_VERSION,
                    server_timestamp: format_time(now),
                    viewer: viewer_snapshot,
                },
                now,
            );
        }
        Ok(AuthOutcome {
            room_id: self.room_id.clone(),
            peer_id,
            connection_id,
            role: PeerRole::Viewer,
            resume_token,
            resume_expires_at: now + self.viewer_resume_grace,
            snapshot: self.snapshot(now),
            resumed: false,
        })
    }

    fn deliver_pending_offers(&mut self, now: OffsetDateTime) {
        let Some(presenter) = &mut self.presenter else {
            return;
        };
        for viewer in self.viewers.values_mut() {
            if viewer.admission == Admission::ApprovedAwaitingOffer
                && viewer.peer.link.is_attached()
            {
                viewer.notify_resume(presenter, now, &mut self.lost_links);
            }
        }
    }

    fn resume(
        &mut self,
        token: &SecretString,
        needs_offer: bool,
        session: SessionHandle,
        now: OffsetDateTime,
    ) -> CommandResult<AuthOutcome> {
        self.ensure_open(now)?;
        let digest = self.secrets.resume_digest(token);
        let connection_id = session.connection_id.clone();
        // Match the token first and check the grace window second, so a valid
        // token presented too late yields `SessionExpired` (a signal to fall
        // back to fresh authentication) rather than a generic failure.
        if let Some(presenter) = self.presenter.as_mut()
            && self.secrets.verify(&presenter.resume_digest, &digest)
        {
            if !presenter.link.resumable(now) {
                return Err(DomainError::SessionExpired);
            }
            let peer_id = presenter.peer_id.clone();
            let was_attached = presenter.attach(session).is_attached();
            self.deliver_pending_offers(now);
            if !was_attached {
                self.broadcast_viewers(
                    ServerMessage::PresenterResumed {
                        protocol_version: PROTOCOL_VERSION,
                        server_timestamp: format_time(now),
                    },
                    now,
                );
            }
            return Ok(AuthOutcome {
                room_id: self.room_id.clone(),
                peer_id,
                connection_id,
                role: PeerRole::Presenter,
                resume_token: token.clone(),
                resume_expires_at: now + self.presenter_resume_grace,
                snapshot: self.snapshot(now),
                resumed: true,
            });
        }
        let viewer_id = self
            .viewers
            .iter()
            .find(|(_, viewer)| self.secrets.verify(&viewer.peer.resume_digest, &digest))
            .map(|(peer_id, _)| peer_id.clone());
        if let Some(viewer_id) = viewer_id
            && let Some(viewer) = self.viewers.get_mut(&viewer_id)
        {
            if !viewer.peer.link.resumable(now) {
                return Err(DomainError::SessionExpired);
            }
            let was_attached = viewer.peer.attach(session).is_attached();
            viewer.resume_offer(needs_offer);
            if (!was_attached || viewer.admission == Admission::ApprovedAwaitingOffer)
                && let Some(presenter) = &mut self.presenter
            {
                viewer.notify_resume(presenter, now, &mut self.lost_links);
            }
            return Ok(AuthOutcome {
                room_id: self.room_id.clone(),
                peer_id: viewer_id,
                connection_id,
                role: PeerRole::Viewer,
                resume_token: token.clone(),
                resume_expires_at: now + self.viewer_resume_grace,
                snapshot: self.snapshot(now),
                resumed: true,
            });
        }
        Err(DomainError::AuthenticationFailed)
    }

    fn ensure_presenter(&self, source_peer_id: &str) -> CommandResult {
        if self
            .presenter
            .as_ref()
            .is_some_and(|peer| peer.peer_id == source_peer_id)
        {
            Ok(())
        } else {
            Err(DomainError::AuthorizationDenied)
        }
    }

    fn ensure_connection(&self, source: &ConnectionIdentity) -> CommandResult {
        let active = self
            .presenter
            .as_ref()
            .filter(|peer| peer.peer_id == source.peer_id)
            .or_else(|| self.viewers.get(&source.peer_id).map(|viewer| &viewer.peer))
            .is_some_and(|peer| peer.link.is_attached_to(&source.connection_id));
        if active {
            Ok(())
        } else {
            Err(DomainError::AuthorizationDenied)
        }
    }

    fn approve(
        &mut self,
        source: &str,
        target: &str,
        request_id: String,
        now: OffsetDateTime,
    ) -> CommandResult {
        self.ensure_open(now)?;
        self.ensure_presenter(source)?;
        if usize::try_from(self.approved_viewer_count()).unwrap_or(usize::MAX)
            >= usize::from(self.maximum_viewers)
        {
            return Err(DomainError::RoomFull);
        }
        let viewer = self
            .viewers
            .get_mut(target)
            .ok_or(DomainError::ViewerNotFound)?;
        if !viewer.is_pending() {
            return Err(DomainError::AuthorizationDenied);
        }
        // A detached request may be approved too: the record then reads
        // `Disconnected`, and the viewer learns its admission when it resumes.
        viewer.admission = Admission::Approved;
        debug!(
            from = "pending",
            to = "approved",
            "viewer admission changed"
        );
        try_send(
            &mut viewer.peer,
            ServerMessage::ViewerApproved {
                protocol_version: PROTOCOL_VERSION,
                request_id: Some(request_id),
                server_timestamp: format_time(now),
                peer_id: target.to_owned(),
            },
            now,
            &mut self.lost_links,
        );
        self.send_snapshot_to_presenter(now);
        Ok(())
    }

    fn reject(
        &mut self,
        source: &str,
        target: &str,
        request_id: String,
        now: OffsetDateTime,
    ) -> CommandResult {
        self.ensure_presenter(source)?;
        let mut viewer = self
            .viewers
            .remove(target)
            .ok_or(DomainError::ViewerNotFound)?;
        if !viewer.is_pending() {
            self.viewers.insert(target.to_owned(), viewer);
            return Err(DomainError::AuthorizationDenied);
        }
        debug!(from = "pending", to = "removed", "viewer admission changed");
        try_send(
            &mut viewer.peer,
            ServerMessage::ViewerRejected {
                protocol_version: PROTOCOL_VERSION,
                request_id: Some(request_id),
                server_timestamp: format_time(now),
                peer_id: target.to_owned(),
            },
            now,
            &mut self.lost_links,
        );
        self.send_snapshot_to_presenter(now);
        Ok(())
    }

    fn kick(
        &mut self,
        source: &str,
        target: &str,
        request_id: String,
        now: OffsetDateTime,
    ) -> CommandResult {
        self.ensure_presenter(source)?;
        let mut viewer = self
            .viewers
            .remove(target)
            .ok_or(DomainError::ViewerNotFound)?;
        if !viewer.is_approved() {
            self.viewers.insert(target.to_owned(), viewer);
            return Err(DomainError::ViewerNotApproved);
        }
        debug!(
            from = "approved",
            to = "removed",
            "viewer admission changed"
        );
        try_send(
            &mut viewer.peer,
            ServerMessage::ViewerKicked {
                protocol_version: PROTOCOL_VERSION,
                request_id: Some(request_id),
                server_timestamp: format_time(now),
                peer_id: target.to_owned(),
            },
            now,
            &mut self.lost_links,
        );
        self.send_snapshot_to_presenter(now);
        Ok(())
    }

    fn update_capacity(
        &mut self,
        source: &str,
        maximum_viewers: u8,
        request_id: String,
        now: OffsetDateTime,
    ) -> CommandResult {
        self.ensure_presenter(source)?;
        if maximum_viewers == 0 || maximum_viewers > self.maximum_viewers_hard_limit {
            return Err(DomainError::InvalidCapacity);
        }
        self.maximum_viewers = maximum_viewers;
        self.send_presenter(
            ServerMessage::RoomCapacityUpdated {
                protocol_version: PROTOCOL_VERSION,
                request_id,
                server_timestamp: format_time(now),
                maximum_viewers,
            },
            now,
        );
        self.send_snapshot_to_presenter(now);
        Ok(())
    }

    fn update_sharing_state(
        &mut self,
        source: &str,
        sharing_state: SharingState,
        request_id: String,
        now: OffsetDateTime,
    ) -> CommandResult {
        self.ensure_open(now)?;
        self.ensure_presenter(source)?;
        self.sharing_state = sharing_state;
        let message = ServerMessage::RoomSharingStateUpdated {
            protocol_version: PROTOCOL_VERSION,
            request_id,
            server_timestamp: format_time(now),
            sharing_state,
        };
        self.send_presenter(message.clone(), now);
        self.broadcast_all_viewers(message, now);
        Ok(())
    }

    fn update_viewer_display_name(
        &mut self,
        source: &str,
        display_name: Option<String>,
        request_id: String,
        now: OffsetDateTime,
    ) -> CommandResult {
        self.ensure_open(now)?;
        let display_name = display_name.and_then(|name| sanitize_display_name(&name));
        {
            let viewer = self
                .viewers
                .get_mut(source)
                .ok_or(DomainError::AuthorizationDenied)?;
            viewer.peer.display_name = display_name.clone();
            let peer_id = viewer.peer.peer_id.clone();
            try_send(
                &mut viewer.peer,
                ServerMessage::ViewerDisplayNameUpdated {
                    protocol_version: PROTOCOL_VERSION,
                    request_id,
                    server_timestamp: format_time(now),
                    peer_id,
                    display_name,
                },
                now,
                &mut self.lost_links,
            );
        }
        debug!("viewer display name updated");
        self.send_snapshot_to_presenter(now);
        Ok(())
    }

    fn route_signal(
        &mut self,
        source: &str,
        destination: &str,
        request_id: String,
        signal: RoutedSignal,
        now: OffsetDateTime,
    ) -> CommandResult {
        self.ensure_open(now)?;
        let source_role = self
            .peer_role(source)
            .ok_or(DomainError::AuthorizationDenied)?;
        let destination_role = self
            .peer_role(destination)
            .ok_or(DomainError::InvalidDestination)?;
        SignalingAuthorizationService::authorize(source_role, destination_role, &signal)?;
        if source_role == PeerRole::Viewer && !self.viewer_is_approved(source) {
            return Err(DomainError::ViewerNotApproved);
        }
        if destination_role == PeerRole::Viewer && !self.viewer_is_approved(destination) {
            return Err(DomainError::ViewerNotApproved);
        }
        let message = match signal {
            RoutedSignal::Offer { sdp, ice_restart } => ServerMessage::SignalOffer {
                protocol_version: PROTOCOL_VERSION,
                request_id,
                server_timestamp: format_time(now),
                source_peer_id: source.to_owned(),
                sdp,
                ice_restart,
            },
            RoutedSignal::Answer { sdp } => ServerMessage::SignalAnswer {
                protocol_version: PROTOCOL_VERSION,
                request_id,
                server_timestamp: format_time(now),
                source_peer_id: source.to_owned(),
                sdp,
            },
            RoutedSignal::IceCandidate {
                candidate,
                sdp_mid,
                sdp_m_line_index,
            } => ServerMessage::SignalIceCandidate {
                protocol_version: PROTOCOL_VERSION,
                request_id,
                server_timestamp: format_time(now),
                source_peer_id: source.to_owned(),
                candidate,
                sdp_mid,
                sdp_m_line_index,
            },
            RoutedSignal::IceRestart => ServerMessage::SignalIceRestart {
                protocol_version: PROTOCOL_VERSION,
                request_id,
                server_timestamp: format_time(now),
                source_peer_id: source.to_owned(),
            },
        };
        self.send_to_peer(destination, message, now)
    }

    fn peer_role(&self, peer_id: &str) -> Option<PeerRole> {
        if self
            .presenter
            .as_ref()
            .is_some_and(|presenter| presenter.peer_id == peer_id)
        {
            Some(PeerRole::Presenter)
        } else {
            self.viewers
                .contains_key(peer_id)
                .then_some(PeerRole::Viewer)
        }
    }

    fn viewer_is_approved(&self, peer_id: &str) -> bool {
        self.viewers.get(peer_id).is_some_and(Viewer::is_approved)
    }

    fn send_to_peer(
        &mut self,
        peer_id: &str,
        message: ServerMessage,
        now: OffsetDateTime,
    ) -> CommandResult {
        let peer = if let Some(presenter) = self
            .presenter
            .as_mut()
            .filter(|peer| peer.peer_id == peer_id)
        {
            presenter
        } else {
            &mut self
                .viewers
                .get_mut(peer_id)
                .ok_or(DomainError::InvalidDestination)?
                .peer
        };
        if try_send(peer, message, now, &mut self.lost_links) {
            Ok(())
        } else {
            Err(DomainError::Unavailable)
        }
    }

    fn send_presenter(&mut self, message: ServerMessage, now: OffsetDateTime) {
        if let Some(presenter) = self.presenter.as_mut() {
            try_send(presenter, message, now, &mut self.lost_links);
        }
    }

    /// Sends to approved viewers. A detached viewer cannot receive, so this
    /// reaches exactly those whose wire state reads `Approved`.
    fn broadcast_viewers(&mut self, message: ServerMessage, now: OffsetDateTime) {
        for viewer in self.viewers.values_mut() {
            if viewer.is_approved() {
                try_send(&mut viewer.peer, message.clone(), now, &mut self.lost_links);
            }
        }
    }

    /// Sends to every attached viewer, pending ones included.
    fn broadcast_all_viewers(&mut self, message: ServerMessage, now: OffsetDateTime) {
        for viewer in self.viewers.values_mut() {
            try_send(&mut viewer.peer, message.clone(), now, &mut self.lost_links);
        }
    }

    fn send_snapshot_to_presenter(&mut self, now: OffsetDateTime) {
        if !self
            .presenter
            .as_ref()
            .is_some_and(|peer| peer.link.is_attached())
        {
            return;
        }
        let snapshot = self.snapshot(now);
        self.send_presenter(
            ServerMessage::RoomSnapshot {
                protocol_version: PROTOCOL_VERSION,
                server_timestamp: format_time(now),
                snapshot,
            },
            now,
        );
    }

    /// The transport closed `session`. Only the peer still attached to that
    /// exact connection detaches, so a superseded socket closing late cannot
    /// disturb its replacement.
    fn disconnect(&mut self, session: &ConnectionIdentity, now: OffsetDateTime) {
        let detached = if let Some(presenter) = self
            .presenter
            .as_mut()
            .filter(|peer| peer.peer_id == session.peer_id)
        {
            presenter.link.is_attached_to(&session.connection_id) && presenter.detach(now)
        } else if let Some(viewer) = self.viewers.get_mut(&session.peer_id) {
            viewer.peer.link.is_attached_to(&session.connection_id) && viewer.peer.detach(now)
        } else {
            false
        };
        if detached {
            self.announce_detached(&session.peer_id, now);
        }
    }

    /// The transport gave up on `connection_id` before its authentication
    /// completed. If the room had already committed a peer to it, that peer
    /// detaches as on [`disconnect`](Self::disconnect), so it expires on
    /// schedule instead of lingering attached to a dead connection.
    fn abandon(&mut self, connection_id: &str, now: OffsetDateTime) {
        let peer_id = self
            .presenter
            .iter()
            .chain(self.viewers.values().map(|viewer| &viewer.peer))
            .find(|peer| peer.link.is_attached_to(connection_id))
            .map(|peer| peer.peer_id.clone());
        if let Some(peer_id) = peer_id {
            self.disconnect(
                &ConnectionIdentity {
                    peer_id,
                    connection_id: connection_id.to_owned(),
                },
                now,
            );
        }
    }

    /// Tells the rest of the room that `peer_id`'s link detached: viewers
    /// learn the presenter is gone; the presenter gets a snapshot showing the
    /// viewer disconnected.
    fn announce_detached(&mut self, peer_id: &str, now: OffsetDateTime) {
        if self
            .presenter
            .as_ref()
            .is_some_and(|presenter| presenter.peer_id == peer_id)
        {
            self.broadcast_viewers(
                ServerMessage::PresenterDisconnected {
                    protocol_version: PROTOCOL_VERSION,
                    server_timestamp: format_time(now),
                },
                now,
            );
        } else if self.viewers.contains_key(peer_id) {
            self.send_snapshot_to_presenter(now);
        }
    }

    /// Announces every link a failed send detached, as a `Disconnect` would
    /// have. The transport's own `Disconnect` that follows finds the link
    /// already detached and does nothing, so each detach is announced once.
    /// Announcing can lose further links; each peer detaches at most once, so
    /// this ends.
    fn settle_lost_links(&mut self, now: OffsetDateTime) {
        while let Some(peer_id) = self.lost_links.pop() {
            self.announce_detached(&peer_id, now);
        }
    }

    fn leave(&mut self, session: &ConnectionIdentity, now: OffsetDateTime) {
        if self.ensure_connection(session).is_err() {
            return;
        }
        let peer_id = &session.peer_id;
        if self
            .presenter
            .as_ref()
            .is_some_and(|peer| peer.peer_id == *peer_id)
        {
            self.close(now, false);
        } else if self.viewers.remove(peer_id).is_some() {
            self.send_presenter(
                ServerMessage::ViewerLeft {
                    protocol_version: PROTOCOL_VERSION,
                    server_timestamp: format_time(now),
                    peer_id: peer_id.to_owned(),
                },
                now,
            );
            self.send_snapshot_to_presenter(now);
        }
    }

    fn expire_stale(&mut self, now: OffsetDateTime) {
        if self.deadline_reached(now) {
            self.lifecycle = RoomLifecycle::Expired;
            self.close(now, true);
            return;
        }
        if self
            .presenter
            .as_ref()
            .and_then(|presenter| presenter.link.detached_for(now))
            .is_some_and(|detached| detached >= self.presenter_resume_grace)
        {
            self.close(now, false);
            return;
        }
        let expired = self
            .viewers
            .iter()
            .filter_map(|(peer_id, viewer)| {
                viewer
                    .expiry(now, self.pending_viewer_ttl)
                    .map(|reason| (peer_id.clone(), reason))
            })
            .collect::<Vec<_>>();
        if expired.is_empty() {
            return;
        }
        for (peer_id, reason) in expired {
            let Some(mut viewer) = self.viewers.remove(&peer_id) else {
                continue;
            };
            debug!(?reason, "viewer removed by the sweep");
            if reason == Removal::RequestExpired {
                // The request ended without a decision. Say so the way a
                // rejection does (with no request id, since nobody asked),
                // instead of leaving the viewer awaiting approval forever.
                try_send(
                    &mut viewer.peer,
                    ServerMessage::ViewerRejected {
                        protocol_version: PROTOCOL_VERSION,
                        request_id: None,
                        server_timestamp: format_time(now),
                        peer_id,
                    },
                    now,
                    &mut self.lost_links,
                );
            }
        }
        // The presenter would otherwise keep listing records that are gone,
        // and approving one would fail with `ViewerNotFound`.
        self.send_snapshot_to_presenter(now);
    }

    fn close(&mut self, now: OffsetDateTime, expired: bool) {
        self.lifecycle = if expired {
            RoomLifecycle::Expired
        } else {
            RoomLifecycle::Closed
        };
        let message = if expired {
            ServerMessage::RoomExpired {
                protocol_version: PROTOCOL_VERSION,
                server_timestamp: format_time(now),
            }
        } else {
            ServerMessage::RoomClosed {
                protocol_version: PROTOCOL_VERSION,
                server_timestamp: format_time(now),
            }
        };
        if let Some(presenter) = self.presenter.as_mut() {
            try_send(presenter, message.clone(), now, &mut self.lost_links);
        }
        for viewer in self.viewers.values_mut() {
            try_send(&mut viewer.peer, message.clone(), now, &mut self.lost_links);
        }
    }
}

/// Queues `message` on the peer's link; a detached link sends nothing. A
/// send that fails (a full or closed queue) asks the transport to close and
/// detaches the link with its deadline, as a `Disconnect` would, and records
/// the peer in `lost` so the room can announce it (see
/// [`RoomState::settle_lost_links`]).
fn try_send(
    peer: &mut PeerSession,
    message: ServerMessage,
    now: OffsetDateTime,
    lost: &mut Vec<String>,
) -> bool {
    let Link::Attached {
        outbound, close, ..
    } = &peer.link
    else {
        return false;
    };
    match outbound.try_send(message) {
        Ok(()) => true,
        Err(error) => {
            warn!(error = %error, "peer outbound queue unavailable");
            let _ = close.send(());
            if peer.detach(now) {
                lost.push(peer.peer_id.clone());
            }
            false
        }
    }
}

pub struct SignalingAuthorizationService;

impl SignalingAuthorizationService {
    pub fn authorize(
        source: PeerRole,
        destination: PeerRole,
        signal: &RoutedSignal,
    ) -> CommandResult {
        if source == destination {
            return Err(DomainError::AuthorizationDenied);
        }
        match (source, signal) {
            (
                PeerRole::Presenter,
                RoutedSignal::Offer { .. }
                | RoutedSignal::IceCandidate { .. }
                | RoutedSignal::IceRestart,
            ) => Ok(()),
            (
                PeerRole::Viewer,
                RoutedSignal::Answer { .. }
                | RoutedSignal::IceCandidate { .. }
                | RoutedSignal::IceRestart,
            ) => Ok(()),
            _ => Err(DomainError::AuthorizationDenied),
        }
    }
}

/// A change of observable room state, emitted by the room actor for listeners
/// outside the room (such as friend presence). The registry stays unaware of
/// who listens; the server wires the receiving end.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RoomEvent {
    /// The approved viewer count or sharing state changed.
    Updated {
        room_id: String,
        approved_viewers: u32,
        sharing_state: SharingState,
    },
    /// The room closed or expired.
    Closed { room_id: String, expired: bool },
}

type RegistryMap = Arc<RwLock<HashMap<String, mpsc::Sender<RoomCommand>>>>;

#[derive(Clone)]
pub struct RoomRegistry {
    rooms: RegistryMap,
    unclaimed: Arc<Semaphore>,
    secrets: Arc<SecretDigestService>,
    clock: Arc<dyn Clock>,
    config: RoomActorConfig,
    events: Option<mpsc::Sender<RoomEvent>>,
}

impl std::fmt::Debug for RoomRegistry {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("RoomRegistry")
            .field("config", &self.config)
            .finish_non_exhaustive()
    }
}

impl RoomRegistry {
    #[must_use]
    pub fn new(secrets: Arc<SecretDigestService>, config: RoomActorConfig) -> Self {
        Self::with_clock(secrets, config, Arc::new(SystemClock))
    }

    #[must_use]
    pub fn with_clock(
        secrets: Arc<SecretDigestService>,
        config: RoomActorConfig,
        clock: Arc<dyn Clock>,
    ) -> Self {
        Self {
            rooms: Arc::new(RwLock::new(HashMap::new())),
            unclaimed: Arc::new(Semaphore::new(config.maximum_unclaimed_rooms)),
            secrets,
            clock,
            config,
            events: None,
        }
    }

    /// Emits [`RoomEvent`]s from every room actor onto `events`. A slow live
    /// receiver applies backpressure so presence cannot silently diverge from
    /// authoritative room state; a dropped receiver is skipped immediately.
    #[must_use]
    pub fn with_events(mut self, events: mpsc::Sender<RoomEvent>) -> Self {
        self.events = Some(events);
        self
    }

    pub async fn create_room(
        &self,
        maximum_viewers: u8,
        ttl: Duration,
        access_policy: RoomAccessPolicy,
        allowed_friend_codes: Vec<String>,
    ) -> CommandResult<CreateRoomOutcome> {
        if maximum_viewers == 0 || maximum_viewers > self.config.maximum_viewers_hard_limit {
            return Err(DomainError::InvalidCapacity);
        }
        let generated = self.secrets.generate_room_secrets();
        let presenter_digest = self.secrets.presenter_digest(&generated.presenter_secret);
        let viewer_digest = self.secrets.viewer_digest(&generated.viewer_secret);
        let now = self.clock.now();
        let expires_at = now + ttl;
        let state = RoomState::new(
            generated.room_id.clone(),
            maximum_viewers,
            access_policy,
            allowed_friend_codes.into_iter().collect(),
            now,
            expires_at,
            presenter_digest,
            viewer_digest,
            Arc::clone(&self.secrets),
            &self.config,
        )?;
        // Reserve capacity and publish the command channel atomically. No
        // suspension point between insertion and spawning the owning actor.
        let (receiver, permit) = {
            let mut rooms = self.rooms.write().await;
            if rooms.len() >= self.config.maximum_rooms {
                return Err(DomainError::RoomCapacityReached);
            }
            let permit = Arc::clone(&self.unclaimed)
                .try_acquire_owned()
                .map_err(|_| DomainError::RoomCapacityReached)?;
            let (sender, receiver) = mpsc::channel(256);
            rooms.insert(generated.room_id.clone(), sender);
            (receiver, permit)
        };
        let rooms = Arc::clone(&self.rooms);
        let room_id = generated.room_id.clone();
        let clock = Arc::clone(&self.clock);
        let events = self.events.clone();
        tokio::spawn(async move {
            run_room_actor(state, receiver, clock, events, permit).await;
            rooms.write().await.remove(&room_id);
            debug!("room actor removed from registry");
        });
        Ok(CreateRoomOutcome {
            room_id: generated.room_id,
            presenter_secret: generated.presenter_secret,
            viewer_secret: generated.viewer_secret,
            expires_at,
            maximum_viewers,
            access_policy,
        })
    }

    pub async fn sender(&self, room_id: &str) -> CommandResult<mpsc::Sender<RoomCommand>> {
        self.rooms
            .read()
            .await
            .get(room_id)
            .cloned()
            .ok_or(DomainError::RoomNotFound)
    }

    pub async fn dispatch(&self, room_id: &str, command: RoomCommand) -> CommandResult {
        let sender = self.sender(room_id).await?;
        sender
            .send(command)
            .await
            .map_err(|_| DomainError::Unavailable)
    }

    pub async fn len(&self) -> usize {
        self.rooms.read().await.len()
    }

    #[must_use]
    pub fn unclaimed_count(&self) -> usize {
        self.config.maximum_unclaimed_rooms - self.unclaimed.available_permits()
    }

    pub async fn is_empty(&self) -> bool {
        self.rooms.read().await.is_empty()
    }

    /// Point-in-time backlog across live actors, without exposing room ids.
    pub async fn queue_depth(&self) -> (usize, usize) {
        self.rooms
            .read()
            .await
            .values()
            .fold((0, 0), |(depth, full), sender| {
                let available = sender.capacity();
                (
                    depth + sender.max_capacity() - available,
                    full + usize::from(available == 0),
                )
            })
    }

    pub async fn shutdown(&self) {
        let senders = self
            .rooms
            .read()
            .await
            .values()
            .cloned()
            .collect::<Vec<_>>();
        for sender in senders {
            let _ = sender.send(RoomCommand::Shutdown).await;
        }
    }
}

async fn run_room_actor(
    mut room: RoomState,
    mut commands: mpsc::Receiver<RoomCommand>,
    clock: Arc<dyn Clock>,
    events: Option<mpsc::Sender<RoomEvent>>,
    permit: OwnedSemaphorePermit,
) {
    // Released on the first successful claim or when an unclaimed actor exits.
    let mut unclaimed = Some(permit);
    let mut interval = tokio::time::interval(std::time::Duration::from_secs(1));
    interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    let mut announced = (room.approved_viewer_count(), room.sharing_state());
    loop {
        tokio::select! {
            _ = interval.tick() => {
                let now = clock.now();
                room.expire_stale(now);
                room.settle_lost_links(now);
                if room.lifecycle != RoomLifecycle::Open { break; }
                emit_room_update(&room, &events, &mut announced).await;
            }
            command = commands.recv() => {
                let Some(command) = command else { break; };
                let now = clock.now();
                match command {
                    RoomCommand::AuthenticatePresenter { credential, session, reply } => {
                        let result = room.authenticate_presenter(&credential, session, now);
                        if result.is_ok() {
                            unclaimed.take();
                        }
                        let _ = reply.send(result);
                    }
                    RoomCommand::AuthenticateViewer { credential, display_name, friend_code, session, reply } => {
                        let _ = reply.send(room.authenticate_viewer(&credential, display_name, friend_code, session, now));
                    }
                    RoomCommand::Resume { resume_token, needs_offer, session, reply } => {
                        let _ = reply.send(room.resume(&resume_token, needs_offer, session, now));
                    }
                    RoomCommand::Approve { source, target_peer_id, request_id, reply } => {
                        let result = room.ensure_connection(&source).and_then(|()| room.approve(&source.peer_id, &target_peer_id, request_id, now));
                        let _ = reply.send(result);
                    }
                    RoomCommand::Reject { source, target_peer_id, request_id, reply } => {
                        let result = room.ensure_connection(&source).and_then(|()| room.reject(&source.peer_id, &target_peer_id, request_id, now));
                        let _ = reply.send(result);
                    }
                    RoomCommand::Kick { source, target_peer_id, request_id, reply } => {
                        let result = room.ensure_connection(&source).and_then(|()| room.kick(&source.peer_id, &target_peer_id, request_id, now));
                        let _ = reply.send(result);
                    }
                    RoomCommand::UpdateCapacity { source, maximum_viewers, request_id, reply } => {
                        let result = room.ensure_connection(&source).and_then(|()| room.update_capacity(&source.peer_id, maximum_viewers, request_id, now));
                        let _ = reply.send(result);
                    }
                    RoomCommand::UpdateSharingState { source, sharing_state, request_id, reply } => {
                        let result = room.ensure_connection(&source).and_then(|()| room.update_sharing_state(&source.peer_id, sharing_state, request_id, now));
                        let _ = reply.send(result);
                    }
                    RoomCommand::UpdateViewerDisplayName { source, display_name, request_id, reply } => {
                        let result = room.ensure_connection(&source).and_then(|()| room.update_viewer_display_name(&source.peer_id, display_name, request_id, now));
                        let _ = reply.send(result);
                    }
                    RoomCommand::RouteSignal { source, destination_peer_id, request_id, signal, reply } => {
                        let result = room.ensure_connection(&source).and_then(|()| room.route_signal(&source.peer_id, &destination_peer_id, request_id, signal, now));
                        let _ = reply.send(result);
                    }
                    RoomCommand::Disconnect { session } => room.disconnect(&session, now),
                    RoomCommand::Abandon { connection_id } => room.abandon(&connection_id, now),
                    RoomCommand::Leave { session } => room.leave(&session, now),
                    RoomCommand::Close { source, reply } => {
                        let result = room.ensure_connection(&source).and_then(|()| room.ensure_presenter(&source.peer_id)).map(|()| room.close(now, false));
                        let _ = reply.send(result);
                    }
                    RoomCommand::ValidateConnection { source, reply } => {
                        let _ = reply.send(room.ensure_connection(&source));
                    }
                    RoomCommand::Snapshot { reply } => { let _ = reply.send(room.snapshot(now)); }
                    RoomCommand::VerifyPresenter { credential, reply } => {
                        let _ = reply.send(room.verify_presenter(&credential).then(|| room.audience()));
                    }
                    RoomCommand::Shutdown => room.close(now, false),
                }
                room.settle_lost_links(now);
                if room.lifecycle != RoomLifecycle::Open { break; }
                emit_room_update(&room, &events, &mut announced).await;
            }
        }
    }
    if let Some(events) = events {
        let _ = events
            .send(RoomEvent::Closed {
                room_id: room.room_id.clone(),
                expired: room.lifecycle == RoomLifecycle::Expired,
            })
            .await;
    }
}

/// Sends an [`RoomEvent::Updated`] when the observable room state moved past
/// what was last announced.
async fn emit_room_update(
    room: &RoomState,
    events: &Option<mpsc::Sender<RoomEvent>>,
    announced: &mut (u32, SharingState),
) {
    let Some(events) = events else { return };
    let current = (room.approved_viewer_count(), room.sharing_state());
    if current == *announced {
        return;
    }
    if events
        .send(RoomEvent::Updated {
            room_id: room.room_id.clone(),
            approved_viewers: current.0,
            sharing_state: current.1,
        })
        .await
        .is_ok()
    {
        *announced = current;
    }
}

#[must_use]
pub fn sanitize_display_name(value: &str) -> Option<String> {
    let normalized = value
        .chars()
        .filter(|character| !character.is_control())
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    let truncated = normalized.chars().take(48).collect::<String>();
    (!truncated.is_empty()).then_some(truncated)
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicU64, Ordering};

    use super::*;
    use crate::{ManualClock, secret_as_str};

    fn fixture() -> (
        RoomState,
        Arc<SecretDigestService>,
        SecretString,
        SecretString,
        OffsetDateTime,
    ) {
        fixture_with_policy(RoomAccessPolicy::ApprovalRequired)
    }

    fn fixture_with_policy(
        access_policy: RoomAccessPolicy,
    ) -> (
        RoomState,
        Arc<SecretDigestService>,
        SecretString,
        SecretString,
        OffsetDateTime,
    ) {
        let secrets = Arc::new(SecretDigestService::new(
            SecretString::from("room-key-with-at-least-32-bytes-long".to_owned()),
            SecretString::from("resume-key-with-at-least-32-bytes".to_owned()),
        ));
        let generated = secrets.generate_room_secrets();
        let presenter = generated.presenter_secret;
        let viewer = generated.viewer_secret;
        let now = OffsetDateTime::from_unix_timestamp(1_700_000_000).expect("time");
        let room = RoomState::new(
            generated.room_id,
            4,
            access_policy,
            HashSet::new(),
            now,
            now + Duration::hours(2),
            secrets.presenter_digest(&presenter),
            secrets.viewer_digest(&viewer),
            Arc::clone(&secrets),
            &RoomActorConfig::default(),
        )
        .expect("room");
        (room, secrets, presenter, viewer, now)
    }

    fn session() -> (SessionHandle, mpsc::Receiver<ServerMessage>) {
        static NEXT_CONNECTION_ID: AtomicU64 = AtomicU64::new(1);
        let (outbound, receiver) = mpsc::channel(8);
        let (close, _) = mpsc::unbounded_channel();
        (
            SessionHandle {
                outbound,
                connection_id: format!(
                    "test-{}",
                    NEXT_CONNECTION_ID.fetch_add(1, Ordering::Relaxed)
                ),
                close,
            },
            receiver,
        )
    }

    #[test]
    fn superseded_presenter_connection_cannot_disconnect_or_act_for_replacement() {
        let (mut room, _, presenter_secret, _, now) = fixture();
        let first = room
            .authenticate_presenter(&presenter_secret, session().0, now)
            .expect("first authentication");
        let second = room
            .authenticate_presenter(&presenter_secret, session().0, now)
            .expect("replacement authentication");
        let first = ConnectionIdentity {
            peer_id: first.peer_id,
            connection_id: first.connection_id,
        };
        let second = ConnectionIdentity {
            peer_id: second.peer_id,
            connection_id: second.connection_id,
        };

        room.disconnect(&first, now);

        assert!(room.snapshot(now).presenter_connected);
        assert_eq!(
            room.ensure_connection(&first)
                .expect_err("superseded connection"),
            DomainError::AuthorizationDenied
        );
        room.ensure_connection(&second)
            .expect("replacement connection");
    }

    #[test]
    fn a_full_outbound_queue_requests_transport_shutdown() {
        let (mut room, _, presenter_secret, viewer_secret, now) =
            fixture_with_policy(RoomAccessPolicy::Public);
        let (outbound, _receiver) = mpsc::channel(1);
        let (close, mut close_requests) = mpsc::unbounded_channel();
        room.authenticate_presenter(
            &presenter_secret,
            SessionHandle {
                outbound,
                connection_id: "full-queue-test".to_owned(),
                close,
            },
            now,
        )
        .expect("presenter");

        room.authenticate_viewer(&viewer_secret, None, None, session().0, now)
            .expect("first viewer fills the presenter queue");
        room.authenticate_viewer(&viewer_secret, None, None, session().0, now)
            .expect("second viewer detects the full presenter queue");

        assert_eq!(close_requests.try_recv(), Ok(()));
        assert!(!room.snapshot(now).presenter_connected);
    }

    fn identity(outcome: &AuthOutcome) -> ConnectionIdentity {
        ConnectionIdentity {
            peer_id: outcome.peer_id.clone(),
            connection_id: outcome.connection_id.clone(),
        }
    }

    fn drain(receiver: &mut mpsc::Receiver<ServerMessage>) -> Vec<ServerMessage> {
        std::iter::from_fn(|| receiver.try_recv().ok()).collect()
    }

    #[test]
    fn a_detached_link_keeps_its_first_deadline_and_resumes_until_it() {
        let now = OffsetDateTime::from_unix_timestamp(1_700_000_000).expect("time");
        let grace = Duration::seconds(60);
        let mut link = Link::attached(session().0);
        assert!(link.resumable(now + Duration::hours(1)));
        assert_eq!(link.detached_for(now), None);

        assert!(link.detach(now, grace));
        assert!(!link.detach(now + Duration::seconds(30), grace));
        assert_eq!(
            link.detached_for(now + Duration::seconds(5)),
            Some(Duration::seconds(5))
        );
        assert!(link.resumable(now + grace));
        assert!(!link.resumable(now + grace + Duration::seconds(1)));

        let superseded = link.attach(session().0);
        assert!(!superseded.is_attached());
        assert!(link.is_attached());
    }

    #[test]
    fn approving_a_detached_request_reads_disconnected_until_it_resumes() {
        let (mut room, _, presenter_secret, viewer_secret, now) = fixture();
        let presenter = room
            .authenticate_presenter(&presenter_secret, session().0, now)
            .expect("presenter");
        let viewer = room
            .authenticate_viewer(&viewer_secret, None, None, session().0, now)
            .expect("viewer");
        let state = |room: &RoomState| {
            let snapshot = room.snapshot(now);
            let peer = snapshot
                .pending_viewers
                .iter()
                .chain(&snapshot.approved_viewers)
                .next()
                .expect("viewer listed")
                .clone();
            (peer.viewer_state, peer.connected)
        };
        assert_eq!(state(&room), (Some(ViewerState::Pending), true));

        room.disconnect(&identity(&viewer), now);
        assert_eq!(state(&room), (Some(ViewerState::Pending), false));

        room.approve(&presenter.peer_id, &viewer.peer_id, "approve".into(), now)
            .expect("approve a detached request");
        assert_eq!(state(&room), (Some(ViewerState::Disconnected), false));

        room.resume(&viewer.resume_token, false, session().0, now)
            .expect("resume");
        assert_eq!(state(&room), (Some(ViewerState::Approved), true));
    }

    #[test]
    fn viewer_offer_waits_for_presenter_and_is_delivered_once() {
        let (mut room, _, presenter_secret, viewer_secret, now) =
            fixture_with_policy(RoomAccessPolicy::Public);
        let (socket, _messages) = session();
        let presenter = room
            .authenticate_presenter(&presenter_secret, socket, now)
            .unwrap();
        let (socket, _viewer_messages) = session();
        let viewer = room
            .authenticate_viewer(&viewer_secret, None, None, socket, now)
            .unwrap();
        room.disconnect(&identity(&presenter), now);
        let (socket, _resumed_messages) = session();
        room.resume(&viewer.resume_token, true, socket, now)
            .unwrap();
        let (socket, mut messages) = session();
        room.resume(&presenter.resume_token, false, socket, now)
            .unwrap();
        let ServerMessage::ViewerResumed {
            peer_id,
            needs_offer,
            ..
        } = messages.try_recv().unwrap()
        else {
            panic!("expected a deferred viewer resume");
        };
        assert_eq!(peer_id, viewer.peer_id);
        assert_eq!(needs_offer, Some(true));
        let (socket, mut next) = session();
        room.resume(&presenter.resume_token, false, socket, now)
            .unwrap();
        assert!(next.try_recv().is_err());
    }

    #[test]
    fn newer_viewer_resume_supersedes_an_undelivered_offer_request() {
        let (mut room, _, presenter_secret, viewer_secret, now) =
            fixture_with_policy(RoomAccessPolicy::Public);
        let (socket, _messages) = session();
        let presenter = room
            .authenticate_presenter(&presenter_secret, socket, now)
            .unwrap();
        let (socket, _viewer_messages) = session();
        let viewer = room
            .authenticate_viewer(&viewer_secret, None, None, socket, now)
            .unwrap();
        room.disconnect(&identity(&presenter), now);
        room.resume(&viewer.resume_token, true, session().0, now)
            .unwrap();
        let (socket, _resumed_messages) = session();
        room.resume(&viewer.resume_token, false, socket, now)
            .unwrap();
        let (socket, mut messages) = session();
        room.authenticate_presenter(&presenter_secret, socket, now)
            .unwrap();
        assert!(messages.try_recv().is_err());
    }

    #[test]
    fn a_pending_viewer_cannot_request_a_media_offer_by_resuming() {
        let (mut room, _, presenter_secret, viewer_secret, now) = fixture();
        let (presenter, mut messages) = session();
        room.authenticate_presenter(&presenter_secret, presenter, now)
            .unwrap();
        let viewer = room
            .authenticate_viewer(&viewer_secret, None, None, session().0, now)
            .unwrap();
        room.disconnect(&identity(&viewer), now);
        while messages.try_recv().is_ok() {}
        let resumed = room
            .resume(&viewer.resume_token, true, session().0, now)
            .unwrap();
        assert_eq!(resumed.snapshot.pending_viewers[0].peer_id, viewer.peer_id);
        assert!(matches!(
            messages.try_recv(),
            Ok(ServerMessage::ViewerResumed {
                needs_offer: None,
                ..
            })
        ));
    }

    #[test]
    fn a_resume_while_still_attached_succeeds_past_the_grace_window() {
        let (mut room, _, presenter_secret, viewer_secret, now) =
            fixture_with_policy(RoomAccessPolicy::Public);
        let (presenter_session, _presenter_messages) = session();
        let presenter = room
            .authenticate_presenter(&presenter_secret, presenter_session, now)
            .expect("presenter");
        let viewer = room
            .authenticate_viewer(&viewer_secret, None, None, session().0, now)
            .expect("viewer");

        // Connected far longer than the grace window, the client notices a
        // dead socket before the server's heartbeat does and resumes.
        let later = now + RoomActorConfig::default().viewer_resume_grace * 3;
        let resumed = room
            .resume(&viewer.resume_token, false, session().0, later)
            .expect("resume while attached");
        assert!(resumed.resumed);
        assert_eq!(resumed.peer_id, viewer.peer_id);
        assert_eq!(room.approved_viewer_count(), 1);

        // The superseded connection can neither act nor detach the new one.
        assert_eq!(
            room.ensure_connection(&identity(&viewer)),
            Err(DomainError::AuthorizationDenied)
        );
        room.disconnect(&identity(&viewer), later);
        room.ensure_connection(&identity(&resumed))
            .expect("replacement connection");

        let presenter_resumed = room
            .resume(&presenter.resume_token, false, session().0, later)
            .expect("presenter resume while attached");
        assert_eq!(presenter_resumed.peer_id, presenter.peer_id);
    }

    #[test]
    fn an_authentication_abandoned_after_commit_leaves_no_ghost() {
        let (mut room, _, presenter_secret, viewer_secret, now) =
            fixture_with_policy(RoomAccessPolicy::Public);
        let config = RoomActorConfig::default();
        let (presenter_session, _presenter_messages) = session();
        room.authenticate_presenter(&presenter_secret, presenter_session, now)
            .expect("presenter");

        // The room committed the viewer, but the success reply never reached
        // the client, so nothing will ever disconnect or resume it.
        let abandoned = room
            .authenticate_viewer(&viewer_secret, None, None, session().0, now)
            .expect("viewer");
        room.abandon("never-committed", now);
        assert!(room.snapshot(now).approved_viewers[0].connected);
        room.abandon(&abandoned.connection_id, now);
        assert!(!room.snapshot(now).approved_viewers[0].connected);

        // It expires on schedule and frees its seat.
        room.expire_stale(now + config.viewer_resume_grace * 2);
        assert_eq!(room.approved_viewer_count(), 0);

        // An abandoned presenter authentication lets the room close on time.
        let presenter = room
            .authenticate_presenter(&presenter_secret, session().0, now)
            .expect("replacement presenter");
        room.abandon(&presenter.connection_id, now);
        assert!(!room.snapshot(now).presenter_connected);
        room.expire_stale(now + config.presenter_resume_grace);
        assert_eq!(room.lifecycle(), RoomLifecycle::Closed);
    }

    #[test]
    fn a_failed_send_detaches_with_a_deadline_and_is_announced() {
        let (mut room, _, presenter_secret, viewer_secret, now) =
            fixture_with_policy(RoomAccessPolicy::Public);
        let (outbound, _receiver) = mpsc::channel(1);
        let (close, _close_requests) = mpsc::unbounded_channel();
        let presenter = room
            .authenticate_presenter(
                &presenter_secret,
                SessionHandle {
                    outbound,
                    connection_id: "full-queue".to_owned(),
                    close,
                },
                now,
            )
            .expect("presenter");
        let (viewer_session, mut viewer_messages) = session();
        room.authenticate_viewer(&viewer_secret, None, None, viewer_session, now)
            .expect("first viewer fills the presenter queue");
        room.authenticate_viewer(&viewer_secret, None, None, session().0, now)
            .expect("second viewer overflows it");

        room.settle_lost_links(now);
        assert!(
            drain(&mut viewer_messages)
                .iter()
                .any(|message| matches!(message, ServerMessage::PresenterDisconnected { .. }))
        );

        // The transport's own disconnect arrives later and changes nothing;
        // the grace window runs from the failed send.
        room.disconnect(&identity(&presenter), now + Duration::seconds(30));
        assert!(drain(&mut viewer_messages).is_empty());
        room.expire_stale(now + RoomActorConfig::default().presenter_resume_grace);
        assert_eq!(room.lifecycle(), RoomLifecycle::Closed);
    }

    #[test]
    fn a_fresh_presenter_authentication_over_a_detached_presenter_tells_viewers_it_is_back() {
        let (mut room, _, presenter_secret, viewer_secret, now) =
            fixture_with_policy(RoomAccessPolicy::Public);
        let (presenter_session, _presenter_messages) = session();
        let presenter = room
            .authenticate_presenter(&presenter_secret, presenter_session, now)
            .expect("presenter");
        let (viewer_session, mut viewer_messages) = session();
        room.authenticate_viewer(&viewer_secret, None, None, viewer_session, now)
            .expect("viewer");
        room.disconnect(&identity(&presenter), now);
        assert!(
            drain(&mut viewer_messages)
                .iter()
                .any(|message| matches!(message, ServerMessage::PresenterDisconnected { .. }))
        );

        // A new tab authenticates from scratch inside the grace window.
        let replacement = room
            .authenticate_presenter(&presenter_secret, session().0, now + Duration::seconds(5))
            .expect("fresh presenter authentication");
        assert_eq!(replacement.peer_id, presenter.peer_id);
        assert!(room.snapshot(now).presenter_connected);
        assert!(
            drain(&mut viewer_messages)
                .iter()
                .any(|message| matches!(message, ServerMessage::PresenterResumed { .. }))
        );

        // Replacing an attached presenter tells viewers nothing: they never
        // heard it leave.
        room.authenticate_presenter(&presenter_secret, session().0, now + Duration::seconds(6))
            .expect("another tab");
        assert!(drain(&mut viewer_messages).is_empty());
    }

    #[test]
    fn a_fresh_presenter_authentication_resets_sharing_but_a_resume_keeps_it() {
        let (mut room, _, presenter_secret, viewer_secret, now) =
            fixture_with_policy(RoomAccessPolicy::Public);
        let (presenter_session, _presenter_messages) = session();
        let presenter = room
            .authenticate_presenter(&presenter_secret, presenter_session, now)
            .expect("presenter");
        let (viewer_session, mut viewer_messages) = session();
        room.authenticate_viewer(&viewer_secret, None, None, viewer_session, now)
            .expect("viewer");
        room.update_sharing_state(&presenter.peer_id, SharingState::Live, "live".into(), now)
            .expect("go live");

        let resumed = room
            .resume(&presenter.resume_token, false, session().0, now)
            .expect("resume");
        assert_eq!(resumed.snapshot.sharing_state, SharingState::Live);
        drain(&mut viewer_messages);

        // A reload or a new tab has captured nothing yet.
        let fresh = room
            .authenticate_presenter(&presenter_secret, session().0, now)
            .expect("fresh presenter authentication");
        assert_eq!(fresh.snapshot.sharing_state, SharingState::Idle);
        assert_eq!(room.sharing_state(), SharingState::Idle);
        assert!(matches!(
            drain(&mut viewer_messages).as_slice(),
            [ServerMessage::RoomSharingStateUpdated {
                sharing_state: SharingState::Idle,
                ..
            }]
        ));
    }

    #[test]
    fn an_expired_join_request_is_told_and_leaves_the_presenter_list() {
        let (mut room, _, presenter_secret, viewer_secret, now) = fixture();
        let (presenter_session, mut presenter_messages) = session();
        let presenter = room
            .authenticate_presenter(&presenter_secret, presenter_session, now)
            .expect("presenter");
        let (viewer_session, mut viewer_messages) = session();
        let viewer = room
            .authenticate_viewer(&viewer_secret, None, None, viewer_session, now)
            .expect("pending viewer");
        drain(&mut presenter_messages);

        let ttl = RoomActorConfig::default().pending_viewer_ttl;
        room.expire_stale(now + ttl - Duration::seconds(1));
        assert!(drain(&mut viewer_messages).is_empty());

        room.expire_stale(now + ttl);
        assert!(matches!(
            drain(&mut viewer_messages).as_slice(),
            [ServerMessage::ViewerRejected { request_id: None, peer_id, .. }]
                if *peer_id == viewer.peer_id
        ));
        assert!(matches!(
            drain(&mut presenter_messages).as_slice(),
            [ServerMessage::RoomSnapshot { snapshot, .. }] if snapshot.pending_viewers.is_empty()
        ));
        assert_eq!(
            room.approve(
                &presenter.peer_id,
                &viewer.peer_id,
                "late".into(),
                now + ttl
            ),
            Err(DomainError::ViewerNotFound)
        );
    }

    #[test]
    fn a_lapsed_viewer_link_leaves_the_presenter_snapshot() {
        let (mut room, _, presenter_secret, viewer_secret, now) =
            fixture_with_policy(RoomAccessPolicy::Public);
        let (presenter_session, mut presenter_messages) = session();
        room.authenticate_presenter(&presenter_secret, presenter_session, now)
            .expect("presenter");
        let viewer = room
            .authenticate_viewer(&viewer_secret, None, None, session().0, now)
            .expect("viewer");
        room.disconnect(&identity(&viewer), now);
        drain(&mut presenter_messages);

        let lapse = RoomActorConfig::default().viewer_resume_grace * 2;
        room.expire_stale(now + lapse - Duration::seconds(1));
        assert!(drain(&mut presenter_messages).is_empty());

        room.expire_stale(now + lapse);
        assert!(matches!(
            drain(&mut presenter_messages).as_slice(),
            [ServerMessage::RoomSnapshot { snapshot, .. }] if snapshot.approved_viewers.is_empty()
        ));
    }

    #[test]
    fn friends_only_rooms_admit_allowlisted_codes_and_reject_others() {
        let (mut room, _, _, viewer_secret, now) = fixture_with_policy(RoomAccessPolicy::Public);
        room.access_policy = RoomAccessPolicy::FriendsOnly;
        room.allowed_friend_codes = HashSet::from(["clr-AAAA-AAAA".to_owned()]);

        // No proven identity: the transport must run the identity challenge.
        assert_eq!(
            room.authenticate_viewer(&viewer_secret, None, None, session().0, now)
                .expect_err("identity required"),
            DomainError::IdentityRequired
        );
        // A code off the allowlist is refused outright.
        assert_eq!(
            room.authenticate_viewer(
                &viewer_secret,
                None,
                Some("clr-BBBB-BBBB".into()),
                session().0,
                now,
            )
            .expect_err("not allowlisted"),
            DomainError::AuthenticationFailed
        );
        // An allowlisted code joins approved immediately, like Public.
        let admitted = room
            .authenticate_viewer(
                &viewer_secret,
                Some("Friend".into()),
                Some("clr-AAAA-AAAA".into()),
                session().0,
                now,
            )
            .expect("allowlisted friend");
        let snapshot = room.snapshot(now);
        assert!(snapshot.pending_viewers.is_empty());
        assert_eq!(
            snapshot
                .approved_viewers
                .iter()
                .find(|peer| peer.peer_id == admitted.peer_id)
                .and_then(|peer| peer.friend_code.as_deref()),
            Some("clr-AAAA-AAAA")
        );
    }

    #[test]
    fn only_friends_a_room_lets_in_or_lets_ask_may_hear_of_it() {
        for (policy, others) in [
            (RoomAccessPolicy::Public, true),
            (RoomAccessPolicy::ApprovalRequired, true),
            (RoomAccessPolicy::FriendsOnly, false),
        ] {
            let (mut room, ..) = fixture_with_policy(policy);
            room.allowed_friend_codes = HashSet::from(["clr-AAAA-AAAA".to_owned()]);
            let audience = room.audience();
            assert!(audience.includes("clr-AAAA-AAAA"), "{policy:?}");
            assert_eq!(audience.includes("clr-BBBB-BBBB"), others, "{policy:?}");
        }
    }

    #[test]
    fn late_resume_with_a_valid_token_reports_session_expired() {
        let (mut room, _, presenter_secret, viewer_secret, now) =
            fixture_with_policy(RoomAccessPolicy::Public);
        room.authenticate_presenter(&presenter_secret, session().0, now)
            .expect("presenter");
        let viewer = room
            .authenticate_viewer(&viewer_secret, None, None, session().0, now)
            .expect("viewer");
        room.disconnect(
            &ConnectionIdentity {
                peer_id: viewer.peer_id.clone(),
                connection_id: viewer.connection_id.clone(),
            },
            now,
        );

        let late = now + RoomActorConfig::default().viewer_resume_grace + Duration::seconds(1);
        assert_eq!(
            room.resume(&viewer.resume_token, false, session().0, late)
                .expect_err("expired token"),
            DomainError::SessionExpired
        );
        // A token that never matched anything stays a plain failure.
        assert_eq!(
            room.resume(
                &SecretString::from("wrong-token".to_owned()),
                false,
                session().0,
                now
            )
            .expect_err("wrong token"),
            DomainError::AuthenticationFailed
        );
    }

    #[test]
    fn display_names_are_normalized_sanitized_and_bounded() {
        assert_eq!(
            sanitize_display_name("  Jamie\u{0}   Example  ").as_deref(),
            Some("Jamie Example")
        );
        assert_eq!(sanitize_display_name(" \n\t "), None);
        assert_eq!(
            sanitize_display_name(&"x".repeat(100)).expect("name").len(),
            48
        );
    }

    #[test]
    fn presenter_and_viewer_authentication_and_approval_are_deterministic() {
        let (mut room, _, presenter_secret, viewer_secret, now) = fixture();
        let presenter = room
            .authenticate_presenter(&presenter_secret, session().0, now)
            .expect("presenter auth");
        let viewer = room
            .authenticate_viewer(
                &viewer_secret,
                Some(" Viewer ".into()),
                None,
                session().0,
                now,
            )
            .expect("viewer auth");
        assert_eq!(room.snapshot(now).pending_viewers.len(), 1);
        room.approve(&presenter.peer_id, &viewer.peer_id, "approve".into(), now)
            .expect("approval");
        assert_eq!(room.snapshot(now).pending_viewers.len(), 0);
        assert_eq!(room.snapshot(now).approved_viewers.len(), 1);
    }

    #[test]
    fn public_rooms_auto_admit_invited_viewers_and_enforce_capacity() {
        let (mut room, _, _, viewer_secret, now) = fixture_with_policy(RoomAccessPolicy::Public);
        for index in 0..4 {
            let viewer = room
                .authenticate_viewer(
                    &viewer_secret,
                    Some(format!("Viewer {index}")),
                    None,
                    session().0,
                    now,
                )
                .expect("public viewer");
            assert_eq!(
                viewer
                    .snapshot
                    .approved_viewers
                    .iter()
                    .find(|candidate| candidate.peer_id == viewer.peer_id)
                    .and_then(|candidate| candidate.viewer_state),
                Some(ViewerState::Approved)
            );
        }
        assert!(room.snapshot(now).pending_viewers.is_empty());
        assert_eq!(room.snapshot(now).approved_viewers.len(), 4);
        assert_eq!(
            room.authenticate_viewer(&viewer_secret, None, None, session().0, now)
                .expect_err("fifth viewer is rejected"),
            DomainError::RoomFull
        );
    }

    #[test]
    fn viewers_can_set_their_display_name_after_joining() {
        let (mut room, _, presenter_secret, viewer_secret, now) =
            fixture_with_policy(RoomAccessPolicy::Public);
        let presenter = room
            .authenticate_presenter(&presenter_secret, session().0, now)
            .expect("presenter");
        let (viewer_session, mut viewer_messages) = session();
        let viewer = room
            .authenticate_viewer(&viewer_secret, None, None, viewer_session, now)
            .expect("anonymous viewer");

        room.update_viewer_display_name(
            &viewer.peer_id,
            Some("  Jamie   Viewer  ".into()),
            "rename".into(),
            now,
        )
        .expect("rename");

        assert_eq!(
            room.snapshot(now).approved_viewers[0]
                .display_name
                .as_deref(),
            Some("Jamie Viewer")
        );
        assert!(matches!(
            viewer_messages.try_recv().expect("rename acknowledgement"),
            ServerMessage::ViewerDisplayNameUpdated { display_name: Some(name), .. }
                if name == "Jamie Viewer"
        ));
        assert_eq!(
            room.update_viewer_display_name(
                &presenter.peer_id,
                Some("Not a viewer".into()),
                "forbidden".into(),
                now,
            ),
            Err(DomainError::AuthorizationDenied)
        );
    }

    #[test]
    fn capacity_can_drop_below_current_count_without_kicking_existing_viewers() {
        let (mut room, _, presenter_secret, viewer_secret, now) = fixture();
        let presenter = room
            .authenticate_presenter(&presenter_secret, session().0, now)
            .expect("presenter");
        for index in 0..2 {
            let viewer = room
                .authenticate_viewer(
                    &viewer_secret,
                    Some(format!("Viewer {index}")),
                    None,
                    session().0,
                    now,
                )
                .expect("viewer");
            room.approve(
                &presenter.peer_id,
                &viewer.peer_id,
                format!("a{index}"),
                now,
            )
            .expect("approve");
        }
        room.update_capacity(&presenter.peer_id, 1, "capacity".into(), now)
            .expect("capacity");
        assert_eq!(room.snapshot(now).approved_viewers.len(), 2);
        let third = room
            .authenticate_viewer(&viewer_secret, None, None, session().0, now)
            .expect("pending allowed");
        assert_eq!(
            room.approve(&presenter.peer_id, &third.peer_id, "third".into(), now),
            Err(DomainError::RoomFull)
        );
    }

    #[test]
    fn sharing_state_is_persisted_and_only_the_presenter_can_update_it() {
        let (mut room, _, presenter_secret, viewer_secret, now) =
            fixture_with_policy(RoomAccessPolicy::Public);
        let presenter = room
            .authenticate_presenter(&presenter_secret, session().0, now)
            .expect("presenter");
        let viewer = room
            .authenticate_viewer(&viewer_secret, None, None, session().0, now)
            .expect("viewer");

        assert_eq!(room.snapshot(now).sharing_state, SharingState::Idle);
        assert_eq!(
            room.update_sharing_state(
                &viewer.peer_id,
                SharingState::Paused,
                "forbidden".into(),
                now,
            ),
            Err(DomainError::AuthorizationDenied)
        );
        room.update_sharing_state(
            &presenter.peer_id,
            SharingState::Paused,
            "pause".into(),
            now,
        )
        .expect("pause");
        assert_eq!(room.snapshot(now).sharing_state, SharingState::Paused);
    }

    #[test]
    fn viewer_to_viewer_and_wrong_direction_signaling_are_rejected() {
        assert_eq!(
            SignalingAuthorizationService::authorize(
                PeerRole::Viewer,
                PeerRole::Viewer,
                &RoutedSignal::IceRestart
            ),
            Err(DomainError::AuthorizationDenied)
        );
        assert_eq!(
            SignalingAuthorizationService::authorize(
                PeerRole::Viewer,
                PeerRole::Presenter,
                &RoutedSignal::Offer {
                    sdp: "x".into(),
                    ice_restart: false
                }
            ),
            Err(DomainError::AuthorizationDenied)
        );
        assert_eq!(
            SignalingAuthorizationService::authorize(
                PeerRole::Viewer,
                PeerRole::Presenter,
                &RoutedSignal::IceRestart
            ),
            Ok(())
        );
    }

    #[test]
    fn expired_rooms_reject_authentication() {
        let (mut room, _, presenter_secret, _, now) = fixture();
        let result =
            room.authenticate_presenter(&presenter_secret, session().0, now + Duration::hours(3));
        assert_eq!(result.expect_err("expired"), DomainError::RoomExpired);
    }

    #[test]
    fn viewers_cannot_extend_the_claim_deadline_even_between_actor_ticks() {
        let (mut room, _, presenter, viewer, now) = fixture_with_policy(RoomAccessPolicy::Public);
        let deadline = now + room.unclaimed_room_ttl;
        room.authenticate_viewer(&viewer, None, None, session().0, now)
            .expect("viewer before presenter");
        room.expire_stale(deadline - Duration::milliseconds(1));
        assert_eq!(room.lifecycle, RoomLifecycle::Open);
        assert_eq!(
            room.authenticate_presenter(&presenter, session().0, deadline)
                .expect_err("too late"),
            DomainError::RoomExpired
        );
        room.expire_stale(deadline);
        assert_eq!(room.lifecycle, RoomLifecycle::Expired);
    }

    #[test]
    fn a_claimed_room_obeys_resume_grace_instead_of_the_claim_deadline() {
        let (mut room, _, presenter, _, now) = fixture();
        let deadline = now + room.unclaimed_room_ttl;
        let before = deadline - Duration::seconds(1);
        let auth = room
            .authenticate_presenter(&presenter, session().0, before)
            .expect("in time");
        room.disconnect(&identity(&auth), before);
        room.expire_stale(deadline);
        assert_eq!(room.lifecycle, RoomLifecycle::Open);
        room.expire_stale(before + room.presenter_resume_grace);
        assert_eq!(room.lifecycle, RoomLifecycle::Closed);
    }

    #[tokio::test]
    async fn concurrent_creations_share_one_capacity_limit_and_release_it_on_expiry() {
        let (_, secrets, _, _, now) = fixture();
        let clock = Arc::new(ManualClock::new(now));
        let registry = RoomRegistry::with_clock(
            secrets,
            RoomActorConfig {
                maximum_rooms: 1,
                unclaimed_room_ttl: Duration::seconds(5),
                ..RoomActorConfig::default()
            },
            clock.clone(),
        );
        let create =
            || registry.create_room(1, Duration::hours(1), RoomAccessPolicy::Public, vec![]);
        // Force both futures to wait on the same registry before admission.
        let guard = registry.rooms.read().await;
        let (first, second, ()) = tokio::join!(biased; create(), create(), async { drop(guard) });
        assert!(matches!(
            (first, second),
            (Ok(_), Err(DomainError::RoomCapacityReached))
                | (Err(DomainError::RoomCapacityReached), Ok(_))
        ));
        assert_eq!(registry.len().await, 1);
        clock.advance(Duration::seconds(5));
        tokio::time::timeout(std::time::Duration::from_secs(3), async {
            while !registry.is_empty().await {
                tokio::time::sleep(std::time::Duration::from_millis(10)).await;
            }
        })
        .await
        .expect("capacity released");
        create().await.expect("new room after expiry");
    }

    #[tokio::test]
    async fn actor_removes_closed_room_from_registry() {
        let secrets = Arc::new(SecretDigestService::new(
            SecretString::from("room-key-with-at-least-32-bytes-long".to_owned()),
            SecretString::from("resume-key-with-at-least-32-bytes".to_owned()),
        ));
        let now = OffsetDateTime::from_unix_timestamp(1_700_000_000).expect("time");
        let clock = Arc::new(ManualClock::new(now));
        let registry = RoomRegistry::with_clock(secrets, RoomActorConfig::default(), clock);
        let created = registry
            .create_room(1, Duration::hours(1), RoomAccessPolicy::Public, Vec::new())
            .await
            .expect("create");
        let (reply_tx, reply_rx) = oneshot::channel();
        registry
            .dispatch(
                &created.room_id,
                RoomCommand::AuthenticatePresenter {
                    credential: created.presenter_secret,
                    session: session().0,
                    reply: reply_tx,
                },
            )
            .await
            .expect("dispatch");
        let presenter = reply_rx.await.expect("reply").expect("auth");
        let (close_tx, close_rx) = oneshot::channel();
        registry
            .dispatch(
                &created.room_id,
                RoomCommand::Close {
                    source: ConnectionIdentity {
                        peer_id: presenter.peer_id,
                        connection_id: presenter.connection_id,
                    },
                    reply: close_tx,
                },
            )
            .await
            .expect("dispatch close");
        close_rx.await.expect("reply").expect("close");
        tokio::task::yield_now().await;
        assert!(registry.is_empty().await);
    }

    #[test]
    fn secret_debug_output_is_redacted() {
        let (room, _, _, _, _) = fixture();
        let output = format!("{room:?}");
        assert!(!output.contains("presenter_digest"));
        assert!(!output.contains(secret_as_str(&SecretString::from("secret".to_owned()))));
    }
}
