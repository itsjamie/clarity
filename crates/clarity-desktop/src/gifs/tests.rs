use std::{
    io::{Cursor, Read as _, Write as _},
    net::TcpListener,
    sync::{
        Arc,
        mpsc::{Receiver, channel, sync_channel},
    },
    time::{Duration, Instant},
};

use clarity_protocol::{ApiError, ErrorCode};
use egui::{ColorImage, Pos2, accesskit::Role, pos2};
use image::{
    Delay, Frame, ImageEncoder as _, Rgba, RgbaImage,
    codecs::{gif::GifEncoder, webp::WebPEncoder},
};

use super::{fetch::Failure, film::Picture, *};
use crate::ui::testing::Bench;

const RED: Color32 = Color32::from_rgb(255, 0, 0);
const BLUE: Color32 = Color32::from_rgb(0, 0, 255);

fn plain(color: Color32, width: u32, height: u32) -> RgbaImage {
    RgbaImage::from_pixel(width, height, Rgba(color.to_array()))
}

/// A GIF with one picture of each color.
fn gif(colors: &[Color32], [width, height]: [u32; 2], lasts: u32) -> Vec<u8> {
    let mut bytes = vec![];
    let mut file = GifEncoder::new(&mut bytes);
    for color in colors {
        let delay = Delay::from_numer_denom_ms(lasts, 1);
        let frame = Frame::from_parts(plain(*color, width, height), 0, 0, delay);
        file.encode_frame(frame).expect("a picture");
    }
    drop(file);
    bytes
}

/// The same as a WebP. Nothing here can write one that moves, so this puts the parts together.
fn webp(colors: &[Color32], [width, height]: [u32; 2], lasts: u32) -> Vec<u8> {
    let long = |number: u32| number.to_le_bytes();
    let part = |name: &[u8], content: &[u8]| {
        let mut part = [name, &long(content.len() as u32), content].concat();
        part.resize(part.len().next_multiple_of(2), 0);
        part
    };
    let sides = [&long(width - 1)[..3], &long(height - 1)[..3]].concat();
    let mut parts = part(b"VP8X", &[&[2, 0, 0, 0][..], &sides].concat());
    parts.extend(part(b"ANIM", &[0; 6]));
    for color in colors {
        let mut one = vec![];
        let picture = plain(*color, width, height);
        WebPEncoder::new_lossless(&mut one)
            .write_image(&picture, width, height, image::ExtendedColorType::Rgba8)
            .expect("a picture");
        let head = [&[0; 6][..], &sides, &long(lasts)[..3], &[0]].concat();
        parts.extend(part(b"ANMF", &[&head, &one[12..]].concat()));
    }
    part(b"RIFF", &[b"WEBP", &parts[..]].concat())
}

/// The next picture of a film, or None at its end.
fn next(film: &Film) -> Option<Picture> {
    let begun = Instant::now();
    loop {
        match film.next() {
            Next::Picture(picture) => return Some(picture),
            Next::Over => return None,
            Next::Later => std::thread::sleep(Duration::from_millis(1)),
        }
        assert!(begun.elapsed().as_secs() < 20, "it never comes");
    }
}

fn open(bytes: Vec<u8>) -> Option<Film> {
    Film::open(bytes.into(), vec2(100.0, 100.0), || {})
}

// Films

#[test]
fn a_film_shows_its_pictures_in_turn_without_an_end() {
    for file in [gif, webp] {
        let film = open(file(&[RED, BLUE], [30, 20], 50)).expect("a film");
        assert_eq!(film.area, 600);
        for color in [RED, BLUE, RED, BLUE, RED] {
            let picture = next(&film).expect("a picture");
            assert_eq!(picture.image.size, [30, 20]);
            assert_eq!(picture.image.pixels[0], color);
            assert!(picture.lasts >= 0.05);
        }
    }
}

#[test]
fn a_film_that_names_no_time_moves_ten_times_a_second() {
    for file in [gif, webp] {
        let film = open(file(&[RED, BLUE], [4, 4], 0)).expect("a film");
        assert!(next(&film).expect("a picture").lasts >= 0.1);
    }
}

