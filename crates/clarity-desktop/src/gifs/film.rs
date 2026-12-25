//! The pictures of one GIF, one after another, without an end.
//!
//! A thread reads them. It is a picture ahead and waits until that is taken. So a film that nobody
//! watches takes no time, and a long one no more memory than a short one. The thread ends with its
//! film.

use std::{
    io::Cursor,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering::SeqCst},
        mpsc::{Receiver, SyncSender, TryRecvError, sync_channel},
    },
    time::{Duration, Instant},
};

use egui::{ColorImage, Vec2};
use image::{
    AnimationDecoder as _, DynamicImage, ImageDecoder as _, Limits, RgbaImage,
    codecs::{gif::GifDecoder, webp::WebPDecoder},
    imageops,
};

/// The largest area in pixels. A file of a few bytes can claim any size.
const LARGEST: usize = 4 * 1024 * 1024;
/// Every graphics card takes a picture with this side.
const SIDE: u32 = 2048;

pub(super) struct Picture {
    pub image: ColorImage,
    /// How long it stays, in seconds.
    pub lasts: f64,
}

pub(super) enum Next {
    Picture(Picture),
    /// Not here yet. It wakes the app when it is.
    Later,
    /// There was only one, or none that can be read.
    Over,
}

pub(super) struct Film {
    /// The area of its pictures, which says how much memory it needs.
    pub area: usize,
    pictures: Receiver<Picture>,
    /// Somebody waits for the next picture.
    awaited: Arc<AtomicBool>,
}

impl Film {
    /// None when this is no GIF, or one that is too large. The pictures come in at least the size of
    /// `room`, in pixels, or in their own.
    pub fn open(bytes: Arc<[u8]>, room: Vec2, wake: impl Fn() + Send + 'static) -> Option<Self> {
        let area = area(&bytes)?;
        let [width, height] = size(&bytes)?;
        // The graphics card shrinks them well to a half, but not further.
        let part = vec2(width, height) / room.max(Vec2::splat(1.0));
        let part = (part.min_elem() as u32).max(width.max(height).div_ceil(SIDE));
        let (send, pictures) = sync_channel(1);
        let awaited = Arc::new(AtomicBool::new(false));
        let asked = awaited.clone();
        let news = move || {
            if asked.swap(false, SeqCst) {
                wake();
            }
        };
        let run = move || {
            play(&bytes, part, &send, &news);
            drop(send);
            news();
        };
        let thread = std::thread::Builder::new().name("gif".into());
        thread.spawn(run).ok()?;
        Some(Self {
            area,
            pictures,
            awaited,
        })
    }

    /// One whose pictures come from the other end.
    #[cfg(test)]
    pub fn of(pictures: Receiver<Picture>, area: usize) -> Self {
        Self {
            area,
            pictures,
            awaited: Arc::default(),
        }
    }

    pub fn next(&self) -> Next {
        // Said before looking, or a picture that comes in between would wake nobody.
        self.awaited.store(true, SeqCst);
        let next = match self.pictures.try_recv() {
            Ok(picture) => Next::Picture(picture),
            Err(TryRecvError::Disconnected) => Next::Over,
            Err(TryRecvError::Empty) => return Next::Later,
        };
        self.awaited.store(false, SeqCst);
        next
    }
}

fn vec2(width: u32, height: u32) -> Vec2 {
    Vec2::new(width as f32, height as f32)
}

/// How many pixels a picture of a file has. None when nobody can show it.
pub(super) fn area(bytes: &[u8]) -> Option<usize> {
    let [width, height] = size(bytes)?;
    let area = width as usize * height as usize;
    (1..=LARGEST).contains(&area).then_some(area)
}

/// Width and height, as the first bytes of a file say.
fn size(bytes: &[u8]) -> Option<[u32; 2]> {
    let short = |at: usize| {
        Some(u32::from(u16::from_le_bytes(
            *bytes.get(at..)?.first_chunk()?,
        )))
    };
    let long = |at: usize| Some(u32::from_le_bytes(*bytes.get(at..)?.first_chunk()?));
    const LOW: u32 = 0x3fff;
    if bytes.starts_with(b"GIF") {
        return Some([short(6)?, short(8)?]);
    }
    if !bytes.starts_with(b"RIFF") {
        return None;
    }
    match bytes.get(8..16)? {
        b"WEBPVP8X" => Some([long(24)?, long(27)?].map(|side| (side & 0xff_ffff) + 1)),
        b"WEBPVP8 " => Some([short(26)? & LOW, short(28)? & LOW]),
        b"WEBPVP8L" => {
            let sides = long(21)?;
            Some([sides, sides >> 14].map(|side| (side & LOW) + 1))
        }
        _ => None,
    }
}

