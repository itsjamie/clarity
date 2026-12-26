//! The hosted room's lifecycle as one machine: [`HostPhase`], the [`Share`]
//! inside an open room, and [`PresenterView::on`], the only place either
//! changes. `crate::presenter` feeds it session and picker events and performs
//! the [`HostEffect`] each returns; the Room screen only reads it.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use clarity_client::OutgoingAudio;
use clarity_protocol::SharingState;

use crate::share_check::Gap;
use crate::state::{BitrateHistory, ChatMessage, JoinRequest, RoomCountdown, ViewerCard};
use crate::ui::Motion;

/// Where the hosted room stands.
///
/// ```text
/// Creating --opened-->        Open { share: Idle, closing: false }   Starting if it starts with a source
/// Creating --ended-->         Ended { opened: false }   the room was never created
/// Open     --close-->         Open { closing: true }    CloseRoom sent; share, pick and admission stop
/// Open     --ended-->         Ended { opened: true }
/// ```
///
/// `Ended` is terminal and ignores every event, so a late picker result or
/// share failure cannot overwrite the end reason. Leaving (or dismissing an
/// ended room) drops the whole session rather than passing through here. An
/// open room that is left can be run again, see `left_room`. It is `Creating`
/// until the server lets this app back in.
pub enum HostPhase {
    Creating {
        /// The server is out of reach, and asked again.
        offline: bool,
    },
    Open(OpenRoom),
    Ended {
        end: HostEnd,
        opened: bool,
    },
}

/// An open room: its link, what it shares, and who is waiting at the door.
pub struct OpenRoom {
    pub room_id: String,
    pub viewer_url: String,
    /// The room's presenter secret, proving hosting announcements to the
    /// presence channel. Never rendered.
    pub presenter_secret: secrecy::SecretString,
    pub share: Share,
    /// "Close room" was pressed; the session ends once the server confirms
    /// (or the wait times out).
    pub closing: bool,
    /// The signaling connection dropped then and is being re-established.
    pub reconnecting: Option<Instant>,
    /// Viewers waiting for approval, oldest first.
    pub requests: Vec<JoinRequest>,
    /// The last picker ticket issued, so each pick gets a fresh one.
    last_ticket: u64,
}

/// What the open room shares, as far as this app knows.
///
/// ```text
/// Idle | Live | Paused --share-->                    Picking { prior, ticket: new }   the picker opens
/// Picking { t }      --picked t-->                   Starting { prior }               StartShare sent
/// Picking { t }      --pick failed t | cancel-->     prior                            (failure → problem)
/// Picking            --picked other ticket-->        unchanged                        the source is dropped
/// Picking { prior }  --sharing s-->                  Picking { prior: s }             the picker stays open
/// Picking { prior }  --stop-->                       prior                            StopShare sent unless prior is Idle
/// Picking { Live }   --pause-->                      Live                             PauseShare sent
/// Picking { Paused } --resume-->                     Paused                           ResumeShare sent
/// Starting { prior } --share failed-->               prior                            (problem)
/// Starting | Idle | Live | Paused --sharing s-->     s
/// Live | Starting --pause--> PauseShare · Paused --resume--> ResumeShare
/// Live | Paused | Starting --stop--> StopShare       (the session's sharing update moves the state)
/// ```
///
/// Losing the current capture sends Sharing(Idle) followed by CaptureLost.
/// Its problem offers a replacement. A pick already in flight keeps its ticket.
/// Idle drops the preview, so the next share never starts under an old picture.
/// Another source ends a pause: what somebody picks then is shown right away,
/// and the old one never is again.
/// Invariant: a picker result starts sharing only while the share is still
/// `Picking` with that result's ticket. Stop, Pause, Resume, Close and the room
/// ending all leave `Picking`, so a pick that lands after any of them is dropped.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Share {
    Idle,
    /// A picker is open, or its chosen source is opening. `prior` is what the
    /// room keeps showing meanwhile.
    Picking {
        prior: SharingState,
        ticket: u64,
    },
    /// The source was handed to the session; its sharing update is due.
    Starting {
        prior: SharingState,
    },
    Live,
    Paused,
}

impl Share {
    fn from_sharing(sharing: SharingState) -> Self {
        match sharing {
            SharingState::Idle => Share::Idle,
            SharingState::Live => Share::Live,
            SharingState::Paused => Share::Paused,
        }
    }

    /// What viewers see right now: a pick in progress keeps the prior state.
    pub fn sharing(self) -> SharingState {
        match self {
            Share::Idle => SharingState::Idle,
            Share::Live => SharingState::Live,
            Share::Paused => SharingState::Paused,
            Share::Picking { prior, .. } | Share::Starting { prior } => prior,
        }
    }

    /// A pick is in progress (the picker is open, or its source is starting).
    pub fn busy(self) -> bool {
        matches!(self, Share::Picking { .. } | Share::Starting { .. })
    }
}

/// Whether sound goes along with what the room shares. Which sound that is was chosen when the room
/// opened, see `AudioScope`.
///
/// ```text
/// On  --switch-->          Off                            nobody hears anything from now on
/// Off --switch-->          On { heard: None }             at once, also in the middle of a share
/// On  --measured m-->      On { heard: Some(m) }
/// On  --sharing update-->  On { heard: None }             that was measured before it
/// On  --another source-->  On { told: false }
/// On  --dismiss-->         On { told: true }              somebody read that this source has none
/// Off --any of these-->    Off                            a measurement that comes late is old
/// ```
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RoomSound {
    Off,
    On {
        /// The last measurement of this share.
        heard: Option<OutgoingAudio>,
        told: bool,
    },
}

impl Default for RoomSound {
    fn default() -> Self {
        Self::On {
            heard: None,
            told: false,
        }
    }
}

impl RoomSound {
    /// Returns whether sound goes along now.
    pub fn switch(&mut self) -> bool {
        *self = match self {
            Self::Off => Self::default(),
            Self::On { .. } => Self::Off,
        };
        *self != Self::Off
    }

    pub fn measured(&mut self, reading: OutgoingAudio) {
        if let Self::On { heard, .. } = self {
            *heard = Some(reading);
        }
    }

    fn shared(&mut self, another: bool) {
        if let Self::On { heard, told } = self {
            *heard = None;
            *told &= !another;
        }
    }

    pub fn dismiss(&mut self) {
        if let Self::On { told, .. } = self {
            *told = true;
        }
    }

    pub fn heard(&self) -> Option<&OutgoingAudio> {
        match self {
            Self::On { heard, .. } => heard.as_ref(),
            Self::Off => None,
        }
    }