#[test]
fn a_single_picture_is_over_after_that() {
    let mut still = vec![];
    WebPEncoder::new_lossless(&mut still)
        .write_image(&plain(RED, 6, 4), 6, 4, image::ExtendedColorType::Rgba8)
        .expect("a picture");
    for file in [gif(&[RED], [6, 4], 50), still] {
        let film = open(file).expect("a film");
        assert_eq!(next(&film).expect("a picture").image.size, [6, 4]);
        assert!(next(&film).is_none());
    }
}

#[test]
fn a_picture_much_larger_than_its_place_is_shrunk() {
    let film = open(gif(&[RED], [450, 400], 50)).expect("a film");
    assert_eq!(film.area, 180_000);
    // Never below its place, which is 100 wide and high here.
    assert_eq!(next(&film).expect("a picture").image.size, [112, 100]);
    // But not every graphics card takes the longest ones.
    let film = open(gif(&[RED], [9000, 40], 50)).expect("a film");
    assert_eq!(next(&film).expect("a picture").image.size, [1800, 8]);
}

#[test]
fn a_file_that_breaks_off_plays_as_far_as_it_goes() {
    let whole = gif(&[RED, BLUE, RED], [60, 60], 50);
    let film = open(whole[..whole.len() - 12].into()).expect("a film");
    for color in [RED, BLUE, RED, BLUE] {
        let picture = next(&film).expect("a picture");
        assert_eq!(picture.image.pixels[0], color);
    }
    for file in [gif, webp] {
        let file = file(&[RED, BLUE], [60, 60], 50);
        let film = open(file[..40].into()).expect("the size is there");
        assert!(next(&film).is_none());
    }
}

#[test]
fn nothing_else_is_opened_whatever_it_claims() {
    let mut huge = gif(&[RED, BLUE], [4, 4], 50);
    huge[6..10].copy_from_slice(&[0xff; 4]);
    let mut flat = gif(&[RED], [4, 4], 50);
    flat[6..8].copy_from_slice(&[0; 2]);
    let mut wide = webp(&[RED], [4, 4], 50);
    wide[24..30].copy_from_slice(&[0xff; 6]);
    for bytes in [
        huge,
        flat,
        wide,
        vec![],
        b"GIF89a".to_vec(),
        b"RIFF\x24\0\0\0WEBPVP8 ".to_vec(),
        b"\x89PNG\r\n\x1a\n with something behind it".to_vec(),
        b"<html>a page of an error, and not a picture</html>".to_vec(),
    ] {
        assert!(open(bytes.clone()).is_none(), "{bytes:?}");
    }
}

#[test]
fn a_picture_in_a_webp_that_claims_more_than_the_whole_ends_it() {
    // A lossy picture says its size in the bytes 6 to 9.
    let lossy = |side: u8| {
        let picture = [0x10, 0, 0, 0x9d, 0x01, 0x2a, side, 0x3f, 4, 0, 0, 0];
        let mut file = webp(&[], [4, 4], 50);
        let head = [&[0; 6][..], &[3, 0, 0, 3, 0, 0, 50, 0, 0, 0]].concat();
        file.extend(b"ANMF\x24\0\0\0");
        file.extend(head);
        file.extend(b"VP8 \x0c\0\0\0");
        file.extend(picture);
        let length = file.len() as u32 - 8;
        file[4..8].copy_from_slice(&length.to_le_bytes());
        file
    };
    let film = open(lossy(0xff)).expect("the whole is small");
    assert!(next(&film).is_none());
}

