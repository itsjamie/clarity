//! What is done to a microphone before anyone hears it. A local test and a
//! call use the same mono PCM conversion and the same element, before the
//! meter or the transmission gate. A call can change it while it runs.
//! No media is opened by capability detection.
use gstreamer as gst;

#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
pub struct VoiceProcessing {
    /// Takes what the speakers play out of the microphone.
    pub echo_cancellation: bool,
    pub noise_suppression: bool,
    pub automatic_gain: bool,
}

impl VoiceProcessing {
    pub const OFF: Self = Self {
        echo_cancellation: false,
        noise_suppression: false,
        automatic_gain: false,
    };

    /// Everything this computer can do. A call starts with all of it, as
    /// the browser client does.
    pub fn available() -> Self {
        let supported = Self::supported();
        Self {
            echo_cancellation: supported && Self::echo_supported(),
            noise_suppression: supported,
            automatic_gain: supported,
        }
    }

    pub fn supported() -> bool {
        crate::ensure_gstreamer().is_ok() && gst::ElementFactory::make("webrtcdsp").build().is_ok()
    }

    pub fn echo_supported() -> bool {
        Self::supported() && gst::ElementFactory::make("webrtcechoprobe").build().is_ok()
    }

    /// The parts of this choice that this computer can do.
    #[must_use]
    pub fn within(self, available: Self) -> Self {
        Self {
            echo_cancellation: self.echo_cancellation && available.echo_cancellation,
            noise_suppression: self.noise_suppression && available.noise_suppression,
            automatic_gain: self.automatic_gain && available.automatic_gain,
        }
    }

    pub(crate) fn chain(self) -> String {
        self.capture_chain(None)
    }

    pub(crate) fn capture_chain(self, probe: Option<&str>) -> String {
        format!(
            "audioconvert ! audioresample ! audio/x-raw,format=S16LE,layout=interleaved,rate=48000,channels=1 ! {}",
            self.element(probe)
        )
    }

    /// The one element that differs. Echo cancellation needs the probe that
    /// hears what the speakers play, so a microphone test goes without.
    pub(crate) fn element(self, probe: Option<&str>) -> String {
        let echo = probe
            .filter(|_| self.echo_cancellation)
            .map(|name| format!("echo-cancel=true probe={name}"));
        if echo.is_none() && !self.noise_suppression && !self.automatic_gain {
            return "identity name=processing silent=true".into();
        }
        format!(
            "webrtcdsp name=processing {} high-pass-filter=false noise-suppression={} gain-control={}",
            echo.as_deref().unwrap_or("echo-cancel=false"),
            self.noise_suppression,
            self.automatic_gain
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
        assert!(
            !VoiceProcessing::OFF
                .element(Some("x"))
                .contains("webrtcdsp")
        );
    }

    #[test]
    fn echo_cancellation_needs_both_the_choice_and_a_playback_reference() {
        let echo = VoiceProcessing {
            echo_cancellation: true,
            ..VoiceProcessing::OFF
        };
        assert!(echo.element(Some("x")).contains("echo-cancel=true probe=x"));
        assert!(!echo.element(None).contains("webrtcdsp"));
        let noise = VoiceProcessing {
            noise_suppression: true,
            ..echo
        };
        assert!(noise.element(None).contains("echo-cancel=false"));
        assert!(
            VoiceProcessing {
                echo_cancellation: false,
                ..noise
            }
            .element(Some("x"))
            .contains("echo-cancel=false")
        );
    }

    #[test]
    fn a_choice_is_limited_to_what_the_computer_can_do() {
        let all = VoiceProcessing {
            echo_cancellation: true,
            noise_suppression: true,
            automatic_gain: true,
        };
        let no_echo = VoiceProcessing {
            echo_cancellation: false,
            ..all
        };
        assert_eq!(all.within(no_echo), no_echo);
        assert_eq!(no_echo.within(all), no_echo);
        assert_eq!(all.within(VoiceProcessing::OFF), VoiceProcessing::OFF);
    }

    #[test]
    fn noise_and_gain_are_independent_and_never_bind_an_echo_probe() {
        if !VoiceProcessing::supported() {
            return;
        }
        for (noise_suppression, automatic_gain) in [(true, false), (false, true), (true, true)] {
            let settings = VoiceProcessing {
                echo_cancellation: true,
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
                ..VoiceProcessing::OFF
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
                automatic_gain: true,
                ..VoiceProcessing::OFF
            },
            "sine",
            0.01,
        );
        println!("quiet sine RMS {raw:.1} -> {adjusted:.1}");
        assert!(raw > 0.0 && adjusted > raw * 1.1);
    }
}