    /// Whether the others hear what plays, which can be nothing just now. None while nobody has
    /// measured it.
    pub fn goes_along(&self) -> Option<bool> {
        let heard = match self {
            Self::Off => return Some(false),
            Self::On { heard, .. } => heard.as_ref()?,
        };
        Some(match heard {
            OutgoingAudio::Off | OutgoingAudio::Unavailable(_) => false,
            OutgoingAudio::System { .. } | OutgoingAudio::TestTone { .. } => true,
            OutgoingAudio::Applications {
                sources, missing, ..
            } => !sources.is_empty() || *missing == 0,
        })
    }

    /// The source gives none although it was wanted, and nobody has read that yet.
    pub fn missing(&self) -> bool {
        let none = matches!(self.heard(), Some(OutgoingAudio::Unavailable(_)));
        none && matches!(self, Self::On { told: false, .. })
    }
}

/// How a hosted room ended.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum HostEnd {
    /// Closed by "Close room", or by the server on the presenter's behalf.
    Closed,
    /// "Close room" was sent but the server never confirmed it.
    CloseUnconfirmed,
    Expired,
    /// The server no longer has the room, such as after a restart.
    Lost,
    /// A creation request failed. Retry opens a new room review without capture.
    CreateFailed(String),
    /// Invalid configuration or session failure.
    Failed(String),
}

impl HostEnd {
    /// The ended stage's headline.
    pub fn headline(&self, opened: bool) -> &'static str {
        match (self, opened) {
            // It may have closed while this app was away.
            (HostEnd::Closed, _) => "This room has ended",
            (_, false) => "Couldn't open the room",
            (HostEnd::CloseUnconfirmed, true) => "The room may still be open",
            (HostEnd::Expired, true) => "This room's time is up",
            (HostEnd::Lost, true) => "The server lost this room",
            (HostEnd::CreateFailed(_) | HostEnd::Failed(_), true) => "The room stopped working",
        }
    }

    /// The headline in a few words, for the sidebar.
    fn phrase(&self, opened: bool) -> &'static str {
        match (self, opened) {
            (HostEnd::Closed, _) | (HostEnd::Expired, true) => "Room ended",
            (_, false) => "Couldn't open",
            (HostEnd::CloseUnconfirmed, true) => "May still be open",
            (HostEnd::Lost | HostEnd::CreateFailed(_) | HostEnd::Failed(_), true) => {
                "Stopped working"
            }
        }
    }

    pub fn can_retry(&self, opened: bool) -> bool {
        !opened && matches!(self, Self::CreateFailed(_))
    }

    /// Detail under the headline.
    pub fn detail(&self) -> &str {
        match self {
            HostEnd::Closed | HostEnd::Expired => {
                "Everyone was disconnected and the link no longer works."
            }
            HostEnd::CloseUnconfirmed => {
                "Your screen is no longer shared. The server didn't answer, so the room may stay open until its time runs out."
            }
            HostEnd::Lost => "Create a new one and send its link.",
            HostEnd::Failed(message) | HostEnd::CreateFailed(message) => message,
        }
    }
}

/// Why a share failed or stopped by itself.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Problem {
    /// What happened, in a few words without a period. The stage adds what to
    /// do next.
    pub text: String,
    /// What to do about it, if anything helps.
    pub help: Option<&'static str>,
    /// What the computer reported, for the Stats tab only.
    pub reason: Option<String>,
}

impl Problem {
    pub fn plain(text: &str) -> Self {
        Self {
            text: capitalized(text.trim_end_matches('.')),
            help: None,
            reason: None,
        }
    }

    /// Nothing can be shared on this computer.
    pub fn gap(gap: &Gap) -> Self {
        let [why, help] = gap.words();
        Self {
            help: Some(help),
            ..Self::plain(why)
        }
    }

    /// The computer refused, for a reason that only helps whoever repairs it.
    pub fn refused(reason: String) -> Self {
        Self {
            text: "Your screen couldn't be shared".to_owned(),
            help: None,
            reason: Some(reason),
        }
    }
}

/// A sentence that comes without a capital, as errors do. Not for names.
pub fn capitalized(sentence: &str) -> String {
    let mut letters = sentence.chars();
    match letters.next() {
        Some(first) => first.to_uppercase().chain(letters).collect(),
        None => String::new(),
    }
}

/// Why a picker brought no source.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PickFailure {
    /// Dismissed in the system's own picker. Nothing went wrong.
    #[cfg_attr(windows, allow(dead_code))]
    Cancelled,
    Failed(Problem),
}

/// What the stage of a hosted room shows. One thing at a time, and the first
/// that applies from the top, so that no two parts of the screen can disagree.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HostStage<'a> {
    Ended {
        end: &'a HostEnd,
        opened: bool,
    },
    Opening,
    /// Outranks a share that the server has not stopped yet.
    Closing,
    /// Viewers see the screen. A new source may be picked meanwhile.
    Live {
        /// Whether the preview has arrived.
        picture: bool,
    },
    Paused,
    /// The first pick: nobody sees anything yet.
    Choosing,
    Starting,
    Idle,
}

impl HostStage<'_> {
    /// The state in a few words, for the sidebar.
    pub fn phrase(self) -> &'static str {
        match self {
            Self::Ended { end, opened } => end.phrase(opened),
            Self::Opening => "Opening…",
            Self::Closing => "Closing…",
            Self::Live { .. } => "Sharing",
            Self::Paused => "Paused",
            Self::Choosing => "Choosing what to share…",
            Self::Starting => "Starting…",
            Self::Idle => "Not sharing",
        }
    }
}

/// What reaches the machine: session reports and the user's share controls.
pub enum HostEvent {
    Opened {
        room_id: String,
        viewer_url: String,
        presenter_secret: secrecy::SecretString,
        /// It opens for a source that is on its way. A sharing update or a failure follows.
        starts: bool,
    },
    Sharing(SharingState),
    ShareFailed(Problem),
    CaptureLost(&'static str),
    /// The server is out of reach since then, or back.
    Reconnecting(Option<Instant>),
    JoinRequested(JoinRequest),
    /// A join request was answered, withdrawn, or became a viewer.
    RequestGone(String),
    Ended(HostEnd),
    /// "Share my screen" or "Change source".
    Share,
    /// The app's own picker (Windows) was dismissed without a choice. A
    /// system picker can't be dismissed from here; "Cancel" sends `Stop`.
    #[cfg_attr(not(windows), allow(dead_code))]
    CancelPick,
    /// A picker finished: `Ok` holds a source ready to share.
    Picked {
        ticket: u64,
        result: Result<(), PickFailure>,
    },
    Stop,
    Pause,
    Resume,
    Close,
}

/// What the shell must do after a transition.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HostEffect {
    None,
    /// Open the capture picker; its result comes back as `Picked` with this
    /// ticket.
    Pick(u64),
    /// Hand the picked source to the session.
    StartShare,
    /// The pick is stale: release its source without sharing it.
    Discard,
    StopShare,
    PauseShare,
    ResumeShare,
    CloseRoom,
}

