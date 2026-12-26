//! The files are built here byte by byte, so that it is known what is in them.
use super::*;
use image::{ImageDecoder, ImageFormat, ImageReader, RgbImage};
use std::io::Cursor;

const PLACE: &[u8] = b"+52.0907+005.1214/";

fn picture(format: ImageFormat) -> Vec<u8> {
    let mut data = Cursor::new(vec![]);
    RgbImage::from_fn(40, 24, |x, y| {
        image::Rgb([x as u8 * 6, y as u8 * 9, (x * y) as u8])
    })
    .write_to(&mut data, format)
    .unwrap();
    data.into_inner()
}

/// The pixels and how to turn them, as an app would see them.
fn seen(file: &[u8], format: ImageFormat) -> Option<(Vec<u8>, Orientation)> {
    let reader = ImageReader::with_format(Cursor::new(file), format);
    let mut decoder = reader.into_decoder().ok()?;
    let turn = decoder.orientation().ok()?;
    let mut pixels = vec![0; decoder.total_bytes() as usize];
    decoder.read_image(&mut pixels).ok()?;
    Some((pixels, turn))
}

fn holds(file: &[u8], text: &[u8]) -> bool {
    file.windows(text.len()).any(|part| part == text)
}

/// Exif as a phone writes it: how it was held, what it is, and where.
fn exif(turn: u8, little: bool) -> Vec<u8> {
    let n2 = |n: u16| {
        if little {
            n.to_le_bytes()
        } else {
            n.to_be_bytes()
        }
    };
    let n4 = |n: u32| {
        if little {
            n.to_le_bytes()
        } else {
            n.to_be_bytes()
        }
    };
    let mut out = if little {
        b"II".to_vec()
    } else {
        b"MM".to_vec()
    };
    out.extend([&n2(42)[..], &n4(8), &n2(3)].concat());
    // Make, orientation, and the directory of the position.
    out.extend([&n2(0x10f)[..], &n2(2), &n4(8), &n4(50)].concat());
    out.extend([&n2(0x112)[..], &n2(3), &n4(1), &n2(turn.into()), &n2(0)].concat());
    out.extend([&n2(0x8825)[..], &n2(4), &n4(1), &n4(58), &n4(0)].concat());
    out.extend(b"Phone 9\0");
    out.extend([&n2(1)[..], &n2(0x1d), &n2(2), &n4(18), &n4(76), &n4(0)].concat());
    out.extend(PLACE);
    out
}

fn segment(kind: u8, body: &[u8]) -> Vec<u8> {
    let size = (body.len() as u16 + 2).to_be_bytes();
    [&[0xff, kind], &size[..], body].concat()
}

const TURN_6: &[u8] =
    b"\xff\xe1\0\x22Exif\0\0MM\0*\0\0\0\x08\0\x01\x01\x12\0\x03\0\0\0\x01\0\x06\0\0\0\0\0\0";

