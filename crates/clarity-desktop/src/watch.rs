//! The viewing session's lifecycle as one machine: [`WatchPhase`], plus the
//! room facts the stage label depends on, changed only by
//! [`ViewerView::on`]. `crate::viewer` feeds it the session's updates; the
//! Room screen reads it through the label and banner helpers here, so the
//! precedence between phase, sharing and presence is decided in one place.

use clarity_client::ConnectionState;
use clarity_client::signaling::SignalingState;
use clarity_client::viewer::{EndReason, ViewerPhase};
use clarity_protocol::SharingState;

use crate::state::{BitrateHistory, ChatMessage, RoomCountdown};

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
/// ```
///
/// The client derives the non-terminal phases itself; this mirrors them and
/// adds the ending. Leaving drops the whole session rather than passing
/// through here.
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
    /// The link was invalid, or the session failed; the message says why.
    Failed(String),
}

impl WatchEnd {
    pub fn headline(&self) -> &'static str {
        match self {
            WatchEnd::Room(EndReason::RoomClosed | EndReason::RoomExpired) => "The room has ended",
            WatchEnd::Room(EndReason::Rejected | EndReason::RequestExpired) => "You weren't let in",
            WatchEnd::Room(EndReason::Kicked) => "You were removed",
            WatchEnd::Room(EndReason::Left) => "You left the room",
            WatchEnd::Failed(_) => "Couldn't watch this room",
        }
    }

    pub fn detail(&self) -> &str {
        match self {
            WatchEnd::Room(EndReason::RoomClosed) => "The presenter closed the room.",
            WatchEnd::Room(EndReason::RoomExpired) => "The room expired.",
            WatchEnd::Room(EndReason::Rejected) => "The presenter didn't let you in.",
            WatchEnd::Room(EndReason::RequestExpired) => {
                "Your request to join expired before the presenter answered."
            }
            WatchEnd::Room(EndReason::Kicked) => "You were removed from the room.",
            WatchEnd::Room(EndReason::Left) => "You left the room.",
            WatchEnd::Failed(message) => message,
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

/// A calm notice floated over the stage while something recovers. At most one
/// shows, in this order of precedence.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WatchBanner {
    /// This viewer's signaling dropped and is reconnecting.
    Signaling,
    /// The media connection dropped; the session is restarting ICE. Offers
    /// "Reconnect now".
    Recovering,
    RetryNeeded,
    /// The presenter's own connection dropped; the room waits for them.
    PresenterAway,
}

impl WatchBanner {
    pub fn label(self) -> &'static str {
        match self {
            WatchBanner::RetryNeeded => "Automatic retries stopped",
            WatchBanner::Signaling => "Reconnecting to the room…",
            WatchBanner::Recovering => "Reconnecting…",
            WatchBanner::PresenterAway => "Presenter disconnected · waiting for them",
        }
    }
}

/// State of a viewing session, when this app is watching a friend's room. The
/// decoded video lands in `texture`; the rest drives the header, stage and
/// diagnostics.
pub struct ViewerView {
    pub pointer: crate::host::Pointer,
    pub phase: WatchPhase,
    /// This viewer's signaling link, which can drop and resume in any phase.
    pub signaling: SignalingState,
    /// The room's sharing state, as the server reports it. `None` until the
    /// first snapshot arrives.
    pub sharing: Option<SharingState>,
    /// Whether the presenter's own signaling is connected, per the server.
    pub presenter_connected: bool,
    /// The joined viewer URL, to recognize a second join of the same room.
    /// Its fragment is the room key: never rendered or reported.
    pub url: String,
    pub room_code: Option<String>,
    pub countdown: Option<RoomCountdown>,
    /// The most recent decoded frame, uploaded as a texture by `crate::viewer`.
    pub texture: Option<egui::TextureHandle>,
    pub frame_size: Option<(u32, u32)>,
    /// Video renders on a native Wayland subsurface below the window instead
    /// of `texture`; the stage stays unpainted so it shows through.
    pub native_video: bool,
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
    /// Incoming bitrate over the last minute, for the sparkline.
    pub bitrate_history: BitrateHistory,
}

