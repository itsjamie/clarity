//! The pictures of a clip, each one at its time.
use super::{
    PlayerProblem, Wake,
    run::{Run, Start, clock},
};
use crate::{
    Clip, FrameSink,
    clip::{
        frames::PictureCodec,
        webm::{Entry, PictureTrack},
    },
    colors::TELEVISION,
    playback::frame_from_sample,
};
use gstreamer::{self as gst, prelude::*};
use std::time::{Duration, Instant};

/// Pictures from one place on, as far as they lead without going back.
pub(super) struct Pictures {
    clip: Clip,
    /// All of them are scaled to this size. Otherwise they stay as they are.
    size: Option<(u32, u32)>,
    wake: Wake,
    /// None once there is nothing left that could be decoded.
    run: Option<Run>,
    /// The packet that it began with.
    first: usize,
    began: Instant,
    /// The picture that is shown is the right one from here on.
    since: Duration,
    /// Until here. None as long as no picture is shown.
    until: Option<Duration>,
    next: Option<Picture>,
    failures: u32,
}

struct Picture {
    from: Duration,
    until: Duration,
    sample: gst::Sample,
}

impl Pictures {
    /// So far ahead it is quicker to go on than to begin again at a key frame.
    const NEAR: Duration = Duration::from_millis(250);
    /// This much too late, it is time to leave some out.
    const LATE: Duration = Duration::from_millis(500);
    /// So long a picture may take that nobody waits for any more.
    const PATIENCE: Duration = Duration::from_millis(250);
    /// Without one picture in between. Then it is no use to try the next key frame.
    const MOST_FAILURES: u32 = 10;
    /// Before the player looks again whether it still has to play. A file can have a million
    /// pictures for the same moment.
    const AT_ONCE: usize = 8;

    /// Begins with the picture at this place.
    pub(super) fn new(
        clip: &Clip,
        size: Option<(u32, u32)>,
        at: Duration,
        wake: &Wake,
    ) -> Result<Self, PlayerProblem> {
        let mut pictures = Self {
            clip: clip.clone(),
            size,
            wake: wake.clone(),
            run: None,
            first: 0,
            began: Instant::now(),
            since: Duration::ZERO,
            until: None,
            next: None,
            failures: 0,
        };
        let at = at.min(pictures.last());
        pictures.go(pictures.track().key_before(at), at)?;
        pictures.since = at;
        Ok(pictures)
    }

    fn track(&self) -> &PictureTrack {
        self.clip.pictures().expect("this clip has pictures")
    }

    /// Where the last picture begins. It stays until the end.
    fn last(&self) -> Duration {
        self.track().index.last().expect("there is one").at()
    }

    fn go(&mut self, first: usize, place: Duration) -> Result<(), PlayerProblem> {
        let codec = self.track().codec;
        // A damaged packet ends it, because the pictures after it would be damaged, too.
        let mut chain = format!("{} max-errors=0", codec.decoder());
        if codec.decoder() == "dav1ddec" {
            // With frames in flight it cannot follow a new size.
            chain += " max-frame-delay=1";
        }
        chain += " ! videoscale method=bilinear2 add-borders=false ! videoconvert ! video/x-raw,format=RGBA";
        if let Some((width, height)) = self.size {
            chain += &format!(",width={width},height={height},pixel-aspect-ratio=1/1");
        }
        let run = Run::new(&chain, &self.wake).map_err(|_| PlayerProblem::MissingParts)?;
        // The pictures that are there early. Large ones take a lot of memory.
        run.out.set_property("max-buffers", 2_u32);
        for signal in ["new-sample", "eos"] {
            let wake = self.wake.clone();
            run.out.connect(signal, false, move |_| {
                wake.wake();
                (signal == "new-sample").then(|| gst::FlowReturn::Ok.to_value())
            });
        }
        let start = Start {
            stamp: place,
            place,
            speed: 1.0,
        };
        let caps = self.track().caps();
        run.go(caps, &start, self.clip.picture_packets(first));
        (self.run, self.first, self.next) = (Some(run), first, None);
        self.began = Instant::now();
        Ok(())
    }

    /// Whether going on is a good way to get there. The other way begins again at a key frame. It
    /// shows nothing in between, which makes it up to twice as fast for as many pictures.
    pub(super) fn lead_to(&self, at: Duration) -> bool {
        let at = at.min(self.last());
        if at < self.since {
            return false;
        }
        let shown = self.until.unwrap_or(self.since);
        let track = self.track();
        let count = track.count(at);
        at < shown + Self::NEAR || (count - track.count(shown)) * 2 < count - track.key_before(at)
    }