#[test]
fn a_photo_keeps_its_pixels_colors_and_turn_and_loses_the_rest() {
    let plain = picture(ImageFormat::Jpeg);
    let jfif = |small: &[u8]| segment(0xe0, &[b"JFIF\0\x01\x02\x01\0\x48\0\x48", small].concat());
    let profile = segment(0xe2, &[b"ICC_PROFILE\0\x01\x01", &[7; 60][..]].concat());
    let adobe = segment(0xee, b"Adobe\0\x64\0\0\0\0\x01");
    for little in [true, false] {
        let sent = [
            &plain[..2],
            // Thumbnails of two by three pixels.
            &jfif(&[b"\x02\x03", PLACE].concat()),
            &segment(0xe0, &[b"JFXX\0\x13\x02\x03", PLACE].concat()),
            // Too short to say anything.
            &segment(0xe0, b"JFIF\0\x01\x02\x01\0\x48\0\x48"),
            &segment(0xe1, &[b"Exif\0\0", &exif(6, little)[..]].concat()),
            // A second one never decides.
            &segment(0xe1, &[b"Exif\0\0", &exif(3, little)[..]].concat()),
            &segment(0xe1, &[b"http://ns.adobe.com/xap/1.0/\0", PLACE].concat()),
            &profile,
            &segment(0xe2, &[b"MPF\0", PLACE].concat()),
            &segment(0xe5, PLACE),
            &segment(0xeb, PLACE),
            &segment(0xed, &[b"Photoshop 3.0\0", PLACE].concat()),
            &adobe,
            &segment(0xfe, PLACE),
            &plain[2..],
            // A moving photo: a film after the picture, then another picture.
            PLACE,
            &plain,
        ]
        .concat();
        let kept = jpeg(&sent).unwrap();
        let expected = [
            &plain[..2],
            &jfif(b"\0\0"),
            TURN_6,
            &profile,
            &adobe,
            &plain[2..],
        ]
        .concat();
        assert!(kept == expected);
        assert!(holds(&sent, PLACE) && !holds(&kept, PLACE) && !holds(&kept, b"Phone"));
        assert_eq!(jpeg(&kept).unwrap(), kept);
        let (pixels, turn) = seen(&kept, ImageFormat::Jpeg).unwrap();
        assert_eq!(turn, Orientation::Rotate90);
        assert_eq!(pixels, seen(&plain, ImageFormat::Jpeg).unwrap().0);
    }
    assert_eq!(jpeg(&plain).unwrap(), plain);
}

#[test]
fn an_upright_photo_or_an_odd_exif_leaves_no_exif_at_all() {
    let plain = picture(ImageFormat::Jpeg);
    for odd in [
        &exif(1, true)[..],
        &exif(9, true),
        &exif(6, true)[..20],
        b"",
        b"II",
        b"MM\0*\xff\xff\xff\xff",
    ] {
        let segment = segment(0xe1, &[b"Exif\0\0", odd].concat());
        let sent = [&plain[..2], &segment, &plain[2..]].concat();
        assert_eq!(jpeg(&sent).unwrap(), plain);
    }
}

#[test]
fn every_scan_of_a_photo_passes_untouched() {
    let scan = |data: &[u8]| [&segment(0xda, &[1, 1, 0, 0, 63, 0]), data].concat();
    let photo = [
        &[0xff, 0xd8][..],
        &segment(0xdb, &[1; 65]),
        // Pixels can hold 0xff only before a zero, a restart or more 0xff.
        &scan(b"\x12\xff\0\x34\xff\xd0\x56\xff\xd7\xff\0"),
        &segment(0xc4, &[2; 20]),
        &scan(b"\x78\xff\0"),
        &[0xff, 0xd9],
    ]
    .concat();
    assert_eq!(jpeg(&photo).unwrap(), photo);
    // A note between two scans, and bytes that belong to nothing.
    let at = photo.len() - 2 - scan(b"\x78\xff\0").len();
    let odd = [
        &photo[..at],
        &segment(0xfe, PLACE),
        b"\0\0\xff",
        &photo[at..],
    ]
    .concat();
    assert_eq!(jpeg(&odd).unwrap(), photo);
}

/// The sizes and kinds of chunks, and the sums that the format asks for.
fn chunk(kind: &[u8; 4], body: &[u8]) -> Vec<u8> {
    let sum = crc(kind.iter().chain(body)).to_be_bytes();
    [&(body.len() as u32).to_be_bytes()[..], kind, body, &sum].concat()
}

