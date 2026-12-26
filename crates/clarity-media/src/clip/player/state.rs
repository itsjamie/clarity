//! What a player does, and the only place where that changes.
use std::time::{Duration, Instant};

/// How fast a clip plays. Voices keep their pitch.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Speed {
    #[default]
    Normal,
    OneAndAHalf,
    Double,
}

impl Speed {
    pub const ALL: [Self; 3] = [Self::Normal, Self::OneAndAHalf, Self::Double];

    pub fn factor(self) -> f64 {
        match self {
            Self::Normal => 1.0,
            Self::OneAndAHalf => 1.5,
            Self::Double => 2.0,
        }
    }
}

/// Why a clip does not play.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum PlayerProblem {
    /// A voice message cannot be heard without them. A video plays in silence.
    #[error("there are no speakers to play it")]
    NoSpeakers,
    #[error("it is damaged here")]
    Damaged,
    #[error("a part of GStreamer is missing")]
    MissingParts,
}

/// What a player does, for everybody else.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PlayerState {
    /// Sound and picture are made ready at another place. Then it plays or, as before, is
    /// paused.
    Waiting {
        plays: bool,
    },
    Playing,
    Paused,
    Ended,
    Failed(PlayerProblem),
}

/// Where a player is.
///
/// States:
/// - `Waiting` until picture and sound are ready at `at`, and `then` plays or is paused.
/// - `Playing` since it `began` somewhere. At the moment `since`, the place `at` was heard or,
///   without sound, seen.
/// - `Paused` at a place, like every new player at the start.
/// - `Ended`: all of it was played.
/// - `AtEnd`: the end came soon after it began somewhere. For everybody else it has ended, too.
/// - `Failed` at a place, and why.
/// - `Closed`: nobody has the player any more. Terminal.
///
/// Whoever has the player can always say this:
/// - `play` goes on from where it is, and starts over where nothing is left to play.
/// - `pause` keeps the place. What is `Waiting` still shows its picture.
/// - `seek` goes to a place, and plays there only if it played or was about to. Whoever drags
///   along the bar touches its end, too, or stays close to it until the end comes. So for a
///   moment `AtEnd` still counts as playing.
/// - `set_speed` makes the sound ready once more where it plays.
/// - `close`.
///
/// The thread that plays says this:
/// - `shown`: the picture is there. That is all that `Then::Pause` waits for.
/// - `started`: sound and picture are there. That is what `Then::Play` waits for.
/// - `renew`: the sound has to go another way, such as through a call that began.
/// - `heard`: the place that is heard right now.
/// - `tick`: time has passed, and the end may be reached.
/// - `fail`.
///
/// Each `Waiting` has a new `turn`, and the `Playing` that follows keeps it. What is said
/// about an earlier turn changes nothing. A place replaces the one before it, so however
/// many come while somebody drags along the bar, only the last one counts.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum State {
    Waiting {
        turn: u64,
        at: Duration,
        then: Then,
    },
    Playing {
        turn: u64,
        at: Duration,
        since: Instant,
        began: Instant,
    },
    Paused {
        at: Duration,
    },
    Ended,
    AtEnd {
        since: Instant,
    },
    Failed {
        at: Duration,
        why: PlayerProblem,
    },
    Closed,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Then {
    Play,
    Pause,
}

/// The state of a player, and what is true in all of them. No place is after the end.
pub(super) struct Machine {
    state: State,
    length: Duration,
    speed: Speed,
    turns: u64,
}

impl Machine {
    /// Nobody notices less than that, and what a device says about its position jumps by as much.
    const SLACK: Duration = Duration::from_millis(15);
    /// Whoever drags along the bar stays nowhere longer.
    const DRAG: Duration = Duration::from_secs(2);

    pub(super) fn new(length: Duration) -> Self {
        Self {
            state: State::Paused { at: Duration::ZERO },
            length,
            speed: Speed::Normal,
            turns: 0,
        }
    }

    pub(super) fn state(&self) -> State {
        self.state
    }

