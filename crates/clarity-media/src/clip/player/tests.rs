//! Plays real clips with real decoders. The sound goes to an output that plays nothing, or into
//! the mix of a call with nobody in it.
use super::*;
use crate::{
    AudioDevice, VideoFrame,
    clip::{ClipWriter, MAX_FILE, OpusHead, Packet, Unplayable, fixtures, webm},
    voice_rx::{CallMix, EmptyCall, PCM},
};
use gstreamer::{self as gst, ClockTime, prelude::*};
use std::sync::{OnceLock, Weak, atomic::AtomicUsize, atomic::Ordering};

pub(super) const WIDTH: usize = 160;
pub(super) const HEIGHT: usize = 96;
/// Thirty pictures a second.
const PICTURE: Duration = Duration::from_nanos(33_333_333);
const LAST: usize = 119;
const QUARTER: Duration = ms(250);
/// More than that, and people notice.
const TOGETHER: Duration = ms(40);

pub(super) const fn ms(ms: u64) -> Duration {
    Duration::from_millis(ms)
}

/// Waits for what may take a while on a busy computer.
pub(super) fn eventually(what: &str, mut done: impl FnMut() -> bool) {
    let start = Instant::now();
    while !done() {
        assert!(start.elapsed() < Duration::from_secs(20), "{what}");
        thread::sleep(ms(1));
    }
}

/// Speakers that nobody has. No two tests use the same ones.
pub(super) fn nowhere() -> VoiceOutput {
    static COUNT: AtomicUsize = AtomicUsize::new(0);
    let id = format!("clarity-missing-{}", COUNT.fetch_add(1, Ordering::Relaxed));
    VoiceOutput::Speakers(Some(AudioDevice::speakers(id, "Missing".into())))
}

/// What an encoder makes of these buffers, and the caps of that.
fn encode(
    caps: &str,
    encoder: &str,
    content: impl Iterator<Item = (Duration, Duration, Vec<u8>)>,
) -> (gst::Caps, Vec<(Packet, bool)>) {
    crate::ensure_gstreamer().unwrap();
    let pipeline = gst::parse::launch(&format!(
        "appsrc name=in format=time max-bytes=0 caps=\"{caps}\" ! {encoder} \
         ! appsink name=out sync=false"
    ));
    let pipeline = pipeline.unwrap().downcast::<gst::Pipeline>().unwrap();
    let source = pipeline.by_name("in").unwrap();
    for (at, length, bytes) in content {
        let mut buffer = gst::Buffer::from_slice(bytes);
        let content = buffer.make_mut();
        content.set_pts(ClockTime::try_from(at).unwrap());
        content.set_duration(ClockTime::try_from(length).unwrap());
        let _: gst::FlowReturn = source.emit_by_name("push-buffer", &[&buffer]);
    }
    let _: gst::FlowReturn = source.emit_by_name("end-of-stream", &[]);
    let out = pipeline.by_name("out").unwrap();
    pipeline.set_state(gst::State::Playing).unwrap();
    let mut caps = None;
    let mut packets = Vec::new();
    while let Some(sample) = out.emit_by_name::<Option<gst::Sample>>("pull-sample", &[]) {
        caps = sample.caps_owned();
        let buffer = sample.buffer().unwrap();
        let packet = Packet {
            at: buffer.pts().unwrap().into(),
            length: buffer.duration().unwrap().into(),
            data: buffer.map_readable().unwrap().to_vec(),
        };
        let key = !buffer.flags().contains(gst::BufferFlags::DELTA_UNIT);
        packets.push((packet, key));
    }
    pipeline.set_state(gst::State::Null).unwrap();
    (caps.unwrap(), packets)
}

/// Each picture has its number in it, as eight black or white blocks.
pub(super) fn picture(number: usize) -> Vec<u8> {
    let bright = |x: usize| number >> (x * 8 / WIDTH) & 1 == 1;
    let pixels = (0..WIDTH * HEIGHT).map(|at| if bright(at % WIDTH) { 235 } else { 16 });
    pixels.chain([128; WIDTH * HEIGHT / 2]).collect()
}

