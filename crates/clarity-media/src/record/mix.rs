//! The sound of a screen recording: an app, a microphone, or both as one.
use super::pipeline::{END, WAIT};
use crate::{VoiceInput, voice_rx::PCM, voice_speech};
use gstreamer::{self as gst, prelude::*};
use std::{
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

/// The sources come from the elements named `app` and `microphone`. Silence of its own keeps
/// the mixer going while an app is silent.
///
/// A source does not notice when it loses less than half a second, and is behind from then
/// on. An app that stops its sound for a moment is enough for that. The mixer leaves out
/// what is later than it waits, so it waits longer than that.
pub(super) fn description(app: bool, microphone: Option<&VoiceInput>) -> String {
    let mut mix = format!(
        "audiomixer name=mix latency=600000000 ignore-inactive-pads=true ! {PCM} \
         ! opusenc name=sound audio-type=generic bitrate=96000 ! {END} \
         audiotestsrc is-live=true wave=silence samplesperbuffer=480 ! {PCM} ! mix.sink_0"
    );
    if app {
        mix += &format!(" {WAIT} name=heard ! audioconvert ! audioresample ! {PCM} ! mix.sink_1");
    }
    if let Some(input) = microphone {
        mix += &format!(
            " {} name=microphone ! {WAIT} ! {} ! tee name=voice ! queue ! audioconvert ! {PCM} \
             ! mix.sink_2 voice. ! {}",
            input.source(),
            input.processing().chain(),
            voice_speech::capture(),
        );
    }
    mix
}

/// How loud the app is, from 0 to 1. Both would be hard to understand at once, and
/// together too loud for the file. So the app steps back while somebody speaks, and
/// comes back slowly once they have been silent for a moment.
struct Backdrop {
    volume: f64,
    spoken: Option<Instant>,
}

impl Backdrop {
    const QUIET: f64 = 0.25;
    /// Longer than between two words, and than between two reports of speech.
    const MOMENT: Duration = Duration::from_millis(600);

    /// For the next 10 ms.
    fn next(&mut self, now: Instant) -> f64 {
        let speech = |at| now.saturating_duration_since(at) < Self::MOMENT;
        self.volume = if self.spoken.is_some_and(speech) {
            (self.volume * 0.7).max(Self::QUIET)
        } else {
            (self.volume * 1.02).min(1.0)
        };
        self.volume
    }
}

/// Lets the app step back while somebody speaks. None if a part is missing.
pub(super) fn step_back(pipeline: &gst::Pipeline) -> Option<()> {
    let mix = pipeline.by_name("mix")?;
    let app = mix.static_pad("sink_1")?;
    let backdrop = Arc::new(Mutex::new(Backdrop {
        volume: 1.0,
        spoken: None,
    }));
    let speech = backdrop.clone();
    let spoken = move |(), at| speech.lock().expect("backdrop").spoken = Some(at);
    voice_speech::monitor(pipeline.upcast_ref(), || Some(()), spoken).ok()?;
    mix.static_pad("src")?
        .add_probe(gst::PadProbeType::BUFFER, move |_, _| {
            let volume = backdrop.lock().expect("backdrop").next(Instant::now());
            app.set_property("volume", volume);
            gst::PadProbeReturn::Ok
        })?;
    Some(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_app_steps_back_at_once_and_comes_back_slowly() {
        let start = Instant::now();
        let mut backdrop = Backdrop {
            volume: 1.0,
            spoken: None,
        };
        let mut after = |time| backdrop.next(start + Duration::from_millis(time));
        assert_eq!(after(0), 1.0);
        assert_eq!(after(10), 1.0, "nobody speaks");

        let mut backdrop = Backdrop {
            volume: 1.0,
            spoken: Some(start),
        };
        let mut after = |time| backdrop.next(start + Duration::from_millis(time));
        let down: Vec<_> = (0..60).map(|n| after(n * 10)).collect();
        assert!(down[0] > 0.5, "not in one step, which would click");
        assert!(down[4..].iter().all(|volume| *volume == Backdrop::QUIET));
        let up: Vec<_> = (60..160).map(|n| after(n * 10)).collect();
        assert!(up.is_sorted() && up[20] < 0.5);
        assert_eq!(up[99], 1.0, "within a second");
    }
}