    pub(super) fn speed(&self) -> Speed {
        self.speed
    }

    /// What others see of it.
    pub(super) fn public(&self) -> PlayerState {
        match self.state {
            State::Waiting { then, .. } => PlayerState::Waiting {
                plays: then == Then::Play,
            },
            State::Playing { .. } => PlayerState::Playing,
            State::Paused { .. } | State::Closed => PlayerState::Paused,
            State::Ended | State::AtEnd { .. } => PlayerState::Ended,
            State::Failed { why, .. } => PlayerState::Failed(why),
        }
    }

    pub(super) fn place(&self, now: Instant) -> Duration {
        match self.state {
            State::Waiting { at, .. } | State::Paused { at } | State::Failed { at, .. } => at,
            State::Playing { at, since, .. } => {
                let passed = now.saturating_duration_since(since);
                (at + passed.mul_f64(self.speed.factor())).min(self.length)
            }
            State::Ended | State::AtEnd { .. } | State::Closed => self.length,
        }
    }

    /// Nothing is left from there on that anybody would notice. The end of a slider is not exact.
    fn is_end(&self, at: Duration) -> bool {
        at + Self::SLACK >= self.length
    }

    fn wait(&mut self, at: Duration, then: Then) {
        self.turns += 1;
        self.state = State::Waiting {
            turn: self.turns,
            at: at.min(self.length),
            then,
        };
    }

    pub(super) fn play(&mut self) {
        let then = Then::Play;
        match self.state {
            State::Waiting { turn, at, .. } if !self.is_end(at) => {
                self.state = State::Waiting { turn, at, then };
            }
            State::Paused { at } | State::Failed { at, .. } if !self.is_end(at) => {
                self.wait(at, then);
            }
            State::Waiting {
                then: Then::Pause, ..
            }
            | State::Paused { .. }
            | State::Ended
            | State::AtEnd { .. }
            | State::Failed { .. } => self.wait(Duration::ZERO, then),
            State::Waiting { .. } | State::Playing { .. } | State::Closed => {}
        }
    }

    pub(super) fn pause(&mut self, now: Instant) {
        match &mut self.state {
            State::Waiting { then, .. } => *then = Then::Pause,
            State::Playing { .. } => {
                self.state = State::Paused {
                    at: self.place(now),
                };
            }
            State::AtEnd { .. } => self.state = State::Ended,
            _ => {}
        }
    }

    pub(super) fn seek(&mut self, to: Duration, now: Instant) {
        let then = match self.state {
            State::Waiting { then, .. } => then,
            State::Playing { .. } => Then::Play,
            State::AtEnd { since } if now.saturating_duration_since(since) < Self::DRAG => {
                Then::Play
            }
            State::Paused { .. } | State::Ended | State::AtEnd { .. } | State::Failed { .. } => {
                Then::Pause
            }
            State::Closed => return,
        };
        self.wait(to, then);
    }

    pub(super) fn set_speed(&mut self, speed: Speed, now: Instant) {
        if speed == self.speed {
            return;
        }
        let at = self.place(now);
        self.speed = speed;
        match self.state {
            State::Waiting { then, .. } => self.wait(at, then),
            State::Playing { .. } => self.wait(at, Then::Play),
            _ => {}
        }
    }

    pub(super) fn close(&mut self) {
        self.state = State::Closed;
    }

    pub(super) fn shown(&mut self, done: u64) {
        if let State::Waiting { turn, at, then } = self.state
            && turn == done
            && then == Then::Pause
        {
            self.state = State::Paused { at };
        }
    }

    pub(super) fn started(&mut self, done: u64, at: Duration, now: Instant) {
        if let State::Waiting { turn, then, .. } = self.state
            && turn == done
            && then == Then::Play
        {
            self.state = State::Playing {
                turn,
                at,
                since: now,
                began: now,
            };
        }
    }

