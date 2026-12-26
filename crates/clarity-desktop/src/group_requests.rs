//! The connection that carries the roster, and the one command line on it.
//! Both are pure. `Groups::drive` owns the socket and does what they ask.
use super::Reply;
use clarity_protocol::{GroupCommand, GroupError, GroupReply};
use std::{
    collections::VecDeque,
    time::{Duration, Instant},
};
use tokio::sync::oneshot::{Receiver, error::TryRecvError};

/// Pushes usually arrive first. This read covers one that got lost.
const REFRESH: Duration = Duration::from_secs(30);

/// Why there is no connection.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Trouble {
    /// No answer, or the connection broke.
    Unreachable,
    /// The server answered that it has no groups.
    NotEnabled,
    /// The server answered that this device has no access.
    Refused,
}

/// The tries that failed in a row, and why the last one did.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Failed {
    tries: u32,
    why: Trouble,
}

/// One signed-in socket: the roster's, or an open conversation's.
///
/// ```text
/// Idle     --drive-->                       Up        connect
/// Idle     --the address is unusable-->     Unusable
/// Up       --closed-->                      Down      waits 1, 2, 4, 8, 16, then 30 seconds
///                                                    and keeps why, until the server answers
/// Down     --another connection works-->    Down      the wait is over
/// Down     --wait over | the user asks-->   Up        connect again
/// Up       --the server answers, here or on another connection-->   Up
///                                                     the next wait starts at 1 second again
/// Up       --the list is refused-->         Refused   this device has no access
/// Refused  --the user asks-->               Up        connect again, and keep why, too
/// any      --server, identity or account--> Idle      the whole owner is replaced
/// ```
///
/// Each socket owns its replies and pushes, so nothing late from an old one
/// can reach a new one. No terminal state.
#[derive(Default)]
pub(super) enum Link<S> {
    #[default]
    Idle,
    Up {
        socket: S,
        failed: Option<Failed>,
    },
    Down {
        until: Instant,
        failed: Failed,
    },
    Refused,
    Unusable,
}

impl<S> Link<S> {
    pub(super) fn socket(&mut self) -> Option<&mut S> {
        match self {
            Self::Up { socket, .. } => Some(socket),
            _ => None,
        }
    }

    pub(super) fn is_up(&self) -> bool {
        matches!(self, Self::Up { .. })
    }

    /// Connect now? Something the user asked for never waits.
    pub(super) fn wanted(&self, asked: bool, now: Instant) -> bool {
        match self {
            Self::Idle => true,
            Self::Down { until, .. } => asked || now >= *until,
            Self::Refused => asked,
            Self::Up { .. } | Self::Unusable => false,
        }
    }

    /// When a lost connection is tried again.
    pub(super) fn wake(&self) -> Option<Instant> {
        match self {
            Self::Down { until, .. } => Some(*until),
            _ => None,
        }
    }

    pub(super) fn connect(&mut self, socket: S) {
        let failed = match self {
            Self::Down { failed, .. } => Some(*failed),
            Self::Refused => Some(Failed {
                tries: 0,
                why: Trouble::Refused,
            }),
            _ => None,
        };
        *self = Self::Up { socket, failed };
    }

    pub(super) fn closed(&mut self, why: Trouble, now: Instant) {
        if let Self::Up { failed, .. } = self {
            let tries = failed.map_or(0, |failed| failed.tries);
            let wait = Duration::from_secs((1 << tries.min(5)).min(30));
            *self = Self::Down {
                until: now + wait,
                failed: Failed {
                    tries: tries + 1,
                    why,
                },
            };
        }
    }

    /// The server can be reached again, so the wait is over. A try that is
    /// under way may have begun too early and still fail.
    pub(super) fn hurry(&mut self, now: Instant) {
        match self {
            Self::Down { until, .. } => *until = now,
            Self::Up {
                failed: Some(failed),
                ..
            } => failed.tries = 0,
            _ => {}
        }
    }

    pub(super) fn answered(&mut self) {
        if let Self::Up { failed, .. } = self {
            *failed = None;
        }
    }

