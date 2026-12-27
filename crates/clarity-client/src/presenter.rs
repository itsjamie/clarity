use std::collections::{HashMap, HashSet};
use std::pin::Pin;
use std::time::Duration;

use clarity_media::{
    AudioCapture, Broadcast, BroadcastConfig, BroadcastError, BroadcastEvent, ConnectionState,
    EncoderSettings, FrameSink, OutgoingAudio, SenderStats, SourceConfig, VideoCodecId,
};
use clarity_protocol::{
    CHAT_MAX_QUEUED_MESSAGES, ChatMessage, ClientMessage, ErrorCode, IceConfiguration,
    PROTOCOL_VERSION, PeerSnapshot, RoomSnapshot, ServerMessage, SharingState,
};
use secrecy::SecretString;
use tokio::sync::mpsc;
use tokio::time::Instant;

use crate::rooms::ServerEndpoints;
use crate::session_guard::{End, SessionGuard};
use crate::signaling::{
    SignalingClient, SignalingEvent, SignalingState, ice_refresh_delay, ice_refresh_retry,
    new_request_id, server_time_between,
};

/// How long an ICE restart is given to recover a viewer's connection before it
/// is rebuilt from scratch. Matches the web presenter's grace window.
const RECOVERY_TIMEOUT: Duration = Duration::from_secs(8);

/// How long `CloseRoom` waits for the server's `room:closed` confirmation
/// before finishing anyway. Covers a close issued while the connection is
/// down: the queued `room:close` gets one reconnect cycle to be delivered.
const CLOSE_TIMEOUT: Duration = Duration::from_secs(10);

/// How often the audio watchdog polls the audio graph.
const AUDIO_WATCH_INTERVAL: Duration = Duration::from_millis(500);

pub struct PresenterSessionConfig {
    pub room_id: String,
    pub presenter_secret: SecretString,
    pub signaling_url: String,
    pub origin: String,
    /// The capture to open the room with. `None` opens the room idle — the
    /// broadcast runs on the internal placeholder until
    /// [`PresenterCommand::StartShare`].
    pub source: Option<SourceConfig>,
    /// What sound accompanies the picture; an uncapturable audio source
    /// downgrades to video-only with a log line rather than failing.
    pub audio: AudioCapture,
    /// When set, a watchdog polls the audio graph twice a second and
    /// reconciles the shared per-stream mix: applications that start playing
    /// join it, applications that stop (or match an excluded name) leave it.
    /// This is what keeps an excluded voice app inaudible even when its call
    /// starts long after sharing did. Only meaningful with
    /// [`AudioCapture::Streams`] (an empty target list included); with any
    /// other capture there is no mix to reconcile, so the exclusion is ignored
    /// with a warning.
    pub audio_filter: Option<crate::audio_apps::AudioFilter>,
    /// Ranked codec preference for the offer, best first; empty means the
    /// media engine's default order. Codecs without an installed encoder are
    /// skipped.
    pub video_codecs: Vec<VideoCodecId>,
    /// The maximum capture/encode frame rate in fps (the profile's 30 or 60).
    pub frame_rate: u32,
    /// The largest frame (width, height) fed to the encoders; a bigger
    /// capture is scaled down preserving aspect. `None` keeps the 2560x1440
    /// default.
    pub capture_ceiling: Option<(u32, u32)>,
    pub bitrate_kbps: u32,
    /// Adapt each viewer's rate to transport feedback; off holds the
    /// configured bitrate regardless of network conditions.
    pub adaptive: bool,
    pub force_relay: bool,
    /// A local self-preview of the captured screen, as RGBA frames. `Some` lets
    /// the presenter see what they are sharing; `None` skips the tap.
    pub preview_frames: Option<FrameSink>,
    /// The name outgoing chat carries as its sender; `None` reads as
    /// "Presenter".
    pub display_name: Option<String>,
    /// Approve join requests the moment they arrive. Off, every request
    /// surfaces as [`PresenterUpdate::JoinRequested`] and waits for
    /// [`PresenterCommand::ApproveViewer`] or
    /// [`PresenterCommand::RejectViewer`].
    pub auto_approve: bool,
}

/// What a host asks the running session to do. All room and sharing
/// transitions flow through here; the session owns the ordering.
///
/// Once [`PresenterCommand::CloseRoom`] is sent, share and admission commands
/// are ignored: the room is ending.
#[derive(Debug)]
pub enum PresenterCommand {
    Marker(clarity_protocol::StageSignal),
    /// Send a chat message to the room as the presenter.
    Chat(String),
    /// Share this capture, for the first time or instead of the one before.
    /// Connections are untouched; the capture head is swapped in and the room
    /// goes `Live`, also from a pause.
    StartShare(SourceConfig),
    /// As StartShare, with a local picker label echoed only after the swap succeeds.
    StartReviewedShare(SourceConfig, SecretString),
    PauseShare,
    ResumeShare,
    /// Return the room to idle: the capture ends and its grant is released,
    /// but the room, its connections, and chat stay up.
    StopShare,
    /// End the room for everyone. The session ends when the server confirms
    /// it, or after a timeout as [`PresenterEnd::CloseUnconfirmed`].
    CloseRoom,
    /// Disconnect without closing the room; the server keeps the presenter
    /// resumable within its grace window. While a close is pending, this stops
    /// waiting for its confirmation instead.
    Leave,
    ApproveViewer(String),
    RejectViewer(String),
    KickViewer(String),
    /// Restart ICE on one viewer's connection now.
    RestartIce(String),
    /// Rename the presenter as chat sees it.
    SetDisplayName(String),
    /// Send every viewer a smaller picture, or lift that again.
    LimitVideo {
        reduced: bool,
    },
    /// Keep the sound of every share back, or let it go along again. Changes nothing in a room
    /// that opened without sound.
    HoldAudio(bool),
}

