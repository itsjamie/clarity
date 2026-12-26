//! Reads WebM and Matroska files.
//!
//! Nothing that a file says about itself is trusted. Its length and its index can be
//! missing or wrong, so both are made here from the packets. So are the places where
//! decoding can begin, and the size of the pictures there.
//!
//! Every loop only goes forward, and only so many elements are read in all. No
//! function calls itself, so nothing can be nested too deep.
use super::{
    MAX_FILE,
    ebml::{Element, Reader, Size, TYPE_AUDIO, TYPE_VIDEO, id, read_size},
    frames::{Frame, Frames, PictureCodec, fits},
    opus::{self, OpusHead},
    vorbis::{VorbisHead, laced_size},
};
use crate::colors::Colors;
use smallvec::{SmallVec, smallvec};
use std::{ops::Range, time::Duration};

/// Six hours of sound in packets of 20 ms have half as many.
const MOST_PACKETS: usize = 2_000_000;
/// Enough for the most packets, each one in a group with its length.
const MOST_ELEMENTS: u32 = 10_000_000;
const MOST_CLUSTERS: usize = 500_000;
const MOST_TRACKS: usize = 100;

const SECOND: i64 = 1_000_000_000;
/// Six hours in nanoseconds. The type has room for a block with 256 packets as long as that.
const LONGEST: i64 = 6 * 60 * 60 * SECOND;

/// Why a file is not played.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum Unplayable {
    #[error("the file is not WebM")]
    NotWebm,
    #[error("the file is damaged")]
    Broken,
    #[error("the file is encrypted or packed once more")]
    Locked,
    #[error("the file has no pictures and no sound of a kind that Clarity plays")]
    Unsupported,
    #[error("the file is too long, too large or has too many parts")]
    TooMuch,
    /// This element of GStreamer is not installed here.
    #[error("GStreamer has no {0} here")]
    Missing(&'static str),
}

/// What can be played of a file.
#[derive(Debug)]
pub(crate) struct Contents {
    pub(crate) picture: Option<PictureTrack>,
    pub(crate) sound: Option<SoundTrack>,
    /// From the first packet to the end of the last one.
    pub(crate) length: Duration,
}

/// Decoding can begin with its first packet.
#[derive(Debug)]
pub(crate) struct PictureTrack {
    pub(crate) codec: PictureCodec,
    /// How large the pictures are shown. Later ones can have another size, and even
    /// another shape.
    pub(crate) size: (u32, u32),
    /// Its pixels are not square, so that is not the shape of a decoded picture.
    pub(crate) stretched: bool,
    /// If the file says it.
    pub(crate) colors: Option<Colors>,
    pub(crate) index: Vec<Entry>,
}

#[derive(Debug)]
pub(crate) struct SoundTrack {
    pub(crate) codec: SoundCodec,
    /// What a packet decodes to is heard this much earlier than its time says.
    pub(crate) delay: Duration,
    pub(crate) index: Vec<Entry>,
}

#[derive(Debug)]
pub(crate) enum SoundCodec {
    Opus(OpusHead),
    Vorbis(VorbisHead),
}

/// A packet: when it is due, and where it is in the file.
///
/// The times of a track never go back. With the same time as the one before it, a
/// packet of sound comes right after that one, and the file does not say when.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Entry {
    /// In nanoseconds after the first packet of the file.
    at: i64,
    start: u32,
    size: u32,
    /// Decoding can begin with it. All sound is like that.
    pub(crate) key: bool,
}

impl Entry {
    pub(crate) fn at(&self) -> Duration {
        duration(self.at)
    }

    pub(crate) fn place(&self) -> Range<usize> {
        let start = self.start as usize;
        start..start + self.size as usize
    }
}

fn duration(nanos: i64) -> Duration {
    Duration::from_nanos(nanos.max(0).unsigned_abs())
}

pub(crate) fn read(file: &[u8]) -> Result<Contents, Unplayable> {
    if file.len() > MAX_FILE {
        return Err(Unplayable::TooMuch);
    }
    let file = Reader::new(file, MOST_ELEMENTS);
    let contents = contents(&file);
    // Then this is not all that there is.
    if file.is_used_up() {
        return Err(Unplayable::TooMuch);
    }
    contents
}

