//! Local room deadlines shared by both native media loops.
use std::time::{Duration, SystemTime};

use clarity_protocol::ServerMessage;
use tokio::time::Instant;

use crate::signaling::{SignalingEvent, SignalingState};

const GRACE: Duration = Duration::from_secs(60);
// Some platforms pause the monotonic clock across suspend. Recheck wall
// elapsed time after waking, even when there are no signaling events.
const RECHECK: Duration = Duration::from_secs(1);

#[derive(Clone, Copy)]
pub(crate) struct Sample {
    monotonic: Instant,
    wall: SystemTime,
}

impl Sample {
    pub(crate) fn now() -> Self {
        Self {
            monotonic: Instant::now(),
            wall: SystemTime::now(),
        }
    }

    pub(crate) fn elapsed(self, now: Self) -> Duration {
        now.monotonic
            .saturating_duration_since(self.monotonic)
            .max(now.wall.duration_since(self.wall).unwrap_or_default())
    }
}

#[derive(Clone, Copy)]
struct Deadline {
    start: Sample,
    duration: Duration,
}

impl Deadline {
    fn left(self, now: Sample) -> Duration {
        self.duration.saturating_sub(self.start.elapsed(now))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum End {
    Expired,
    Unreachable,
}

/// Joining has a single grace period. Authentication starts Active with
/// the server's remaining room lifetime. Loss enters Recovering once per
/// episode. Retries cannot postpone its deadline, and only successful
/// authentication restores Active. Snapshots may shorten room life but
/// cannot extend it. Expiry and grace exhaustion are terminal, even if
/// successful authentication was queued when the client woke.
pub(crate) struct SessionGuard(Phase);

enum Phase {
    Joining(Deadline),
    Active(Deadline),
    Recovering { room: Deadline, grace: Deadline },
    Ended(End),
}

enum Input {
    Check,
    Lost,
    Authenticated(Duration),
    Snapshot(Duration),
}

impl SessionGuard {
    pub(crate) fn new() -> Self {
        Self::joining(Sample::now())
    }

    fn joining(start: Sample) -> Self {
        Self(Phase::Joining(Deadline {
            start,
            duration: GRACE,
        }))
    }

    pub(crate) fn check(&mut self) -> Result<Duration, End> {
        self.step(Input::Check, Sample::now())
    }

    pub(crate) fn observe(&mut self, event: &SignalingEvent) -> Result<Duration, End> {
        let input = match event {
            SignalingEvent::State(SignalingState::Reconnecting) => Input::Lost,
            SignalingEvent::Message(message) => match message.as_ref() {
                ServerMessage::AuthSucceeded { snapshot, .. } => {
                    Input::Authenticated(Duration::from_secs(snapshot.expires_in_seconds))
                }
                ServerMessage::RoomSnapshot { snapshot, .. } => {
                    Input::Snapshot(Duration::from_secs(snapshot.expires_in_seconds))
                }
                _ => Input::Check,
            },
            _ => Input::Check,
        };
        self.step(input, Sample::now())
    }

    fn step(&mut self, input: Input, now: Sample) -> Result<Duration, End> {
        self.remaining(now)?;
        match (&mut self.0, input) {
            (Phase::Active(room), Input::Lost) => {
                self.0 = Phase::Recovering {
                    room: *room,
                    grace: Deadline {
                        start: now,
                        duration: GRACE,
                    },
                };
            }
            (Phase::Joining(_), Input::Authenticated(duration)) => {
                self.0 = Phase::Active(Deadline {
                    start: now,
                    duration,
                });
            }
            (
                Phase::Active(room) | Phase::Recovering { room, .. },
                Input::Authenticated(duration),
            ) => {
                if duration < room.left(now) {
                    *room = Deadline {
                        start: now,
                        duration,
                    };
                }
                self.0 = Phase::Active(*room);
            }
            (Phase::Active(room) | Phase::Recovering { room, .. }, Input::Snapshot(duration))
                if duration < room.left(now) =>
            {
                *room = Deadline {
                    start: now,
                    duration,
                };
            }
            _ => {}
        }
        self.remaining(now)
    }

    fn remaining(&mut self, now: Sample) -> Result<Duration, End> {
        let end = match &self.0 {
            Phase::Ended(end) => return Err(*end),
            Phase::Joining(grace) => grace.left(now),
            Phase::Active(room) | Phase::Recovering { room, .. } if room.left(now).is_zero() => {
                self.0 = Phase::Ended(End::Expired);
                return Err(End::Expired);
            }
            Phase::Active(room) => room.left(now),
            Phase::Recovering { room, grace } => room.left(now).min(grace.left(now)),
        };
        if end.is_zero() {
            self.0 = Phase::Ended(End::Unreachable);
            return Err(End::Unreachable);
        }
        Ok(end.min(RECHECK))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    impl Sample {
        fn after(self, seconds: u64) -> Self {
            let elapsed = Duration::from_secs(seconds);
            Self {
                monotonic: self.monotonic + elapsed,
                wall: self.wall + elapsed,
            }
        }
    }

    #[test]
    fn repeated_dials_do_not_extend_initial_grace() {
        let now = Sample::now();
        let mut guard = SessionGuard::joining(now);
        guard.step(Input::Lost, now.after(40)).unwrap();
        assert_eq!(
            guard.step(Input::Authenticated(GRACE), now.after(60)),
            Err(End::Unreachable)
        );
    }

    #[test]
    fn recovery_must_authenticate_before_its_original_deadline() {
        let now = Sample::now();
        let mut guard = SessionGuard::joining(now);
        guard.step(Input::Authenticated(GRACE * 5), now).unwrap();
        guard.step(Input::Lost, now.after(5)).unwrap();
        guard
            .step(Input::Authenticated(GRACE * 5), now.after(64))
            .unwrap();
        guard.step(Input::Lost, now.after(70)).unwrap();
        guard.step(Input::Lost, now.after(120)).unwrap();
        assert_eq!(
            guard.step(Input::Authenticated(GRACE), now.after(130)),
            Err(End::Unreachable)
        );
        assert_eq!(
            guard.step(Input::Check, now.after(131)),
            Err(End::Unreachable)
        );
    }

    #[test]
    fn resumed_room_cannot_outlive_shorter_snapshot_during_an_outage() {
        let now = Sample::now();
        let mut guard = SessionGuard::joining(now);
        guard.step(Input::Authenticated(GRACE * 3), now).unwrap();
        guard.step(Input::Snapshot(GRACE), now.after(1)).unwrap();
        guard.step(Input::Lost, now.after(30)).unwrap();
        guard
            .step(Input::Authenticated(GRACE), now.after(40))
            .unwrap();
        guard.step(Input::Snapshot(GRACE), now.after(41)).unwrap();
        guard.step(Input::Lost, now.after(45)).unwrap();
        assert_eq!(guard.step(Input::Check, now.after(61)), Err(End::Expired));
    }

    #[test]
    fn suspend_and_wall_clock_rollback_cannot_hide_expiry() {
        let now = Sample::now();
        for wake in [
            Sample {
                wall: now.wall + GRACE,
                ..now
            },
            Sample {
                wall: now.wall - GRACE,
                ..now.after(60)
            },
        ] {
            let mut guard = SessionGuard::joining(now);
            guard.step(Input::Authenticated(GRACE), now).unwrap();
            assert_eq!(guard.step(Input::Check, wake), Err(End::Expired));
        }
    }
}
