//! Renew TURN credentials for later peer joins and retries. Existing ICE
//! sessions keep running while the group server rechecks membership.
use super::*;
use clarity_protocol::GroupError;
use tokio::time::{sleep_until, timeout_at};

type Reply = std::result::Result<GroupReply, GroupError>;

/// Scheduled waits until the server-relative refresh time. Waiting owns
/// one reply through unrelated media and signaling events. Success installs
/// the new credentials and schedule, timeout or transient refusal schedules
/// a retry. A fresh capture grant replaces either state, dropping the old
/// receiver so a late reply cannot undo it. Denial or call end retires both.
pub(super) enum Renewal {
    Scheduled(Instant),
    Waiting {
        reply: oneshot::Receiver<Reply>,
        deadline: Instant,
    },
}

impl Renewal {
    fn request(&mut self, reply: oneshot::Receiver<Reply>, now: Instant) {
        if matches!(self, Self::Scheduled(at) if now >= *at) {
            *self = Self::Waiting {
                reply,
                deadline: now + WAIT,
            };
        }
    }

    pub fn apply(
        &mut self,
        current: &mut IceConfiguration,
        fresh: Option<(IceConfiguration, Instant)>,
        now: Instant,
    ) {
        if !matches!(self, Self::Waiting { .. }) {
            return;
        }
        *self = Self::Scheduled(if let Some((ice, at)) = fresh {
            *current = ice;
            at
        } else {
            now + crate::signaling::ice_refresh_retry()
        });
    }

    pub async fn next(
        &mut self,
        groups: &GroupSession,
    ) -> Result<Option<(IceConfiguration, Instant)>> {
        if let Self::Scheduled(at) = self {
            sleep_until(*at).await;
            let (tx, rx) = oneshot::channel();
            self.request(rx, Instant::now());
            if groups.submit(GroupCommand::RefreshVoice, tx).is_err() {
                return Ok(None);
            }
        }
        let Self::Waiting { reply, deadline } = self else {
            return Err(INVALID);
        };
        match timeout_at(*deadline, reply).await {
            Ok(Ok(answer)) => renewed(answer),
            _ => Ok(None),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ice(expiry: &str) -> IceConfiguration {
        IceConfiguration {
            ice_servers: vec![],
            expires_at: expiry.into(),
        }
    }

    #[test]
    fn credentials_for_later_peers_survive_busy_replies_and_rotate_once() {
        let now = Instant::now();
        let mut state = Renewal::Scheduled(now);
        let mut current = ice("old");
        state.request(oneshot::channel().1, now - Duration::from_secs(1));
        assert!(matches!(state, Renewal::Scheduled(_)));
        let (reply, rx) = oneshot::channel();
        state.request(rx, now);
        state.request(oneshot::channel().1, now);
        assert!(!reply.is_closed());
        assert!(matches!(state, Renewal::Waiting { deadline, .. } if deadline == now + WAIT));
        state.apply(&mut current, None, now);
        assert!(reply.is_closed());
        assert_eq!(current, ice("old"));
        let retry = now + crate::signaling::ice_refresh_retry();
        assert!(matches!(state, Renewal::Scheduled(at) if at == retry));
        state.request(oneshot::channel().1, retry);
        let later = retry + WAIT;
        state.apply(&mut current, Some((ice("new"), later)), retry);
        assert!(matches!(state, Renewal::Scheduled(at) if at == later));
        assert_eq!(current, ice("new"));
    }

    #[test]
    fn capture_replaces_a_pending_renewal_and_ignores_its_late_reply() {
        let now = Instant::now();
        let mut state = Renewal::Scheduled(now);
        let (reply, rx) = oneshot::channel();
        state.request(rx, now);
        let mut current = ice("capture");
        state = Renewal::Scheduled(now + WAIT);
        assert!(reply.is_closed());
        state.apply(&mut current, Some((ice("late"), now)), now);
        assert_eq!(current, ice("capture"));
        assert!(matches!(state, Renewal::Scheduled(at) if at == now + WAIT));
    }
}