pub(super) fn number(frame: &VideoFrame) -> usize {
    assert_eq!(
        (frame.width as usize, frame.height as usize),
        (WIDTH, HEIGHT)
    );
    let row = WIDTH * HEIGHT / 2;
    let bright = |bit: usize| frame.data[(row + (2 * bit + 1) * WIDTH / 16) * 4] > 128;
    (0..8).map(|bit| usize::from(bright(bit)) << bit).sum()
}

/// Four seconds of pictures with a key frame after every so many.
fn film(keys: usize) -> Vec<(Packet, bool)> {
    film_of(keys, picture)
}

pub(super) fn film_of(keys: usize, picture: impl Fn(usize) -> Vec<u8>) -> Vec<(Packet, bool)> {
    let caps = format!("video/x-raw,format=I420,width={WIDTH},height={HEIGHT},framerate=30/1");
    let encoder = format!("vp9enc deadline=1 cpu-used=8 keyframe-max-dist={keys}");
    let content = (0..=LAST).map(|n| (PICTURE * n as u32, PICTURE, picture(n)));
    encode(&caps, &encoder, content).1
}

/// Four seconds with a beep of 40 ms at every quarter of one, from so many channels. At double
/// speed not even a part of it that is left out is longer.
pub(super) fn beeps(channels: usize) -> (OpusHead, Vec<Packet>) {
    let sample = |at: usize| {
        let after = at % 12_000;
        let wave = (after as f64 / 48_000.0 * 1_000.0 * std::f64::consts::TAU).sin();
        let loud = if after < 1_920 { 26_000.0 } else { 0.0 };
        ((wave * loud) as i16).to_le_bytes().repeat(channels)
    };
    let content = (0..200).map(|n| {
        let part = (n * 960..(n + 1) * 960).flat_map(sample);
        (ms(20) * n as u32, ms(20), part.collect())
    });
    let caps = format!(
        "audio/x-raw,format=S16LE,rate=48000,channels={channels},layout=interleaved,\
         channel-mask=(bitmask){}",
        if channels == 1 { "0x0" } else { "0x3f" }
    );
    let (caps, packets) = encode(&caps, "opusenc bitrate=64000", content);
    let headers = caps.structure(0).unwrap().get::<gst::Array>("streamheader");
    let header = headers.unwrap()[0].get::<gst::Buffer>().unwrap();
    let head = OpusHead::read(&header.map_readable().unwrap()).unwrap();
    (
        head,
        packets.into_iter().map(|(packet, _)| packet).collect(),
    )
}

pub(super) fn clip(pictures: Vec<(Packet, bool)>, sound: Option<(OpusHead, Vec<Packet>)>) -> Clip {
    let mut writer = ClipWriter::new(MAX_FILE);
    for (packet, key) in pictures {
        writer
            .picture((WIDTH as u16, HEIGHT as u16), key, packet)
            .unwrap();
    }
    let (head, packets) = sound.unzip();
    for packet in packets.into_iter().flatten() {
        writer.sound(head.as_ref().unwrap(), packet).unwrap();
    }
    Clip::read(writer.finish().unwrap()).unwrap()
}

/// With a key frame every second.
pub(super) fn video() -> Clip {
    static CLIP: OnceLock<Clip> = OnceLock::new();
    CLIP.get_or_init(|| clip(film(30), Some(beeps(1)))).clone()
}

pub(super) fn voice() -> Clip {
    static CLIP: OnceLock<Clip> = OnceLock::new();
    CLIP.get_or_init(|| clip(Vec::new(), Some(beeps(1))))
        .clone()
}

/// A player, every picture that it showed, and how often its state was another one.
struct Show {
    player: Arc<Player>,
    seen: Arc<Mutex<Vec<Seen>>>,
    changes: Arc<AtomicUsize>,
}

struct Seen {
    now: Instant,
    /// Where the player was.
    place: Duration,
    frame: VideoFrame,
}

