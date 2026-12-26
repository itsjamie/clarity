//! Keeps the name people see in your groups the same as your display name.
use super::{Reply, group_config};
use clarity_client::presence::group_command_as;
use clarity_identity::Store;
use clarity_protocol::{DirectState, GroupCommand, GroupError, GroupSnapshot, profile::shareable};
use std::time::{Duration, Instant};
use tokio::{runtime::Handle, sync::oneshot};

/// A name is often corrected right after it was typed. Send it once it stays.
const PAUSE: Duration = Duration::from_secs(2);
const RETRY: Duration = Duration::from_secs(30);
const MAX_ATTEMPTS: u8 = 3;

/// What a confirmed roster says about the name this account shares.
#[derive(Clone, Copy)]
#[cfg_attr(test, derive(Debug, PartialEq, Eq))]
enum Shared<'a> {
    /// The server has no names, or this account is in nothing that shows one.
    Nowhere,
    /// The account is only in direct messages. They show the other person.
    Unlisted,
    As(&'a str),
}

impl<'a> Shared<'a> {
    fn find(groups: &'a [GroupSnapshot], you: &str) -> Self {
        let named = groups
            .iter()
            .flat_map(|group| &group.members)
            .filter(|member| member.code == you)
            .find_map(|member| member.name.as_deref());
        // A request or an archive alone does not let the account set a name.
        let messaging = || {
            groups
                .iter()
                .filter_map(|group| group.direct.as_ref())
                .any(|direct| direct.state == DirectState::Active && direct.name.is_some())
        };
        match named {
            Some(name) => Self::As(name),
            None if messaging() => Self::Unlisted,
            None => Self::Nowhere,
        }
    }
}

/// Whether the shared name still has to follow this device's display name.
///
/// `Quiet` is a linked or recovered device before its first roster. It leaves
/// the account's name alone, so two devices never keep replacing each other's.
/// `Unconfirmed` has a name to compare with the next roster that has names. An
/// older server closes the socket on the unknown command, so nothing is sent
/// before the first one. After three requests without an answer the desktop is
/// probably offline, and the next roster shows that it is back. `Settled` has
/// nothing to send while the display name stays `name`: the server has it or
/// refused it. `Due` sends `name` at `at`, after `attempt` failed requests.
/// `Sending` owns the receiver of its one request, so an answer to an older
/// request cannot reach it.
///
/// ```text
/// Quiet       --display name changed-->      Unconfirmed
/// Quiet       --roster with names-->         Settled
/// Unconfirmed --roster has the name-->       Settled
/// Unconfirmed --roster has another-->        Due now
/// Settled     --display name changed-->      Due after a pause
/// Settled     --roster without names-->      Unconfirmed on the account's own
///                                            device, else Quiet
/// Due         --display name changed-->      Due after a pause, first attempt
/// Due         --roster has the name-->       Settled
/// Due         --roster without names-->      Unconfirmed
/// Due         --time reached-->              Sending
/// Sending     --accepted or refused-->       Settled
/// Sending     --busy or no answer-->         Due in 30 seconds, Unconfirmed
///                                            after the third attempt
/// ```
///
/// Everything else changes nothing. A roster with another name leaves
/// `Settled` alone: another device chose that name, or the server refused
/// this one. The display name is checked every frame, so a change made while
/// `Sending` is found from `Settled`. There is no terminal state.
#[cfg_attr(test, derive(Debug))]
pub(super) enum State {
    Quiet(String),
    Unconfirmed,
    Settled(String),
    Due {
        name: String,
        at: Instant,
        attempt: u8,
    },
    Sending {
        name: String,
        attempt: u8,
        rx: oneshot::Receiver<Reply>,
    },
}

impl State {
    fn new(own: bool, name: &str) -> Self {
        if own {
            Self::Unconfirmed
        } else {
            Self::Quiet(name.to_owned())
        }
    }