#[test]
fn a_picture_in_a_webp_cannot_hide_that_it_claims_more_than_the_whole() {
    let part = |name: &[u8], length: usize, content: &[u8]| {
        [name, &(length as u32).to_le_bytes(), content].concat()
    };
    let frame = |pictures: &[Vec<u8>]| {
        let head = [0, 0, 0, 0, 0, 0, 3, 0, 0, 3, 0, 0, 50, 0, 0, 0];
        let content = [&head[..], &pictures.concat()].concat();
        part(b"ANMF", content.len(), &content)
    };
    // A lossy picture of 16383 on 16383 by its own words.
    let huge = [0x10, 0, 0, 0x9d, 0x01, 0x2a, 0xff, 0x3f, 0xff, 0x3f, 0, 0];
    let whole = webp(&[RED, BLUE], [4, 4], 50);
    let [first, second] = [RED, BLUE].map(|color| {
        let one = webp(&[color], [4, 4], 50);
        one[12 + 18 + 14..].to_vec()
    });
    assert_eq!(whole[44..], [first.clone(), second.clone()].concat());
    let padded = |mut frame: Vec<u8>, behind: &[u8]| {
        frame.extend(behind);
        let length = frame.len() as u32 - 8;
        frame[4..8].copy_from_slice(&length.to_le_bytes());
        frame
    };
    for (what, frames) in [
        // The decoder goes on behind the frame, whatever a part of it claims.
        (
            "a part without an end",
            [
                padded(first.clone(), &part(b"JUNK", 0xffff_fff0, &[])),
                frame(&[part(b"VP8 ", 12, &huge)]),
            ],
        ),
        // And takes what follows after transparency for the picture.
        (
            "another name",
            [
                first.clone(),
                frame(&[part(b"ALPH", 2, &[0; 2]), part(b"JUNK", 12, &huge)]),
            ],
        ),
        (
            "an odd length",
            [
                padded(first.clone(), &[0]),
                frame(&[part(b"VP8 ", 12, &huge)]),
            ],
        ),
    ] {
        let mut file = [&whole[..44], &frames.concat()].concat();
        let length = file.len() as u32 - 8;
        file[4..8].copy_from_slice(&length.to_le_bytes());
        let film = open(file).expect("the whole is small");
        assert!(next(&film).is_none(), "{what}");
    }
}

#[test]
fn a_film_that_nobody_watches_reads_two_pictures_and_ends_with_its_place() {
    let (wake, woken) = channel();
    let bytes: Arc<[u8]> = gif(&[RED, BLUE], [4, 4], 50).into();
    let film = Film::open(bytes.clone(), Vec2::splat(4.0), move || {
        let _ = wake.send(());
    });
    let film = film.expect("a film");
    // The first look says that somebody waits.
    if matches!(film.next(), Next::Later) {
        woken.recv_timeout(Duration::from_secs(20)).expect("a call");
    }
    std::thread::sleep(Duration::from_millis(50));
    assert!(woken.try_recv().is_err(), "nobody asked for more");
    drop(film);
    // The thread had its own copies.
    let begun = Instant::now();
    while Arc::strong_count(&bytes) > 1 {
        assert!(begun.elapsed().as_secs() < 20, "the thread goes on");
        std::thread::sleep(Duration::from_millis(1));
    }
}

// What one place shows

fn frame(ctx: &Context, time: f64) {
    let input = egui::RawInput {
        time: Some(time),
        ..Default::default()
    };
    let mut output = ctx.run_ui(input, |_| {});
    output.textures_delta.clear();
}

fn picture(lasts: f64) -> Picture {
    let image = ColorImage::filled([2, 2], RED);
    Picture { image, lasts }
}

fn state(shown: &Shown) -> &'static str {
    match shown {
        Shown::Empty => "empty",
        Shown::Opening { before: None, .. } => "opening",
        Shown::Opening { .. } => "opening again",
        Shown::Running { .. } => "running",
        Shown::Resting(_) => "resting",
        Shown::Whole(_) => "whole",
    }
}

#[test]
fn a_place_goes_on_only_while_it_moves_and_when_it_is_time() {
    let ctx = Context::default();
    let (send, pictures) = sync_channel(8);
    let mut shown = Shown::default();
    shown.begin(Film::of(pictures, 4), Of::File, true);
    frame(&ctx, 1.0);
    assert!(shown.turn(true, &ctx).is_none());
    assert_eq!(state(&shown), "opening");
    send.send(picture(0.1)).unwrap();
    shown.turn(true, &ctx);
    assert_eq!(state(&shown), "running");
    let due = |shown: &Shown| match shown {
        Shown::Running { due, .. } => (due * 1000.0).round(),
        _ => panic!("{}", state(shown)),
    };
    for _ in 0..3 {
        send.send(picture(0.1)).unwrap();
    }
    for (at, moves, next) in [
        (1.05, true, 1100.0),
        (1.09, true, 1200.0),
        // It stands, and then goes on from where it was without catching up.
        (9.0, false, 1200.0),
        (9.0, true, 9000.0),
        (9.0, true, 9100.0),
    ] {
        frame(&ctx, at);
        shown.turn(moves, &ctx);
        assert_eq!(due(&shown), next, "at {at}");
    }
    // The next one is late, and then there is none.
    frame(&ctx, 9.2);
    shown.turn(true, &ctx);
    assert_eq!(due(&shown), 9100.0);
    drop(send);
    shown.turn(true, &ctx);
    assert_eq!(state(&shown), "whole");
}