impl Show {
    fn new(clip: Clip, output: VoiceOutput) -> Self {
        let frames = FrameSink::default();
        let seen: Arc<Mutex<Vec<Seen>>> = Arc::default();
        let changes: Arc<AtomicUsize> = Arc::default();
        let player = Arc::new_cyclic(|player: &Weak<Player>| {
            let (slot, player, seen) = (Arc::downgrade(&frames), player.clone(), seen.clone());
            frames.wake_with(move || {
                let Some((slot, player)) = slot.upgrade().zip(player.upgrade()) else {
                    return;
                };
                let seen_now = Seen {
                    now: Instant::now(),
                    place: player.place(),
                    frame: slot.take().unwrap(),
                };
                seen.lock().unwrap().push(seen_now);
            });
            let changes = changes.clone();
            Player::new(clip, output, frames, move || {
                changes.fetch_add(1, Ordering::Relaxed);
            })
        });
        Self {
            player,
            seen,
            changes,
        }
    }

    fn wait(&self, state: PlayerState) {
        eventually(&format!("{state:?}"), || self.player.state() == state);
    }

    fn play(&self) {
        self.player.play();
        self.wait(PlayerState::Playing);
    }

    fn numbers(&self) -> Vec<usize> {
        let seen = self.seen.lock().unwrap();
        seen.iter().map(|seen| number(&seen.frame)).collect()
    }

    fn sizes(&self) -> Vec<(u32, u32)> {
        let seen = self.seen.lock().unwrap();
        seen.iter()
            .map(|seen| (seen.frame.width, seen.frame.height))
            .collect()
    }
}

/// What comes out at one end of a call, and when.
struct Ear(Arc<Mutex<Vec<(Instant, i16)>>>);

impl Ear {
    fn new(end: &gst::Element) -> Self {
        let heard: Arc<Mutex<Vec<(Instant, i16)>>> = Arc::default();
        let all = heard.clone();
        end.set_property("signal-handoffs", true);
        end.connect("handoff", false, move |args| {
            let now = Instant::now();
            let buffer = args[1].get::<gst::Buffer>().unwrap();
            let bytes = buffer.map_readable().unwrap();
            let left = bytes
                .as_chunks()
                .0
                .iter()
                .map(|&[low, high, _, _]| i16::from_le_bytes([low, high]));
            let timed = left.enumerate().map(|(at, sample)| {
                (
                    now + Duration::from_nanos(at as u64 * 1_000_000_000 / 48_000),
                    sample,
                )
            });
            all.lock().unwrap().extend(timed);
            None
        });
        Self(heard)
    }

    /// When each beep began.
    fn beeps(&self) -> Vec<Instant> {
        let heard = self.0.lock().unwrap();
        let mut loud = heard.iter().filter(|(_, sample)| sample.abs() > 8_000);
        let Some((first, _)) = loud.next() else {
            return Vec::new();
        };
        let (mut beeps, mut before) = (vec![*first], *first);
        for (at, _) in loud {
            if at.duration_since(before) > ms(50) {
                beeps.push(*at);
            }
            before = *at;
        }
        beeps
    }

    /// For how many milliseconds a beep was heard.
    fn loud(&self) -> usize {
        let heard = self.0.lock().unwrap();
        let loud = |part: &&[(Instant, i16)]| part.iter().any(|(_, sample)| *sample > 8_000);
        heard.chunks(48).filter(loud).count()
    }

    /// The loudest that was heard for this long from now on.
    fn loudness(&self, time: Duration) -> i16 {
        self.0.lock().unwrap().clear();
        thread::sleep(time);
        let heard = self.0.lock().unwrap();
        let loud = heard.iter().map(|(_, sample)| sample.saturating_abs());
        loud.max().unwrap_or(0)
    }
}

/// Does what the thread of a player does, until its state is this one.
fn look_until(player: &mut Worker, woken: &mpsc::Receiver<()>, state: PlayerState) {
    eventually(&format!("{state:?}"), || {
        let ControlFlow::Continue(next) = player.look() else {
            panic!("nobody closed it");
        };
        let there = player.shared.present().machine.public() == state;
        if !there {
            let _ = woken.recv_timeout(next.unwrap_or(ms(20)));
        }
        there
    });
}