impl ViewerView {
    /// A session joining the room at `url`.
    pub fn joining(url: &str) -> Self {
        Self {
            phase: WatchPhase::Connecting,
            signaling: SignalingState::Connecting,
            sharing: None,
            presenter_connected: true,
            url: url.to_owned(),
            room_code: clarity_client::invite::parse_invitation(url)
                .ok()
                .map(|invitation| invitation.room_id),
            countdown: None,
            texture: None,
            pointer: crate::host::Pointer::Enabled,
            frame_size: None,
            native_video: false,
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
            WatchEvent::Signaling(state) => self.signaling = state,
            WatchEvent::Sharing(sharing) => self.sharing = Some(sharing),
            WatchEvent::PresenterConnected(connected) => self.presenter_connected = connected,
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

    /// Chat is queued until media connects and delivered after; only an
    /// ended session drops it.
    pub fn can_chat(&self) -> bool {
        !self.ended()
    }

    /// The presenter's picture should be on screen: the stream is live and
    /// the room says something is being shared.
    pub fn showing_video(&self) -> bool {
        self.is_live() && self.sharing.unwrap_or(SharingState::Live) == SharingState::Live
    }

    /// The top bar's title.
    pub fn headline(&self) -> &'static str {
        match &self.phase {
            WatchPhase::Connecting | WatchPhase::Negotiating => "Joining",
            WatchPhase::RetryNeeded => "Connection lost",
            WatchPhase::AwaitingApproval => "Waiting to be let in",
            WatchPhase::Live { .. } => "Watching",
            WatchPhase::Ended(_) => "Not watching",
        }
    }

    /// The top bar's short status, beside the title.
    pub fn status(&self) -> &str {
        match &self.phase {
            WatchPhase::Ended(end) => end.headline(),
            _ if self.signaling == SignalingState::Reconnecting => "reconnecting…",
            WatchPhase::Connecting => "connecting…",
            WatchPhase::AwaitingApproval => "waiting for the presenter",
            WatchPhase::Negotiating => "connecting to the stream…",
            WatchPhase::RetryNeeded => "retry available",
            WatchPhase::Live { recovering: true } => "reconnecting…",
            WatchPhase::Live { recovering: false } => "live",
        }
    }

    /// What replaces the picture when there is none. An ending or a pending
    /// approval outranks the room's sharing state, which outranks the media
    /// connection's progress.
    pub fn stage_label(&self) -> &str {
        match (&self.phase, self.sharing, self.presenter_connected) {
            (WatchPhase::Ended(end), _, _) => end.detail(),
            (WatchPhase::Connecting, _, _) if self.signaling == SignalingState::Reconnecting => {
                "Reconnecting to the room…"
            }
            (WatchPhase::Connecting, _, _) => "Connecting…",
            (WatchPhase::AwaitingApproval, _, _) => "Waiting to be let in…",
            (_, _, false) => "the presenter is away · the room stays open",
            (_, Some(SharingState::Idle), _) => "nothing is being shared right now",
            (_, Some(SharingState::Paused), _) => "share paused",
            (WatchPhase::Negotiating, _, _) => "Connecting to the stream…",
            (WatchPhase::RetryNeeded, _, _) => "Video connection lost",
            (WatchPhase::Live { .. }, _, _) => "waiting for video…",
        }
    }

    /// The recovery notice to float over the stage, if any. An absent
    /// presenter only needs one over live video; without video the stage
    /// label already says so.
    pub fn banner(&self) -> Option<WatchBanner> {
        match self.phase {
            WatchPhase::Ended(_) => None,
            _ if self.signaling == SignalingState::Reconnecting => Some(WatchBanner::Signaling),
            WatchPhase::Live { recovering: true } => Some(WatchBanner::Recovering),
            WatchPhase::RetryNeeded if self.presenter_connected => Some(WatchBanner::RetryNeeded),
            _ if !self.presenter_connected && self.showing_video() => {
                Some(WatchBanner::PresenterAway)
            }
            _ => None,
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
        let mut view = live();
        view.on(WatchEvent::Phase(ViewerPhase::RetryNeeded));
        assert_eq!(view.banner(), Some(WatchBanner::RetryNeeded));
        assert!(!view.showing_video());
        view.on(WatchEvent::PresenterConnected(false));
        assert_eq!(view.banner(), None);
        view.on(WatchEvent::PresenterConnected(true));
        assert_eq!(view.banner(), Some(WatchBanner::RetryNeeded));
        view.on(WatchEvent::Phase(ViewerPhase::Negotiating));
        assert_eq!(view.banner(), None);
        view.on(WatchEvent::Phase(ViewerPhase::Live));
        assert!(view.showing_video());
    }

    #[test]
    fn a_dropped_connection_recovers_in_place() {
        let mut view = live();
        view.on(WatchEvent::Connection(ConnectionState::Disconnected));
        assert_eq!(view.phase, WatchPhase::Live { recovering: true });
        assert_eq!(view.banner(), Some(WatchBanner::Recovering));
        view.on(WatchEvent::Connection(ConnectionState::Connected));
        assert_eq!(view.phase, WatchPhase::Live { recovering: false });
        assert_eq!(view.banner(), None);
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
        view.on(WatchEvent::Sharing(SharingState::Idle));
        assert_eq!(view.stage_label(), "Waiting to be let in…");
        view.on(WatchEvent::Sharing(SharingState::Paused));
        assert_eq!(view.stage_label(), "Waiting to be let in…");
        assert_eq!(view.headline(), "Waiting to be let in");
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
            assert_eq!(
                view.stage_label(),
                WatchEnd::Room(reason).detail(),
                "{reason:?}"
            );
            assert_eq!(view.headline(), "Not watching");
            assert!(!view.can_chat());
            assert_eq!(view.banner(), None);
        }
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
        view.on(WatchEvent::Sharing(SharingState::Idle));
        assert_eq!(view.stage_label(), "nothing is being shared right now");
        view.on(WatchEvent::Sharing(SharingState::Paused));
        assert_eq!(view.stage_label(), "share paused");
        view.on(WatchEvent::Sharing(SharingState::Live));
        assert_eq!(view.stage_label(), "Connecting to the stream…");
        view.on(WatchEvent::Phase(ViewerPhase::Live));
        assert!(view.showing_video());
    }

    #[test]
    fn signaling_loss_is_visible() {
        let mut view = live();
        view.on(WatchEvent::Signaling(SignalingState::Reconnecting));
        assert_eq!(view.banner(), Some(WatchBanner::Signaling));
        assert_eq!(view.status(), "reconnecting…");
        view.on(WatchEvent::Signaling(SignalingState::Connected));
        assert_eq!(view.banner(), None);

        let mut joining = ViewerView::joining("x");
        joining.on(WatchEvent::Signaling(SignalingState::Reconnecting));
        assert_eq!(joining.stage_label(), "Reconnecting to the room…");
    }

    #[test]
    fn an_absent_presenter_is_shown_calmly() {
        let mut view = live();
        view.on(WatchEvent::PresenterConnected(false));
        assert_eq!(view.banner(), Some(WatchBanner::PresenterAway));
        assert_eq!(
            view.stage_label(),
            "the presenter is away · the room stays open"
        );
        // Recovery of this viewer's own link takes precedence.
        view.on(WatchEvent::Connection(ConnectionState::Disconnected));
        assert_eq!(view.banner(), Some(WatchBanner::Recovering));
        view.on(WatchEvent::PresenterConnected(true));
        view.on(WatchEvent::Connection(ConnectionState::Connected));
        assert_eq!(view.banner(), None);
    }

    #[test]
    fn an_absent_presenter_does_not_mask_approval() {
        let mut view = view();
        view.on(WatchEvent::Phase(ViewerPhase::AwaitingApproval));
        view.on(WatchEvent::PresenterConnected(false));
        assert_eq!(view.stage_label(), "Waiting to be let in…");
        assert_eq!(view.banner(), None);
    }
}
