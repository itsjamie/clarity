//! Reads what an MP4 or MOV file says about itself: how long it is, its shape, and the
//! kind of its pictures. Clarity never plays one, so nothing else is read.
//!
//! Such a file is made of boxes (ISO/IEC 14496-12, and Apple's QuickTime File Format).
//! They are read as carefully as WebM: every loop only goes forward, only so many
//! boxes are read in all, and no function calls itself.
use super::PictureKind;
use std::{cell::Cell, iter, ops::Range, time::Duration};

/// Enough for an hour of video in pieces of 100 ms.
const MOST_BOXES: u32 = 1_000_000;
const MOST_TRACKS: usize = 100;
const LONGEST: Duration = Duration::from_secs(6 * 60 * 60);
const SIDES: std::ops::RangeInclusive<u32> = 1..=8_192;

/// What is not here is not in the file, or makes no sense there.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Movie {
    pub(crate) length: Option<Duration>,
    /// As it is shown, so after it was turned.
    pub(crate) size: Option<(u32, u32)>,
    pub(crate) picture: Option<PictureKind>,
}

/// None if no movie is found.
pub(crate) fn read(file: &[u8]) -> Option<Movie> {
    let left = Cell::new(MOST_BOXES);
    let whole = 0..file.len();
    let file = Boxes { file, left };
    let movie = file.child(&whole, b"moov")?;
    let tracks: Vec<_> = file.all(&movie, b"trak").take(MOST_TRACKS).collect();
    let picture = tracks.iter().find(|track| file.shows_pictures(track));
    let clock = file
        .child(&movie, b"mvhd")
        .and_then(|head| file.clock(&head));
    // The head of a movie that was written in pieces does not know how many follow.
    let length = clock.filter(|clock| clock.length > 0).and_then(Clock::time);
    Some(Movie {
        length: length.or_else(|| file.length_of_pieces(&movie, &tracks)),
        size: picture.and_then(|track| file.size(track)),
        picture: picture.map(|track| file.kind(track)),
    })
}

/// How long something is, in units of which so many make a second.
#[derive(Clone, Copy)]
struct Clock {
    scale: u32,
    length: u64,
}

impl Clock {
    fn time(self) -> Option<Duration> {
        let nanos = u128::from(self.length) * 1_000_000_000 / u128::from(self.scale);
        let time = Duration::from_nanos(u64::try_from(nanos).ok()?);
        (1..=LONGEST.as_nanos()).contains(&nanos).then_some(time)
    }
}

struct Boxes<'a> {
    file: &'a [u8],
    /// How many it still reads. After that, every box seems to end.
    left: Cell<u32>,
}

impl<'a> Boxes<'a> {
    /// The boxes here with their kinds, up to the first place where none can begin.
    fn children(&self, place: &Range<usize>) -> impl Iterator<Item = ([u8; 4], Range<usize>)> {
        let Range { mut start, end } = *place;
        iter::from_fn(move || {
            self.left.set(self.left.get().checked_sub(1)?);
            let mut head = self.fields(&(start..end));
            let (size, kind) = (head.u32()?, head.take()?);
            let (size, front) = match size {
                // It is the last one here.
                0 => (end - start, 8),
                1 => (usize::try_from(head.u64()?).ok()?, 16),
                size => (size as usize, 8),
            };
            let content = start + front..start.saturating_add(size).min(end);
            start = content.end;
            (size >= front).then_some((kind, content))
        })
    }

    fn all(&self, place: &Range<usize>, kind: &[u8; 4]) -> impl Iterator<Item = Range<usize>> {
        let children = self.children(place);
        children.filter_map(move |child| (child.0 == *kind).then_some(child.1))
    }

    fn child(&self, place: &Range<usize>, kind: &[u8; 4]) -> Option<Range<usize>> {
        self.all(place, kind).next()
    }