/// State of the local presenter session, when this app hosts the room.
/// Written only through [`on`](Self::on) (plus the per-viewer cards and chat,
/// which carry no lifecycle), read by the Room screen.
pub struct PresenterView {
    pub pointer: Pointer,
    pub receipt: Receipt,
    pub phase: HostPhase,
    /// Why the last share failed or stopped by itself, until the next share or
    /// until it is dismissed. Kept apart from the phase: an error never changes
    /// where the room is.
    pub problem: Option<Problem>,
    pub countdown: Option<RoomCountdown>,
    /// How long the server keeps the room open without this app. It says so when it lets it in.
    pub grace: Option<Duration>,
    /// A local preview of the captured screen. It goes with the share.
    pub picture: Motion,
    pub sound: RoomSound,
    pub viewers: HashMap<String, ViewerCard>,
    pub messages: Vec<ChatMessage>,
    pub chat_draft: String,
    /// Total outgoing bitrate over the last minute, for the sparkline.
    pub bitrate_history: BitrateHistory,
    /// The configured encoder ceiling in kbps; a viewer whose `target_kbps`
    /// sits below it has been downshifted by the rate controller.
    pub target_ceiling_kbps: u32,
}

impl PresenterView {
    /// A room being created.
    pub fn creating(target_ceiling_kbps: u32) -> Self {
        Self {
            pointer: Pointer::Enabled,
            receipt: Receipt::Waiting,
            phase: HostPhase::Creating { offline: false },
            problem: None,
            countdown: None,
            grace: None,
            picture: Motion::default(),
            sound: RoomSound::default(),
            viewers: HashMap::new(),
            messages: Vec::new(),
            chat_draft: String::new(),
            bitrate_history: BitrateHistory::default(),
            target_ceiling_kbps,
        }
    }

    /// The single transition function. Returns what the shell must do.
    pub fn on(&mut self, event: HostEvent) -> HostEffect {
        let open = match &mut self.phase {
            HostPhase::Ended { .. } => {
                // Terminal. A stale pick still owns a source to release.
                return match event {
                    HostEvent::Picked { result: Ok(()), .. } => HostEffect::Discard,
                    _ => HostEffect::None,
                };
            }
            HostPhase::Creating { offline } => {
                match event {
                    HostEvent::Opened {
                        room_id,
                        viewer_url,
                        presenter_secret,
                        starts,
                    } => {
                        let prior = SharingState::Idle;
                        self.phase = HostPhase::Open(OpenRoom {
                            room_id,
                            viewer_url,
                            presenter_secret,
                            share: match starts {
                                true => Share::Starting { prior },
                                false => Share::Idle,
                            },
                            closing: false,
                            reconnecting: None,
                            requests: Vec::new(),
                            last_ticket: 0,
                        });
                    }
                    HostEvent::Reconnecting(lost) => *offline = lost.is_some(),
                    HostEvent::Ended(end) => self.end(end, false),
                    HostEvent::Picked { result: Ok(()), .. } => return HostEffect::Discard,
                    _ => {}
                }
                return HostEffect::None;
            }
            HostPhase::Open(open) => open,
        };

        match event {
            HostEvent::Opened { .. } => HostEffect::None,
            HostEvent::Sharing(sharing) => {
                let another = matches!(open.share, Share::Starting { .. })
                    || open.share.sharing() == SharingState::Idle;
                self.sound.shared(another);
                if sharing == SharingState::Idle {
                    self.picture = Motion::default();
                }
                open.share = match open.share {
                    Share::Picking { ticket, .. } => Share::Picking {
                        prior: sharing,
                        ticket,
                    },
                    _ => Share::from_sharing(sharing),
                };
                if sharing == SharingState::Live && !open.share.busy() {
                    self.problem = None;
                }
                HostEffect::None
            }
            HostEvent::CaptureLost(message) => {
                self.problem = Some(Problem::plain(message));
                HostEffect::None
            }
            HostEvent::ShareFailed(problem) => {
                if let Share::Starting { prior } = open.share {
                    open.share = Share::from_sharing(prior);
                }
                self.problem = Some(problem);
                HostEffect::None
            }
            HostEvent::Reconnecting(lost) => {
                // The first loss counts, however long the way back takes.
                open.reconnecting = lost.map(|now| open.reconnecting.unwrap_or(now));
                HostEffect::None
            }
            HostEvent::JoinRequested(request) => {
                if !open.requests.iter().any(|r| r.peer_id == request.peer_id) {
                    open.requests.push(request);
                }
                HostEffect::None
            }
            HostEvent::RequestGone(peer_id) => {
                open.requests.retain(|r| r.peer_id != peer_id);
                HostEffect::None
            }
            HostEvent::Ended(end) => {
                self.end(end, true);
                HostEffect::None
            }
            HostEvent::Share => {
                if open.closing {
                    return HostEffect::None;
                }
                match open.share {
                    Share::Idle | Share::Live | Share::Paused => {
                        open.last_ticket += 1;
                        let ticket = open.last_ticket;
                        open.share = Share::Picking {
                            prior: open.share.sharing(),
                            ticket,
                        };
                        self.problem = None;
                        HostEffect::Pick(ticket)
                    }
                    // Already picking, such as after a double click.
                    Share::Picking { .. } | Share::Starting { .. } => HostEffect::None,
                }
            }
            HostEvent::CancelPick => {
                if let Share::Picking { prior, .. } = open.share {
                    open.share = Share::from_sharing(prior);
                }
                HostEffect::None
            }
            HostEvent::Picked { ticket, result } => match (open.share, result) {
                (
                    Share::Picking {
                        prior,
                        ticket: current,
                    },
                    Ok(()),
                ) if current == ticket => {
                    open.share = Share::Starting { prior };
                    HostEffect::StartShare
                }
                (
                    Share::Picking {
                        prior,
                        ticket: current,
                    },
                    Err(failure),
                ) if current == ticket => {
                    open.share = Share::from_sharing(prior);
                    if let PickFailure::Failed(problem) = failure {
                        self.problem = Some(problem);
                    }
                    HostEffect::None
                }
                (_, Ok(())) => HostEffect::Discard,
                (_, Err(_)) => HostEffect::None,
            },
            HostEvent::Stop => {
                if open.closing {
                    return HostEffect::None;
                }
                match open.share {
                    Share::Idle => HostEffect::None,
                    Share::Picking { prior, .. } => {
                        open.share = Share::from_sharing(prior);
                        if prior == SharingState::Idle {
                            HostEffect::None
                        } else {
                            HostEffect::StopShare
                        }
                    }
                    Share::Starting { .. } | Share::Live | Share::Paused => HostEffect::StopShare,
                }
            }
            HostEvent::Pause => {
                if open.closing {
                    return HostEffect::None;
                }
                match open.share {
                    // A starting share goes live first; the pause follows it.
                    Share::Live | Share::Starting { .. } => HostEffect::PauseShare,
                    Share::Picking {
                        prior: SharingState::Live,
                        ..
                    } => {
                        open.share = Share::Live;
                        HostEffect::PauseShare
                    }
                    _ => HostEffect::None,
                }
            }
            HostEvent::Resume => {
                if open.closing {
                    return HostEffect::None;
                }
                match open.share {
                    Share::Paused => HostEffect::ResumeShare,
                    Share::Picking {
                        prior: SharingState::Paused,
                        ..
                    } => {
                        open.share = Share::Paused;
                        HostEffect::ResumeShare
                    }
                    _ => HostEffect::None,
                }
            }
            HostEvent::Close => {
                if open.closing {
                    return HostEffect::None;
                }
                open.closing = true;
                if let Share::Picking { prior, .. } = open.share {
                    open.share = Share::from_sharing(prior);
                }
                open.requests.clear();
                HostEffect::CloseRoom
            }
        }
    }