    pub(super) fn refuse(&mut self) {
        *self = Self::Refused;
    }

    pub(super) fn unusable(&mut self) {
        if matches!(self, Self::Idle) {
            *self = Self::Unusable;
        }
    }

    /// What went wrong last, until the server answers again.
    pub(super) fn trouble(&self) -> Option<Trouble> {
        match self {
            Self::Down { failed, .. } => Some(failed.why),
            Self::Up { failed, .. } => failed.map(|failed| failed.why),
            Self::Refused => Some(Trouble::Refused),
            Self::Idle | Self::Unusable => None,
        }
    }

    /// It is lost, and comes back by itself.
    pub(super) fn retrying(&self) -> bool {
        matches!(
            self.trouble(),
            Some(Trouble::Unreachable | Trouble::NotEnabled)
        )
    }
}

/// What a screen shows where a command was started.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Task {
    Idle,
    /// Sent, or waiting its turn.
    Running,
    Failed(GroupError),
}

impl Task {
    pub fn running(self) -> bool {
        self == Self::Running
    }

    pub fn error(self) -> Option<GroupError> {
        match self {
            Self::Failed(error) => Some(error),
            Self::Idle | Self::Running => None,
        }
    }
}

/// Offering the same command again makes sense only when the server never
/// decided against it.
pub fn worth_retrying(error: GroupError) -> bool {
    matches!(error, GroupError::Unavailable | GroupError::RateLimited)
}

/// A command and the page that asked. A reply that carries a secret or a
/// list is shown only while that page is still open, see `Private`.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Ask {
    pub(super) command: GroupCommand,
    pub(super) ticket: u64,
    /// The page asks now and then, so nobody hears when it doesn't work.
    pub(super) quiet: bool,
}

enum Flight {
    Idle,
    Timed(Receiver<Reply>),
    Asked(Ask, Receiver<Reply>),
}

/// The server answers one command at a time.
///
/// ```text
/// Idle     --a command waits-->        Asked     commands go out in the order they were chosen
/// Idle     --the list is due-->        Timed     a roster read nobody asked for
/// Asked    --accepted-->               Idle
/// Asked    --refused | lost-->         Idle      and `failed` keeps it with the reason
/// Timed    --answered-->               Idle
/// Timed    --busy server-->            Idle      nobody asked, so nothing is reported
/// Timed    --refused | nonsense-->     Idle      reported like a refresh the user asked for
/// Asked    --quiet, and refused | lost-->  Idle  nobody asked, so nothing is reported
/// any      --connection lost-->        Idle      the list is due at once
/// any      --access refused-->         Idle      waiting commands are dropped
/// Idle     --no usable address-->      Idle      waiting commands fail
/// Idle     --the answer was unusable-->  Idle    its command fails after all
/// ```
///
/// A command that went out is never sent again by itself: the server may have
/// done it. One that was still waiting goes out on the next connection, unless
/// it is quiet. The same command is never waiting twice. A new command of the
/// user, a retry or `forget` clears the last failure. Each request owns its
/// receiver, so a late answer dies with it. The list is due 30 seconds after the
/// last one, and an answer without a list doesn't change that. No terminal state.
pub(super) struct Requests {
    flight: Flight,
    /// When to read the list again.
    due: Instant,
    waiting: VecDeque<Ask>,
    failed: Option<(Ask, GroupError)>,
}

impl Default for Requests {
    fn default() -> Self {
        Self {
            flight: Flight::Idle,
            due: Instant::now(),
            waiting: VecDeque::new(),
            failed: None,
        }
    }
}

/// An answer, and what it answers.
pub(super) enum Settled {
    Timed(Reply),
    Asked(Ask, Reply),
}

impl Requests {
    pub(super) fn ask(&mut self, ask: Ask) {
        if !ask.quiet {
            self.failed = None;
        }
        if !self.asks().any(|a| a.command == ask.command) {
            self.waiting.push_back(ask);
        }
    }

    /// Keeps why this failed, for whoever asked.
    fn fail(&mut self, ask: Ask, error: GroupError) {
        if !ask.quiet {
            self.failed = Some((ask, error));
        }
    }