    pub(super) fn renew(&mut self, playing: u64, now: Instant) {
        if let State::Playing { turn, .. } = self.state
            && turn == playing
        {
            self.wait(self.place(now), Then::Play);
        }
    }

    pub(super) fn heard(&mut self, playing: u64, place: Duration, now: Instant) {
        let expected = self.place(now);
        if let State::Playing {
            turn, at, since, ..
        } = &mut self.state
            && *turn == playing
            && place.abs_diff(expected) > Self::SLACK
        {
            (*at, *since) = (place, now);
        }
    }

    pub(super) fn tick(&mut self, now: Instant) {
        if let State::Playing { began, .. } = self.state
            && self.place(now) >= self.length
        {
            self.state = if now.saturating_duration_since(began) < Self::DRAG {
                State::AtEnd { since: now }
            } else {
                State::Ended
            };
        }
    }

    pub(super) fn fail(&mut self, tried: u64, why: PlayerProblem, now: Instant) {
        if let State::Waiting { turn, .. } | State::Playing { turn, .. } = self.state
            && turn == tried
        {
            let at = self.place(now);
            self.state = State::Failed { at, why };
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const LENGTH: Duration = Duration::from_secs(10);

    fn ms(ms: u64) -> Duration {
        Duration::from_millis(ms)
    }

    /// One that waits, and its turn.
    fn waiting(at: Duration, then: Then) -> (Machine, u64) {
        let mut machine = Machine::new(LENGTH);
        machine.wait(at, then);
        (machine, 1)
    }

    fn playing(at: Duration, now: Instant) -> Machine {
        let (mut machine, turn) = waiting(at, Then::Play);
        machine.started(turn, at, now);
        machine
    }

    fn wait(turn: u64, at: Duration, then: Then) -> State {
        State::Waiting { turn, at, then }
    }

    #[test]
    fn it_starts_paused_and_plays_once_everything_is_ready() {
        let now = Instant::now();
        let mut machine = Machine::new(LENGTH);
        assert_eq!(machine.state(), State::Paused { at: ms(0) });
        machine.play();
        assert_eq!(machine.state(), wait(1, ms(0), Then::Play));
        assert_eq!(machine.public(), PlayerState::Waiting { plays: true });
        machine.play();
        assert_eq!(
            machine.state(),
            wait(1, ms(0), Then::Play),
            "once is enough"
        );
        machine.shown(1);
        assert_eq!(machine.public(), PlayerState::Waiting { plays: true });
        machine.started(1, ms(3), now);
        assert_eq!(machine.public(), PlayerState::Playing);
        assert_eq!(machine.place(now), ms(3));
        machine.play();
        assert_eq!(machine.public(), PlayerState::Playing);
    }

    #[test]
    fn time_passes_at_the_speed_that_was_chosen_and_stops_at_the_end() {
        let now = Instant::now();
        for speed in Speed::ALL {
            let mut machine = Machine::new(LENGTH);
            machine.set_speed(speed, now);
            assert_eq!(machine.state(), State::Paused { at: ms(0) });
            machine.play();
            machine.started(1, ms(1_000), now);
            let second = Duration::from_secs_f64(speed.factor());
            assert_eq!(machine.place(now + ms(1_000)), ms(1_000) + second);
            assert_eq!(machine.place(now + ms(60_000)), LENGTH);
        }
    }

    #[test]
    fn another_speed_makes_the_sound_ready_once_more_where_it_is() {
        let now = Instant::now();
        let mut machine = playing(ms(1_000), now);
        machine.set_speed(Speed::Normal, now + ms(500));
        assert_eq!(machine.public(), PlayerState::Playing, "it has that one");
        machine.set_speed(Speed::Double, now + ms(500));
        assert_eq!(machine.state(), wait(2, ms(1_500), Then::Play));
        machine.set_speed(Speed::Normal, now + ms(600));
        assert_eq!(machine.state(), wait(3, ms(1_500), Then::Play));
        machine.pause(now);
        machine.set_speed(Speed::Double, now);
        assert_eq!(machine.state(), wait(4, ms(1_500), Then::Pause));
    }

    #[test]
    fn a_pause_keeps_the_place_and_still_shows_the_picture() {
        let now = Instant::now();
        let mut machine = playing(ms(1_000), now);
        machine.pause(now + ms(250));
        assert_eq!(machine.state(), State::Paused { at: ms(1_250) });
        machine.pause(now + ms(900));
        assert_eq!(machine.place(now + ms(900)), ms(1_250));

        let (mut machine, turn) = waiting(ms(2_000), Then::Play);
        machine.pause(now);
        assert_eq!(machine.public(), PlayerState::Waiting { plays: false });
        machine.started(turn, ms(2_000), now);
        assert_eq!(machine.public(), PlayerState::Waiting { plays: false });
        machine.shown(turn);
        assert_eq!(machine.state(), State::Paused { at: ms(2_000) });
    }

    #[test]
    fn a_place_replaces_the_one_before_it_and_plays_only_if_it_played() {
        let now = Instant::now();
        let mut machine = Machine::new(LENGTH);
        machine.seek(ms(4_000), now);
        assert_eq!(machine.state(), wait(1, ms(4_000), Then::Pause));
        machine.seek(ms(5_000), now);
        assert_eq!(machine.state(), wait(2, ms(5_000), Then::Pause));
        machine.shown(1);
        assert_eq!(machine.state(), wait(2, ms(5_000), Then::Pause));
        machine.shown(2);
        assert_eq!(machine.state(), State::Paused { at: ms(5_000) });

        let mut machine = playing(ms(1_000), now);
        machine.seek(ms(60_000), now);
        assert_eq!(
            machine.state(),
            wait(2, LENGTH, Then::Play),
            "not behind it"
        );
        machine.started(1, ms(1_000), now);
        assert_eq!(machine.state(), wait(2, LENGTH, Then::Play));
    }

    #[test]
    fn it_ends_and_starts_over() {
        let now = Instant::now();
        let mut machine = playing(ms(8_000), now);
        machine.tick(now + ms(1_999));
        assert_eq!(machine.public(), PlayerState::Playing);
        machine.tick(now + ms(2_000));
        assert_eq!(machine.state(), State::Ended);
        assert_eq!(machine.place(now), LENGTH);
        machine.pause(now);
        machine.set_speed(Speed::Double, now);
        assert_eq!(machine.state(), State::Ended);
        machine.play();
        assert_eq!(machine.state(), wait(2, ms(0), Then::Play));

        let mut machine = playing(ms(8_000), now);
        machine.tick(now + ms(2_000));
        machine.seek(ms(3_000), now + ms(2_000));
        assert_eq!(machine.state(), wait(2, ms(3_000), Then::Pause));
    }

    #[test]
    fn play_starts_over_where_nothing_is_left() {
        let now = Instant::now();
        let slider = LENGTH - Duration::from_micros(28);
        for end in [LENGTH, slider] {
            let mut machine = Machine::new(LENGTH);
            machine.seek(end, now);
            machine.play();
            assert_eq!(machine.state(), wait(2, ms(0), Then::Play), "at once");

            let mut machine = Machine::new(LENGTH);
            machine.seek(end, now);
            machine.shown(1);
            assert_eq!(machine.state(), State::Paused { at: end });
            machine.play();
            assert_eq!(machine.state(), wait(2, ms(0), Then::Play));
        }
        let mut machine = Machine::new(LENGTH);
        machine.seek(ms(9_900), now);
        machine.play();
        assert_eq!(machine.state(), wait(1, ms(9_900), Then::Play));
    }

    #[test]
    fn a_drag_that_touches_the_end_goes_on_playing() {
        let now = Instant::now();
        let end = now + ms(1_999);
        // It stays at this place until the end comes.
        let dragged = |to| {
            let mut machine = playing(ms(1_000), now);
            machine.seek(to, now);
            machine.play();
            machine.started(2, to, now);
            machine.tick(end);
            assert_eq!(machine.state(), State::AtEnd { since: end });
            assert_eq!(machine.public(), PlayerState::Ended);
            assert_eq!(machine.place(end), LENGTH);
            machine
        };
        for to in [LENGTH, ms(8_001)] {
            let mut machine = dragged(to);
            machine.seek(ms(3_000), end + ms(1_999));
            assert_eq!(machine.state(), wait(3, ms(3_000), Then::Play));
        }
        let mut machine = dragged(LENGTH);
        machine.seek(ms(3_000), end + ms(2_000));
        assert_eq!(machine.state(), wait(3, ms(3_000), Then::Pause), "too late");
        let mut machine = dragged(LENGTH);
        machine.pause(end);
        assert_eq!(machine.state(), State::Ended);
        machine.seek(ms(3_000), end);
        assert_eq!(machine.state(), wait(3, ms(3_000), Then::Pause));
        let mut machine = dragged(LENGTH);
        machine.play();
        assert_eq!(machine.state(), wait(3, ms(0), Then::Play));
    }

    #[test]
    fn only_what_is_heard_somewhere_else_moves_the_place() {
        let now = Instant::now();
        let mut machine = playing(ms(1_000), now);
        let later = now + ms(500);
        machine.heard(1, ms(1_510), later);
        assert_eq!(machine.place(later), ms(1_500));
        machine.heard(1, ms(1_470), later);
        assert_eq!(machine.place(later), ms(1_470));
        assert_eq!(machine.place(later + ms(100)), ms(1_570));
        machine.heard(7, ms(3_000), later);
        assert_eq!(machine.place(later), ms(1_470), "that was another turn");
        machine.pause(later);
        machine.heard(1, ms(3_000), later);
        assert_eq!(machine.state(), State::Paused { at: ms(1_470) });
    }

    #[test]
    fn sound_that_has_to_go_another_way_is_made_ready_where_it_plays() {
        let now = Instant::now();
        let mut machine = playing(ms(1_000), now);
        machine.renew(1, now + ms(200));
        assert_eq!(machine.state(), wait(2, ms(1_200), Then::Play));
        machine.started(2, ms(1_200), now);
        machine.renew(1, now);
        assert_eq!(machine.public(), PlayerState::Playing, "that was before");
        machine.pause(now);
        machine.renew(2, now);
        assert_eq!(machine.public(), PlayerState::Paused);
    }

    #[test]
    fn what_failed_can_be_tried_again() {
        let now = Instant::now();
        let why = PlayerProblem::NoSpeakers;
        let (mut machine, turn) = waiting(ms(2_000), Then::Play);
        machine.fail(turn + 1, why, now);
        assert_eq!(machine.public(), PlayerState::Waiting { plays: true });
        machine.fail(turn, why, now);
        assert_eq!(machine.public(), PlayerState::Failed(why));
        machine.play();
        assert_eq!(machine.state(), wait(2, ms(2_000), Then::Play));

        let mut machine = playing(ms(1_000), now);
        machine.fail(1, why, now + ms(100));
        let at = ms(1_100);
        assert_eq!(machine.state(), State::Failed { at, why });
        machine.fail(1, PlayerProblem::Damaged, now);
        assert_eq!(machine.public(), PlayerState::Failed(why));
        machine.seek(ms(0), now);
        assert_eq!(machine.state(), wait(2, ms(0), Then::Pause));
    }

    #[test]
    fn nothing_changes_a_player_that_is_gone() {
        let now = Instant::now();
        let mut machine = playing(ms(1_000), now);
        machine.close();
        machine.play();
        machine.seek(ms(1), now);
        machine.set_speed(Speed::Double, now);
        machine.pause(now);
        machine.started(1, ms(0), now);
        machine.shown(1);
        machine.renew(1, now);
        machine.heard(1, ms(0), now);
        machine.fail(1, PlayerProblem::Damaged, now);
        machine.tick(now + LENGTH);
        assert_eq!(machine.state(), State::Closed);
    }
}