/// Plays a file again and again, until nobody wants the next picture. One that breaks off goes on
/// from the start, too.
fn play(bytes: &Arc<[u8]>, part: u32, send: &SyncSender<Picture>, news: &impl Fn()) {
    let (mut count, mut wanted) = (0, true);
    while wanted {
        let before = count;
        let mut begun = Instant::now();
        let mut show = |picture: RgbaImage, lasts: Duration| {
            let image = shrunk(picture, part);
            // Browsers do the same with those that name no time.
            let lasts = match lasts.as_millis() {
                ..=10 => Duration::from_millis(100),
                _ => lasts,
            };
            // One that takes long to read is shown slower, and never needs a whole core.
            let lasts = lasts.max(begun.elapsed() * 3).as_secs_f64();
            wanted = send.send(Picture { image, lasts }).is_ok();
            news();
            count += 1;
            begun = Instant::now();
            wanted
        };
        read(bytes, &mut show);
        if count - before < 2 {
            return;
        }
    }
}

/// Hands over the pictures of a file, until `show` wants no more.
fn read(bytes: &Arc<[u8]>, show: &mut impl FnMut(RgbaImage, Duration) -> bool) -> Option<()> {
    let file = Cursor::new(bytes.clone());
    let frames = if bytes.starts_with(b"GIF") {
        // For the picture before, one part of a new one, and the new one. A part can claim any size.
        let mut limits = Limits::default();
        limits.max_alloc = Some(3 * 4 * LARGEST as u64);
        let mut gif = GifDecoder::new(file).ok()?;
        gif.set_limits(limits).ok()?;
        gif.into_frames()
    } else {
        if !within(bytes, size(bytes)?) {
            return None;
        }
        let webp = WebPDecoder::new(file).ok()?;
        if !webp.has_animation() {
            let picture = DynamicImage::from_decoder(webp).ok()?;
            show(picture.into_rgba8(), Duration::ZERO);
            return Some(());
        }
        webp.into_frames()
    };
    for picture in frames {
        let picture = picture.ok()?;
        let lasts = picture.delay().into();
        if !show(picture.into_buffer(), lasts) {
            break;
        }
    }
    Some(())
}

/// Whether no picture in a WebP claims to be larger than the whole. The decoder would make room for
/// it before it looks. This has to find every picture that the decoder finds.
fn within(bytes: &[u8], [width, height]: [u32; 2]) -> bool {
    // The name of the part that starts here, where its content is, and how long that is.
    let part = |at: usize| {
        let [name @ .., a, b, c, d] = bytes.get(at..)?.first_chunk::<8>()?;
        let length = u32::from_le_bytes([*a, *b, *c, *d]) as usize;
        Some((name, at + 8, length))
    };
    let fits = |picture: usize| {
        let side = |at: usize, most: u32| {
            let side = bytes.get(picture + at..).and_then(<[u8]>::first_chunk);
            side.is_none_or(|side| u32::from(u16::from_le_bytes(*side) & 0x3fff) <= most)
        };
        side(6, width) && side(8, height)
    };
    let mut at = 12;
    while let Some((name, content, length)) = part(at) {
        let fits = match name {
            b"VP8 " => fits(content),
            // Its own picture comes after 16 bytes, and nothing in it says where the next one is.
            // The decoder does not round its length, which is always even.
            b"ANMF" => {
                length.is_multiple_of(2)
                    && match part(content + 16) {
                        Some((b"VP8 ", picture, _)) => fits(picture),
                        // Whatever follows after transparency is read as the picture.
                        Some((b"ALPH", clear, length)) => {
                            fits(clear + length.next_multiple_of(2) + 8)
                        }
                        _ => true,
                    }
            }
            _ => true,
        };
        if !fits {
            return false;
        }
        at = content + length.next_multiple_of(2);
    }
    true
}

fn shrunk(picture: RgbaImage, part: u32) -> ColorImage {
    let (width, height) = picture.dimensions();
    let picture = match part {
        1 => picture,
        _ => imageops::thumbnail(&picture, (width / part).max(1), (height / part).max(1)),
    };
    let (width, height) = picture.dimensions();
    ColorImage::from_rgba_unmultiplied([width as usize, height as usize], &picture)
}