    fn inside(&self, place: &Range<usize>, path: &[&[u8; 4]]) -> Option<Range<usize>> {
        let place = place.clone();
        path.iter()
            .try_fold(place, |place, kind| self.child(&place, kind))
    }

    fn fields(&self, place: &Range<usize>) -> Fields<'a> {
        Fields(self.file.get(place.clone()).unwrap_or_default())
    }

    /// From the head of the movie, or from that of the packets in a track.
    fn clock(&self, head: &Range<usize>) -> Option<Clock> {
        let mut fields = self.fields(head);
        let long = fields.is_long()?;
        // When it was made and changed.
        fields.skip(if long { 16 } else { 8 })?;
        let scale = fields.u32()?;
        let length = fields.time(long)?;
        (scale > 0).then_some(Clock { scale, length })
    }

    fn shows_pictures(&self, track: &Range<usize>) -> bool {
        let handler = self.inside(track, &[b"mdia", b"hdlr"]);
        let kind = |handler: Range<usize>| self.file.get(handler)?.get(8..12);
        handler.and_then(kind) == Some(b"vide")
    }

    /// How large the pictures of a track are shown.
    fn size(&self, track: &Range<usize>) -> Option<(u32, u32)> {
        let mut head = self.fields(&self.child(track, b"tkhd")?);
        let long = head.is_long()?;
        // Times, a number, the length, and how it is put together with others.
        head.skip(if long { 32 } else { 20 } + 16)?;
        let matrix: [u32; 9] = [(); 9].map(|()| head.u32().unwrap_or(0));
        let (width, height) = (head.u32()? >> 16, head.u32()? >> 16);
        // It is turned by a quarter if what goes to the right in a picture goes up or
        // down on the screen.
        let [right, down] = [matrix[0], matrix[1]].map(|part| part.cast_signed().unsigned_abs());
        let size = if down > right {
            (height, width)
        } else {
            (width, height)
        };
        (SIDES.contains(&size.0) && SIDES.contains(&size.1)).then_some(size)
    }

    fn kind(&self, track: &Range<usize>) -> PictureKind {
        let list = self.inside(track, &[b"mdia", b"minf", b"stbl", b"stsd"]);
        // Its version and how many there are come first.
        let first = list.and_then(|list| self.children(&(list.start + 8..list.end)).next());
        match first.as_ref().map(|(kind, _)| kind) {
            Some(b"avc1" | b"avc2" | b"avc3" | b"avc4") => PictureKind::H264,
            Some(b"hvc1" | b"hev1" | b"dvh1" | b"dvhe") => PictureKind::H265,
            Some(b"vp09") => PictureKind::Vp9,
            Some(b"av01") => PictureKind::Av1,
            _ => PictureKind::Other,
        }
    }

    /// Where the last piece of the longest track ends.
    fn length_of_pieces(&self, movie: &Range<usize>, tracks: &[Range<usize>]) -> Option<Duration> {
        let tracks = tracks.iter().filter_map(|track| self.pieces(movie, track));
        let mut tracks: Vec<_> = tracks.collect();
        for fragment in self.all(&(movie.end..self.file.len()), b"moof") {
            for piece in self.all(&fragment, b"traf") {
                self.add(&mut tracks, &piece);
            }
        }
        tracks
            .into_iter()
            .filter_map(|track| track.clock.time())
            .max()
    }

    /// A track before its first piece.
    fn pieces(&self, movie: &Range<usize>, track: &Range<usize>) -> Option<Pieces> {
        let scale = self.clock(&self.inside(track, &[b"mdia", b"mdhd"])?)?.scale;
        let mut head = self.fields(&self.child(track, b"tkhd")?);
        let long = head.is_long()?;
        head.skip(if long { 16 } else { 8 })?;
        let id = head.u32()?;
        let defaults = self.child(movie, b"mvex")?;
        let step = self.all(&defaults, b"trex").find_map(|defaults| {
            let mut fields = self.fields(&defaults);
            fields.skip(4)?;
            let of_this = fields.u32()? == id;
            fields.skip(4)?;
            fields.u32().filter(|_| of_this)
        });
        Some(Pieces {
            id,
            step: step.unwrap_or(0),
            clock: Clock { scale, length: 0 },
        })
    }

    /// Adds a piece to the track that it belongs to.
    fn add(&self, tracks: &mut [Pieces], piece: &Range<usize>) -> Option<()> {
        let mut head = self.fields(&self.child(piece, b"tfhd")?);
        let (flags, id) = (head.u32()?, head.u32()?);
        let track = tracks.iter_mut().find(|track| track.id == id)?;
        let mut step = track.step;
        if flags & 8 != 0 {
            let before = if flags & 1 != 0 { 8 } else { 0 } + if flags & 2 != 0 { 4 } else { 0 };
            head.skip(before)?;
            step = head.u32()?;
        }
        if let Some(start) = self.child(piece, b"tfdt") {
            let mut start = self.fields(&start);
            let long = start.is_long()?;
            track.clock.length = start.time(long)?;
        }
        for run in self.all(piece, b"trun") {
            let mut run = self.fields(&run);
            let (flags, count) = (run.u32()?, run.u32()?);
            let mut length = u64::from(step) * u64::from(count);
            if flags & 0x100 != 0 {
                // Each packet has up to four numbers, and the first is its length.
                run.skip(4 * (flags & 0b101).count_ones() as usize)?;
                let packets = run
                    .0
                    .chunks_exact(4 * (flags & 0xF00).count_ones() as usize);
                let lengths = packets
                    .take(count as usize)
                    .filter_map(|packet| Fields(packet).u32());
                length = lengths.map(u64::from).sum();
            }
            track.clock.length = track.clock.length.saturating_add(length);
        }
        Some(())
    }
}

