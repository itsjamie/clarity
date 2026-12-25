//! Whole recordings of a test tone and a test pattern.
use super::*;
use crate::{
    SyntheticSource,
    clip::{
        MAX_FILE, Packet,
        webm::{Contents, read},
    },
    record::take::Encoded,
};
use gstreamer::{self as gst, prelude::*};
use std::{
    sync::atomic::{AtomicBool, AtomicU64, Ordering},
    time::Instant,
};

const PATTERN: SyntheticSource = SyntheticSource {
    width: 640,
    height: 360,
    frame_rate: 30,
};

fn ms(time: u64) -> Duration {
    Duration::from_millis(time)
}

/// A voice message of the test tone, after something was done to its devices.
fn voice(longest: Duration, prepare: impl FnOnce(&gst::Pipeline) + Send + 'static) -> Recorder {
    let plan = Plan {
        longest,
        ..Plan::voice()
    };
    Recorder::start(plan, move |take| {
        let devices = pipeline::voice(&VoiceInput::TEST, take)?;
        prepare(&devices.pipeline);
        Ok(devices)
    })
}

/// A recording of this pattern, with sound and a microphone if the plan has them.
fn screen(
    plan: Plan,
    pattern: SyntheticSource,
    prepare: impl FnOnce(&mut Devices) + Send + 'static,
) -> Recorder {
    let microphone = plan.microphone.then_some(VoiceInput::TEST);
    let sound = (plan.tracks.len() == 2).then_some("test-tone");
    Recorder::start(plan, move |take| {
        let source = SourceConfig::Synthetic(pattern);
        let mut devices = pipeline::screen(source, sound, microphone.as_ref(), take)?;
        prepare(&mut devices);
        Ok(devices)
    })
}

fn silent() -> Plan {
    Plan::screen(false, false, MAX_FILE)
}

/// The first state that this is true for.
fn wait(recorder: &Recorder, until: impl Fn(&Recording) -> bool) -> Recording {
    let deadline = Instant::now() + ms(8_000);
    loop {
        let state = recorder.state();
        if until(&state) {
            return state;
        }
        assert!(Instant::now() < deadline, "still {state:?}");
        thread::sleep(ms(5));
    }
}

/// How long it is once it is at least this long.
fn runs_for(recorder: &Recorder, time: u32) -> u32 {
    let length = |state: &Recording| match state {
        Recording::Running { milliseconds, .. } => *milliseconds,
        _ => 0,
    };
    length(&wait(recorder, |state| length(state) >= time.max(1)))
}

fn outcome(recorder: &Recorder) -> Recording {
    wait(recorder, |state| {
        matches!(state, Recording::Done(_) | Recording::Refused(_))
    })
}

fn recorded(recorder: &Recorder) -> Recorded {
    match outcome(recorder) {
        Recording::Done(recorded) => recorded,
        other => panic!("{other:?}"),
    }
}

/// What the reader of this crate finds in it. It counts the whole of the last packet, and
/// has to guess how long the last picture stays.
fn contents(recorded: &Recorded) -> Contents {
    let contents = read(&recorded.file).unwrap();
    let (length, expected) = (contents.length.as_millis() as u32, recorded.milliseconds);
    let more = if contents.picture.is_some() { 510 } else { 20 };
    let lengths = expected - 1..=expected + more;
    assert!(lengths.contains(&length), "{length} of {expected} ms");
    contents
}

/// Hands every decoded buffer of a file over, as GStreamer plays it.
fn play(file: &[u8], decoder: &str, see: impl Fn(&gst::Pad, &gst::Buffer) + Send + Sync + 'static) {
    let play =
        format!("appsrc name=file ! matroskademux ! {decoder} ! fakesink name=end sync=false");
    let pipeline = gst::parse::launch(&play).unwrap();
    let pipeline = pipeline.downcast::<gst::Pipeline>().unwrap();
    let end = pipeline.by_name("end").unwrap().static_pad("sink").unwrap();
    end.add_probe(gst::PadProbeType::BUFFER, move |pad, info| {
        see(pad, info.buffer().unwrap());
        gst::PadProbeReturn::Ok
    });
    pipeline.set_state(gst::State::Playing).unwrap();
    let source = pipeline.by_name("file").unwrap();
    let buffer = gst::Buffer::from_slice(file.to_vec());
    let _ = source.emit_by_name::<gst::FlowReturn>("push-buffer", &[&buffer]);
    let _ = source.emit_by_name::<gst::FlowReturn>("end-of-stream", &[]);
    let over = pipeline.bus().unwrap().timed_pop_filtered(
        gst::ClockTime::from_seconds(8),
        &[gst::MessageType::Eos, gst::MessageType::Error],
    );
    pipeline.set_state(gst::State::Null).unwrap();
    assert_eq!(over.unwrap().type_(), gst::MessageType::Eos);
}

