use super::*;
use crate::clip::{
    ebml::{element, number, parent, put_id},
    fixtures,
    opus::tests::head,
    vorbis,
};
use gstreamer::{self as gst, prelude::*};
use std::sync::{Arc, Mutex};

// ---------------------------------------------------------------------------
// Files built by hand

const PICTURE: u8 = 1;
const SOUND: u8 = 2;
/// The front of a picture in VP8 with 64 × 36 pixels, which is all that is read here.
const KEY: &[u8] = &[0x10, 0, 0, 0x9D, 1, 0x2A, 64, 0, 36, 0];
const CHANGE: &[u8] = &[0x11, 0, 0];
/// The same in VP9 with 160 × 90 pixels.
const VP9_KEY: &[u8] = &[0x82, 0x49, 0x83, 0x42, 0x00, 0x09, 0xF0, 0x05, 0x90];
const VP9_CHANGE: &[u8] = &[0x86, 0, 0x40, 0x92];
/// 20 ms of Opus.
const SPEECH: &[u8] = &[0x78, 1, 2, 3];

/// A number in as many bytes as anybody could use.
fn wide(id: u32, value: u64) -> Vec<u8> {
    element(id, value.to_be_bytes())
}

/// An element that does not say how long it is.
fn open(id: u32, children: impl IntoIterator<Item = Vec<u8>>) -> Vec<u8> {
    let mut whole = Vec::new();
    put_id(&mut whole, id);
    whole.extend(u64::to_be_bytes((1 << 57) - 1));
    whole.extend(children.into_iter().flatten());
    whole
}

fn front() -> Vec<u8> {
    parent(id::EBML, [element(id::DOC_TYPE, "webm")])
}

fn file(parts: impl IntoIterator<Item = Vec<u8>>) -> Vec<u8> {
    [front(), parent(id::SEGMENT, parts)].concat()
}

fn track(
    number_of: u8,
    kind: u32,
    codec: &str,
    more: impl IntoIterator<Item = Vec<u8>>,
) -> Vec<u8> {
    let about = [
        number(id::TRACK_NUMBER, number_of.into()),
        number(id::TRACK_TYPE, kind),
        element(id::CODEC_ID, codec),
    ];
    parent(id::TRACK_ENTRY, about.into_iter().chain(more))
}

fn vp8(more: impl IntoIterator<Item = Vec<u8>>) -> Vec<u8> {
    track(PICTURE, TYPE_VIDEO, "V_VP8", more)
}

fn opus(more: impl IntoIterator<Item = Vec<u8>>) -> Vec<u8> {
    let private = element(id::CODEC_PRIVATE, head(1).bytes());
    track(
        SOUND,
        TYPE_AUDIO,
        "A_OPUS",
        [private].into_iter().chain(more),
    )
}

fn tracks_of(entries: impl IntoIterator<Item = Vec<u8>>) -> Vec<u8> {
    parent(id::TRACKS, entries)
}

fn only_sound() -> Vec<u8> {
    tracks_of([opus([])])
}

/// Both kinds, as most files have them.
fn both() -> Vec<u8> {
    tracks_of([vp8([]), opus([])])
}

fn block(track: u8, at: i16, lacing: u8, data: &[u8]) -> Vec<u8> {
    let [high, low] = at.to_be_bytes();
    [&[0x80 | track, high, low, lacing << 1][..], data].concat()
}

fn simple(track: u8, at: i16, data: &[u8]) -> Vec<u8> {
    element(id::SIMPLE_BLOCK, block(track, at, 0, data))
}

fn cluster(start: u32, blocks: impl IntoIterator<Item = Vec<u8>>) -> Vec<u8> {
    let start = [number(id::TIMESTAMP, start)];
    parent(id::CLUSTER, start.into_iter().chain(blocks))
}

fn play(parts: impl IntoIterator<Item = Vec<u8>>) -> Contents {
    read(&file(parts)).unwrap()
}

fn refuse(parts: impl IntoIterator<Item = Vec<u8>>) -> Unplayable {
    read(&file(parts)).unwrap_err()
}

/// In milliseconds.
fn times(index: &[Entry]) -> Vec<u128> {
    index.iter().map(|entry| entry.at().as_millis()).collect()
}