fn contents(file: &Reader) -> Result<Contents, Unplayable> {
    let parts = Parts::find(file)?;
    let mut tracks = tracks(file, &parts.tracks)?;
    let mut clock = Clock::read(file, &parts.info)?;
    let mut left = MOST_PACKETS;
    for cluster in &parts.clusters {
        // It does not have to be the first thing in there.
        let Some(start) = file.number(cluster, id::TIMESTAMP) else {
            continue;
        };
        for block in file
            .children(cluster)
            .filter_map(|part| Block::read(file, part))
        {
            let track = tracks.iter_mut().find(|track| track.number == block.track);
            let Some((track, packets)) = track.zip(block.packets(file.file)) else {
                continue;
            };
            left = left.checked_sub(packets.len()).ok_or(Unplayable::TooMuch)?;
            let mut at = clock.time(i128::from(start) + i128::from(block.at))?;
            let length = block.length.and_then(|length| clock.length(length));
            let each = length.map(|length| length / packets.len() as i64);
            for packet in packets {
                at += track.add(file.file, packet, at, each).unwrap_or(0);
            }
            track.end -= block.discard;
        }
    }
    finish(tracks)
}

/// Puts the start of the file where its first packet is.
fn finish(tracks: SmallVec<[Track; 2]>) -> Result<Contents, Unplayable> {
    let first = tracks.iter().filter_map(|track| track.index.first());
    let start = first
        .map(|entry| entry.at)
        .min()
        .ok_or(Unplayable::Broken)?;
    let mut picture = None;
    let mut sound = None;
    // A single picture has no length, but nobody can show a file without one.
    let mut end = 1_000_000;
    for mut track in tracks {
        for entry in &mut track.index {
            entry.at -= start;
        }
        let index = track.index;
        match track.codec {
            Codec::Picture {
                frames,
                shown,
                stored,
                colors,
            } => {
                let stored = stored.ok_or(Unplayable::Broken)?;
                let size = shown.unwrap_or(stored);
                picture = Some(PictureTrack {
                    codec: frames.codec,
                    size,
                    stretched: !same_shape(size, stored),
                    colors,
                    index,
                });
            }
            Codec::Sound { codec, delay } => {
                track.end -= delay;
                let delay = duration(delay);
                sound = Some(SoundTrack {
                    codec,
                    delay,
                    index,
                });
            }
        }
        end = end.max(track.end - start);
    }
    if end > LONGEST {
        return Err(Unplayable::TooMuch);
    }
    Ok(Contents {
        picture,
        sound: sound.filter(|sound| !sound.index.is_empty()),
        length: duration(end),
    })
}

/// Sides are whole numbers, so few sizes have exactly the same shape.
fn same_shape(one: (u32, u32), other: (u32, u32)) -> bool {
    let (wide, high) = (one.0 * other.1, one.1 * other.0);
    wide.abs_diff(high) <= wide / 50
}

/// The parts of a file, which can come in any order.
#[derive(Default)]
struct Parts {
    info: Range<usize>,
    tracks: Range<usize>,
    clusters: Vec<Range<usize>>,
}

/// These are never inside of another part.
fn is_main(id: u32) -> bool {
    use id::*;
    let of_a_segment = matches!(id, SEEK_HEAD | INFO | TRACKS | CLUSTER | CUES)
        || matches!(id, TAGS | CHAPTERS | ATTACHMENTS);
    of_a_segment || matches!(id, EBML | SEGMENT)
}

impl Parts {
    fn find(file: &Reader) -> Result<Self, Unplayable> {
        let end = file.file.len();
        let header = file.element(0..end).filter(|first| first.id == id::EBML);
        let header = header.ok_or(Unplayable::NotWebm)?.place;
        // They differ in what may be in them, and not in how they are read.
        if !matches!(file.text(&header, id::DOC_TYPE), b"webm" | b"matroska") {
            return Err(Unplayable::NotWebm);
        }
        let segment = file.child(&(header.end..end), id::SEGMENT);
        let mut rest = segment.ok_or(Unplayable::Broken)?;
        let mut parts = Self::default();
        while let Some(part) = next_part(file, rest.clone()) {
            rest.start = part.place.end;
            match part.id {
                id::INFO if parts.info.is_empty() => parts.info = part.place,
                id::TRACKS if parts.tracks.is_empty() => parts.tracks = part.place,
                id::CLUSTER => {
                    let cluster = without_the_next(file, part);
                    rest.start = cluster.end;
                    parts.clusters.push(cluster);
                }
                // Another file was put behind this one.
                id::EBML | id::SEGMENT => break,
                _ => {}
            }
            if parts.clusters.len() > MOST_CLUSTERS {
                return Err(Unplayable::TooMuch);
            }
        }
        // Without them nobody knows what the packets are.
        let whole = !parts.tracks.is_empty();
        whole.then_some(parts).ok_or(Unplayable::Broken)
    }
}