/// All samples of a file, 48,000 a second.
fn heard(file: &[u8]) -> Vec<i16> {
    let samples = Arc::new(Mutex::new(Vec::new()));
    let all = samples.clone();
    let decoder = "opusdec ! audioconvert ! audio/x-raw,format=S16LE,layout=interleaved";
    play(file, decoder, move |_, buffer| {
        let map = buffer.map_readable().unwrap();
        let pcm = map.as_chunks::<2>().0.iter().copied();
        all.lock().unwrap().extend(pcm.map(i16::from_le_bytes));
    });
    std::mem::take(&mut samples.lock().unwrap())
}

/// It begins with the first picture, and the last one may outlast it a little.
fn has_all_its_sound(film: &Recorded) -> Vec<i16> {
    let samples = heard(&film.file);
    let sound = samples.len() / 2 / 48;
    let length = film.milliseconds as usize;
    assert!(
        (length - 50..length + 25).contains(&sound),
        "{sound} of {length} ms"
    );
    samples
}

/// How many milliseconds of the test tone there are.
fn tone(samples: impl IntoIterator<Item = i16>) -> u32 {
    let samples: Vec<_> = samples.into_iter().collect();
    let loud = |part: &&[i16; 240]| part.iter().any(|sample| sample.unsigned_abs() > 3_000);
    samples.as_chunks().0.iter().filter(loud).count() as u32 * 5
}

/// The sizes of the pictures of a file, one after the other.
fn sizes(file: &[u8]) -> Vec<(i32, i32)> {
    let sizes = Arc::new(Mutex::new(Vec::new()));
    let all = sizes.clone();
    play(file, "vp9dec", move |pad, _| {
        let caps = pad.current_caps().unwrap();
        let side = |name| caps.structure(0).unwrap().get(name).unwrap();
        all.lock().unwrap().push((side("width"), side("height")));
    });
    let mut sizes = std::mem::take(&mut *sizes.lock().unwrap());
    sizes.dedup();
    sizes
}

/// Does something to every buffer that comes out of a named part, with its number.
fn on_buffers(
    pipeline: &gst::Pipeline,
    name: &str,
    act: impl Fn(u64, &mut gst::PadProbeInfo) -> gst::PadProbeReturn + Send + Sync + 'static,
) {
    let count = AtomicU64::new(0);
    let part = pipeline.by_name(name).unwrap();
    let pad = part.static_pad("src").unwrap();
    pad.add_probe(gst::PadProbeType::BUFFER, move |_, info| {
        act(count.fetch_add(1, Ordering::Relaxed), info)
    });
}

/// Fails like a device does, which posts an error and ends its stream.
fn fail(info: &mut gst::PadProbeInfo, with: gst::FlowError) -> gst::PadProbeReturn {
    info.flow_res = Err(with);
    gst::PadProbeReturn::Handled
}

#[test]
fn a_voice_message_has_a_level_for_every_100_ms() {
    let recorder = Recorder::voice(VoiceInput::TEST);
    runs_for(&recorder, 700);
    let Recording::Running {
        milliseconds,
        bytes,
        levels,
    } = recorder.state()
    else {
        panic!("it runs");
    };
    assert!(bytes > 700 * 32 / 8 / 2, "about 32 kbit/s, not {bytes}");
    assert!(levels.len() as u32 >= milliseconds / 100);
    assert!(levels.iter().all(|level| *level == 22), "{levels:?}");
    recorder.stop();
    let message = recorded(&recorder);
    assert_eq!((message.ended, message.size), (Ended::Asked, None));
    let most = message.milliseconds as usize * 48 / 8 + 1_000;
    assert!(message.file.len() < most, "{} bytes", message.file.len());
    let pieces = message.bars.len() as u32;
    assert!(pieces.abs_diff(message.milliseconds.div_ceil(100)) <= 1);
    assert!(message.bars.iter().all(|bar| *bar == 22));
    let contents = contents(&message);
    assert!(contents.picture.is_none() && contents.sound.is_some());
}

