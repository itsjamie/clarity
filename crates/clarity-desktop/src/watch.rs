//! The viewing session's lifecycle as one machine: [`WatchPhase`], plus the
//! room facts the stage depends on, changed only by [`ViewerView::on`].
//! `crate::viewer` feeds it the session's updates; the Room screen reads it
//! through [`ViewerView::stage`], so the precedence between phase, sharing and
//! presence is decided in one place.

use clarity_client::ConnectionState;
use clarity_client::signaling::SignalingState;
use clarity_client::viewer::{EndReason, ViewerPhase};
use clarity_protocol::SharingState;

use crate::state::{BitrateHistory, ChatMessage, RoomCountdown};
use crate::ui::Motion;
use crate::volume::Volume;

/// Where this viewer stands in the room.
///
/// ```text
/// Connecting --phase-->            AwaitingApproval | Negotiating | Live
/// AwaitingApproval --phase-->      Negotiating | Live                 (approved)
/// Negotiating --phase Live-->      Live { recovering: false }
/// Negotiating | Live --retry budget exhausted--> RetryNeeded
/// RetryNeeded --manual retry--> Negotiating
/// RetryNeeded --connection back--> Live { recovering: false }
/// Live --connection lost-->        Live { recovering: true }          the session restarts ICE
/// Live --connection back-->        Live { recovering: false }
/// Live --phase Negotiating-->      Negotiating                        the presenter rebuilt the connection
/// any --ended-->                   Ended                              terminal; ignores every event
///                                  a refusal after admission is `Lost`
/// ```
///
/// The client derives the non-terminal phases itself; this mirrors them and
/// adds the ending. Chat opens after admission. Leaving drops the whole session. A recovering link
/// retains Retry even during signaling loss. Only a connected presenter,
/// a healthy media link and an available picture qualify for a live dot.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum WatchPhase {
    Connecting,
    AwaitingApproval,
    Negotiating,
    RetryNeeded,
    Live { recovering: bool },
    Ended(WatchEnd),
}

/// How a viewing session ended.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum WatchEnd {
    Room(EndReason),
    /// The link leads nowhere, or the server refused it. The message says why.
    Refused(String),
    /// The server no longer has the room that this viewer was in, such as after
    /// a restart. Its link leads nowhere now.
    Lost,
    /// The session broke. The message says why, and joining again may help.
    Failed(String),
}

impl WatchEnd {
    pub fn headline(&self) -> &'static str {
        match self {
            WatchEnd::Room(EndReason::RoomClosed) => "This room has ended",
            WatchEnd::Room(EndReason::RoomExpired) => "This room's time is up",
            WatchEnd::Room(EndReason::Rejected) => "You weren't let in",
            WatchEnd::Room(EndReason::RequestExpired) => "Nobody answered",
            WatchEnd::Room(EndReason::Kicked) => "You were removed",
            WatchEnd::Room(EndReason::Left) => "You left the room",
            WatchEnd::Refused(_) => "Couldn't join this room",
            WatchEnd::Lost => "The server lost this room",
            WatchEnd::Failed(_) => "The room stopped working",
        }
    }

    /// The headline in a few words, for the sidebar.
    fn phrase(&self) -> &'static str {
        match self {
            WatchEnd::Room(EndReason::RoomClosed | EndReason::RoomExpired) => "Room ended",
            WatchEnd::Room(EndReason::Rejected) => "Not let in",
            WatchEnd::Room(EndReason::RequestExpired) => "Nobody answered",
            WatchEnd::Room(EndReason::Kicked) => "Removed",
            WatchEnd::Room(EndReason::Left) => "You left",
            WatchEnd::Refused(_) => "Couldn't join",
            WatchEnd::Lost | WatchEnd::Failed(_) => "Stopped working",
        }
    }

    /// One sentence about it. `presenter` starts it, see [`ViewerView::presenter_first`].
    pub fn detail(&self, presenter: &str) -> String {
        match self {
            WatchEnd::Room(EndReason::RoomClosed) => "The link no longer works.".to_owned(),
            WatchEnd::Room(EndReason::RoomExpired) | WatchEnd::Lost => {
                "Ask for a new link to keep watching.".to_owned()
            }
            WatchEnd::Room(EndReason::Rejected) => format!("{presenter} declined your request."),
            WatchEnd::Room(EndReason::RequestExpired) => "You can ask to join again.".to_owned(),
            WatchEnd::Room(EndReason::Kicked) => {
                format!("{presenter} removed you from this room.")
            }
            WatchEnd::Room(EndReason::Left) => "You can join again with the same link.".to_owned(),
            WatchEnd::Refused(message) | WatchEnd::Failed(message) => {
                crate::host::capitalized(message)
            }
        }
    }

    /// What joining the same room again is called, where that may work.
    pub fn retry(&self) -> Option<&'static str> {
        match self {
            WatchEnd::Room(EndReason::RequestExpired) => Some("Ask again"),
            WatchEnd::Room(EndReason::Left) => Some("Join again"),
            WatchEnd::Failed(_) => Some("Try again"),
            WatchEnd::Room(_) | WatchEnd::Refused(_) | WatchEnd::Lost => None,
        }
    }
}

