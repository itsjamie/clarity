//! The sound of a clip from one place on, without holes until the end of the clip.
use super::{
    PlayerProblem, Speed, Wake,
    run::{Run, Start, clock},
    speakers::{Entrance, SILENCE, Speakers},
};
use crate::{
    Clip,
    clip::webm::{SoundCodec, SoundTrack},
};
use gstreamer::{self as gst, ClockTime, prelude::*};
use std::{
    sync::{Arc, Mutex, OnceLock},
    time::{Duration, Instant},
};

const RATE: u64 = 48_000;
/// Decoders of Opus need this much before what they make is right (RFC 7845, 4.6). It is more
/// than enough for Vorbis.
const SETTLE: Duration = Duration::from_millis(80);
/// Files are not exact about when a packet is due, and `scaletempo` is not about what it makes.
/// Up to here samples just follow each other.
const TOLERANCE: u64 = RATE * 60 / 1_000;
/// How long before it is due the first part comes. A mixer is a little ahead.
const LEAD: ClockTime = ClockTime::from_mseconds(20);
/// Silence after the end, so that the end itself is heard.
const REST: Duration = Duration::from_millis(100);

pub(super) struct Sound {
    /// What is said about this one is about this turn of the player.
    pub(super) turn: u64,
    pub(super) began: Instant,
    pub(super) run: Run,
    from: Duration,
    speed: f64,
    /// When the speakers play the first of it, in their time.
    start: Arc<OnceLock<ClockTime>>,
}

impl Sound {
    pub(super) fn new(
        clip: &Clip,
        turn: u64,
        from: Duration,
        speed: Speed,
        speakers: &Speakers,
        wake: &Wake,
    ) -> Result<Self, PlayerProblem> {
        let track = clip.sound().expect("this clip has sound");
        let speed = speed.factor();
        let run = Run::new(
            &format!(
                "{} tolerance=40000000 max-errors=-1 ! audioconvert ! audioresample \
                 ! audio/x-raw,format=S16LE,rate={RATE},channels=2,layout=interleaved ! scaletempo",
                track.codec.decoder()
            ),
            wake,
        )
        .map_err(|_| PlayerProblem::MissingParts)?;
        run.out.set_property("max-buffers", 1_u32);
        let start = Arc::new(OnceLock::new());
        let all = clip.length().saturating_sub(from).div_f64(speed) + REST;
        let feed = Feed {
            entrance: speakers.enter(),
            start: start.clone(),
            done: 0,
            all: samples(clock(all)),
        };
        feed.connect(&run.out);
        let stamp = from + track.delay;
        let packets = clip.sound_packets(stamp.saturating_sub(SETTLE));
        let start_at = Start {
            stamp,
            place: from,
            speed,
        };
        run.go(track.codec.caps(), &start_at, packets);
        Ok(Self {
            turn,
            began: Instant::now(),
            run,
            from,
            speed,
            start,
        })
    }

    /// The place that is heard right now. None before the first of it.
    pub(super) fn heard(&self, speakers: &Speakers) -> Option<Duration> {
        let since = speakers.played()?.checked_sub(*self.start.get()?)?;
        Some(self.from + Duration::from(since).mul_f64(self.speed))
    }
}

/// Puts the samples where the speakers take them, one after the other.
struct Feed {
    entrance: Entrance,
    start: Arc<OnceLock<ClockTime>>,
    /// In samples.
    done: u64,
    all: u64,
}

impl Feed {
    fn connect(self, out: &gst::Element) {
        let feed = Arc::new(Mutex::new(self));
        let rest = feed.clone();
        out.connect("new-sample", false, move |args| {
            let out = args[0].get::<gst::Element>().ok()?;
            let sample = out.emit_by_name::<Option<gst::Sample>>("pull-sample", &[]);
            let mut feed = feed.lock().expect("sound");
            let taken = sample.is_none_or(|sample| feed.add(&sample).is_some());
            let flow = if taken {
                gst::FlowReturn::Ok
            } else {
                gst::FlowReturn::Eos
            };
            Some(flow.to_value())
        });
        out.connect("eos", false, move |_| {
            let mut feed = rest.lock().expect("sound");
            let all = feed.all;
            feed.silence(all);
            None
        });
    }