/// The part that begins here or, after damage, the next cluster.
fn next_part(file: &Reader, mut rest: Range<usize>) -> Option<Element> {
    loop {
        // Damage mostly looks like a part with a size that cannot be true. If a cluster
        // has one, the blocks in it are still there.
        let sane = |part: &Element| part.size != Size::CutOff || part.id == id::CLUSTER;
        if let Some(part) = file.element(rest.clone()).filter(sane) {
            return Some(part);
        }
        rest.start += 1;
        let mut places = file.file.get(rest.clone())?.windows(4);
        rest.start += places.position(|four| four == id::CLUSTER.to_be_bytes())?;
    }
}

/// Where a cluster is. If its size does not say it, the next main part does.
fn without_the_next(file: &Reader, cluster: Element) -> Range<usize> {
    let mut place = cluster.place;
    if cluster.size != Size::Whole {
        let fits = |part: &Element| part.size != Size::CutOff && !is_main(part.id);
        let last = file.children(&place).take_while(fits).last();
        place.end = last.map_or(place.start, |part| part.place.end);
    }
    place
}

/// Turns the times of a file into nanoseconds after its first block.
struct Clock {
    scale: u64,
    first: Option<i128>,
}

impl Clock {
    fn read(file: &Reader, info: &Range<usize>) -> Result<Self, Unplayable> {
        let scale = file.number(info, id::TIMESTAMP_SCALE);
        let scale = scale.unwrap_or(1_000_000);
        let sane = (1..=1_000_000_000).contains(&scale);
        let first = None;
        sane.then_some(Self { scale, first })
            .ok_or(Unplayable::Broken)
    }

    fn time(&mut self, units: i128) -> Result<i64, Unplayable> {
        let since = units - *self.first.get_or_insert(units);
        let nanos = i64::try_from(since * i128::from(self.scale)).ok();
        let nanos = nanos.filter(|nanos| (-LONGEST..=LONGEST).contains(nanos));
        nanos.ok_or(Unplayable::TooMuch)
    }

    fn length(&self, units: u64) -> Option<i64> {
        sane_length(units.checked_mul(self.scale)?)
    }
}

/// Whoever says more than this is wrong.
fn sane_length(nanos: u64) -> Option<i64> {
    i64::try_from(nanos).ok().filter(|nanos| *nanos <= LONGEST)
}

/// One packet of a track, or several.
struct Block {
    track: u64,
    /// After the time of the cluster, in the units of the file.
    at: i16,
    lacing: u8,
    place: Range<usize>,
    /// Of all packets together, in the units of the file.
    length: Option<u64>,
    /// How much of its end nobody hears, in nanoseconds.
    discard: i64,
}

impl Block {
    /// None for all other parts of a cluster, and for a block that was cut off.
    fn read(file: &Reader, part: Element) -> Option<Self> {
        if part.id != id::BLOCK_GROUP {
            return Self::alone(file, part, id::SIMPLE_BLOCK);
        }
        let mut block = None;
        let mut length = None;
        let mut discard = None;
        for part in file.children(&part.place) {
            match part.id {
                id::BLOCK_DURATION => length = file.value(part.place),
                id::DISCARD_PADDING => discard = file.value(part.place),
                _ => block = block.or(Self::alone(file, part, id::BLOCK)),
            }
        }
        let discard = discard
            .and_then(sane_length)
            .filter(|nanos| *nanos <= SECOND);
        Some(Self {
            length,
            discard: discard.unwrap_or(0),
            ..block?
        })
    }