fn sounds(contents: &Contents) -> Vec<u128> {
    times(&contents.sound.as_ref().unwrap().index)
}

fn pictures(contents: &Contents) -> Vec<(u128, bool)> {
    let index = &contents.picture.as_ref().unwrap().index;
    let keys = index.iter().map(|entry| entry.key);
    times(index).into_iter().zip(keys).collect()
}

fn ms(time: u64) -> Duration {
    Duration::from_millis(time)
}

// ---------------------------------------------------------------------------
// What the format allows

#[test]
fn parts_can_come_in_any_order_and_with_others_between_them() {
    let unknown = || element(0x4DEF, [1, 2, 3]);
    let void = || element(0xEC, [0; 9]);
    let blocks = [
        unknown(),
        simple(SOUND, 0, SPEECH),
        void(),
        simple(PICTURE, 5, KEY),
        // Subtitles, which nobody asked for.
        simple(7, 6, b"Hello"),
        simple(PICTURE, 45, CHANGE),
        simple(SOUND, 20, SPEECH),
        // It says when everything above it is due.
        number(id::TIMESTAMP, 1_000),
    ];
    let contents = play([
        void(),
        element(id::CUES, [9; 40]),
        parent(id::CLUSTER, blocks),
        unknown(),
        element(id::ATTACHMENTS, [7; 300]),
        tracks_of([track(7, 0x11, "S_TEXT/UTF8", []), opus([]), void(), vp8([])]),
        element(id::TAGS, [1; 30]),
        parent(id::INFO, [wide(id::DURATION, u64::MAX)]),
        cluster(2_000, [simple(PICTURE, 0, KEY)]),
    ]);
    assert_eq!(pictures(&contents), [(5, true), (45, false), (1_000, true)]);
    assert_eq!(sounds(&contents), [0, 20]);
    assert_eq!(contents.picture.unwrap().size, (64, 36));
}

#[test]
fn a_part_of_unknown_size_ends_where_the_next_one_begins() {
    let blocks = |at| {
        let time = number(id::TIMESTAMP, at);
        [time, simple(PICTURE, 0, KEY), simple(SOUND, 0, SPEECH)]
    };
    let parts = [
        both(),
        open(id::CLUSTER, blocks(0)),
        open(id::CLUSTER, blocks(100)),
        element(id::CUES, [0; 20]),
        cluster(200, [simple(PICTURE, 0, KEY)]),
        open(id::CLUSTER, blocks(300)),
    ];
    let file = [front(), open(id::SEGMENT, parts)].concat();
    let contents = read(&file).unwrap();
    assert_eq!(pictures(&contents), [0, 100, 200, 300].map(|at| (at, true)));
    assert_eq!(sounds(&contents), [0, 100, 300]);
}

#[test]
fn a_second_file_behind_the_first_one_is_left_alone() {
    let speech = |at| cluster(at, [simple(SOUND, 0, SPEECH)]);
    let second = file([only_sound(), speech(0)]);
    let first = file([only_sound(), speech(0), speech(1_000)]);
    let contents = read(&[first, second.clone()].concat()).unwrap();
    assert_eq!(sounds(&contents), [0, 1_000]);
    let first = [
        front(),
        open(id::SEGMENT, [only_sound(), speech(0), speech(500)]),
    ];
    let contents = read(&[first.concat(), second].concat()).unwrap();
    assert_eq!(sounds(&contents), [0, 500]);
}

#[test]
fn every_kind_of_lacing_gives_each_packet_its_place_and_time() {
    let laced = |lacing: u8, sizes: &[u8], packets: &[&[u8]]| {
        let data = [sizes, &packets.concat()].concat();
        let block = element(id::SIMPLE_BLOCK, block(SOUND, 10, lacing, &data));
        let contents = play([only_sound(), cluster(0, [block])]);
        let index = contents.sound.unwrap().index;
        let sizes: Vec<_> = index.iter().map(|entry| entry.place().len()).collect();
        (times(&index), sizes, contents.length)
    };
    let packets: [&[u8]; 4] = [&[0x78; 300], &[0x78; 2], &[0x58; 80], &[0x78; 5]];
    let expected = (vec![0, 20, 40, 100], vec![300, 2, 80, 5], ms(120));
    assert_eq!(laced(1, &[3, 255, 45, 2, 80], &packets), expected);
    // The first size, and then what has to be added to it.
    let by_difference = [3, 0x41, 0x2C, 0x5E, 0xD5, 0x60, 0x4D];
    assert_eq!(laced(3, &by_difference, &packets), expected);
    let equal = (vec![0, 20, 40], vec![4; 3], ms(60));
    assert_eq!(laced(2, &[2], &[SPEECH; 3]), equal);
}