#[test]
fn a_message_has_every_word_from_before_the_press() {
    // A word arrives this much after it was said, and its time is that of its arrival.
    const LATE: Duration = Duration::from_millis(200);
    let (tell, told) = mpsc::channel();
    let pressed = Arc::new(Mutex::new(Duration::MAX));
    let over = pressed.clone();
    let recorder = voice(Recorder::LONGEST_VOICE, move |pipeline| {
        let clock = pipeline.downgrade();
        on_buffers(pipeline, "microphone", move |_, info| {
            let buffer = info.buffer_mut().unwrap().make_mut();
            let arrives = Duration::from(buffer.pts().unwrap());
            let _ = tell.send((clock.clone(), arrives));
            // Nobody speaks after the press.
            if arrives > over.lock().unwrap().saturating_add(LATE) {
                buffer.map_writable().unwrap().fill(0);
            }
            gst::PadProbeReturn::Ok
        });
    });
    let (clock, first) = told.recv().unwrap();
    runs_for(&recorder, 300);
    let now = pipeline::now(&clock.upgrade().unwrap());
    *pressed.lock().unwrap() = now;
    recorder.stop();
    let (said, words) = (now + LATE - first, tone(heard(&recorded(&recorder).file)));
    println!("{words} of {said:?}");
    assert!(ms(words.into()) + ms(5) >= said, "{words} of {said:?}");
}

#[test]
fn no_word_is_lost_while_the_computer_is_busy() {
    let recorder = voice(Recorder::LONGEST_VOICE, |pipeline| {
        on_buffers(pipeline, "processing", |number, _| {
            if number == 5 {
                thread::sleep(ms(500));
            }
            gst::PadProbeReturn::Ok
        });
    });
    runs_for(&recorder, 800);
    recorder.stop();
    let message = recorded(&recorder);
    let words = tone(heard(&message.file));
    println!("{words} of {} ms", message.milliseconds);
    assert!(words + 100 >= message.milliseconds);
}

#[test]
fn words_are_in_time_again_after_the_device_caught_up() {
    let recorder = voice(Recorder::LONGEST_VOICE, |pipeline| {
        on_buffers(pipeline, "microphone", |number, info| {
            let buffer = info.buffer_mut().unwrap().make_mut();
            let ahead = gst::ClockTime::from_mseconds(if number < 10 { 0 } else { 700 });
            buffer.set_pts(buffer.pts().map(|at| at + ahead));
            gst::PadProbeReturn::Ok
        });
    });
    runs_for(&recorder, 600);
    recorder.stop();
    let message = recorded(&recorder);
    let words = tone(heard(&message.file));
    println!("{words} of {} ms", message.milliseconds);
    // Without that 700 ms would be missing. A busy computer needs a moment for it.
    assert!(words + 400 >= message.milliseconds);
}

#[test]
fn nobody_waits_for_a_device_that_closes_slowly() {
    let recorder = voice(Recorder::LONGEST_VOICE, |pipeline| {
        let slow = "fakesrc name=slow ! fakesink async=false";
        let slow = gst::parse::bin_from_description(slow, false).unwrap();
        pipeline.add(&slow).unwrap();
        on_buffers(pipeline, "slow", |_, _| {
            thread::sleep(ms(3_000));
            gst::PadProbeReturn::Ok
        });
    });
    runs_for(&recorder, 200);
    let pressed = Instant::now();
    recorder.stop();
    assert_eq!(recorded(&recorder).ended, Ended::Asked);
    drop(recorder);
    assert!(pressed.elapsed() < ms(900), "{:?}", pressed.elapsed());
}

#[test]
fn nobody_waits_for_a_driver_that_does_not_answer() {
    let stopped = Recording::Refused(RecordingProblem::Stopped);
    let silent = Recording::Refused(RecordingProblem::Microphone);
    /// The driver of a microphone that has been opening for so long.
    fn opening(for_ms: u64) -> (Recorder, mpsc::Sender<()>) {
        let (tell, told) = mpsc::channel();
        let (answer, driver) = mpsc::channel();
        let recorder = Recorder::start(Plan::voice(), move |take| {
            assert!(lock(take).opens(Instant::now() - ms(for_ms)));
            tell.send(()).unwrap();
            let _ = driver.recv();
            Err(RecordingProblem::Runtime)
        });
        told.recv().unwrap();
        (recorder, answer)
    }
    let (recorder, _driver) = opening(0);
    assert_eq!(recorder.state(), Recording::Opening);
    recorder.stop();
    assert_eq!(recorder.state(), stopped);

    let (recorder, _driver) = opening(0);
    let take = recorder.take.clone();
    drop(recorder);
    assert_eq!(lock(&take).shown(), stopped);

    let (recorder, _driver) = opening(5_000);
    assert_eq!(recorder.state(), silent);

    // It opened, but says nothing. Nobody has to ask for the devices to close.
    let recorder = Recorder::start(Plan::voice(), |take| {
        lock(take).opens(Instant::now() - ms(5_000));
        let devices = pipeline::voice(&VoiceInput::TEST, take)?;
        on_buffers(&devices.pipeline, "microphone", |_, _| {
            gst::PadProbeReturn::Drop
        });
        Ok(devices)
    });
    let deadline = Instant::now() + ms(4_000);
    while lock(&recorder.take).shown() == Recording::Opening {
        assert!(Instant::now() < deadline, "it still waits");
        thread::sleep(ms(5));
    }
    assert_eq!(lock(&recorder.take).shown(), silent);
}