    fn alone(file: &Reader, part: Element, wanted: u32) -> Option<Self> {
        if part.id != wanted || part.size != Size::Whole {
            return None;
        }
        let bytes = &file.file[part.place.clone()];
        let (track, width) = read_size(bytes)?;
        let &[high, low, flags] = bytes[width..].first_chunk()?;
        Some(Self {
            track,
            at: i16::from_be_bytes([high, low]),
            lacing: flags >> 1 & 3,
            place: part.place.start + width + 3..part.place.end,
            length: None,
            discard: 0,
        })
    }

    /// Where its packets are. None if the sizes in it cannot be true.
    fn packets(&self, file: &[u8]) -> Option<SmallVec<[Range<usize>; 1]>> {
        const NONE: u8 = 0;
        const XIPH: u8 = 1;
        const EQUAL: u8 = 2;
        if self.lacing == NONE {
            return Some(smallvec![self.place.clone()]);
        }
        let mut rest = &file[self.place.clone()];
        // The last one takes what is left.
        let others = *rest.split_off_first()?;
        let mut size = 0;
        let mut sizes: SmallVec<[usize; 8]> = SmallVec::new();
        for index in 0..others {
            size = match self.lacing {
                XIPH => laced_size(&mut rest)?,
                EQUAL => rest.len() / (usize::from(others) + 1),
                _ => {
                    let (value, width) = read_size(rest)?;
                    rest = &rest[width..];
                    // From the second one on it is how much larger than the one before.
                    let zero = if index == 0 {
                        0
                    } else {
                        (1 << (7 * width - 1)) - 1
                    };
                    size.checked_add_signed(value as isize - zero)?
                }
            };
            if size > rest.len() {
                return None;
            }
            sizes.push(size);
        }
        let mut start = self.place.end - rest.len();
        let mut packets: SmallVec<_> = sizes
            .into_iter()
            .map(|size| {
                start += size;
                start - size..start
            })
            .collect();
        packets.push(start..self.place.end);
        (start <= self.place.end).then_some(packets)
    }
}

/// A track while its packets are collected.
struct Track {
    number: u64,
    codec: Codec,
    /// How long each packet plays, if that is the same for all of them.
    step: Option<i64>,
    index: Vec<Entry>,
    /// Where the last packet ends, in nanoseconds.
    end: i64,
}

enum Codec {
    Picture {
        frames: Frames,
        /// If the file says how large they are shown.
        shown: Option<(u32, u32)>,
        /// How large the first one is.
        stored: Option<(u32, u32)>,
        colors: Option<Colors>,
    },
    Sound {
        codec: SoundCodec,
        /// In nanoseconds.
        delay: i64,
    },
}

/// The first picture and the first sound that can be played.
fn tracks(file: &Reader, tracks: &Range<usize>) -> Result<SmallVec<[Track; 2]>, Unplayable> {
    let entries = file
        .children(tracks)
        .filter(|part| part.id == id::TRACK_ENTRY);
    let entries: Vec<_> = entries
        .map(|entry| entry.place)
        .take(MOST_TRACKS + 1)
        .collect();
    if entries.len() > MOST_TRACKS {
        return Err(Unplayable::TooMuch);
    }
    let first = |kind: u32| {
        let wanted = |entry: &&Range<usize>| {
            file.number(entry, id::TRACK_TYPE) == Some(kind.into())
                && file.number(entry, id::FLAG_ENABLED) != Some(0)
        };
        let tracks = entries.iter().filter(wanted);
        let tracks = tracks.map(|entry| Track::read(file, entry));
        tracks.reduce(|first, next| first.or_else(|why| next.or(Err(why))))
    };
    // A video whose pictures cannot be shown is not played as sound alone. One whose
    // sound cannot be heard is played in silence.
    let picture = first(TYPE_VIDEO).transpose()?;
    let sound = match first(TYPE_AUDIO) {
        Some(Err(why)) if picture.is_none() => return Err(why),
        sound => sound.and_then(Result::ok),
    };
    if picture.is_none() && sound.is_none() {
        return Err(Unplayable::Unsupported);
    }
    Ok(picture.into_iter().chain(sound).collect())
}

