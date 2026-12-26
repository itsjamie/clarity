//! Speech classification on this computer, of a bounded copy of what each
//! voice sounds like after its gain. That goes for the others as for your own
//! microphone, so it counts only while it can be heard. No audio leaves the
//! streaming callback, and this never gates anything.
use earshot::{Detector, FRAME_SIZE};
use gstreamer::{self as gst, prelude::*};
use std::{
    sync::Mutex,
    time::{Duration, Instant},
};

/// Quiet needs two consecutive voiced frames (Confirming, then Reported)
/// to notify the UI. A miss before confirmation returns to Quiet. Reported
/// refreshes every 80 ms while speech continues. A quiet frame ends the
/// run, so a fresh word needs its own confirmation. No terminal state.
/// A gap, a discontinuity or a new owner also clears all partial frames.
#[derive(Default, Debug, PartialEq, Eq)]
enum Detection {
    #[default]
    Quiet,
    Confirming,
    Reported(Instant),
}

impl Detection {
    fn observe(&mut self, speech: bool, now: Instant) -> bool {
        *self = match (&*self, speech) {
            (_, false) => Self::Quiet,
            (Self::Reported(until), true) if now < *until => return false,
            (Self::Confirming | Self::Reported(_), true) => {
                *self = Self::Reported(now + Duration::from_millis(80));
                return true;
            }
            (Self::Quiet, true) => Self::Confirming,
        };
        false
    }
}

#[derive(Default)]
struct Speech {
    model: Detector,
    frame: Vec<i16>,
    state: Detection,
}

impl Speech {
    fn reset(&mut self) {
        self.model.reset();
        self.frame.clear();
        self.state = Detection::Quiet;
    }

    fn push(&mut self, pcm: &[u8], now: Instant) -> bool {
        let mut report = false;
        for bytes in pcm.as_chunks::<2>().0 {
            self.frame.push(i16::from_le_bytes(*bytes));
            if self.frame.len() == FRAME_SIZE {
                let score = self.model.predict(self.frame.as_slice());
                let voiced = voiced(&self.frame, score.as_f32());
                report |= self.state.observe(voiced, now);
                self.frame.clear();
            }
        }
        report
    }
}

/// The model can carry confidence into silence and can take several syllables
/// to reach full confidence. Accept a likely onset when it also has distinct
/// peaks (a crest factor above 2.5). Steady tones and flat noise need the
/// higher confidence even at the start of a new stream.
fn voiced(frame: &[i16], confidence: f32) -> bool {
    if confidence < 0.75 {
        return false;
    }
    let peak = frame.iter().map(|s| s.unsigned_abs()).max().unwrap_or(0);
    if peak <= 128 || confidence >= 0.95 {
        return peak > 128;
    }
    let energy = frame.iter().map(|&s| f32::from(s).powi(2)).sum::<f32>();
    f32::from(peak).powi(2) * frame.len() as f32 > 2.5_f32.powi(2) * energy
}

// Both callers isolate this work behind a leaky queue. Only the receiving
// branch synchronizes to playout. Local detection follows capture directly.
pub(crate) const METER: &str = "audioconvert ! audioresample ! audio/x-raw,format=S16LE,channels=1,rate=16000,layout=interleaved ! fakesink name=speech sync=false async=false enable-last-sample=false";

pub(crate) fn capture() -> String {
    format!("queue max-size-time=80000000 leaky=downstream ! {METER}")
}

/// The branch can pass to another speaker, or to nobody whose speech counts.
pub(crate) fn monitor<T: Clone + PartialEq + Send + 'static>(
    bin: &gst::Bin,
    owner: impl Fn() -> Option<T> + Send + Sync + 'static,
    speaks: impl Fn(T, Instant) + Send + Sync + 'static,
) -> Result<(), ()> {
    let speech = Mutex::new((None, Speech::default()));
    bin.by_name("speech")
        .and_then(|e| e.static_pad("sink"))
        .ok_or(())?
        .add_probe(gst::PadProbeType::BUFFER, move |_, info| {
            if let Some(buffer) = info.buffer() {
                let now = Instant::now();
                let mut meter = speech.lock().expect("speech detector");
                let (previous, detector) = &mut *meter;
                let current = owner();
                if *previous != current {
                    detector.reset();
                    *previous = current.clone();
                }
                let Some(owner) = current else {
                    return gst::PadProbeReturn::Ok;
                };
                if buffer
                    .flags()
                    .intersects(gst::BufferFlags::DISCONT | gst::BufferFlags::GAP)
                {
                    detector.reset();
                }
                if !buffer.flags().contains(gst::BufferFlags::GAP)
                    && let Ok(map) = buffer.map_readable()
                    && detector.push(map.as_slice(), now)
                {
                    speaks(owner, now);
                }
            }
            gst::PadProbeReturn::Ok
        })
        .ok_or(())?;
    Ok(())
}