    fn renamed(&mut self, name: &str, now: Instant) {
        match self {
            Self::Quiet(old) if old != name => *self = Self::Unconfirmed,
            Self::Settled(old) | Self::Due { name: old, .. } if old != name => {
                *self = Self::Due {
                    name: name.to_owned(),
                    at: now + PAUSE,
                    attempt: 0,
                };
            }
            _ => {}
        }
    }

    fn roster(&mut self, shared: Shared<'_>, own: bool, name: &str, now: Instant) {
        *self = match (&*self, shared) {
            (Self::Quiet(old), Shared::Unlisted | Shared::As(_)) => Self::Settled(old.clone()),
            (Self::Unconfirmed, Shared::As(known)) if known == name => {
                Self::Settled(name.to_owned())
            }
            (Self::Unconfirmed, Shared::Unlisted | Shared::As(_)) => Self::Due {
                name: name.to_owned(),
                at: now,
                attempt: 0,
            },
            (Self::Due { name: next, .. }, Shared::As(known)) if known == next => {
                Self::Settled(next.clone())
            }
            (Self::Due { .. }, Shared::Nowhere) => Self::Unconfirmed,
            (Self::Settled(_), Shared::Nowhere) => Self::new(own, name),
            _ => return,
        };
    }

    /// The name to send now, with the port for its answer.
    fn send(&mut self, now: Instant) -> Option<(String, oneshot::Sender<Reply>)> {
        let Self::Due { name, at, attempt } = self else {
            return None;
        };
        if *at > now {
            return None;
        }
        let (tx, rx) = oneshot::channel();
        let name = std::mem::take(name);
        *self = Self::Sending {
            name: name.clone(),
            attempt: *attempt + 1,
            rx,
        };
        Some((name, tx))
    }

    fn take_answer(&mut self, now: Instant) {
        let Self::Sending { name, attempt, rx } = self else {
            return;
        };
        let answer = match rx.try_recv() {
            Err(oneshot::error::TryRecvError::Empty) => return,
            Err(oneshot::error::TryRecvError::Closed) => Err(GroupError::Unavailable),
            Ok(answer) => answer,
        };
        let name = std::mem::take(name);
        *self = match answer {
            Err(GroupError::Unavailable | GroupError::RateLimited) if *attempt < MAX_ATTEMPTS => {
                Self::Due {
                    name,
                    at: now + RETRY,
                    attempt: *attempt,
                }
            }
            Err(GroupError::Unavailable | GroupError::RateLimited) => Self::Unconfirmed,
            _ => Self::Settled(name),
        };
    }
}

/// The account a name belongs to, and where.
#[derive(Clone, PartialEq, Eq)]
pub(super) struct Account {
    server: String,
    device: [u8; 32],
    primary: Option<[u8; 32]>,
}

impl Account {
    fn code(&self) -> String {
        clarity_protocol::code::encode(&self.primary.unwrap_or(self.device))
    }

    /// Linked and recovered devices act for an account with another key.
    fn own(&self) -> bool {
        self.primary.is_none()
    }
}

/// Unbound until there is an identity. Bound follows one account and the
/// display name of the latest frame. Another server, identity or account
/// starts over, which also cancels a request in flight.
#[derive(Default)]
pub(super) enum Publisher {
    #[default]
    Unbound,
    Bound {
        account: Account,
        name: String,
        state: State,
    },
}

impl Publisher {
    /// Every confirmed roster of the selected account.
    pub(super) fn observe(&mut self, groups: &[GroupSnapshot], now: Instant) {
        if let Self::Bound {
            account,
            name,
            state,
        } = self
        {
            state.roster(
                Shared::find(groups, &account.code()),
                account.own(),
                name,
                now,
            );
        }
    }

