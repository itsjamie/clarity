//! What a listener hears, with GStreamer's real network queue, decoder, mixer
//! and echo cancellation, in real time. No audio device and no network is used.
use super::{
    decoder,
    follow::{Follow, answer_latency, start_short},
    link_mixer, output,
};
use crate::{VoiceOutput, VoiceProcessing, timers::OnTime, voice_tx::Echo};
use gstreamer::{self as gst, ClockTime, prelude::*};
use std::{
    sync::{
        Arc, Mutex,
        atomic::{AtomicU64, Ordering},
    },
    time::{Duration, Instant},
};

const MONO: &str = "audio/x-raw,format=S16LE,rate=48000,channels=1,layout=interleaved";
/// Samples of one side in a millisecond.
const RATE: u64 = 48;

struct Playing(gst::Pipeline, OnTime);

impl Playing {
    fn new(echo: &Echo) -> Self {
        crate::ensure_gstreamer().unwrap();
        let (pipeline, _) = VoiceOutput::Test.playback(echo).unwrap();
        Self(pipeline, OnTime::new())
    }

    /// Elements that end in a pad of their own.
    fn add(&self, description: &str) -> gst::Bin {
        let bin = gst::parse::bin_from_description(description, true).unwrap();
        self.0.add(&bin).unwrap();
        bin
    }

    fn src(&self, element: &str) -> gst::Pad {
        let element = self.0.by_name(element).unwrap();
        element.static_pad("src").unwrap()
    }

    fn start(&self) {
        self.0.set_state(gst::State::Playing).unwrap();
    }

    fn wait_until(&self, ms: u64) {
        let end = Instant::now() + Duration::from_secs(30);
        let bus = self.0.bus().unwrap();
        while running(&self.0) < ms {
            assert!(Instant::now() < end, "the clock stood still");
            let wait = ClockTime::from_mseconds(5);
            let told = [gst::MessageType::Latency, gst::MessageType::Error];
            match bus.timed_pop_filtered(wait, &told) {
                Some(told) if told.type_() == gst::MessageType::Error => panic!("{told:?}"),
                Some(_) => self.0.recalculate_latency().unwrap(),
                None => {}
            }
        }
    }
}

impl Drop for Playing {
    fn drop(&mut self) {
        let _ = self.0.set_state(gst::State::Null);
    }
}

fn running(pipe: &gst::Pipeline) -> u64 {
    pipe.current_running_time().map_or(0, ClockTime::mseconds)
}

/// See or change every buffer that passes this pad, with its time.
fn on_pcm(
    pad: &gst::Pad,
    see: impl Fn(u64, &mut gst::BufferRef) -> gst::PadProbeReturn + Send + Sync + 'static,
) {
    pad.add_probe(gst::PadProbeType::BUFFER, move |_, info| {
        let buffer = info.buffer_mut().unwrap().make_mut();
        see(buffer.pts().unwrap().mseconds(), buffer)
    })
    .unwrap();
}