#[test]
fn a_place_keeps_its_picture_until_there_is_another_one() {
    let ctx = Context::default();
    let opened = |shown: &mut Shown, of, stays| {
        let (send, pictures) = sync_channel(1);
        shown.begin(Film::of(pictures, 4), of, stays);
        send
    };
    // A small picture first.
    let mut shown = Shown::default();
    let send = opened(&mut shown, Of::Still, true);
    send.send(picture(0.1)).unwrap();
    shown.turn(false, &ctx);
    assert_eq!(state(&shown), "resting");
    let first = shown.picture().map(|picture| picture.id());
    let send = opened(&mut shown, Of::File, true);
    shown.turn(true, &ctx);
    assert_eq!(state(&shown), "opening again");
    assert_eq!(shown.picture().map(|picture| picture.id()), first);
    // The file is broken.
    drop(send);
    assert_eq!(shown.turn(true, &ctx), Some(Of::File));
    assert_eq!(state(&shown), "resting");
    // Without room it does not stay open.
    let send = opened(&mut shown, Of::File, false);
    send.send(picture(0.1)).unwrap();
    shown.turn(true, &ctx);
    assert_eq!((state(&shown), shown.open()), ("resting", 0));
    // One that runs gives way.
    let send = opened(&mut shown, Of::File, true);
    send.send(picture(0.1)).unwrap();
    shown.turn(true, &ctx);
    assert_eq!((state(&shown), shown.open()), ("running", 4));
    shown.rest();
    assert_eq!(state(&shown), "resting");
    // A broken one that had nothing to show.
    let mut shown = Shown::default();
    drop(opened(&mut shown, Of::Still, true));
    assert_eq!(shown.turn(false, &ctx), Some(Of::Still));
    assert_eq!(state(&shown), "empty");
}

// In a conversation

struct Page {
    gifs: Gifs,
    links: Vec<GifLink>,
    plays: bool,
}

const CAT: &str = "https://media.gifsnap.com/gifs/cat.gif#90x60-Happy-cat-waves";
const DOG: &str = "https://media.gifsnap.com/gifs/dog.gif";
const PLAYING: &str = "GIF: Happy cat waves, playing";
const STOPPED: &str = "GIF: Happy cat waves, stopped";
const GONE: &str = "GIF: Happy cat waves. This GIF is gone or can't be loaded";

/// GIFs below each other in a list.
fn page(size: Vec2, links: &[&str], set: impl FnOnce(&mut Page)) -> Bench<Page> {
    let link = |link: &&str| GifLink::parse(link).expect("a link");
    let mut page = Page {
        gifs: Gifs::default(),
        links: links.iter().map(link).collect(),
        plays: true,
    };
    set(&mut page);
    Bench::sized(size, page, |ui, page| {
        let (ctx, front) = (ui.ctx().clone(), ui.input(|i| i.raw.focused));
        page.gifs.drive(&ctx, None, "", DEMO, page.plays, front);
        egui::ScrollArea::vertical().show(ui, |ui| {
            for (key, link) in page.links.iter().enumerate() {
                page.gifs.show(ui, &Palette::clarity(), key, link);
            }
        });
    })
}

/// Where the pictures are. Icons are smaller.
fn pictures(bench: &Bench<Page>) -> Vec<Rect> {
    let boxes = bench.boxes().into_iter();
    let pictures = boxes.filter(|it| it.brush.is_some() && it.rect.height() > 30.0);
    pictures.map(|it| it.rect).collect()
}

/// Draws frames until this is so.
fn until(bench: &mut Bench<Page>, so: impl Fn(&Bench<Page>) -> bool) {
    let begun = Instant::now();
    while !so(bench) {
        assert!(begun.elapsed().as_secs() < 20, "{:?}", bench.names());
        std::thread::sleep(Duration::from_millis(1));
        bench.step(vec![]);
    }
}