/// A player that began to play, and does nothing more by itself.
fn playing(clip: Clip) -> Worker {
    let (mut player, woken) = Worker::new(clip, VoiceOutput::Test, FrameSink::default(), || {});
    player.shared.ask(|present| present.machine.play());
    look_until(&mut player, &woken, PlayerState::Playing);
    player
}

fn middle(mut all: Vec<Duration>) -> Duration {
    all.sort();
    all[all.len() / 2]
}

/// How far it is to the next beep, or back to the last one.
fn from_beep(place: Duration) -> Duration {
    let after = Duration::from_nanos((place.as_nanos() % QUARTER.as_nanos()) as u64);
    after.min(QUARTER - after)
}

/// Measures at every speed how far sound and picture are off. A busy computer can be late, but not
/// each time.
fn at_every_speed(off: impl Fn(Speed) -> Duration + Sync) {
    let off = &off;
    thread::scope(|all| {
        for speed in Speed::ALL {
            all.spawn(move || {
                let mut tries = Vec::new();
                while tries.last().is_none_or(|off| *off >= TOGETHER) {
                    assert!(tries.len() < 3, "{speed:?}: {tries:?}");
                    tries.push(off(speed));
                }
            });
        }
    });
}

#[test]
fn a_video_plays_to_the_end_with_every_picture_at_its_time() {
    at_every_speed(|speed| {
        let show = Show::new(video(), VoiceOutput::Test);
        show.player.set_speed(speed);
        show.play();
        show.wait(PlayerState::Ended);
        assert_eq!(show.player.place(), video().length());
        let numbers = show.numbers();
        assert!(numbers.is_sorted_by(|a, b| a < b), "{numbers:?}");
        assert_eq!((numbers[0], numbers[numbers.len() - 1]), (0, LAST));
        assert!(numbers.len() > LAST / 2, "{speed:?}: {numbers:?}");
        let seen = show.seen.lock().unwrap();
        let late = seen.iter().zip(numbers);
        let late = late.map(|(seen, number)| seen.place.abs_diff(PICTURE * number as u32));
        middle(late.collect())
    });
}

#[test]
fn sound_and_picture_stay_together_also_after_seeking() {
    at_every_speed(|speed| {
        let output = nowhere();
        let call = EmptyCall::new(&output);
        let ear = Ear::new(&call.speakers);
        let show = Show::new(video(), output);
        show.player.set_speed(speed);
        show.play();
        eventually("it plays", || show.player.place() > ms(900));
        show.player.seek(ms(2_100));
        show.wait(PlayerState::Ended);
        let seen = show.seen.lock().unwrap();
        let beeps = ear.beeps();
        assert!(beeps.len() > 5, "{speed:?}: {}", beeps.len());
        // Where the picture was that was seen when a beep was heard.
        let apart = beeps.iter().filter_map(|beep| {
            let seen = seen.iter().rfind(|seen| seen.now <= *beep)?;
            let shown = beep.duration_since(seen.now).mul_f64(speed.factor());
            Some(from_beep(PICTURE * number(&seen.frame) as u32 + shown))
        });
        middle(apart.collect())
    });
}

#[test]
fn seeking_shows_the_picture_there_also_while_it_is_paused() {
    let show = Show::new(video(), VoiceOutput::Test);
    let length = video().length();
    let far = Duration::from_secs(60);
    for to in [
        ms(0),
        ms(1_234),
        ms(1_300),
        ms(2_710),
        ms(700),
        ms(3_999),
        ms(20),
        length,
        far,
    ] {
        show.player.seek(to);
        show.wait(PlayerState::Paused);
        assert_eq!(show.player.place(), to.min(length));
        let expected = (to.as_nanos() / PICTURE.as_nanos()).min(LAST as u128) as usize;
        assert_eq!(show.numbers().last(), Some(&expected), "{to:?}");
    }
}

