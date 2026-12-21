//! Retry only established voice sessions. Media and commands never survive
//! transport loss. The UI drops the owning task to cancel the entire loop.
use super::*;
use crate::session_guard::Sample;

const LIMIT: Duration = Duration::from_secs(60);
const FIRST: Duration = Duration::from_millis(1500);

#[derive(Debug, Copy, Clone, PartialEq, Eq)]
pub(super) enum Failure {
    Audio,
    Transport,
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
            Self::Stop(reason) => reason,
        }
    }

    pub(super) fn admission(error: clarity_protocol::GroupError) -> Self {
        use clarity_protocol::GroupError::*;
        match error {
            Unavailable | Conflict | RateLimited => Self::Transport,
            _ => Self::Stop("voice admission denied"),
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
/// enters terminal Ended. Dropping the owning task cancels all timers.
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
    Ended,
}

impl Recovery {
    pub(super) fn connected(&mut self, now: Sample) -> Result<()> {
        match *self {
            Self::Joining => (),
            Self::Attempting(window) if !window.remaining(now).is_zero() => (),
            _ => {
                *self = Self::Ended;
                return Err(Failure::Stop("voice recovery expired"));
            }
        }
        *self = Self::Online;
        Ok(())
    }

    pub(super) fn interrupted(&mut self, failure: Failure, now: Sample) -> Option<Duration> {
        let window = match (*self, failure) {
            (Self::Online, Failure::Transport) => Window {
                start: now,
                backoff: FIRST,
            },
            (Self::Attempting(window), Failure::Transport) if !window.remaining(now).is_zero() => {
                Window {
                    start: window.start,
                    backoff: (window.backoff * 2).min(Duration::from_secs(10)),
                }
            }
            _ => {
                *self = Self::Ended;
                return None;
            }
        };
        *self = Self::Waiting { window, since: now };
        Some(window.backoff.min(window.remaining(now)))
    }

    pub(super) fn begin(&mut self, now: Sample) -> bool {
        if let Self::Waiting { window, since } = *self {
            if window.remaining(now).is_zero() {
                *self = Self::Ended;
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
        let denied = Failure::admission(clarity_protocol::GroupError::Forbidden);
        assert_eq!(state.interrupted(denied, Sample::now()), None);
        assert!(matches!(state, Recovery::Ended));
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
        assert!(matches!(waiting, Recovery::Ended));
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