#[test]
fn a_device_that_nobody_wants_any_more_does_not_open() {
    for state in [gst::State::Null, gst::State::Ready] {
        let take = Arc::new(Mutex::new(Take::Loading(Plan::voice())));
        let devices = pipeline::voice(&VoiceInput::TEST, &take).unwrap();
        if state == gst::State::Null {
            lock(&take).refuse(RecordingProblem::Stopped);
        }
        // Or it is cancelled while the driver works. Nothing listens after that.
        let cancelled = take.clone();
        let bus = devices.pipeline.bus().unwrap();
        bus.set_sync_handler(move |_, message| {
            if let gst::MessageView::StateChanged(_) = message.view() {
                lock(&cancelled).refuse(RecordingProblem::Stopped);
            }
            gst::BusSyncReply::Drop
        });
        assert!(devices.start(&take).is_err());
        assert_eq!(devices.pipeline.current_state(), state);
    }
}

/// Both kinds of recordings with this microphone, before they open it.
fn devices(input: &VoiceInput) -> [Devices; 2] {
    let take = Arc::new(Mutex::new(Take::Loading(silent())));
    let source = SourceConfig::Synthetic(PATTERN);
    let voice = pipeline::voice(input, &take);
    let film = pipeline::screen(source, None, Some(input), &take);
    [voice.unwrap(), film.unwrap()]
}

#[test]
fn a_recording_goes_on_when_the_clock_of_a_device_stops() {
    for devices in devices(&VoiceInput::TEST) {
        let flags = devices.pipeline.pipeline_flags();
        assert!(flags.contains(gst::PipelineFlags::FIXED_CLOCK));
    }
}

#[test]
fn a_recording_uses_the_cleanup_from_the_settings() {
    let input = VoiceInput::Test(crate::VoiceProcessing {
        echo_cancellation: true,
        noise_suppression: true,
        automatic_gain: true,
    });
    for devices in devices(&input) {
        let cleanup = devices.pipeline.by_name("processing").unwrap();
        let used = |name| {
            let known = cleanup.find_property(name).is_some();
            known && cleanup.property::<bool>(name)
        };
        let supported = crate::VoiceProcessing::supported();
        for name in ["noise-suppression", "gain-control"] {
            assert_eq!(used(name), supported, "{name}");
        }
        assert!(!used("echo-cancel"), "nothing says what the speakers play");
    }
}

#[test]
fn a_recording_ends_by_itself_at_its_longest() {
    let message = recorded(&voice(ms(450), |_| {}));
    assert_eq!(message.ended, Ended::TimeLimit);
    assert_eq!(message.milliseconds, 450);
    assert_eq!(message.bars, [22; 5]);

    let plan = Plan {
        longest: ms(700),
        ..Plan::screen(true, true, MAX_FILE)
    };
    let film = recorded(&screen(plan, PATTERN, |_| {}));
    assert_eq!(film.ended, Ended::TimeLimit);
    assert_eq!(film.milliseconds, 700);
    contents(&film);
}

#[test]
fn a_lost_microphone_leaves_all_that_it_delivered() {
    for error in [gst::FlowError::Eos, gst::FlowError::Error] {
        let (tell, told) = mpsc::channel();
        let recorder = voice(Recorder::LONGEST_VOICE, move |pipeline| {
            on_buffers(pipeline, "microphone", move |number, info| {
                if number == 30 {
                    return fail(info, error);
                }
                let _ = tell.send(info.buffer().unwrap().duration().unwrap());
                gst::PadProbeReturn::Ok
            });
        });
        let message = recorded(&recorder);
        assert_eq!(message.ended, Ended::MicrophoneLost);
        let delivered = told.iter().sum::<gst::ClockTime>().mseconds() as u32;
        assert!(message.milliseconds.abs_diff(delivered) <= 1);
    }
}