    /// Shows the picture that it began with, for a place that does not count any more. Somebody
    /// who drags along the bar would never see one if none was finished. Returns how long that
    /// may still take, or nothing once it is over.
    pub(super) fn finish(&mut self, frames: &FrameSink) -> Result<Option<Duration>, PlayerProblem> {
        let left = Self::PATIENCE.checked_sub(self.began.elapsed());
        let pending = self.until.is_none() && !self.reach(self.since, frames)?;
        Ok(left.filter(|_| pending))
    }

    /// Shows the picture at this place. False if it is not decoded yet. If it is damaged, the
    /// first one after it has to do.
    pub(super) fn reach(
        &mut self,
        at: Duration,
        frames: &FrameSink,
    ) -> Result<bool, PlayerProblem> {
        let at = at.min(self.last());
        for _ in 0..Self::AT_ONCE {
            if self.until.is_some_and(|until| at < until) {
                return Ok(true);
            }
            match self.next()? {
                Some(picture) => self.show(picture, at, frames),
                None => return Ok(self.run.as_ref().is_none_or(Run::is_over)),
            }
        }
        self.wake.wake();
        Ok(false)
    }

    /// Shows what is due by now, and returns when the next picture is, if it is decoded already.
    pub(super) fn go_on(
        &mut self,
        place: Duration,
        frames: &FrameSink,
    ) -> Result<Option<Duration>, PlayerProblem> {
        for _ in 0..Self::AT_ONCE {
            let Some(picture) = self.next()? else {
                self.catch_up(place)?;
                return Ok(None);
            };
            if picture.from > place {
                let due = picture.from;
                self.next = Some(picture);
                return Ok(Some(due));
            }
            self.show(picture, place, frames);
        }
        self.wake.wake();
        Ok(None)
    }

    /// Leaves pictures out if decoding is much too slow.
    fn catch_up(&mut self, place: Duration) -> Result<(), PlayerProblem> {
        let shown = self.until.unwrap_or(self.since);
        let Some(run) = self.run.as_ref().filter(|_| shown + Self::LATE < place) else {
            return Ok(());
        };
        let key = self.track().key_before(place);
        if key >= self.first + run.given() {
            self.go(key, place)?;
        }
        Ok(())
    }

    fn show(&mut self, picture: Picture, place: Duration, frames: &FrameSink) {
        if let Some(frame) = frame_from_sample(&picture.sample) {
            frames.put(frame);
        }
        if picture.from <= place {
            self.since = picture.from;
        }
        self.until = Some(picture.until);
    }

    /// The next picture, if it is decoded already. After a damaged packet it goes on with the
    /// next key frame. Without one the last picture stays, and the sound goes on.
    fn next(&mut self) -> Result<Option<Picture>, PlayerProblem> {
        if self.next.is_some() {
            return Ok(self.next.take());
        }
        let Some(run) = &self.run else {
            return Ok(None);
        };
        if let Some(sample) = run.take() {
            self.failures = 0;
            return Ok(picture(sample));
        }
        if run.is_broken() {
            self.failures += 1;
            let key = self.track().key_from(self.first + run.given());
            match key.filter(|_| self.failures <= Self::MOST_FAILURES) {
                Some(key) => self.go(key, self.track().index[key].at())?,
                None if self.until.is_some() || self.clip.has_sound() => self.run = None,
                None => return Err(PlayerProblem::Damaged),
            }
        }
        Ok(None)
    }
}

fn picture(sample: gst::Sample) -> Option<Picture> {
    let segment = sample.segment()?.downcast_ref::<gst::ClockTime>()?;
    let buffer = sample.buffer()?;
    let from = segment.to_stream_time(buffer.pts())?;
    // Not every decoder passes on how long a picture stays.
    let stays = buffer.duration().unwrap_or_default();
    let until = from + stays.max(gst::ClockTime::from_mseconds(1));
    Some(Picture {
        from: from.into(),
        until: until.into(),
        sample,
    })
}

impl PictureCodec {
    /// The element that decodes it, in software.
    pub(super) fn decoder(self) -> &'static str {
        match self {
            Self::Vp8 => "vp8dec",
            Self::Vp9 => "vp9dec",
            // The usual packages for Linux only have the other one.
            Self::Av1 if gst::ElementFactory::find("dav1ddec").is_some() => "dav1ddec",
            Self::Av1 => "av1dec",
        }
    }

    fn caps(self) -> gst::Caps {
        match self {
            Self::Vp8 => gst::Caps::new_empty_simple("video/x-vp8"),
            Self::Vp9 => gst::Caps::new_empty_simple("video/x-vp9"),
            Self::Av1 => gst::Caps::builder("video/x-av1")
                .field("stream-format", "obu-stream")
                .field("alignment", "tu")
                .build(),
        }
    }
}

