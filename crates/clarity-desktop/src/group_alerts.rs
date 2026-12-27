//! A separate read-only subscription outlives the Groups screen.
//! The first snapshot sets a baseline. Never request message bodies.
use super::{GroupSession, Reply, channel_notifications::channels, group_config};
use clarity_identity::{GroupAlerts, Store};
use clarity_protocol::{GroupCommand, GroupReply, GroupSnapshot, NotificationMode};
use std::{
    collections::HashMap,
    time::{Duration, Instant},
};
use tokio::{runtime::Handle, sync::oneshot};

pub(super) struct Activity {
    mode: NotificationMode,
    pub(super) count: u32,
    revision: Option<u32>,
}

impl Activity {
    fn advanced(&self, previous: &Self) -> bool {
        self.mode == previous.mode
            && self.count > 0
            && (self.count > previous.count
                || matches!((previous.revision, self.revision), (Some(old), Some(new)) if new > old))
    }
}

type Counts = HashMap<(String, String), Activity>;

fn counts(groups: &[GroupSnapshot]) -> Counts {
    channels(groups)
        .filter_map(|(g, c)| {
            let mode = c.notification_mode?;
            let count = match mode {
                NotificationMode::All => c.unread?,
                NotificationMode::Mentions => c.mentions?,
                NotificationMode::Muted => return None,
            };
            Some((
                (g.id.clone(), c.id.clone()),
                Activity {
                    mode,
                    count,
                    revision: c.alert_revision,
                },
            ))
        })
        .collect()
}

/// Dormant starts a socket on opt-in. Opening owns one List receiver.
/// Conflict enters Standby on the same socket while another device owns
/// alerts. From Opening or Standby the first snapshot enters Following
/// silently. Standby consumes the preserved promotion snapshot before
/// checking the latest update in the same frame, even after a delay.
/// A socket that closed still delivers its last snapshots before Backoff.
/// Subsequent snapshots replace all counts and emit at most
/// one alert on a same-mode increase in count or alert revision with
/// matching unread activity. The conversation being read in the focused
/// window and locally muted groups never alert. Their counts still replace
/// the old ones, so unmuting cannot replay them.
/// Older servers supply counts alone.
/// An authorization denial during List enters Denied until disabled or
/// rebound. Other failure retires the session and waits 30 seconds in Backoff. Quiet,
/// opt-out or a binding change drops the entire subscription. Each socket
/// owns its updates, so retired callbacks can only repaint. No terminal state.
#[derive(Default)]
pub(super) enum Monitor<S = GroupSession> {
    #[default]
    Dormant,
    Opening(S, oneshot::Receiver<Reply>),
    Standby(S),
    Following(S, Counts),
    Backoff(Instant),
    Denied,
}

impl<S> Monitor<S> {
    fn due(&mut self, mode: GroupAlerts, now: Instant) -> bool {
        if mode != GroupAlerts::Enabled {
            *self = Self::Dormant;
            return false;
        }
        matches!(self, Self::Dormant) || matches!(self, Self::Backoff(at) if now >= *at)
    }

    fn open(&mut self, session: S, rx: oneshot::Receiver<Reply>) {
        *self = Self::Opening(session, rx);
    }

    fn fail(&mut self, now: Instant) {
        *self = Self::Backoff(now + Duration::from_secs(30));
    }

    fn initial(&mut self, result: Reply, now: Instant) {
        if !matches!(self, Self::Opening(..)) {
            return;
        }
        match result {
            Ok(GroupReply::Snapshot { groups }) => {
                self.observe(&groups, |_, _| false);
            }
            Err(clarity_protocol::GroupError::Conflict) => {
                if let Self::Opening(s, _) = std::mem::take(self) {
                    *self = Self::Standby(s);
                }
            }
            Err(clarity_protocol::GroupError::Forbidden) => *self = Self::Denied,
            _ => self.fail(now),
        }
    }