#[test]
fn lacing_that_cannot_be_true_costs_its_block_and_nothing_else() {
    let damaged: [(u8, &[u8]); 9] = [
        (1, &[]),
        (1, &[1]),
        (1, &[2, 255, 255]),
        (1, &[1, 9, 0x78]),
        (1, &[2, 2, 2, 0x78, 0x78, 0x78]),
        (3, &[1, 0]),
        (3, &[1, 0x89, 0x78]),
        // The second one is smaller than nothing.
        (3, &[2, 0x81, 0x80, 0x78, 0x78]),
        (3, &[1, 1, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFE]),
    ];
    for (lacing, data) in damaged {
        let bad = element(id::SIMPLE_BLOCK, block(SOUND, 20, lacing, data));
        let good = [0, 40].map(|at| simple(SOUND, at, SPEECH));
        let [first, last] = good;
        let contents = play([only_sound(), cluster(0, [first, bad, last])]);
        assert_eq!(sounds(&contents), [0, 40], "{lacing} {data:?}");
    }
}

#[test]
fn a_group_says_how_long_its_packets_play() {
    let group = |parts: Vec<Vec<u8>>| parent(id::BLOCK_GROUP, parts);
    let picture = |at, data| element(id::BLOCK, block(PICTURE, at, 0, data));
    let contents = play([
        tracks_of([vp8([])]),
        cluster(
            0,
            [
                group(vec![element(0xFB, [1]), picture(0, KEY)]),
                group(vec![number(id::BLOCK_DURATION, 700), picture(33, CHANGE)]),
            ],
        ),
    ]);
    assert_eq!(pictures(&contents), [(0, true), (33, false)]);
    assert_eq!(contents.length, ms(733));
}

#[test]
fn the_length_is_that_of_the_packets_whatever_the_file_says() {
    let length = |entry, blocks: Vec<Vec<u8>>| {
        let info = parent(id::INFO, [element(id::DURATION, 9e9f64.to_be_bytes())]);
        play([info, tracks_of([entry]), cluster(0, blocks)]).length
    };
    let picture = |at| simple(PICTURE, at, KEY);
    // As long as the one before, but never longer than a second.
    let video = |step: Vec<Vec<u8>>, last| length(vp8(step), vec![picture(0), picture(last)]);
    assert_eq!(video(vec![], 40), ms(80));
    assert_eq!(video(vec![], 9_000), ms(10_000));
    let step = || vec![number(id::DEFAULT_DURATION, 100_000_000)];
    assert_eq!(video(step(), 9_000), ms(9_100));
    assert_eq!(
        length(vp8([]), vec![picture(0)]),
        ms(1),
        "never without one"
    );
    // What is heard ends earlier than what is decoded.
    let last = [
        element(id::BLOCK, block(SOUND, 20, 0, SPEECH)),
        number(id::DISCARD_PADDING, 5_000_000),
    ];
    let speech = vec![simple(SOUND, 0, SPEECH), parent(id::BLOCK_GROUP, last)];
    let delay = [number(id::CODEC_DELAY, 6_500_000)];
    assert_eq!(length(opus(delay), speech), Duration::from_micros(28_500));
}

#[test]
fn a_file_begins_with_its_first_packet_and_never_goes_back() {
    let far = u32::MAX;
    let contents = play([
        both(),
        cluster(
            far,
            [
                simple(PICTURE, 0, KEY),
                simple(SOUND, -20, SPEECH),
                simple(SOUND, 0, SPEECH),
                simple(PICTURE, 80, CHANGE),
                simple(PICTURE, 40, CHANGE),
            ],
        ),
        cluster(far - 60_000, [simple(SOUND, 0, SPEECH)]),
    ]);
    let expected = [(20, true), (100, false), (100, false)];
    assert_eq!(pictures(&contents), expected);
    assert_eq!(sounds(&contents), [0, 20, 20]);
}