/// What reaches the machine from the session.
pub enum WatchEvent {
    Phase(ViewerPhase),
    Connection(ConnectionState),
    Signaling(SignalingState),
    Sharing(SharingState),
    PresenterConnected(bool),
    Ended(WatchEnd),
}

/// A notice above a picture that still plays. Trouble with the picture itself
/// takes the whole stage instead, see [`WatchStage`]. At most one shows: the
/// server outranks the presenter, because without it nobody here can know how
/// the presenter is doing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WatchBanner {
    /// This viewer lost the server and is connecting again.
    ServerLost,
    /// The presenter lost the server. The room waits for them.
    PresenterAway,
}

/// What the stage of a watched room shows. One thing at a time, and the first
/// that applies from the top:
///
/// 1. the end, whatever came before it
/// 2. `Watching`, with a banner if the server or the presenter is gone
/// 3. `ServerLost`, because without it nothing brings a picture back
/// 4. trouble with the picture itself: `Reconnecting`, then `PictureLost`,
///    which waits for a presenter who is there to connect to
/// 5. the way in (`Joining`, `Waiting`), then `PresenterAway`, then what the
///    presenter shares
///
/// An unanswered request outranks the presenter's own state, since nothing in
/// the room is meant for someone who is not in it yet.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WatchStage<'a> {
    Ended(&'a WatchEnd),
    /// The picture stopped and the session is getting it back by itself. Until
    /// then the last one stays, if one was shown.
    Reconnecting {
        picture: bool,
    },
    /// The session gave up getting it back.
    PictureLost,
    Watching(Option<WatchBanner>),
    /// Neither the picture nor the server. The session tries again by itself.
    /// Until then the last picture stays here too.
    ServerLost {
        picture: bool,
    },
    Joining,
    /// To be let in.
    Waiting,
    PresenterAway,
    NotSharing,
    Paused,
    /// Something is shared and its first picture is on the way.
    Starting,
}

impl WatchStage<'_> {
    /// The state in a few words, for the sidebar.
    pub fn phrase(self) -> &'static str {
        match self {
            Self::Ended(end) => end.phrase(),
            Self::Reconnecting { .. } => "Reconnecting…",
            Self::PictureLost => "Picture lost",
            Self::Watching(None) => "Watching",
            Self::ServerLost { .. } | Self::Watching(Some(WatchBanner::ServerLost)) => {
                "Can't reach the server"
            }
            Self::Joining => "Joining…",
            Self::Waiting => "Waiting to be let in",
            Self::PresenterAway | Self::Watching(Some(WatchBanner::PresenterAway)) => {
                "Presenter is away"
            }
            Self::NotSharing => "Not sharing",
            Self::Paused => "Paused",
            Self::Starting => "Starting…",
        }
    }

    /// Whether there is a picture, or the last one stays until it is back.
    /// Controls for the picture stay away otherwise.
    pub fn has_picture(self) -> bool {
        matches!(
            self,
            Self::Watching(_)
                | Self::Reconnecting { picture: true }
                | Self::ServerLost { picture: true }
        )
    }
}

/// The friend whose room it is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Presenter {
    pub code: String,
    pub name: String,
}