    /// Apply what the socket delivered. Read `closed` before taking the
    /// snapshots, so nothing can arrive in between and be dropped.
    fn receive(
        &mut self,
        baseline: Option<Vec<GroupSnapshot>>,
        latest: Option<Vec<GroupSnapshot>>,
        allows: impl Fn(&str, &str) -> bool,
        closed: bool,
        now: Instant,
    ) -> bool {
        if let Some(groups) = baseline
            && matches!(self, Self::Standby(_))
        {
            self.observe(&groups, |_, _| false);
        }
        let alert = match latest {
            Some(groups) if matches!(self, Self::Following(..)) => self.observe(&groups, allows),
            _ => false,
        };
        if closed && matches!(self, Self::Standby(_) | Self::Following(..)) {
            self.fail(now);
        }
        alert
    }

    /// Why this device is quiet although alerts are on.
    pub(super) fn trouble(&self) -> Option<&'static str> {
        match self {
            Self::Dormant | Self::Opening(..) | Self::Following(..) => None,
            Self::Standby(..) => Some(
                "Your other computer notifies you now. This one takes over when Clarity Share \
                 closes there.",
            ),
            Self::Backoff(_) => Some("The connection for notifications dropped. Trying again…"),
            Self::Denied => Some(
                "The server refused notifications for this device. Check that you still have \
                 access, then turn New messages off and on again.",
            ),
        }
    }

    fn observe(&mut self, groups: &[GroupSnapshot], allows: impl Fn(&str, &str) -> bool) -> bool {
        match std::mem::take(self) {
            Self::Opening(s, _) | Self::Standby(s) => {
                *self = Self::Following(s, counts(groups));
                false
            }
            Self::Following(s, old) => {
                let next = counts(groups);
                let alert = next.iter().any(|(key, activity)| {
                    allows(&key.0, &key.1)
                        && old.get(key).is_some_and(|prior| activity.advanced(prior))
                });
                *self = Self::Following(s, next);
                alert
            }
            other => {
                *self = other;
                false
            }
        }
    }
}

impl Monitor {
    pub(super) fn poll(
        &mut self,
        ctx: &egui::Context,
        store: &Store,
        rt: &Handle,
        primary: Option<[u8; 32]>,
        allows: impl Fn(&str, &str) -> bool,
    ) -> bool {
        let now = Instant::now();
        if self.due(store.settings.group_alerts, now) {
            let Some(config) = group_config(store) else {
                return false;
            };
            let wake = ctx.clone();
            let session =
                GroupSession::start_alerts(rt, config, primary, move || wake.request_repaint());
            let (tx, rx) = oneshot::channel();
            if session.submit(GroupCommand::List, tx).is_ok() {
                self.open(session, rx);
            } else {
                self.fail(now);
            }
        }
        if let Self::Opening(_, rx) = self {
            match rx.try_recv() {
                Ok(reply) => self.initial(reply, now),
                Err(oneshot::error::TryRecvError::Empty) => {}
                _ => self.fail(now),
            }
        }
        let alert = match self {
            Self::Standby(session) => {
                let closed = session.is_closed();
                let baseline = session.take_promotion();
                // Without a promotion the roster must wait for its baseline.
                let latest = baseline.as_ref().and_then(|_| session.take_roster());
                self.receive(baseline, latest, allows, closed, now)
            }
            Self::Following(session, _) => {
                let closed = session.is_closed();
                let latest = session.take_roster();
                self.receive(None, latest, allows, closed, now)
            }
            _ => false,
        };
        if let Self::Backoff(at) = self {
            ctx.request_repaint_after(at.saturating_duration_since(now));
        }
        alert
    }
}

#[cfg(test)]
mod tests {
    use super::super::channel_notifications::tests::group;
    use super::*;