impl PictureTrack {
    /// Its colors are part of the format. A decoder guesses those that nothing says.
    fn caps(&self) -> gst::Caps {
        let mut caps = self.codec.caps();
        let colors = match self.colors {
            Some(colors) => Some(colors.name()),
            // Firefox records a large screen like that, too.
            None if self.codec == PictureCodec::Vp8 => Some(TELEVISION.to_owned()),
            None => None,
        };
        if let Some(colors) = colors {
            caps.make_mut().set("colorimetry", colors);
        }
        caps
    }

    /// How many pictures there are up to this place, with the one there.
    fn count(&self, at: Duration) -> usize {
        self.index.partition_point(|entry| entry.at() <= at)
    }

    /// The packet to begin with for the picture at this place.
    fn key_before(&self, at: Duration) -> usize {
        let before = &self.index[..self.count(at)];
        before.iter().rposition(|entry| entry.key).unwrap_or(0)
    }

    /// The first packet from this one on that decoding can begin with.
    fn key_from(&self, packet: usize) -> Option<usize> {
        let rest = self.index.get(packet..)?;
        let ahead = rest.iter().position(|entry| entry.key)?;
        Some(packet + ahead)
    }
}

impl Clip {
    fn picture_packets(&self, first: usize) -> impl Iterator<Item = gst::Buffer> + Send + use<> {
        let clip = self.clone();
        let count = self.pictures().map_or(0, |track| track.index.len());
        (first..count).filter_map(move |packet| clip.picture_packet(packet))
    }

    fn picture_packet(&self, packet: usize) -> Option<gst::Buffer> {
        let track = self.pictures()?;
        let entry = track.index.get(packet)?;
        let after = track.index.get(packet + 1);
        let end = after.map_or(self.length(), Entry::at);
        let mut buffer = self.packet(entry);
        let content = buffer.make_mut();
        content.set_pts(clock(entry.at()));
        content.set_duration(clock(end.saturating_sub(entry.at())));
        if !entry.key {
            content.set_flags(gst::BufferFlags::DELTA_UNIT);
        }
        if let Some(seal) = track.codec.seal(&self.file()[entry.place()]) {
            content.append_memory(gst::Memory::from_slice(seal));
        }
        Some(buffer)
    }
}

#[cfg(test)]
mod tests {
    use super::{
        super::tests::{HEIGHT, WIDTH, clip, eventually, film_of, ms, number, video},
        *,
    };

    fn at(place: Duration, frames: &FrameSink) -> Pictures {
        crate::ensure_gstreamer().unwrap();
        let mut pictures = Pictures::new(&video(), None, place, &Wake::new().0).unwrap();
        eventually("it is shown", || pictures.reach(place, frames).unwrap());
        pictures
    }

    fn shown(frames: &FrameSink) -> Option<usize> {
        frames.take().as_ref().map(number)
    }

    #[test]
    fn decoding_begins_at_a_key_frame() {
        let clip = video();
        let track = clip.pictures().unwrap();
        // There is one in every second.
        for (place, key) in [(0, 0), (999, 0), (1_000, 30), (3_500, 90), (60_000, 90)] {
            assert_eq!(track.key_before(ms(place)), key, "{place}");
        }
        for (packet, key) in [
            (0, Some(0)),
            (1, Some(30)),
            (30, Some(30)),
            (91, None),
            (500, None),
        ] {
            assert_eq!(track.key_from(packet), key, "{packet}");
        }
    }

    #[test]
    fn it_goes_on_where_that_is_less_to_decode_and_begins_again_for_others() {
        let frames = FrameSink::default();
        let early = at(ms(1_010), &frames);
        assert_eq!(shown(&frames), Some(30));
        // This picture stays for 23 ms more. There is a key frame at every second.
        for (place, on) in [(1_000, false), (1_010, true), (1_280, true), (1_290, false)] {
            assert_eq!(early.lead_to(ms(place)), on, "{place}");
        }
        let mut pictures = at(ms(1_510), &frames);
        assert_eq!(shown(&frames), Some(45));
        for (place, on) in [(1_500, false), (1_510, true), (1_990, true), (2_000, false)] {
            assert_eq!(pictures.lead_to(ms(place)), on, "{place}");
        }
        eventually("it goes on", || pictures.reach(ms(1_700), &frames).unwrap());
        assert_eq!(shown(&frames), Some(51));
        assert!(!pictures.lead_to(ms(1_510)));
        let end = at(ms(60_000), &frames);
        assert_eq!(shown(&frames), Some(119));
        assert!(end.lead_to(ms(4_000)), "the last one stays");
    }