#[test]
fn only_the_last_place_counts_while_somebody_drags_along_the_bar() {
    let show = Show::new(video(), VoiceOutput::Test);
    for state in [PlayerState::Paused, PlayerState::Playing] {
        if state == PlayerState::Playing {
            show.play();
        }
        show.seen.lock().unwrap().clear();
        let mut steps = 0;
        eventually("pictures on the way", || {
            show.player.seek(ms(steps * 37 % 4_000));
            steps += 1;
            show.numbers().len() > 5
        });
        for step in 0..10_000 {
            show.player.seek(ms(step * 37 % 4_000));
        }
        // They touch the end of the bar, too, and go back.
        show.player.seek(video().length());
        show.wait(match state {
            PlayerState::Playing => PlayerState::Ended,
            _ => state,
        });
        show.player.seek(ms(2_710));
        let asked = Instant::now();
        show.wait(state);
        assert!(
            asked.elapsed() < Duration::from_secs(1),
            "{:?}",
            asked.elapsed()
        );
        assert!(show.player.place() < ms(3_000));
        eventually("the picture there", || show.numbers().contains(&81));
        let shown = show.numbers().len();
        assert!(shown < 1_000, "{shown} pictures");
    }
}

#[test]
fn the_old_place_falls_silent_while_the_picture_of_the_new_one_is_decoded() {
    // From its only key frame on, that takes a while.
    let mut player = playing(clip(film(200), Some(beeps(1))));
    let Hearing::Open(speakers) = &player.hearing else {
        panic!("nothing is heard");
    };
    let parts = Arc::new(AtomicUsize::new(0));
    let count = parts.clone();
    speakers
        .end()
        .add_probe(gst::PadProbeType::BUFFER, move |_, _| {
            count.fetch_add(1, Ordering::Relaxed);
            gst::PadProbeReturn::Ok
        });
    let shared = player.shared.clone();
    shared.ask(|present| present.machine.seek(ms(3_900), Instant::now()));
    let _ = player.look();
    assert!(player.sound.is_none(), "the picture is there already");
    let before = parts.load(Ordering::Relaxed);
    thread::sleep(ms(100));
    // One of 10 ms was on its way.
    let more = parts.load(Ordering::Relaxed) - before;
    assert!(more < 3, "{more} parts");
}

#[test]
fn a_player_that_is_paused_or_over_has_nothing_to_do_and_no_speakers() {
    let (mut player, woken) = Worker::new(video(), VoiceOutput::Test, FrameSink::default(), || {});
    let shared = &player.shared.clone();
    for (at, end) in [
        (ms(0), PlayerState::Paused),
        (ms(3_900), PlayerState::Ended),
    ] {
        shared.ask(|present| present.machine.seek(at, Instant::now()));
        shared.ask(|present| present.machine.play());
        look_until(&mut player, &woken, PlayerState::Playing);
        assert!(matches!(player.hearing, Hearing::Open(_)));
        assert!(player.sound.is_some() && player.pictures.is_some() && player.on_time.is_some());
        if end == PlayerState::Paused {
            shared.ask(|present| present.machine.pause(Instant::now()));
        }
        look_until(&mut player, &woken, end);
        // It looks again only once somebody wakes it.
        assert_eq!(player.look(), ControlFlow::Continue(None));
        assert!(matches!(player.hearing, Hearing::Closed));
        assert!(player.sound.is_none() && player.on_time.is_none());
        assert_eq!(player.pictures.is_some(), end == PlayerState::Paused);
    }
    shared.ask(|present| present.machine.close());
    assert_eq!(player.look(), ControlFlow::Break(()));
}

#[test]
fn a_player_tells_whenever_its_state_is_another_one() {
    let show = Show::new(voice(), VoiceOutput::Test);
    let changes = |count| {
        eventually("another state", || {
            show.changes.load(Ordering::Relaxed) == count
        });
    };
    show.player.seek(ms(3_900));
    show.wait(PlayerState::Paused);
    // It waited, and was paused again.
    changes(2);
    show.player.play();
    show.wait(PlayerState::Ended);
    show.player.pause();
    show.player.set_volume(0.5);
    // It waited, played and ended.
    changes(5);
}