    #[test]
    fn standby_takes_over_without_replaying_unread_activity() {
        let mut m = Monitor::default();
        let now = Instant::now();
        m.open((), oneshot::channel().1);
        m.initial(Err(clarity_protocol::GroupError::Conflict), now);
        assert!(matches!(m, Monitor::Standby(())));
        assert!(!m.due(GroupAlerts::Enabled, now + Duration::from_secs(60)));
        let mut g = group();
        g.channels[0].notification_mode = Some(NotificationMode::All);
        g.channels[0].unread = Some(3);
        assert!(!m.observe(std::slice::from_ref(&g), |_, _| true));
        assert!(matches!(m, Monitor::Following(..)));
        g.channels[0].unread = Some(4);
        assert!(m.observe(&[g], |_, _| true));
        let mut m = Monitor::Standby(());
        assert!(!m.due(GroupAlerts::Quiet, now));
        assert!(matches!(m, Monitor::Dormant));
        let mut m = Monitor::Standby(());
        m.fail(now);
        assert!(matches!(m, Monitor::Backoff(_)));
    }

    #[test]
    fn a_closed_socket_still_delivers_its_last_snapshots() {
        let now = Instant::now();
        let roster = |unread| {
            let mut g = group();
            g.channels[0].notification_mode = Some(NotificationMode::All);
            g.channels[0].unread = Some(unread);
            vec![g]
        };
        let mut m = Monitor::Following((), counts(&roster(1)));
        assert!(m.receive(None, Some(roster(2)), |_, _| true, true, now));
        assert!(matches!(m, Monitor::Backoff(_)));
        assert!(!m.receive(None, Some(roster(3)), |_, _| true, true, now));
        let mut m = Monitor::Standby(());
        assert!(m.receive(Some(roster(1)), Some(roster(2)), |_, _| true, true, now));
        assert!(matches!(m, Monitor::Backoff(_)));
        let mut m = Monitor::Standby(());
        assert!(!m.receive(None, None, |_, _| true, false, now));
        assert!(matches!(m, Monitor::Standby(())));
        assert!(!m.receive(None, None, |_, _| true, true, now));
        assert!(matches!(m, Monitor::Backoff(_)));
    }

    #[test]
    fn a_muted_group_advances_silently_without_suppressing_another_group_or_replaying() {
        let mut m = Monitor::Standby(());
        let mut groups = [group(), group()];
        groups[1].id = "other".into();
        let mut rules = clarity_identity::NotificationRules::default();
        // Both groups deliberately have the same channel ID.
        let mut update = |first, second, muted| {
            rules.set_muted("server", "me", "g", None, muted);
            for (g, count) in groups.iter_mut().zip([first, second]) {
                g.channels[0].unread = Some(count);
                g.channels[0].alert_revision = Some(count);
            }
            m.observe(&groups, |g, _| !rules.muted("server", "me", g, None))
        };
        assert!(!update(8, 1, false));
        assert!(!update(9, 1, true));
        assert!(update(10, 2, true));
        assert!(!update(10, 2, false));
        assert!(update(11, 2, false));
    }

    #[test]
    fn the_conversation_being_read_never_alerts() {
        let mut m = Monitor::default();
        m.open((), oneshot::channel().1);
        let mut g = group();
        g.channels[0].notification_mode = Some(NotificationMode::All);
        let (id, channel) = (g.id.clone(), g.channels[0].id.clone());
        let mut update = |count, reading: Option<(&str, &str)>| {
            g.channels[0].unread = Some(count);
            m.observe(std::slice::from_ref(&g), |g, c| reading != Some((g, c)))
        };
        assert!(!update(0, None));
        assert!(!update(1, Some((&id, &channel))));
        // It was counted, so leaving the conversation does not replay it.
        assert!(!update(1, None));
        assert!(update(2, Some((&id, "another"))));
        assert!(update(3, None));
    }

