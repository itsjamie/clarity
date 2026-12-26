//! A short sound, to hear that the chosen speakers work.
use crate::VoiceOutput;
use gstreamer::{self as gst, ClockTime, prelude::*};
use std::{
    f64::consts::TAU,
    str::FromStr,
    sync::{Arc, Mutex, mpsc},
    thread,
    time::Duration,
};

const RATE: f64 = 48_000.0;
const PCM: &str = "audio/x-raw,format=S16LE,rate=48000,channels=1,layout=interleaved";
/// Speakers that have not played all of it by then don't work.
const LIMIT: Duration = Duration::from_secs(5);

/// How the sound goes. Playing ends once, and the others are terminal. The
/// speakers have played it to its end, or they could not.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TestSound {
    Playing,
    Played,
    Failed,
}

/// Plays the sound once, beside a call that may be going on. Dropping it ends
/// the sound early.
pub struct SpeakerTest {
    sound: Arc<Mutex<TestSound>>,
    end: mpsc::SyncSender<TestSound>,
}

impl SpeakerTest {
    pub fn start(output: VoiceOutput) -> Self {
        Self::start_with(output, notes(), LIMIT)
    }

    fn start_with(output: VoiceOutput, samples: Vec<i16>, limit: Duration) -> Self {
        // The first reason to end counts. Whatever comes after it finds no room.
        let (end, ended) = mpsc::sync_channel(1);
        let sound = Arc::new(Mutex::new(TestSound::Playing));
        let test = Self {
            sound: sound.clone(),
            end: end.clone(),
        };
        let tell = move |how| *sound.lock().expect("speaker test") = how;
        let play = {
            let tell = tell.clone();
            move || {
                let Ok(pipeline) = pipeline(&output, &samples, end) else {
                    return tell(TestSound::Failed);
                };
                let how = match pipeline.set_state(gst::State::Playing) {
                    Ok(_) => ended.recv_timeout(limit).unwrap_or(TestSound::Failed),
                    Err(_) => TestSound::Failed,
                };
                tell(how);
                let _ = pipeline.set_state(gst::State::Null);
            }
        };
        let worker = thread::Builder::new().name("speaker-test".into());
        if worker.spawn(play).is_err() {
            tell(TestSound::Failed);
        }
        test
    }

    pub fn sound(&self) -> TestSound {
        *self.sound.lock().expect("speaker test")
    }
}

impl Drop for SpeakerTest {
    fn drop(&mut self) {
        let _ = self.end.try_send(TestSound::Played);
    }
}

fn pipeline(
    output: &VoiceOutput,
    samples: &[i16],
    end: mpsc::SyncSender<TestSound>,
) -> Result<gst::Pipeline, ()> {
    crate::ensure_gstreamer().map_err(|_| ())?;
    let description = "appsrc name=sound format=time ! audioconvert ! audioresample name=feed";
    let pipeline = gst::parse::launch(description)
        .map_err(|_| ())?
        .downcast::<gst::Pipeline>()
        .map_err(|_| ())?;
    let sink = output.sink()?;
    if sink.has_property("continue-on-error") {
        // A call goes on in silence. Here that would look like success.
        sink.set_property("continue-on-error", false);
    }
    pipeline.add(&sink).map_err(|_| ())?;
    let feed = pipeline.by_name("feed").ok_or(())?;
    feed.link(&sink).map_err(|_| ())?;
    pipeline
        .bus()
        .ok_or(())?
        .set_sync_handler(move |_, message| {
            let how = match message.view() {
                gst::MessageView::Eos(_) => Some(TestSound::Played),
                gst::MessageView::Error(_) => Some(TestSound::Failed),
                // Such as when the system has no speakers at all.
                gst::MessageView::Warning(warning)
                    if warning.error().is::<gst::ResourceError>() =>
                {
                    Some(TestSound::Failed)
                }
                _ => None,
            };
            if let Some(how) = how {
                let _ = end.try_send(how);
            }
            gst::BusSyncReply::Drop
        });
    let source = pipeline.by_name("sound").ok_or(())?;
    source.set_property("caps", gst::Caps::from_str(PCM).map_err(|_| ())?);
    let bytes: Vec<u8> = samples.iter().flat_map(|s| s.to_le_bytes()).collect();
    let mut buffer = gst::Buffer::from_slice(bytes);
    let whole = buffer.get_mut().ok_or(())?;
    whole.set_pts(ClockTime::ZERO);
    let length = samples.len() as f64 / RATE;
    whole.set_duration(ClockTime::from_seconds_f64(length));
    for (action, with) in [("push-buffer", &[&buffer as _][..]), ("end-of-stream", &[])] {
        let taken: gst::FlowReturn = source.emit_by_name(action, with);
        taken.into_result().map_err(|_| ())?;
    }
    Ok(pipeline)
}

