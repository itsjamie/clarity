//! Retry only established voice sessions. Media and commands never survive
//! transport loss. The UI drops the owning task to cancel the entire loop.
use super::*;
use crate::session_guard::Sample;
use clarity_protocol::GroupError;

const LIMIT: Duration = Duration::from_secs(60);
const FIRST: Duration = Duration::from_millis(1500);

/// Why a call ended when nobody left it and the sound devices are fine.
#[derive(Debug, Copy, Clone, PartialEq, Eq)]
pub enum VoiceEnd {
    /// As many people as fit are in it.
    Full,
    /// This account is in a call on another device.
    OtherDevice,
    /// Too many tries in a short time.
    TooManyTries,
    /// The server answers, but it has no call to give right now.
    Unavailable,
    /// A server without peer support needs an explicit forwarding choice.
    ForwardingRequired,
    /// The server turned the join away.
    Refused,
    /// No connection came about.
    NotConnected,
    /// The connection went away and did not come back in time.
    Lost,
    /// The server took the place back.
    Removed,
}

#[derive(Debug, Copy, Clone, PartialEq, Eq)]
pub(super) enum Failure {
    Audio,
    Transport,
    ForwardingRequired,
    /// The group server's answer.
    Denied(GroupError),
    /// The call server told this device to leave.
    Removed,
    Stop(&'static str),
}

impl From<&'static str> for Failure {
    fn from(value: &'static str) -> Self {
        Self::Stop(value)
    }
}

impl Failure {
    pub(super) fn reason(self) -> &'static str {
        match self {
            Self::Audio => "voice audio unavailable",
            Self::Transport => "voice transport unavailable",
            Self::Denied(_) => "voice admission denied",
            Self::Removed => "voice policy changed",
            Self::ForwardingRequired => "voice server requires forwarding",
            Self::Stop(reason) => reason,
        }
    }

    /// The group session is over. Without a reason, its connection was lost.
    pub(super) fn closed(reason: GroupError) -> Self {
        match reason {
            GroupError::Unavailable => Self::Transport,
            reason => Self::Denied(reason),
        }
    }

    /// It may pass by itself, so a call that was connected tries again.
    pub(super) fn passes(self) -> bool {
        use GroupError::{Conflict, RateLimited, Unavailable};
        matches!(
            self,
            Self::Transport | Self::Denied(Unavailable | Conflict | RateLimited)
        )
    }

    /// What it means for a call that is over. `joined` says whether it had
    /// ever been connected.
    fn end(self, joined: bool) -> VoiceEnd {
        use GroupError::{Conflict, LimitReached, RateLimited, Unavailable};
        match self {
            Self::ForwardingRequired => VoiceEnd::ForwardingRequired,
            Self::Denied(LimitReached) => VoiceEnd::Full,
            passing if joined && passing.passes() => VoiceEnd::Lost,
            Self::Denied(Conflict) => VoiceEnd::OtherDevice,
            Self::Denied(RateLimited) => VoiceEnd::TooManyTries,
            Self::Denied(Unavailable) => VoiceEnd::Unavailable,
            Self::Denied(_) | Self::Removed if joined => VoiceEnd::Removed,
            Self::Denied(_) | Self::Removed => VoiceEnd::Refused,
            _ if joined => VoiceEnd::Lost,
            _ => VoiceEnd::NotConnected,
        }
    }
}

#[derive(Clone, Copy)]
pub(super) struct Window {
    start: Sample,
    backoff: Duration,
}

impl Window {
    fn remaining(self, now: Sample) -> Duration {
        LIMIT.saturating_sub(self.start.elapsed(now))
    }
}

/// Joining is a one-shot initial admission. Online can enter Waiting on
/// transport loss. Only the owning timer starts Attempting. A transient
/// failure returns to Waiting under the original wall and monotonic
/// deadline. Success restores Online. Denial, expiry or initial failure
/// enters terminal Ended, which keeps the first reason. Dropping the owning
/// task cancels all timers.
#[derive(Default, Clone, Copy)]
pub(super) enum Recovery {
    #[default]
    Joining,
    Online,
    Waiting {
        window: Window,
        since: Sample,
    },
    Attempting(Window),
    Ended(VoiceEnd),
}

impl Recovery {
    pub(super) fn connected(&mut self, now: Sample) -> Result<()> {
        match *self {
            Self::Joining => (),
            Self::Attempting(window) if !window.remaining(now).is_zero() => (),
            _ => {
                *self = Self::Ended(self.end());
                return Err(Failure::Stop("voice recovery expired"));
            }
        }
        *self = Self::Online;
        Ok(())
    }

    /// Why the call is over. One that stops in any other state was cut off.
    pub(super) fn end(self) -> VoiceEnd {
        match self {
            Self::Ended(end) => end,
            Self::Joining => VoiceEnd::NotConnected,
            Self::Online | Self::Waiting { .. } | Self::Attempting(_) => VoiceEnd::Lost,
        }
    }

    pub(super) fn interrupted(&mut self, failure: Failure, now: Sample) -> Option<Duration> {
        let window = match *self {
            Self::Online if failure.passes() => Window {
                start: now,
                backoff: FIRST,
            },
            Self::Attempting(window) if failure.passes() && !window.remaining(now).is_zero() => {
                Window {
                    start: window.start,
                    backoff: (window.backoff * 2).min(Duration::from_secs(10)),
                }
            }
            Self::Ended(_) => return None,
            state => {
                *self = Self::Ended(failure.end(!matches!(state, Self::Joining)));
                return None;
            }
        };
        *self = Self::Waiting { window, since: now };
        Some(window.backoff.min(window.remaining(now)))
    }