#[test]
fn a_missing_microphone_is_refused_and_no_other_one_opens() {
    let missing = || VoiceInput::Microphone {
        device: Some(crate::AudioDevice::missing()),
        processing: crate::VoiceProcessing::OFF,
    };
    let refused = Recording::Refused(RecordingProblem::Microphone);
    assert_eq!(outcome(&Recorder::voice(missing())), refused);
    let source = SourceConfig::Synthetic(PATTERN);
    let film = Recorder::screen(source, None, Some(missing()), MAX_FILE);
    assert_eq!(outcome(&film), refused);
}

#[test]
fn a_microphone_that_falls_silent_ends_it() {
    let recorder = voice(Recorder::LONGEST_VOICE, |pipeline| {
        on_buffers(pipeline, "microphone", |number, _| match number {
            0..20 => gst::PadProbeReturn::Ok,
            _ => gst::PadProbeReturn::Drop,
        });
    });
    let message = recorded(&recorder);
    assert_eq!(message.ended, Ended::MicrophoneLost);
    let delivered = 20 * 1_024 / 48;
    assert!(message.milliseconds.abs_diff(delivered) <= 20);
}

#[test]
fn a_microphone_that_vanishes_without_a_word_ends_it() {
    let record = |there: &Arc<AtomicBool>| {
        let there = there.clone();
        Recorder::start(Plan::voice(), move |take| {
            let devices = pipeline::voice(&VoiceInput::TEST, take)?;
            let there = move || there.load(Ordering::Relaxed);
            pipeline::look_after(&devices.pipeline, take, ms(20), there)?;
            Ok(devices)
        })
    };
    let there = Arc::new(AtomicBool::new(true));
    let recorder = record(&there);
    runs_for(&recorder, 200);
    there.store(false, Ordering::Relaxed);
    let message = recorded(&recorder);
    assert_eq!(message.ended, Ended::MicrophoneLost);
    assert!(message.milliseconds >= 200);
    let refused = Recording::Refused(RecordingProblem::Microphone);
    assert_eq!(outcome(&record(&there)), refused, "it was gone before");
}

#[test]
fn an_app_that_cannot_be_heard_is_refused() {
    // A test never hears a real one, whose number this could be.
    for app in ["", "Clarity", "4"] {
        let source = SourceConfig::Synthetic(PATTERN);
        let film = Recorder::screen(source, Some(app.into()), None, MAX_FILE);
        let refused = Recording::Refused(RecordingProblem::AppSound);
        assert_eq!(outcome(&film), refused);
    }
}

#[test]
fn an_app_that_fails_before_the_first_picture_is_refused() {
    let recorder = screen(Plan::screen(true, false, MAX_FILE), PATTERN, |devices| {
        let pictures = devices.pipeline.by_name("film").unwrap();
        let pictures = pictures.static_pad("sink").unwrap();
        pictures.add_probe(gst::PadProbeType::BUFFER, |_, _| gst::PadProbeReturn::Drop);
        on_buffers(&devices.pipeline, "app", |_, info| {
            fail(info, gst::FlowError::Error)
        });
    });
    let refused = Recording::Refused(RecordingProblem::AppSound);
    assert_eq!(outcome(&recorder), refused);
}

#[test]
fn a_silent_app_leaves_a_silent_film() {
    let recorder = screen(Plan::screen(true, false, MAX_FILE), PATTERN, |devices| {
        on_buffers(&devices.pipeline, "app", |_, _| gst::PadProbeReturn::Drop);
    });
    runs_for(&recorder, 500);
    recorder.stop();
    let sound = has_all_its_sound(&recorded(&recorder));
    assert!(sound.iter().all(|sample| *sample == 0));
}

#[test]
fn a_part_that_is_missing_has_a_name() {
    assert_eq!(Recorder::voice_gap(), None);
    // Our checks under Linux have nothing that captures a screen.
    let gap = Recorder::screen_gap();
    assert!(gap.is_none_or(|part| cfg!(not(windows)) && part == "pipewiresrc"));
    let gap = pipeline::gap("fakesrc ! clarity-no-such-part ! fakesink");
    assert_eq!(gap.unwrap(), "clarity-no-such-part");
}