    /// Runs every frame, whatever is on screen.
    pub(super) fn drive(
        &mut self,
        ctx: &egui::Context,
        store: &Store,
        rt: &Handle,
        primary: Option<[u8; 32]>,
    ) {
        let Some(identity) = &store.identity else {
            *self = Self::Unbound;
            return;
        };
        let now = Instant::now();
        let account = Account {
            server: store.settings.signaling_server.clone(),
            device: identity.public_key(),
            primary,
        };
        let Some((name, mut tx)) = self.advance(account, shareable(identity.display_name()), now)
        else {
            if let Self::Bound {
                state: State::Due { at, .. },
                ..
            } = self
            {
                ctx.request_repaint_after(at.saturating_duration_since(now));
            }
            return;
        };
        let Some(config) = group_config(store) else {
            return;
        };
        let ctx = ctx.clone();
        rt.spawn(async move {
            tokio::select! {
                reply = group_command_as(config, primary, GroupCommand::SetProfile { name }) => {
                    let _ = tx.send(reply);
                    ctx.request_repaint();
                }
                () = tx.closed() => {}
            }
        });
    }

    fn advance(
        &mut self,
        next: Account,
        display_name: String,
        now: Instant,
    ) -> Option<(String, oneshot::Sender<Reply>)> {
        if !matches!(self, Self::Bound { account, .. } if *account == next) {
            *self = Self::Bound {
                state: State::new(next.own(), &display_name),
                account: next,
                name: display_name.clone(),
            };
        }
        let Self::Bound { name, state, .. } = self else {
            unreachable!("bound above")
        };
        state.take_answer(now);
        state.renamed(&display_name, now);
        *name = display_name;
        state.send(now)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use clarity_protocol::{DirectConversation, GroupMember, GroupReply, GroupRole};

    const OWN: bool = true;
    const LINKED: bool = false;

    fn due(name: &str, at: Instant, attempt: u8) -> State {
        State::Due {
            name: name.into(),
            at,
            attempt,
        }
    }

    fn settled(name: &str) -> State {
        State::Settled(name.into())
    }

    /// Compares everything except the receiver.
    fn view(state: &State) -> String {
        match state {
            State::Sending { name, attempt, .. } => format!("sending {name} {attempt}"),
            other => format!("{other:?}"),
        }
    }

    #[track_caller]
    fn is(state: &State, expected: State) {
        assert_eq!(view(state), view(&expected));
    }

    fn sending(attempt: u8) -> (State, oneshot::Sender<Reply>) {
        let now = Instant::now();
        let mut state = due("Mara", now, attempt - 1);
        let (name, tx) = state.send(now).unwrap();
        assert_eq!(name, "Mara");
        assert_eq!(view(&state), format!("sending Mara {attempt}"));
        (state, tx)
    }

    fn saved() -> Reply {
        Ok(GroupReply::Snapshot { groups: vec![] })
    }

    #[test]
    fn the_own_device_sends_a_name_only_when_the_server_has_another() {
        let now = Instant::now();
        for (shared, expected) in [
            (Shared::Nowhere, State::Unconfirmed),
            (Shared::As("Mara"), settled("Mara")),
            (Shared::As("Old"), due("Mara", now, 0)),
            (Shared::As(""), due("Mara", now, 0)),
            (Shared::Unlisted, due("Mara", now, 0)),
        ] {
            let mut state = State::new(OWN, "Mara");
            assert!(state.send(now).is_none());
            state.roster(shared, OWN, "Mara", now);
            is(&state, expected);
        }
        // Clearing the display name clears the shared one.
        let mut state = State::new(OWN, "");
        state.roster(Shared::As("Old"), OWN, "", now);
        is(&state, due("", now, 0));
    }

    #[test]
    fn a_linked_or_recovered_device_sends_only_a_rename_made_on_it() {
        let now = Instant::now();
        for shared in [Shared::As("Old"), Shared::As(""), Shared::Unlisted] {
            let mut state = State::new(LINKED, "Laptop");
            state.renamed("Laptop", now);
            state.roster(shared, LINKED, "Laptop", now);
            is(&state, settled("Laptop"));
            state.renamed("Mara", now);
            is(&state, due("Mara", now + PAUSE, 0));
        }
        // Renamed before the first roster arrived.
        let mut state = State::new(LINKED, "Laptop");
        state.roster(Shared::Nowhere, LINKED, "Laptop", now);
        is(&state, State::Quiet("Laptop".into()));
        state.renamed("Mara", now);
        is(&state, State::Unconfirmed);
        state.renamed("Mara", now);
        state.roster(Shared::As("Old"), LINKED, "Mara", now);
        is(&state, due("Mara", now, 0));
    }

    #[test]
    fn two_devices_never_take_turns_replacing_the_name() {
        let now = Instant::now();
        for own in [OWN, LINKED] {
            let mut state = settled("Mara");
            for shared in [Shared::As("Other"), Shared::As(""), Shared::Unlisted] {
                state.roster(shared, own, "Mara", now);
                is(&state, settled("Mara"));
            }
        }
    }

    #[test]
    fn typing_is_sent_once_it_pauses() {
        let now = Instant::now();
        let mut state = settled("Mara");
        state.renamed("Mara", now);
        is(&state, settled("Mara"));
        state.renamed("Mara K", now);
        let later = now + Duration::from_secs(1);
        assert!(state.send(later).is_none());
        state.renamed("Mara K", later);
        is(&state, due("Mara K", now + PAUSE, 0));
        state.renamed("Mara Ko", later);
        assert!(state.send(now + PAUSE).is_none());
        let (name, _tx) = state.send(later + PAUSE).unwrap();
        assert_eq!(name, "Mara Ko");
        assert!(state.send(later + PAUSE).is_none());
    }

    #[test]
    fn a_waiting_name_follows_the_roster() {
        let now = Instant::now();
        for (shared, expected) in [
            (Shared::As("Mara"), settled("Mara")),
            (Shared::As("Old"), due("Mara", now + PAUSE, 1)),
            (Shared::Unlisted, due("Mara", now + PAUSE, 1)),
            (Shared::Nowhere, State::Unconfirmed),
        ] {
            let mut state = due("Mara", now + PAUSE, 1);
            state.roster(shared, LINKED, "Mara", now);
            is(&state, expected);
        }
    }

    #[test]
    fn a_name_the_server_dropped_with_the_last_group_is_shared_again_in_the_next() {
        let now = Instant::now();
        let mut state = settled("Mara");
        state.roster(Shared::Nowhere, OWN, "Mara", now);
        is(&state, State::Unconfirmed);
        state.roster(Shared::As(""), OWN, "Mara", now);
        is(&state, due("Mara", now, 0));
        let mut state = settled("Mara");
        state.roster(Shared::Nowhere, LINKED, "Mara", now);
        is(&state, State::Quiet("Mara".into()));
    }

    #[test]
    fn a_refused_name_is_never_sent_again() {
        let now = Instant::now();
        for answer in [
            saved(),
            Err(GroupError::Invalid),
            Err(GroupError::Forbidden),
            Err(GroupError::NotFound),
            Err(GroupError::Conflict),
            Err(GroupError::LimitReached),
        ] {
            let (mut state, tx) = sending(1);
            tx.send(answer).unwrap();
            state.take_answer(now);
            is(&state, settled("Mara"));
            state.renamed("Mara", now);
            state.roster(Shared::As("Old"), OWN, "Mara", now);
            assert!(state.send(now + RETRY * 9).is_none());
        }
    }

    #[test]
    fn a_busy_server_is_asked_three_times_before_the_next_roster() {
        let now = Instant::now();
        for answer in [
            Some(GroupError::Unavailable),
            Some(GroupError::RateLimited),
            None,
        ] {
            for attempt in 1..=MAX_ATTEMPTS {
                let (mut state, tx) = sending(attempt);
                match answer {
                    Some(error) => tx.send(Err(error)).unwrap(),
                    None => drop(tx),
                }
                state.take_answer(now);
                if attempt < MAX_ATTEMPTS {
                    is(&state, due("Mara", now + RETRY, attempt));
                } else {
                    is(&state, State::Unconfirmed);
                    state.renamed("Mara", now);
                    assert!(state.send(now + RETRY * 9).is_none());
                }
            }
        }
        // Another name gets its own attempts.
        let mut state = due("Mara", now + RETRY, 2);
        state.renamed("Zed", now);
        is(&state, due("Zed", now + PAUSE, 0));
    }

    #[test]
    fn a_rename_made_offline_goes_out_once_the_desktop_is_back() {
        let now = Instant::now();
        for own in [OWN, LINKED] {
            let offline = || {
                let (mut state, tx) = sending(MAX_ATTEMPTS);
                drop(tx);
                state.take_answer(now);
                state
            };
            let mut state = offline();
            state.roster(Shared::As("Old"), own, "Mara", now);
            is(&state, due("Mara", now, 0));
            // The server had saved it, and only the answer was lost.
            let mut state = offline();
            state.roster(Shared::As("Mara"), own, "Mara", now);
            is(&state, settled("Mara"));
        }
    }

    #[test]
    fn a_change_made_while_sending_goes_out_after_the_answer() {
        let now = Instant::now();
        let (mut state, tx) = sending(1);
        state.take_answer(now);
        state.renamed("Zed", now);
        for shared in [Shared::As("Mara"), Shared::As("Old"), Shared::Nowhere] {
            state.roster(shared, OWN, "Zed", now);
        }
        assert_eq!(view(&state), "sending Mara 1");
        tx.send(saved()).unwrap();
        state.take_answer(now);
        state.renamed("Zed", now);
        is(&state, due("Zed", now + PAUSE, 0));
    }

    fn roster(you: &str, name: Option<&str>) -> Vec<GroupSnapshot> {
        let mut group = super::super::channel_notifications::tests::group();
        group.members.push(GroupMember {
            code: you.into(),
            name: name.map(Into::into),
            role: GroupRole::Member,
            blocked: false,
            online: false,
            voice_channel_id: None,
        });
        vec![group]
    }

    #[test]
    fn only_a_roster_that_shows_names_and_admits_this_account_counts() {
        assert_eq!(Shared::find(&[], "you"), Shared::Nowhere);
        // An older server, or a roster that lists somebody else.
        assert_eq!(Shared::find(&roster("you", None), "you"), Shared::Nowhere);
        let other = roster("else", Some("Else"));
        assert_eq!(Shared::find(&other, "you"), Shared::Nowhere);
        assert_eq!(
            Shared::find(&roster("you", Some("")), "you"),
            Shared::As("")
        );
        let mut both = roster("you", Some("Mara"));
        let mut direct = both[0].clone();
        direct.members.clear();
        for (state, name, expected) in [
            (DirectState::Active, Some("Dan"), Shared::Unlisted),
            (DirectState::Active, Some(""), Shared::Unlisted),
            (DirectState::Active, None, Shared::Nowhere),
            (DirectState::Incoming, Some("Dan"), Shared::Nowhere),
            (DirectState::Outgoing, Some("Dan"), Shared::Nowhere),
            (DirectState::Archived, Some("Dan"), Shared::Nowhere),
        ] {
            direct.direct = Some(DirectConversation {
                peer: "dan".into(),
                name: name.map(Into::into),
                state,
                ended_at: None,
            });
            assert_eq!(Shared::find(std::slice::from_ref(&direct), "you"), expected);
        }
        both.insert(0, direct);
        assert_eq!(Shared::find(&both, "you"), Shared::As("Mara"));
    }

    #[test]
    fn another_server_identity_or_account_starts_over_and_cancels_the_request() {
        let now = Instant::now();
        let account = Account {
            server: "https://one.example".into(),
            device: [1; 32],
            primary: None,
        };
        let others = [
            Account {
                server: "https://two.example".into(),
                ..account.clone()
            },
            Account {
                device: [2; 32],
                ..account.clone()
            },
            Account {
                primary: Some([3; 32]),
                ..account.clone()
            },
        ];
        let unnamed = |account: &Account| roster(&account.code(), Some(""));
        let frame = |publisher: &mut Publisher, account: &Account| {
            publisher.advance(account.clone(), "Mara".into(), now)
        };
        for other in others {
            let mut publisher = Publisher::default();
            // Until a frame says whose device this is, a roster is nobody's.
            publisher.observe(&unnamed(&account), now);
            assert!(frame(&mut publisher, &account).is_none());
            publisher.observe(&unnamed(&account), now);
            let (name, tx) = frame(&mut publisher, &account).unwrap();
            assert_eq!(name, "Mara");
            assert!(frame(&mut publisher, &account).is_none());
            assert!(!tx.is_closed());
            assert!(frame(&mut publisher, &other).is_none());
            assert!(tx.is_closed());
            publisher.observe(&unnamed(&other), now);
            assert_eq!(frame(&mut publisher, &other).is_some(), other.own());
        }
    }

    #[test]
    fn a_linked_desktop_finds_its_account_in_the_roster_and_shares_a_rename() {
        let now = Instant::now();
        let account = Account {
            server: "https://one.example".into(),
            device: [1; 32],
            primary: Some([3; 32]),
        };
        let known = roster(&clarity_protocol::code::encode(&[3; 32]), Some("Mara"));
        let mut publisher = Publisher::default();
        let mut frame = |name: &str, now| {
            let sent = publisher.advance(account.clone(), name.into(), now);
            publisher.observe(&known, now);
            sent.map(|(name, _)| name)
        };
        assert_eq!(frame("Laptop", now), None);
        assert_eq!(frame("Zed", now), None);
        assert_eq!(frame("Zed", now + PAUSE), Some("Zed".into()));
    }

    #[cfg(windows)]
    #[test]
    #[ignore = "requires a built clarity-server beside the test dependencies"]
    fn the_own_desktop_shares_its_name_and_a_linked_one_only_a_rename() {
        use crate::groups::{
            Drive, Shown,
            alert_fixture::{Fixture, run_in_disposable_profile},
        };
        use clarity_client::presence::group_command;
        if run_in_disposable_profile() {
            return;
        }
        let mut fixture = Fixture::new();
        let account = fixture.readers[0].1.identity.as_ref().unwrap();
        let account = account.friend_code();
        // A friend can see the name before the device that sent it draws the
        // frame that takes the answer. Wait for both.
        let wait_for = |fixture: &mut Fixture, expected: &str| {
            let deadline = Instant::now() + Duration::from_secs(10);
            loop {
                let rt = fixture.runtime.handle();
                let states = fixture.readers.each_mut().map(|(groups, store)| {
                    let ctx = egui::Context::default();
                    groups.drive(
                        &ctx,
                        Drive {
                            store,
                            runtime: Some(rt),
                            shown: Shown::Elsewhere,
                            keys: false,
                        },
                    );
                    groups.check_alerts(&ctx, store, rt);
                    let Publisher::Bound { state, .. } = &groups.profile else {
                        panic!("a desktop with an identity is always bound")
                    };
                    (matches!(state, State::Settled(_)), view(state))
                });
                let list = group_command(fixture.sender.clone(), GroupCommand::List);
                let Ok(GroupReply::Snapshot { groups }) = fixture.runtime.block_on(list) else {
                    panic!("the friend lost access")
                };
                let Shared::As(name) = Shared::find(&groups, &account) else {
                    panic!("the server has no names")
                };
                assert_ne!(name, "Linked", "a linked device shared its own name");
                if name == expected && states.iter().all(|(settled, _)| *settled) {
                    return;
                }
                assert!(Instant::now() < deadline, "still {name:?}, {states:?}");
                std::thread::sleep(Duration::from_millis(200));
            }
        };
        let rename = |fixture: &mut Fixture, reader: usize, name: &str| {
            let store = &mut fixture.readers[reader].1;
            store.identity.as_mut().unwrap().set_display_name(name);
        };
        wait_for(&mut fixture, "Primary");
        rename(&mut fixture, 1, "Mara");
        wait_for(&mut fixture, "Mara");
        rename(&mut fixture, 0, "  Mara \u{202e} K ");
        wait_for(&mut fixture, "Mara K");
    }
}