#[test]
fn another_scale_of_time_is_followed() {
    let info = |scale| parent(id::INFO, [number(id::TIMESTAMP_SCALE, scale)]);
    let blocks = || [simple(SOUND, 0, SPEECH), simple(SOUND, 2_000, SPEECH)];
    let contents = play([info(10_000), only_sound(), cluster(7, blocks())]);
    assert_eq!(sounds(&contents), [0, 20]);
    for scale in [0, 1_000_000_001] {
        let why = refuse([info(scale), only_sound(), cluster(7, blocks())]);
        assert_eq!(why, Unplayable::Broken);
    }
}

// ---------------------------------------------------------------------------
// What is played, and what is not

#[test]
fn the_first_tracks_that_can_be_played_are_chosen() {
    let private = |bytes: &[u8]| element(id::CODEC_PRIVATE, bytes);
    let vorbis = private(&vorbis::tests::private(2, 44_100));
    let off = number(id::FLAG_ENABLED, 0);
    let contents = play([
        tracks_of([
            track(3, TYPE_VIDEO, "V_MPEG4/ISO/AVC", []),
            track(4, TYPE_VIDEO, "V_VP9", [off]),
            track(5, TYPE_AUDIO, "A_AAC", []),
            track(6, TYPE_AUDIO, "A_OPUS", [private(b"OpusHead")]),
            track(7, TYPE_AUDIO, "A_VORBIS", [vorbis]),
            vp8([]),
            opus([]),
        ]),
        cluster(
            0,
            [
                simple(3, 0, KEY),
                simple(4, 0, KEY),
                simple(5, 0, SPEECH),
                simple(SOUND, 0, SPEECH),
                simple(7, 1, &[0; 8]),
                simple(PICTURE, 2, KEY),
            ],
        ),
    ]);
    let sound = contents.sound.as_ref().unwrap();
    assert!(matches!(sound.codec, SoundCodec::Vorbis(_)));
    let picture = contents.picture.as_ref().unwrap();
    assert_eq!(picture.codec, PictureCodec::Vp8);
    assert_eq!((picture.index.len(), sound.index.len()), (1, 1));
}

#[test]
fn a_video_with_a_sound_of_another_kind_is_played_in_silence() {
    let aac = track(SOUND, TYPE_AUDIO, "A_AAC", []);
    let blocks = [simple(PICTURE, 0, KEY), simple(SOUND, 0, SPEECH)];
    let contents = play([tracks_of([aac, vp8([])]), cluster(0, blocks)]);
    assert!(contents.sound.is_none());
    // The same if it has one that never says anything.
    let contents = play([both(), cluster(0, [simple(PICTURE, 0, KEY)])]);
    assert!(contents.sound.is_none());
}

#[test]
fn what_is_not_played_has_a_reason() {
    use Unplayable::*;
    let speech = || cluster(0, [simple(SOUND, 0, SPEECH), simple(PICTURE, 0, KEY)]);
    let with = |entries: Vec<Vec<u8>>| refuse([tracks_of(entries), speech()]);
    let avc = || track(PICTURE, TYPE_VIDEO, "V_MPEG4/ISO/AVC", []);
    assert_eq!(with(vec![avc()]), Unsupported);
    assert_eq!(
        with(vec![opus([]), avc()]),
        Unsupported,
        "not as sound alone"
    );
    assert_eq!(with(vec![track(3, 0x11, "S_TEXT/UTF8", [])]), Unsupported);
    let locked = || [parent(id::CONTENT_ENCODINGS, [element(0x6240, [0])])];
    assert_eq!(with(vec![opus(locked())]), Locked);
    assert_eq!(with(vec![vp8(locked()), opus([])]), Locked);
    let without_head = track(SOUND, TYPE_AUDIO, "A_OPUS", []);
    assert_eq!(with(vec![without_head]), Broken);
    assert_eq!(refuse([both()]), Broken, "nothing to play");
    assert_eq!(refuse([speech()]), Broken, "nothing says what it is");
    assert_eq!(with(vec![]), Broken, "nor here");
    let change = cluster(0, [simple(PICTURE, 0, CHANGE), simple(SOUND, 0, SPEECH)]);
    assert_eq!(refuse([both(), change]), Broken, "no picture to begin with");
    assert_eq!(read(&front()).unwrap_err(), Broken);
    let other = parent(id::EBML, [element(id::DOC_TYPE, "other")]);
    let segment = parent(id::SEGMENT, [both(), speech()]);
    assert_eq!(read(&[other, segment].concat()).unwrap_err(), NotWebm);
    let others: [&[u8]; 6] = [
        b"",
        b"\x1A",
        b"\x1A\x45\xDF\xA3",
        b"\0\0\0\x20ftypisom\0\0\x02\0isomiso2avc1mp41",
        b"\x89PNG\r\n\x1A\n\0\0\0\rIHDR",
        b"<!doctype html><title>Hello</title>",
    ];
    for other in others {
        assert_eq!(read(other).unwrap_err(), NotWebm, "{other:?}");
    }
}