/// The same noise every time.
fn noise(position: u64) -> i16 {
    let mut x = position.wrapping_mul(0x9E37_79B9_7F4A_7C15);
    x = (x ^ (x >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    x = (x ^ (x >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    ((x >> 48) as i16) / 6
}

fn fill(buffer: &mut gst::BufferRef, sample: impl Fn(u64) -> i16) {
    // The mixer leaves out what says that it is silent.
    buffer.unset_flags(gst::BufferFlags::GAP);
    let mut map = buffer.map_writable().unwrap();
    let samples = map.as_mut_slice().as_chunks_mut::<2>().0.iter_mut();
    for (index, bytes) in (0..).zip(samples) {
        *bytes = sample(index).to_le_bytes();
    }
}

/// Words of 600 ms with pauses of 800 ms. Returns whether one is spoken.
fn word(ms: u64) -> bool {
    ms % 1_400 < 600
}

/// When the word with this number begins. The first one has number 0.
fn begin(number: u64) -> u64 {
    number * 1_400
}

/// Hold a voice back at exactly the point where Follow places a decoded
/// frame. A meter attached ahead of that pad would light up during silence.
#[test]
fn the_speaker_highlight_waits_for_the_playback_timestamp_and_skips_discarded_audio() {
    const DELAY: u64 = 320;
    let playing = Playing::new(&Echo::new());
    let input = playing.add(&format!(
        "audiotestsrc is-live=true samplesperbuffer=960 wave=silence name=source ! {MONO} \
         ! opusenc bitrate=32000 audio-type=voice ! rtpopuspay pt=111"
    ));
    let words = crate::voice_speech::testing::voice(48_000);
    on_pcm(&playing.src("source"), move |ms, buffer| {
        fill(buffer, |i| words[((ms * RATE + i) as usize) % words.len()]);
        gst::PadProbeReturn::Ok
    });
    let branch = decoder().unwrap();
    playing.0.add(&branch).unwrap();
    input.link(&branch).unwrap();
    link_mixer(&playing.0, &branch).unwrap();
    on_pcm(&playing.src("mixed"), |ms, buffer| {
        if ms >= 1_200 {
            return gst::PadProbeReturn::Drop;
        }
        buffer.set_pts(ClockTime::from_mseconds(ms + DELAY));
        gst::PadProbeReturn::Ok
    });
    let (played, audible) = std::sync::mpsc::channel();
    let pipe = playing.0.downgrade();
    // Observe when the sink renders each buffer, after its wait on the
    // pipeline clock. A probe on its input pad would see it arrive early.
    let speakers = playing
        .src("played")
        .peer()
        .unwrap()
        .parent_element()
        .unwrap();
    speakers.set_property("sync", true);
    speakers.set_property("signal-handoffs", true);
    speakers.connect("handoff", false, move |args| {
        let buffer = args[1].get::<gst::Buffer>().unwrap();
        let map = buffer.map_readable().unwrap();
        if map
            .as_slice()
            .as_chunks::<2>()
            .0
            .iter()
            .any(|&sample| i16::from_le_bytes(sample).unsigned_abs() > 1_000)
            && let Some(pipe) = pipe.upgrade()
        {
            let _ = played.send(running(&pipe));
        }
        None
    });
    let (sender, reports) = std::sync::mpsc::channel();
    let route = super::audio::MonitorRoute::install(&branch).unwrap();
    let playing_route = route.clone();
    let pipe = playing.0.downgrade();
    crate::voice_speech::monitor(
        &branch,
        move || playing_route.current().then_some(()),
        move |(), _| {
            if let Some(pipe) = pipe.upgrade() {
                let _ = sender.send(running(&pipe));
            }
        },
    )
    .unwrap();
    playing.start();
    // A new participant takes the line. Already queued samples should
    // disappear from the meter until the new participant can be heard.
    playing.wait_until(750);
    assert!(playing.src("gain").push_event(route.changed()));
    playing.wait_until(2_100);
    assert!(route.current());
    let reports: Vec<_> = reports.try_iter().collect();
    let heard: Vec<_> = audible.try_iter().collect();
    let first = heard[0];
    let last = *heard.last().unwrap();
    println!("audible from {first} to {last} ms, speech reports at {reports:?} ms");
    assert!(reports.len() >= 5, "{reports:?}");
    assert!(
        (first.saturating_sub(30)..first + 200).contains(&reports[0]),
        "{reports:?}"
    );
    assert!(
        reports.iter().all(|ms| !(800..750 + DELAY).contains(ms)),
        "{reports:?}"
    );
    assert!(reports.iter().all(|&ms| ms < last + 100), "{reports:?}");
    assert!(*reports.last().unwrap() + 200 >= last, "{reports:?}");
}

/// The first word begins with the first packet, and has to be on time. In the
/// next one some packets get lost, which delays nothing. Then the network lets
/// nothing through in the middle of some words. The first time that is heard,
/// and the voice is on time again after the next pause. The second time it is
/// heard too, but no longer after that. Nothing that was said is left out.
#[test]
fn a_hiccup_delays_a_voice_until_its_next_pause_and_repeated_ones_are_covered() {
    const STALL: u64 = 250;
    let playing = Playing::new(&Echo::new());
    let network = playing.add(&format!(
        "audiotestsrc is-live=true wave=silence samplesperbuffer=960 name=words ! {MONO} \
         ! opusenc ! rtpopuspay pt=111 ! identity name=net \
         ! rtpjitterbuffer name=waits do-lost=true"
    ));
    let waits = playing.0.by_name("waits").unwrap();
    start_short(&waits);
    let branch = decoder().unwrap();
    playing.0.add(&branch).unwrap();
    link_mixer(&playing.0, &branch).unwrap();
    // WebRTC has a pad for a voice once its first packet left the queue.
    let pipe = playing.0.downgrade();
    let pad = network.static_pad("src").unwrap();
    pad.add_probe(gst::PadProbeType::BUFFER, move |pad, _| {
        let voice = Follow::default();
        voice
            .connect(&pipe.upgrade().unwrap(), pad, &branch)
            .unwrap();
        pad.link(&branch.static_pad("sink").unwrap()).unwrap();
        gst::PadProbeReturn::Remove
    });

    on_pcm(&playing.src("words"), |ms, buffer| {
        fill(buffer, |index| {
            let spoken = word(ms + index / RATE);
            if spoken { noise(ms * RATE + index) } else { 0 }
        });
        gst::PadProbeReturn::Ok
    });
    // Unlike what is in front of it here, a network does not say how late it
    // is, nor which packet is the first.
    answer_latency(&playing.src("net"), ClockTime::ZERO).unwrap();
    let net = playing.src("net");
    net.add_probe(gst::PadProbeType::EVENT_DOWNSTREAM, |_, info| {
        if let Some(gst::EventView::Caps(event)) = info.event().map(|event| event.view()) {
            let mut caps = event.caps_owned();
            let fields = caps.make_mut().structure_mut(0).unwrap();
            fields.remove_field("seqnum-base");
            info.data = Some(gst::PadProbeData::Event(gst::event::Caps::new(&caps)));
        }
        gst::PadProbeReturn::Ok
    });
    let (pipe, stalled) = (playing.0.downgrade(), Mutex::new(vec![2, 3, 4]));
    on_pcm(&net, move |ms, buffer| {
        let pipe = pipe.upgrade().unwrap();
        let mut stalled = stalled.lock().unwrap();
        if stalled.first().is_some_and(|word| ms >= begin(*word) + 200) {
            stalled.remove(0);
            std::thread::sleep(Duration::from_millis(STALL));
        }
        let lost = ms >= begin(1) + 60 && ms < begin(1) + 560;
        if lost && ms / 20 % 4 == 0 {
            return gst::PadProbeReturn::Drop;
        }
        // Packets have the time at which they came.
        let now = pipe.current_running_time();
        buffer.set_pts(now);
        buffer.set_dts(now);
        gst::PadProbeReturn::Ok
    });
    // Pieces of 5 ms: when they are played, and whether a word is in them.
    let heard = Arc::new(Mutex::new(Vec::new()));
    let to = heard.clone();
    on_pcm(&playing.src("mix"), move |ms, buffer| {
        let map = buffer.map_readable().unwrap();
        for (index, piece) in (0..).zip(map.as_slice().chunks(5 * RATE as usize * 4)) {
            let samples = piece.as_chunks::<2>().0.iter();
            let loud = samples.map(|both| i16::from_le_bytes(*both).unsigned_abs());
            to.lock()
                .unwrap()
                .push((ms + index * 5, loud.max() > Some(1_000)));
        }
        gst::PadProbeReturn::Ok
    });

    playing.start();
    let patience = || waits.property::<u32>("latency");
    playing.wait_until(begin(3) - 100);
    // A busy computer has small hiccups of its own.
    assert!(patience() < 150, "{}", patience());
    playing.wait_until(begin(4) - 100);
    assert!(patience() >= 230, "{}", patience());
    playing.wait_until(begin(5) - 100);

    let heard = heard.lock().unwrap().clone();
    // How late a word begins, the longest silence inside of it, and how much
    // of it is heard.
    let word = |number: u64| {
        let times = heard.iter().filter(|(at, loud)| {
            let nearby = begin(number)..begin(number + 1) - 100;
            *loud && nearby.contains(at)
        });
        let times: Vec<_> = times.map(|(at, _)| *at).collect();
        let hole = times.windows(2).map(|both| both[1] - both[0]).max();
        (times[0] - begin(number), hole.unwrap(), times.len() * 5)
    };
    let words = [0, 1, 2, 3, 4].map(word);
    println!("late, longest hole and length of every word: {words:?} ms");
    assert!(words.iter().all(|word| word.2 >= 550), "{words:?}");
    for (late, hole, _) in &words[..2] {
        assert!(*late < 150 && *hole < 40, "{words:?}");
    }
    for (late, hole, _) in &words[2..4] {
        assert!(*late < 150 && *hole > 100, "{words:?}");
    }
    let (late, hole, _) = words[4];
    assert!((150..400).contains(&late) && hole < 40, "{words:?}");
}

/// Once somebody who spoke falls silent, the mixer waits for them as long as
/// it may. Echo cancellation still has to get the mix in time.
#[test]
fn echo_is_taken_out_while_somebody_who_spoke_is_silent() {
    if !VoiceProcessing::echo_supported() {
        eprintln!("Skipping the echo test, the WebRTC DSP plugin is missing");
        return;
    }
    /// What speakers keep, besides the 20 ms that every sink wants.
    const SPEAKERS: u64 = 20;
    const AIR: u64 = 25;
    const ROOM: u64 = 4_000 * RATE;
    let echo = Echo::new();
    let playing = Playing::new(&echo);
    for name in ["talks", "stops"] {
        let voice = playing.add(&format!(
            "audiotestsrc is-live=true wave=silence samplesperbuffer=960 name={name} \
             ! {MONO} ! audioconvert ! capsfilter caps=\"{}\"",
            output::PCM
        ));
        link_mixer(&playing.0, &voice).unwrap();
        let seed = u64::from(name == "stops") * 1_000_000;
        on_pcm(&playing.src(name), move |ms, buffer| {
            if seed > 0 && ms > 1_500 {
                return gst::PadProbeReturn::Drop;
            }
            // Syllables, and a pause after every sentence.
            let spoken = |index| {
                let ms = ms + index / RATE;
                ms % 260 < 190 && ms % 3_000 < 2_500
            };
            fill(buffer, |index| {
                if spoken(index) {
                    noise(seed + ms * RATE + index)
                } else {
                    0
                }
            });
            gst::PadProbeReturn::Ok
        });
    }
    // Speakers keep the time, which the sink of a test does not.
    let played = playing.src("played");
    let speakers = played.peer().unwrap().parent_element().unwrap();
    speakers.set_property("sync", true);
    let answered = gst::PadProbeType::QUERY_UPSTREAM | gst::PadProbeType::PULL;
    played
        .add_probe(answered, |_, info| {
            if let Some(query) = info.query_mut()
                && let gst::QueryViewMut::Latency(latency) = query.view_mut()
            {
                let (live, least, most) = latency.result();
                latency.set(live, least + ClockTime::from_mseconds(SPEAKERS), most);
            }
            gst::PadProbeReturn::Ok
        })
        .unwrap();

    // How long the speakers wait with everything.
    let latency = Arc::new(AtomicU64::new(0));
    let told = latency.clone();
    playing
        .src("mix")
        .add_probe(gst::PadProbeType::EVENT_UPSTREAM, move |_, info| {
            if let Some(event) = info.event()
                && let gst::EventView::Latency(latency) = event.view()
            {
                told.store(latency.latency().mseconds(), Ordering::Relaxed);
            }
            gst::PadProbeReturn::Ok
        })
        .unwrap();
    // The air between speakers and microphone, by the time things get there.
    let room = Arc::new(Mutex::new(vec![0; ROOM as usize]));
    let air = room.clone();
    on_pcm(&playing.src("mix"), move |ms, buffer| {
        let latency = latency.load(Ordering::Relaxed);
        let mut air = air.lock().unwrap();
        let map = buffer.map_readable().unwrap();
        for (index, both) in (0..).zip(map.as_slice().as_chunks::<4>().0) {
            let at = (ms + latency + AIR) * RATE + index;
            air[(at % ROOM) as usize] = i16::from_le_bytes([both[0], both[1]]) / 2;
        }
        gst::PadProbeReturn::Ok
    });
    let cleaned = VoiceProcessing {
        echo_cancellation: true,
        ..VoiceProcessing::OFF
    };
    let microphone = gst::parse::bin_from_description(
        &format!(
            "audiotestsrc is-live=true wave=silence samplesperbuffer=480 name=microphone \
             ! {MONO} ! {} ! fakesink sync=false async=false",
            cleaned.element(Some(&echo.name))
        ),
        false,
    )
    .unwrap();
    playing.0.add(&microphone).unwrap();
    let pipe = playing.0.downgrade();
    on_pcm(&playing.src("microphone"), move |ms, buffer| {
        // It is recorded when it was said, and comes a little later.
        let now = running(&pipe.upgrade().unwrap());
        std::thread::sleep(Duration::from_millis((ms + 20).saturating_sub(now)));
        let room = room.lock().unwrap();
        fill(buffer, |index| room[((ms * RATE + index) % ROOM) as usize]);
        gst::PadProbeReturn::Ok
    });
    // How loud each 10 ms are, before and after, in decibels.
    let processing = playing.0.by_name("processing").unwrap();
    let levels = ["sink", "src"].map(|side| {
        let levels = Arc::new(Mutex::new(Vec::new()));
        let to = levels.clone();
        on_pcm(&processing.static_pad(side).unwrap(), move |ms, buffer| {
            let map = buffer.map_readable().unwrap();
            let samples = map.as_slice().as_chunks::<2>().0.iter();
            let power = samples.map(|both| f64::from(i16::from_le_bytes(*both)).powi(2));
            let level = 10.0 * (power.sum::<f64>() + 1.0).log10();
            to.lock().unwrap().push((ms, level));
            gst::PadProbeReturn::Ok
        });
        levels
    });

    playing.start();
    playing.wait_until(6_000);
    let [before, after] = levels.map(|levels| levels.lock().unwrap().clone());
    let mut taken_out: Vec<f64> = before
        .iter()
        .zip(&after)
        // It learns the room during the first sentence.
        .filter(|((ms, level), _)| *ms > 3_000 && *level > 80.0)
        .map(|((_, before), (_, after))| before - after)
        .collect();
    assert!(taken_out.len() > 100, "{}", taken_out.len());
    taken_out.sort_by(f64::total_cmp);
    let half = taken_out[taken_out.len() / 2];
    println!("the echo gets {half:.1} dB quieter");
    assert!(half > 30.0, "{half:.1} dB");
}
