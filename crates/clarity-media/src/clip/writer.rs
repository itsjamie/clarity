//! Makes a WebM file of encoded sound and pictures.
//!
//! The file follows WebM's own advice for programs that write it, so every
//! browser plays it and can seek in it at once:
//!
//! - It says how long it is, and an index before the first packet says where to
//!   begin for every key frame. Without pictures it does so for every second.
//! - A cluster begins with a key frame, or with the sound that goes on while that
//!   frame appears. None is longer than about a second.
//! - Packets are in the order of their times, whatever order they came in, and
//!   sound goes before a picture of the same time.
//! - Sound is Opus with its header, and with the delay and the 80 ms that a
//!   decoder needs to settle after seeking. Pictures are VP9.
use super::{MAX_FILE, ebml::*, opus::OpusHead};
use std::time::Duration;

const PICTURE: u8 = 1;
const SOUND: u8 = 2;

/// Milliseconds. In a longer cluster a player has to read too much to seek.
const CLUSTER: u32 = 1_000;
/// Opus is only right this long after it began to decode.
const PRE_ROLL: Duration = Duration::from_millis(80);

/// The most that each part can take in the file: the number, size, track, time and
/// flags of a packet, the front of a cluster together with its place in the index,
/// and all that comes before the index.
const PER_PACKET: usize = 1 + 4 + 4;
const PER_CLUSTER: usize = 14 + 19;
const FRONT: usize = 400;

/// What an encoder makes at once.
pub(crate) struct Packet {
    /// When it is heard or seen, by any clock that all packets of the file share.
    /// The earliest one begins the file. The times that GStreamer's encoders put on
    /// their buffers are right as they are.
    pub(crate) at: Duration,
    pub(crate) length: Duration,
    pub(crate) data: Vec<u8>,
}

/// The file has no room for this packet, nor for any other from now on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Full;

/// Collects packets, and makes the file at the end.
///
/// Sound and pictures may come from their own threads and at their own pace, so one
/// can be far ahead of the other. Only the packets of each kind have to come in
/// order. A kind without any packet is not in the file.
pub(crate) struct ClipWriter {
    limit: usize,
    /// What the packets take in the file.
    used: usize,
    /// The start of the earliest packet and the end of the latest one.
    span: Option<(Duration, Duration)>,
    sound: Option<Track<OpusHead>>,
    picture: Option<Track<(u16, u16)>>,
}

struct Track<T> {
    /// What a decoder has to know before the first packet.
    about: T,
    packets: Vec<(Kind, Packet)>,
}

impl<T> Track<T> {
    fn new(about: T) -> Self {
        let packets = Vec::new();
        Self { about, packets }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Sound,
    /// A picture that decoding can begin with.
    Key,
    Change,
}

impl ClipWriter {
    /// The file will not be larger than this many bytes, nor than any player here
    /// would take.
    pub(crate) fn new(limit: usize) -> Self {
        Self {
            limit: limit.min(MAX_FILE),
            used: 0,
            span: None,
            sound: None,
            picture: None,
        }
    }

    /// Adds a packet of Opus. The header of the first one counts for all.
    pub(crate) fn sound(&mut self, head: &OpusHead, packet: Packet) -> Result<(), Full> {
        self.make_room(&packet, 0)?;
        let track = self.sound.get_or_insert_with(|| Track::new(head.clone()));
        track.packets.push((Kind::Sound, packet));
        Ok(())
    }

    /// Adds a packet of VP9 for pictures of this width and height. The size of the
    /// first one counts for all, and that one has to be a `key` frame, which is one
    /// that decoding can begin with.
    pub(crate) fn picture(
        &mut self,
        size: (u16, u16),
        key: bool,
        packet: Packet,
    ) -> Result<(), Full> {
        let (kind, cluster) = match key {
            true => (Kind::Key, PER_CLUSTER),
            false => (Kind::Change, 0),
        };
        self.make_room(&packet, cluster)?;
        let track = self.picture.get_or_insert_with(|| Track::new(size));
        track.packets.push((kind, packet));
        Ok(())
    }

    /// How long the file is if it ends now.
    pub(crate) fn length(&self) -> Duration {
        self.span.map_or(Duration::ZERO, |(start, end)| end - start)
    }

