//! When a voice is played.
//!
//! Packets do not arrive as evenly as they were spoken. Holding a voice back
//! a little lets the slow ones still fit in. GStreamer's own answer is a
//! third of a second for everybody, which people notice as talking over each
//! other. Here every voice starts with a short hold, and only the one whose
//! packets come late again and again waits longer.
//!
//! What counts is when the sender says that something was spoken. GStreamer's
//! network queue turns that into times of its own, and starts over with them
//! when a packet comes late. Following those would hide the delay and leave
//! the voice behind for good. So packets are judged before that queue sees
//! them, and frames get their place in the mix here.
//!
//! All voices promise the mixer the shortest hold. A longer one only moves
//! that voice, so the mixer, the speakers and the echo reference never have
//! to change theirs.
use std::collections::VecDeque;

/// Nanoseconds. Signed, because a sender's time starts anywhere.
pub(super) type Nanos = i64;

const MS: Nanos = 1_000_000;
/// What the mixer waits for a voice.
pub(super) const SHORTEST: Nanos = 80 * MS;
/// Nothing holds a conversation back for longer.
const LONGEST: Nanos = 340 * MS;
/// The decoder keeps one packet back, because the next one can repair it.
const PACKET: Nanos = 20 * MS;
/// Decoding a voice and passing it on.
const WORK: Nanos = 10 * MS;
/// A hiccup of the network is over within half a second.
const MOMENT: Nanos = 500 * MS;
/// How many of these a network is judged by: 15 seconds of speech.
const WINDOW: usize = 30;
/// How long the fastest packet counts at least.
const STRETCH: Nanos = 5_000 * MS;
/// Quiet frames in a row that make a pause: a fifth of a second.
const PAUSE: u32 = 10;
/// Frames without a pause after which a voice no longer waits for one: five
/// seconds. From then on one frame in ten can be left out.
const NONSTOP: u32 = 250;
const TENTH: u32 = 10;
/// More packets than can wait between the network queue and the mixer.
const PASSED: usize = 64;

/// The sender's clock. Its stamps wrap around, this does not.
#[derive(Debug, Default)]
struct Clock(Option<(u32, i64)>);

impl Clock {
    fn at(&mut self, stamp: u32) -> Nanos {
        let (newest, ticks) = *self.0.get_or_insert((stamp, 0));
        let ahead = i64::from(stamp.wrapping_sub(newest).cast_signed());
        if ahead > 0 {
            self.0 = Some((stamp, ticks + ahead));
        }
        // Opus always counts 48,000 a second.
        (ticks + ahead) * 1_000_000 / 48
    }
}

/// How long packets take from the sender to here. The two clocks have nothing
/// in common, so this only means something beside other packets.
///
/// - Unknown until the first packet.
/// - Known has the fastest packet of the present stretch of five seconds and
///   of the one before. The others are compared with the faster of the two. An
///   even faster one counts at once, and a way that became longer once no
///   packet of that time took the short one.
/// - A packet too late for every hold starts over. Either the sender's clock
///   stood still, and everything takes that long from now on. Or the network
///   did, and the packets right behind it bring the old way back.
/// - So does the first packet after two stretches without any.
/// - No terminal state.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Way {
    #[default]
    Unknown,
    Known {
        since: Nanos,
        present: Nanos,
        before: Nanos,
    },
}

impl Way {
    fn fastest(&self) -> Option<Nanos> {
        match *self {
            Self::Unknown => None,
            Self::Known {
                present, before, ..
            } => Some(present.min(before)),
        }
    }

    /// Returns how much longer than the fastest this packet took.
    fn packet(&mut self, took: Nanos, now: Nanos) -> Nanos {
        let late = self.fastest().map_or(0, |fastest| took - fastest);
        let started = Self::Known {
            since: now,
            present: took,
            before: took,
        };
        *self = match *self {
            Self::Known {
                since,
                present,
                before,
            } if late <= Hold::room(LONGEST) => match (now - since) / STRETCH {
                0 => Self::Known {
                    since,
                    present: present.min(took),
                    before,
                },
                1 => Self::Known {
                    since: now,
                    present: took,
                    before: present,
                },
                _ => started,
            },
            _ => started,
        };
        self.fastest().map_or(0, |fastest| took - fastest)
    }
}

/// How long one voice waits, chosen from how late its packets come.
///
/// - What counts is the latest packet of every half second, in the last 15
///   seconds that had packets.
/// - The worst of these moments is let go. A single hiccup is over before
///   anything can be done about it, and waiting for another one would only
///   delay every answer.
/// - The second worst decides. The hold is as long as it needs, in steps of
///   20 ms from 80 to 340.
/// - No terminal state.
#[derive(Debug, Default)]
struct Hold {
    /// When the newest moment began.
    since: Nanos,
    /// How late the latest packet of each moment came, the newest first.
    moments: VecDeque<Nanos>,
}

impl Hold {
    /// How late a packet may come for a hold of this length.
    fn room(length: Nanos) -> Nanos {
        length - PACKET - WORK
    }

