//! Local input check. Only the latest peak crosses the streaming thread.
use crate::VoiceInput;
use gstreamer::{self as gst, prelude::*};
use std::{
    sync::{Arc, Mutex, mpsc},
    thread,
    time::{Duration, Instant},
};

const UNAVAILABLE: &str = "Microphone test unavailable";
const LIMIT: Duration = Duration::from_secs(10);

/// Measuring starts at zero. Each decoded buffer replaces the peak.
/// Cancellation, capture failure, EOS and timeout enter Stopped. Late
/// samples cannot revive a stopped meter. Each test owns a fresh meter.
enum Meter {
    Measuring(f32),
    Stopped,
}

impl Meter {
    fn sample(&mut self, pcm: &[u8]) {
        if let Self::Measuring(peak) = self {
            let magnitude = pcm
                .as_chunks::<2>()
                .0
                .iter()
                .map(|bytes| i16::from_le_bytes(*bytes).unsigned_abs())
                .max()
                .unwrap_or(0);
            *peak = f32::from(magnitude) / 32768.0;
        }
    }

    fn stop(&mut self) {
        *self = Self::Stopped;
    }
}

/// A ten-second microphone check with no output device, encoder or network.
/// Dropping the handle signals the owning thread to close capture immediately.
pub struct MicTest {
    input: VoiceInput,
    meter: Arc<Mutex<Meter>>,
    stop: mpsc::SyncSender<()>,
}

impl MicTest {
    pub fn start(input: VoiceInput) -> Result<Self, String> {
        Self::start_for(input, LIMIT)
    }

    fn pipeline(
        input: VoiceInput,
        samples: Arc<Mutex<Meter>>,
        failed: mpsc::SyncSender<()>,
    ) -> Result<gst::Pipeline, String> {
        crate::ensure_gstreamer().map_err(|_| UNAVAILABLE)?;
        let pipeline = gst::parse::launch(&format!(
            "{} name=input ! {} \
             ! fakesink name=meter sync=false enable-last-sample=false",
            input.source(),
            input.processing().chain()
        ))
        .map_err(|_| UNAVAILABLE)?
        .downcast::<gst::Pipeline>()
        .map_err(|_| UNAVAILABLE)?;
        input
            .configure(&pipeline.by_name("input").ok_or(UNAVAILABLE)?)
            .map_err(|_| UNAVAILABLE)?;
        pipeline
            .by_name("meter")
            .and_then(|element| element.static_pad("sink"))
            .ok_or(UNAVAILABLE)?
            .add_probe(gst::PadProbeType::BUFFER, move |_, info| {
                if let Some(buffer) = info.buffer()
                    && let Ok(map) = buffer.map_readable()
                {
                    samples.lock().expect("mic meter").sample(map.as_slice());
                }
                gst::PadProbeReturn::Ok
            })
            .ok_or(UNAVAILABLE)?;
        pipeline
            .bus()
            .ok_or(UNAVAILABLE)?
            .set_sync_handler(move |_, message| {
                if matches!(
                    message.view(),
                    gst::MessageView::Error(_) | gst::MessageView::Eos(_)
                ) {
                    let _ = failed.try_send(());
                }
                gst::BusSyncReply::Drop
            });
        Ok(pipeline)
    }

    fn start_for(input: VoiceInput, limit: Duration) -> Result<Self, String> {
        let (stop, cancel) = mpsc::sync_channel(1);
        let failed = stop.clone();
        let meter = Arc::new(Mutex::new(Meter::Measuring(0.0)));
        let (reading, heard) = (meter.clone(), input.clone());
        let deadline = Instant::now() + limit;
        thread::Builder::new()
            .name("voice-mic-check".into())
            .spawn(move || {
                let Ok(pipeline) = Self::pipeline(heard, reading.clone(), failed) else {
                    reading.lock().expect("mic meter").stop();
                    return;
                };
                // Do not depend on UI polling, a running async runtime or
                // incoming samples to shut down an idle or unplugged input.
                if Instant::now() < deadline
                    && cancel.try_recv().is_err()
                    && pipeline.set_state(gst::State::Playing).is_ok()
                {
                    let _ = cancel.recv_timeout(deadline.saturating_duration_since(Instant::now()));
                }
                reading.lock().expect("mic meter").stop();
                let _ = pipeline.set_state(gst::State::Null);
            })
            .map_err(|_| UNAVAILABLE)?;
        Ok(Self { input, meter, stop })
    }

    pub fn input(&self) -> &VoiceInput {
        &self.input
    }

    /// Linear amplitude in 0..=1, or None once the check has ended.
    pub fn peak(&self) -> Option<f32> {
        match *self.meter.lock().expect("mic meter") {
            Meter::Measuring(value) => Some(value),
            Meter::Stopped => None,
        }
    }
}

impl Drop for MicTest {
    fn drop(&mut self) {
        let _ = self.stop.try_send(());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn meter_tracks_signed_peaks_and_rejects_late_buffers() {
        let mut meter = Meter::Measuring(0.0);
        meter.sample(&[1, 0, 0, 128]);
        assert!(matches!(meter, Meter::Measuring(1.0)));
        meter.sample(&[0, 64]);
        assert!(matches!(meter, Meter::Measuring(0.5)));
        meter.sample(&[0, 0]);
        assert!(matches!(meter, Meter::Measuring(0.0)));
        meter.stop();
        meter.sample(&[0, 64]);
        assert!(matches!(meter, Meter::Stopped));
    }

    #[test]
    fn microphone_meter_uses_the_selected_processing() {
        if !crate::VoiceProcessing::supported() {
            return;
        }
        let (tx, _) = mpsc::sync_channel(1);
        let meter = Arc::new(Mutex::new(Meter::Measuring(0.0)));
        let input = VoiceInput::Test(crate::VoiceProcessing {
            echo_cancellation: true,
            noise_suppression: true,
            automatic_gain: true,
        });
        let pipeline = MicTest::pipeline(input, meter, tx).unwrap();
        let dsp = pipeline.by_name("processing").unwrap();
        assert!(dsp.property::<bool>("noise-suppression"));
        assert!(dsp.property::<bool>("gain-control"));
        // Nothing plays in a test, so there is no echo to take out.
        assert!(!dsp.property::<bool>("echo-cancel"));
        assert_eq!(
            dsp.static_pad("src")
                .unwrap()
                .peer()
                .unwrap()
                .parent_element()
                .unwrap()
                .name(),
            "meter"
        );
    }

    #[test]
    fn synthetic_input_registers_and_dropping_the_check_stops_capture() {
        crate::ensure_gstreamer().unwrap();
        let test = MicTest::start(VoiceInput::TEST).unwrap();
        let deadline = Instant::now() + Duration::from_secs(4);
        while test.peak().unwrap() <= 0.0 {
            assert!(Instant::now() < deadline);
            thread::sleep(Duration::from_millis(10));
        }
        let meter = test.meter.clone();
        drop(test);
        while !matches!(*meter.lock().unwrap(), Meter::Stopped) {
            assert!(Instant::now() < deadline);
            thread::sleep(Duration::from_millis(10));
        }
    }

    #[test]
    fn synthetic_input_times_out_without_ui_polling() {
        crate::ensure_gstreamer().unwrap();
        let test = MicTest::start_for(VoiceInput::TEST, Duration::from_millis(250)).unwrap();
        thread::sleep(Duration::from_secs(1));
        assert_eq!(test.peak(), None);
    }
}