    /// How large the file is at most if it ends now.
    pub(crate) fn size(&self) -> usize {
        most(self.used, self.length())
    }

    fn make_room(&mut self, packet: &Packet, cluster: usize) -> Result<(), Full> {
        let end = packet.at.saturating_add(packet.length);
        let (start, latest) = self.span.unwrap_or((packet.at, end));
        let span = (start.min(packet.at), latest.max(end));
        let used = self.used + packet.data.len() + PER_PACKET + cluster;
        if most(used, span.1 - span.0) > self.limit {
            // A smaller packet might still fit, but would go on alone.
            self.limit = 0;
            return Err(Full);
        }
        (self.used, self.span) = (used, Some(span));
        Ok(())
    }

    /// The whole file. None without a single packet.
    pub(crate) fn finish(self) -> Option<Vec<u8>> {
        let (start, _) = self.span?;
        let mut file = Vec::with_capacity(self.size());
        let info = info(self.length());
        let (mut tracks, mut blocks) = (Vec::new(), Vec::new());
        if let Some(Track { about, packets }) = self.picture {
            tracks.push(picture_track(about));
            blocks.extend(in_file(packets, start, Duration::ZERO));
        }
        if let Some(Track { about, packets }) = self.sound {
            tracks.push(sound_track(&about));
            blocks.extend(in_file(packets, start, about.skip()));
        }
        let tracks = parent(id::TRACKS, tracks);
        blocks.sort_by_key(|block| (block.at, block.kind != Kind::Sound));
        let clusters = clusters(blocks);

        // Numbers for places have a fixed length. So nothing moves once the places
        // are known.
        let to_info = seek_head([0; 3]).len();
        let to_tracks = to_info + info.len();
        let to_cues = to_tracks + tracks.len();
        let to_clusters = to_cues + cues(&clusters, 0).len();
        let front = [
            seek_head([to_info, to_tracks, to_cues]),
            info,
            tracks,
            cues(&clusters, to_clusters),
        ];
        let all = clusters
            .iter()
            .map(|cluster| 8 + size(cluster))
            .sum::<usize>();

        file.extend(parent(
            id::EBML,
            [
                element(id::DOC_TYPE, "webm"),
                // Programs from before Opus can still read the rest.
                element(id::DOC_TYPE_VERSION, [4]),
                element(id::DOC_TYPE_READ_VERSION, [2]),
            ],
        ));
        put_id(&mut file, id::SEGMENT);
        put_wide_size(&mut file, to_clusters + all, 8);
        file.extend(front.concat());
        for cluster in clusters {
            put_cluster(&mut file, cluster);
        }
        Some(file)
    }
}

/// How large a file with this content can become.
fn most(used: usize, length: Duration) -> usize {
    // Without a key frame a cluster ends a second after it began.
    let clusters = usize::try_from(length.as_secs()).unwrap_or(usize::MAX);
    let clusters = clusters.saturating_add(2).saturating_mul(PER_CLUSTER);
    clusters.saturating_add(used + FRONT)
}

fn info(length: Duration) -> Vec<u8> {
    let milliseconds = length.as_secs_f64() * 1_000.0;
    let parts = [
        number(id::TIMESTAMP_SCALE, 1_000_000),
        element(id::DURATION, milliseconds.to_be_bytes()),
        element(id::MUXING_APP, "Clarity"),
        element(id::WRITING_APP, "Clarity"),
    ];
    parent(id::INFO, parts)
}

fn picture_track((width, height): (u16, u16)) -> Vec<u8> {
    /// Which stands for BT.709 in each of these, and for a black of 16 in the range.
    const OURS: u32 = 1;
    let colors = [
        number(id::MATRIX_COEFFICIENTS, OURS),
        number(id::RANGE, OURS),
        number(id::TRANSFER_CHARACTERISTICS, OURS),
        number(id::PRIMARIES, OURS),
    ];
    let video = [
        number(id::PIXEL_WIDTH, width.into()),
        number(id::PIXEL_HEIGHT, height.into()),
        parent(id::COLOUR, colors),
    ];
    track(PICTURE, TYPE_VIDEO, "V_VP9", vec![parent(id::VIDEO, video)])
}

fn sound_track(head: &OpusHead) -> Vec<u8> {
    let nanos = |time: Duration| time.as_nanos() as u32;
    let audio = [
        element(id::SAMPLING_FREQUENCY, 48_000_f64.to_be_bytes()),
        number(id::CHANNELS, head.channels().into()),
    ];
    let more = vec![
        element(id::CODEC_PRIVATE, head.bytes()),
        number(id::CODEC_DELAY, nanos(head.skip())),
        number(id::SEEK_PRE_ROLL, nanos(PRE_ROLL)),
        parent(id::AUDIO, audio),
    ];
    track(SOUND, TYPE_AUDIO, "A_OPUS", more)
}

fn track(track: u8, kind: u32, codec: &str, more: Vec<Vec<u8>>) -> Vec<u8> {
    let common = [
        number(id::TRACK_NUMBER, track.into()),
        number(id::TRACK_UID, track.into()),
        number(id::TRACK_TYPE, kind),
        number(id::FLAG_LACING, 0),
        element(id::LANGUAGE, "und"),
        element(id::CODEC_ID, codec),
    ];
    parent(id::TRACK_ENTRY, common.into_iter().chain(more))
}

/// Where the other parts of the front begin.
fn seek_head([info, tracks, cues]: [usize; 3]) -> Vec<u8> {
    let places = [(id::INFO, info), (id::TRACKS, tracks), (id::CUES, cues)];
    let seeks = places.map(|(part, place)| {
        let place = number(id::SEEK_POSITION, place as u32);
        parent(id::SEEK, [number(id::SEEK_ID, part), place])
    });
    parent(id::SEEK_HEAD, seeks)
}

/// A packet as it goes into the file. Its times are in milliseconds.
struct Block {
    at: u32,
    until: u32,
    kind: Kind,
    data: Vec<u8>,
}

impl Block {
    fn track(&self) -> u8 {
        if self.kind == Kind::Sound {
            SOUND
        } else {
            PICTURE
        }
    }
}

/// The packets of one kind in the time of the file.
fn in_file(
    packets: Vec<(Kind, Packet)>,
    start: Duration,
    delay: Duration,
) -> impl Iterator<Item = Block> {
    let mut latest = 0;
    // An encoder says when sound is heard, and a file when it is decoded. That is the
    // same for the first packet, and later by what nobody hears of it for all others.
    let delays = std::iter::once(Duration::ZERO).chain(std::iter::repeat(delay));
    packets
        .into_iter()
        .zip(delays)
        .map(move |((kind, packet), delay)| {
            let at = packet.at - start + delay;
            // Its place among the others matters more than a time that went back.
            latest = latest.max(milliseconds(at));
            Block {
                at: latest,
                until: milliseconds(at + packet.length),
                kind,
                data: packet.data,
            }
        })
}

/// To the nearest one. The room that a file has ends long before the numbers do.
fn milliseconds(time: Duration) -> u32 {
    (time + Duration::from_micros(500)).as_millis() as u32
}

fn clusters(blocks: Vec<Block>) -> Vec<Vec<Block>> {
    let mut clusters: Vec<Vec<Block>> = Vec::new();
    let mut blocks = blocks.into_iter().peekable();
    let mut begun = false;
    while let Some(block) = blocks.next() {
        // The sound that goes on while a key frame appears begins its cluster, or
        // seeking there would begin with a gap.
        let before_key = block.kind == Kind::Sound
            && blocks
                .peek()
                .is_some_and(|next| next.kind == Kind::Key && next.at < block.until);
        let begins = before_key || block.kind == Kind::Key && !begun;
        begun = before_key;
        match clusters.last_mut() {
            Some(cluster) if !begins && block.at - cluster[0].at < CLUSTER => cluster.push(block),
            _ => clusters.push(vec![block]),
        }
    }
    clusters
}

/// What comes after the number and the size of a cluster.
fn size(cluster: &[Block]) -> usize {
    let blocks = cluster.iter().map(|block| {
        let size = 4 + block.data.len();
        1 + size_width(size) as usize + size
    });
    number(id::TIMESTAMP, 0).len() + blocks.sum::<usize>()
}

/// The index, for clusters that begin at this place.
fn cues(clusters: &[Vec<Block>], mut place: usize) -> Vec<u8> {
    let pictures = clusters
        .iter()
        .flatten()
        .any(|block| block.kind != Kind::Sound);
    let mut points = Vec::new();
    for cluster in clusters {
        let key = cluster.iter().find(|block| block.kind == Kind::Key);
        if let Some(block) = key.or(cluster.first().filter(|_| !pictures)) {
            let position = [
                element(id::CUE_TRACK, [block.track()]),
                number(id::CUE_CLUSTER_POSITION, place as u32),
            ];
            let position = parent(id::CUE_TRACK_POSITIONS, position);
            points.push(parent(
                id::CUE_POINT,
                [number(id::CUE_TIME, block.at), position],
            ));
        }
        place += 8 + size(cluster);
    }
    parent(id::CUES, points)
}

fn put_cluster(file: &mut Vec<u8>, cluster: Vec<Block>) {
    let start = cluster[0].at;
    put_id(file, id::CLUSTER);
    put_wide_size(file, size(&cluster), 4);
    file.extend(number(id::TIMESTAMP, start));
    for block in cluster {
        let track = 0x80 | block.track();
        // Less than the length of a cluster.
        let [high, low] = ((block.at - start) as i16).to_be_bytes();
        let begins = if block.kind == Kind::Change { 0 } else { 0x80 };
        put_id(file, id::SIMPLE_BLOCK);
        put_size(file, 4 + block.data.len());
        file.extend([track, high, low, begins]);
        file.extend(block.data);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::clip::opus::tests::head;
    use gstreamer::{self as gst, prelude::*};
    use std::sync::{Arc, Mutex};

    fn ms(time: u64) -> Duration {
        Duration::from_millis(time)
    }

    fn packet(at: Duration, length: Duration, data: &[u8]) -> Packet {
        Packet {
            at,
            length,
            data: data.to_vec(),
        }
    }

    /// Sound as `opusenc` makes it from this moment on: the first packet is
    /// shorter by what nobody hears.
    fn speak(writer: &mut ClipWriter, from: Duration, packets: u32) {
        let skip = head(1).skip();
        for n in 0..packets {
            let end = from + ms(20) * (n + 1) - skip;
            let at = if n == 0 { from } else { end - ms(20) };
            let data = [n as u8; 80];
            assert_eq!(writer.sound(&head(1), packet(at, end - at, &data)), Ok(()));
        }
    }

    /// Thirty pictures in a second and a key frame every so many.
    fn film(writer: &mut ClipWriter, from: Duration, pictures: u32, group: u32) {
        let every = Duration::from_secs(1) / 30;
        for n in 0..pictures {
            let packet = packet(from + every * n, every, &[n as u8; 1_000]);
            let added = writer.picture((640, 360), n % group == 0, packet);
            assert_eq!(added, Ok(()));
        }
    }

    /// The elements in this part of a file: their numbers and what is in them.
    fn elements(mut part: &[u8]) -> Vec<(u32, &[u8])> {
        let mut all = Vec::new();
        while let Some(first) = part.first() {
            let width = first.leading_zeros() as usize + 1;
            let id = part[..width]
                .iter()
                .fold(0, |id, byte| id << 8 | u32::from(*byte));
            part = &part[width..];
            let width = part[0].leading_zeros() as usize + 1;
            let marked = part[..width]
                .iter()
                .fold(0, |size, byte| size << 8 | u64::from(*byte));
            let size = (marked & !(1 << (7 * width))) as usize;
            all.push((id, &part[width..][..size]));
            part = &part[width + size..];
        }
        all
    }

    fn only(part: &[u8], id: u32) -> &[u8] {
        let mut found = elements(part).into_iter().filter(|element| element.0 == id);
        let (_, content) = found.next().unwrap_or_else(|| panic!("no {id:X}"));
        assert!(found.next().is_none(), "more than one {id:X}");
        content
    }

    fn value(part: &[u8], id: u32) -> usize {
        only(part, id)
            .iter()
            .fold(0, |all, byte| all << 8 | usize::from(*byte))
    }

    /// Track, time and whether decoding can begin there, cluster by cluster.
    fn blocks(file: &[u8]) -> Vec<Vec<(u8, usize, bool)>> {
        let segment = elements(only(file, id::SEGMENT));
        let clusters = segment.into_iter().filter(|part| part.0 == id::CLUSTER);
        clusters
            .map(|(_, cluster)| {
                let start = value(cluster, id::TIMESTAMP);
                let blocks = elements(cluster).into_iter().skip(1);
                blocks
                    .map(|(id, block)| {
                        assert_eq!(id, id::SIMPLE_BLOCK);
                        let after = i16::from_be_bytes([block[1], block[2]]);
                        let at = start.checked_add_signed(after.into()).unwrap();
                        (block[0] & 0x7F, at, block[3] == 0x80)
                    })
                    .collect()
            })
            .collect()
    }

    /// What the index says, and the times of the blocks it leads to.
    fn index(file: &[u8]) -> Vec<(usize, u8, usize)> {
        let segment = only(file, id::SEGMENT);
        let points = elements(only(segment, id::CUES)).into_iter();
        points
            .map(|(_, point)| {
                let place = only(point, id::CUE_TRACK_POSITIONS);
                let cluster = &segment[value(place, id::CUE_CLUSTER_POSITION)..];
                assert_eq!(cluster[..4], id::CLUSTER.to_be_bytes());
                let size = u32::from_be_bytes(cluster[4..8].try_into().unwrap()) as usize;
                let cluster = &cluster[8..][..size & 0x0FFF_FFFF];
                let time = value(point, id::CUE_TIME);
                let track = value(place, id::CUE_TRACK) as u8;
                (time, track, value(cluster, id::TIMESTAMP))
            })
            .collect()
    }

    #[test]
    fn the_front_of_a_file_says_what_is_in_it_and_where() {
        let mut writer = ClipWriter::new(MAX_FILE);
        film(&mut writer, ms(300), 90, 60);
        speak(&mut writer, ms(400), 100);
        // The last picture ends later than the last sound.
        let length = writer.length().as_secs_f64();
        assert!((length - 3.0).abs() < 0.001, "{length}");
        let file = writer.finish().unwrap();
        assert_eq!(only(only(&file, id::EBML), id::DOC_TYPE), b"webm");
        let segment = only(&file, id::SEGMENT);
        for (_, part) in elements(only(segment, id::SEEK_HEAD)) {
            let place = &segment[value(part, id::SEEK_POSITION)..];
            assert_eq!(place[..4], *only(part, id::SEEK_ID));
        }
        let info = only(segment, id::INFO);
        assert_eq!(value(info, id::TIMESTAMP_SCALE), 1_000_000);
        let length = only(info, id::DURATION).try_into().unwrap();
        assert!((f64::from_be_bytes(length) - 3_000.0).abs() < 0.001);
        let tracks = elements(only(segment, id::TRACKS));
        let [(_, picture), (_, sound)] = tracks[..] else {
            panic!("{} tracks", tracks.len());
        };
        assert_eq!(only(picture, id::CODEC_ID), b"V_VP9");
        let video = only(picture, id::VIDEO);
        assert_eq!(value(video, id::PIXEL_WIDTH), 640);
        assert_eq!(value(video, id::PIXEL_HEIGHT), 360);
        assert_eq!(only(sound, id::CODEC_ID), b"A_OPUS");
        assert_eq!(only(sound, id::CODEC_PRIVATE), head(1).bytes());
        assert_eq!(value(sound, id::CODEC_DELAY), 6_500_000);
        assert_eq!(value(sound, id::SEEK_PRE_ROLL), 80_000_000);
        assert_eq!(value(only(sound, id::AUDIO), id::CHANNELS), 1);
    }

    #[test]
    fn the_index_leads_to_the_cluster_of_every_key_frame() {
        let mut writer = ClipWriter::new(MAX_FILE);
        film(&mut writer, ms(0), 100, 45);
        speak(&mut writer, ms(0), 170);
        let file = writer.finish().unwrap();
        // The sound that goes on while the picture appears is there, too.
        assert_eq!(
            index(&file),
            [(0, 1, 0), (1_500, 1, 1_500), (3_000, 1, 3_000)]
        );
        let clusters = blocks(&file);
        let starts: Vec<_> = clusters.iter().map(|blocks| blocks[..3].to_vec()).collect();
        let (sound, key) = (|at| (2, at, true), |at| (1, at, true));
        assert_eq!(starts[0], [sound(0), key(0), sound(20)]);
        assert_eq!(starts[1][0], sound(1_000), "a second without a key frame");
        assert_eq!(starts[2], [sound(1_500), key(1_500), sound(1_520)]);
    }

    #[test]
    fn sound_that_begins_before_a_key_frame_and_goes_on_is_in_its_cluster() {
        let mut writer = ClipWriter::new(MAX_FILE);
        film(&mut writer, ms(10), 60, 10);
        speak(&mut writer, ms(0), 101);
        let file = writer.finish().unwrap();
        for cluster in blocks(&file) {
            let key = cluster.iter().find(|block| block.0 == 1 && block.2);
            let &(_, key, _) = key.expect("a key frame in every third of a second");
            let (track, first, _) = cluster[0];
            assert!(
                track == 2 && first <= key && key < first + 20,
                "{first} {key}"
            );
        }
    }

    #[test]
    fn a_file_without_pictures_has_a_cluster_and_a_place_to_begin_for_every_second() {
        let mut writer = ClipWriter::new(MAX_FILE);
        speak(&mut writer, ms(5_000), 176);
        assert_eq!(writer.length(), Duration::from_micros(3_513_500));
        let file = writer.finish().unwrap();
        let expected = [0, 1_000, 2_000, 3_000].map(|at| (at, SOUND, at));
        assert_eq!(index(&file), expected);
        let times: Vec<_> = blocks(&file).into_iter().flatten().collect();
        // Every 20 ms, although the encoder takes the start of the first packet
        // off the times of all others.
        let expected: Vec<_> = (0..176).map(|n| (SOUND, n * 20, true)).collect();
        assert_eq!(times, expected);
    }

    #[test]
    fn packets_are_in_the_order_of_their_times_whoever_was_faster() {
        let file = |sound_first: bool| {
            let mut writer = ClipWriter::new(MAX_FILE);
            if sound_first {
                speak(&mut writer, ms(0), 200);
            }
            film(&mut writer, ms(0), 120, 60);
            if !sound_first {
                speak(&mut writer, ms(0), 200);
            }
            writer.finish().unwrap()
        };
        let all: Vec<_> = blocks(&file(true)).into_iter().flatten().collect();
        assert_eq!(all.len(), 320);
        assert!(all.is_sorted_by_key(|(track, at, _)| (*at, *track == 1)));
        assert_eq!(file(true), file(false));
    }

    #[test]
    fn a_time_that_goes_back_does_not_change_the_order_of_a_track() {
        let mut writer = ClipWriter::new(MAX_FILE);
        for (at, key) in [
            (0, true),
            (100, false),
            (40, true),
            (90, false),
            (120, false),
        ] {
            let packet = packet(ms(at), ms(33), &[at as u8]);
            writer.picture((2, 2), key, packet).unwrap();
        }
        let file = writer.finish().unwrap();
        let all: Vec<_> = blocks(&file).into_iter().flatten().collect();
        let expected = [
            (0, true),
            (100, false),
            (100, true),
            (100, false),
            (120, false),
        ];
        assert_eq!(all, expected.map(|(at, key)| (1, at, key)));
    }

    #[test]
    fn a_file_ends_before_it_becomes_too_large_and_takes_nothing_after_that() {
        for limit in [20_000, 100_000] {
            let mut writer = ClipWriter::new(limit);
            speak(&mut writer, ms(0), 60);
            let every = Duration::from_secs(1) / 30;
            let mut pictures = 0;
            let mut add = |writer: &mut ClipWriter, length: usize| {
                let data = vec![1; length];
                pictures += 1;
                let packet = packet(every * pictures, every, &data);
                writer.picture((64, 64), pictures % 20 == 1, packet)
            };
            while add(&mut writer, 700) == Ok(()) {
                assert!(writer.size() <= limit);
            }
            let (length, most) = (writer.length(), writer.size());
            assert_eq!(add(&mut writer, 1), Err(Full), "this would fit");
            assert_eq!(
                writer.sound(&head(1), packet(ms(0), ms(20), &[])),
                Err(Full)
            );
            assert_eq!((writer.length(), writer.size()), (length, most));
            let file = writer.finish().unwrap();
            assert!(file.len() <= most, "{} of {most}", file.len());
            assert!(file.len() > limit - 1_500, "{} of {limit}", file.len());
        }
    }

    #[test]
    fn a_file_is_never_larger_than_it_was_said_to_be() {
        // Many small packets, where what is around them counts most.
        for (packets, group) in [(1, 1), (3_000, 1), (3_000, 7), (3_000, 3_000)] {
            let mut writer = ClipWriter::new(MAX_FILE);
            for n in 0..packets {
                let packet = packet(ms(17) * n, ms(17), &[]);
                writer.picture((1, 1), n % group == 0, packet).unwrap();
            }
            let most = writer.size();
            let file = writer.finish().unwrap();
            assert!(file.len() <= most, "{} of {most}", file.len());
        }
        let mut long = ClipWriter::new(usize::MAX);
        let packet = |at| packet(at, Duration::MAX, &[0; 100]);
        long.sound(&head(2), packet(ms(0))).unwrap_err();
        assert!(long.finish().is_none());
    }

    #[test]
    fn a_file_without_any_packet_is_none() {
        let writer = ClipWriter::new(MAX_FILE);
        assert_eq!(writer.length(), Duration::ZERO);
        assert!(writer.finish().is_none());
    }

    /// GStreamer's demuxer reads what is written here with the same times. It
    /// plays no part in the app.
    #[test]
    fn another_reader_finds_every_packet_at_its_time() {
        crate::ensure_gstreamer().unwrap();
        let mut writer = ClipWriter::new(MAX_FILE);
        film(&mut writer, ms(0), 75, 30);
        speak(&mut writer, ms(0), 130);
        let folder = std::env::temp_dir().join(format!("clarity-writer-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let path = folder.join("written.webm");
        std::fs::write(&path, writer.finish().unwrap()).unwrap();
        let pipeline = gst::parse::launch(
            "filesrc name=file ! matroskademux name=demux \
             demux.video_0 ! queue ! fakesink name=pictures sync=false \
             demux.audio_0 ! queue ! fakesink name=sounds sync=false",
        );
        let pipeline = pipeline.unwrap().downcast::<gst::Pipeline>().unwrap();
        let part = |name| pipeline.by_name(name).unwrap();
        part("file").set_property("location", path.to_str().unwrap());
        let [pictures, sounds] = ["pictures", "sounds"].map(|name| {
            let seen = Arc::new(Mutex::new(Vec::new()));
            let packets = seen.clone();
            let pad = part(name).static_pad("sink").unwrap();
            pad.add_probe(gst::PadProbeType::BUFFER, move |_, info| {
                let buffer = info.buffer().unwrap();
                let first = buffer.map_readable().unwrap()[0];
                let key = !buffer.flags().contains(gst::BufferFlags::DELTA_UNIT);
                let at = buffer.pts().unwrap().useconds();
                packets.lock().unwrap().push((first, at, key));
                gst::PadProbeReturn::Ok
            });
            seen
        });
        pipeline.set_state(gst::State::Playing).unwrap();
        let end = pipeline.bus().unwrap().timed_pop_filtered(
            gst::ClockTime::from_seconds(10),
            &[gst::MessageType::Error, gst::MessageType::Eos],
        );
        let length = pipeline.query_duration::<gst::ClockTime>();
        pipeline.set_state(gst::State::Null).unwrap();
        std::fs::remove_dir_all(folder).unwrap();
        assert_eq!(end.unwrap().type_(), gst::MessageType::Eos);
        assert_eq!(length.unwrap().mseconds(), 2_593);
        let pictures = pictures.lock().unwrap();
        assert_eq!(pictures.len(), 75);
        for (n, (first, at, key)) in pictures.iter().enumerate() {
            let expected = n as u64 * 1_000_000 / 30;
            assert!(at.abs_diff(expected) <= 500, "{n}: {at}");
            assert_eq!((*first as usize, *key), (n, n % 30 == 0));
        }
        let sounds = sounds.lock().unwrap();
        assert_eq!(sounds.len(), 130);
        for (n, (first, at, _)) in sounds.iter().enumerate() {
            let expected = (n as u64 * 20_000).saturating_sub(6_500);
            assert_eq!((*first as usize, *at), (n, expected));
        }
    }
}