    /// Everything the user asked for that has no answer yet.
    fn asks(&self) -> impl Iterator<Item = &Ask> {
        let sent = match &self.flight {
            Flight::Asked(ask, _) => Some(ask),
            _ => None,
        };
        sent.into_iter().chain(&self.waiting)
    }

    pub(super) fn running(&self) -> bool {
        !matches!(self.flight, Flight::Idle)
    }

    /// The command being answered.
    pub(super) fn sent(&self) -> Option<&GroupCommand> {
        match &self.flight {
            Flight::Asked(ask, _) => Some(&ask.command),
            _ => None,
        }
    }

    pub(super) fn asked(&self) -> bool {
        !self.waiting.is_empty()
    }

    pub(super) fn task(&self, same: impl Fn(&GroupCommand) -> bool) -> Task {
        if self.asks().any(|ask| same(&ask.command)) {
            return Task::Running;
        }
        match &self.failed {
            Some((ask, error)) if same(&ask.command) => Task::Failed(*error),
            _ => Task::Idle,
        }
    }

    /// Whether a page may ask this by itself: not while the same is on its way,
    /// and not again after it failed there. What failed for a page that closed
    /// says nothing about this one.
    pub(super) fn untried(&self, ask: &Ask) -> bool {
        let running = self.asks().any(|a| a.command == ask.command);
        !running && !matches!(&self.failed, Some((failed, _)) if failed == ask)
    }

    /// Hands back the failed command, to ask again.
    pub(super) fn retry(&mut self) -> Option<GroupCommand> {
        self.failed.take().map(|(ask, _)| ask.command)
    }

    pub(super) fn forget(&mut self) {
        self.failed = None;
    }

    /// Something can be sent now.
    pub(super) fn ready(&self, now: Instant) -> bool {
        !self.running() && (self.asked() || now >= self.due)
    }

    /// When the next timed read starts.
    pub(super) fn wake(&self) -> Option<Instant> {
        (!self.running()).then_some(self.due)
    }

    /// Takes the next request to send. Its answer arrives through `rx`.
    pub(super) fn start(&mut self, now: Instant, rx: Receiver<Reply>) -> Option<GroupCommand> {
        if !self.ready(now) {
            return None;
        }
        Some(match self.waiting.pop_front() {
            Some(ask) => {
                let command = ask.command.clone();
                self.flight = Flight::Asked(ask, rx);
                command
            }
            None => {
                self.flight = Flight::Timed(rx);
                GroupCommand::List
            }
        })
    }

    pub(super) fn poll(&mut self, now: Instant) -> Option<Settled> {
        let (Flight::Timed(rx) | Flight::Asked(_, rx)) = &mut self.flight else {
            return None;
        };
        let reply = match rx.try_recv() {
            Ok(reply) => reply,
            Err(TryRecvError::Closed) => Err(GroupError::Unavailable),
            Err(TryRecvError::Empty) => return None,
        };
        Some(self.finish(reply, now))
    }

    fn finish(&mut self, reply: Reply, now: Instant) -> Settled {
        use GroupReply::{InviteCreated, Snapshot};
        let list = |reply: Reply| match reply {
            Ok(Snapshot { .. }) | Err(_) => reply,
            // Never show the answer to some other question.
            Ok(_) => Err(GroupError::Invalid),
        };
        let timed = matches!(self.flight, Flight::Timed(_));
        if timed || matches!(reply, Ok(Snapshot { .. } | InviteCreated { .. })) {
            self.due = now + REFRESH;
        }
        match std::mem::replace(&mut self.flight, Flight::Idle) {
            Flight::Asked(ask, _) => {
                let reply = match ask.command {
                    GroupCommand::List => list(reply),
                    _ => reply,
                };
                if let Err(error) = &reply {
                    self.fail(ask.clone(), *error);
                }
                Settled::Asked(ask, reply)
            }
            _ => {
                let reply = list(reply);
                if let Err(error) = &reply
                    && !worth_retrying(*error)
                {
                    let ask = Ask {
                        command: GroupCommand::List,
                        ticket: 0,
                        quiet: false,
                    };
                    self.fail(ask, *error);
                }
                Settled::Timed(reply)
            }
        }
    }