    fn length(&self) -> Nanos {
        let (mut worst, mut second) = (0, 0);
        for &late in &self.moments {
            second = second.max(late.min(worst));
            worst = worst.max(late);
        }
        let steps = (second + PACKET + WORK + PACKET - 1) / PACKET;
        (steps * PACKET).clamp(SHORTEST, LONGEST)
    }

    /// How much longer than the shortest hold this voice waits.
    fn extra(&self) -> Nanos {
        self.length() - SHORTEST
    }

    /// How long the network queue waits for a missing packet, in
    /// milliseconds. It gives up in time for the next one to repair the hole.
    fn patience(&self) -> u32 {
        (Self::room(self.length()) / MS) as u32
    }

    fn packet(&mut self, late: Nanos, now: Nanos) {
        if self.moments.is_empty() || now - self.since >= MOMENT {
            self.since = now;
            self.moments.push_front(0);
            self.moments.truncate(WINDOW);
        }
        self.moments[0] = self.moments[0].max(late);
    }
}

/// Tells the pauses of a voice from its words, also over a steady noise. It
/// remembers the loudest sample lately, which sinks by half in four seconds.
#[derive(Debug, Default)]
struct Level(u16);

impl Level {
    /// Below one percent of full scale, or far below what was said.
    fn quiet(&mut self, peak: u16) -> bool {
        self.0 = peak.max(self.0 - self.0 / 256);
        peak <= (self.0 / 8).max(328)
    }
}

/// What to do with one frame.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum Frame {
    /// Play it at this time. Moved, if something is missing before it.
    Play { at: Nanos, moved: bool },
    /// Leave it out. What follows moves up.
    Skip,
}

/// What a place is chosen from.
struct Sound {
    /// When it was spoken, by the sender's clock.
    spoken: Nanos,
    length: Nanos,
    quiet: bool,
    /// The decoder made it up, because the packet was lost.
    made_up: bool,
    /// When it would have come on the fastest way.
    came: Nanos,
    /// When it should be played.
    due: Nanos,
}

/// Where a voice stands in the mix: where its last frame ended, by the
/// sender's clock and in the mix, how many quiet ones came in a row, and how
/// many frames ago the last pause was.
///
/// A frame goes right behind the one before, whatever small differences the
/// clocks have. These are the exceptions:
/// - The voice starts, or ran dry. It goes on when it should, or as soon as
///   it can.
/// - Nothing was spoken in between. It goes on when it should.
/// - In a pause it follows the wanted hold. What is missing is added, and
///   what is too much left out in whole quiet frames.
/// - What fills the hole of a lost packet is played in time or not at all. The
///   words behind it do not wait for it.
/// - Music has no pauses. After five seconds without one, a voice that is
///   three frames or more behind leaves out one in ten.
/// - No voice is later than the longest hold makes it. What comes too late
///   for that is left out, even in a word.
/// - No terminal state. Frames never overlap.
#[derive(Debug, Default)]
struct Place {
    spoken: Option<Nanos>,
    played: Option<Nanos>,
    quiet: u32,
    nonstop: u32,
}

impl Place {
    fn frame(&mut self, sound: &Sound, now: Nanos) -> Frame {
        let &Sound {
            spoken,
            length,
            made_up,
            came,
            due,
            ..
        } = sound;
        let nothing = self.spoken.is_none_or(|end| spoken - end > length / 2);
        self.spoken = Some(spoken + length);
        self.quiet = if sound.quiet { self.quiet + 1 } else { 0 };
        let paused = self.quiet >= PAUSE;
        self.nonstop = if paused { 0 } else { self.nonstop + 1 };
        let hurry = self.nonstop >= NONSTOP && self.nonstop.is_multiple_of(TENTH);
        let too_late = |at: Nanos| at - came > LONGEST - SHORTEST;
        // The mixer goes on without a frame that is to be played before this.
        let soonest = now - SHORTEST;
        if too_late(soonest) || made_up && due < soonest {
            return Frame::Skip;
        }
        let next = self.played.filter(|end| *end >= soonest);
        let behind = next.map_or(0, |next| (next - due) / length.max(1));
        let at = match next {
            None => due.max(soonest + WORK),
            Some(next) if nothing => due.max(next),
            Some(next) if paused && due - next >= PACKET => due,
            Some(next) if behind >= 1 && (paused || made_up || too_late(next)) => {
                return Frame::Skip;
            }
            Some(_) if behind >= 3 && hurry => return Frame::Skip,
            Some(next) => next,
        };
        self.played = Some(at + length);
        Frame::Play {
            at,
            moved: next != Some(at),
        }
    }
}

/// A frame of sound that is about to reach the mixer.
pub(super) struct Decoded {
    /// The time that the network queue gave it.
    pub(super) at: Nanos,
    pub(super) length: Nanos,
    /// Its loudest sample.
    pub(super) peak: u16,
}