/// State of a viewing session, when this app is watching a friend's room. The
/// decoded video lands in `texture`; the rest drives the header, the stage
/// and the Stats tab.
pub struct ViewerView {
    pub pointer: crate::host::Pointer,
    pub phase: WatchPhase,
    /// This viewer can't reach the server, which can happen and pass in any phase.
    pub server_lost: bool,
    /// The room's sharing state, as the server reports it. `None` until the
    /// first snapshot arrives.
    pub sharing: Option<SharingState>,
    /// Whether the presenter's own signaling is connected, per the server.
    pub presenter_connected: bool,
    /// The joined viewer URL, to recognize a second join of the same room.
    /// Its fragment is the room key: never rendered or reported.
    pub url: String,
    /// Who presents, when it is a friend's room. Remembered here because the
    /// friend's room is no longer listed once it has ended.
    pub presenter: Option<Presenter>,
    /// Everyone in the room, as the friend's listing counts them.
    pub here: Option<u32>,
    pub room_code: Option<String>,
    pub countdown: Option<RoomCountdown>,
    /// What is shared. It goes with the share.
    pub picture: Motion,
    /// How loud its sound is for this listener.
    pub volume: Volume,
    /// Video renders on a native Wayland subsurface below the window instead
    /// of `picture`; the stage stays unpainted so it shows through.
    pub native_video: bool,
    /// The size of native video. No frame of it crosses the app, so the numbers
    /// about the stream say it.
    pub native_size: Option<(u32, u32)>,
    /// Where the stage's video box was laid out last frame, in window points.
    /// The native path cuts its transparent hole and places the subsurface here.
    pub stage_rect: Option<egui::Rect>,
    pub bitrate_kbps: Option<u32>,
    pub round_trip_ms: Option<f64>,
    pub audio: clarity_client::AudioStats,
    pub audio_history: AudioHistory,
    pub packets_lost: Option<i64>,
    /// Cumulative packets received, the denominator half for loss %.
    pub packets_received: Option<u64>,
    pub fps: Option<f64>,
    pub codec: Option<String>,
    pub messages: Vec<ChatMessage>,
    pub chat_draft: String,
    /// Incoming bitrate over the last minute, for the sparkline.
    pub bitrate_history: BitrateHistory,
}

impl ViewerView {
    /// A session joining the room at `url`.
    pub fn joining(url: &str) -> Self {
        Self {
            phase: WatchPhase::Connecting,
            server_lost: false,
            sharing: None,
            presenter_connected: true,
            url: url.to_owned(),
            presenter: None,
            here: None,
            room_code: clarity_client::invite::parse_invitation(url)
                .ok()
                .map(|invitation| invitation.room_id),
            countdown: None,
            picture: Motion::default(),
            volume: Volume::default(),
            pointer: crate::host::Pointer::Enabled,
            native_video: false,
            native_size: None,
            stage_rect: None,
            bitrate_kbps: None,
            round_trip_ms: None,
            audio: Default::default(),
            audio_history: AudioHistory::default(),
            packets_lost: None,
            packets_received: None,
            fps: None,
            codec: None,
            messages: Vec::new(),
            chat_draft: String::new(),
            bitrate_history: BitrateHistory::default(),
        }
    }

    /// The single transition function.
    pub fn on(&mut self, event: WatchEvent) {
        if self.ended() {
            return;
        }
        match event {
            WatchEvent::Phase(phase) => {
                self.phase = match phase {
                    ViewerPhase::Connecting => WatchPhase::Connecting,
                    ViewerPhase::AwaitingApproval => WatchPhase::AwaitingApproval,
                    ViewerPhase::Negotiating => WatchPhase::Negotiating,
                    ViewerPhase::RetryNeeded => WatchPhase::RetryNeeded,
                    ViewerPhase::Live => WatchPhase::Live { recovering: false },
                };
            }
            WatchEvent::Connection(state) => {
                if let WatchPhase::Live { recovering } = &mut self.phase {
                    match state {
                        ConnectionState::Disconnected | ConnectionState::Failed => {
                            *recovering = true;
                        }
                        ConnectionState::Connected => *recovering = false,
                        _ => {}
                    }
                }
            }
            WatchEvent::Signaling(state) => {
                self.server_lost = state.server_lost().unwrap_or(self.server_lost);
            }
            WatchEvent::Sharing(sharing) => {
                self.sharing = Some(sharing);
                // The next share must not start under the old picture.
                if sharing == SharingState::Idle {
                    self.picture = Motion::default();
                    self.native_size = None;
                    self.pointer.clear();
                }
            }
            WatchEvent::PresenterConnected(connected) => self.presenter_connected = connected,
            // Nobody who is in the room is refused at its door.
            WatchEvent::Ended(WatchEnd::Refused(_)) if self.can_chat() => {
                self.phase = WatchPhase::Ended(WatchEnd::Lost);
            }
            WatchEvent::Ended(end) => self.phase = WatchPhase::Ended(end),
        }
        if !self.showing_video() || matches!(self.phase, WatchPhase::Live { recovering: true }) {
            self.audio_history = AudioHistory::default();
        }
    }