impl Track {
    fn read(file: &Reader, entry: &Range<usize>) -> Result<Self, Unplayable> {
        let codec = Codec::read(file, entry)?;
        if file.child(entry, id::CONTENT_ENCODINGS).is_some() {
            return Err(Unplayable::Locked);
        }
        let number = file.number(entry, id::TRACK_NUMBER);
        let step = file.number(entry, id::DEFAULT_DURATION);
        Ok(Self {
            number: number.ok_or(Unplayable::Broken)?,
            codec,
            step: step.and_then(sane_length),
            index: Vec::new(),
            end: 0,
        })
    }

    /// Takes the next packet and returns how long it plays, if anything says so.
    fn add(
        &mut self,
        file: &[u8],
        place: Range<usize>,
        at: i64,
        length: Option<i64>,
    ) -> Option<i64> {
        let (key, own_length) = self.codec.look(&file[place.clone()])?;
        let length = own_length.or(length).or(self.step);
        let before = self.index.last().map_or(at, |last| last.at);
        let at = at.max(before);
        self.index.push(Entry {
            at,
            start: place.start as u32,
            size: place.len() as u32,
            key,
        });
        // It probably stays as long as the one before did.
        self.end = at + length.unwrap_or((at - before).min(SECOND));
        length
    }
}

impl Codec {
    fn read(file: &Reader, entry: &Range<usize>) -> Result<Self, Unplayable> {
        let private = file.bytes(entry, id::CODEC_PRIVATE);
        let codec = match file.text(entry, id::CODEC_ID) {
            b"V_VP8" => return Self::picture(file, entry, PictureCodec::Vp8),
            b"V_VP9" => return Self::picture(file, entry, PictureCodec::Vp9),
            b"V_AV1" => return Self::picture(file, entry, PictureCodec::Av1),
            b"A_OPUS" => OpusHead::read(private).map(SoundCodec::Opus),
            b"A_VORBIS" => VorbisHead::read(private).map(SoundCodec::Vorbis),
            _ => return Err(Unplayable::Unsupported),
        };
        let delay = file.number(entry, id::CODEC_DELAY).and_then(sane_length);
        Ok(Self::Sound {
            codec: codec.ok_or(Unplayable::Broken)?,
            delay: delay.filter(|delay| *delay <= SECOND).unwrap_or(0),
        })
    }

    fn picture(
        file: &Reader,
        entry: &Range<usize>,
        codec: PictureCodec,
    ) -> Result<Self, Unplayable> {
        let video = file.child(entry, id::VIDEO).unwrap_or_default();
        let side = |id| {
            let side = file.number(&video, id)?;
            Some(u32::try_from(side).unwrap_or(u32::MAX))
        };
        let stored = side(id::PIXEL_WIDTH).zip(side(id::PIXEL_HEIGHT));
        if stored.is_some_and(|(width, height)| !fits(width, height)) {
            return Err(Unplayable::TooMuch);
        }
        // Other units only give a shape. No WebM file has them.
        let in_pixels = side(id::DISPLAY_UNIT).unwrap_or(0) == 0;
        let shown = side(id::DISPLAY_WIDTH).zip(side(id::DISPLAY_HEIGHT));
        let colors = file.child(&video, id::COLOUR).and_then(|colors| {
            let matrix = file.number(&colors, id::MATRIX_COEFFICIENTS)?;
            Colors::read(matrix, file.number(&colors, id::RANGE))
        });
        Ok(Self::Picture {
            frames: Frames::new(codec),
            shown: shown.filter(|&(width, height)| in_pixels && fits(width, height)),
            stored: None,
            colors,
        })
    }

    /// Whether decoding can begin with this packet, and how long it plays if it says
    /// so. None if no decoder should see it.
    fn look(&mut self, packet: &[u8]) -> Option<(bool, Option<i64>)> {
        match self {
            Self::Picture { frames, stored, .. } => match frames.look(packet)? {
                Frame::Key(width, height) => {
                    stored.get_or_insert((width, height));
                    Some((true, None))
                }
                Frame::Change => Some((false, None)),
            },
            Self::Sound { codec, .. } => match codec {
                SoundCodec::Opus(_) => Some((true, Some(opus::length(packet)?))),
                // The other ones are headers.
                SoundCodec::Vorbis(_) => (packet.first()? & 1 == 0).then_some((true, None)),
            },
        }
    }
}

#[cfg(test)]
mod tests;