#[test]
fn dropping_a_player_ends_its_thread_and_tells_nobody() {
    let show = Show::new(video(), VoiceOutput::Test);
    show.play();
    let (shared, changes) = (Arc::downgrade(&show.player.shared), show.changes.clone());
    let before = changes.load(Ordering::Relaxed);
    drop(show);
    eventually("its thread is gone", || shared.strong_count() == 0);
    assert_eq!(changes.load(Ordering::Relaxed), before);
}

#[test]
fn after_damage_it_goes_on_with_the_next_key_frame() {
    let mut pictures = film(30);
    for (packet, _) in &mut pictures[40..45] {
        packet.data.truncate(14);
    }
    let show = Show::new(clip(pictures, Some(beeps(1))), VoiceOutput::Test);
    show.player.seek(ms(1_000));
    show.play();
    show.wait(PlayerState::Ended);
    let numbers = show.numbers();
    assert!(
        numbers.contains(&39) && numbers.contains(&LAST),
        "{numbers:?}"
    );
    assert!(
        !numbers.iter().any(|number| (40..60).contains(number)),
        "{numbers:?}"
    );
    show.player.seek(ms(1_500));
    show.wait(PlayerState::Paused);
    assert_eq!(
        show.numbers().last(),
        Some(&60),
        "the next picture that there is"
    );
}

#[test]
fn damage_of_any_kind_never_holds_up_a_player() {
    thread::scope(|all| {
        for seed in 1..=8 {
            all.spawn(move || {
                let mut dice = fixtures::Dice(seed);
                for _ in 0..20 {
                    let (name, file) = fixtures::FILES[dice.roll(fixtures::FILES.len())];
                    let mut file = file.to_vec();
                    for _ in 0..=dice.roll(8) {
                        dice.damage(&mut file);
                    }
                    let Ok(clip) = Clip::read(file) else { continue };
                    let near_the_end = clip.length().saturating_sub(ms(200));
                    let show = Show::new(clip, VoiceOutput::Test);
                    show.player.set_speed(Speed::Double);
                    show.player.seek(near_the_end);
                    show.player.play();
                    eventually(name, || {
                        let state = show.player.state();
                        matches!(state, PlayerState::Ended | PlayerState::Failed(_))
                    });
                }
            });
        }
    });
}

#[test]
fn a_video_with_nothing_but_damage_fails_unless_there_is_sound() {
    for keys in [1, 200] {
        let pictures = || {
            let mut pictures = film(keys);
            for (packet, _) in &mut pictures {
                packet.data.truncate(14);
            }
            pictures
        };
        let show = Show::new(clip(pictures(), None), VoiceOutput::Test);
        show.player.play();
        show.wait(PlayerState::Failed(PlayerProblem::Damaged));
        let show = Show::new(clip(pictures(), Some(beeps(1))), VoiceOutput::Test);
        show.player.seek(ms(3_800));
        show.play();
        show.wait(PlayerState::Ended);
        assert!(show.seen.lock().unwrap().is_empty());
    }
}

#[test]
fn another_size_in_the_middle_is_followed() {
    for (name, most) in [
        ("chromium-resized-vp9", 2),
        ("chromium-resized-av1", 2),
        ("firefox-resized", 2),
        ("svt-resized-av1", 36),
    ] {
        let clip = match Clip::read(fixtures::file(name).to_vec()) {
            // Not every Linux can play AV1.
            Err(Unplayable::Missing("av1dec")) => continue,
            clip => clip.unwrap(),
        };
        let show = Show::new(clip, VoiceOutput::Test);
        show.player.play();
        show.wait(PlayerState::Ended);
        let mut sizes = show.sizes();
        sizes.dedup();
        assert!((2..=most).contains(&sizes.len()), "{name}: {sizes:?}");
    }
}

#[test]
fn a_video_whose_pixels_are_not_square_is_shown_in_its_shape() {
    let file = video().file().clone();
    let mut contents = webm::read(&file).unwrap();
    let track = contents.picture.as_mut().unwrap();
    (track.size, track.stretched) = ((320, 100), true);
    let clip = crate::clip::Clip(Arc::new((file, contents)));
    let show = Show::new(clip, VoiceOutput::Test);
    show.player.seek(ms(0));
    show.wait(PlayerState::Paused);
    assert_eq!(show.sizes(), [(320, 100)]);
}