    #[test]
    fn denied_list_stops_retries_until_an_explicit_restart() {
        let mut m = Monitor::default();
        let now = Instant::now();
        m.open((), oneshot::channel().1);
        m.initial(Err(clarity_protocol::GroupError::Forbidden), now);
        assert!(matches!(m, Monitor::Denied));
        assert!(!m.due(GroupAlerts::Enabled, now + Duration::from_secs(60)));
        assert!(!m.due(GroupAlerts::Off, now));
        assert!(m.due(GroupAlerts::Enabled, now));
        m.open((), oneshot::channel().1);
        m.initial(Err(clarity_protocol::GroupError::Unavailable), now);
        assert!(matches!(m, Monitor::Backoff(_)));
        m.open((), oneshot::channel().1);
        m.initial(
            Ok(GroupReply::Snapshot {
                groups: vec![group()],
            }),
            now,
        );
        assert!(matches!(m, Monitor::Following(..)));
    }

    #[test]
    fn quiet_and_disconnect_retire_pending_results_and_reconnect_silently() {
        let mut m = Monitor::<()>::default();
        let time = Instant::now();
        assert!(!m.due(GroupAlerts::Off, time));
        assert!(m.due(GroupAlerts::Enabled, time));
        let (tx, rx) = oneshot::channel();
        m.open((), rx);
        assert!(!m.due(GroupAlerts::Enabled, time));
        assert!(!m.due(GroupAlerts::Quiet, time));
        assert!(tx.is_closed());
        assert!(!m.observe(&[group()], |_, _| true));
        assert!(m.due(GroupAlerts::Enabled, time));
        m.open((), oneshot::channel().1);
        m.fail(time);
        assert!(!m.due(GroupAlerts::Enabled, time));
        assert!(!m.observe(&[group()], |_, _| true));
        assert!(m.due(GroupAlerts::Enabled, time + Duration::from_secs(30)));
        m.open((), oneshot::channel().1);
        assert!(!m.observe(&[group()], |_, _| true));
        assert!(!m.due(GroupAlerts::Enabled, time));
        m.fail(time);
        assert!(!m.due(GroupAlerts::Off, time));
        assert!(matches!(m, Monitor::Dormant));
    }

    #[test]
    fn fresh_posts_survive_capped_counts_and_coalesced_reads_without_replay() {
        let mut m = Monitor::default();
        m.open((), oneshot::channel().1);
        let mut g = group();
        let mut update = |count, revision| {
            let channel = &mut g.channels[0];
            channel.notification_mode = Some(NotificationMode::All);
            channel.unread = Some(count);
            channel.alert_revision = revision;
            m.observe(std::slice::from_ref(&g), |_, _| true)
        };
        assert!(!update(100, Some(0)));
        assert!(update(100, Some(1)));
        assert!(!update(100, Some(1)));
        assert!(update(1, Some(2)));
        assert!(update(1, Some(3)));
        assert!(!update(0, Some(4)));
        assert!(update(1, Some(5)));
        assert!(!update(1, None));
        assert!(!update(1, Some(6)));
    }

    #[test]
    fn only_fresh_matching_increases_alert_and_reads_reset_the_baseline() {
        use NotificationMode::*;
        let mut m = Monitor::default();
        m.open((), oneshot::channel().1);
        let mut g = group();
        let mut update = |mode, unread, mentions| {
            g.channels[0].notification_mode = Some(mode);
            g.channels[0].unread = Some(unread);
            g.channels[0].mentions = Some(mentions);
            m.observe(std::slice::from_ref(&g), |_, _| true)
        };
        assert!(!update(All, 3, 0));
        assert!(update(All, 4, 0));
        assert!(!update(All, 4, 0));
        assert!(!update(All, 0, 0));
        assert!(update(All, 1, 0));
        assert!(!update(Muted, 2, 1));
        assert!(!update(Muted, 3, 2));
        assert!(!update(Mentions, 3, 2));
        assert!(!update(Mentions, 4, 2));
        assert!(update(Mentions, 5, 3));
        assert!(!update(All, 5, 3));
        assert!(!m.observe(&[], |_, _| true));
        assert!(!m.observe(&[group()], |_, _| true));
        assert!(!m.due(GroupAlerts::Quiet, Instant::now()));
        assert!(matches!(m, Monitor::Dormant));
    }
}