/// One voice on its way from the network to the mixer.
#[derive(Debug, Default)]
pub(super) struct Voice {
    clock: Clock,
    way: Way,
    hold: Hold,
    level: Level,
    place: Place,
    /// The packets between the network queue and the mixer: the queue's time
    /// for them, and the sender's.
    passed: VecDeque<(Nanos, Nanos)>,
    /// How long the network queue was told to wait for a missing packet.
    patience: Option<u32>,
}

impl Voice {
    /// How many milliseconds the network queue waits for a missing packet
    /// before any was judged.
    pub(super) fn first_patience() -> u32 {
        Hold::default().patience()
    }

    /// Somebody else speaks from now on. Nothing about the network of the one
    /// before says anything about theirs.
    pub(super) fn start_over(&mut self) {
        self.way = Way::default();
        self.hold = Hold::default();
    }

    /// A packet came out of the network. Returns how many milliseconds the
    /// network queue has to wait for a missing one, if that is new.
    pub(super) fn arrived(&mut self, stamp: u32, now: Nanos) -> Option<u32> {
        let took = now - self.clock.at(stamp);
        self.hold.packet(self.way.packet(took, now), now);
        let patience = Some(self.hold.patience());
        let before = std::mem::replace(&mut self.patience, patience);
        patience.filter(|_| before != patience)
    }

    /// The network queue passed a packet on, with a time of its own.
    pub(super) fn passed(&mut self, stamp: u32, at: Nanos) {
        let spoken = self.clock.at(stamp);
        if self.patience.is_none() {
            // The first packets waited in the queue before anyone judged
            // them. Its times still are the ones at which they came.
            self.way.packet(at - spoken, at);
        }
        if self.passed.len() == PASSED {
            self.passed.pop_front();
        }
        self.passed.push_back((at, spoken));
    }

    /// When a frame was spoken, and whether a packet brought it. Frames come in
    /// the order of their packets and with the same time, which after a stall
    /// many packets share. One that fills a hole lies between two packets, and
    /// often comes before the second of them.
    fn spoken(&mut self, at: Nanos) -> Option<(Nanos, bool)> {
        let packets = self.passed.iter().enumerate();
        let (index, &(time, spoken)) = packets.min_by_key(|(_, (time, _))| (at - time).abs())?;
        let brought = (at - time).abs() < WORK / 2;
        if brought {
            self.passed.drain(..=index);
        }
        Some((spoken + at - time, brought))
    }