    /// Read the roster on the next frame instead of in 30 seconds.
    pub(super) fn read_soon(&mut self, now: Instant) {
        self.due = now;
    }

    /// The connection is gone, and with it any answer.
    pub(super) fn lost(&mut self, now: Instant) {
        self.waiting.retain(|ask| !ask.quiet);
        self.due = now;
        if let Flight::Asked(ask, _) = std::mem::replace(&mut self.flight, Flight::Idle) {
            self.fail(ask, GroupError::Unavailable);
        }
    }

    /// Access is gone. Nothing that waits can succeed.
    pub(super) fn refused(&mut self) {
        self.waiting.clear();
    }

    /// There is no server to send to, so nobody waits for one.
    pub(super) fn unreachable(&mut self) {
        let waiting = std::mem::take(&mut self.waiting);
        if let Some(ask) = waiting.into_iter().rfind(|ask| !ask.quiet) {
            self.fail(ask, GroupError::Unavailable);
        }
    }

    /// The server accepted this, but what it sent back makes no sense.
    pub(super) fn reject(&mut self, ask: Option<Ask>, error: GroupError) {
        if let Some(ask) = ask {
            self.fail(ask, error);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::sync::oneshot;

    fn at(now: Instant, seconds: u64) -> Instant {
        now + Duration::from_secs(seconds)
    }

    #[test]
    fn a_lost_connection_waits_longer_each_time_until_the_server_answers() {
        let now = Instant::now();
        let mut link = Link::default();
        assert!(link.wanted(false, now));
        link.connect(1);
        assert_eq!(link.socket(), Some(&mut 1));
        assert!(!link.wanted(true, now) && !link.retrying());
        for wait in [1, 2, 4, 8, 16, 30, 30] {
            link.closed(Trouble::Unreachable, now);
            assert!(link.socket().is_none() && link.retrying());
            assert_eq!(link.wake(), Some(at(now, wait)));
            assert!(!link.wanted(false, now));
            assert!(link.wanted(true, now), "the user never waits");
            assert!(link.wanted(false, at(now, wait)));
            link.connect(1);
            assert!(link.retrying(), "connecting again proves nothing");
        }
        // The server answered on another connection.
        link.closed(Trouble::Unreachable, now);
        link.hurry(at(now, 1));
        assert!(!link.wanted(false, now) && link.wanted(false, at(now, 1)));
        for _ in 0..2 {
            link.connect(1);
            link.closed(Trouble::Unreachable, now);
        }
        link.connect(1);
        link.hurry(now);
        assert!(link.is_up() && link.retrying());
        link.closed(Trouble::Unreachable, now);
        assert_eq!(link.wake(), Some(at(now, 1)), "it had begun too early");
        link.connect(1);
        link.answered();
        assert!(!link.retrying());
        link.closed(Trouble::Unreachable, now);
        assert_eq!(link.wake(), Some(at(now, 1)));
    }

    #[test]
    fn why_the_last_try_failed_stays_known_until_the_server_answers() {
        let now = Instant::now();
        let mut link = Link::Idle;
        link.connect(1);
        assert_eq!(link.trouble(), None);
        link.closed(Trouble::NotEnabled, now);
        assert_eq!(link.trouble(), Some(Trouble::NotEnabled));
        assert_eq!(link.wake(), Some(at(now, 1)), "it keeps looking");
        link.connect(2);
        assert_eq!(link.trouble(), Some(Trouble::NotEnabled));
        // The owner restarts the server to turn them on.
        link.closed(Trouble::Unreachable, now);
        assert_eq!(link.trouble(), Some(Trouble::Unreachable));
        link.connect(3);
        link.answered();
        assert_eq!(link.trouble(), None);
    }

    #[test]
    fn a_refused_list_waits_for_the_user_and_a_bad_address_for_a_new_one() {
        let now = Instant::now();
        let mut link = Link::Idle;
        link.connect(1);
        link.refuse();
        link.closed(Trouble::Unreachable, now);
        assert!(matches!(link, Link::Refused));
        assert!(!link.wanted(false, at(now, 60)));
        assert!(link.wanted(true, now));
        link.connect(2);
        assert!(!link.retrying());
        link.unusable();
        assert!(link.is_up(), "an open socket proves the address");
        let mut link = Link::<u8>::Idle;
        link.unusable();
        assert!(!link.wanted(true, at(now, 60)));
        assert_eq!(link.wake(), None);
    }

    #[test]
    fn a_refusal_stays_known_until_the_server_answers() {
        let now = Instant::now();
        let mut link = Link::Idle;
        link.connect(1);
        link.refuse();
        assert_eq!(link.trouble(), Some(Trouble::Refused));
        assert_eq!(link.wake(), None, "nothing happens by itself");
        link.connect(2);
        assert_eq!(
            link.trouble(),
            Some(Trouble::Refused),
            "nobody said yes yet"
        );
        // The connection broke instead, so it comes back by itself.
        link.closed(Trouble::Unreachable, now);
        assert!(link.retrying());
        assert_eq!(link.wake(), Some(at(now, 1)));
        link.connect(3);
        link.refuse();
        link.connect(4);
        link.answered();
        assert_eq!(link.trouble(), None);
    }

    fn ask(command: GroupCommand) -> Ask {
        Ask {
            command,
            ticket: 7,
            quiet: false,
        }
    }

    fn leave(id: &str) -> GroupCommand {
        GroupCommand::Leave {
            group_id: id.into(),
        }
    }

    fn snapshot() -> Reply {
        Ok(GroupReply::Snapshot { groups: vec![] })
    }

    fn send(requests: &mut Requests, now: Instant) -> (GroupCommand, oneshot::Sender<Reply>) {
        let (tx, rx) = oneshot::channel();
        (requests.start(now, rx).expect("something to send"), tx)
    }

    fn is_leave(command: &GroupCommand) -> bool {
        matches!(command, GroupCommand::Leave { .. })
    }

    #[test]
    fn only_one_request_runs_at_a_time_and_dropping_it_discards_its_answer() {
        let now = Instant::now();
        let mut requests = Requests::default();
        assert!(requests.poll(now).is_none());
        let (command, tx) = send(&mut requests, at(now, 1));
        assert_eq!(command, GroupCommand::List);
        assert!(!requests.ready(at(now, 90)));
        assert!(requests.start(now, oneshot::channel().1).is_none());
        assert!(requests.poll(now).is_none(), "no answer yet");
        drop(requests);
        assert!(tx.send(snapshot()).is_err());
    }

    #[test]
    fn a_confirmed_roster_is_read_again_after_thirty_seconds() {
        let now = at(Instant::now(), 1);
        let mut requests = Requests::default();
        let (_, tx) = send(&mut requests, now);
        tx.send(snapshot()).unwrap();
        assert!(matches!(requests.poll(now), Some(Settled::Timed(Ok(_)))));
        assert_eq!(requests.wake(), Some(at(now, 30)));
        assert!(!requests.ready(at(now, 29)));
        assert!(requests.ready(at(now, 30)));
        requests.read_soon(now);
        assert!(requests.ready(now));
    }

    #[test]
    fn only_an_answer_with_a_list_puts_off_the_next_one() {
        let start = Instant::now();
        let asked_at = |requests: &mut Requests, seconds, reply| {
            requests.ask(ask(leave("g")));
            let (_, tx) = send(requests, at(start, seconds));
            tx.send(reply).unwrap();
            requests.poll(at(start, seconds));
        };
        let mut requests = Requests::default();
        asked_at(&mut requests, 1, snapshot());
        let due = Some(at(start, 31));
        assert_eq!(requests.wake(), due);
        let without = GroupReply::Devices {
            public_keys: vec![],
            names: Default::default(),
            link: None,
        };
        for reply in [Ok(without), Err(GroupError::Conflict)] {
            asked_at(&mut requests, 20, reply);
            assert_eq!(requests.wake(), due);
        }
        // After an outage nobody waits for the list because of that either.
        requests.lost(at(start, 25));
        asked_at(&mut requests, 26, Err(GroupError::Conflict));
        assert!(requests.ready(at(start, 26)));
        asked_at(&mut requests, 27, snapshot());
        assert_eq!(requests.wake(), Some(at(start, 57)));
    }

    #[test]
    fn a_busy_timed_read_stays_quiet_but_a_request_reports_it() {
        for error in [GroupError::Unavailable, GroupError::RateLimited] {
            let now = at(Instant::now(), 1);
            let mut requests = Requests::default();
            let list = |c: &GroupCommand| *c == GroupCommand::List;
            let (_, tx) = send(&mut requests, now);
            assert_eq!(requests.task(list), Task::Idle, "nobody asked");
            tx.send(Err(error)).unwrap();
            requests.poll(now);
            assert_eq!(requests.task(list), Task::Idle);
            assert!(!requests.ready(now), "a busy server is left alone");
            requests.ask(ask(GroupCommand::List));
            let (_, tx) = send(&mut requests, now);
            assert!(requests.task(list).running());
            tx.send(Err(error)).unwrap();
            requests.poll(now);
            assert_eq!(requests.task(list), Task::Failed(error));
        }
    }

    #[test]
    fn commands_chosen_during_a_timed_read_wait_and_then_go_out_in_order() {
        for reply in [snapshot(), Err(GroupError::Unavailable)] {
            let now = at(Instant::now(), 1);
            let mut requests = Requests::default();
            let (_, tx) = send(&mut requests, now);
            for id in ["a", "b", "a"] {
                requests.ask(ask(leave(id)));
            }
            assert!(!requests.ready(now));
            assert!(requests.task(is_leave).running());
            tx.send(reply).unwrap();
            requests.poll(now);
            for id in ["a", "b"] {
                let (command, tx) = send(&mut requests, now);
                assert_eq!(command, leave(id));
                requests.ask(ask(leave(id)));
                tx.send(snapshot()).unwrap();
                requests.poll(now);
            }
            assert!(!requests.asked(), "a repeated choice is sent once");
        }
    }

    #[test]
    fn a_sent_command_is_never_repeated_but_waiting_ones_survive_a_lost_connection() {
        let now = at(Instant::now(), 1);
        let mut requests = Requests::default();
        requests.ask(ask(leave("sent")));
        let (_, tx) = send(&mut requests, now);
        requests.ask(ask(leave("waiting")));
        requests.lost(now);
        assert!(tx.is_closed());
        let named = |id: &'static str| move |c: &GroupCommand| *c == leave(id);
        assert_eq!(
            requests.task(named("sent")),
            Task::Failed(GroupError::Unavailable)
        );
        assert!(requests.task(named("waiting")).running());
        assert_eq!(send(&mut requests, now).0, leave("waiting"));
        // Losing a timed read is not a failure the user has to hear about.
        let mut requests = Requests::default();
        send(&mut requests, now);
        requests.lost(now);
        assert_eq!(requests.task(|_| true), Task::Idle);
        assert!(requests.ready(now), "the next connection reads at once");
    }

    #[test]
    fn a_failure_lasts_until_the_next_command_a_retry_or_dismissal() {
        let now = at(Instant::now(), 1);
        let fail = |requests: &mut Requests| {
            requests.ask(ask(leave("g")));
            let (_, tx) = send(requests, now);
            tx.send(Err(GroupError::Conflict)).unwrap();
            requests.poll(now);
            assert_eq!(requests.task(is_leave), Task::Failed(GroupError::Conflict));
        };
        let mut requests = Requests::default();
        fail(&mut requests);
        assert_eq!(requests.retry(), Some(leave("g")));
        assert_eq!(requests.retry(), None);
        fail(&mut requests);
        requests.forget();
        assert_eq!(requests.task(is_leave), Task::Idle);
        fail(&mut requests);
        requests.ask(ask(GroupCommand::ListBlocks));
        assert_eq!(requests.task(is_leave), Task::Idle);
        assert!(!worth_retrying(GroupError::Conflict));
    }

    #[test]
    fn a_page_asks_by_itself_once_and_the_next_page_asks_anew() {
        let now = at(Instant::now(), 1);
        let mut requests = Requests::default();
        let on = |ticket| Ask {
            ticket,
            ..ask(GroupCommand::ListBlocks)
        };
        assert!(requests.untried(&on(1)));
        requests.ask(on(1));
        assert!(!requests.untried(&on(1)), "it waits its turn");
        let (_, tx) = send(&mut requests, now);
        assert!(!requests.untried(&on(2)), "the same is on its way");
        tx.send(Err(GroupError::Unavailable)).unwrap();
        requests.poll(now);
        assert!(
            !requests.untried(&on(1)),
            "the page says why, and offers to"
        );
        assert!(requests.untried(&on(2)));
        requests.forget();
        assert!(requests.untried(&on(1)));
    }

    #[test]
    fn nobody_hears_what_became_of_a_quiet_request() {
        let now = at(Instant::now(), 1);
        let looks = |c: &GroupCommand| *c == GroupCommand::ListDevices;
        let look = || Ask {
            quiet: true,
            ..ask(GroupCommand::ListDevices)
        };
        let mut requests = Requests::default();
        requests.ask(ask(leave("g")));
        let (_, tx) = send(&mut requests, now);
        tx.send(Err(GroupError::Conflict)).unwrap();
        requests.poll(now);
        // What the user did before stays on the page.
        let conflict = Task::Failed(GroupError::Conflict);
        for reply in [Err(GroupError::Unavailable), Err(GroupError::Forbidden)] {
            requests.ask(look());
            requests.ask(look());
            let (command, tx) = send(&mut requests, now);
            assert!(looks(&command));
            tx.send(reply).unwrap();
            assert!(matches!(
                requests.poll(now),
                Some(Settled::Asked(_, Err(_)))
            ));
            assert_eq!(requests.task(looks), Task::Idle);
            assert_eq!(requests.task(is_leave), conflict);
            assert!(!requests.asked(), "it went out once");
        }
        // One that waits must not hurry the next connection.
        requests.ask(look());
        requests.lost(now);
        assert!(!requests.asked());
        requests.ask(look());
        send(&mut requests, now);
        requests.lost(now);
        assert_eq!(requests.task(looks), Task::Idle);
        assert_eq!(requests.task(is_leave), conflict);
    }

    #[test]
    fn a_list_accepts_only_a_roster_and_a_refusal_drops_what_waits() {
        let now = at(Instant::now(), 1);
        let mut requests = Requests::default();
        for asked in [false, true] {
            if asked {
                requests.ask(ask(GroupCommand::List));
            }
            requests.read_soon(now);
            let (_, tx) = send(&mut requests, now);
            let blocks = GroupReply::Blocks {
                codes: vec![],
                names: None,
            };
            tx.send(Ok(blocks)).unwrap();
            requests.poll(now);
            assert_eq!(
                requests.task(|c| *c == GroupCommand::List),
                Task::Failed(GroupError::Invalid)
            );
        }
        requests.ask(ask(leave("g")));
        requests.refused();
        assert!(!requests.asked());
    }

    #[test]
    fn without_a_usable_address_or_answer_the_command_fails_instead_of_waiting() {
        let mut requests = Requests::default();
        requests.unreachable();
        assert_eq!(requests.task(|_| true), Task::Idle);
        requests.ask(ask(leave("g")));
        requests.unreachable();
        assert!(!requests.asked());
        assert_eq!(
            requests.task(is_leave),
            Task::Failed(GroupError::Unavailable)
        );
        requests.reject(None, GroupError::Invalid);
        assert_eq!(
            requests.task(is_leave),
            Task::Failed(GroupError::Unavailable)
        );
        requests.reject(Some(ask(GroupCommand::ListBlocks)), GroupError::Invalid);
        assert_eq!(
            requests.task(|c| *c == GroupCommand::ListBlocks),
            Task::Failed(GroupError::Invalid)
        );
    }
}