#[test]
fn without_speakers_a_video_goes_on_and_a_voice_message_says_so() {
    for output in [VoiceOutput::Silent, nowhere()] {
        let show = Show::new(video(), output.clone());
        show.player.seek(ms(3_500));
        show.play();
        show.wait(PlayerState::Ended);
        assert_eq!(show.numbers().last(), Some(&LAST));

        let show = Show::new(voice(), output);
        show.player.play();
        show.wait(PlayerState::Failed(PlayerProblem::NoSpeakers));
        show.player.use_output(VoiceOutput::Test);
        show.play();
    }
}

#[test]
fn what_fails_while_it_plays_ends_a_voice_message_and_only_silences_a_video() {
    use gst::message::{Error, Warning};
    for clip in [voice(), video()] {
        for (why, message) in [
            (
                PlayerProblem::NoSpeakers,
                Error::new(gst::ResourceError::Write, "unplugged"),
            ),
            (
                PlayerProblem::NoSpeakers,
                Warning::new(gst::ResourceError::NotFound, "the system has none"),
            ),
            (
                PlayerProblem::Damaged,
                Error::new(gst::StreamError::Decode, "damaged"),
            ),
        ] {
            let mut player = playing(clip.clone());
            let (Hearing::Open(speakers), Some(sound)) = (&player.hearing, &player.sound) else {
                panic!("nothing is heard");
            };
            let failed = match why {
                PlayerProblem::Damaged => sound.run.out.clone(),
                _ => speakers.end().parent_element().unwrap(),
            };
            failed.post_message(message).unwrap();
            let _ = player.look();
            let state = player.shared.present().machine.public();
            if clip.pictures().is_none() {
                assert_eq!(state, PlayerState::Failed(why));
            } else {
                assert_eq!(state, PlayerState::Playing);
                assert!(matches!(player.hearing, Hearing::Lost { .. }), "{why:?}");
            }
        }
    }
}

#[test]
fn speakers_that_play_nothing_are_given_up_after_a_while() {
    let output = nowhere();
    let call = EmptyCall::new(&output);
    // Nothing gets through to its speakers any more.
    call.reference.set_state(gst::State::Paused).unwrap();
    let (mut player, _woken) = Worker::new(voice(), output, FrameSink::default(), || {});
    let shared = player.shared.clone();
    shared.ask(|present| present.machine.play());
    let _ = player.look();
    let state = || shared.present().machine.public();
    assert_eq!(state(), PlayerState::Waiting { plays: true });
    player.sound.as_mut().unwrap().began = Instant::now().checked_sub(LIMIT).unwrap();
    let _ = player.look();
    assert_eq!(state(), PlayerState::Failed(PlayerProblem::NoSpeakers));
}

#[test]
fn speakers_that_were_lost_are_tried_again_after_a_while() {
    let (mut player, _woken) = Worker::new(video(), VoiceOutput::Test, FrameSink::default(), || {});
    for (since, again) in [(ms(0), false), (RETRY + ms(1), true)] {
        player.hearing = Hearing::Lost {
            output: VoiceOutput::Test,
            since: Instant::now().checked_sub(since).unwrap(),
        };
        player.open_speakers();
        assert_eq!(matches!(player.hearing, Hearing::Open(_)), again);
    }
}

#[test]
fn another_output_takes_over_where_it_is() {
    let show = Show::new(video(), VoiceOutput::Test);
    show.player.seek(ms(500));
    show.play();
    for output in [VoiceOutput::Silent, nowhere(), VoiceOutput::Test] {
        let before = (show.player.place(), show.changes.load(Ordering::Relaxed));
        show.player.use_output(output);
        eventually("it waits and plays again", || {
            show.changes.load(Ordering::Relaxed) == before.1 + 2
        });
        assert_eq!(show.player.state(), PlayerState::Playing);
        assert!((before.0..before.0 + ms(1_000)).contains(&show.player.place()));
    }
}

