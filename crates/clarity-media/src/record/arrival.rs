//! When the sound of a microphone arrived.
use std::time::Duration;

/// Sound may seem to arrive this much before its time. A driver hands over a whole piece
/// at once.
const AHEAD: Duration = Duration::from_millis(100);
/// And this much after it. As much can wait in the source while a computer is busy.
const BEHIND: Duration = Duration::from_millis(500);
/// Two sounds that follow each other can overlap by a rounding.
const SLACK: Duration = Duration::from_micros(100);

/// Keeps the time of a microphone close to the clock.
///
/// Its source counts samples, and looks at the clock only when it is far behind. But a
/// device that stopped can deliver the sound of that time later, and Windows fills it with
/// silence. A busy computer can also set the first time wrong, and some devices are a
/// little too fast. Every word after that would come too late. This moves them back, and
/// leaves out what would be there twice. When such a device stops once more, they would
/// come too early, so this moves them on as well.
#[derive(Default)]
pub(super) struct Arrival {
    /// How far everything is moved back by now, and how far on.
    back: Duration,
    on: Duration,
    /// There is sound up to here.
    until: Duration,
}

impl Arrival {
    /// The right time for this sound. None if there is sound for it already.
    pub(super) fn place(
        &mut self,
        at: Duration,
        length: Duration,
        now: Duration,
    ) -> Option<Duration> {
        let end = (at + length + self.on).saturating_sub(self.back);
        self.on += now.saturating_sub(end + BEHIND);
        if end > now + AHEAD {
            // The whole of this sound at least, so that the next one follows without a gap.
            self.back += length.max(end - now - AHEAD);
        }
        let at = (at + self.on).saturating_sub(self.back);
        if at + SLACK < self.until {
            return None;
        }
        self.until = at + length;
        Some(at)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ms(time: u64) -> Duration {
        Duration::from_millis(time)
    }

    /// The times that 10 ms of sound get, which say to begin at the first number and arrive
    /// at the second.
    fn place(arrival: &mut Arrival, sound: impl IntoIterator<Item = (u64, u64)>) -> Vec<u64> {
        let place = |(at, now)| arrival.place(ms(at), ms(10), ms(now));
        let placed = sound.into_iter().filter_map(place);
        placed.map(|at| at.as_millis() as u64).collect()
    }

    /// This many sounds without a gap, from this time on.
    fn sounds(from: u64, count: u64) -> Vec<u64> {
        (0..count).map(|n| from + n * 10).collect()
    }

    #[test]
    fn sound_keeps_its_time_while_its_source_is_right() {
        // It arrives on time, half a second late, or as if it were 90 ms early.
        for now in [|at| at + 10, |at| at + 510, |at| at - 80] {
            let times = sounds(300, 100);
            let sound = times.iter().map(|at| (*at, now(*at)));
            assert_eq!(place(&mut Arrival::default(), sound), times);
        }
        // All that waited for a busy computer comes at once.
        let sound = sounds(0, 50).into_iter().map(|at| (at, 500));
        assert_eq!(place(&mut Arrival::default(), sound), sounds(0, 50));
        // This device lost half a second of sound, and says so.
        let sound = [980, 990, 1_500, 1_510];
        let placed = place(&mut Arrival::default(), sound.map(|at| (at, at + 10)));
        assert_eq!(placed, sound);
        // 128 samples last 2,666,666.7 ns.
        let mut arrival = Arrival::default();
        let length = Duration::from_nanos(2_666_667);
        for at in [2_666_667, 5_333_333, 8_000_000].map(Duration::from_nanos) {
            assert_eq!(arrival.place(at, length, at), Some(at));
        }
    }

    #[test]
    fn a_source_that_began_with_a_wrong_time_is_put_right_at_once() {
        let sound = (0..100).map(|n| (500 + n * 10, 260 + n * 10));
        let placed = place(&mut Arrival::default(), sound);
        assert_eq!(placed, sounds(350, 100), "and not 240 ms too late");
    }

    #[test]
    fn words_are_in_time_again_after_a_device_stopped() {
        let mut arrival = Arrival::default();
        place(&mut arrival, (0..100).map(|n| (n * 10, n * 10 + 10)));
        // It stops for 700 ms, and then has the sound of all that time at once.
        let at_once = (0..70).map(|n| (1_700 + n * 10, 1_710));
        assert_eq!(place(&mut arrival, at_once), sounds(1_700, 11));
        // After that its time is 700 ms ahead.
        let goes_on = (0..100).map(|n| (2_400 + n * 10, 1_720 + n * 10));
        assert_eq!(place(&mut arrival, goes_on), sounds(1_810, 100));
        // It stops for 1,100 ms, and this sound is lost. Nothing says so.
        let goes_on = (0..100).map(|n| (3_400 + n * 10, 3_820 + n * 10));
        assert_eq!(place(&mut arrival, goes_on), sounds(3_310, 100));
    }

    #[test]
    fn a_device_that_is_too_fast_loses_only_short_moments() {
        // It gains 10 ms in every second.
        let sound = (0..3_000).map(|n| (n * 10, n * 99 / 10 + 10));
        let placed = place(&mut Arrival::default(), sound);
        assert_eq!(placed, sounds(0, 3_000 - 20), "without a gap");
    }
}