#[test]
fn pictures_are_shown_in_the_size_that_the_file_says() {
    let size = |more: &[(u32, u32)]| {
        let video = more.iter().map(|&(id, value)| number(id, value));
        let entry = vp8([parent(id::VIDEO, video)]);
        let file = file([tracks_of([entry]), cluster(0, [simple(PICTURE, 0, KEY)])]);
        let picture = read(&file).map(|contents| contents.picture.unwrap());
        picture.map(|track| (track.size, track.stretched))
    };
    let stored = [(id::PIXEL_WIDTH, 64), (id::PIXEL_HEIGHT, 36)];
    let shown = |width, height| [(id::DISPLAY_WIDTH, width), (id::DISPLAY_HEIGHT, height)];
    let with = |more: &[(u32, u32)]| size(&[&stored[..], more].concat());
    let as_stored = Ok(((64, 36), false));
    assert_eq!(size(&stored), as_stored);
    assert_eq!(with(&shown(48, 36)), Ok(((48, 36), true)));
    assert_eq!(
        with(&shown(63, 36)),
        Ok(((63, 36), false)),
        "nobody sees it"
    );
    assert_eq!(with(&shown(128, 72)), Ok(((128, 72), false)));
    for nonsense in [shown(0, 36), shown(9_000, 36), shown(u32::MAX, u32::MAX)] {
        assert_eq!(with(&nonsense), as_stored);
    }
    let inches = [&shown(4, 3)[..], &[(id::DISPLAY_UNIT, 2)]].concat();
    assert_eq!(with(&inches), as_stored);
    let huge = [(id::PIXEL_WIDTH, 10_000), (id::PIXEL_HEIGHT, 100)];
    assert_eq!(size(&huge), Err(Unplayable::TooMuch));
}

// ---------------------------------------------------------------------------
// Files of others

#[test]
fn a_recording_of_a_browser_has_a_length_and_an_index_although_the_file_has_none() {
    let read = |name| read(fixtures::file(name)).unwrap();
    let voice = read("chromium-opus");
    assert_eq!((voice.length, sounds(&voice).len()), (ms(1_499), 25));
    let voice = read("firefox-opus");
    // Its last packet ends at 1.5 seconds, and everything is heard 6.5 ms earlier.
    assert_eq!(voice.length, Duration::from_micros(1_493_500));
    let codecs = [
        ("chromium-vp8", PictureCodec::Vp8),
        ("chromium-vp9", PictureCodec::Vp9),
        ("chromium-av1", PictureCodec::Av1),
        ("firefox-vp8", PictureCodec::Vp8),
    ];
    for (name, codec) in codecs {
        let video = read(name);
        assert!(video.length.abs_diff(ms(1_210)) < ms(15), "{name}");
        assert!(video.sound.is_some(), "{name}");
        let picture = video.picture.unwrap();
        assert_eq!((picture.codec, picture.size), (codec, (160, 90)), "{name}");
        assert!((23..=30).contains(&picture.index.len()), "{name}");
    }
    for name in [
        "chromium-resized-vp9",
        "chromium-resized-av1",
        "firefox-resized",
    ] {
        let video = read(name);
        assert_eq!(video.picture.as_ref().unwrap().size, (160, 90), "{name}");
        let keys = pictures(&video).into_iter().filter(|picture| picture.1);
        let keys: Vec<_> = keys.map(|picture| picture.0).collect();
        // A picture of another size stands for itself.
        assert!(matches!(keys[..], [0, 550..=605]), "{name}: {keys:?}");
    }
}