    /// None once nobody hears this any more.
    fn add(&mut self, sample: &gst::Sample) -> Option<()> {
        let segment = sample.segment()?.downcast_ref::<ClockTime>()?;
        let buffer = sample.buffer()?;
        let due = samples(segment.to_running_time(buffer.pts())?);
        if due > self.done + TOLERANCE {
            self.silence(due)?;
        }
        let early = self.done.saturating_sub(due);
        let skip = if early > TOLERANCE { early } else { 0 };
        let mut at = usize::try_from(skip * FRAME as u64).ok()?;
        while at < buffer.size() && self.done < self.all {
            let end = (at + SILENCE.len()).min(buffer.size());
            let part = buffer
                .copy_region(gst::BufferCopyFlags::MEMORY, at..end)
                .ok()?;
            self.push(part)?;
            at = end;
        }
        Some(())
    }

    fn silence(&mut self, until: u64) -> Option<()> {
        while self.done < until.min(self.all) {
            let left = usize::try_from(until.min(self.all) - self.done).ok()?;
            let part = &SILENCE[..SILENCE.len().min(left * FRAME)];
            self.push(gst::Buffer::from_slice(part))?;
        }
        Some(())
    }

    fn push(&mut self, mut part: gst::Buffer) -> Option<()> {
        let start = *self.start.get_or_init(|| self.entrance.now() + LEAD);
        let first = self.done == 0;
        let count = (part.size() / FRAME) as u64;
        let content = part.make_mut();
        content.set_pts(start + time(self.done));
        content.set_duration(time(count));
        if first {
            content.set_flags(gst::BufferFlags::DISCONT);
        }
        self.done += count;
        self.entrance.push(part)
    }
}

/// The bytes of one sample for both ears.
const FRAME: usize = 4;

fn samples(time: ClockTime) -> u64 {
    time.nseconds() * RATE / 1_000_000_000
}

fn time(samples: u64) -> ClockTime {
    ClockTime::from_nseconds(samples * 1_000_000_000 / RATE)
}

impl SoundCodec {
    pub(super) fn decoder(&self) -> &'static str {
        match self {
            Self::Opus(_) => "opusdec",
            Self::Vorbis(_) => "vorbisdec",
        }
    }

    fn caps(&self) -> gst::Caps {
        let Self::Opus(head) = self else {
            return gst::Caps::new_empty_simple("audio/x-vorbis");
        };
        let caps = gst::Caps::builder("audio/x-opus")
            .field("rate", RATE as i32)
            .field("channels", i32::from(head.channels()))
            .field(
                "channel-mapping-family",
                i32::from(head.mapping().is_some()),
            );
        let Some((streams, pairs, speakers)) = head.mapping() else {
            return caps.build();
        };
        caps.field("stream-count", i32::from(streams))
            .field("coupled-count", i32::from(pairs))
            .field(
                "channel-mapping",
                gst::Array::new(speakers.iter().map(|&from| i32::from(from))),
            )
            .build()
    }
}

impl SoundTrack {
    /// The packet to begin with for what is heard at this time. It says itself when it is due.
    fn first(&self, at: Duration) -> usize {
        let after = self.index.partition_point(|entry| entry.at() <= at);
        let time = self.index[after.saturating_sub(1)].at();
        self.index.partition_point(|entry| entry.at() < time)
    }
}