#[test]
fn dropping_a_recorder_closes_its_devices() {
    let (tell, told) = mpsc::channel();
    let plan = Plan::screen(true, true, MAX_FILE);
    let recorder = screen(plan, PATTERN, move |devices| {
        let parts = devices.pipeline.iterate_recurse().into_iter().flatten();
        let parts: Vec<_> = parts.map(|part| part.downgrade()).collect();
        tell.send(parts).unwrap();
    });
    runs_for(&recorder, 100);
    let mut parts = told.recv().unwrap();
    assert!(parts.len() > 20);
    drop(recorder);
    let deadline = Instant::now() + ms(2_000);
    loop {
        parts.retain(|part| part.upgrade().is_some());
        if parts.is_empty() {
            break;
        }
        assert!(Instant::now() < deadline, "{} parts are left", parts.len());
        thread::sleep(ms(5));
    }
}

#[test]
fn a_recording_of_the_screen_has_its_pictures_and_all_sound() {
    let source = SourceConfig::Synthetic(PATTERN);
    let microphone = Some(VoiceInput::TEST);
    let recorder = Recorder::screen(source, Some("test-tone".into()), microphone, MAX_FILE);
    runs_for(&recorder, 2_300);
    recorder.stop();
    let film = recorded(&recorder);
    assert_eq!((film.ended, film.size), (Ended::Asked, Some((640, 360))));
    let contents = contents(&film);
    let pictures = contents.picture.unwrap();
    assert_eq!(pictures.size, (640, 360));
    // The last 300 ms are for words that come late.
    let expected = (film.milliseconds as usize - 300) * 30 / 1_000;
    println!("{} pictures of {expected}", pictures.index.len());
    assert!(pictures.index.len() * 10 >= expected * 8, "a busy computer");
    let keys: Vec<_> = pictures
        .index
        .iter()
        .filter(|picture| picture.key)
        .collect();
    assert_eq!(keys[0].at(), Duration::ZERO);
    assert!(keys.len() >= 2 && keys[1].at() <= ms(2_000));
    has_all_its_sound(&film);
}

#[test]
fn the_app_is_heard_well_and_steps_back_while_somebody_speaks() {
    let words = crate::voice_speech::testing::voice(48_000);
    let said = words.clone();
    let recorder = screen(Plan::screen(true, true, MAX_FILE), PATTERN, |devices| {
        // Silence for a second, and then a voice.
        let next = AtomicU64::new(0);
        on_buffers(&devices.pipeline, "processing", move |_, info| {
            let buffer = info.buffer_mut().unwrap().make_mut();
            for sample in buffer.map_writable().unwrap().as_chunks_mut::<2>().0 {
                let at = next.fetch_add(1, Ordering::Relaxed).checked_sub(48_000);
                let word = at.map_or(0, |at| said[at as usize % said.len()]);
                *sample = word.to_le_bytes();
            }
            gst::PadProbeReturn::Ok
        });
    });
    // By then a microphone that says nothing would be lost.
    runs_for(&recorder, 3_300);
    recorder.stop();
    let film = recorded(&recorder);
    assert_eq!(film.ended, Ended::Asked);
    let sound = heard(&film.file);
    // The tone is only on the left, and the voice on both sides.
    let loud = |from: usize, until: usize, sample: fn(i32, i32) -> i32| {
        let part = &sound.as_chunks::<2>().0[from * 48..until * 48];
        let squares = part.iter().map(|[left, right]| {
            let sample = sample((*left).into(), (*right).into());
            f64::from(sample).powi(2)
        });
        (squares.sum::<f64>() / part.len() as f64).sqrt()
    };
    let tone = |left, right| left - right;
    let (alone, under) = (loud(200, 800, tone), loud(1_700, 2_500, tone));
    let spoken = loud(1_700, 2_500, |_, right| right);
    println!("the app has {alone:.0} alone and {under:.0} under a voice of {spoken:.0}");
    let expected = 0.4 * f64::from(i16::MAX) / 2_f64.sqrt();
    assert!((alone / expected - 1.0).abs() < 0.05);
    assert!((under / alone - 0.25).abs() < 0.03);
    let squares = words.iter().map(|word| f64::from(*word).powi(2));
    let voice = (squares.sum::<f64>() / words.len() as f64).sqrt();
    assert!(
        (spoken / voice - 1.0).abs() < 0.15,
        "the voice stays as it is"
    );
}