#[test]
fn a_file_says_which_colors_its_pictures_have() {
    let colors = |name| {
        let picture = read(fixtures::file(name)).unwrap().picture.unwrap();
        picture.colors.map(Colors::name)
    };
    // Black is 0 in what Chromium records, and 16 in most other files.
    assert_eq!(colors("chromium-vp9").as_deref(), Some("1:3:5:1"));
    assert_eq!(colors("svt-resized-av1").as_deref(), Some("2:4:5:1"));
    assert_eq!(colors("firefox-vp8"), None);
}

/// GStreamer finds the same packets at the same times. It plays no part in the app.
/// Which of them can be decoded alone is not compared, because the files of Chromium
/// say it of all pictures.
#[test]
fn another_reader_finds_the_same_packets() {
    crate::ensure_gstreamer().unwrap();
    for (name, file) in fixtures::FILES {
        let same = |index: &[Entry], delay: Duration, theirs: Demuxed| {
            assert_eq!(index.len(), theirs.len(), "{name}");
            for (entry, (at, data)) in index.iter().zip(theirs) {
                assert_eq!(file[entry.place()], data, "{name}");
                let ours = entry.at().saturating_sub(delay);
                let apart = at.map_or(Duration::ZERO, |at| at.abs_diff(ours));
                assert!(apart < ms(7), "{name}: {ours:?} {at:?}");
            }
        };
        let contents = read(file).unwrap();
        let [pictures, sounds] = demuxed(file);
        if let Some(track) = contents.picture {
            same(&track.index, Duration::ZERO, pictures);
        }
        if let Some(track) = contents.sound {
            same(&track.index, track.delay, sounds);
        }
    }
}

type Demuxed = Vec<(Option<Duration>, Vec<u8>)>;

/// The packets that GStreamer finds in a file: of the pictures and of the sound.
fn demuxed(file: &[u8]) -> [Demuxed; 2] {
    let pipeline = gst::parse::launch("appsrc name=file format=bytes ! matroskademux name=demux");
    let pipeline = pipeline.unwrap().downcast::<gst::Pipeline>().unwrap();
    let found = Arc::new(Mutex::new([Vec::new(), Vec::new()]));
    let demuxer = pipeline.by_name("demux").unwrap();
    demuxer.connect_pad_added({
        let (pipeline, found) = (pipeline.downgrade(), found.clone());
        move |_, pad| {
            let sink = gst::ElementFactory::make("fakesink").property("sync", false);
            let sink = sink.property("async", false).build().unwrap();
            pipeline.upgrade().unwrap().add(&sink).unwrap();
            let kind = usize::from(pad.name().starts_with("audio"));
            let found = found.clone();
            pad.add_probe(gst::PadProbeType::BUFFER, move |_, info| {
                let buffer = info.buffer().unwrap();
                let at = buffer.pts().map(Duration::from);
                let data = buffer.map_readable().unwrap().to_vec();
                // It sends the head of Vorbis as packets.
                if data.get(1..7) != Some(b"vorbis") {
                    found.lock().unwrap()[kind].push((at, data));
                }
                gst::PadProbeReturn::Ok
            });
            pad.link(&sink.static_pad("sink").unwrap()).unwrap();
            sink.sync_state_with_parent().unwrap();
        }
    });
    pipeline.set_state(gst::State::Playing).unwrap();
    let source = pipeline.by_name("file").unwrap();
    let buffer = gst::Buffer::from_slice(file.to_vec());
    let pushed = source.emit_by_name::<gst::FlowReturn>("push-buffer", &[&buffer]);
    assert_eq!(pushed, gst::FlowReturn::Ok);
    let ended = source.emit_by_name::<gst::FlowReturn>("end-of-stream", &[]);
    assert_eq!(ended, gst::FlowReturn::Ok);
    let end = pipeline.bus().unwrap().timed_pop_filtered(
        gst::ClockTime::from_seconds(10),
        &[gst::MessageType::Error, gst::MessageType::Eos],
    );
    pipeline.set_state(gst::State::Null).unwrap();
    assert_eq!(end.unwrap().type_(), gst::MessageType::Eos);
    std::mem::take(&mut found.lock().unwrap())
}