/// A track of a movie that was written in pieces, while they are added up.
struct Pieces {
    id: u32,
    /// How long a packet is if its piece does not say it.
    step: u32,
    clock: Clock,
}

/// Reads one number after the other.
struct Fields<'a>(&'a [u8]);

impl Fields<'_> {
    fn take<const N: usize>(&mut self) -> Option<[u8; N]> {
        let (first, rest) = self.0.split_first_chunk()?;
        self.0 = rest;
        Some(*first)
    }

    fn u32(&mut self) -> Option<u32> {
        self.take().map(u32::from_be_bytes)
    }

    fn u64(&mut self) -> Option<u64> {
        self.take().map(u64::from_be_bytes)
    }

    fn skip(&mut self, count: usize) -> Option<()> {
        self.0 = self.0.get(count..)?;
        Some(())
    }

    /// Whether the box with this front has times of eight bytes.
    fn is_long(&mut self) -> Option<bool> {
        self.u32().map(|front| front >> 24 == 1)
    }

    /// Zero if it was not known.
    fn time(&mut self, long: bool) -> Option<u64> {
        if long {
            self.u64()
                .map(|time| if time == u64::MAX { 0 } else { time })
        } else {
            self.u32()
                .map(|time| if time == u32::MAX { 0 } else { time.into() })
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::clip::fixtures;

    fn part(kind: &[u8; 4], content: impl AsRef<[u8]>) -> Vec<u8> {
        let content = content.as_ref();
        let size = content.len() as u32 + 8;
        [&size.to_be_bytes(), &kind[..], content].concat()
    }

    fn numbers(all: &[u32]) -> Vec<u8> {
        all.iter().flat_map(|number| number.to_be_bytes()).collect()
    }

    /// The head of a movie or of the packets in a track, in its two versions.
    fn clock(kind: &[u8; 4], scale: u32, length: u32) -> Vec<u8> {
        part(kind, numbers(&[0, 0, 0, scale, length]))
    }

    fn long_clock(kind: &[u8; 4], scale: u32, length: u64) -> Vec<u8> {
        let front = numbers(&[1 << 24, 0, 0, 0, 0, scale]);
        part(kind, [front, length.to_be_bytes().to_vec()].concat())
    }

    const UPRIGHT: [i32; 4] = [1, 0, 0, 1];

    /// A track that shows pictures of this size, turned like this.
    fn pictures(kind: &[u8; 4], size: [u32; 2], [a, b, c, d]: [i32; 4]) -> Vec<u8> {
        let [a, b, c, d] = [a, b, c, d].map(|part| (part << 16).cast_unsigned());
        let matrix = [a, b, 0, c, d, 0, 0, 0, 1 << 30];
        let front = [0, 0, 0, 1, 0, 0, 0, 0, 0, 0];
        let size = size.map(|side| side << 16);
        let head = numbers(&[&front[..], &matrix, &size].concat());
        let list = [numbers(&[0, 1]), part(kind, [0; 70])].concat();
        let table = part(b"minf", part(b"stbl", part(b"stsd", list)));
        let handler = part(b"hdlr", [&[0; 8], &b"vide"[..], &[0; 12]].concat());
        let media = [clock(b"mdhd", 600, 0), handler, table].concat();
        part(
            b"trak",
            [part(b"tkhd", head), part(b"mdia", media)].concat(),
        )
    }

    fn sound() -> Vec<u8> {
        let handler = part(b"hdlr", [&[0; 8], &b"soun"[..], &[0; 12]].concat());
        part(b"trak", part(b"mdia", handler))
    }

    fn movie(parts: &[Vec<u8>]) -> Vec<u8> {
        let front = part(b"ftyp", b"isom\0\0\x02\0isommp41");
        [front, part(b"mdat", [7; 90]), part(b"moov", parts.concat())].concat()
    }

    fn ms(time: u64) -> Duration {
        Duration::from_millis(time)
    }

    #[test]
    fn a_movie_says_how_long_it_is_and_how_it_looks() {
        let of = |name| read(fixtures::file(name)).unwrap();
        let expected = |length, size, picture| Movie {
            length: Some(ms(length)),
            size: Some(size),
            picture: Some(picture),
        };
        let upright = (160, 90);
        assert_eq!(
            of("chromium-av1.mp4"),
            expected(1_192, upright, PictureKind::Av1)
        );
        assert_eq!(
            of("gst-vp9.mp4"),
            expected(1_202, upright, PictureKind::Vp9)
        );
        assert_eq!(of("gst-turned"), expected(800, (90, 160), PictureKind::Vp9));
        assert_eq!(of("gst-pieces"), expected(1_600, upright, PictureKind::Vp9));
    }

    #[test]
    fn the_shape_is_that_after_the_turn() {
        let size = |size, turn| {
            let parts = [clock(b"mvhd", 1, 1), sound(), pictures(b"avc1", size, turn)];
            read(&movie(&parts)).unwrap().size
        };
        let phone = [1_920, 1_080];
        assert_eq!(size(phone, UPRIGHT), Some((1_920, 1_080)));
        assert_eq!(size(phone, [0, 1, -1, 0]), Some((1_080, 1_920)));
        assert_eq!(size(phone, [0, -1, 1, 0]), Some((1_080, 1_920)));
        assert_eq!(size(phone, [-1, 0, 0, -1]), Some((1_920, 1_080)));
        assert_eq!(size([0, 1_080], UPRIGHT), None);
        assert_eq!(size([8_193, 1_080], UPRIGHT), None);
    }

    #[test]
    fn the_kind_of_the_pictures_has_a_name() {
        let kind = |kind| {
            let parts = [clock(b"mvhd", 1, 1), pictures(kind, [64, 64], UPRIGHT)];
            read(&movie(&parts)).unwrap().picture
        };
        assert_eq!(kind(b"avc1"), Some(PictureKind::H264));
        assert_eq!(kind(b"hvc1"), Some(PictureKind::H265));
        assert_eq!(kind(b"hev1"), Some(PictureKind::H265));
        assert_eq!(kind(b"apch"), Some(PictureKind::Other));
        let only_sound = movie(&[clock(b"mvhd", 1, 1), sound()]);
        assert_eq!(read(&only_sound).unwrap().picture, None);
    }

    #[test]
    fn a_length_that_makes_no_sense_is_none() {
        let length = |head| read(&movie(&[head])).unwrap().length;
        let six_hours = 6 * 60 * 60;
        assert_eq!(length(clock(b"mvhd", 600, 900)), Some(ms(1_500)));
        assert_eq!(length(long_clock(b"mvhd", 600, 900)), Some(ms(1_500)));
        assert_eq!(length(clock(b"mvhd", 1, six_hours)), Some(LONGEST));
        assert_eq!(length(clock(b"mvhd", 1, six_hours + 1)), None);
        assert_eq!(length(clock(b"mvhd", 0, 900)), None);
        assert_eq!(length(clock(b"mvhd", 600, 0)), None);
        assert_eq!(
            length(clock(b"mvhd", 1_000_000, u32::MAX)),
            None,
            "not known"
        );
        assert_eq!(length(long_clock(b"mvhd", u32::MAX, u64::MAX)), None);
        assert_eq!(length(long_clock(b"mvhd", 1, u64::MAX - 1)), None);
        assert_eq!(length(part(b"mvhd", [0; 9])), None);
    }

    #[test]
    fn a_movie_in_pieces_is_as_long_as_all_of_them() {
        for (name, expected) in [("chromium-av1.mp4", 1_200), ("gst-pieces", 1_600)] {
            let mut file = fixtures::file(name).to_vec();
            // Its head does not know the length, like that of a live recording.
            let head = file.windows(4).position(|four| four == b"mvhd").unwrap() + 4;
            let length = if file[head] == 1 { 24..32 } else { 16..20 };
            file[head..][length].fill(0);
            let length = read(&file).unwrap().length.unwrap();
            assert!(length.abs_diff(ms(expected)) < ms(10), "{name}: {length:?}");
        }
    }

    #[test]
    fn boxes_can_have_long_sizes_or_none_and_come_in_any_order() {
        let parts = [pictures(b"avc1", [64, 36], UPRIGHT), clock(b"mvhd", 1, 2)].concat();
        let long = [
            &numbers(&[1])[..],
            b"moov",
            &(parts.len() as u64 + 16).to_be_bytes(),
            &parts,
        ]
        .concat();
        let last = [&numbers(&[0])[..], b"moov", &parts].concat();
        for movie in [long, last] {
            let file = [part(b"wide", []), part(b"free", [0; 5]), movie].concat();
            let movie = read(&file).unwrap();
            assert_eq!(
                (movie.length, movie.size),
                (Some(ms(2_000)), Some((64, 36)))
            );
        }
    }

    #[test]
    fn damaged_movies_never_do_harm() {
        let mut dice = fixtures::Dice(0x3107_1E55);
        let mut found = 0;
        for round in 0..4_000 {
            let mut file = fixtures::MOVIES[round % 4].1.to_vec();
            for _ in 0..=dice.roll(8) {
                dice.damage(&mut file);
            }
            let Some(movie) = read(&file) else { continue };
            found += 1;
            assert!(
                movie
                    .length
                    .is_none_or(|length| length <= LONGEST && !length.is_zero())
            );
            assert!(movie.size.is_none_or(|(width, height)| SIDES.contains(&width) && SIDES.contains(&height)));
        }
        assert!(found > 1_000, "{found}");
        for (_, file) in fixtures::MOVIES {
            for end in 0..file.len() {
                read(&file[..end]);
            }
        }
        // As many boxes as there can be, and none at all.
        let empty = part(b"free", []).repeat(6_000_000);
        assert_eq!(read(&empty), None);
        assert_eq!(read(&part(b"moov", &empty)).unwrap().length, None);
        assert_eq!(read(b""), None);
        assert_eq!(read(&[0; 1_000]), None);
    }
}