impl Clip {
    fn sound_packets(&self, at: Duration) -> impl Iterator<Item = gst::Buffer> + Send + use<> {
        let track = self.sound().expect("this clip has sound");
        let heads: &[Vec<u8>] = match &track.codec {
            SoundCodec::Opus(_) => &[],
            SoundCodec::Vorbis(head) => head.packets(),
        };
        let heads: Vec<_> = heads.iter().cloned().map(gst::Buffer::from_slice).collect();
        let (first, count) = (track.first(at), track.index.len());
        let clip = self.clone();
        let packets = (first..count).filter_map(move |packet| clip.sound_packet(packet, first));
        heads.into_iter().chain(packets)
    }

    fn sound_packet(&self, packet: usize, first: usize) -> Option<gst::Buffer> {
        let index = &self.sound()?.index;
        let entry = index.get(packet)?;
        let mut buffer = self.packet(entry);
        // With the time of the one before it, nobody knows when it is due.
        if packet == first || index[packet - 1].at() < entry.at() {
            buffer.make_mut().set_pts(clock(entry.at()));
        }
        Some(buffer)
    }
}

#[cfg(test)]
mod tests {
    use super::{
        super::{
            speakers::Device,
            tests::{beeps, clip, eventually, ms, voice},
        },
        *,
    };
    use crate::{VoiceOutput, clip::fixtures};

    /// All that is played from this place on, as the place of each sample and how loud it is.
    fn play(clip: &Clip, from: Duration, speed: Speed) -> Vec<(Duration, i16)> {
        crate::ensure_gstreamer().unwrap();
        let (wake, _woken) = Wake::new();
        let speakers = Speakers::open(&VoiceOutput::Test, &wake).unwrap();
        eventually("they open", || speakers.device() == Device::Open);
        let heard: Arc<Mutex<Vec<(ClockTime, i16)>>> = Arc::default();
        let all = heard.clone();
        speakers
            .end()
            .add_probe(gst::PadProbeType::BUFFER, move |_, info| {
                let buffer = info.buffer().unwrap();
                let start = samples(buffer.pts().unwrap());
                let bytes = buffer.map_readable().unwrap();
                let left = bytes
                    .as_chunks()
                    .0
                    .iter()
                    .map(|&[low, high, _, _]| i16::from_le_bytes([low, high]));
                let timed = (start..).map(time).zip(left);
                all.lock().unwrap().extend(timed);
                gst::PadProbeReturn::Ok
            });
        let sound = Sound::new(clip, 1, from, speed, &speakers, &wake).unwrap();
        eventually("it is over", || {
            assert!(!sound.run.is_broken());
            let place = sound.heard(&speakers);
            place.is_some_and(|place| place >= clip.length())
        });
        let start = *sound.start.get().unwrap();
        let heard = heard.lock().unwrap();
        let since = heard.iter().filter(|(at, _)| *at >= start);
        since
            .map(|(at, sample)| {
                let passed = Duration::from(*at - start);
                (
                    from + passed.mul_f64(speed.factor()),
                    sample.saturating_abs(),
                )
            })
            .collect()
    }

    /// Where the beeps begin.
    fn beginnings(heard: &[(Duration, i16)]) -> Vec<Duration> {
        let mut loud = heard
            .iter()
            .filter(|(_, sample)| *sample > 4_000)
            .map(|(at, _)| *at);
        let mut before = loud.next().expect("something is heard");
        let mut all = vec![before];
        for at in loud {
            if at - before > ms(100) {
                all.push(at);
            }
            before = at;
        }
        all
    }

