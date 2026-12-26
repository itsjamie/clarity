//! Which pictures of a screen are recorded.
use std::time::Duration;

/// How long one is seen at 30 a second.
pub(super) const PICTURE: Duration = Duration::from_nanos(1_000_000_000 / 30);
/// No screen delivers its pictures exactly on time.
const EARLY: Duration = Duration::from_millis(8);
/// The most between two key frames. A player can only begin with one.
const GROUP: Duration = Duration::from_secs(2);
/// A busy computer loses the pictures of such a moment now and then.
const HITCH: Duration = Duration::from_millis(250);

/// Takes up to 30 pictures a second, however many come.
///
/// - New: the first picture is taken, as a key frame.
/// - Rolling: a picture is taken once it is due. The time that late ones lose is not
///   made up for. One becomes a key frame if the next might come too late for that.
///
/// No state is terminal.
#[derive(Debug, Default, PartialEq, Eq)]
pub(super) enum Film {
    #[default]
    New,
    Rolling {
        last: Duration,
        due: Duration,
        key: Duration,
    },
}

impl Film {
    /// Whether the picture of this moment is a key frame. None if it is left out.
    pub(super) fn takes(&mut self, at: Duration) -> Option<bool> {
        let (due, key) = match *self {
            Self::New => (at, None),
            Self::Rolling { due, .. } if at + EARLY < due => return None,
            Self::Rolling { last, due, key } => {
                // The next one may take twice as long as this one did.
                let next = at + (2 * at.saturating_sub(last)).max(HITCH);
                (due, (next <= key + GROUP).then_some(key))
            }
        };
        *self = Self::Rolling {
            last: at,
            due: (due + PICTURE).max(at),
            key: key.unwrap_or(at),
        };
        Some(key.is_none())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ms(time: u64) -> Duration {
        Duration::from_millis(time)
    }

    /// The times of the pictures that are taken, and of the key frames among them.
    fn film(pictures: impl IntoIterator<Item = Duration>) -> (Vec<Duration>, Vec<Duration>) {
        let mut film = Film::default();
        let (mut taken, mut keys) = (Vec::new(), Vec::new());
        for at in pictures {
            if let Some(key) = film.takes(at) {
                taken.push(at);
                keys.extend(key.then_some(at));
            }
        }
        (taken, keys)
    }

    #[test]
    fn a_new_film_begins_with_a_key_frame() {
        let mut film = Film::default();
        assert_eq!(film.takes(ms(700)), Some(true));
        let rolling = Film::Rolling {
            last: ms(700),
            due: ms(700) + PICTURE,
            key: ms(700),
        };
        assert_eq!(film, rolling);
        assert_eq!(film.takes(ms(710)), None);
        assert_eq!(film, rolling, "a picture that is left out changes nothing");
    }

    #[test]
    fn every_screen_gives_30_pictures_a_second() {
        for rate in [30, 48, 60, 75, 144, 240] {
            let pictures = (0..rate * 10).map(|n| ms(n * 1_000 / rate));
            let (taken, _) = film(pictures);
            let expected = 300 * rate.min(30) as usize / 30;
            assert!(
                taken.len().abs_diff(expected) <= 1,
                "{rate}: {}",
                taken.len()
            );
        }
    }

    #[test]
    fn pictures_that_are_a_little_early_or_late_are_all_taken() {
        // Every other one comes 7 ms too soon, and one waited for half a picture.
        let late = |n: u64| if n == 40 { 17 } else { 7 * (n % 2) };
        let pictures = (0..90).map(|n| ms(20 + n * 100 / 3 - 7 + late(n)));
        assert_eq!(film(pictures).0.len(), 90);
    }

    #[test]
    fn after_a_pause_nothing_is_made_up_for() {
        let pictures = (0..100).map(|n| ms(if n == 0 { 0 } else { 5_000 + n * 5 }));
        assert!(film(pictures).0.len() <= 1 + 15 + 1);
    }

    #[test]
    fn key_frames_are_never_more_than_two_seconds_apart() {
        // A quick screen, one that loses six pictures in a row now and then, one that stands
        // still under Linux, and a slow computer whose pictures take from 60 to 140 ms.
        for picture in [
            |n: u64| n * 100 / 3,
            |n| (n + n / 59 * 6) * 100 / 3,
            |n| n * 500 + 130,
            |n| n * 100 + n * 7 % 5 * 10,
        ] {
            let pictures: Vec<_> = (0..200).map(|n| ms(picture(n))).collect();
            let (taken, keys) = film(pictures);
            let end = taken.last().copied();
            let ends = keys.iter().skip(1).copied().chain(end);
            for (key, next) in keys.iter().zip(ends) {
                assert!(next - *key <= GROUP, "{key:?} to {next:?}");
            }
            let least = end.unwrap().as_secs() / 2;
            assert!(
                keys.len() as u64 <= least * 3 / 2 + 2,
                "no more than useful"
            );
        }
    }
}