#[test]
fn a_film_keeps_the_sound_of_a_source_that_lost_a_moment() {
    // An app stops its sound for a moment, or Windows changes to another microphone. The app
    // is only on the left.
    for (source, side) in [("app", 0), ("microphone", 1)] {
        let plan = Plan::screen(true, source == "microphone", MAX_FILE);
        let recorder = screen(plan, PATTERN, move |devices| {
            on_buffers(&devices.pipeline, source, |number, info| {
                let buffer = info.buffer_mut().unwrap().make_mut();
                let (at, lost) = (buffer.pts().unwrap(), buffer.duration().unwrap() * 18);
                match number {
                    0..20 => {}
                    20..38 => return gst::PadProbeReturn::Drop,
                    _ => buffer.set_pts(at - lost),
                }
                gst::PadProbeReturn::Ok
            });
        });
        runs_for(&recorder, 1_500);
        recorder.stop();
        let film = recorded(&recorder);
        let sound = heard(&film.file);
        let tone = tone(sound.as_chunks::<2>().0.iter().map(|both| both[side]));
        println!("{source}: {tone} of {} ms", film.milliseconds);
        assert!(tone + 200 >= film.milliseconds, "nothing came after that");
    }
}

#[test]
fn a_recording_waits_for_its_microphone() {
    // A wireless headset takes a while to open, and so can the cleanup.
    for (slow, side) in [("microphone", "src"), ("processing", "sink")] {
        let (tell, told) = mpsc::channel();
        let plan = Plan::screen(false, true, MAX_FILE);
        let recorder = screen(plan, PATTERN, move |devices| {
            let part = devices.pipeline.by_name(slow).unwrap();
            let sound = part.static_pad(side).unwrap();
            sound.add_probe(gst::PadProbeType::BUFFER, move |_, _| {
                thread::sleep(ms(400));
                let _ = tell.send(());
                gst::PadProbeReturn::Remove
            });
        });
        runs_for(&recorder, 1);
        assert!(told.try_recv().is_ok(), "the first words would be missing");
    }
}

#[test]
fn a_window_that_changes_keeps_its_shape_and_is_not_enlarged() {
    let (tell, told) = mpsc::channel();
    let pattern = SyntheticSource {
        width: 2_600,
        height: 1_301,
        frame_rate: 10,
    };
    let recorder = screen(silent(), pattern, move |devices| {
        tell.send(devices.pipeline.downgrade()).unwrap();
    });
    let pipeline = told.recv().unwrap();
    runs_for(&recorder, 200);
    let film = pipeline.upgrade().unwrap().by_name("film").unwrap();
    let pattern = film.static_pad("sink").unwrap().peer().unwrap();
    let caps = gst::Caps::builder("video/x-raw")
        .field("width", 401)
        .field("height", 640)
        .field("framerate", gst::Fraction::new(10, 1));
    let pattern = pattern.parent_element().unwrap();
    pattern.set_property("caps", caps.build());
    let changed = runs_for(&recorder, 0);
    runs_for(&recorder, changed + 2_100);
    recorder.stop();
    let film = recorded(&recorder);
    assert_eq!(film.size, Some((1_920, 960)));
    assert_eq!(sizes(&film.file), [(1_920, 960), (400, 640)]);
}

#[test]
fn a_screen_that_stands_still_has_enough_key_frames() {
    // Under Linux nothing but a repeated picture comes every 500 ms then.
    let pattern = SyntheticSource {
        frame_rate: 2,
        ..PATTERN
    };
    let recorder = screen(silent(), pattern, |_| {});
    runs_for(&recorder, 2_600);
    recorder.stop();
    let index = contents(&recorded(&recorder)).picture.unwrap().index;
    let keys: Vec<_> = index.iter().filter(|picture| picture.key).collect();
    assert!(keys.len() >= 2);
    assert!(keys.is_sorted_by(|key, next| next.at() - key.at() <= ms(2_000)));
    let sizes: Vec<_> = keys.iter().map(|key| key.place().len()).collect();
    let sharp = |size: &usize| size * 20 >= sizes[0] * 19;
    assert!(sizes.iter().all(sharp), "they blur: {sizes:?}");
}

#[test]
fn a_file_that_is_too_large_for_its_length_gets_coarser_pictures() {
    let recorder = screen(silent(), PATTERN, |_| {});
    runs_for(&recorder, 100);
    // As if the first picture had been very large.
    let more = Packet {
        at: Duration::ZERO,
        length: Duration::ZERO,
        data: vec![0; 3_000_000],
    };
    let picture = Encoded::Picture {
        size: (640, 360),
        key: false,
    };
    lock(&recorder.take).packet(picture, more);
    runs_for(&recorder, 2_100);
    recorder.stop();
    let index = contents(&recorded(&recorder)).picture.unwrap().index;
    let keys = index.iter().filter(|picture| picture.key);
    let keys: Vec<_> = keys.map(|picture| picture.place().len()).collect();
    assert!(keys[1] * 2 < keys[0], "{keys:?}");
}