    /// Enters the terminal phase, dropping everything only an open room has. What was written and
    /// measured stays, so `viewers` tells how the picture reached them until then.
    fn end(&mut self, end: HostEnd, opened: bool) {
        self.phase = HostPhase::Ended { end, opened };
        self.countdown = None;
    }

    /// The open room, unless it is creating or has ended.
    pub fn open(&self) -> Option<&OpenRoom> {
        match &self.phase {
            HostPhase::Open(open) => Some(open),
            _ => None,
        }
    }

    /// The room is still running (creating or open), so a new session must
    /// not replace it.
    pub fn running(&self) -> bool {
        !matches!(self.phase, HostPhase::Ended { .. })
    }

    /// The ticket of the pick in progress, while its picker is open.
    pub fn picking_ticket(&self) -> Option<u64> {
        match self.open()?.share {
            Share::Picking { ticket, .. } => Some(ticket),
            _ => None,
        }
    }

    /// What the stage shows now.
    pub fn stage(&self) -> HostStage<'_> {
        let open = match &self.phase {
            HostPhase::Ended { end, opened } => {
                let opened = *opened;
                return HostStage::Ended { end, opened };
            }
            HostPhase::Creating { .. } => return HostStage::Opening,
            HostPhase::Open(open) => open,
        };
        match (open.share, open.share.sharing()) {
            _ if open.closing => HostStage::Closing,
            (_, SharingState::Live) => HostStage::Live {
                picture: self.picture.texture().is_some(),
            },
            (_, SharingState::Paused) => HostStage::Paused,
            (Share::Picking { .. }, SharingState::Idle) => HostStage::Choosing,
            (Share::Starting { .. }, SharingState::Idle) => HostStage::Starting,
            (_, SharingState::Idle) => HostStage::Idle,
        }
    }

    /// Whether a frame that arrives now belongs to what is shared. The capture
    /// still delivers a few after sharing stopped.
    pub fn takes_frames(&self) -> bool {
        self.sharing()
            .is_some_and(|sharing| sharing != SharingState::Idle)
    }

    pub fn pixels(&self) -> Option<(u32, u32)> {
        pixels(&self.picture)
    }

    /// What viewers see; `None` unless the room is open.
    pub fn sharing(&self) -> Option<SharingState> {
        self.open().map(|open| open.share.sharing())
    }

    /// Whether everyone here can see the screen now. LIVE says it in the room, green in the
    /// sidebar.
    pub fn live(&self) -> bool {
        self.stage() == (HostStage::Live { picture: true }) && !self.offline()
    }

    /// The server is out of reach. What is shared goes on without it.
    pub fn offline(&self) -> bool {
        match &self.phase {
            HostPhase::Creating { offline } => *offline,
            HostPhase::Open(open) => open.reconnecting.is_some(),
            HostPhase::Ended { .. } => false,
        }
    }

    /// When the server closes the room if this app leaves it now. It waits from the moment that it
    /// lost this app, and never past the end of the room itself. None when leaving would be the end
    /// of the room.
    pub fn stays_until(&self, now: Instant) -> Option<Instant> {
        let open = self.open().filter(|open| !open.closing)?;
        let waits = open.reconnecting.unwrap_or(now) + self.grace?;
        let end = self.countdown.map_or(waits, |left| left.end());
        Some(waits.min(end)).filter(|closes| *closes > now)
    }

    /// Chat reaches the room only while it is open and not closing.
    pub fn can_chat(&self) -> bool {
        self.open().is_some_and(|open| !open.closing)
    }

    /// Everyone who was let in and has not left, besides the presenter. The
    /// picture may still be on its way to them.
    pub fn connected_viewers(&self) -> usize {
        self.open().map_or(0, |_| self.viewers.len())
    }

    /// Nobody else can come in until somebody leaves.
    pub fn full(&self) -> bool {
        self.connected_viewers() >= usize::from(crate::presenter::MOST_VIEWERS)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn open_view() -> PresenterView {
        let mut view = PresenterView::creating(12_000);
        view.on(HostEvent::Opened {
            room_id: "ROOM1234".to_owned(),
            viewer_url: "https://clarity.example/r/ROOM1234#k".to_owned(),
            presenter_secret: secrecy::SecretString::from("secret".to_owned()),
            starts: false,
        });
        view
    }

    fn share(view: &PresenterView) -> Share {
        view.open().expect("room is open").share
    }

    /// Opens the picker and returns its ticket.
    fn pick(view: &mut PresenterView) -> u64 {
        match view.on(HostEvent::Share) {
            HostEffect::Pick(ticket) => ticket,
            other => panic!("expected a pick, got {other:?}"),
        }
    }

    fn request(peer_id: &str) -> JoinRequest {
        JoinRequest {
            peer_id: peer_id.to_owned(),
            name: None,
            friend_code: None,
        }
    }

    #[test]
    fn losing_a_source_offers_a_replacement_in_the_same_room() {
        let mut view = open_view();
        view.on(HostEvent::Sharing(SharingState::Live));
        view.on(HostEvent::Sharing(SharingState::Idle));
        view.on(HostEvent::CaptureLost("The shared window closed."));
        assert_eq!(share(&view), Share::Idle);
        assert_eq!(view.stage(), HostStage::Idle);
        let problem = view.problem.as_ref().expect("a problem");
        assert_eq!(problem.text, "The shared window closed");
        let ticket = pick(&mut view);
        assert_eq!(
            view.on(HostEvent::Picked {
                ticket,
                result: Ok(())
            }),
            HostEffect::StartShare
        );
        view.on(HostEvent::Sharing(SharingState::Live));
        assert_eq!(share(&view), Share::Live);
        assert!(view.problem.is_none());
    }

    #[test]
    fn a_created_room_opens_idle() {
        let view = open_view();
        assert_eq!(share(&view), Share::Idle);
        assert_eq!(view.stage().phrase(), "Not sharing");
        assert!(view.running());
        assert!(view.can_chat());
    }

    /// Quick Share opens a room for what it shares, and connects before anybody can see that.
    #[test]
    fn a_room_that_opens_for_a_source_starts_to_share_it_at_once() {
        let opens = || {
            let mut view = PresenterView::creating(12_000);
            view.on(HostEvent::Opened {
                room_id: "ROOM1234".to_owned(),
                viewer_url: "https://clarity.example/r/ROOM1234#k".to_owned(),
                presenter_secret: secrecy::SecretString::from("secret".to_owned()),
                starts: true,
            });
            assert_eq!(view.stage(), HostStage::Starting);
            assert_eq!(view.on(HostEvent::Share), HostEffect::None, "it does so");
            view
        };
        let mut view = opens();
        view.on(HostEvent::Sharing(SharingState::Live));
        assert_eq!(share(&view), Share::Live);
        let mut view = opens();
        view.on(HostEvent::ShareFailed(Problem::plain(
            "The display is gone",
        )));
        assert_eq!(share(&view), Share::Idle);
        let mut view = opens();
        assert_eq!(view.on(HostEvent::Stop), HostEffect::StopShare);
        view.on(HostEvent::Sharing(SharingState::Idle));
        assert_eq!(share(&view), Share::Idle);
    }

    #[test]
    fn a_room_that_fails_to_open_ends_unopened() {
        let mut view = PresenterView::creating(12_000);
        view.on(HostEvent::Ended(HostEnd::Failed("no server".to_owned())));
        assert!(matches!(view.phase, HostPhase::Ended { opened: false, .. }));
        assert!(!view.running());
        assert!(!view.can_chat());
    }

    #[test]
    fn a_room_is_not_open_before_the_server_lets_this_app_back_in() {
        let mut view = PresenterView::creating(12_000);
        view.on(HostEvent::Reconnecting(Some(Instant::now())));
        assert_eq!((view.stage(), view.offline()), (HostStage::Opening, true));
        view.on(HostEvent::Reconnecting(None));
        assert_eq!((view.stage(), view.offline()), (HostStage::Opening, false));
        view.on(HostEvent::Ended(HostEnd::Closed));
        assert_eq!(HostEnd::Closed.headline(false), "This room has ended");
        assert_eq!(view.stage().phrase(), "Room ended");
    }

    #[test]
    fn share_picks_then_starts_then_goes_live() {
        let mut view = open_view();
        let ticket = pick(&mut view);
        assert_eq!(
            share(&view),
            Share::Picking {
                prior: SharingState::Idle,
                ticket
            }
        );
        assert_eq!(
            view.on(HostEvent::Picked {
                ticket,
                result: Ok(())
            }),
            HostEffect::StartShare
        );
        assert_eq!(
            share(&view),
            Share::Starting {
                prior: SharingState::Idle
            }
        );
        view.on(HostEvent::Sharing(SharingState::Live));
        assert_eq!(share(&view), Share::Live);
        assert_eq!(view.stage().phrase(), "Sharing");
    }

    #[test]
    fn a_double_click_on_share_opens_one_picker() {
        let mut view = open_view();
        pick(&mut view);
        assert_eq!(view.on(HostEvent::Share), HostEffect::None);
    }

    #[test]
    fn a_pick_after_stop_never_starts_sharing() {
        let mut view = open_view();
        let ticket = pick(&mut view);
        view.on(HostEvent::Picked {
            ticket,
            result: Ok(()),
        });
        view.on(HostEvent::Sharing(SharingState::Live));
        // Change source, then Stop while the picker is still open.
        let ticket = pick(&mut view);
        assert_eq!(view.on(HostEvent::Stop), HostEffect::StopShare);
        assert_eq!(
            view.on(HostEvent::Picked {
                ticket,
                result: Ok(())
            }),
            HostEffect::Discard
        );
        view.on(HostEvent::Sharing(SharingState::Idle));
        assert_eq!(share(&view), Share::Idle);
    }

    #[test]
    fn cancelling_a_first_pick_sends_nothing_and_drops_the_late_pick() {
        let mut view = open_view();
        let ticket = pick(&mut view);
        assert_eq!(view.on(HostEvent::Stop), HostEffect::None);
        assert_eq!(share(&view), Share::Idle);
        assert_eq!(
            view.on(HostEvent::Picked {
                ticket,
                result: Ok(())
            }),
            HostEffect::Discard
        );
        assert_eq!(share(&view), Share::Idle);
    }

    #[test]
    fn a_pick_after_pause_never_starts_sharing() {
        let mut view = open_view();
        let first = pick(&mut view);
        view.on(HostEvent::Picked {
            ticket: first,
            result: Ok(()),
        });
        view.on(HostEvent::Sharing(SharingState::Live));
        let ticket = pick(&mut view);
        assert_eq!(view.on(HostEvent::Pause), HostEffect::PauseShare);
        assert_eq!(
            view.on(HostEvent::Picked {
                ticket,
                result: Ok(())
            }),
            HostEffect::Discard
        );
        view.on(HostEvent::Sharing(SharingState::Paused));
        assert_eq!(share(&view), Share::Paused);
    }

    #[test]
    fn a_dismissed_picker_returns_to_the_prior_share() {
        let mut view = open_view();
        let first = pick(&mut view);
        view.on(HostEvent::Picked {
            ticket: first,
            result: Ok(()),
        });
        view.on(HostEvent::Sharing(SharingState::Live));
        pick(&mut view);
        view.on(HostEvent::CancelPick);
        assert_eq!(share(&view), Share::Live);
    }

    #[test]
    fn a_failed_pick_returns_to_the_prior_share_and_says_why() {
        let mut view = open_view();
        let ticket = pick(&mut view);
        view.on(HostEvent::Picked {
            ticket,
            result: Err(PickFailure::Failed(Problem::plain("that window closed."))),
        });
        assert_eq!(share(&view), Share::Idle);
        assert_eq!(view.problem, Some(Problem::plain("That window closed")));
        // The next share clears it.
        pick(&mut view);
        assert_eq!(view.problem, None);
    }

    #[test]
    fn dismissing_the_system_picker_is_not_a_problem() {
        let mut view = open_view();
        let ticket = pick(&mut view);
        view.on(HostEvent::Picked {
            ticket,
            result: Err(PickFailure::Cancelled),
        });
        assert_eq!(share(&view), Share::Idle);
        assert_eq!(view.problem, None);
    }

    #[test]
    fn the_stage_says_one_thing_at_a_time() {
        assert_eq!(PresenterView::creating(12_000).stage(), HostStage::Opening);
        let mut view = open_view();
        assert_eq!(view.stage(), HostStage::Idle);
        let ticket = pick(&mut view);
        assert_eq!(view.stage(), HostStage::Choosing);
        view.on(HostEvent::Picked {
            ticket,
            result: Ok(()),
        });
        assert_eq!(view.stage(), HostStage::Starting);
        view.on(HostEvent::Sharing(SharingState::Live));
        assert_eq!(view.stage(), HostStage::Live { picture: false });
        // Another source is picked while the first stays live.
        pick(&mut view);
        assert_eq!(view.stage(), HostStage::Live { picture: false });
        view.on(HostEvent::Sharing(SharingState::Paused));
        assert_eq!(view.stage(), HostStage::Paused);
        // The server still reports a share while the room closes.
        view.on(HostEvent::Close);
        view.on(HostEvent::Sharing(SharingState::Live));
        assert_eq!(view.stage(), HostStage::Closing);
        view.on(HostEvent::Ended(HostEnd::Closed));
        let ended = HostStage::Ended {
            end: &HostEnd::Closed,
            opened: true,
        };
        assert_eq!(view.stage(), ended);
        assert_eq!(view.stage().phrase(), "Room ended");
    }

    #[test]
    fn only_a_room_that_is_over_is_called_ended() {
        let broken = || "It broke.".to_owned();
        let ends = [
            (HostEnd::Closed, "Room ended"),
            (HostEnd::Expired, "Room ended"),
            (HostEnd::CloseUnconfirmed, "May still be open"),
            (HostEnd::Lost, "Stopped working"),
            (HostEnd::Failed(broken()), "Stopped working"),
        ];
        let mut said = std::collections::HashSet::new();
        for (end, phrase) in ends {
            assert!(said.insert(end.headline(true)), "{end:?}");
            // One that was left can close before this app is back in it.
            let over = end == HostEnd::Closed;
            let unopened = if over { phrase } else { "Couldn't open" };
            assert_eq!(end.phrase(false), unopened);
            let mut view = open_view();
            view.on(HostEvent::Ended(end));
            assert_eq!(view.stage().phrase(), phrase);
        }
    }

    #[test]
    fn a_source_without_sound_is_told_once() {
        let none = || OutgoingAudio::Unavailable("no device".to_owned());
        let mut view = open_view();
        let start = |view: &mut PresenterView| {
            let ticket = pick(view);
            let result = Ok(());
            view.on(HostEvent::Picked { ticket, result });
            view.on(HostEvent::Sharing(SharingState::Live));
        };
        start(&mut view);
        assert_eq!(view.sound.goes_along(), None, "nobody knows yet");
        assert!(!view.sound.missing());
        view.sound.measured(none());
        assert_eq!(view.sound.goes_along(), Some(false));
        assert!(view.sound.missing());
        view.sound.dismiss();
        // The same source after a pause, and after the connection was lost.
        for state in [SharingState::Paused, SharingState::Live, SharingState::Live] {
            view.on(HostEvent::Sharing(state));
            assert_eq!(view.sound.heard(), None, "that was measured before");
            view.sound.measured(none());
            assert!(!view.sound.missing(), "{state:?}");
        }
        start(&mut view);
        view.sound.measured(none());
        assert!(view.sound.missing(), "another source");
        view.sound.measured(OutgoingAudio::System { dbfs: -20 });
        assert!(!view.sound.missing(), "it has come");
    }

    #[test]
    fn sound_that_was_switched_off_stays_off_whatever_is_shared() {
        let mut view = open_view();
        view.on(HostEvent::Sharing(SharingState::Live));
        view.sound.measured(OutgoingAudio::System { dbfs: -20 });
        assert!(!view.sound.switch());
        // It was on its way when the switch moved.
        view.sound.measured(OutgoingAudio::System { dbfs: -20 });
        view.on(HostEvent::Sharing(SharingState::Idle));
        view.on(HostEvent::Sharing(SharingState::Live));
        view.sound.dismiss();
        assert_eq!(view.sound, RoomSound::Off);
        assert_eq!(view.sound.goes_along(), Some(false));
        assert!(view.sound.heard().is_none() && !view.sound.missing());
        assert!(view.sound.switch());
        assert_eq!(view.sound, RoomSound::default());
    }

    #[test]
    fn a_new_share_never_starts_under_the_last_preview() {
        let mut view = open_view();
        assert!(!view.takes_frames());
        view.on(HostEvent::Sharing(SharingState::Live));
        assert!(view.takes_frames());
        view.picture = crate::viewer::test_picture(2);
        view.on(HostEvent::Sharing(SharingState::Paused));
        assert_eq!(view.pixels(), Some((2, 2)), "the same source goes on");
        view.on(HostEvent::Sharing(SharingState::Idle));
        assert!(!view.takes_frames(), "late frames are dropped");
        view.on(HostEvent::Sharing(SharingState::Live));
        assert_eq!(view.stage(), HostStage::Live { picture: false });
        assert_eq!(view.pixels(), None);
    }

    #[test]
    fn a_failed_start_returns_to_the_prior_share() {
        let mut view = open_view();
        let ticket = pick(&mut view);
        view.on(HostEvent::Picked {
            ticket,
            result: Ok(()),
        });
        view.on(HostEvent::ShareFailed(Problem::refused("busy".to_owned())));
        assert_eq!(share(&view), Share::Idle);
        let problem = view.problem.expect("a problem");
        assert!(!problem.text.contains("busy"), "that is for Stats");
        assert_eq!(problem.reason.as_deref(), Some("busy"));
    }

    #[test]
    fn a_sharing_update_while_picking_keeps_the_picker_open() {
        let mut view = open_view();
        let ticket = pick(&mut view);
        // A signaling resume re-reports the room's state mid-pick.
        view.on(HostEvent::Sharing(SharingState::Idle));
        assert_eq!(
            share(&view),
            Share::Picking {
                prior: SharingState::Idle,
                ticket
            }
        );
        assert_eq!(
            view.on(HostEvent::Picked {
                ticket,
                result: Ok(())
            }),
            HostEffect::StartShare
        );
    }

    #[test]
    fn closing_disables_share_controls_and_keeps_sharing_truthful() {
        let mut view = open_view();
        let ticket = pick(&mut view);
        assert_eq!(view.on(HostEvent::Close), HostEffect::CloseRoom);
        assert_eq!(view.stage().phrase(), "Closing…");
        assert!(!view.can_chat());
        assert_eq!(view.on(HostEvent::Share), HostEffect::None);
        assert_eq!(view.on(HostEvent::Stop), HostEffect::None);
        assert_eq!(view.on(HostEvent::Close), HostEffect::None);
        // The pick was invalidated by the close.
        assert_eq!(
            view.on(HostEvent::Picked {
                ticket,
                result: Ok(())
            }),
            HostEffect::Discard
        );
        // Sharing events still land, but cannot reopen anything or
        // overwrite the closing status.
        view.on(HostEvent::Sharing(SharingState::Live));
        assert_eq!(view.stage().phrase(), "Closing…");
    }

    #[test]
    fn a_late_picker_result_cannot_overwrite_the_end_reason() {
        let mut view = open_view();
        let ticket = pick(&mut view);
        view.on(HostEvent::Ended(HostEnd::Expired));
        assert_eq!(
            view.on(HostEvent::Picked {
                ticket,
                result: Ok(())
            }),
            HostEffect::Discard
        );
        view.on(HostEvent::Picked {
            ticket,
            result: Err(PickFailure::Failed(Problem::plain("too late"))),
        });
        view.on(HostEvent::ShareFailed(Problem::plain("too late")));
        assert!(matches!(
            &view.phase,
            HostPhase::Ended {
                end: HostEnd::Expired,
                opened: true
            }
        ));
        assert_eq!(view.problem, None);
    }

    #[test]
    fn ending_drops_requests_and_reconnecting_and_nobody_is_there_any_more() {
        let mut view = open_view();
        view.on(HostEvent::JoinRequested(request("p1")));
        view.on(HostEvent::Reconnecting(Some(Instant::now())));
        view.viewers.insert("v1".to_owned(), ViewerCard::default());
        view.on(HostEvent::Ended(HostEnd::Closed));
        assert!(view.open().is_none());
        assert_eq!(view.connected_viewers(), 0);
        assert_eq!(view.viewers.len(), 1, "what was measured can still be read");
        assert!(view.countdown.is_none());
        assert!(!view.can_chat());
    }

    #[test]
    fn a_room_stays_open_from_when_the_server_lost_this_app_and_never_past_its_end() {
        let now = Instant::now();
        let after = |seconds| now + Duration::from_secs(seconds);
        let mut view = open_view();
        assert_eq!(
            view.stays_until(now),
            None,
            "the server has not said how long"
        );
        view.grace = Some(Duration::from_secs(60));
        assert_eq!(view.stays_until(now), Some(after(60)));
        assert_eq!(view.stays_until(after(5)), Some(after(65)));
        view.on(HostEvent::Reconnecting(Some(after(10))));
        view.on(HostEvent::Reconnecting(Some(after(40))));
        assert_eq!(
            view.stays_until(after(50)),
            Some(after(70)),
            "the first loss"
        );
        assert_eq!(view.stays_until(after(70)), None);
        view.on(HostEvent::Reconnecting(None));
        assert_eq!(view.stays_until(after(70)), Some(after(130)));
        view.countdown = Some(RoomCountdown {
            seconds: 100,
            at: now,
        });
        assert_eq!(view.stays_until(after(70)), Some(after(100)));
        view.on(HostEvent::Close);
        assert_eq!(view.stays_until(after(70)), None, "it closes");
    }

    #[test]
    fn join_requests_are_deduplicated_and_removed_when_gone() {
        let mut view = open_view();
        view.on(HostEvent::JoinRequested(request("p1")));
        view.on(HostEvent::JoinRequested(request("p1")));
        view.on(HostEvent::JoinRequested(request("p2")));
        assert_eq!(view.open().map(|o| o.requests.len()), Some(2));
        view.on(HostEvent::RequestGone("p1".to_owned()));
        let open = view.open().expect("open");
        assert_eq!(open.requests.len(), 1);
        assert_eq!(open.requests[0].peer_id, "p2");
    }

    #[test]
    fn pause_resume_and_stop_follow_the_session() {
        let mut view = open_view();
        assert_eq!(view.on(HostEvent::Pause), HostEffect::None);
        assert_eq!(view.on(HostEvent::Resume), HostEffect::None);
        assert_eq!(view.on(HostEvent::Stop), HostEffect::None);
        view.on(HostEvent::Sharing(SharingState::Live));
        assert_eq!(view.on(HostEvent::Pause), HostEffect::PauseShare);
        view.on(HostEvent::Sharing(SharingState::Paused));
        assert_eq!(view.on(HostEvent::Resume), HostEffect::ResumeShare);
        assert_eq!(view.on(HostEvent::Stop), HostEffect::StopShare);
    }

    /// Whoever paused to hide something had to show it again before they could
    /// choose something else.
    #[test]
    fn a_paused_share_gets_another_source_without_showing_the_old_one_again() {
        let mut view = open_view();
        view.on(HostEvent::Sharing(SharingState::Paused));
        let ticket = pick(&mut view);
        assert_eq!(view.stage(), HostStage::Paused, "nobody sees anything yet");
        assert_eq!(view.on(HostEvent::Pause), HostEffect::None);
        view.on(HostEvent::CancelPick);
        assert_eq!(share(&view), Share::Paused);
        let late = |ticket| HostEvent::Picked {
            ticket,
            result: Ok(()),
        };
        assert_eq!(view.on(late(ticket)), HostEffect::Discard);

        // Going on with the old one gives up the choice.
        let ticket = pick(&mut view);
        assert_eq!(view.on(HostEvent::Resume), HostEffect::ResumeShare);
        assert_eq!(share(&view), Share::Paused, "until the session says so");
        assert_eq!(view.on(late(ticket)), HostEffect::Discard);

        let ticket = pick(&mut view);
        assert_eq!(view.on(late(ticket)), HostEffect::StartShare);
        assert_eq!(view.stage(), HostStage::Paused);
        view.on(HostEvent::Sharing(SharingState::Live));
        assert_eq!(share(&view), Share::Live);
    }

    #[test]
    fn each_pick_gets_a_fresh_ticket() {
        let mut view = open_view();
        let first = pick(&mut view);
        view.on(HostEvent::CancelPick);
        let second = pick(&mut view);
        assert_ne!(first, second);
        assert_eq!(
            view.on(HostEvent::Picked {
                ticket: first,
                result: Ok(())
            }),
            HostEffect::Discard
        );
        assert_eq!(view.picking_ticket(), Some(second));
    }

    #[test]
    fn close_unconfirmed_reads_truthfully() {
        let end = HostEnd::CloseUnconfirmed;
        assert_eq!(end.headline(true), "The room may still be open");
        assert!(end.detail().contains("may stay open"));
        assert!(end.detail().contains("no longer shared"));
        assert!(!end.can_retry(true));
        assert!(!HostEnd::Failed("bad URL".into()).can_retry(false));
        let failed = HostEnd::CreateFailed("offline".into());
        assert!(failed.can_retry(false));
        assert!(!failed.can_retry(true));
        assert_eq!(
            HostEnd::Failed("x".to_owned()).headline(false),
            "Couldn't open the room"
        );
    }
}

