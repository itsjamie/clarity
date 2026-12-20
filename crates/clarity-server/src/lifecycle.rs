use std::sync::Arc;
use tokio::sync::{RwLock, RwLockReadGuard, watch};

/// Binding succeeds before Starting becomes Ready. Drain closes admission
/// but keeps existing signaling alive. Stopping is terminal, including when
/// shutdown arrives during startup. Repeated and stale requests are harmless.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Phase {
    Starting,
    Ready,
    Draining,
    Stopping,
}

impl Phase {
    fn next(self, request: Self) -> Self {
        match (self, request) {
            (Self::Starting, Self::Ready) | (Self::Ready, Self::Draining) | (_, Self::Stopping) => {
                request
            }
            _ => self,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Starting => "starting",
            Self::Ready => "ready",
            Self::Draining => "draining",
            Self::Stopping => "stopping",
        }
    }
}

#[derive(Clone)]
pub struct Lifecycle {
    phase: watch::Sender<Phase>,
    admission: Arc<RwLock<()>>,
}

impl Lifecycle {
    pub(crate) fn new() -> Self {
        Self {
            phase: watch::channel(Phase::Starting).0,
            admission: Arc::default(),
        }
    }
    pub fn phase(&self) -> Phase {
        *self.phase.borrow()
    }
    fn advance(&self, request: Phase) {
        self.phase.send_modify(|phase| *phase = phase.next(request));
    }
    pub fn ready(&self) {
        self.advance(Phase::Ready);
    }
    pub async fn drain(&self) {
        // Wait for already admitted requests to publish their actors before
        // checking whether the registry is empty.
        let _exclusive = self.admission.write().await;
        self.advance(Phase::Draining);
    }
    pub fn stop(&self) {
        self.advance(Phase::Stopping);
    }
    pub async fn stopping(&self) {
        let mut receiver = self.phase.subscribe();
        let _ = receiver.wait_for(|phase| *phase == Phase::Stopping).await;
    }
    pub(crate) async fn admit(&self) -> Option<RwLockReadGuard<'_, ()>> {
        let guard = self.admission.read().await;
        (self.phase() == Phase::Ready).then_some(guard)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_forward_transitions_are_allowed() {
        use Phase::*;
        for phase in [Starting, Ready, Draining, Stopping] {
            assert_eq!(phase.next(Stopping), Stopping);
            assert_eq!(phase.next(Starting), phase);
            assert_eq!(
                phase.next(Ready),
                if phase == Starting { Ready } else { phase }
            );
            assert_eq!(
                phase.next(Draining),
                if phase == Ready { Draining } else { phase }
            );
        }
    }
    #[tokio::test]
    async fn draining_fences_inflight_creations_and_wakes_late_subscribers() {
        let gate = Lifecycle::new();
        assert!(gate.admit().await.is_none());
        gate.ready();
        let guard = gate.admit().await.unwrap();
        let mut drain = std::pin::pin!(gate.drain());
        assert!(futures_util::poll!(&mut drain).is_pending());
        drop(guard);
        drain.await;
        assert!(gate.admit().await.is_none());
        gate.stop();
        gate.stopping().await;
    }
}
