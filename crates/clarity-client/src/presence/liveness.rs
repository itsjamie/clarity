//! Notice a connection that died without closing, for example across sleep.
use super::Socket;
use futures_util::SinkExt;
use std::time::Duration;
use tokio::time::{Instant, Interval, MissedTickBehavior, interval_at, timeout};
use tokio_tungstenite::tungstenite::Message;

const CHECK: Duration = Duration::from_secs(30);

/// Heard means a frame arrived since the last check. A check then sends one
/// ping and enters Asked. Any frame returns to Heard. A check that finds
/// Asked reports the connection lost, and the owner retires it. The client
/// asks because it does not know the server's own ping interval.
#[derive(Debug, Default, PartialEq, Eq)]
enum Liveness {
    #[default]
    Heard,
    Asked,
}

impl Liveness {
    /// True asks for a ping. False means the last one went unanswered.
    fn check(&mut self) -> bool {
        std::mem::replace(self, Self::Asked) == Self::Heard
    }

    fn heard(&mut self) {
        *self = Self::Heard;
    }
}

pub(super) struct Pulse {
    state: Liveness,
    timer: Interval,
}

impl Pulse {
    pub(super) fn new() -> Self {
        let mut timer = interval_at(Instant::now() + CHECK, CHECK);
        timer.set_missed_tick_behavior(MissedTickBehavior::Delay);
        Self {
            state: Liveness::default(),
            timer,
        }
    }

    pub(super) fn heard(&mut self) {
        self.state.heard();
    }

    pub(super) async fn due(&mut self) {
        self.timer.tick().await;
    }

    /// Call when due. False means the connection is lost.
    pub(super) async fn check(&mut self, socket: &mut Socket) -> bool {
        self.state.check()
            && matches!(
                timeout(CHECK, socket.send(Message::Ping(Vec::new().into()))).await,
                Ok(Ok(()))
            )
    }
}

#[test]
fn a_silent_connection_is_lost_after_one_unanswered_ping() {
    let mut state = Liveness::default();
    for _ in 0..3 {
        assert!(state.check());
        state.heard();
    }
    assert!(state.check());
    assert_eq!(state, Liveness::Asked);
    assert!(!state.check());
}