    pub fn ended(&self) -> bool {
        matches!(self.phase, WatchPhase::Ended(_))
    }

    /// The media connection is up (it may be recovering).
    pub fn is_live(&self) -> bool {
        matches!(self.phase, WatchPhase::Live { .. })
    }

    /// Only admitted viewers may queue a message for delivery.
    pub fn can_chat(&self) -> bool {
        matches!(
            self.phase,
            WatchPhase::Negotiating | WatchPhase::Live { .. } | WatchPhase::RetryNeeded
        )
    }

    /// Whether a frame that arrives now belongs to what is shared. A few still
    /// arrive after sharing stopped, and an idle room sends black ones.
    pub fn takes_frames(&self) -> bool {
        !self.ended() && self.sharing.unwrap_or(SharingState::Live) != SharingState::Idle
    }

    /// The presenter's picture should be on screen: the stream is live and
    /// the room says something is being shared.
    pub fn showing_video(&self) -> bool {
        self.is_live() && self.sharing.unwrap_or(SharingState::Live) == SharingState::Live
    }

    fn picture_available(&self) -> bool {
        matches!(self.phase, WatchPhase::Live { recovering: false }) && self.shows_picture()
    }

    /// A picture of what is shared now has arrived. It may have stopped since.
    fn shows_picture(&self) -> bool {
        self.showing_video() && self.pixels().is_some_and(|(w, h)| w > 0 && h > 0)
    }

    pub fn pixels(&self) -> Option<(u32, u32)> {
        match self.native_video {
            true => self.native_size,
            false => crate::host::pixels(&self.picture),
        }
    }

    /// What the stage shows now.
    pub fn stage(&self) -> WatchStage<'_> {
        match &self.phase {
            WatchPhase::Ended(end) => WatchStage::Ended(end),
            _ if self.picture_available() => WatchStage::Watching(if self.server_lost {
                Some(WatchBanner::ServerLost)
            } else if !self.presenter_connected {
                Some(WatchBanner::PresenterAway)
            } else {
                None
            }),
            _ if self.server_lost => WatchStage::ServerLost {
                picture: self.shows_picture(),
            },
            WatchPhase::Live { recovering: true } => WatchStage::Reconnecting {
                picture: self.shows_picture(),
            },
            WatchPhase::RetryNeeded if self.presenter_connected => WatchStage::PictureLost,
            WatchPhase::Connecting => WatchStage::Joining,
            WatchPhase::AwaitingApproval => WatchStage::Waiting,
            _ if !self.presenter_connected => WatchStage::PresenterAway,
            _ => match self.sharing {
                Some(SharingState::Idle) => WatchStage::NotSharing,
                Some(SharingState::Paused) => WatchStage::Paused,
                Some(SharingState::Live) | None => WatchStage::Starting,
            },
        }
    }

    /// The presenter in a sentence: their name, or what they do here.
    pub fn presenter_name(&self) -> &str {
        self.presenter
            .as_ref()
            .map_or("the presenter", |presenter| &presenter.name)
    }

    /// The same at the start of a sentence. A name stays as it is, because "Clr-RWOD-EE7D" is
    /// nobody.
    pub fn presenter_first(&self) -> &str {
        self.presenter
            .as_ref()
            .map_or("The presenter", |presenter| &presenter.name)
    }

    /// The room by its presenter, on every screen that names it.
    pub fn title(&self) -> String {
        match &self.presenter {
            Some(presenter) => format!("{}'s room", presenter.name),
            None => "Room".to_owned(),
        }
    }
}

/// Numeric measurements from this uninterrupted live segment only. No PCM,
/// user identifiers or capture labels are retained.
#[derive(Default)]
pub struct AudioHistory(
    std::collections::VecDeque<(std::time::Instant, clarity_client::AudioStats)>,
);

impl AudioHistory {
    pub fn record(&mut self, now: std::time::Instant, sample: clarity_client::AudioStats) {
        if self.0.back().is_some_and(|(_, prior)| {
            sample.gaps.zip(prior.gaps).is_some_and(|(a, b)| a < b)
                || sample
                    .concealed_samples
                    .zip(prior.concealed_samples)
                    .is_some_and(|(a, b)| a < b)
        }) {
            self.0.clear();
        }
        self.0
            .retain(|(at, _)| now.duration_since(*at).as_secs() < 60);
        if self.0.len() >= 120 {
            self.0.pop_front();
        }
        self.0.push_back((now, sample));
    }