/// A room accepts one decoded-frame receipt, then remains Confirmed until dropped.
/// The receipt is news for a few seconds, and then the header returns to the
/// state of the share.
pub enum Receipt {
    Waiting,
    Confirmed { by: String, at: std::time::Instant },
}
impl Receipt {
    pub const NEWS: std::time::Duration = std::time::Duration::from_secs(6);

    /// Returns whether this was the first one.
    pub fn confirm(&mut self, by: &str, at: std::time::Instant) -> bool {
        let first = matches!(self, Self::Waiting);
        if first {
            *self = Self::Confirmed {
                by: by.to_owned(),
                at,
            };
        }
        first
    }

    /// Peer ID of whoever has just seen the screen. Resolve it against
    /// the live roster before displaying a name after a rename or departure.
    pub fn news(&self, now: std::time::Instant) -> Option<&str> {
        match self {
            Self::Confirmed { by, at } if now.duration_since(*at) < Self::NEWS => Some(by),
            _ => None,
        }
    }
}

/// How large a picture is, once there is one.
pub fn pixels(picture: &Motion) -> Option<(u32, u32)> {
    let [width, height] = picture.texture()?.size();
    Some((width as u32, height as u32))
}

/// Off rejects points. Enabled accepts one marker. Consecutive points from
/// the same name within 300 ms extend a bounded stroke. Gaps and name changes
/// replace it. Expiry is derived from the most recent timestamp.
pub enum Pointer {
    Off,
    Enabled,
    Visible {
        at: std::time::Instant,
        trail: std::collections::VecDeque<(u16, u16)>,
        name: String,
        x: u16,
        y: u16,
    },
}
impl Pointer {
    pub fn clear(&mut self) {
        if matches!(self, Self::Visible { .. }) {
            *self = Self::Enabled;
        }
    }
    pub fn toggle(&mut self) {
        *self = if matches!(self, Self::Off) {
            Self::Enabled
        } else {
            Self::Off
        };
    }
    pub fn point(&mut self, now: std::time::Instant, name: String, x: u16, y: u16) -> bool {
        let trail = match self {
            Self::Off => return false,
            Self::Visible { at, .. } if now.duration_since(*at).as_millis() < 60 => return false,
            Self::Visible {
                at,
                name: old,
                trail,
                x,
                y,
            } if *old == name && now.duration_since(*at).as_millis() < 300 => {
                if trail.len() >= 31 {
                    trail.pop_front();
                }
                trail.push_back((*x, *y));
                std::mem::take(trail)
            }
            _ => Default::default(),
        };
        *self = Self::Visible {
            at: now,
            name,
            x,
            y,
            trail,
        };
        true
    }
}