    #[test]
    fn every_beep_is_heard_where_it_is_in_the_clip() {
        let whole = voice();
        // A recorder that was paused leaves nothing behind for that time.
        let mut paused = beeps(1);
        paused
            .1
            .retain(|packet| !(ms(990)..ms(1_990)).contains(&packet.at));
        let paused = clip(Vec::new(), Some(paused));
        let surround = clip(Vec::new(), Some(beeps(6)));
        let cases = [
            (&whole, ms(0), Speed::Normal, (0..16).collect()),
            (&whole, ms(1_050), Speed::Normal, (5..16).collect()),
            (&whole, ms(0), Speed::OneAndAHalf, (0..16).collect()),
            (&whole, ms(1_345), Speed::OneAndAHalf, (6..16).collect()),
            (&whole, ms(0), Speed::Double, (0..16).collect()),
            (&whole, ms(3_100), Speed::Double, (13..16).collect()),
            (
                &paused,
                ms(300),
                Speed::Normal,
                (2..4).chain(8..16).collect(),
            ),
            (&surround, ms(2_550), Speed::Normal, (11..16).collect()),
        ];
        std::thread::scope(|all| {
            for (clip, from, speed, beeps) in cases {
                all.spawn(move || {
                    let beeps: Vec<u64> = beeps;
                    let heard = beginnings(&play(clip, from, speed));
                    let exact = if speed == Speed::Normal {
                        ms(1)
                    } else {
                        ms(40)
                    };
                    let fits = |(at, beep): (&Duration, &u64)| at.abs_diff(ms(250 * beep)) < exact;
                    assert!(
                        heard.len() == beeps.len() && heard.iter().zip(&beeps).all(fits),
                        "{speed:?} from {from:?}: {heard:?}"
                    );
                });
            }
        });
    }

    #[test]
    fn the_sound_of_every_recorder_plays_without_a_hole() {
        std::thread::scope(|all| {
            for name in [
                "chromium-opus",
                "chromium-vp8",
                "firefox-opus",
                "firefox-vp8",
                "gst-vorbis",
            ] {
                all.spawn(move || {
                    let clip = Clip::read(fixtures::file(name).to_vec()).unwrap();
                    let heard = play(&clip, ms(0), Speed::Normal);
                    let end = clip.length() - ms(60);
                    let heard: Vec<_> = heard
                        .iter()
                        .filter(|(at, _)| (ms(60)..end).contains(at))
                        .collect();
                    // A tone of 440 Hz is loud in every 5 ms.
                    let holes = heard
                        .chunks(240)
                        .filter(|part| part.iter().all(|(_, sample)| *sample < 1_000));
                    assert_eq!(holes.count(), 0, "{name}");
                    assert!(heard.len() > 24_000, "{name}");
                });
            }
        });
    }

    /// What a decoder makes first is much too quiet.
    #[test]
    fn a_seek_does_not_begin_with_quiet_sound() {
        let clip = Clip::read(fixtures::file("chromium-opus").to_vec()).unwrap();
        let heard = play(&clip, ms(1_000), Speed::Normal);
        let loudest = |part: &[(Duration, i16)]| part.iter().map(|(_, sample)| *sample).max();
        let (first, usual) = (loudest(&heard[..240]), loudest(&heard[9_600..]));
        assert!(
            first.unwrap() > usual.unwrap() / 3 * 2,
            "{first:?} {usual:?}"
        );
    }

    #[test]
    fn sound_that_overlaps_is_only_heard_once() {
        crate::ensure_gstreamer().unwrap();
        let speakers = Speakers::open(&VoiceOutput::Test, &Wake::new().0).unwrap();
        let mut feed = Feed {
            entrance: speakers.enter(),
            start: Arc::default(),
            done: 0,
            all: RATE,
        };
        // Each one is 100 ms long. The last one is only a little early, as files are.
        for (at, end) in [(0, 100), (10, 110), (60, 210)] {
            let mut buffer = gst::Buffer::from_slice([0; 19_200]);
            buffer.make_mut().set_pts(ClockTime::from_mseconds(at));
            let segment = gst::FormattedSegment::<ClockTime>::new();
            let sample = gst::Sample::builder().buffer(&buffer).segment(&segment);
            feed.add(&sample.build()).unwrap();
            assert_eq!(time(feed.done), ClockTime::from_mseconds(end));
        }
    }
}