#[test]
fn a_slow_computer_loses_pictures_and_never_falls_behind() {
    const SLOW: Duration = Duration::from_millis(150);
    let plan = Plan::screen(true, false, MAX_FILE);
    let recorder = screen(plan, PATTERN, |devices| {
        on_buffers(&devices.pipeline, "fit", |_, _| {
            thread::sleep(SLOW);
            gst::PadProbeReturn::Ok
        });
    });
    runs_for(&recorder, 1_500);
    let pressed = Instant::now();
    recorder.stop();
    let film = recorded(&recorder);
    assert!(pressed.elapsed() < ms(900), "{:?}", pressed.elapsed());
    let index = contents(&film).picture.unwrap().index;
    let pictures = film.milliseconds as usize / 150;
    println!("{} pictures of {pictures}", index.len());
    assert!(index.len() <= pictures + 1);
    let last = index.last().unwrap().at().as_millis() as u32;
    assert!(
        film.milliseconds - last <= 450,
        "the last one is from {last}"
    );
    has_all_its_sound(&film);
}

#[test]
fn a_closed_window_leaves_a_complete_file() {
    // Under Linux the capture ends or fails.
    for error in [gst::FlowError::Eos, gst::FlowError::Error] {
        let plan = Plan::screen(true, false, MAX_FILE);
        let recorder = screen(plan, PATTERN, move |devices| {
            on_buffers(&devices.pipeline, "film", move |number, info| {
                if number < 12 {
                    return gst::PadProbeReturn::Ok;
                }
                fail(info, error)
            });
        });
        let film = recorded(&recorder);
        assert_eq!(film.ended, Ended::SourceClosed);
        contents(&film);
    }
    // Under Windows it says so and delivers nothing more.
    let (tell, told) = mpsc::channel();
    let recorder = screen(silent(), PATTERN, move |devices| {
        let (send, events) = tokio::sync::mpsc::unbounded_channel();
        devices.screen.as_mut().unwrap().events = events;
        tell.send(send).unwrap();
    });
    runs_for(&recorder, 300);
    let lost = crate::BroadcastEvent::CaptureLost {
        source_id: String::new(),
        message: "The shared window closed.",
    };
    told.recv().unwrap().send(lost).unwrap();
    let closed = Instant::now();
    let film = recorded(&recorder);
    assert!(closed.elapsed() < ms(900), "nobody waits for more pictures");
    assert_eq!(film.ended, Ended::SourceClosed);
    assert!(film.milliseconds >= 300);
}

#[cfg(windows)]
#[test]
fn a_display_that_is_gone_is_closed_although_its_pictures_go_on() {
    let take = Arc::new(Mutex::new(Take::Loading(silent())));
    let source = SourceConfig::Synthetic(PATTERN);
    let mut devices = pipeline::screen(source, None, None, &take).unwrap();
    assert!(!devices.closed());
    devices.screen.as_mut().unwrap().grant = Some(crate::CaptureStream {
        target: crate::CaptureTarget::Window(0),
        show_cursor: false,
        tone_map: false,
    });
    assert!(devices.closed());
}

#[test]
fn a_file_stays_within_the_limit_of_the_caller() {
    let limit = 60_000;
    let film = recorded(&screen(Plan::screen(true, true, limit), PATTERN, |_| {}));
    assert_eq!(film.ended, Ended::SizeLimit);
    println!("{} bytes of {limit}", film.file.len());
    assert!((limit / 2..=limit).contains(&film.file.len()));
    contents(&film);
    let refused = Recording::Refused(RecordingProblem::Screen);
    let film = screen(Plan::screen(true, true, 2_000), PATTERN, |_| {});
    assert_eq!(outcome(&film), refused, "not even one picture fits");
}

#[test]
fn small_pictures_come_while_it_records() {
    let frames = crate::FrameSink::default();
    let source = Box::new(SourceConfig::Synthetic(PATTERN));
    let source = SourceConfig::Previewed(source, frames.clone());
    let recorder = Recorder::screen(source, None, None, MAX_FILE);
    for _ in 0..3 {
        let deadline = Instant::now() + ms(4_000);
        let picture = loop {
            if let Some(picture) = frames.take() {
                break picture;
            }
            assert!(Instant::now() < deadline, "no picture");
            thread::sleep(ms(5));
        };
        assert_eq!((picture.width, picture.height), (640, 360));
    }
    recorder.stop();
    assert_eq!(recorded(&recorder).size, Some((640, 360)));
}
