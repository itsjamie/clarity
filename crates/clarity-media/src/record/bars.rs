//! How loud a recording is over its length, as the bars of a voice message.
//!
//! A message has to look the same wherever it was recorded, so the browser makes
//! its bars by the same steps:
//!
//! 1. Cut the sound into pieces of 100 ms. The rest at the end is a piece too.
//! 2. The loudness of a piece is the root of the mean of the squares of its samples,
//!    where a sample goes from -1 to 1. In decibels that is 20 × log10(loudness).
//! 3. Its level is (decibels + 54) × 31 / 48, rounded to the nearest whole number
//!    and kept within 0 and 31. So a quiet room (-54 dB or less) is 0, quiet speech
//!    (about -40 dB) is 9, and what is as loud as -6 dB or more is 31.
//! 4. Up to 64 pieces have a bar each, as high as their level. More of them share 64
//!    bars: bar n, counted from 0, stands for the pieces from n × pieces / 64 up to,
//!    but not with, (n + 1) × pieces / 64, both rounded down. It is as high as the
//!    mean of their levels, rounded up.
//!
//! Rounding up keeps a short word visible beside a long silence. The mean shows where
//! somebody speaks a lot. The loudest piece would not: in a long message, every bar has
//! one.

/// A server takes no more.
const BARS: usize = 64;
const LOUDEST: f64 = 31.0;

/// Measures sound while it is recorded.
pub(super) struct Meter {
    /// Samples in 100 ms, of all channels together.
    piece: usize,
    /// How many samples there are of the next piece, and the sum of their squares.
    begun: usize,
    squares: f64,
    levels: Vec<u8>,
}

impl Meter {
    /// For 48,000 samples a second of each channel.
    pub(super) fn new(channels: usize) -> Self {
        Self {
            piece: 4_800 * channels,
            begun: 0,
            squares: 0.0,
            levels: Vec::new(),
        }
    }

    /// The next samples, as S16LE.
    pub(super) fn hear(&mut self, pcm: &[u8]) {
        for sample in pcm.as_chunks::<2>().0 {
            self.squares += (f64::from(i16::from_le_bytes(*sample)) / 32_768.0).powi(2);
            self.begun += 1;
            if self.begun == self.piece {
                self.finish_piece();
            }
        }
    }

    fn finish_piece(&mut self) {
        self.levels.push(level(self.squares / self.begun as f64));
        (self.begun, self.squares) = (0, 0.0);
    }

    /// One number from 0 to 31 for every 100 ms so far.
    pub(super) fn levels(&self) -> &[u8] {
        &self.levels
    }

    pub(super) fn bars(mut self) -> Vec<u8> {
        if self.begun > 0 {
            self.finish_piece();
        }
        bars(&self.levels)
    }
}

fn level(mean_square: f64) -> u8 {
    // The logarithm of silence is less than any number, and becomes 0 here.
    let decibels = 10.0 * mean_square.log10();
    ((decibels + 54.0) * LOUDEST / 48.0)
        .round()
        .clamp(0.0, LOUDEST) as u8
}

fn bars(levels: &[u8]) -> Vec<u8> {
    let count = levels.len().min(BARS);
    let bar = |n: usize| {
        let part = &levels[n * levels.len() / count..(n + 1) * levels.len() / count];
        let sum: usize = part.iter().map(|level| usize::from(*level)).sum();
        sum.div_ceil(part.len()) as u8
    };
    (0..count).map(bar).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A tone of this loudness, measured in decibels.
    fn tone(decibels: f64, samples: usize) -> Vec<u8> {
        let peak = 32_768.0 * 10f64.powf(decibels / 20.0) * 2f64.sqrt();
        let sample = |n: usize| (n as f64 * std::f64::consts::TAU / 48.0).sin() * peak;
        let pcm = (0..samples).map(|n| (sample(n).round() as i16).to_le_bytes());
        pcm.flatten().collect()
    }

    fn level_of(decibels: f64) -> u8 {
        let mut meter = Meter::new(1);
        meter.hear(&tone(decibels, 4_800));
        assert_eq!(meter.levels().len(), 1);
        meter.levels()[0]
    }

    #[test]
    fn silence_is_flat_and_quiet_speech_can_be_seen() {
        let mut silence = Meter::new(1);
        silence.hear(&[0; 9_600]);
        assert_eq!(silence.levels(), [0]);
        let heard = [-70.0, -54.0, -50.0, -40.0, -29.0, -20.0, -6.0, -3.1].map(level_of);
        assert_eq!(heard, [0, 0, 3, 9, 16, 22, 31, 31]);
    }

    #[test]
    fn every_100_ms_has_a_level_however_the_sound_arrives() {
        let sound = [tone(-20.0, 4_800), tone(-40.0, 4_800), tone(-29.0, 480)].concat();
        let mut whole = Meter::new(1);
        whole.hear(&sound);
        assert_eq!(whole.levels(), [22, 9], "the third piece is not full yet");
        let mut parts = Meter::new(1);
        for part in sound.chunks(2 * 441) {
            parts.hear(part);
        }
        assert_eq!(parts.levels(), whole.levels());
        assert_eq!(whole.bars(), [22, 9, 16]);
        assert_eq!(parts.bars(), [22, 9, 16]);

        // Two channels come in turns and last half as long.
        let mut stereo = Meter::new(2);
        stereo.hear(&tone(-20.0, 9_600));
        assert_eq!(stereo.levels(), [22]);
        assert!(Meter::new(1).bars().is_empty());
    }

    #[test]
    fn a_long_recording_shares_64_bars_and_a_short_one_does_not() {
        let rising: Vec<u8> = (0..64).map(|n| n / 3).collect();
        assert_eq!(bars(&rising), rising);
        assert_eq!(bars(&rising[..5]), rising[..5]);

        // Every bar of 128 pieces is the mean of two, rounded up.
        let steps: Vec<u8> = (0..128).map(|n| n / 5).collect();
        let pairs: Vec<u8> = (0..64)
            .map(|n: u8| (2 * n / 5 + (2 * n + 1) / 5).div_ceil(2))
            .collect();
        assert_eq!(bars(&steps), pairs);

        // Ten minutes with one word in them.
        let mut word = vec![0; 6_000];
        word[3_000] = 20;
        let bars = bars(&word);
        assert_eq!(bars.len(), 64);
        assert_eq!(bars.iter().filter(|bar| **bar > 0).count(), 1);
        assert_eq!(bars[32], 1, "3000 is in the pieces from 3000 to 3093");
    }

    #[test]
    fn pieces_that_do_not_divide_evenly_are_each_in_one_bar() {
        for pieces in [65, 100, 127, 1_001] {
            for loud in 0..pieces {
                let mut levels = vec![0; pieces];
                levels[loud] = 31;
                let seen = bars(&levels).iter().filter(|bar| **bar > 0).count();
                assert_eq!(seen, 1, "piece {loud} of {pieces}");
            }
        }
    }
}