/// Two soft notes, the second a fifth higher. The same as in the browser.
fn notes() -> Vec<i16> {
    const PITCHES: [f64; 2] = [523.25, 783.99];
    const LEAD: f64 = 0.1;
    const APART: f64 = 0.22;
    const RISE: f64 = 0.02;
    const LENGTH: f64 = 0.8;
    const PEAK: f64 = 0.2;
    /// Too quiet to hear, so nothing clicks when a note ends.
    const END: f64 = 0.001;
    let note = |pitch: f64, at: f64| {
        let volume = match at {
            ..0.0 | LENGTH.. => return 0.0,
            ..RISE => PEAK * at / RISE,
            _ => PEAK * (END / PEAK).powf((at - RISE) / (LENGTH - RISE)),
        };
        volume * (TAU * pitch * at).sin()
    };
    let last = LEAD + APART + LENGTH;
    (0..(last * RATE).ceil() as usize)
        .map(|sample| {
            let now = sample as f64 / RATE - LEAD;
            let both = note(PITCHES[0], now) + note(PITCHES[1], now - APART);
            (both * f64::from(i16::MAX)) as i16
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::AudioDevice;
    use std::time::Instant;

    fn outcome(test: &SpeakerTest) -> TestSound {
        let start = Instant::now();
        while test.sound() == TestSound::Playing {
            assert!(start.elapsed() < Duration::from_secs(20), "it never ends");
            thread::sleep(Duration::from_millis(5));
        }
        test.sound()
    }

    #[test]
    fn the_sound_is_short_soft_and_starts_and_ends_in_silence() {
        let sound = notes();
        let seconds = sound.len() as f64 / RATE;
        assert!((1.0..1.3).contains(&seconds), "{seconds} s");
        let peak = |part: &[i16]| part.iter().map(|s| s.unsigned_abs()).max().unwrap();
        assert!((6_000..13_200).contains(&peak(&sound)));
        assert_eq!(peak(&sound[..4_800]), 0);
        assert!(peak(&sound[sound.len() - 480..]) < 60);
        // No step between two samples that would click.
        let step = sound.windows(2).map(|s| s[0].abs_diff(s[1])).max().unwrap();
        assert!(step < 1_100, "{step}");
    }

    #[test]
    fn the_speakers_get_the_whole_sound_before_it_counts_as_played() {
        let test = SpeakerTest::start(VoiceOutput::Test);
        assert_eq!(outcome(&test), TestSound::Played);
        crate::ensure_gstreamer().unwrap();
        let (end, ended) = mpsc::sync_channel(1);
        let pipeline = pipeline(&VoiceOutput::Test, &notes(), end).unwrap();
        let heard = Arc::new(Mutex::new(0));
        let count = heard.clone();
        let feed = pipeline.by_name("feed").unwrap().static_pad("src").unwrap();
        feed.add_probe(gst::PadProbeType::BUFFER, move |_, info| {
            *count.lock().unwrap() += info.buffer().unwrap().size();
            gst::PadProbeReturn::Ok
        });
        pipeline.set_state(gst::State::Playing).unwrap();
        let how = ended.recv_timeout(Duration::from_secs(20));
        pipeline.set_state(gst::State::Null).unwrap();
        assert_eq!(how, Ok(TestSound::Played));
        let heard = *heard.lock().unwrap();
        assert_eq!(heard, 2 * notes().len());
    }

    #[test]
    fn speakers_that_are_gone_have_failed() {
        // Unplugged after they were chosen.
        let gone = AudioDevice::speakers("clarity-missing-device".into(), "Missing".into());
        let test = SpeakerTest::start(VoiceOutput::Speakers(Some(gone)));
        assert_eq!(outcome(&test), TestSound::Failed);
    }

    #[test]
    #[ignore = "opens the speakers of this computer, and plays silence"]
    fn the_speakers_of_the_system_play_all_of_it() {
        let silence = vec![0; notes().len()];
        let start = Instant::now();
        let output = VoiceOutput::Speakers(None);
        let test = SpeakerTest::start_with(output, silence, LIMIT);
        assert_eq!(outcome(&test), TestSound::Played);
        let took = start.elapsed().as_secs_f64();
        println!("{took:.2} s");
        assert!(took > 1.0, "it did not wait for the sound");
    }
}