    pub fn issue(&self, now: std::time::Instant) -> Option<&'static str> {
        let mut recent = self
            .0
            .iter()
            .rev()
            .take_while(|(at, _)| now.duration_since(*at).as_secs() < 6);
        let (_, last) = recent.next()?;
        let (_, first) = recent.last()?;
        if last.gaps.zip(first.gaps).is_some_and(|(a, b)| a > b) {
            return Some("Recent audio interruption");
        }
        if last
            .concealed_samples
            .zip(first.concealed_samples)
            .is_some_and(|(a, b)| a.saturating_sub(b) >= 2400)
        {
            return Some("Audio decoder filled in missing sound");
        }
        if last.jitter_ms.is_some_and(|v| v >= 30.) && first.jitter_ms.is_some_and(|v| v >= 30.) {
            return Some("High audio jitter");
        }
        None
    }

    pub fn report(&self, now: std::time::Instant) -> Vec<serde_json::Value> {
        self.0
            .iter()
            .filter(|(at, _)| now.duration_since(*at).as_secs() < 60)
            .map(|(at, s)| {
                serde_json::json!({
                    "ageMs": now.duration_since(*at).as_millis(),
                    "jitterMs": s.jitter_ms, "lost": s.packets_lost,
                    "concealedSamples": s.concealed_samples, "gaps": s.gaps,
                    "decodedBuffers": s.decoded_buffers
                })
            })
            .collect()
    }
}

#[test]
fn audio_history_ignores_baselines_resets_and_expired_samples() {
    use std::time::{Duration, Instant};
    let mut history = AudioHistory::default();
    let t = Instant::now();
    let sample = |gaps, concealed, jitter| clarity_client::AudioStats {
        gaps: Some(gaps),
        concealed_samples: Some(concealed),
        jitter_ms: Some(jitter),
        ..Default::default()
    };
    history.record(t, sample(5, 4000, 10.));
    assert_eq!(history.issue(t), None);
    history.record(t, sample(1, 0, 10.));
    assert_eq!(history.issue(t), None);
    history.record(t, sample(2, 100, 10.));
    assert_eq!(history.issue(t), Some("Recent audio interruption"));
    let later = t + Duration::from_secs(7);
    assert_eq!(history.issue(later), None);
    history.record(later, sample(6, 4100, 40.));
    history.record(later, sample(6, 4100, 45.));
    assert_eq!(history.issue(later), Some("High audio jitter"));
    history.record(later, sample(6, 8100, 10.));
    assert_eq!(
        history.issue(later),
        Some("Audio decoder filled in missing sound")
    );
    assert!(history.report(t + Duration::from_secs(67)).is_empty());
}

#[cfg(test)]
mod tests {
    use super::*;

    fn view() -> ViewerView {
        ViewerView::joining("https://clarity.example/r/ROOM1234#k")
    }

    fn live() -> ViewerView {
        let mut view = view();
        view.on(WatchEvent::Phase(ViewerPhase::Live));
        view.on(WatchEvent::Sharing(SharingState::Live));
        view
    }

    fn show_picture(view: &mut ViewerView) {
        view.picture = crate::viewer::test_picture(4);
    }

    /// Live, with a picture.
    fn watching() -> ViewerView {
        let mut view = live();
        show_picture(&mut view);
        view
    }

    #[test]
    fn a_new_viewer_never_inherits_a_draft_or_queues_chat_before_admission() {
        let mut previous = live();
        previous.chat_draft.push_str("private draft");
        let mut next = view();
        assert!(next.chat_draft.is_empty());
        assert!(!next.can_chat());
        next.on(WatchEvent::Phase(ViewerPhase::AwaitingApproval));
        assert!(!next.can_chat());
        next.on(WatchEvent::Phase(ViewerPhase::Negotiating));
        assert!(next.can_chat());
    }

    #[test]
    fn phases_follow_the_client() {
        let mut view = view();
        assert_eq!(view.phase, WatchPhase::Connecting);
        view.on(WatchEvent::Phase(ViewerPhase::AwaitingApproval));
        assert_eq!(view.phase, WatchPhase::AwaitingApproval);
        view.on(WatchEvent::Phase(ViewerPhase::Negotiating));
        assert_eq!(view.phase, WatchPhase::Negotiating);
        view.on(WatchEvent::Phase(ViewerPhase::Live));
        assert_eq!(view.phase, WatchPhase::Live { recovering: false });
        // A rebuilt presenter connection negotiates again.
        view.on(WatchEvent::Phase(ViewerPhase::Negotiating));
        assert_eq!(view.phase, WatchPhase::Negotiating);
    }