#[test]
fn a_png_keeps_what_it_needs_to_look_the_same() {
    let plain = picture(ImageFormat::Png);
    // The signature and the header are 33 bytes, the end is 12.
    assert_eq!(chunk(b"IEND", b""), plain[plain.len() - 12..]);
    let (head, body) = plain.split_at(33);
    let gamma = chunk(b"gAMA", &45455u32.to_be_bytes());
    let density = chunk(b"pHYs", b"\0\0\x0b\x13\0\0\x0b\x13\x01");
    let sent = [
        head,
        &gamma,
        &chunk(b"tEXt", &[b"Comment\0", PLACE].concat()),
        &chunk(b"zTXt", &[b"Comment\0\0", PLACE].concat()),
        &chunk(b"iTXt", &[b"XML:com.adobe.xmp\0\0\0\0\0", PLACE].concat()),
        &chunk(b"eXIf", &exif(6, false)),
        &chunk(b"tIME", b"\x07\xea\x0c\x18\x0c\0\0"),
        &chunk(b"caBX", PLACE),
        &density,
        body,
        PLACE,
    ]
    .concat();
    let turn = chunk(b"eXIf", &TURN_6[10..]);
    let kept = png(&sent).unwrap();
    assert_eq!(kept, [head, &gamma, &turn, &density, body].concat());
    assert_eq!(png(&kept).unwrap(), kept);
    let (pixels, turn) = seen(&kept, ImageFormat::Png).unwrap();
    assert_eq!(turn, Orientation::Rotate90);
    assert_eq!(pixels, seen(&plain, ImageFormat::Png).unwrap().0);
    for shown in [
        b"PLTE", b"tRNS", b"gAMA", b"cHRM", b"sRGB", b"iCCP", b"cICP", b"mDCV", b"mDCv", b"cLLI",
        b"cLLi", b"sBIT", b"bKGD", b"pHYs", b"acTL", b"fcTL", b"fdAT",
    ] {
        let sent = [head, &chunk(shown, PLACE), body].concat();
        assert!(png(&sent).unwrap() == sent, "{shown:?}");
    }
    // Without a turn there is no Exif, and a wrong sum stays wrong.
    let upright = [head, &chunk(b"eXIf", &exif(1, true)), body].concat();
    assert_eq!(png(&upright).unwrap(), plain);
    let mut damaged = plain.clone();
    damaged[40] ^= 1;
    assert_eq!(png(&damaged).unwrap(), damaged);
}

/// Servers accepted such pictures before. Cleaning may not refuse them now.
#[test]
fn whatever_the_decoder_accepts_cut_short_it_still_accepts_when_cleaned() {
    type Clean = fn(&[u8]) -> Option<Vec<u8>>;
    for (format, clean) in [(ImageFormat::Jpeg, jpeg as Clean), (ImageFormat::Png, png)] {
        let whole = picture(format);
        let mut accepted = 0;
        for cut in 0..=whole.len() {
            let part = &whole[..cut];
            let kept = clean(part);
            assert_eq!(
                kept.is_some(),
                cut >= if format == ImageFormat::Png { 8 } else { 2 }
            );
            let Some(kept) = kept else { continue };
            assert_eq!(clean(&kept).unwrap(), kept, "{cut}");
            if let Some(before) = seen(part, format) {
                assert_eq!(seen(&kept, format), Some(before), "{cut}");
                accepted += 1;
            }
        }
        assert!(accepted > 1, "{format:?}");
    }
    assert!(jpeg(&picture(ImageFormat::Png)).is_none());
    assert!(png(&picture(ImageFormat::Jpeg)).is_none());
}

fn boxed(kind: &[u8; 4], parts: &[&[u8]]) -> Vec<u8> {
    let body = parts.concat();
    [&(body.len() as u32 + 8).to_be_bytes()[..], kind, &body].concat()
}

/// The same box with its size in the long form.
fn long(kind: &[u8; 4], body: &[u8]) -> Vec<u8> {
    let size = (body.len() as u64 + 16).to_be_bytes();
    [b"\0\0\0\x01", &kind[..], &size, body].concat()
}