#[test]
fn what_our_writer_makes_is_read_back_packet_by_packet() {
    use crate::clip::writer::{self, ClipWriter};
    let mut writer = ClipWriter::new(MAX_FILE);
    let packet = |at, length, data: &[u8]| writer::Packet {
        at: ms(at),
        length: ms(length),
        data: data.to_vec(),
    };
    for n in 0..100 {
        writer
            .sound(&head(1), packet(500 + n * 20, 20, &[0x78, n as u8]))
            .unwrap();
    }
    for n in 0..60 {
        let data = [if n % 25 == 0 { VP9_KEY } else { VP9_CHANGE }, &[n as u8]].concat();
        writer
            .picture((160, 90), n % 25 == 0, packet(500 + n * 33, 33, &data))
            .unwrap();
    }
    let length = writer.length();
    let file = writer.finish().unwrap();
    let contents = read(&file).unwrap();
    assert!(
        contents.length.abs_diff(length) <= ms(1),
        "{:?} {length:?}",
        contents.length
    );
    let picture = contents.picture.unwrap();
    assert_eq!(
        (picture.codec, picture.size),
        (PictureCodec::Vp9, (160, 90))
    );
    let sound = contents.sound.unwrap();
    assert_eq!(sound.delay, head(1).skip());
    for (index, every) in [(sound.index, 20), (picture.index, 33)] {
        for (n, entry) in index.iter().enumerate() {
            assert!(
                entry.at().abs_diff(ms(n as u64 * every)) <= ms(7),
                "{n} {entry:?}"
            );
            assert_eq!(file[entry.place()].last(), Some(&(n as u8)));
            assert_eq!(entry.key, every == 20 || n % 25 == 0);
        }
    }
}

// ---------------------------------------------------------------------------
// Damage

/// What has to be true for a file that is played.
fn check(file: &[u8], contents: &Contents) {
    let whole = ms(1)..=duration(LONGEST);
    assert!(whole.contains(&contents.length));
    let check = |index: &[Entry]| {
        assert!(index.is_sorted_by_key(|entry| entry.at));
        assert!(index[0].at >= 0);
        let place = |entry: &Entry| entry.size > 0 && entry.place().end <= file.len();
        assert!(index.iter().all(place));
    };
    assert!(contents.picture.is_some() || contents.sound.is_some());
    if let Some(track) = &contents.picture {
        check(&track.index);
        assert!(track.index[0].key && fits(track.size.0, track.size.1));
    }
    if let Some(track) = &contents.sound {
        check(&track.index);
        assert!(track.index.iter().all(|entry| entry.key));
    }
}

#[test]
fn damaged_files_never_do_harm() {
    let mut dice = fixtures::Dice(0x00C1_A417);
    let (mut played, mut refused) = (0, 0);
    for round in 0..3_000 {
        let (_, file) = fixtures::FILES[round % fixtures::FILES.len()];
        let mut file = file.to_vec();
        for _ in 0..=dice.roll(8) {
            dice.damage(&mut file);
        }
        match read(&file) {
            Ok(contents) => {
                check(&file, &contents);
                played += 1;
            }
            Err(_) => refused += 1,
        }
    }
    // The test would say nothing if it only ever saw one of the two.
    assert!(played > 1_000 && refused > 100, "{played} {refused}");
}

#[test]
fn a_file_that_ends_too_early_is_played_up_to_there() {
    for (name, file) in fixtures::FILES {
        let whole = read(file).unwrap();
        let places = |index: Option<&Vec<Entry>>| -> Vec<_> {
            index.into_iter().flatten().map(Entry::place).collect()
        };
        let of = |contents: &Contents| {
            let pictures = places(contents.picture.as_ref().map(|track| &track.index));
            let sounds = places(contents.sound.as_ref().map(|track| &track.index));
            [pictures, sounds]
        };
        let all = of(&whole);
        let mut played = 0;
        for end in (0..file.len()).step_by(7) {
            let Ok(cut) = read(&file[..end]) else {
                assert_eq!(played, 0, "{name}: {end}");
                continue;
            };
            check(&file[..end], &cut);
            played += 1;
            // Everything that is still there. But the last one can be in a group whose
            // end is missing.
            for (all, rest) in all.iter().zip(of(&cut)) {
                let whole = all.iter().filter(|place| place.end <= end).count();
                assert!(whole - rest.len() <= 1, "{name}: {end}");
                assert_eq!(all[..rest.len()], rest, "{name}: {end}");
            }
        }
        assert!(played > file.len() / 7 / 2, "{name}: {played}");
    }
}