    #[test]
    fn exhausted_retries_offer_manual_recovery_until_media_returns() {
        let mut view = watching();
        view.on(WatchEvent::Phase(ViewerPhase::RetryNeeded));
        assert_eq!(view.stage(), WatchStage::PictureLost);
        assert!(!view.showing_video());
        // There is nobody to connect to.
        view.on(WatchEvent::PresenterConnected(false));
        assert_eq!(view.stage(), WatchStage::PresenterAway);
        view.on(WatchEvent::PresenterConnected(true));
        assert_eq!(view.stage(), WatchStage::PictureLost);
        view.on(WatchEvent::Phase(ViewerPhase::Negotiating));
        assert_eq!(view.stage(), WatchStage::Starting);
        view.on(WatchEvent::Phase(ViewerPhase::Live));
        assert!(view.showing_video());
        assert_eq!(view.stage(), WatchStage::Watching(None));
    }

    #[test]
    fn a_dropped_connection_recovers_in_place() {
        let mut view = watching();
        view.on(WatchEvent::Connection(ConnectionState::Disconnected));
        assert_eq!(view.phase, WatchPhase::Live { recovering: true });
        assert_eq!(view.stage(), WatchStage::Reconnecting { picture: true });
        assert!(view.stage().has_picture(), "the last one stays");
        view.on(WatchEvent::Connection(ConnectionState::Connected));
        assert_eq!(view.phase, WatchPhase::Live { recovering: false });
        assert_eq!(view.stage(), WatchStage::Watching(None));
    }

    #[test]
    fn reconnecting_never_brings_back_a_picture_that_is_paused_or_stopped() {
        for share in [SharingState::Paused, SharingState::Idle] {
            let mut view = watching();
            view.on(WatchEvent::Sharing(share));
            view.on(WatchEvent::Connection(ConnectionState::Failed));
            assert_eq!(view.stage(), WatchStage::Reconnecting { picture: false });
            assert!(!view.stage().has_picture());
        }
    }

    #[test]
    fn a_connection_drop_before_live_is_not_recovery() {
        let mut view = view();
        view.on(WatchEvent::Phase(ViewerPhase::Negotiating));
        view.on(WatchEvent::Connection(ConnectionState::Failed));
        assert_eq!(view.phase, WatchPhase::Negotiating);
    }

    #[test]
    fn waiting_for_approval_outranks_an_idle_room() {
        let mut view = view();
        view.on(WatchEvent::Phase(ViewerPhase::AwaitingApproval));
        for share in [SharingState::Idle, SharingState::Paused] {
            view.on(WatchEvent::Sharing(share));
            assert_eq!(view.stage(), WatchStage::Waiting);
        }
        assert_eq!(view.stage().phrase(), "Waiting to be let in");
    }

    #[test]
    fn an_ending_outranks_an_idle_room() {
        for reason in [
            EndReason::Rejected,
            EndReason::RoomClosed,
            EndReason::Kicked,
            EndReason::RequestExpired,
        ] {
            let mut view = view();
            view.on(WatchEvent::Sharing(SharingState::Idle));
            view.on(WatchEvent::Ended(WatchEnd::Room(reason)));
            assert_eq!(view.stage(), WatchStage::Ended(&WatchEnd::Room(reason)));
            assert!(!view.can_chat());
        }
    }

    #[test]
    fn every_end_says_what_happened_and_offers_only_what_can_work() {
        use EndReason::*;
        let broken = || "It broke.".to_owned();
        let ends = [
            (WatchEnd::Room(RoomClosed), None),
            (WatchEnd::Room(RoomExpired), None),
            (WatchEnd::Room(Rejected), None),
            (WatchEnd::Room(Kicked), None),
            (WatchEnd::Room(RequestExpired), Some("Ask again")),
            (WatchEnd::Room(Left), Some("Join again")),
            (WatchEnd::Refused(broken()), None),
            (WatchEnd::Lost, None),
            (WatchEnd::Failed(broken()), Some("Try again")),
        ];
        let mut said = std::collections::HashSet::new();
        for (end, retry) in &ends {
            assert!(said.insert(end.headline()), "{end:?}");
            assert_eq!(end.retry(), *retry, "{end:?}");
            let over = matches!(end, WatchEnd::Room(RoomClosed | RoomExpired));
            assert_eq!(end.phrase() == "Room ended", over, "{end:?}");
            let detail = end.detail("The presenter");
            assert!(detail.starts_with(char::is_uppercase), "{detail}");
            assert!(detail.ends_with('.'), "{detail}");
        }
        let failed = WatchEnd::Failed("the server said no.".to_owned());
        assert_eq!(failed.detail("mara"), "The server said no.");
    }