#[test]
fn during_a_call_it_plays_through_the_mix_of_the_call() {
    let output = nowhere();
    let call = EmptyCall::new(&output);
    let ear = Ear::new(&call.reference);
    let show = Show::new(video(), output);
    show.play();
    assert_eq!(call.guests(), 1);
    eventually("the echo canceller hears it", || !ear.beeps().is_empty());
    show.player.pause();
    eventually("it left", || call.guests() == 0);
    show.play();
    assert_eq!(call.guests(), 1);
    drop(show);
    eventually("it left", || call.guests() == 0);
}

#[test]
fn a_seek_during_a_call_leaves_nothing_out() {
    let output = nowhere();
    let call = EmptyCall::new(&output);
    let ear = Ear::new(&call.speakers);
    // One beep at the beginning, and eight in the second half.
    let (head, mut sound) = beeps(1);
    sound.retain(|packet| !(ms(100)..ms(1_990)).contains(&packet.at));
    let show = Show::new(clip(Vec::new(), Some((head, sound))), output);
    // A busy computer can lose a part of the last one, but not each time.
    eventually("all of it is heard", || {
        show.play();
        eventually("the first beep is over", || show.player.place() > ms(100));
        ear.0.lock().unwrap().clear();
        show.player.seek(ms(3_750));
        show.wait(PlayerState::Ended);
        (38..43).contains(&ear.loud())
    });
}

#[test]
fn a_call_that_ends_takes_only_the_sound_with_it() {
    let output = nowhere();
    let call = EmptyCall::new(&output);
    let (video, voice) = (
        Show::new(video(), output.clone()),
        Show::new(voice(), output.clone()),
    );
    video.play();
    voice.play();
    drop(call);
    voice.wait(PlayerState::Failed(PlayerProblem::NoSpeakers));
    video.wait(PlayerState::Ended);
    assert_eq!(video.numbers().last(), Some(&LAST));
    let next = EmptyCall::new(&output);
    voice.play();
    assert_eq!(next.guests(), 1);
}

#[test]
fn the_volume_changes_while_it_plays() {
    let output = nowhere();
    let call = EmptyCall::new(&output);
    let ear = Ear::new(&call.speakers);
    let show = Show::new(voice(), output);
    show.play();
    let full = ear.loudness(ms(600));
    show.player.set_volume(0.25);
    eventually("a quarter", || {
        let quarter = ear.loudness(ms(300));
        (full / 6..full / 3).contains(&quarter)
    });
    show.player.set_muted(true);
    eventually("silence", || ear.loudness(ms(300)) == 0);
    show.player.set_muted(false);
    show.player.set_volume(f64::NAN);
    show.player.seek(ms(0));
    eventually("a quarter", || {
        let quarter = ear.loudness(ms(300));
        (full / 6..full / 3).contains(&quarter)
    });
}

#[test]
fn the_voices_of_a_call_go_on_without_a_gap() {
    let output = nowhere();
    let call = EmptyCall::new(&output);
    let voice_of_a_friend = gst::parse::bin_from_description(
        &format!(
            "audiotestsrc is-live=true freq=440 samplesperbuffer=480 ! {PCM} ! volume volume=0.2"
        ),
        true,
    );
    CallMix::to(&output)
        .unwrap()
        .join(&voice_of_a_friend.unwrap())
        .unwrap();
    let ear = Ear::new(&call.speakers);
    eventually("the voice", || ear.loudness(ms(20)) > 5_000);
    ear.0.lock().unwrap().clear();
    let show = Show::new(voice(), output);
    for _ in 0..5 {
        show.play();
        thread::sleep(ms(50));
        show.player.pause();
        eventually("it left", || call.guests() == 1);
    }
    let heard = ear.0.lock().unwrap();
    // The tone passes zero much quicker than that.
    let parts = heard.chunks(48);
    let quiet = parts.map(|part| part.iter().all(|(_, sample)| sample.abs() < 300));
    let quiet: Vec<_> = quiet.collect();
    let gaps = quiet.windows(2).filter(|pair| *pair == [false, true]);
    // A busy computer can cause one. Every start and end of the player would.
    assert!(gaps.count() < 5);
}