#[test]
fn disabled_points_are_dropped_and_receipts_are_once_per_room() {
    let mut pointer = Pointer::Enabled;
    let now = std::time::Instant::now();
    assert!(pointer.point(now, "Sam".into(), 1, 2));
    assert!(!pointer.point(now, "Kim".into(), 1, 2));
    assert!(pointer.point(now + std::time::Duration::from_secs(1), "Kim".into(), 1, 2));
    pointer.clear();
    assert!(matches!(pointer, Pointer::Enabled));
    pointer.toggle();
    pointer.clear();
    assert!(!pointer.point(now, "Kim".into(), 1, 2));
    pointer.toggle();
    assert!(matches!(pointer, Pointer::Enabled));
    let mut receipt = Receipt::Waiting;
    assert_eq!(receipt.news(now), None);
    assert!(receipt.confirm("Sam", now));
    assert!(!receipt.confirm("Kim", now));
    assert_eq!(receipt.news(now), Some("Sam"));
    assert_eq!(receipt.news(now + Receipt::NEWS), None);
}

#[test]
fn pointer_strokes_are_bounded_and_do_not_cross_names_or_pauses() {
    use std::time::{Duration, Instant};
    let start = Instant::now();
    let mut p = Pointer::Enabled;
    for i in 0..40 {
        assert!(p.point(
            start + Duration::from_millis(i * 80),
            "A".into(),
            i as u16,
            1
        ));
    }
    assert!(matches!(&p,Pointer::Visible { trail, .. } if trail.len()==31));
    assert!(p.point(start + Duration::from_millis(3200), "B".into(), 0, 1));
    assert!(matches!(&p,Pointer::Visible { trail, .. } if trail.is_empty()));
    assert!(p.point(start + Duration::from_millis(3600), "B".into(), 0, 1));
    assert!(matches!(&p,Pointer::Visible { trail, .. } if trail.is_empty()));
}