    #[test]
    fn a_name_stays_as_it_is_at_the_start_of_a_sentence() {
        let mut view = view();
        assert_eq!(view.presenter_name(), "the presenter");
        assert_eq!(view.presenter_first(), "The presenter");
        let code = "clr-RWOD-EE7D".to_owned();
        view.presenter = Some(Presenter {
            name: code.clone(),
            code,
        });
        assert_eq!(view.presenter_first(), "clr-RWOD-EE7D");
        let declined = WatchEnd::Room(EndReason::Rejected).detail(view.presenter_first());
        assert_eq!(declined, "clr-RWOD-EE7D declined your request.");
    }

    #[test]
    fn an_ended_session_ignores_later_updates() {
        let mut view = live();
        view.on(WatchEvent::Ended(WatchEnd::Room(EndReason::RoomExpired)));
        view.on(WatchEvent::Phase(ViewerPhase::Live));
        view.on(WatchEvent::Signaling(SignalingState::Reconnecting));
        assert_eq!(
            view.phase,
            WatchPhase::Ended(WatchEnd::Room(EndReason::RoomExpired))
        );
        assert!(!view.showing_video());
    }

    #[test]
    fn sharing_state_labels_an_admitted_stage() {
        let mut view = view();
        view.on(WatchEvent::Phase(ViewerPhase::Negotiating));
        for (share, stage) in [
            (SharingState::Idle, WatchStage::NotSharing),
            (SharingState::Paused, WatchStage::Paused),
            (SharingState::Live, WatchStage::Starting),
        ] {
            view.on(WatchEvent::Sharing(share));
            assert_eq!(view.stage(), stage);
        }
        view.on(WatchEvent::Phase(ViewerPhase::Live));
        assert!(view.showing_video());
        assert_eq!(view.stage(), WatchStage::Starting, "no picture yet");
    }

    #[test]
    fn recovery_never_reports_watching_and_offers_the_video_retry_once_it_can_work() {
        let mut view = live();
        assert_eq!(view.stage().phrase(), "Starting…");
        assert_eq!(view.stage(), WatchStage::Starting);
        view.native_video = true;
        view.native_size = Some((640, 480));
        assert_eq!(view.stage(), WatchStage::Watching(None));
        assert_eq!(view.stage().phrase(), "Watching");
        view.on(WatchEvent::Signaling(SignalingState::Reconnecting));
        assert_eq!(view.stage().phrase(), "Can't reach the server");
        assert_ne!(view.stage(), WatchStage::Watching(None));
        view.on(WatchEvent::Connection(ConnectionState::Disconnected));
        assert_eq!(view.stage(), WatchStage::ServerLost { picture: true });
        assert_eq!(view.stage().phrase(), "Can't reach the server");
        view.on(WatchEvent::Signaling(SignalingState::Connected));
        assert_eq!(view.stage(), WatchStage::Reconnecting { picture: true });
        assert_eq!(view.stage().phrase(), "Reconnecting…");
        view.on(WatchEvent::Phase(ViewerPhase::RetryNeeded));
        view.on(WatchEvent::Signaling(SignalingState::Reconnecting));
        assert_eq!(view.stage(), WatchStage::ServerLost { picture: false });
        view.on(WatchEvent::Signaling(SignalingState::Connected));
        assert_eq!(view.stage(), WatchStage::PictureLost);
        assert_eq!(view.stage().phrase(), "Picture lost");
        view.on(WatchEvent::Phase(ViewerPhase::Live));
        for share in [SharingState::Idle, SharingState::Paused] {
            view.on(WatchEvent::Sharing(share));
            assert_ne!(view.stage(), WatchStage::Watching(None));
            assert_ne!(view.stage().phrase(), "Watching");
        }
    }

    #[test]
    fn a_lost_server_is_visible_with_or_without_a_picture() {
        let mut view = watching();
        view.on(WatchEvent::Signaling(SignalingState::Reconnecting));
        let banner = Some(WatchBanner::ServerLost);
        assert_eq!(view.stage(), WatchStage::Watching(banner));
        view.on(WatchEvent::Signaling(SignalingState::Authenticating));
        assert_eq!(view.stage(), WatchStage::Watching(banner), "no answer yet");
        view.on(WatchEvent::Signaling(SignalingState::Connected));
        assert_eq!(view.stage(), WatchStage::Watching(None));

        let mut joining = ViewerView::joining("x");
        joining.on(WatchEvent::Signaling(SignalingState::Reconnecting));
        assert_eq!(joining.stage(), WatchStage::ServerLost { picture: false });
    }