    pub(super) fn begin(&mut self, now: Sample) -> bool {
        if let Self::Waiting { window, since } = *self {
            if window.remaining(now).is_zero() {
                *self = Self::Ended(VoiceEnd::Lost);
            } else if since.elapsed(now) >= window.backoff {
                *self = Self::Attempting(window);
                return true;
            }
        }
        false
    }

    pub(super) fn budget(self) -> Option<Duration> {
        match self {
            Self::Attempting(window) => Some(window.remaining(Sample::now())),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::time::advance;

    #[tokio::test(start_paused = true)]
    async fn only_established_calls_retry_and_denial_ends_recovery() {
        let mut state = Recovery::default();
        assert_eq!(state.interrupted(LOST, Sample::now()), None);
        assert!(state.connected(Sample::now()).is_err());
        let mut state = Recovery::default();
        state.connected(Sample::now()).unwrap();
        assert_eq!(state.interrupted(LOST, Sample::now()), Some(FIRST));
        assert!(!state.begin(Sample::now()));
        advance(FIRST).await;
        assert!(state.begin(Sample::now()));
        assert!(!state.begin(Sample::now()));
        let denied = Failure::Denied(GroupError::Forbidden);
        assert_eq!(state.interrupted(denied, Sample::now()), None);
        assert!(matches!(state, Recovery::Ended(VoiceEnd::Removed)));
    }

    #[tokio::test(start_paused = true)]
    async fn a_call_that_never_connected_says_why() {
        use GroupError::*;
        for (failure, end) in [
            (Failure::ForwardingRequired, VoiceEnd::ForwardingRequired),
            (Failure::Denied(LimitReached), VoiceEnd::Full),
            (Failure::Denied(Conflict), VoiceEnd::OtherDevice),
            (Failure::Denied(RateLimited), VoiceEnd::TooManyTries),
            (Failure::Denied(Unavailable), VoiceEnd::Unavailable),
            (Failure::Denied(Forbidden), VoiceEnd::Refused),
            (Failure::Denied(NotFound), VoiceEnd::Refused),
            (Failure::Removed, VoiceEnd::Refused),
            (INVALID, VoiceEnd::NotConnected),
            (LOST, VoiceEnd::NotConnected),
            // Losing the group session is losing the connection.
            (Failure::closed(Unavailable), VoiceEnd::NotConnected),
            (Failure::closed(Forbidden), VoiceEnd::Refused),
        ] {
            let mut state = Recovery::default();
            assert_eq!(state.interrupted(failure, Sample::now()), None);
            assert_eq!(state.end(), end, "{failure:?}");
            // Whatever follows cannot change the reason.
            assert_eq!(state.interrupted(LOST, Sample::now()), None);
            assert!(state.connected(Sample::now()).is_err());
            assert_eq!(state.end(), end, "{failure:?}");
        }
    }

    #[tokio::test(start_paused = true)]
    async fn a_connected_call_is_lost_only_after_its_minute_and_removed_at_once() {
        use GroupError::*;
        let online = || {
            let mut state = Recovery::default();
            state.connected(Sample::now()).unwrap();
            state
        };
        for failure in [
            Failure::Denied(Forbidden),
            Failure::Denied(NotFound),
            Failure::Removed,
        ] {
            let mut state = online();
            assert_eq!(state.interrupted(failure, Sample::now()), None);
            assert_eq!(state.end(), VoiceEnd::Removed, "{failure:?}");
        }
        let mut full = online();
        full.interrupted(LOST, Sample::now()).unwrap();
        advance(FIRST).await;
        assert!(full.begin(Sample::now()));
        let taken = Failure::Denied(LimitReached);
        assert_eq!(full.interrupted(taken, Sample::now()), None);
        assert_eq!(full.end(), VoiceEnd::Full, "somebody took the place");
        // A busy server and an old seat are worth another try until then.
        for failure in [
            LOST,
            Failure::Denied(Unavailable),
            Failure::Denied(Conflict),
        ] {
            let mut state = online();
            assert_eq!(state.interrupted(failure, Sample::now()), Some(FIRST));
            advance(FIRST).await;
            assert!(state.begin(Sample::now()));
            advance(LIMIT).await;
            assert_eq!(state.interrupted(failure, Sample::now()), None);
            assert_eq!(state.end(), VoiceEnd::Lost, "{failure:?}");
        }
    }

    #[tokio::test(start_paused = true)]
    async fn successive_attempts_share_a_deadline_even_if_ice_succeeds_late() {
        let mut state = Recovery::default();
        state.connected(Sample::now()).unwrap();
        for millis in [1500, 3000, 6000, 10000, 10000, 10000] {
            let delay = Duration::from_millis(millis);
            assert_eq!(state.interrupted(LOST, Sample::now()), Some(delay));
            assert!(!state.begin(Sample::now()));
            advance(delay).await;
            assert!(state.begin(Sample::now()));
        }
        let mut waiting = state;
        assert!(waiting.interrupted(LOST, Sample::now()).is_some());
        advance(Duration::from_secs(20)).await;
        assert!(state.connected(Sample::now()).is_err());
        assert!(!waiting.begin(Sample::now()));
        assert_eq!(
            (state.end(), waiting.end()),
            (VoiceEnd::Lost, VoiceEnd::Lost)
        );
    }

    #[tokio::test(start_paused = true)]
    async fn a_restored_call_gets_a_new_window_on_the_next_loss() {
        let mut state = Recovery::default();
        state.connected(Sample::now()).unwrap();
        for _ in 0..2 {
            assert_eq!(state.interrupted(LOST, Sample::now()), Some(FIRST));
            advance(Duration::from_secs(50)).await;
            assert!(state.begin(Sample::now()));
            state.connected(Sample::now()).unwrap();
            assert!(state.budget().is_none());
        }
    }
}