/// When the first place shows its next picture. None while it is not open.
fn due(bench: &Bench<Page>) -> Option<f64> {
    let store = bench.state.gifs.0.borrow();
    store.places.values().find_map(|place| match place.shown {
        Shown::Running { due, .. } => Some(due),
        _ => None,
    })
}

fn moves(bench: &mut Bench<Page>) -> bool {
    let before = due(bench);
    let begun = Instant::now();
    while due(bench) == before && begun.elapsed().as_millis() < 300 {
        std::thread::sleep(Duration::from_millis(1));
        bench.step(vec![]);
    }
    due(bench) != before
}

#[test]
fn the_place_of_a_gif_is_known_before_it_is_here() {
    let link = |size| GifLink {
        name: "a.gif".into(),
        size,
        title: String::new(),
    };
    for (own, width, place) in [
        (Some((90, 60)), 580.0, vec2(90.0, 60.0)),
        (Some((800, 300)), 580.0, vec2(400.0, 150.0)),
        (Some((800, 1200)), 580.0, vec2(200.0, 300.0)),
        (Some((800, 300)), 200.0, vec2(200.0, 75.0)),
        (Some((4096, 1)), 580.0, vec2(400.0, 44.0)),
        (Some((1, 1)), 580.0, vec2(44.0, 44.0)),
        (None, 580.0, vec2(320.0, 240.0)),
    ] {
        assert_eq!(size_of(&link(own), width), place, "{own:?}");
    }
    // Its pictures have another shape than the link says, and nothing moves.
    let mut bench = page(vec2(500.0, 600.0), &[CAT, DOG], |_| {});
    let before = [PLAYING, "GIF, playing"].map(|name| bench.get(name).rect);
    assert!(pictures(&bench).is_empty());
    let odd = gif(&[RED, BLUE], [10, 40], 50);
    bench.state.gifs.pose("cat.gif", Some(odd.clone()));
    bench.state.gifs.pose("dog.gif", Some(odd));
    until(&mut bench, |bench| pictures(bench).len() == 2);
    let after = [PLAYING, "GIF, playing"].map(|name| bench.get(name).rect);
    assert_eq!(after, before);
    for (picture, place) in pictures(&bench).iter().zip(before) {
        assert!(place.contains_rect(*picture) && picture.height() == place.height());
    }
}

#[test]
fn a_press_stops_a_gif_and_the_next_one_lets_it_go_on() {
    let film = gif(&[RED, BLUE], [90, 60], 50);
    let mut bench = page(vec2(500.0, 600.0), &[CAT, DOG], |page| {
        page.gifs.pose("cat.gif", Some(film));
    });
    until(&mut bench, |bench| due(bench).is_some());
    assert!(moves(&mut bench));
    assert_eq!(bench.get(PLAYING).role, Role::Button);
    let badge = |bench: &Bench<Page>| bench.texts().iter().any(|(text, ..)| text == "GIF");
    assert!(!badge(&bench));
    bench.click(PLAYING);
    bench.step(vec![]);
    assert!(bench.has(STOPPED) && badge(&bench) && bench.has("GIF, playing"));
    assert!(!moves(&mut bench));
    assert_eq!(pictures(&bench).len(), 1);
    for key in [egui::Key::Enter, egui::Key::Space] {
        bench.focus(STOPPED);
        bench.key(key);
        bench.step(vec![]);
        assert!(moves(&mut bench));
        // The ring lies around the picture, where it can be seen.
        let ring = bench.ring().expect("a ring");
        assert!(ring.contains_rect(bench.get(PLAYING).rect));
        bench.click(PLAYING);
        bench.step(vec![]);
    }
}

#[test]
fn a_gif_moves_only_where_somebody_can_see_it() {
    let film = gif(&[RED, BLUE], [90, 60], 50);
    let mut bench = page(vec2(500.0, 100.0), &[CAT, DOG, DOG, DOG], |page| {
        page.gifs.pose("cat.gif", Some(film));
    });
    until(&mut bench, |bench| due(bench).is_some());
    bench.in_front = false;
    bench.step(vec![]);
    assert!(!moves(&mut bench), "the window is behind another one");
    assert!(!bench.moving);
    bench.in_front = true;
    bench.step(vec![]);
    assert!(moves(&mut bench));
    // A little out of view it stands, and far away it is closed.
    bench.scroll(pos2(250.0, 50.0), 200.0);
    bench.step(vec![]);
    assert!(due(&bench).is_some() && !moves(&mut bench));
    bench.scroll(pos2(250.0, 50.0), 500.0);
    bench.step(vec![]);
    bench.step(vec![]);
    assert!(due(&bench).is_none());
    bench.scroll(pos2(250.0, 50.0), -900.0);
    until(&mut bench, |bench| due(bench).is_some());
    assert!(moves(&mut bench));
}