/// A film with its place in every box that no player needs, or with empty
/// space there.
fn film(notes: bool) -> Vec<u8> {
    let note = |kind: &[u8; 4]| {
        let body = [PLACE, &boxed(b"moov", &[PLACE]), PLACE].concat();
        if notes {
            boxed(kind, &[&body])
        } else {
            boxed(b"free", &[&vec![0; body.len()]])
        }
    };
    let used = |kinds: &[&[u8; 4]]| {
        let one = |kind: &&[u8; 4]| boxed(kind, &[PLACE]);
        kinds.iter().flat_map(one).collect::<Vec<u8>>()
    };
    let media = boxed(
        b"mdia",
        &[
            &used(&[b"mdhd", b"hdlr", b"elng"]),
            &note(b"udta"),
            // Deeper down, a box of that name belongs to the pixels or the sound.
            &boxed(
                b"minf",
                &[&boxed(b"meta", &[b"kept"]), &boxed(b"udta", &[b"kept"])],
            ),
            &note(b"meta"),
        ],
    );
    let track = |last: &[u8]| {
        boxed(
            b"trak",
            &[
                &boxed(b"tkhd", &[&[3; 84]]),
                &used(&[b"tapt", b"edts", b"tref", b"trgr"]),
                &note(b"udta"),
                &media,
                &note(b"meta"),
                &note(b"uuid"),
                &note(b"gsen"),
                last,
            ],
        )
    };
    let fragment = boxed(
        b"moof",
        &[
            &used(&[b"mfhd"]),
            &note(b"meta"),
            &boxed(
                b"traf",
                &[
                    &used(&[b"tfhd", b"tfdt", b"trun", b"sbgp", b"sgpd"]),
                    &note(b"udta"),
                    &used(&[b"subs", b"saiz", b"saio"]),
                    &note(b"meta"),
                ],
            ),
            &note(b"udta"),
        ],
    );
    [
        boxed(b"ftyp", &[b"isom\0\0\x02\0isommp41"]),
        used(&[b"wide", b"styp", b"sidx", b"ssix", b"mfra"]),
        fragment,
        note(b"free"),
        note(b"uuid"),
        note(b"frea"),
        long(b"mdat", b"pixels and sound, and by chance moov mvhd udta"),
        boxed(
            b"moov",
            &[
                &boxed(b"mvhd", &[&[5; 100]]),
                &used(&[b"mvex", b"iods"]),
                &note(b"meta"),
                &note(b"gps0"),
                &track(b"\0\0\0\0"),
                &note(b"udta"),
                &track(b""),
                &note(b"skip"),
                &boxed(b"udta", &[]).as_slice()[..4],
                if notes { b"udta" } else { b"free" },
            ],
        ),
        note(b"meta"),
        note(b"udta"),
        // The last box may leave its size open.
        [b"\0\0\0\0mdat", PLACE].concat(),
    ]
    .concat()
}

/// The least that counts as a film: a header and samples.
fn small_film() -> Vec<u8> {
    [
        boxed(b"mdat", &[b"x"]),
        boxed(b"moov", &[&boxed(b"mvhd", &[&[5; 100]])]),
    ]
    .concat()
}

fn cleaned(container: Container, file: &[u8], step: usize) -> Result<Vec<u8>, GroupError> {
    let mut cleaner = Cleaner::new(container, file.len() as u32);
    let mut out = vec![];
    // The first chunk of a real file is never this short.
    let (first, rest) = file.split_at(file.len().min(8));
    cleaner.push(first, &mut out)?;
    for part in rest.chunks(step) {
        cleaner.push(part, &mut out)?;
    }
    cleaner.finish()?;
    Ok(out)
}

#[test]
fn a_video_loses_its_notes_and_every_byte_stays_where_it_was() {
    let sent = film(true);
    let expected = film(false);
    assert_eq!(sent.len(), expected.len());
    for step in [1, 2, 3, 5, 7, 8, 13, 64, 4096] {
        for container in [Container::Mp4, Container::Mov] {
            assert!(
                cleaned(container, &sent, step).unwrap() == expected,
                "{step}"
            );
        }
    }
    assert!(cleaned(Container::Mp4, &expected, 4096).unwrap() == expected);
}