/// Progress reports for whatever front end hosts the session.
#[derive(Debug)]
pub enum PresenterUpdate {
    /// In-process only. Never send window titles to peers or diagnostics.
    SourceApplied(SecretString),
    Stage {
        peer_id: String,
        signal: clarity_protocol::StageSignal,
    },
    Signaling(SignalingState),
    /// Actual audio sources and level while the room is live.
    Audio(clarity_media::OutgoingAudio),
    /// The room's sharing state as this session drives it.
    SharingState(SharingState),
    /// Server-clock seconds until the room expires, from the latest snapshot.
    RoomExpiry {
        expires_in_seconds: u64,
    },
    /// How long the server keeps the room open once this session is gone
    /// without closing it.
    Grace(Duration),
    /// A viewer asked to join. With `auto_approve` off, the request waits for
    /// [`PresenterCommand::ApproveViewer`] or
    /// [`PresenterCommand::RejectViewer`]. A request whose approval the server
    /// refused (the room was full) surfaces again the next time the room
    /// lists it.
    JoinRequested {
        peer_id: String,
        display_name: Option<String>,
        friend_code: Option<String>,
    },
    /// An approved viewer's connection was created.
    ViewerJoined {
        peer_id: String,
        display_name: Option<String>,
        friend_code: Option<String>,
    },
    /// An existing viewer changed their name, or a snapshot refreshed it.
    ViewerName {
        peer_id: String,
        display_name: Option<String>,
    },
    /// A viewer is gone: its connection was removed, or its join request was
    /// withdrawn before an answer (the viewer left, or the request expired).
    ViewerLeft {
        peer_id: String,
    },
    ViewerConnection {
        peer_id: String,
        state: ConnectionState,
    },
    ViewerStats {
        peer_id: String,
        stats: SenderStats,
    },
    /// A chat message from a viewer. The broadcast has already relayed it to
    /// the other viewers.
    Chat {
        peer_id: String,
        sender: String,
        text: String,
    },
    /// The lost capture has been parked; the existing room and peers are idle.
    CaptureLost {
        message: &'static str,
    },
    /// A share command failed; the broadcast stays in its previous state.
    ShareFailed {
        message: String,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PresenterEnd {
    /// The room was closed — by [`PresenterCommand::CloseRoom`] or by the
    /// server on the presenter's behalf.
    RoomClosed,
    /// [`PresenterCommand::CloseRoom`] was sent but never confirmed: the
    /// timeout passed, or a [`PresenterCommand::Leave`] cut the wait short. If
    /// the request never reached the server (signaling was down throughout),
    /// the room stays open until it expires.
    CloseUnconfirmed,
    RoomExpired,
    /// [`PresenterCommand::Leave`] disconnected the session; the room stays
    /// open and resumable.
    Left,
}

#[derive(Debug, thiserror::Error)]
pub enum PresenterError {
    #[error("the room did not accept the presenter secret: {0}")]
    AuthenticationFailed(String),
    #[error("the broadcast could not start: {0}")]
    BroadcastStart(#[from] BroadcastError),
    #[error("the broadcast failed: {0}")]
    Broadcast(String),
    #[error("signaling ended unexpectedly")]
    SignalingEnded,
}

/// One viewer as the presenter tracks it, from join request to departure.
///
/// ```text
/// (unknown)            --listed pending-->              Pending { NotSent }  announced once
/// Pending { NotSent }  --approve (auto or command)-->   Pending { Sent { request_id } }
/// Pending { Sent }     --error answering request_id-->  Pending { NotSent }  announced again
///                                                       and, with auto-approve, re-approved
///                                                       when the room next lists it
/// Pending              --reject-->                      (unknown)
/// Pending              --left | listed nowhere-->       (unknown)            reported as ViewerLeft
///                                                       (left, or the request expired)
/// (unknown) | Pending  --listed approved-->             Active { Healthy }   connection created
/// Active { Healthy }   --Failed | restart request-->    Active { Restarting { deadline } }
///                                                       ICE restart now
/// Active { Restarting } --Connected-->                  Active { Healthy }
/// Active { Restarting } --deadline, Connected-->        Active { Healthy }   recovered in place
/// Active { Restarting } --deadline, not Connected-->    Active { Rebuilt }   rebuilt from a fresh
///                                                       encoder and transport
/// Active { Rebuilt } --Failed-->                       unchanged (no automatic restart loop)
/// Active { Rebuilt } --Connected-->                    Active { Healthy }
/// Active { Rebuilt } --explicit request-->             Active { Restarting }
/// Active               --resume without viewer transport--> Active { Healthy, New } rebuilt immediately
/// Active               --left | kicked | not listed approved--> (unknown)    connection removed
/// ```
///
/// Invariants: a viewer has a broadcast connection exactly while `Active`. At
/// most one restart per viewer is in flight, and its deadline lives in the
/// state itself, so a deadline can never outlive the episode that armed it.
/// Whether a restart recovered is judged by the connection's current state at
/// the deadline, not by whether a `Connected` event happened to arrive.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Viewer {
    Pending {
        /// Surfaced as [`PresenterUpdate::JoinRequested`] already.
        announced: bool,
        approval: Approval,
    },
    Active {
        recovery: Recovery,
        /// The connection's latest reported state.
        connection: ConnectionState,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Approval {
    NotSent,
    /// A `viewer:approve` is in flight; an error answering `request_id`
    /// means the server refused it.
    Sent {
        request_id: String,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Recovery {
    Healthy,
    Rebuilt,
    /// An ICE restart is in flight; at `deadline` the connection is judged.
    Restarting {
        deadline: Instant,
    },
}

impl Viewer {
    fn label(&self) -> &'static str {
        match self {
            Self::Pending {
                approval: Approval::NotSent,
                ..
            } => "pending",
            Self::Pending {
                approval: Approval::Sent { .. },
                ..
            } => "approving",
            Self::Active {
                recovery: Recovery::Healthy | Recovery::Rebuilt,
                ..
            } => "active",
            Self::Active {
                recovery: Recovery::Restarting { .. },
                ..
            } => "restarting",
        }
    }
}

/// What noting a pending viewer calls for.
#[derive(Debug, PartialEq, Eq)]
struct Noted {
    /// Surface the request as [`PresenterUpdate::JoinRequested`].
    announce: bool,
    /// Send `viewer:approve` under this request id.
    approve: Option<String>,
}

/// Every viewer the presenter knows of, by peer id: the transitions of
/// [`Viewer`], free of I/O. The session performs what they return.
#[derive(Debug, Default)]
struct Viewers(HashMap<String, Viewer>);

impl Viewers {
    fn is_active(&self, peer_id: &str) -> bool {
        matches!(self.0.get(peer_id), Some(Viewer::Active { .. }))
    }

    /// A pending viewer was listed (in a snapshot or `viewer:pending`).
    fn on_pending(&mut self, peer_id: &str, auto_approve: bool) -> Noted {
        let viewer = self.0.entry(peer_id.to_owned()).or_insert(Viewer::Pending {
            announced: false,
            approval: Approval::NotSent,
        });
        let Viewer::Pending {
            announced,
            approval,
        } = viewer
        else {
            return Noted {
                announce: false,
                approve: None,
            };
        };
        let announce = !std::mem::replace(announced, true);
        let approve = (auto_approve && *approval == Approval::NotSent).then(|| {
            let request_id = new_request_id();
            *approval = Approval::Sent {
                request_id: request_id.clone(),
            };
            request_id
        });
        if approve.is_some() {
            trace_viewer(peer_id, "pending", "approving");
        }
        Noted { announce, approve }
    }

    /// The host approves a viewer. Returns the request id to send the
    /// approval under; `None` for a viewer that is already active.
    fn approve(&mut self, peer_id: &str) -> Option<String> {
        let viewer = self.0.entry(peer_id.to_owned()).or_insert(Viewer::Pending {
            announced: false,
            approval: Approval::NotSent,
        });
        let Viewer::Pending { approval, .. } = viewer else {
            return None;
        };
        let request_id = new_request_id();
        *approval = Approval::Sent {
            request_id: request_id.clone(),
        };
        trace_viewer(peer_id, "pending", "approving");
        Some(request_id)
    }

    /// The host turned a viewer away: a pending one is forgotten, an active
    /// one is left to the server's verdict.
    fn reject(&mut self, peer_id: &str) {
        if matches!(self.0.get(peer_id), Some(Viewer::Pending { .. })) {
            self.0.remove(peer_id);
            trace_viewer(peer_id, "pending", "unknown");
        }
    }

    /// The server refused the request `request_id`. When that was an
    /// approval, the viewer is pending again, to be announced (and with
    /// auto-approve, approved) the next time the room lists it; returns its
    /// peer id.
    fn on_refused(&mut self, request_id: &str) -> Option<String> {
        let (peer_id, viewer) = self.0.iter_mut().find(|(_, viewer)| {
            matches!(
                viewer,
                Viewer::Pending { approval: Approval::Sent { request_id: sent }, .. }
                    if sent == request_id
            )
        })?;
        *viewer = Viewer::Pending {
            announced: false,
            approval: Approval::NotSent,
        };
        trace_viewer(peer_id, "approving", "pending");
        Some(peer_id.clone())
    }

    /// The room lists `peer_id` as approved. Returns whether it is newly
    /// active and so needs a connection.
    fn admit(&mut self, peer_id: &str) -> bool {
        if self.is_active(peer_id) {
            return false;
        }
        let from = self.0.get(peer_id).map_or("unknown", Viewer::label);
        self.0.insert(
            peer_id.to_owned(),
            Viewer::Active {
                recovery: Recovery::Healthy,
                connection: ConnectionState::New,
            },
        );
        trace_viewer(peer_id, from, "active");
        true
    }

    fn remove(&mut self, peer_id: &str) -> Option<Viewer> {
        let removed = self.0.remove(peer_id);
        if let Some(viewer) = &removed {
            trace_viewer(peer_id, viewer.label(), "unknown");
        }
        removed
    }

    /// Forgets pending viewers a snapshot no longer lists anywhere: they
    /// left, were turned away, or their request expired. Returns them.
    fn forget_unlisted(&mut self, listed: impl Fn(&str) -> bool) -> Vec<String> {
        let mut forgotten = Vec::new();
        self.0.retain(|peer_id, viewer| {
            let keep = matches!(viewer, Viewer::Active { .. }) || listed(peer_id);
            if !keep {
                trace_viewer(peer_id, viewer.label(), "unknown");
                forgotten.push(peer_id.clone());
            }
            keep
        });
        forgotten
    }

    /// Active viewers a snapshot no longer lists as approved.
    fn departed(&self, approved: &HashSet<&str>) -> Vec<String> {
        self.0
            .iter()
            .filter(|(peer_id, viewer)| {
                matches!(viewer, Viewer::Active { .. }) && !approved.contains(peer_id.as_str())
            })
            .map(|(peer_id, _)| peer_id.clone())
            .collect()
    }

    /// A viewer's connection changed state. Returns whether to restart ICE
    /// now: a healthy connection that failed starts recovering.
    fn on_connection(&mut self, peer_id: &str, state: ConnectionState, now: Instant) -> bool {
        let Some(Viewer::Active {
            recovery,
            connection,
        }) = self.0.get_mut(peer_id)
        else {
            return false;
        };
        *connection = state;
        match state {
            ConnectionState::Connected => {
                if !matches!(recovery, Recovery::Healthy) {
                    *recovery = Recovery::Healthy;
                    trace_viewer(peer_id, "restarting", "active");
                }
                false
            }
            ConnectionState::Failed if *recovery == Recovery::Healthy => self.restart(peer_id, now),
            _ => false,
        }
    }

    /// Starts recovering an active viewer: an ICE restart now, judged at a
    /// deadline. Returns whether to restart now; a restart already in flight
    /// is left to run rather than stacked.
    fn restart(&mut self, peer_id: &str, now: Instant) -> bool {
        let Some(Viewer::Active { recovery, .. }) = self.0.get_mut(peer_id) else {
            return false;
        };
        if matches!(recovery, Recovery::Restarting { .. }) {
            return false;
        }
        *recovery = Recovery::Restarting {
            deadline: now + RECOVERY_TIMEOUT,
        };
        trace_viewer(peer_id, "active", "restarting");
        true
    }

    /// Restarts every active viewer, restarts in flight included, each with a
    /// fresh deadline: their offers went out under a peer id signaling no
    /// longer routes. Returns the viewers to restart now.
    fn restart_all(&mut self, now: Instant) -> Vec<String> {
        let mut restarted = Vec::new();
        for (peer_id, viewer) in &mut self.0 {
            if let Viewer::Active { recovery, .. } = viewer {
                *recovery = Recovery::Restarting {
                    deadline: now + RECOVERY_TIMEOUT,
                };
                restarted.push(peer_id.clone());
            }
        }
        restarted
    }

    /// The earliest recovery deadline, if any restart is in flight.
    fn next_deadline(&self) -> Option<Instant> {
        self.0
            .values()
            .filter_map(|viewer| match viewer {
                Viewer::Active {
                    recovery: Recovery::Restarting { deadline },
                    ..
                } => Some(*deadline),
                _ => None,
            })
            .min()
    }

    /// Judges every restart whose deadline has passed. A connection that is
    /// back to `Connected` recovered; any other is returned to be rebuilt.
    fn take_overdue(&mut self, now: Instant) -> Vec<String> {
        let mut rebuild = Vec::new();
        for (peer_id, viewer) in &mut self.0 {
            let Viewer::Active {
                recovery,
                connection,
            } = viewer
            else {
                continue;
            };
            let Recovery::Restarting { deadline } = *recovery else {
                continue;
            };
            if deadline > now {
                continue;
            }
            *recovery = Recovery::Healthy;
            if *connection == ConnectionState::Connected {
                trace_viewer(peer_id, "restarting", "active");
            } else {
                *recovery = Recovery::Rebuilt;
                *connection = ConnectionState::New;
                trace_viewer(peer_id, "restarting", "rebuilt");
                rebuild.push(peer_id.clone());
            }
        }
        rebuild
    }

    fn replace_transport(&mut self, peer_id: &str) -> bool {
        let Some(Viewer::Active {
            recovery,
            connection,
        }) = self.0.get_mut(peer_id)
        else {
            return false;
        };
        *recovery = Recovery::Healthy;
        *connection = ConnectionState::New;
        true
    }
}

fn trace_viewer(peer_id: &str, from: &str, to: &str) {
    tracing::debug!(viewer = %peer_id, from, to, "viewer state");
}

/// The broadcast's lifecycle within the session.
///
/// ```text
/// Starting --first auth:succeeded--> Running --room ends | broadcast fails--> Ended
/// ```
///
/// `Starting` holds everything the broadcast needs when it starts: the
/// capture to open with (`Some` exactly while the room is not idle), the
/// self-preview sink, a snapshot that outran `auth:succeeded`, and chat sent
/// before any viewer could receive it. Share commands apply to it as they do
/// to a running broadcast, so pausing before authentication holds.
/// Loss of the installed Windows capture parks only its head and announces idle.
/// Running retains its broadcast and peers. A retired head's loss is ignored.
enum Media {
    Starting {
        source: Option<SourceConfig>,
        preview: Option<FrameSink>,
        snapshot: Option<RoomSnapshot>,
        chat: Vec<String>,
    },
    Running {
        broadcast: Broadcast,
        events: mpsc::UnboundedReceiver<BroadcastEvent>,
    },
    Ended,
}

/// Whether the room is ending on this presenter's request.
///
/// ```text
/// Open    --CloseRoom-->        Closing { deadline }   room:close sent (queued while signaling is down)
/// Closing --room:closed-->      ends as RoomClosed
/// Closing --deadline | Leave--> ends as CloseUnconfirmed
/// ```
///
/// Closing stops the share at once, because the server may take a while to
/// answer. Until it does, share and admission commands are ignored and nobody
/// is auto-approved.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Room {
    Open,
    Closing { deadline: Instant },
}

/// What sound the broadcast carries, and whether a watchdog keeps it current.
///
/// `Fixed` is the configured capture, never revisited: no audio, the system
/// mix, or a pinned set of streams. `Watched` is a per-stream mix that starts
/// from `initial` and is reconciled every [`AUDIO_WATCH_INTERVAL`] against
/// the filter: selected applications that start playing join it, excluded ones never
/// do. Each poll runs off-thread, one at a time, so a wedged `pw-dump` cannot
/// pile up tasks or stall signaling.
///
/// Invariant: only a per-stream mix is watched. Without one, the media engine
/// only stores the targets a poll produces, and nothing that starts playing
/// later would ever be heard.
enum AudioPlan {
    Fixed(AudioCapture),
    Watched {
        initial: Vec<String>,
        filter: crate::audio_apps::AudioFilter,
        tick: tokio::time::Interval,
        probe: Option<tokio::task::JoinHandle<crate::audio_apps::DefaultAudioDecision>>,
        labels: HashMap<String, String>,
        /// Why the last look at what plays failed, if it did. None before the first.
        look: Option<Result<(), String>>,
    },
}

/// What the audio watchdog asks of the session.
enum AudioWatch {
    /// Time to poll the audio graph.
    Due,
    /// A poll finished; `Some` is the mix the exclusion policy wants now.
    Polled(Option<crate::audio_apps::DefaultAudioDecision>),
}

impl AudioPlan {
    fn new(audio: AudioCapture, filter: Option<crate::audio_apps::AudioFilter>) -> Self {
        match (audio, filter) {
            (AudioCapture::Streams { targets }, Some(filter)) => {
                let mut tick = tokio::time::interval(AUDIO_WATCH_INTERVAL);
                tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
                Self::Watched {
                    initial: targets,
                    filter,
                    tick,
                    probe: None,
                    labels: HashMap::new(),
                    look: None,
                }
            }
            (audio, Some(_)) => {
                tracing::warn!(
                    ?audio,
                    "an audio exclusion needs a per-stream mix to reconcile; ignoring it"
                );
                Self::Fixed(audio)
            }
            (audio, None) => Self::Fixed(audio),
        }
    }

    /// The capture the broadcast starts with.
    fn capture(&self) -> AudioCapture {
        match self {
            Self::Fixed(audio) => audio.clone(),
            Self::Watched { initial, .. } => AudioCapture::Streams {
                targets: initial.clone(),
            },
        }
    }

    /// What the others hear of this `mix`, by the names of the apps. Nobody
    /// knows that before the first look at what plays.
    fn reading(&self, mut mix: OutgoingAudio) -> Option<OutgoingAudio> {
        if let Self::Watched { labels, look, .. } = self
            && let OutgoingAudio::Applications { sources, .. } = &mut mix
        {
            let look = look.as_ref()?;
            for id in sources.iter_mut() {
                if let Some(label) = labels.get(id) {
                    id.clone_from(label);
                }
            }
            sources.sort();
            sources.dedup();
            if sources.is_empty()
                && let Err(reason) = look
            {
                mix = OutgoingAudio::Unavailable(reason.clone());
            }
        }
        Some(mix)
    }

    /// The watchdog's next event: a finished poll, or else the next tick.
    /// Never resolves for a fixed plan.
    async fn next(&mut self) -> AudioWatch {
        match self {
            Self::Fixed(_) => std::future::pending().await,
            Self::Watched {
                probe: Some(probe), ..
            } => AudioWatch::Polled(probe.await.ok()),
            Self::Watched {
                tick, probe: None, ..
            } => {
                tick.tick().await;
                AudioWatch::Due
            }
        }
    }
}

/// Hosts a room as its presenter: authenticates, admits viewers, and streams
/// one broadcast to every approved viewer until the room ends.
///
/// The room's life is independent of sharing. The broadcast starts on the
/// internal idle placeholder when no source is configured, and
/// [`PresenterCommand::StopShare`] returns to it without touching viewer
/// connections, so chat keeps flowing between shares. Only
/// [`PresenterCommand::CloseRoom`] ends the room for everyone.
///
/// Admission mirrors the web presenter: the set of active viewer connections
/// always follows the server's room snapshot, so approvals, departures, kicks,
/// and capacity changes converge from one authority. Each viewer's lifecycle
/// is a [`Viewer`]; the broadcast's is a [`Media`]; closing is a [`Room`].
pub struct PresenterSession {
    signaling: SignalingClient,
    signaling_events: mpsc::UnboundedReceiver<SignalingEvent>,
    updates: mpsc::UnboundedSender<PresenterUpdate>,
    commands: mpsc::UnboundedReceiver<PresenterCommand>,
    audio: AudioPlan,
    video_codecs: Vec<VideoCodecId>,
    frame_rate: u32,
    capture_ceiling: Option<(u32, u32)>,
    bitrate_kbps: u32,
    adaptive: bool,
    /// Whether every viewer gets the smaller picture.
    reduced_video: bool,
    /// Whether nobody hears what is shared.
    held_audio: bool,
    force_relay: bool,
    display_name: String,
    auto_approve: bool,
    /// The room's sharing state as this session drives it. The broadcast's
    /// pause valves follow it; [`Self::apply_sharing`] changes both together.
    sharing: SharingState,
    media: Media,
    self_peer_id: Option<String>,
    viewers: Viewers,
    room: Room,
    /// Fires shortly before the current ICE configuration's TURN credentials
    /// expire; an `ice:refresh` keeps restarts and rebuilds relay-capable.
    ice_refresh: Option<Pin<Box<tokio::time::Sleep>>>,
}

impl PresenterSession {
    pub fn start(
        config: PresenterSessionConfig,
        updates: mpsc::UnboundedSender<PresenterUpdate>,
        commands: mpsc::UnboundedReceiver<PresenterCommand>,
    ) -> Self {
        let server = ServerEndpoints {
            signaling_url: config.signaling_url,
            origin: config.origin,
        };
        let (signaling, signaling_events) =
            SignalingClient::connect_presenter(server, config.room_id, &config.presenter_secret);
        let sharing = if config.source.is_some() {
            SharingState::Live
        } else {
            SharingState::Idle
        };
        Self {
            signaling,
            signaling_events,
            updates,
            commands,
            audio: AudioPlan::new(config.audio, config.audio_filter),
            video_codecs: config.video_codecs,
            frame_rate: config.frame_rate,
            capture_ceiling: config.capture_ceiling,
            bitrate_kbps: config.bitrate_kbps,
            adaptive: config.adaptive,
            reduced_video: false,
            held_audio: false,
            force_relay: config.force_relay,
            display_name: config
                .display_name
                .unwrap_or_else(|| "Presenter".to_owned()),
            auto_approve: config.auto_approve,
            sharing,
            media: Media::Starting {
                source: config.source,
                preview: config.preview_frames,
                snapshot: None,
                chat: Vec::new(),
            },
            self_peer_id: None,
            viewers: Viewers::default(),
            room: Room::Open,
            ice_refresh: None,
        }
    }

    /// Runs until the session ends. However it does, whoever stays in the room
    /// hears that nothing is shared any more. Otherwise they would wait for the
    /// picture until the server gives up on this session.
    pub async fn run(mut self) -> Result<PresenterEnd, PresenterError> {
        let end = self.serve().await;
        if self.sharing != SharingState::Idle {
            self.announce_sharing(SharingState::Idle);
        }
        self.media = Media::Ended;
        self.signaling.disconnect(false);
        end
    }

    async fn serve(&mut self) -> Result<PresenterEnd, PresenterError> {
        let mut guard = SessionGuard::new();
        let mut meter_tick = tokio::time::interval(Duration::from_millis(200));
        meter_tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        loop {
            let delay = match guard.check() {
                Ok(delay) => delay,
                Err(end) => return guard_ended(end),
            };
            let broadcast_event = async {
                match &mut self.media {
                    Media::Running { events, .. } => events.recv().await,
                    Media::Starting { .. } | Media::Ended => std::future::pending().await,
                }
            };
            let room = self.room;
            let close_timeout = async move {
                match room {
                    Room::Closing { deadline } => tokio::time::sleep_until(deadline).await,
                    Room::Open => std::future::pending().await,
                }
            };
            let next_recovery = self.viewers.next_deadline();
            let recovery_due = async move {
                match next_recovery {
                    Some(deadline) => tokio::time::sleep_until(deadline).await,
                    None => std::future::pending().await,
                }
            };
            let ice_refresh_due = async {
                match &mut self.ice_refresh {
                    Some(sleep) => sleep.as_mut().await,
                    None => std::future::pending().await,
                }
            };
            let audio_watch = self.audio.next();
            tokio::select! {
                () = tokio::time::sleep(delay) => continue,
                watch = audio_watch => self.handle_audio_watch(watch),
                _ = meter_tick.tick(), if self.sharing == SharingState::Live => self.report_audio(),
                command = self.commands.recv() => {
                    // A dropped command handle leaves the room open; closing
                    // is always an explicit CloseRoom.
                    let Some(command) = command else {
                        return Ok(self.left());
                    };
                    if let Some(end) = self.handle_command(command) {
                        return Ok(end);
                    }
                }
                () = close_timeout => {
                    tracing::warn!("the room close was not confirmed in time; finishing anyway");
                    return Ok(PresenterEnd::CloseUnconfirmed);
                }
                () = ice_refresh_due => {
                    self.signaling.send(ClientMessage::IceRefresh {
                        protocol_version: PROTOCOL_VERSION,
                        request_id: new_request_id(),
                    });
                    // Retry cadence until the refreshed configuration arrives
                    // and re-arms the timer from its expiry.
                    self.ice_refresh = Some(Box::pin(tokio::time::sleep(ice_refresh_retry())));
                }
                () = recovery_due => self.settle_recoveries(),
                event = broadcast_event => {
                    if let Some(event) = event {
                        self.handle_broadcast(event)?;
                    }
                }
                event = self.signaling_events.recv() => {
                    let Some(event) = event else {
                        return guard_ended(End::Unreachable);
                    };
                    if let Err(end) = guard.observe(&event) {
                        return guard_ended(end);
                    }
                    match event {
                        SignalingEvent::State(state) => {
                            let _ = self.updates.send(PresenterUpdate::Signaling(state));
                        }
                        SignalingEvent::Message(message) => {
                            if let Some(end) = self.handle_message(*message)? {
                                return Ok(end);
                            }
                        }
                    }
                }
            }
        }
    }

    fn report_audio(&self) {
        let Some(broadcast) = self.broadcast() else {
            return;
        };
        broadcast.recover_audio(std::time::Instant::now());
        if let Some(reading) = self.audio.reading(broadcast.outgoing_audio()) {
            let _ = self.updates.send(PresenterUpdate::Audio(reading));
        }
    }

    fn handle_audio_watch(&mut self, watch: AudioWatch) {
        let AudioPlan::Watched {
            filter,
            probe,
            labels,
            look,
            ..
        } = &mut self.audio
        else {
            return;
        };
        match watch {
            // Poll off-thread: pw-dump is a subprocess, and a wedged audio
            // graph must not stall signaling or chat.
            AudioWatch::Due => {
                if matches!(self.media, Media::Running { .. }) {
                    let filter = filter.clone();
                    *probe = Some(tokio::task::spawn_blocking(move || filter.inspect()));
                }
            }
            AudioWatch::Polled(decision) => {
                use crate::audio_apps::{DefaultAudioDecision, NoAudioReason};
                *probe = None;
                let apps = match decision {
                    Some(DefaultAudioDecision::Share(apps)) => apps,
                    Some(DefaultAudioDecision::NoAudio(NoAudioReason::GraphUnreadable(reason))) => {
                        *look = Some(Err(reason));
                        return;
                    }
                    Some(DefaultAudioDecision::NoAudio(_)) => Vec::new(),
                    None => return,
                };
                *look = Some(Ok(()));
                *labels = apps
                    .iter()
                    .map(|app| (app.serial.to_string(), app.display_name()))
                    .collect();
                let targets = apps
                    .iter()
                    .map(|app| app.serial.to_string())
                    .collect::<Vec<_>>();
                if let Some(broadcast) = self.broadcast() {
                    broadcast.set_audio_streams(&targets);
                }
            }
        }
    }

    fn handle_command(&mut self, command: PresenterCommand) -> Option<PresenterEnd> {
        if let Room::Closing { .. } = self.room {
            match command {
                PresenterCommand::Leave => return Some(self.left()),
                PresenterCommand::Chat(_)
                | PresenterCommand::RestartIce(_)
                | PresenterCommand::SetDisplayName(_)
                | PresenterCommand::LimitVideo { .. } => {}
                ignored => {
                    tracing::debug!(command = ?ignored, "ignoring a command while the room closes");
                    return None;
                }
            }
        }
        match command {
            PresenterCommand::Marker(signal) => {
                if self.sharing == SharingState::Live
                    && let Media::Running { broadcast, .. } = &self.media
                {
                    broadcast.send_marker(&signal);
                }
            }
            PresenterCommand::Chat(text) => {
                if let Some(envelope) = chat_envelope(&self.display_name, &text) {
                    match &mut self.media {
                        Media::Running { broadcast, .. } => broadcast.send_chat(&envelope),
                        Media::Starting { chat, .. } => queue_chat(chat, envelope),
                        Media::Ended => {}
                    }
                } else {
                    tracing::warn!("dropping an oversized outbound chat message");
                }
            }
            PresenterCommand::StartShare(source) => self.share(source, None),
            PresenterCommand::StartReviewedShare(source, label) => self.share(source, Some(label)),
            PresenterCommand::PauseShare => {
                if self.sharing == SharingState::Live {
                    self.apply_sharing(SharingState::Paused);
                }
            }
            PresenterCommand::ResumeShare => {
                if self.sharing == SharingState::Paused {
                    self.apply_sharing(SharingState::Live);
                }
            }
            PresenterCommand::StopShare => self.stop_share(),
            PresenterCommand::CloseRoom => {
                self.signaling.send(ClientMessage::RoomClose {
                    protocol_version: PROTOCOL_VERSION,
                    request_id: new_request_id(),
                });
                tracing::debug!(from = "open", to = "closing", "room state");
                self.room = Room::Closing {
                    deadline: Instant::now() + CLOSE_TIMEOUT,
                };
                if self.sharing != SharingState::Idle {
                    self.stop_share();
                }
            }
            PresenterCommand::Leave => return Some(self.left()),
            PresenterCommand::ApproveViewer(peer_id) => {
                if let Some(request_id) = self.viewers.approve(&peer_id) {
                    self.signaling.send(ClientMessage::ViewerApprove {
                        protocol_version: PROTOCOL_VERSION,
                        request_id,
                        peer_id,
                    });
                }
            }
            PresenterCommand::RejectViewer(peer_id) => {
                self.viewers.reject(&peer_id);
                self.signaling.send(ClientMessage::ViewerReject {
                    protocol_version: PROTOCOL_VERSION,
                    request_id: new_request_id(),
                    peer_id,
                });
            }
            PresenterCommand::KickViewer(peer_id) => {
                self.signaling.send(ClientMessage::ViewerKick {
                    protocol_version: PROTOCOL_VERSION,
                    request_id: new_request_id(),
                    peer_id,
                });
            }
            PresenterCommand::RestartIce(peer_id) => self.restart_ice(&peer_id),
            PresenterCommand::SetDisplayName(name) => {
                // The presenter's name lives only in the chat envelope; the
                // server tracks display names for viewers alone.
                self.display_name = name;
            }
            PresenterCommand::LimitVideo { reduced } => {
                self.reduced_video = reduced;
                if let Some(broadcast) = self.broadcast() {
                    broadcast.limit_video(reduced);
                }
            }
            PresenterCommand::HoldAudio(held) => {
                self.held_audio = held;
                if let Some(broadcast) = self.broadcast() {
                    broadcast.hold_audio(held);
                }
            }
        }
        None
    }

    /// Starts or switches the shared capture; replacing the capture head
    /// covers both, without touching viewer connections. The room goes live.
    fn share(&mut self, source: SourceConfig, label: Option<SecretString>) {
        match &mut self.media {
            Media::Running { broadcast, .. } => match broadcast.replace_source(source) {
                Ok(()) => {}
                Err(error) => return self.share_failed(&error),
            },
            // Not authenticated yet: hold the capture for the broadcast start.
            Media::Starting { source: held, .. } => {
                *held = Some(source);
            }
            Media::Ended => return,
        }
        if let Some(label) = label {
            let _ = self.updates.send(PresenterUpdate::SourceApplied(label));
        }
        self.apply_sharing(SharingState::Live);
    }

    fn stop_share(&mut self) {
        match &mut self.media {
            Media::Running { broadcast, .. } => match broadcast.idle() {
                Ok(()) => self.apply_sharing(SharingState::Idle),
                Err(error) => {
                    tracing::warn!(%error, "the share could not be stopped");
                    let _ = self.updates.send(PresenterUpdate::ShareFailed {
                        message: error.to_string(),
                    });
                }
            },
            Media::Starting { source, .. } => {
                *source = None;
                self.apply_sharing(SharingState::Idle);
            }
            Media::Ended => {}
        }
    }

    fn share_failed(&self, error: &BroadcastError) {
        tracing::warn!(%error, "the capture could not be shared");
        let _ = self.updates.send(PresenterUpdate::ShareFailed {
            message: error.to_string(),
        });
    }

    fn broadcast(&self) -> Option<&Broadcast> {
        match &self.media {
            Media::Running { broadcast, .. } => Some(broadcast),
            Media::Starting { .. } | Media::Ended => None,
        }
    }

    fn handle_message(
        &mut self,
        message: ServerMessage,
    ) -> Result<Option<PresenterEnd>, PresenterError> {
        match message {
            ServerMessage::AuthSucceeded {
                server_timestamp,
                peer_id,
                resume_expires_at,
                snapshot,
                ice_configuration,
                ..
            } => {
                let grace = server_time_between(&server_timestamp, &resume_expires_at);
                if let Some(grace) = grace.and_then(|grace| Duration::try_from(grace).ok()) {
                    let _ = self.updates.send(PresenterUpdate::Grace(grace));
                }
                let fresh_identity = self
                    .self_peer_id
                    .as_deref()
                    .is_some_and(|known| known != peer_id);
                self.self_peer_id = Some(peer_id);
                self.schedule_ice_refresh(&server_timestamp, &ice_configuration.expires_at);
                let buffered = match &self.media {
                    // Re-authentication after a signaling drop: the broadcast
                    // and every viewer connection keep running; only the ICE
                    // configuration is refreshed in case TURN credentials
                    // rotated. Media is never torn down for a signaling blip.
                    Media::Running { broadcast, .. } => {
                        broadcast.set_ice(&ice_configuration);
                        if fresh_identity {
                            // The resume window lapsed and this is a fresh
                            // authentication under a new peer id. Viewers
                            // still hold working media, so each is re-offered
                            // via an ICE restart to converge signaling routes
                            // on the new peer id.
                            for peer in self.viewers.restart_all(Instant::now()) {
                                self.restart_or_replace(&peer);
                            }
                        }
                        None
                    }
                    Media::Starting { .. } => self.start_broadcast(ice_configuration)?,
                    Media::Ended => None,
                };
                // Converge the server on this session's sharing state, then
                // report it so a GUI has the initial value.
                self.announce_sharing(self.sharing);
                let _ = self
                    .updates
                    .send(PresenterUpdate::SharingState(self.sharing));
                self.apply_snapshot(&snapshot);
                // A snapshot that outran auth:succeeded is newer than the auth
                // outcome's; apply it last so its membership wins.
                if let Some(buffered) = buffered {
                    self.apply_snapshot(&buffered);
                }
            }
            ServerMessage::RoomSnapshot { snapshot, .. } => self.apply_snapshot(&snapshot),
            ServerMessage::ViewerPending { viewer, .. } => self.note_pending(&viewer),
            ServerMessage::ViewerDisplayNameUpdated {
                peer_id,
                display_name,
                ..
            } => {
                if let Some(broadcast) = self.broadcast() {
                    broadcast.set_viewer_display_name(&peer_id, display_name.as_deref());
                    let _ = self.updates.send(PresenterUpdate::ViewerName {
                        peer_id,
                        display_name,
                    });
                }
            }
            ServerMessage::ViewerResumed {
                peer_id,
                needs_offer: Some(true),
                ..
            } => {
                if self.viewers.replace_transport(&peer_id) {
                    self.rebuild_viewer(peer_id);
                }
            }
            ServerMessage::ViewerLeft { peer_id, .. }
            | ServerMessage::ViewerKicked { peer_id, .. } => {
                self.drop_viewer(&peer_id);
            }
            ServerMessage::SignalAnswer {
                source_peer_id,
                sdp,
                ..
            } => {
                if let Some(broadcast) = self.broadcast()
                    && broadcast.accept_answer(&source_peer_id, &sdp).is_err()
                {
                    tracing::warn!("a viewer sent an unusable answer; awaiting renegotiation");
                }
            }
            ServerMessage::SignalIceCandidate {
                source_peer_id,
                candidate,
                sdp_m_line_index,
                ..
            } => {
                if let Some(broadcast) = self.broadcast() {
                    broadcast.add_remote_candidate(
                        &source_peer_id,
                        u32::from(sdp_m_line_index.unwrap_or(0)),
                        &candidate,
                    );
                }
            }
            ServerMessage::SignalIceRestart { source_peer_id, .. } => {
                // A viewer that detected its own connection failing asks for a
                // restart; drive it through the same escalating recovery.
                self.restart_ice(&source_peer_id);
            }
            ServerMessage::IceConfiguration {
                configuration,
                server_timestamp,
                ..
            } => {
                self.schedule_ice_refresh(&server_timestamp, &configuration.expires_at);
                if let Some(broadcast) = self.broadcast() {
                    broadcast.set_ice(&configuration);
                }
            }
            ServerMessage::RoomClosed { .. } => return Ok(Some(PresenterEnd::RoomClosed)),
            ServerMessage::RoomExpired { .. } => return Ok(Some(PresenterEnd::RoomExpired)),
            ServerMessage::AuthFailed { message, .. } => {
                return Err(PresenterError::AuthenticationFailed(message));
            }
            ServerMessage::Error {
                code,
                message,
                request_id,
                ..
            } => match code {
                ErrorCode::RoomClosed => return Ok(Some(PresenterEnd::RoomClosed)),
                ErrorCode::RoomExpired => return Ok(Some(PresenterEnd::RoomExpired)),
                // A rejected message (a kick for a viewer that already left,
                // a replayed approval, a rate limit) must not end the room. A
                // refused approval (the room is full) leaves the viewer
                // pending, so it is asked about again when the room next
                // lists it, typically once a slot frees.
                _ => match request_id
                    .as_deref()
                    .and_then(|request_id| self.viewers.on_refused(request_id))
                {
                    Some(peer_id) => tracing::warn!(
                        viewer = %peer_id,
                        ?code,
                        %message,
                        "the server refused an approval; the request stands"
                    ),
                    None => tracing::warn!(?code, %message, "the server rejected a message"),
                },
            },
            _ => {}
        }
        Ok(None)
    }

    /// Starts the broadcast on first authentication from everything held in
    /// [`Media::Starting`]. Returns the snapshot that outran `auth:succeeded`,
    /// if one did.
    fn start_broadcast(
        &mut self,
        ice: IceConfiguration,
    ) -> Result<Option<RoomSnapshot>, PresenterError> {
        let Media::Starting {
            source,
            preview,
            snapshot,
            chat,
        } = std::mem::replace(&mut self.media, Media::Ended)
        else {
            return Ok(None);
        };
        let (broadcast, events) = Broadcast::start(BroadcastConfig {
            source: source.unwrap_or(SourceConfig::Idle),
            audio: self.audio.capture(),
            video_codecs: self.video_codecs.clone(),
            frame_rate: self.frame_rate,
            ice,
            force_relay: self.force_relay,
            preview_frames: preview,
            capture_ceiling: self.capture_ceiling,
        })?;
        broadcast.limit_video(self.reduced_video);
        broadcast.hold_audio(self.held_audio);
        for envelope in chat {
            broadcast.send_chat(&envelope);
        }
        self.media = Media::Running { broadcast, events };
        // A pause made before authentication holds: no viewer exists yet, and
        // viewers added while paused start paused.
        self.sync_pause();
        if let AudioPlan::Watched { tick, .. } = &mut self.audio {
            // So that the sound comes with the picture, and not up to half a second later.
            tick.reset_immediately();
        }
        Ok(snapshot)
    }

    fn handle_broadcast(&mut self, event: BroadcastEvent) -> Result<(), PresenterError> {
        match event {
            BroadcastEvent::Stage { peer_id, signal } => {
                if self.sharing == SharingState::Live {
                    let _ = self
                        .updates
                        .send(PresenterUpdate::Stage { peer_id, signal });
                }
            }
            BroadcastEvent::Chat { peer_id, text } => match ChatMessage::from_json(&text) {
                Some(chat) => {
                    let _ = self.updates.send(PresenterUpdate::Chat {
                        peer_id,
                        sender: chat.sender,
                        text: chat.text,
                    });
                }
                None => {
                    tracing::warn!(viewer = %peer_id, "dropping a chat payload that is not a ChatMessage envelope");
                }
            },
            BroadcastEvent::Offer {
                peer_id,
                sdp,
                ice_restart,
            } => {
                self.signaling.send(ClientMessage::SignalOffer {
                    protocol_version: PROTOCOL_VERSION,
                    request_id: new_request_id(),
                    destination_peer_id: peer_id,
                    sdp,
                    ice_restart,
                });
            }
            BroadcastEvent::IceCandidate {
                peer_id,
                candidate,
                sdp_m_line_index,
            } => {
                self.signaling.send(ClientMessage::SignalIceCandidate {
                    protocol_version: PROTOCOL_VERSION,
                    request_id: new_request_id(),
                    destination_peer_id: peer_id,
                    candidate,
                    sdp_mid: None,
                    sdp_m_line_index: Some(u16::try_from(sdp_m_line_index).unwrap_or(u16::MAX)),
                });
            }
            BroadcastEvent::ViewerConnection { peer_id, state } => {
                if self.viewers.on_connection(&peer_id, state, Instant::now()) {
                    self.restart_or_replace(&peer_id);
                }
                let _ = self
                    .updates
                    .send(PresenterUpdate::ViewerConnection { peer_id, state });
            }
            BroadcastEvent::ViewerStats { peer_id, stats } => {
                let _ = self
                    .updates
                    .send(PresenterUpdate::ViewerStats { peer_id, stats });
            }
            BroadcastEvent::CaptureLost { source_id, message } => {
                if let Media::Running { broadcast, .. } = &mut self.media
                    && broadcast
                        .idle_if_source(&source_id)
                        .map_err(|error| PresenterError::Broadcast(error.to_string()))?
                {
                    self.apply_sharing(SharingState::Idle);
                    let _ = self.updates.send(PresenterUpdate::CaptureLost { message });
                }
            }
            BroadcastEvent::Ended { reason } => return Err(PresenterError::Broadcast(reason)),
        }
        Ok(())
    }

    fn encoder_settings(&self) -> EncoderSettings {
        EncoderSettings {
            bitrate_kbps: self.bitrate_kbps,
            adaptive: self.adaptive,
        }
    }

    /// Starts recovering one viewer: an ICE restart now, and a deadline after
    /// which the connection is rebuilt unless it is connected again.
    fn restart_ice(&mut self, peer_id: &str) {
        if self.viewers.restart(peer_id, Instant::now()) {
            self.restart_or_replace(peer_id);
        }
    }

    fn restart_or_replace(&mut self, peer_id: &str) {
        if let Some(broadcast) = self.broadcast()
            && !broadcast.restart_ice(peer_id)
            && self.viewers.replace_transport(peer_id)
        {
            self.rebuild_viewer(peer_id.to_owned());
        }
    }

    /// Fires at the earliest recovery deadline. A connection still not
    /// connected by its deadline is torn down and rebuilt from a fresh
    /// encoder and transport.
    fn settle_recoveries(&mut self) {
        for peer_id in self.viewers.take_overdue(Instant::now()) {
            tracing::warn!(viewer = %peer_id, "ICE restart did not recover; rebuilding the connection");
            self.rebuild_viewer(peer_id);
        }
    }

    fn rebuild_viewer(&mut self, peer_id: String) {
        let settings = self.encoder_settings();
        let Some(broadcast) = self.broadcast() else {
            return;
        };
        // Removing forgets the name relayed chat is stamped with; keep it,
        // or the rebuilt viewer's chat reads "Viewer" until the next snapshot.
        let display_name = broadcast.viewer_display_name(&peer_id);
        broadcast.remove_viewer(&peer_id);
        match broadcast.add_viewer(&peer_id, settings) {
            Ok(()) => broadcast.set_viewer_display_name(&peer_id, display_name.as_deref()),
            Err(error) => {
                tracing::warn!(%error, viewer = %peer_id, "the rebuilt connection could not be created");
                self.viewers.remove(&peer_id);
                let _ = self.updates.send(PresenterUpdate::ViewerLeft { peer_id });
            }
        }
    }

    /// The snapshot is the authority on membership: every approved viewer gets
    /// a connection, and connections without an approved viewer are dropped.
    /// Pending viewers listed in it are surfaced as join requests, so
    /// requests made while the presenter was disconnected are not lost.
    fn apply_snapshot(&mut self, snapshot: &RoomSnapshot) {
        let _ = self.updates.send(PresenterUpdate::RoomExpiry {
            expires_in_seconds: snapshot.expires_in_seconds,
        });
        let approved: HashSet<&str> = snapshot
            .approved_viewers
            .iter()
            .map(|viewer| viewer.peer_id.as_str())
            .collect();
        let pending: HashSet<&str> = snapshot
            .pending_viewers
            .iter()
            .map(|viewer| viewer.peer_id.as_str())
            .collect();
        let withdrawn = self
            .viewers
            .forget_unlisted(|peer_id| pending.contains(peer_id) || approved.contains(peer_id));
        for peer_id in withdrawn {
            let _ = self.updates.send(PresenterUpdate::ViewerLeft { peer_id });
        }
        for viewer in &snapshot.pending_viewers {
            self.note_pending(viewer);
        }
        if let Media::Starting {
            snapshot: buffered, ..
        } = &mut self.media
        {
            *buffered = Some(snapshot.clone());
            return;
        }
        let settings = self.encoder_settings();
        let Media::Running { broadcast, .. } = &self.media else {
            return;
        };
        for viewer in &snapshot.approved_viewers {
            let peer_id = &viewer.peer_id;
            // Relayed chat is stamped with the server-known name, so keep the
            // broadcast's map current even for viewers already connected.
            broadcast.set_viewer_display_name(peer_id, viewer.display_name.as_deref());
            if !self.viewers.admit(peer_id) {
                let _ = self.updates.send(PresenterUpdate::ViewerName {
                    peer_id: peer_id.clone(),
                    display_name: viewer.display_name.clone(),
                });
                continue;
            }
            match broadcast.add_viewer(peer_id, settings) {
                Ok(()) => {
                    let _ = self.updates.send(PresenterUpdate::ViewerJoined {
                        peer_id: peer_id.clone(),
                        display_name: viewer.display_name.clone(),
                        friend_code: viewer.friend_code.clone(),
                    });
                }
                Err(error) => {
                    tracing::warn!(%error, "a viewer connection could not be created");
                    self.viewers.remove(peer_id);
                }
            }
        }
        for peer_id in self.viewers.departed(&approved) {
            self.drop_viewer(&peer_id);
        }
    }

    /// Reports a join request once, and answers it immediately when
    /// auto-approval is on and the room is not closing.
    fn note_pending(&mut self, viewer: &PeerSnapshot) {
        let auto_approve = self.auto_approve && self.room == Room::Open;
        let noted = self.viewers.on_pending(&viewer.peer_id, auto_approve);
        if let Some(request_id) = noted.approve {
            self.signaling.send(ClientMessage::ViewerApprove {
                protocol_version: PROTOCOL_VERSION,
                request_id,
                peer_id: viewer.peer_id.clone(),
            });
        }
        if noted.announce {
            let _ = self.updates.send(PresenterUpdate::JoinRequested {
                peer_id: viewer.peer_id.clone(),
                display_name: viewer.display_name.clone(),
                friend_code: viewer.friend_code.clone(),
            });
        }
    }

    /// Forgets a viewer that left or was kicked: an active one loses its
    /// connection, a pending one's request is withdrawn.
    fn drop_viewer(&mut self, peer_id: &str) {
        match self.viewers.remove(peer_id) {
            Some(Viewer::Active { .. }) => {
                if let Some(broadcast) = self.broadcast() {
                    broadcast.remove_viewer(peer_id);
                }
            }
            Some(Viewer::Pending { .. }) => {}
            None => return,
        }
        let _ = self.updates.send(PresenterUpdate::ViewerLeft {
            peer_id: peer_id.to_owned(),
        });
    }

    /// Arms the credential-refresh timer for a configuration expiring at
    /// `expires_at`, replacing any earlier schedule.
    fn schedule_ice_refresh(&mut self, server_timestamp: &str, expires_at: &str) {
        self.ice_refresh = Some(Box::pin(tokio::time::sleep(ice_refresh_delay(
            server_timestamp,
            expires_at,
        ))));
    }

    /// Moves the room to `target`: the one place the session's sharing state
    /// and the broadcast's pause valves change, so they cannot drift apart.
    fn apply_sharing(&mut self, target: SharingState) {
        if self.sharing != target {
            tracing::debug!(from = ?self.sharing, to = ?target, "sharing state");
        }
        self.sharing = target;
        self.sync_pause();
        self.announce_sharing(target);
        let _ = self.updates.send(PresenterUpdate::SharingState(target));
    }

    /// Sets the broadcast's pause valves from the sharing state. Only `Paused`
    /// drops media: `Live` always streams, and `Idle` must not leave the
    /// placeholder dropped, or a later share (Pause -> Stop -> Start) would
    /// leave every viewer silent while the room announces Live.
    fn sync_pause(&self) {
        if let Some(broadcast) = self.broadcast() {
            if self.sharing == SharingState::Paused {
                broadcast.pause();
            } else {
                broadcast.resume();
            }
        }
    }

    fn announce_sharing(&self, sharing_state: SharingState) {
        self.signaling.send(ClientMessage::RoomUpdateSharingState {
            protocol_version: PROTOCOL_VERSION,
            request_id: new_request_id(),
            sharing_state,
        });
    }

    /// The end of a session that goes without closing the room, or, while a
    /// close is pending, without waiting for its confirmation.
    fn left(&self) -> PresenterEnd {
        match self.room {
            Room::Open => PresenterEnd::Left,
            Room::Closing { .. } => PresenterEnd::CloseUnconfirmed,
        }
    }
}

fn guard_ended(end: End) -> Result<PresenterEnd, PresenterError> {
    match end {
        End::Expired => Ok(PresenterEnd::RoomExpired),
        End::Unreachable => Err(PresenterError::SignalingEnded),
    }
}

/// Wraps outgoing chat in the protocol's [`ChatMessage`] envelope; the same
/// JSON shape the web client sends on the `chat` data channel.
pub(crate) fn chat_envelope(sender: &str, text: &str) -> Option<String> {
    ChatMessage {
        sender: sender.to_owned(),
        text: text.to_owned(),
    }
    .to_json()
}

pub(crate) fn queue_chat(queue: &mut Vec<String>, envelope: String) {
    if queue.len() >= CHAT_MAX_QUEUED_MESSAGES {
        queue.remove(0);
    }
    queue.push(envelope);
}

#[cfg(test)]
mod chat_tests {
    use super::*;
    use clarity_protocol::CHAT_MAX_TEXT_CHARACTERS;

    #[test]
    fn chat_envelopes_and_pre_connection_queue_are_bounded() {
        assert!(chat_envelope("June", &"x".repeat(CHAT_MAX_TEXT_CHARACTERS)).is_some());
        assert!(chat_envelope("June", &"x".repeat(CHAT_MAX_TEXT_CHARACTERS + 1)).is_none());

        let mut queue = Vec::new();
        for index in 0..=CHAT_MAX_QUEUED_MESSAGES {
            queue_chat(&mut queue, index.to_string());
        }
        assert_eq!(queue.len(), CHAT_MAX_QUEUED_MESSAGES);
        assert_eq!(queue.first().map(String::as_str), Some("1"));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PEER: &str = "viewer-1";

    fn seconds(value: f64) -> Duration {
        Duration::from_secs_f64(value)
    }

    fn recovery(viewers: &Viewers, peer_id: &str) -> Recovery {
        match viewers.0.get(peer_id) {
            Some(Viewer::Active { recovery, .. }) => *recovery,
            other => panic!("{peer_id} is not active: {other:?}"),
        }
    }

    /// An active viewer whose connection reached `Connected` at `t0`.
    fn connected(t0: Instant) -> Viewers {
        let mut viewers = Viewers::default();
        assert!(viewers.admit(PEER));
        assert!(!viewers.on_connection(PEER, ConnectionState::Connected, t0));
        viewers
    }

    #[test]
    fn a_resume_with_lost_media_replaces_the_transport_and_cancels_its_deadline() {
        let now = Instant::now();
        let mut viewers = connected(now);
        assert!(viewers.restart(PEER, now));
        assert!(viewers.replace_transport(PEER));
        assert_eq!(
            viewers.0[PEER],
            Viewer::Active {
                recovery: Recovery::Healthy,
                connection: ConnectionState::New,
            }
        );
        assert!(viewers.take_overdue(now + RECOVERY_TIMEOUT).is_empty());
        assert!(!viewers.replace_transport("unknown"));
    }

    #[test]
    fn a_failed_connection_restarts_and_is_rebuilt_if_still_down_at_its_deadline() {
        let t0 = Instant::now();
        let mut viewers = connected(t0);
        assert!(viewers.on_connection(PEER, ConnectionState::Failed, t0));
        assert_eq!(viewers.next_deadline(), Some(t0 + RECOVERY_TIMEOUT));
        assert!(viewers.take_overdue(t0 + seconds(7.9)).is_empty());
        assert_eq!(viewers.take_overdue(t0 + RECOVERY_TIMEOUT), [PEER]);
        assert_eq!(
            viewers.0[PEER],
            Viewer::Active {
                recovery: Recovery::Rebuilt,
                connection: ConnectionState::New,
            },
            "the rebuilt connection starts over"
        );
        assert_eq!(viewers.next_deadline(), None);
    }

    #[test]
    fn a_restart_that_reconnects_is_not_rebuilt() {
        let t0 = Instant::now();
        let mut viewers = connected(t0);
        assert!(viewers.on_connection(PEER, ConnectionState::Failed, t0));
        assert!(!viewers.on_connection(PEER, ConnectionState::Connected, t0 + seconds(2.0)));
        assert_eq!(recovery(&viewers, PEER), Recovery::Healthy);
        assert!(viewers.take_overdue(t0 + seconds(30.0)).is_empty());
    }

    /// A restart on a connection that never left `Connected` (a manual
    /// restart, a viewer's `signal:ice-restart`, or the fresh-identity
    /// re-offer) recovered if the connection is still connected at the
    /// deadline, even when no new `Connected` event arrived.
    #[test]
    fn a_restart_on_a_connected_link_is_not_rebuilt() {
        let t0 = Instant::now();
        let mut viewers = connected(t0);
        assert!(viewers.restart(PEER, t0));
        assert!(viewers.take_overdue(t0 + RECOVERY_TIMEOUT).is_empty());
        assert_eq!(recovery(&viewers, PEER), Recovery::Healthy);

        assert_eq!(viewers.restart_all(t0 + seconds(10.0)), [PEER]);
        assert!(viewers.take_overdue(t0 + seconds(18.0)).is_empty());
    }

    #[test]
    fn repeated_failures_after_rebuild_wait_for_recovery_or_explicit_retry() {
        let now = Instant::now();
        let mut viewers = connected(now);
        assert!(viewers.on_connection(PEER, ConnectionState::Failed, now));
        let at = now + RECOVERY_TIMEOUT;
        assert_eq!(viewers.take_overdue(at), [PEER]);
        assert!(!viewers.on_connection(PEER, ConnectionState::Failed, at));
        assert!(viewers.restart(PEER, at));
        assert_eq!(viewers.take_overdue(at + RECOVERY_TIMEOUT), [PEER]);
        assert!(!viewers.on_connection(PEER, ConnectionState::Connected, at + RECOVERY_TIMEOUT));
        assert!(viewers.on_connection(PEER, ConnectionState::Failed, at + RECOVERY_TIMEOUT));
    }

    /// Failed at t0, Connected at t2, Failed again at t5: the t0 episode's
    /// deadline (t8) must not judge the t5 restart three seconds in.
    #[test]
    fn a_stale_deadline_does_not_cut_a_later_restart_short() {
        let t0 = Instant::now();
        let mut viewers = connected(t0);
        assert!(viewers.on_connection(PEER, ConnectionState::Failed, t0));
        viewers.on_connection(PEER, ConnectionState::Connected, t0 + seconds(2.0));
        assert!(viewers.on_connection(PEER, ConnectionState::Failed, t0 + seconds(5.0)));

        assert!(viewers.take_overdue(t0 + seconds(8.0)).is_empty());
        assert_eq!(
            recovery(&viewers, PEER),
            Recovery::Restarting {
                deadline: t0 + seconds(5.0) + RECOVERY_TIMEOUT
            }
        );
        assert_eq!(viewers.take_overdue(t0 + seconds(13.0)), [PEER]);
    }

    #[test]
    fn restarts_in_flight_are_not_stacked_but_a_fresh_identity_rearms_them() {
        let t0 = Instant::now();
        let mut viewers = connected(t0);
        assert!(viewers.restart(PEER, t0));
        assert!(
            !viewers.restart(PEER, t0 + seconds(1.0)),
            "already restarting"
        );
        assert!(!viewers.on_connection(PEER, ConnectionState::Failed, t0 + seconds(1.0)));
        assert_eq!(viewers.next_deadline(), Some(t0 + RECOVERY_TIMEOUT));

        assert_eq!(viewers.restart_all(t0 + seconds(4.0)), [PEER]);
        assert_eq!(
            viewers.next_deadline(),
            Some(t0 + seconds(4.0) + RECOVERY_TIMEOUT)
        );
        assert!(
            !viewers.restart("unknown", t0),
            "only active viewers restart"
        );
    }

    /// The server refuses an auto-approval while the room is full. The viewer
    /// stays pending, and the next listing (a slot freed) approves it again.
    /// Before, the refusal was only logged and the viewer waited forever.
    #[test]
    fn a_refused_approval_is_retried_when_the_viewer_is_listed_again() {
        let mut viewers = Viewers::default();
        let first = viewers.on_pending(PEER, true);
        assert!(first.announce);
        let request_id = first.approve.expect("auto-approved");
        assert_eq!(
            viewers.on_pending(PEER, true),
            Noted {
                announce: false,
                approve: None
            },
            "a listing while the approval is in flight repeats nothing"
        );

        assert_eq!(viewers.on_refused("unrelated"), None);
        assert_eq!(viewers.on_refused(&request_id).as_deref(), Some(PEER));
        let retried = viewers.on_pending(PEER, true);
        assert!(retried.announce, "the request surfaces again");
        assert!(retried.approve.is_some_and(|retry| retry != request_id));
    }

    #[test]
    fn manual_approval_waits_for_the_host_and_a_refusal_resurfaces_the_request() {
        let mut viewers = Viewers::default();
        let noted = viewers.on_pending(PEER, false);
        assert!(noted.announce);
        assert_eq!(noted.approve, None);
        let request_id = viewers.approve(PEER).expect("approval sent");
        assert_eq!(viewers.on_refused(&request_id).as_deref(), Some(PEER));
        assert_eq!(
            viewers.on_pending(PEER, false),
            Noted {
                announce: true,
                approve: None
            }
        );

        assert!(viewers.admit(PEER));
        assert_eq!(viewers.approve(PEER), None, "an active viewer needs none");
        assert!(!viewers.admit(PEER), "admitted once");
    }

    #[test]
    fn snapshots_forget_unlisted_requests_and_list_departed_connections() {
        let mut viewers = Viewers::default();
        viewers.on_pending("stays", false);
        viewers.on_pending("gone", false);
        viewers.admit("active");
        viewers.admit("leaving");
        assert_eq!(
            viewers.forget_unlisted(|peer_id| peer_id == "stays"),
            ["gone"],
            "an expired request is forgotten, and reported so"
        );
        assert!(viewers.0.contains_key("stays"));
        assert!(!viewers.0.contains_key("gone"));
        assert!(
            viewers.is_active("leaving"),
            "connections leave via departed"
        );

        let approved = HashSet::from(["active"]);
        assert_eq!(viewers.departed(&approved), ["leaving"]);
        viewers.reject("stays");
        assert!(!viewers.0.contains_key("stays"));
        viewers.reject("active");
        assert!(
            viewers.is_active("active"),
            "the server decides for active viewers"
        );
    }

    #[tokio::test]
    async fn only_a_per_stream_mix_is_watched() {
        let excluded = Some(crate::audio_apps::AudioFilter::Except(vec![
            "discord".to_owned(),
        ]));
        let watched = AudioPlan::new(AudioCapture::Streams { targets: vec![] }, excluded.clone());
        assert!(matches!(watched, AudioPlan::Watched { .. }));
        assert!(matches!(
            watched.capture(),
            AudioCapture::Streams { targets } if targets.is_empty()
        ));
        assert!(matches!(
            AudioPlan::new(AudioCapture::Disabled, excluded.clone()),
            AudioPlan::Fixed(AudioCapture::Disabled)
        ));
        assert!(matches!(
            AudioPlan::new(AudioCapture::SystemMix, excluded),
            AudioPlan::Fixed(AudioCapture::SystemMix)
        ));
        assert!(matches!(
            AudioPlan::new(
                AudioCapture::Streams {
                    targets: vec!["42".into()]
                },
                None
            ),
            AudioPlan::Fixed(AudioCapture::Streams { .. })
        ));
    }

    #[tokio::test]
    async fn what_apps_play_is_reported_only_after_a_look_at_them() {
        let quiet = || OutgoingAudio::Applications {
            sources: vec![],
            missing: 0,
            dbfs: -96,
        };
        let everyone = Some(crate::audio_apps::AudioFilter::Except(vec![]));
        let mut plan = AudioPlan::new(AudioCapture::Streams { targets: vec![] }, everyone);
        assert_eq!(plan.reading(quiet()), None, "nobody has looked yet");
        let AudioPlan::Watched { look, .. } = &mut plan else {
            panic!("a filter is watched")
        };
        *look = Some(Ok(()));
        assert_eq!(plan.reading(quiet()), Some(quiet()));
        let AudioPlan::Watched { look, .. } = &mut plan else {
            panic!("a filter is watched")
        };
        *look = Some(Err("no sound device".to_owned()));
        let none = OutgoingAudio::Unavailable("no sound device".to_owned());
        assert_eq!(plan.reading(quiet()), Some(none));
        // Everything that plays needs no look.
        let everything = OutgoingAudio::System { dbfs: -20 };
        let plan = AudioPlan::new(AudioCapture::SystemMix, None);
        assert_eq!(plan.reading(everything.clone()), Some(everything));
    }
}