#[test]
fn a_gif_that_takes_another_place_does_not_blink() {
    let film = gif(&[RED, BLUE], [90, 60], 50);
    let mut bench = page(vec2(500.0, 600.0), &[CAT, DOG], |page| {
        page.gifs.pose("cat.gif", Some(film));
    });
    until(&mut bench, |bench| due(bench).is_some());
    // As when a message goes from the outbox to its page.
    bench.state.links.rotate_left(1);
    for _ in 0..3 {
        bench.step(vec![]);
        assert_eq!(pictures(&bench).len(), 1);
    }
    until(&mut bench, |bench| due(bench).is_some());
    assert!(moves(&mut bench));
}

#[test]
fn a_place_shows_the_new_gif_when_a_message_changes_from_one_to_another() {
    let [first, second] = [RED, BLUE].map(|color| gif(&[color, color], [90, 60], 50));
    let mut bench = page(vec2(500.0, 600.0), &[CAT], |page| {
        page.gifs.pose("cat.gif", Some(first));
        page.gifs.pose("dog.gif", Some(second));
    });
    until(&mut bench, |bench| due(bench).is_some());
    bench.click(PLAYING);
    bench.state.links = vec![GifLink::parse(DOG).expect("a link")];
    // Nothing of the one before stays, not even until the new one is here.
    let shown = |bench: &Bench<Page>| {
        let store = bench.state.gifs.0.borrow();
        let place = store.places.values().find(|place| place.name == "dog.gif");
        place.is_some_and(|place| matches!(place.shown, Shown::Running { .. }))
    };
    bench.step(vec![]);
    assert!(pictures(&bench).is_empty() || shown(&bench));
    until(&mut bench, shown);
    // Somebody stopped the other one.
    assert!(bench.has("GIF, playing") && moves(&mut bench));
}

#[test]
fn a_gif_that_nobody_can_see_is_not_said_to_play() {
    let mut bench = page(vec2(500.0, 100.0), &[DOG, DOG, DOG, CAT], |page| {
        page.gifs.pose("cat.gif", None);
    });
    bench.step(vec![]);
    // Nobody has asked for the last one yet, which is gone.
    let last = "GIF: Happy cat waves";
    assert!(bench.has("GIF, playing") && bench.has(last));
    bench.scroll(pos2(250.0, 50.0), 900.0);
    bench.step(vec![]);
    assert!(bench.has(GONE));
    bench.scroll(pos2(250.0, 50.0), -900.0);
    bench.step(vec![]);
    assert!(bench.has(last) && !bench.has(PLAYING));
}

#[test]
fn a_gif_waits_for_a_press_when_they_do_not_play_by_themselves() {
    let film = gif(&[RED, BLUE], [90, 60], 50);
    let still = gif(&[BLUE], [9, 6], 50);
    let mut bench = page(vec2(500.0, 600.0), &[CAT], |page| {
        page.plays = false;
        page.gifs.pose("cat.gif", Some(film));
        page.gifs
            .0
            .get_mut()
            .loads
            .pose("cat.gif", Of::Still, Some(still));
    });
    until(&mut bench, |bench| pictures(bench).len() == 1);
    // The small picture is enough for that.
    assert!(bench.has(STOPPED) && due(&bench).is_none());
    bench.click(STOPPED);
    until(&mut bench, |bench| due(bench).is_some());
    assert!(bench.has(PLAYING) && moves(&mut bench));
    // The setting reaches those that are on screen, whatever was pressed before.
    bench.click(PLAYING);
    bench.state.plays = true;
    bench.step(vec![]);
    bench.step(vec![]);
    assert!(bench.has(PLAYING) && moves(&mut bench));
    bench.state.plays = false;
    bench.step(vec![]);
    bench.step(vec![]);
    assert!(bench.has(STOPPED) && !moves(&mut bench));
    assert_eq!(pictures(&bench).len(), 1);
}