#[cfg(test)]
pub(crate) mod testing {
    use std::f64::consts::{PI, TAU};

    /// Two seconds of a made-up voice at this many samples a second: vowels
    /// one after the other, with a pitch that moves.
    pub fn voice(rate: u32) -> Vec<i16> {
        const VOWELS: [[f64; 3]; 5] = [
            [730.0, 1090.0, 2440.0],
            [270.0, 2290.0, 3010.0],
            [570.0, 840.0, 2410.0],
            [530.0, 1840.0, 2480.0],
            [300.0, 870.0, 2240.0],
        ];
        const WIDTHS: [f64; 3] = [90.0, 110.0, 170.0];
        let rate = f64::from(rate);
        let mut throat = 0.0;
        let mut mouth = [[0.0; 2]; 3];
        let sample = |n: u32| {
            let time = f64::from(n) / rate;
            throat += (125.0 + 25.0 * (time * 4.1).sin()) / rate;
            let pulse = if throat >= 1.0 { 1.0 } else { 0.0 };
            throat -= pulse;
            let syllable = time / 0.18;
            let vowel = VOWELS[syllable as usize % VOWELS.len()];
            let mut sound = 0.0;
            for ((pitch, width), [last, before]) in vowel.iter().zip(WIDTHS).zip(&mut mouth) {
                let decay = (-PI * width / rate).exp();
                let rings = 2.0 * decay * (TAU * pitch / rate).cos() * *last;
                let next = pulse + rings - decay * decay * *before;
                (*last, *before) = (next, *last);
                sound += next;
            }
            let loud = (PI * syllable.fract()).sin().sqrt();
            (sound * loud * 3_000.0) as i16
        };
        (0..2 * rate as u32).map(sample).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_voice_is_speech_from_its_first_word_on() {
        let mut speech = Speech::default();
        let start = Instant::now();
        let mut first = None;
        for (index, frame) in testing::voice(16_000).chunks(FRAME_SIZE).enumerate() {
            let pcm: Vec<u8> = frame.iter().flat_map(|s| s.to_le_bytes()).collect();
            let at = Duration::from_millis(index as u64 * 16);
            if speech.push(&pcm, start + at) {
                first.get_or_insert(at);
            }
        }
        assert!(
            first.is_some_and(|at| at < Duration::from_millis(150)),
            "{first:?}"
        );
    }

    #[test]
    fn confirmation_requires_adjacent_frames_and_limits_refreshes() {
        let mut state = Detection::default();
        let now = Instant::now();
        assert!(!state.observe(false, now));
        assert!(!state.observe(true, now));
        assert!(!state.observe(false, now));
        assert_eq!(state, Detection::Quiet);
        assert!(!state.observe(true, now));
        assert!(state.observe(true, now));
        assert!(!state.observe(true, now));
        let next = now + Duration::from_millis(80);
        assert!(!state.observe(true, next - Duration::from_millis(1)));
        assert!(state.observe(true, next));
        assert!(!state.observe(false, next));
        assert!(!state.observe(true, next));
        assert!(state.observe(true, next));
        assert!(!state.observe(false, next));
        assert_eq!(state, Detection::Quiet);
    }

    #[test]
    fn discontinuity_discards_incomplete_frames_and_pending_confirmation() {
        let mut speech = Speech::default();
        let now = Instant::now();
        assert!(!speech.push(&[0; FRAME_SIZE * 2 - 2], now));
        speech.state.observe(true, now);
        speech.reset();
        assert!(!speech.push(&[0; 2], now));
        assert_eq!(speech.frame.len(), 1);
        assert_eq!(speech.state, Detection::Quiet);
    }

    #[test]
    fn silence_tone_and_stationary_noise_are_not_speech() {
        let mut seed = 42u32;
        for signal in 0..3 {
            let mut speech = Speech::default();
            let now = Instant::now();
            for index in 0..125 {
                let mut frame = [0u8; FRAME_SIZE * 2];
                for (i, sample) in frame.as_chunks_mut::<2>().0.iter_mut().enumerate() {
                    seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
                    let value = match signal {
                        0 => 0,
                        1 => {
                            (5000.0
                                * ((index * FRAME_SIZE + i) as f64 * std::f64::consts::TAU * 440.0
                                    / 16000.0)
                                    .sin()) as i16
                        }
                        _ => (seed >> 16) as i16 / 4,
                    };
                    sample.copy_from_slice(&value.to_le_bytes());
                }
                assert!(
                    !speech.push(&frame, now + Duration::from_millis(index as u64 * 16)),
                    "signal {signal}, frame {index}"
                );
            }
        }
    }
}