    pub(super) fn frame(&mut self, decoded: &Decoded, now: Nanos) -> Frame {
        let (spoken, brought) = self
            .spoken(decoded.at)
            .unwrap_or((self.place.spoken.unwrap_or(now), false));
        // Nothing is played before it was heard, so no sender's clock can put
        // a voice far ahead.
        let came = self
            .way
            .fastest()
            .map_or(now, |fastest| now.min(spoken + fastest));
        let sound = Sound {
            spoken,
            length: decoded.length,
            quiet: self.level.quiet(decoded.peak),
            made_up: !brought,
            came,
            due: came + self.hold.extra(),
        };
        self.place.frame(&sound, now)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const FRAME: Nanos = PACKET;
    const SECOND: Nanos = 1_000 * MS;
    /// How long every packet takes when nothing is wrong.
    const WAY: Nanos = 30 * MS;
    const LOUD: u16 = 8_000;

    /// What is around a voice, in simulated time. GStreamer's queue gives
    /// packets times of its own, which never go back. It starts over with
    /// them when a packet comes later than it waits, and gives all that come
    /// right behind it the same time. It waits for a lost packet before it
    /// passes on the next one. The decoder keeps one packet back, and fills
    /// holes. The mixer goes on without what comes too late.
    #[derive(Default)]
    struct Line {
        voice: Voice,
        now: Nanos,
        queue: Option<Nanos>,
        latest: Nanos,
        patience: Nanos,
        lost: Nanos,
        passed: Nanos,
        kept: Option<(Nanos, Decoded)>,
        /// By the sender's clock, and in the mix.
        heard: Vec<(Nanos, Nanos)>,
        end: Option<Nanos>,
        /// Everything between two frames, in milliseconds.
        holes: Vec<Nanos>,
        left_out: Vec<(Nanos, u16)>,
    }

    impl Line {
        fn packet(&mut self, spoken: Nanos, now: Nanos, peak: u16) {
            // Packets stay in order.
            self.now = self.now.max(now);
            let now = self.now;
            // The stamps wrap around after a second.
            let stamp = ((spoken * 48 / MS) as u32).wrapping_sub(48_000);
            if let Some(patience) = self.voice.arrived(stamp, now) {
                self.patience = Nanos::from(patience) * MS;
            }
            let queue = self
                .queue
                .filter(|queue| spoken + queue + self.patience >= now)
                .map_or(now - spoken, |queue| queue.min(now - spoken));
            self.queue = Some(queue);
            let at = (spoken + queue).max(self.latest);
            self.latest = at;
            let lost = std::mem::take(&mut self.lost);
            let given_up = if lost > 0 {
                at - FRAME + self.patience
            } else {
                0
            };
            self.passed = self.passed.max(now).max(given_up);
            let now = self.passed + 2 * MS;
            let decoded = |back, length| Decoded {
                at: at - back,
                length,
                peak,
            };
            if lost > 0 {
                self.release(now);
            }
            if lost > FRAME {
                // The decoder makes up no more than this in one piece.
                let length = (lost - FRAME).min(120 * MS);
                self.frame(spoken - lost, &decoded(lost, length), now);
            }
            self.voice.passed(stamp, at);
            if lost > 0 {
                // The packet behind a hole has something of the one before.
                self.frame(spoken - FRAME, &decoded(FRAME, FRAME), now);
            }
            self.release(now);
            self.kept = Some((spoken, decoded(0, FRAME)));
        }

        /// This much sound is lost before the next packet.
        fn lose(&mut self, length: Nanos) {
            self.lost = length;
        }

        fn release(&mut self, now: Nanos) {
            if let Some((spoken, decoded)) = self.kept.take() {
                self.frame(spoken, &decoded, now);
            }
        }

        fn frame(&mut self, spoken: Nanos, decoded: &Decoded, now: Nanos) {
            match self.voice.frame(decoded, now) {
                Frame::Play { at, moved } => {
                    assert!(now <= at + SHORTEST, "the mixer went on without it");
                    assert!(at <= now + LONGEST - SHORTEST + FRAME, "far ahead");
                    let hole = self.end.map(|end| at - end);
                    assert!(hole.is_none_or(|hole| hole >= 0), "over the one before");
                    assert!(moved || hole == Some(0));
                    self.holes
                        .extend(hole.map(|hole| hole / MS).filter(|h| *h > 0));
                    self.end = Some(at + decoded.length);
                    self.heard.push((spoken, at));
                }
                Frame::Skip => self.left_out.push((spoken, decoded.peak)),
            }
        }

        /// Speak without a pause. The way is asked for every packet.
        fn speak(&mut self, from: Nanos, to: Nanos, way: impl Fn(Nanos) -> Nanos) {
            self.talk(from, to, way, |_| LOUD);
        }

        fn talk(
            &mut self,
            from: Nanos,
            to: Nanos,
            way: impl Fn(Nanos) -> Nanos,
            peak: impl Fn(Nanos) -> u16,
        ) {
            for spoken in (from..to).step_by(FRAME as usize) {
                self.packet(spoken, spoken + way(spoken), peak(spoken));
            }
        }

        /// How long after it was spoken the latest frame plays. The mixer adds
        /// the shortest hold to all of them.
        fn delay(&self) -> Nanos {
            let (spoken, at) = self.heard.last().unwrap();
            (at - spoken) / MS
        }
    }

    /// Three seconds of words, and one without.
    fn sentences(spoken: Nanos) -> u16 {
        if spoken % (4 * SECOND) < 3 * SECOND {
            LOUD
        } else {
            0
        }
    }

    /// Nothing gets through for a while, every four seconds.
    fn stalling(length: Nanos) -> impl Fn(Nanos) -> Nanos {
        move |spoken| WAY + (length - spoken % (4 * SECOND)).max(0)
    }

    #[test]
    fn an_even_network_adds_nothing_to_the_shortest_hold() {
        let mut line = Line::default();
        line.speak(0, 20 * SECOND, |_| WAY);
        assert_eq!(line.heard.len(), 999);
        assert!(line.holes.is_empty());
        assert_eq!(line.delay(), 30);
        assert_eq!(line.patience, 50 * MS);
    }

    #[test]
    fn a_single_hiccup_delays_a_voice_until_its_next_pause() {
        let mut line = Line::default();
        line.talk(SECOND, 5 * SECOND, stalling(300 * MS), sentences);
        assert_eq!(line.holes, [252]);
        assert_eq!(line.delay(), 282);
        line.talk(5 * SECOND, 8 * SECOND, |_| WAY, sentences);
        assert_eq!(line.holes, [252]);
        // Only whole frames are left out.
        assert_eq!(line.left_out.len(), 12);
        assert_eq!(line.delay(), 42);
        assert!(line.left_out.iter().all(|(_, peak)| *peak == 0));
        assert_eq!(line.patience, 50 * MS);
    }

    #[test]
    fn a_network_that_stalls_again_and_again_is_heard_twice() {
        let mut line = Line::default();
        line.talk(SECOND, 40 * SECOND, stalling(100 * MS), sentences);
        // The second one makes room for all others.
        assert_eq!(line.holes, [52, 48]);
        assert_eq!(line.left_out.len(), 2);
        assert_eq!(line.delay(), 90);
        // It is let go when only one of them is less than 15 seconds ago.
        line.talk(40 * SECOND, 52 * SECOND, |_| WAY, sentences);
        assert_eq!(line.delay(), 30);
        assert!(line.left_out.iter().all(|(_, peak)| *peak == 0));
        assert_eq!(line.patience, 50 * MS);
    }

    #[test]
    fn after_a_long_stall_a_voice_is_no_later_than_the_longest_hold() {
        let mut line = Line::default();
        line.speak(2 * SECOND, 4 * SECOND, |_| WAY);
        line.speak(4 * SECOND, 6 * SECOND, stalling(600 * MS));
        assert_eq!(line.holes.len(), 1);
        assert_eq!(line.delay(), 290);
        // What is missing now was too late for every hold.
        assert_eq!(line.left_out.len(), 17);
        line.talk(6 * SECOND, 8 * SECOND, |_| WAY, sentences);
        assert_eq!(line.delay(), 30);
        // The network was fine all the time but once.
        assert_eq!(line.patience, 50 * MS);
    }

    #[test]
    fn a_lost_packet_leaves_no_hole() {
        let mut line = Line::default();
        for second in 0..20 {
            line.speak(second * SECOND, (second + 1) * SECOND - FRAME, |_| WAY);
            line.lose(FRAME);
        }
        assert_eq!(line.heard.len(), 998);
        assert!(line.holes.is_empty());
        assert_eq!(line.delay(), 30);
        assert_eq!(line.patience, 50 * MS);
    }

    #[test]
    fn words_do_not_wait_for_what_fills_a_long_hole() {
        for lost in [3, 8, 20] {
            let mut line = Line::default();
            line.speak(0, 2 * SECOND, |_| WAY);
            line.lose(lost * FRAME);
            let from = 2 * SECOND + lost * FRAME;
            line.speak(from, from + SECOND, |_| WAY);
            assert!((30..35).contains(&line.delay()), "{lost}");
            assert!(line.left_out.iter().all(|(at, _)| *at < from), "{lost}");
        }
    }

    #[test]
    fn a_sender_whose_clock_stood_still_is_heard_at_once() {
        for pause in [400 * MS, 10 * SECOND, 3_600 * SECOND] {
            let mut line = Line::default();
            line.speak(0, 2 * SECOND, |_| WAY);
            line.speak(2 * SECOND, 4 * SECOND, |_| pause + WAY);
            assert_eq!(line.holes, [pause / MS], "{pause}");
            assert_eq!(line.delay(), pause / MS + 30);
            assert_eq!(line.left_out, []);
        }
    }

    #[test]
    fn a_way_that_became_longer_costs_one_hole_and_no_lasting_wait() {
        let mut line = Line::default();
        line.speak(0, 4 * SECOND, |_| WAY);
        line.talk(4 * SECOND, 60 * SECOND, |_| WAY + 100 * MS, sentences);
        assert_eq!(line.holes[0], 52);
        // What was added later is in a pause.
        assert!(line.holes.len() <= 2);
        assert_eq!(line.delay(), 130);
        assert_eq!(line.patience, 50 * MS);
    }

    #[test]
    fn an_uneven_network_gets_the_hold_it_needs() {
        let mut line = Line::default();
        let mut seed = 7u32;
        for spoken in (0..60 * SECOND).step_by(FRAME as usize) {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            let late = Nanos::from(seed >> 16) * 90 * MS / 65_536;
            line.packet(spoken, spoken + WAY + late, LOUD);
        }
        assert!(line.holes.len() <= 3, "{:?}", line.holes);
        assert_eq!(line.left_out, []);
        assert!(line.delay() <= 80, "{}", line.delay());
        assert_eq!(line.patience, 90 * MS);
    }

    #[test]
    fn clocks_of_different_speed_are_corrected_in_pauses() {
        for (sender, slower) in [(1_000_200, false), (999_800, true)] {
            let mut line = Line::default();
            for spoken in (0..600 * SECOND).step_by(FRAME as usize) {
                let now = spoken * 1_000_000 / sender + WAY;
                line.packet(spoken, now, sentences(spoken));
            }
            let (spoken, at) = *line.heard.last().unwrap();
            let delay = at - spoken * 1_000_000 / sender;
            assert!((WAY - FRAME..=WAY + FRAME).contains(&delay), "{delay}");
            // 120 ms in ten minutes.
            assert_eq!(line.holes.len(), if slower { 5 } else { 0 });
            assert_eq!(line.left_out.len(), if slower { 0 } else { 5 });
            assert!(line.left_out.iter().all(|(_, peak)| *peak == 0));
        }
    }

    #[test]
    fn music_has_no_pauses_and_still_does_not_fall_behind() {
        // From a clock that is too fast.
        let mut line = Line::default();
        for spoken in (0..900 * SECOND).step_by(FRAME as usize) {
            line.packet(spoken, spoken * 1_000 / 1_001 + WAY, LOUD);
        }
        let (spoken, at) = *line.heard.last().unwrap();
        let delay = at - spoken * 1_000 / 1_001 - WAY;
        assert!((2 * FRAME..=3 * FRAME).contains(&delay), "{delay}");
        // 900 ms too much came, and up to 60 of them wait.
        assert!((42..=43).contains(&line.left_out.len()));
        assert!(line.holes.is_empty());

        // After a stall.
        let mut line = Line::default();
        line.speak(SECOND, 4 * SECOND, |_| WAY);
        line.speak(4 * SECOND, 5 * SECOND, stalling(600 * MS));
        assert_eq!(line.delay(), 290);
        let left_out = line.left_out.len();
        line.speak(5 * SECOND, 12 * SECOND, |_| WAY);
        assert_eq!(line.delay(), 70);
        let apart = line.left_out[left_out..].windows(2);
        assert!(apart.clone().count() == 10);
        assert!(
            apart
                .into_iter()
                .all(|both| both[1].0 - both[0].0 == 200 * MS)
        );
    }

    #[test]
    fn a_voice_starts_on_time_although_its_first_packets_waited() {
        // Nobody judged them, because there was no decoder yet.
        let mut line = Line::default();
        for spoken in 0..4 {
            let at = WAY + spoken * FRAME;
            line.voice.passed((spoken * 960) as u32, at);
        }
        let mut frame = |spoken: Nanos| {
            let decoded = Decoded {
                at: WAY + spoken * FRAME,
                length: FRAME,
                peak: LOUD,
            };
            line.voice.frame(&decoded, 105 * MS)
        };
        assert_eq!(frame(0), play(35, true));
        assert_eq!(frame(1), play(55, false));
        // The first one that is judged came as fast as they did.
        assert_eq!(line.voice.arrived(4 * 960, 110 * MS), Some(50));
        assert_eq!(line.voice.way.fastest(), Some(WAY));
    }

    #[test]
    fn frames_are_recognized_when_packets_share_a_time_or_one_was_lost() {
        let mut voice = Voice::default();
        // In milliseconds. The third packet was lost, and the queue gave the
        // last three the same time.
        for (packet, at) in [(0, 100), (1, 120), (3, 160), (4, 160), (5, 160)] {
            voice.passed(packet * 960, at * MS);
        }
        let spoken = [100, 120, 140, 160, 160, 160].map(|at| voice.spoken(at * MS));
        let frames = [0, 20, 40, 60, 80, 100];
        assert_eq!(spoken, frames.map(|at| Some((at * MS, at != 40))));
        assert_eq!(voice.spoken(180 * MS), None);
    }

    #[test]
    fn a_frame_from_before_a_break_is_not_played_after_it() {
        // Browsers send a packet every 400 ms while nobody speaks.
        let mut line = Line::default();
        line.speak(0, 2 * SECOND, |_| WAY);
        for spoken in (2 * SECOND..4 * SECOND).step_by(400 * MS as usize) {
            line.packet(spoken, spoken + WAY, 0);
        }
        line.speak(4 * SECOND, 5 * SECOND, |_| WAY);
        let late = line.heard.iter().filter(|(spoken, at)| at - spoken != WAY);
        assert_eq!(late.count(), 0);
        let old: Vec<_> = line.left_out.iter().map(|(at, _)| at / MS).collect();
        assert_eq!(old, [2_000, 2_400, 2_800, 3_200, 3_600]);
        // Nobody sent anything for a while, for instance muted.
        line.speak(65 * SECOND, 66 * SECOND, |_| WAY);
        assert_eq!(line.left_out.last(), Some(&(4_980 * MS, LOUD)));
        assert_eq!(line.delay(), 30);
        assert_eq!(line.heard[line.heard.len() - 49].0, 65 * SECOND);
    }

    #[test]
    fn another_speaker_does_not_inherit_the_hold() {
        let mut line = Line::default();
        line.speak(SECOND, 9 * SECOND, stalling(300 * MS));
        assert_eq!(line.patience, 310 * MS);
        line.voice.start_over();
        // This one comes from further away.
        line.talk(9 * SECOND, 11 * SECOND, |_| 90 * MS, |_| 0);
        assert_eq!(line.patience, 50 * MS);
        assert_eq!(line.delay(), 90);
    }

    #[test]
    fn stamps_that_jump_neither_silence_nor_delay_a_voice() {
        let hour = 3_600 * SECOND;
        // The farthest that stamps of 32 bits can jump.
        let half = (1i64 << 31) * MS / 48;
        for jump in [SECOND, hour, half - FRAME, -SECOND, -hour, FRAME - half] {
            let mut line = Line::default();
            line.speak(hour * 13, hour * 13 + 2 * SECOND, |_| WAY);
            let from = hour * 13 + 2 * SECOND + jump;
            line.speak(from, from + 2 * SECOND, |_| WAY - jump);
            assert!(line.left_out.len() <= 1, "{jump} {:?}", line.left_out);
            assert!(line.holes.iter().all(|hole| *hole <= 20), "{jump}");
            assert_eq!(line.delay(), (WAY - jump) / MS);
        }
    }

    #[test]
    fn whatever_comes_frames_never_overlap_nor_wait_too_long() {
        // The line itself checks every frame.
        let mut line = Line::default();
        let mut seed = 11u32;
        let mut random = |limit: u32| {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            Nanos::from((seed >> 12) % limit)
        };
        let (mut spoken, mut now) = (100_000 * SECOND, 0);
        for _ in 0..200_000 {
            match random(400) {
                0 => now += random(2_000) * MS,
                1 => spoken += random(5_000) * MS,
                2 => spoken -= random(5_000) * MS,
                3 => line.voice.start_over(),
                _ => now += random(40) * MS,
            }
            spoken += FRAME;
            line.packet(spoken, now, if random(3) == 0 { LOUD } else { 0 });
        }
        assert!(line.heard.len() > 100_000, "{}", line.heard.len());
    }

    #[test]
    fn the_senders_clock_goes_on_when_its_stamps_wrap_around() {
        let mut clock = Clock::default();
        assert_eq!(clock.at(u32::MAX - 959), 0);
        assert_eq!(clock.at(0), FRAME);
        assert_eq!(clock.at(960), 2 * FRAME);
        // Late or repeated ones are where they were.
        assert_eq!(clock.at(u32::MAX - 959), 0);
        assert_eq!(clock.at(1_920), 3 * FRAME);
    }

    #[test]
    fn a_faster_packet_counts_at_once_and_a_longer_way_after_a_while() {
        let mut way = Way::default();
        assert_eq!(way.fastest(), None);
        assert_eq!(way.packet(-500 * MS, 0), 0);
        assert_eq!(way.packet(-480 * MS, SECOND), 20 * MS);
        assert_eq!(way.packet(-530 * MS, 2 * SECOND), 0);
        assert_eq!(way.fastest(), Some(-530 * MS));
        // Everything takes 100 ms longer from now on.
        for second in 3..10 {
            assert_eq!(way.packet(-430 * MS, second * SECOND), 100 * MS);
        }
        assert_eq!(way.packet(-430 * MS, 10 * SECOND), 0);
        assert_eq!(way.fastest(), Some(-430 * MS));
    }

    #[test]
    fn a_way_starts_over_when_everything_known_is_of_no_use() {
        let mut way = Way::default();
        way.packet(0, 0);
        assert_eq!(way.packet(310 * MS, SECOND), 310 * MS);
        assert_eq!(way.fastest(), Some(0));
        assert_eq!(way.packet(311 * MS, SECOND), 0);
        assert_eq!(way.fastest(), Some(311 * MS));
        // The old way comes back with the packets right behind.
        assert_eq!(way.packet(291 * MS, SECOND), 0);
        assert_eq!(way.packet(0, SECOND), 0);
        // Nothing came for so long that the clocks may have moved.
        assert_eq!(way.packet(40 * MS, 12 * SECOND), 0);
    }

    #[test]
    fn one_late_moment_is_let_go_and_the_second_gets_room_at_once() {
        // In milliseconds.
        let mut hold = Hold::default();
        let mut packet = |late, now| {
            hold.packet(late * MS, now * MS);
            hold.length() / MS
        };
        assert_eq!(packet(200, 1_000), 80);
        // Still the same moment.
        assert_eq!(packet(310, 1_499), 80);
        assert_eq!(packet(50, 1_500), 80);
        assert_eq!(packet(51, 1_520), 100);
        assert_eq!(packet(200, 1_999), 240);
        assert_eq!(packet(0, 2_000), 240);
        assert_eq!(packet(310, 2_020), 340);
        assert_eq!((hold.extra(), hold.patience()), (260 * MS, 310));
        assert_eq!(Hold::default().extra(), 0);
        assert_eq!(Hold::default().patience(), 50);
    }

    #[test]
    fn a_moment_counts_for_fifteen_seconds_with_packets() {
        let mut hold = Hold::default();
        let mut moment = 0;
        let mut next = |hold: &mut Hold, late: Nanos| {
            // Nobody speaks for a minute after each of them.
            moment += 60 * SECOND;
            hold.packet(late * MS, moment);
            hold.length() / MS
        };
        assert_eq!(next(&mut hold, 300), 80);
        assert_eq!(next(&mut hold, 80), 120);
        assert_eq!(next(&mut hold, 150), 180);
        for _ in 3..WINDOW {
            assert_eq!(next(&mut hold, 5), 180);
        }
        // Without the first one, 150 is the worst.
        assert_eq!(next(&mut hold, 5), 120);
        assert_eq!(next(&mut hold, 5), 80);
        assert_eq!(hold.moments.len(), WINDOW);
    }

    #[test]
    fn a_pause_is_far_quieter_than_the_words_before_it() {
        let mut level = Level::default();
        assert!(level.quiet(328));
        assert!(!level.quiet(329));
        // A fan runs all the time.
        for _ in 0..500 {
            assert!(!level.quiet(1_500));
        }
        assert!(!level.quiet(16_000));
        let quiet = (0..500).take_while(|_| level.quiet(1_500)).count();
        assert!((50..150).contains(&quiet), "{quiet}");
    }

    /// Frames that are played in time, of which `place` decides alone.
    fn sound(spoken: Nanos, due: Nanos, quiet: bool) -> Sound {
        Sound {
            spoken: spoken * MS,
            length: FRAME,
            quiet,
            made_up: false,
            came: spoken * MS,
            due: due * MS,
        }
    }

    fn play(at: Nanos, moved: bool) -> Frame {
        Frame::Play { at: at * MS, moved }
    }

    #[test]
    fn a_voice_starts_when_it_should_or_as_soon_as_it_can() {
        let start = |due, now| Place::default().frame(&sound(0, due, false), now * MS);
        assert_eq!(start(0, 40), play(0, true));
        assert_eq!(start(60, 40), play(60, true));
        assert_eq!(start(0, 90), play(20, true));
        assert_eq!(start(0, 340), play(270, true));
        assert_eq!(start(0, 341), Frame::Skip);
    }

    #[test]
    fn words_follow_each_other_whatever_hold_is_wanted() {
        let mut place = Place::default();
        assert_eq!(place.frame(&sound(0, 0, false), 40 * MS), play(0, true));
        assert_eq!(
            place.frame(&sound(20, 120, false), 60 * MS),
            play(20, false)
        );
        assert_eq!(
            place.frame(&sound(40, -60, false), 80 * MS),
            play(40, false)
        );
        // It ran dry.
        assert_eq!(
            place.frame(&sound(60, 160, false), 141 * MS),
            play(160, true)
        );
        // Nothing was spoken for a while.
        assert_eq!(
            place.frame(&sound(200, 200, false), 240 * MS),
            play(200, true)
        );
        assert_eq!(
            place.frame(&sound(240, 200, false), 260 * MS),
            play(220, false)
        );
    }

    #[test]
    fn a_pause_takes_what_is_missing_and_gives_what_is_too_much() {
        let paused = || Place {
            spoken: Some(0),
            played: Some(100 * MS),
            quiet: PAUSE - 1,
            nonstop: 0,
        };
        let frame = |due, quiet| paused().frame(&sound(0, due, quiet), 60 * MS);
        assert_eq!(frame(119, true), play(100, false));
        assert_eq!(frame(120, true), play(120, true));
        assert_eq!(frame(120, false), play(100, false));
        assert_eq!(frame(81, true), play(100, false));
        assert_eq!(frame(80, true), Frame::Skip);
        assert_eq!(frame(80, false), play(100, false));
        // Someone goes on speaking, and nothing of it is lost.
        let mut place = paused();
        assert_eq!(place.frame(&sound(0, 80, true), 60 * MS), Frame::Skip);
        assert_eq!(
            place.frame(&sound(20, 80, false), 80 * MS),
            play(100, false)
        );
        assert_eq!(place.quiet, 0);
    }

    #[test]
    fn what_fills_a_hole_is_played_in_time_or_not_at_all() {
        let frame = |played: Option<Nanos>, due, now| {
            let mut place = Place {
                spoken: Some(0),
                played: played.map(|end| end * MS),
                ..Place::default()
            };
            let made_up = Sound {
                made_up: true,
                ..sound(0, due, false)
            };
            place.frame(&made_up, now * MS)
        };
        assert_eq!(frame(Some(100), 100, 150), play(100, false));
        assert_eq!(frame(Some(100), 81, 150), play(100, false));
        // The voice is behind anyway.
        assert_eq!(frame(Some(100), 80, 150), Frame::Skip);
        // It ran dry.
        assert_eq!(frame(Some(40), 60, 140), play(70, true));
        assert_eq!(frame(Some(40), 59, 140), Frame::Skip);
        assert_eq!(frame(None, 59, 140), Frame::Skip);
    }

    #[test]
    fn without_a_pause_only_one_frame_in_ten_is_left_out() {
        let frame = |nonstop, due| {
            let mut place = Place {
                spoken: Some(0),
                played: Some(100 * MS),
                quiet: 0,
                nonstop,
            };
            place.frame(&sound(0, due, false), 60 * MS)
        };
        assert_eq!(frame(NONSTOP - 1, 40), Frame::Skip);
        assert_eq!(frame(NONSTOP, 40), play(100, false));
        assert_eq!(frame(NONSTOP + 8, 40), play(100, false));
        assert_eq!(frame(NONSTOP + 9, 40), Frame::Skip);
        // Less than three frames can wait for a pause.
        assert_eq!(frame(NONSTOP - 1, 41), play(100, false));
        assert_eq!(frame(NONSTOP - 11, 0), play(100, false));
    }

    #[test]
    fn words_later_than_the_longest_hold_are_left_out() {
        let behind = |played| Place {
            spoken: Some(0),
            played: Some(played * MS),
            quiet: 0,
            nonstop: 0,
        };
        let frame = |played, due| behind(played).frame(&sound(0, due, false), 200 * MS);
        assert_eq!(frame(260, 0), play(260, false));
        assert_eq!(frame(261, 0), Frame::Skip);
        // This voice waits that long anyway.
        assert_eq!(frame(270, 260), play(270, false));
        assert_eq!(frame(280, 260), Frame::Skip);
    }
}