#[test]
fn a_gif_that_does_not_come_says_so_in_its_place() {
    let mut bench = page(vec2(500.0, 600.0), &[CAT, DOG], |page| {
        page.gifs.pose("cat.gif", None);
        // It breaks off.
        let film = gif(&[RED, BLUE], [90, 60], 50);
        page.gifs.pose("dog.gif", Some(film[..40].into()));
    });
    let place = bench.get(GONE).rect;
    assert_eq!(place.size(), vec2(90.0, 60.0));
    let whole = "GIF. This GIF is gone or can't be loaded";
    until(&mut bench, |bench| bench.has(whole));
    // The larger one has room for the words.
    let words = bench.texts();
    let words: Vec<_> = words.iter().map(|(text, ..)| text.as_str()).collect();
    assert_eq!(words, ["This GIF is gone or can't be loaded", "Try again"]);
    bench.assert_no_id_clash();
    bench.assert_all_named();
    let again: Vec<Pos2> = bench
        .seen()
        .filter(|seen| seen.name == "Try again" && seen.control)
        .map(|seen| seen.rect.center())
        .collect();
    let [small, _] = again[..] else {
        panic!("{:?}", bench.names())
    };
    assert!(place.contains(small));
    bench.click_at(small);
    bench.step(vec![]);
    assert!(bench.has(PLAYING), "it waits again");
    assert_eq!(bench.get(PLAYING).rect, place);
}

#[test]
fn a_slow_gif_gets_a_sign() {
    let mut bench = page(vec2(500.0, 600.0), &[CAT], |_| {});
    let sign = |bench: &Bench<Page>| bench.boxes().iter().any(|it| it.brush.is_some());
    bench.wait(0.3);
    assert!(!sign(&bench));
    bench.wait(0.3);
    assert!(sign(&bench));
}

#[test]
fn there_is_an_end_to_how_much_is_open() {
    let side = 1500;
    let films: Vec<_> = (0..8).map(|n| format!("film{n}.gif")).collect();
    let film = gif(&[RED, BLUE], [side, side], 50);
    let links: Vec<_> = films
        .iter()
        .map(|name| format!("https://media.gifsnap.com/gifs/{name}#90x60"))
        .collect();
    let links: Vec<_> = links.iter().map(String::as_str).collect();
    let mut bench = page(vec2(500.0, 600.0), &links, |page| {
        for name in &films {
            page.gifs.pose(name, Some(film.clone()));
        }
    });
    // All of them show something, and as many as there is room for move.
    until(&mut bench, |bench| pictures(bench).len() == films.len());
    let open = |bench: &Bench<Page>| {
        let store = bench.state.gifs.0.borrow();
        let running = |place: &&Place| matches!(place.shown, Shown::Running { .. });
        store.places.values().filter(running).count()
    };
    let most = OPEN / (side * side) as usize;
    until(&mut bench, |bench| open(bench) == most);
    // One that was stopped gives way to one that wants to move.
    bench.click_at(pos2(20.0, 20.0));
    until(&mut bench, |bench| {
        let store = bench.state.gifs.0.borrow();
        let running = |place: &&Place| place.moved && matches!(place.shown, Shown::Running { .. });
        store.places.values().filter(running).count() == most
    });
}

// From the server