#[test]
fn after_damage_the_next_cluster_is_found() {
    let clusters = [0, 1_000, 2_000].map(|at| cluster(at, [simple(SOUND, 0, SPEECH)]));
    let place = front().len() + 5 + only_sound().len() + clusters[0].len();
    let whole = file([vec![only_sound()], clusters.to_vec()].concat());
    assert_eq!(whole[place..place + 4], id::CLUSTER.to_be_bytes());
    // Its number, and then its size.
    for (at, byte) in [(0, 0), (0, 0x9F), (4, 0), (4, 0x10)] {
        let mut file = whole.clone();
        file[place + at] = byte;
        let contents = read(&file).unwrap();
        assert_eq!(*sounds(&contents).last().unwrap(), 2_000, "{at} {byte}");
    }
}

#[test]
fn too_much_of_anything_is_refused() {
    let parts = || [front(), open(id::SEGMENT, []), both()].concat();
    let blocks = || [parts(), open(id::CLUSTER, [number(id::TIMESTAMP, 0)])].concat();
    // As large as a file can be, with the same thing again and again.
    let full = |start: Vec<u8>, again: &[u8]| {
        let times = (MAX_FILE - start.len()) / again.len();
        [start, again.repeat(times)].concat()
    };
    let refused = |what, file: Vec<u8>| {
        assert_eq!(read(&file).unwrap_err(), Unplayable::TooMuch, "{what}");
    };
    let nothing = element(0xEC, []);
    refused("elements", full(blocks(), &nothing));
    refused("clusters", full(parts(), &element(id::CLUSTER, [])));
    refused("open clusters", full(parts(), b"\x1F\x43\xB6\x75\xFF"));
    // Each one has 256 packets with nothing in them.
    let laces = element(id::SIMPLE_BLOCK, block(SOUND, 0, 2, &[255]));
    refused("packets", full(blocks(), &laces));
    refused("bytes", vec![0; MAX_FILE + 1]);

    let speech = |at| cluster(at, [simple(SOUND, 0, SPEECH)]);
    let long = parent(id::TRACK_ENTRY, [nothing.repeat(20_000_000)]);
    refused("elements in a track", file([tracks_of([long]), speech(0)]));
    let many = (0..=MOST_TRACKS).map(|_| opus([]));
    refused("tracks", file([tracks_of(many), speech(0)]));
    let six_hours = 6 * 60 * 60 * 1_000;
    refused("time", file([only_sound(), speech(0), speech(six_hours)]));
    let long = file([only_sound(), speech(0), speech(six_hours - 20)]);
    assert_eq!(read(&long).unwrap().length, ms(six_hours.into()));
}

#[test]
fn numbers_as_large_as_they_can_be_do_no_harm() {
    let most = |id| wide(id, u64::MAX);
    let sound = || {
        let all = [id::CODEC_DELAY, id::DEFAULT_DURATION].map(most);
        tracks_of([opus(all)])
    };
    let group = parent(
        id::BLOCK_GROUP,
        [
            element(id::BLOCK, block(SOUND, i16::MIN, 0, SPEECH)),
            most(id::BLOCK_DURATION),
            most(id::DISCARD_PADDING),
        ],
    );
    let late = parent(id::CLUSTER, [most(id::TIMESTAMP), group]);
    let scale = parent(id::INFO, [number(id::TIMESTAMP_SCALE, 1_000_000_000)]);
    let contents = play([scale.clone(), sound(), late.clone()]);
    assert_eq!((sounds(&contents), contents.length), (vec![0], ms(20)));
    let early = cluster(0, [simple(SOUND, 0, SPEECH)]);
    assert_eq!(refuse([scale, sound(), early, late]), Unplayable::TooMuch);
}