    #[test]
    fn an_absent_presenter_is_shown_calmly() {
        let mut view = watching();
        view.on(WatchEvent::PresenterConnected(false));
        let banner = Some(WatchBanner::PresenterAway);
        assert_eq!(view.stage(), WatchStage::Watching(banner));
        // Recovery of this viewer's own link takes precedence.
        view.on(WatchEvent::Connection(ConnectionState::Disconnected));
        assert_eq!(view.stage(), WatchStage::Reconnecting { picture: true });
        view.on(WatchEvent::PresenterConnected(true));
        view.on(WatchEvent::Connection(ConnectionState::Connected));
        assert_eq!(view.stage(), WatchStage::Watching(None));

        let mut idle = live();
        idle.on(WatchEvent::Sharing(SharingState::Idle));
        idle.on(WatchEvent::PresenterConnected(false));
        assert_eq!(idle.stage(), WatchStage::PresenterAway);
    }

    #[test]
    fn an_absent_presenter_does_not_mask_approval() {
        let mut view = view();
        view.on(WatchEvent::Phase(ViewerPhase::AwaitingApproval));
        view.on(WatchEvent::PresenterConnected(false));
        assert_eq!(view.stage(), WatchStage::Waiting);
    }

    /// The server forgets its rooms when it restarts, and then knows nobody who was in one.
    #[test]
    fn a_room_that_the_server_lost_is_not_a_refusal() {
        let refused = || WatchEvent::Ended(WatchEnd::Refused("The link may be old.".into()));
        for mut view in [live(), watching()] {
            view.on(refused());
            assert_eq!(view.stage(), WatchStage::Ended(&WatchEnd::Lost));
            assert_eq!(view.stage().phrase(), "Stopped working");
        }
        for phase in [ViewerPhase::Connecting, ViewerPhase::AwaitingApproval] {
            let mut view = view();
            view.on(WatchEvent::Phase(phase));
            view.on(refused());
            assert_eq!(view.stage().phrase(), "Couldn't join");
        }
    }

    /// The order that the doc comment of `WatchBanner` gives.
    #[test]
    fn the_lost_server_outranks_an_absent_presenter_in_the_banner() {
        let mut view = watching();
        view.on(WatchEvent::PresenterConnected(false));
        view.on(WatchEvent::Signaling(SignalingState::Reconnecting));
        let server = Some(WatchBanner::ServerLost);
        assert_eq!(view.stage(), WatchStage::Watching(server));
        view.on(WatchEvent::Signaling(SignalingState::Connected));
        let presenter = Some(WatchBanner::PresenterAway);
        assert_eq!(view.stage(), WatchStage::Watching(presenter));
    }

    #[test]
    fn a_new_share_never_starts_under_the_last_picture_of_the_one_before() {
        let mut view = watching();
        view.on(WatchEvent::Sharing(SharingState::Idle));
        assert_eq!(view.pixels(), None);
        assert_eq!(view.stage(), WatchStage::NotSharing);
        assert!(!view.takes_frames(), "a late one belongs to the old share");
        view.on(WatchEvent::Sharing(SharingState::Live));
        assert!(view.takes_frames());
        let starting = WatchStage::Starting;
        assert_eq!(view.stage(), starting, "nothing is live before it shows");
        show_picture(&mut view);
        assert_eq!(view.stage(), WatchStage::Watching(None));
    }

    #[test]
    fn a_pause_keeps_the_picture_for_later_but_does_not_show_it() {
        let mut view = watching();
        view.on(WatchEvent::Sharing(SharingState::Paused));
        assert_eq!(view.stage(), WatchStage::Paused);
        assert!(!view.stage().has_picture());
        view.on(WatchEvent::Sharing(SharingState::Live));
        assert_eq!(view.stage(), WatchStage::Watching(None));
    }

    #[test]
    fn a_friends_room_goes_by_their_name() {
        let mut view = view();
        assert_eq!(view.title(), "Room");
        assert_eq!(view.presenter_name(), "the presenter");
        view.presenter = Some(Presenter {
            code: "clr-9QF2-X1LM".into(),
            name: "Mara".into(),
        });
        assert_eq!(view.title(), "Mara's room");
        assert_eq!(view.presenter_name(), "Mara");
    }
}