/// GStreamer can finish a film that way, and then calls the old header hoov.
#[test]
fn a_header_left_between_the_samples_becomes_empty() {
    for (kind, version) in [(b"moov", 108), (b"hoov", 120)] {
        let film = |place: &[u8], cut: usize| {
            let header = boxed(kind, &[&boxed(b"mvhd", &[&vec![0; version - 8]]), place]);
            let samples = [b"pixels", &header[..header.len() - cut], b"sound"].concat();
            [
                boxed(b"ftyp", &[]),
                boxed(b"mdat", &[&samples]),
                small_film(),
            ]
            .concat()
        };
        for step in [1, 2, 3, 5, 7, 8, 13, 64, 4096] {
            let kept = cleaned(Container::Mp4, &film(PLACE, 0), step).unwrap();
            assert_eq!(kept, film(&[0; PLACE.len()], 0), "{step}");
        }
        // One that is longer than what it is in ends with it.
        let kept = cleaned(Container::Mp4, &film(PLACE, 9), 4096).unwrap();
        assert!(!holds(&kept, b"sound") && kept.ends_with(&small_film()));
    }
}

/// A WebM element with its size in this many bytes.
fn element(id: &[u8], width: usize, body: &[u8]) -> Vec<u8> {
    let size = (body.len() as u64 | 1 << (7 * width)).to_be_bytes();
    [id, &size[8 - width..], body].concat()
}

/// A recording with its place in tags, attachments and empty space, or with
/// nothing there.
fn webm(notes: bool) -> Vec<u8> {
    const TAGS: &[u8] = b"\x12\x54\xc3\x67";
    const FILES: &[u8] = b"\x19\x41\xa4\x69";
    const EMPTY: &[u8] = b"\xec";
    const CLUSTER: &[u8] = b"\x1f\x43\xb6\x75";
    let note = |id: &[u8], width: usize| {
        if notes {
            return element(id, width, PLACE);
        }
        // The same length with a shorter id, so with more bytes for the size.
        let head = id.len() + width;
        let width = (head - 1).min(8);
        element(EMPTY, width, &vec![0; head - 1 - width + PLACE.len()])
    };
    let open = |id: &[u8]| [id, b"\x01\xff\xff\xff\xff\xff\xff\xff"].concat();
    [
        element(b"\x1a\x45\xdf\xa3", 1, b"\x42\x82\x84webm"),
        open(b"\x18\x53\x80\x67"),
        element(b"\x11\x4d\x9b\x74", 8, b"where the others are"),
        note(EMPTY, 1),
        note(EMPTY, 8),
        element(b"\x15\x49\xa9\x66", 1, b"\x44\x89\x84\0\0\0\0"),
        (1..=8).flat_map(|width| note(TAGS, width)).collect(),
        element(b"\x16\x54\xae\x6b", 2, b"tracks"),
        open(CLUSTER),
        element(b"\xe7", 1, b"\0"),
        // Pixels and sound can look like anything.
        element(b"\xa3", 4, &element(TAGS, 1, PLACE)),
        element(b"\xa3", 1, b""),
        note(FILES, 3),
        element(CLUSTER, 2, &element(b"\xa0", 1, b"\xa1\x81\xec")),
        note(TAGS, 4),
        element(b"\xa3", 1, b"x"),
    ]
    .concat()
}

#[test]
fn a_webm_loses_its_tags_and_every_byte_stays_where_it_was() {
    let sent = webm(true);
    let expected = webm(false);
    assert_eq!(sent.len(), expected.len());
    for step in [1, 2, 3, 5, 7, 8, 13, 64, 4096] {
        assert!(
            cleaned(Container::WebM, &sent, step).unwrap() == expected,
            "{step}"
        );
    }
    assert!(cleaned(Container::WebM, &expected, 4096).unwrap() == expected);
    // A recording that was cut off still plays. Only a head can be left over.
    for cut in 8..sent.len() {
        let kept = cleaned(Container::WebM, &sent[..cut], 5).unwrap();
        let sure = cut.saturating_sub(11);
        assert!(kept[..sure] == expected[..sure], "{cut}");
        assert!(kept.len() == cut && kept[sure..].len() < 12, "{cut}");
    }
}

