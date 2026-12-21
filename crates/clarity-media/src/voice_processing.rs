//! Settings are fixed for the lifetime of a local test or call.
//! Both use the same mono PCM conversion and processing before the meter
//! or the transmission gate. No media is opened by capability detection.
use gstreamer as gst;

#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
pub struct VoiceProcessing {
    pub noise_suppression: bool,
    pub automatic_gain: bool,
}

impl VoiceProcessing {
    pub const OFF: Self = Self {
        noise_suppression: false,
        automatic_gain: false,
    };

    pub fn supported() -> bool {
        crate::ensure_gstreamer().is_ok() && gst::ElementFactory::make("webrtcdsp").build().is_ok()
    }

    pub fn echo_supported() -> bool {
        use gst::prelude::*;
        Self::supported()
            && gst::ElementFactory::make("webrtcechoprobe").build().is_ok()
            && gst::ElementFactory::make("audiomixer")
                .build()
                .is_ok_and(|mix| {
                    mix.find_property("force-live").is_some()
                        && mix.find_property("ignore-inactive-pads").is_some()
                })
    }

    pub(crate) fn chain(self) -> String {
        self.capture_chain(None)
    }

    pub(crate) fn capture_chain(self, probe: Option<&str>) -> String {
        let pcm = "audioconvert ! audioresample ! audio/x-raw,format=S16LE,layout=interleaved,rate=48000,channels=1";
        if self == Self::OFF && probe.is_none() {
            return pcm.into();
        }
        let echo = probe.map_or_else(
            || "echo-cancel=false".into(),
            |name| format!("echo-cancel=true probe={name}"),
        );
        format!(
            "{pcm} ! webrtcdsp name=processing {echo} high-pass-filter=false noise-suppression={} gain-control={}",
            self.noise_suppression, self.automatic_gain
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gst::prelude::*;
    use std::sync::{Arc, Mutex};

    #[test]
    fn disabled_processing_never_requires_the_plugin() {
        assert!(!VoiceProcessing::default().chain().contains("webrtcdsp"));
    }

    #[test]
    fn noise_and_gain_are_independent_and_never_bind_an_echo_probe() {
        if !VoiceProcessing::supported() {
            return;
        }
        for (noise_suppression, automatic_gain) in [(true, false), (false, true), (true, true)] {
            let settings = VoiceProcessing {
                noise_suppression,
                automatic_gain,
            };
            let bin = gst::parse::bin_from_description(&settings.chain(), true).unwrap();
            let dsp = bin.by_name("processing").unwrap();
            assert_eq!(dsp.property::<bool>("noise-suppression"), noise_suppression);
            assert_eq!(dsp.property::<bool>("gain-control"), automatic_gain);
            assert!(!dsp.property::<bool>("echo-cancel"));
        }
    }

    // Feed 4 seconds of generated 10 ms frames without a wall clock or
    // devices. Measure the final second after the estimator has settled.
    fn rms(settings: VoiceProcessing, wave: &str, volume: f64) -> f64 {
        let pipeline = gst::parse::launch(&format!(
            "audiotestsrc wave={wave} volume={volume} samplesperbuffer=480 num-buffers=400 ! {} ! fakesink name=out sync=false",
            settings.chain()
        )).unwrap().downcast::<gst::Pipeline>().unwrap();
        let energy = Arc::new(Mutex::new(Vec::new()));
        let samples = energy.clone();
        pipeline
            .by_name("out")
            .unwrap()
            .static_pad("sink")
            .unwrap()
            .add_probe(gst::PadProbeType::BUFFER, move |_, info| {
                if let Some(buffer) = info.buffer()
                    && let Ok(map) = buffer.map_readable()
                {
                    samples.lock().unwrap().extend(
                        map.as_slice()
                            .as_chunks::<2>()
                            .0
                            .iter()
                            .map(|b| f64::from(i16::from_le_bytes(*b)).powi(2)),
                    );
                }
                gst::PadProbeReturn::Ok
            })
            .unwrap();
        pipeline.set_state(gst::State::Playing).unwrap();
        let result = pipeline.bus().unwrap().timed_pop_filtered(
            gst::ClockTime::from_seconds(10),
            &[gst::MessageType::Error, gst::MessageType::Eos],
        );
        pipeline.set_state(gst::State::Null).unwrap();
        assert_eq!(result.unwrap().type_(), gst::MessageType::Eos);
        let energy = energy.lock().unwrap();
        assert!(energy.len() >= 144_000);
        (energy.iter().rev().take(48_000).sum::<f64>() / 48_000.0).sqrt()
    }

    #[test]
    fn noise_suppression_attenuates_stationary_noise() {
        if !VoiceProcessing::supported() {
            return;
        }
        let raw = rms(VoiceProcessing::OFF, "white-noise", 0.08);
        let filtered = rms(
            VoiceProcessing {
                noise_suppression: true,
                automatic_gain: false,
            },
            "white-noise",
            0.08,
        );
        println!("white noise RMS {raw:.1} -> {filtered:.1}");
        assert!(raw > 100.0 && filtered > 0.0 && filtered < raw * 0.85);
    }

    #[test]
    fn automatic_gain_changes_a_quiet_signal() {
        if !VoiceProcessing::supported() {
            return;
        }
        let raw = rms(VoiceProcessing::OFF, "sine", 0.01);
        let adjusted = rms(
            VoiceProcessing {
                noise_suppression: false,
                automatic_gain: true,
            },
            "sine",
            0.01,
        );
        println!("quiet sine RMS {raw:.1} -> {adjusted:.1}");
        assert!(raw > 0.0 && adjusted > raw * 1.1);
    }
}