    /// Somebody can pause it, however many are due at once.
    #[test]
    fn it_shows_only_a_few_pictures_before_the_player_looks_again() {
        let frames = FrameSink::default();
        let mut pictures = at(ms(0), &frames);
        assert_eq!(shown(&frames), Some(0));
        let run = pictures.run.as_ref().unwrap();
        run.out.set_property("max-buffers", 0_u32);
        eventually("they are all decoded", || run.given() == 120);
        assert!(!pictures.reach(ms(4_000), &frames).unwrap());
        assert_eq!(shown(&frames), Some(Pictures::AT_ONCE));
    }

    #[test]
    fn a_decoder_that_is_much_too_late_leaves_pictures_out() {
        let frames = FrameSink::default();
        let mut pictures = at(ms(0), &frames);
        assert_eq!(shown(&frames), Some(0));
        let mut all = Vec::new();
        eventually("the picture there", || {
            pictures.go_on(ms(3_200), &frames).unwrap();
            all.extend(shown(&frames));
            all.last() == Some(&96)
        });
        // Not one of the 60 pictures in between.
        assert!(
            !all.iter().any(|number| (30..90).contains(number)),
            "{all:?}"
        );
    }

    #[test]
    fn vp8_is_what_it_was_made_for_unless_its_file_says_otherwise() {
        crate::ensure_gstreamer().unwrap();
        let colors = |name| {
            let clip = Clip::read(crate::clip::fixtures::file(name).to_vec()).unwrap();
            let caps = clip.pictures().unwrap().caps();
            let format = caps.structure(0).unwrap();
            format.get::<String>("colorimetry").ok()
        };
        assert_eq!(colors("firefox-vp8").as_deref(), Some("bt601"));
        assert_eq!(colors("chromium-vp8").as_deref(), Some("1:3:5:1"));
        assert_eq!(colors("svt-resized-av1").as_deref(), Some("2:4:5:1"));
    }

    /// Few enough lines that GStreamer would take it for BT.601.
    #[test]
    fn a_small_video_has_the_colors_that_its_file_says() {
        crate::ensure_gstreamer().unwrap();
        // A pure red in BT.709, brightness first.
        let red = |_| {
            let bright = std::iter::repeat_n(63, WIDTH * HEIGHT);
            let tint = std::iter::repeat_n(102, WIDTH * HEIGHT / 4);
            let more = std::iter::repeat_n(240, WIDTH * HEIGHT / 4);
            bright.chain(tint).chain(more).collect()
        };
        let clip = clip(film_of(30, red), None);
        for size in [None, Some((80, 30))] {
            let frames = FrameSink::default();
            let (wake, _woken) = Wake::new();
            let mut pictures = Pictures::new(&clip, size, ms(0), &wake).unwrap();
            eventually("it is shown", || pictures.reach(ms(0), &frames).unwrap());
            let frame = frames.take().unwrap();
            let middle = (frame.height / 2 * frame.width + frame.width / 2) as usize * 4;
            let [red, green, blue] = frame.data[middle..][..3] else {
                unreachable!()
            };
            assert!(red > 248 && green < 8 && blue < 8, "{red} {green} {blue}");
        }
    }

    #[test]
    fn pictures_are_scaled_if_somebody_wants_them_smaller() {
        crate::ensure_gstreamer().unwrap();
        let frames = FrameSink::default();
        let (wake, _woken) = Wake::new();
        let mut small = Pictures::new(&video(), Some((80, 30)), ms(0), &wake).unwrap();
        eventually("it is shown", || small.reach(ms(0), &frames).unwrap());
        let frame = frames.take().unwrap();
        assert_eq!((frame.width, frame.height), (80, 30));
    }

    #[test]
    fn a_picture_for_another_place_is_shown_only_if_it_comes_soon() {
        crate::ensure_gstreamer().unwrap();
        let frames = FrameSink::default();
        let begin = || Pictures::new(&video(), None, ms(1_000), &Wake::new().0).unwrap();
        let mut pictures = begin();
        eventually("it is over", || pictures.finish(&frames).unwrap().is_none());
        assert_eq!(shown(&frames), Some(30));
        let mut pictures = begin();
        pictures.began = Instant::now().checked_sub(Pictures::PATIENCE * 2).unwrap();
        assert_eq!(pictures.finish(&frames).unwrap(), None);
    }
}