/// Whatever cannot be followed passes. Nobody can play it anyway.
#[test]
fn an_odd_webm_is_left_alone() {
    let head = b"\x1a\x45\xdf\xa3\x80";
    for odd in [&[0; 40][..], &[0xff; 40], &[8; 40], b"no element at all"] {
        let file = [head, odd].concat();
        assert_eq!(cleaned(Container::WebM, &file, 3).unwrap(), file);
    }
}

/// The first says that it has a long size and the second leaves it open.
#[test]
fn a_webm_with_an_odd_size_is_empty_from_there_and_stays_the_same_when_cleaned_again() {
    for size in [
        &b"\0\x55\xff\xff\xff\xff\xff\xff\xff"[..],
        b"\x01\xff\xff\xff\xff\xff\xff\xff",
    ] {
        for id in [&b"\x12\x54\xc3\x67"[..], b"\xec"] {
            let sent = [b"\x1a\x45\xdf\xa3\x80", id, size, PLACE].concat();
            let once = cleaned(Container::WebM, &sent, 4096).unwrap();
            assert!(once.len() == sent.len() && once.ends_with(&[0; PLACE.len()]));
            assert_eq!(cleaned(Container::WebM, &once, 4096).unwrap(), once);
        }
    }
}

#[test]
fn a_video_starts_with_what_its_ending_says() {
    let webm = b"\x1a\x45\xdf\xa3 anything";
    for first in [
        b"ftyp", b"moov", b"mdat", b"wide", b"free", b"skip", b"udta", b"FTYP",
    ] {
        let file = [boxed(first, &[]), small_film()].concat();
        let fits = |container| cleaned(container, &file, 9).is_ok();
        assert!(!fits(Container::WebM));
        assert_eq!(fits(Container::Mp4), first == b"ftyp");
        assert_eq!(
            fits(Container::Mov),
            !matches!(first, b"skip" | b"udta" | b"FTYP")
        );
    }
    assert_eq!(cleaned(Container::WebM, webm, 4).unwrap(), webm);
    for container in [Container::Mp4, Container::Mov] {
        assert!(cleaned(container, webm, 4).is_err());
    }
    for short in [&b""[..], b"\x1a\x45\xdf", b"\0\0\0\x08fty"] {
        for container in [Container::WebM, Container::Mp4, Container::Mov] {
            assert!(cleaned(container, short, 9).is_err());
        }
    }
}

#[test]
fn a_broken_video_is_refused_and_odd_ends_are_not() {
    let kind = boxed(b"ftyp", &[b"isom"]);
    let check = |parts: &[&[u8]]| {
        let file = [&kind, &parts.concat()[..]].concat();
        let whole = cleaned(Container::Mp4, &file, 4096);
        assert_eq!(whole, cleaned(Container::Mp4, &file, 1));
        whole.map(|out| assert_eq!(out, file)).is_ok()
    };
    let mdat = boxed(b"mdat", &[b"x"]);
    let track = boxed(b"trak", &[&boxed(b"tkhd", &[b"x"])]);
    let moov = boxed(b"moov", &[&boxed(b"mvhd", &[]), &track]);
    let film = [&mdat[..], &moov].concat();
    assert!(check(&[&film]));
    assert!(check(&[&moov, &mdat]));
    assert!(check(&[&film, b"\0\0\0"]));
    assert!(check(&[&film, &[0; 7]]));
    // No header, no samples, or a film that is cut off.
    assert!(!check(&[]));
    assert!(!check(&[&mdat]));
    assert!(!check(&[&moov]));
    assert!(!check(&[&mdat, &boxed(b"moov", &[&track])]));
    assert!(!check(&[&mdat, &boxed(b"moof", &[&moov])]));
    // Neither counts at a place where no player looks for it.
    assert!(!check(&[&mdat, &boxed(b"mvhd", &[])]));
    assert!(!check(&[&boxed(b"moov", &[&boxed(b"mvhd", &[]), &mdat])]));
    for cut in 1..film.len() {
        assert!(!check(&[&film[..cut]]), "{cut}");
    }
    // A box that is larger than what it is in, or smaller than its own head.
    let sized = |size: u32, kind: &[u8; 4]| [&size.to_be_bytes()[..], kind, b"12345678"].concat();
    for size in [2, 7, 17, u32::MAX] {
        assert!(!check(&[&film, &sized(size, b"mdat")]), "{size}");
        for kind in [b"trak", b"mvhd"] {
            let odd = boxed(b"moov", &[&sized(size, kind)]);
            assert!(!check(&[&film, &odd]), "{size}");
            assert!(!check(&[&odd, &film]), "{size}");
        }
    }
    for size in [0, 15, 17, u64::MAX] {
        let odd = [b"\0\0\0\x01mdat", &size.to_be_bytes()[..]].concat();
        assert!(!check(&[&film, &odd]), "{size}");
    }
    assert!(check(&[&film, &long(b"mdat", b"")]));
}