/// Answers one request after another, each with what stands for it here. Returns the first line of
/// each request and its body.
fn server(answers: Vec<(u16, String)>) -> (Way, Receiver<(String, String)>) {
    let listener = TcpListener::bind("127.0.0.1:0").expect("a port");
    let server = format!("http://{}", listener.local_addr().expect("an address"));
    let (send, asked) = channel();
    std::thread::spawn(move || {
        for (status, body) in answers {
            let (mut stream, _) = listener.accept().expect("a request");
            let mut request = vec![];
            let mut buffer = [0; 4096];
            let body_of = |request: &[u8]| {
                let text = String::from_utf8_lossy(request).into_owned();
                let (head, body) = text.split_once("\r\n\r\n")?;
                let length = head.lines().find_map(|line| {
                    let (name, value) = line.split_once(": ")?;
                    let length = name.eq_ignore_ascii_case("content-length");
                    length.then(|| value.parse::<usize>().ok())?
                });
                let line = head.lines().next()?.to_owned();
                (body.len() >= length.unwrap_or(0)).then(|| (line, body.to_owned()))
            };
            let request = loop {
                let read = stream.read(&mut buffer).expect("a request");
                assert!(read > 0);
                request.extend_from_slice(&buffer[..read]);
                if let Some(request) = body_of(&request) {
                    break request;
                }
            };
            let _ = send.send(request);
            let length = body.len();
            let head = format!("HTTP/1.1 {status} X\r\nContent-Length: {length}");
            let answer = format!("{head}\r\nConnection: close\r\n\r\n{body}");
            let _ = stream.write_all(answer.as_bytes());
        }
    });
    let way = Way {
        server,
        pass: "a+pass".into(),
    };
    (way, asked)
}

#[tokio::test]
async fn a_picture_comes_with_the_pass_and_a_failure_has_its_reason() {
    let error = |code| {
        let error = ApiError {
            protocol_version: 1,
            code,
            message: "No.".into(),
            request_id: None,
        };
        serde_json::to_string(&error).expect("an error")
    };
    let busy = error(ErrorCode::RateLimited);
    let (way, asked) = server(vec![
        (200, "GIF89a".into()),
        (404, error(ErrorCode::InvalidMessage)),
        (404, error(ErrorCode::MessageTooLarge)),
        (403, "{}".into()),
        (429, busy.clone()),
        (503, busy),
        (503, error(ErrorCode::Internal)),
        (500, "not even JSON".into()),
        (302, String::new()),
    ]);
    let picture = |of| way.clone().picture("cat.gif".into(), of);
    assert_eq!(picture(Of::File).await, Ok(b"GIF89a".to_vec()));
    for why in [
        Failure::Gone,
        Failure::Gone,
        Failure::Refused,
        Failure::Busy,
        Failure::Busy,
        Failure::Unavailable,
        Failure::Unavailable,
        Failure::Unavailable,
    ] {
        assert_eq!(picture(Of::Still).await, Err(why));
    }
    // Nobody is there any more.
    assert_eq!(picture(Of::File).await, Err(Failure::Unavailable));
    let lines: Vec<_> = asked.iter().map(|(line, _)| line).collect();
    let line = |kind| format!("GET /api/v1/gifs/{kind}/cat.gif?pass=a%2Bpass HTTP/1.1");
    assert_eq!(lines[..2], [line("file"), line("still")]);
}

#[tokio::test]
async fn a_gif_that_nobody_wants_any_more_is_not_loaded_to_its_end() {
    let listener = TcpListener::bind("127.0.0.1:0").expect("a port");
    let server = format!("http://{}", listener.local_addr().expect("an address"));
    let (ctx, runtime) = (Context::default(), Handle::current());
    let way = Way {
        server,
        pass: "pass".into(),
    };
    let (send, asked) = tokio::sync::oneshot::channel();
    let ended = tokio::task::spawn_blocking(move || {
        let (mut stream, _) = listener.accept().expect("a request");
        let mut buffer = [0; 4096];
        assert!(stream.read(&mut buffer).expect("a request") > 0);
        send.send(()).expect("a test");
        stream
            .set_read_timeout(Some(Duration::from_secs(20)))
            .expect("a limit");
        // The connection closes, or breaks.
        matches!(stream.read(&mut buffer), Ok(0)) || stream.write_all(&[0; 1024]).is_err()
    });
    let mut loads = Loads::default();
    loads.want("cat.gif", Of::File, true);
    loads.drive(&ctx, Some(&runtime), &way);
    asked.await.expect("a request");
    loads.drive(&ctx, Some(&runtime), &way);
    assert!(ended.await.expect("an end"));
}

#[test]
fn a_file_of_a_test_is_what_a_reader_makes_of_it() {
    // The files above are made by hand, so another reader has to take them as well.
    let file = webp(&[RED, BLUE], [6, 4], 50);
    let kind = image::guess_format(&file).expect("a kind");
    assert_eq!(kind, image::ImageFormat::WebP);
    let file = image::load(Cursor::new(file), kind).expect("a picture");
    assert_eq!((file.width(), file.height()), (6, 4));
}
