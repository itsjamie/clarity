//! Per-track local speech classification on a bounded copy of post-gain PCM.
//! No audio leaves the streaming callback, and this never gates playback.
use crate::VoiceRxEvent;
use earshot::{Detector, FRAME_SIZE};
use gstreamer::{self as gst, prelude::*};
use std::{
    sync::Mutex,
    time::{Duration, Instant},
};
use tokio::sync::mpsc::UnboundedSender;

/// Quiet needs two consecutive voiced frames (Confirming, then Reported)
/// to notify the UI. A miss before confirmation returns to Quiet. Reported
/// suppresses further notifications for 250 ms and then requires a new
/// pair. Stream discontinuity clears the detector and all partial frames.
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
            (Self::Reported(until), _) if now < *until => return false,
            (_, false) => Self::Quiet,
            (Self::Confirming, true) => {
                *self = Self::Reported(now + Duration::from_millis(250));
                return true;
            }
            (_, true) => Self::Confirming,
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
                // A detector's context can persist into silence after local mute.
                // Require high confidence to reject transient predictions at
                // the start of a steady tone or a burst of stationary noise.
                let voiced =
                    score.as_f32() >= 0.95 && self.frame.iter().any(|s| s.unsigned_abs() > 128);
                report |= self.state.observe(voiced, now);
                self.frame.clear();
            }
        }
        report
    }
}

// A slow classifier may lose old frames but must never back up the mixer.
pub(crate) const BRANCH: &str = "queue max-size-time=80000000 leaky=downstream ! audioconvert ! audioresample ! audio/x-raw,format=S16LE,channels=1,rate=16000,layout=interleaved ! fakesink name=speech sync=false async=false enable-last-sample=false";

/// The branch can pass to another speaker, or to nobody whose speech counts.
pub(crate) fn monitor(
    bin: &gst::Bin,
    owner: impl Fn() -> Option<String> + Send + Sync + 'static,
    events: UnboundedSender<VoiceRxEvent>,
) -> Result<(), ()> {
    let speech = Mutex::new(Speech::default());
    bin.by_name("speech")
        .and_then(|e| e.static_pad("sink"))
        .ok_or(())?
        .add_probe(gst::PadProbeType::BUFFER, move |_, info| {
            if let Some(buffer) = info.buffer() {
                let now = Instant::now();
                let mut detector = speech.lock().expect("speech detector");
                let Some(track) = owner() else {
                    detector.reset();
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
                    let _ = events.send(VoiceRxEvent::Speech { track, at: now });
                }
            }
            gst::PadProbeReturn::Ok
        })
        .ok_or(())?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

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
        assert!(!state.observe(false, now));
        let next = now + Duration::from_millis(250);
        assert!(!state.observe(true, next));
        assert!(state.observe(true, next));
        assert!(!state.observe(false, next + Duration::from_millis(250)));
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