/// Emptying what follows would take the samples along.
#[test]
fn odd_bytes_between_the_header_and_the_samples_are_refused() {
    let film = |between: &[u8]| {
        let [mdat, moov] = [0..9, 9..small_film().len()].map(|part| small_film()[part].to_vec());
        let file = [&boxed(b"ftyp", &[])[..], &moov, between, &mdat].concat();
        cleaned(Container::Mp4, &file, 4096)
    };
    assert!(film(b"").is_ok());
    assert!(film(&boxed(b"free", &[PLACE])).is_ok());
    for odd in [
        &[0; 4][..],
        &[0; 8],
        &[0; 4096],
        b"\0\0\0\0free",
        b"\0\0\0\x04wide",
        b"\0\0\x10\0uuid",
        PLACE,
    ] {
        assert_eq!(film(odd), Err(GroupError::Invalid), "{odd:?}");
    }
}

/// Old QuickTime programs could pack it, with the place in it.
#[test]
fn a_film_with_a_packed_header_is_refused() {
    let packed = boxed(
        b"cmov",
        &[&boxed(b"dcom", &[b"zlib"]), &boxed(b"cmvd", &[PLACE])],
    );
    let file = [boxed(b"mdat", &[b"x"]), boxed(b"moov", &[&packed])].concat();
    assert_eq!(
        cleaned(Container::Mov, &file, 4096),
        Err(GroupError::Invalid)
    );
}

/// Dash cams and action cameras note there where they were.
#[test]
fn what_follows_the_film_and_is_no_box_becomes_empty_space() {
    let kind = boxed(b"ftyp", &[b"isom"]);
    let film = [&kind[..], &small_film()].concat();
    let empty = |size: usize| [&b"\0\0\0\0free"[..], &vec![0; size - 8]].concat();
    let long = [b"\0\0\0\x01note\xff", PLACE].concat();
    // The long size of a box can be cut off by the end of what it is in.
    let cut = (8..=16).map(|size| &long[..size]);
    for behind in cut.chain([PLACE, &long, b"\0\0\0\x07note 52N 5E"]) {
        let sent = [&film[..], behind].concat();
        let expected = [film.clone(), empty(behind.len())].concat();
        for step in [1, 4096] {
            assert_eq!(cleaned(Container::Mov, &sent, step).unwrap(), expected);
        }
        assert_eq!(cleaned(Container::Mov, &expected, 5).unwrap(), expected);
        // Before the film or inside it, it shows that the file is broken.
        for broken in [
            [&kind[..], behind, &film].concat(),
            [&kind[..], &boxed(b"moov", &[behind]), &film].concat(),
        ] {
            assert!(cleaned(Container::Mov, &broken, 4096).is_err());
        }
    }
    // Zeros are a box of no kind, and less than eight bytes are none.
    for (behind, left) in [(&[0; 40][..], empty(40)), (b"52N 5E", vec![0; 6])] {
        let sent = [&film[..], behind].concat();
        let kept = cleaned(Container::Mov, &sent, 4096).unwrap();
        assert_eq!(kept, [film.clone(), left].concat());
    }
}
