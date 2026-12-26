//! A picture that stands for a video.
use super::{Wake, pictures::Pictures};
use crate::{Clip, FrameSink, VideoFrame, broadcast::fit_within_capture_ceiling};
use std::time::{Duration, Instant};

/// How far it looks into the video, and for how long.
const FAR: Duration = Duration::from_secs(3);
const STEP: Duration = Duration::from_millis(100);
/// How much of a picture has to be bright, in percent.
const ENOUGH: usize = 10;

/// The first picture that is not plain black, or else the brightest one near the beginning.
/// No side is longer than this. It takes a moment.
pub(crate) fn still(clip: &Clip, longest: u32) -> Option<VideoFrame> {
    let (width, height) = clip.size()?;
    let most = (longest.into(), longest.into());
    let (width, height) = fit_within_capture_ceiling(width as i32, height as i32, most);
    let size = (width as u32, height as u32);
    let (wake, woken) = Wake::new();
    let frames = FrameSink::default();
    let mut pictures = Pictures::new(clip, Some(size), Duration::ZERO, &wake).ok()?;
    let began = Instant::now();
    let mut best = None;
    let mut most = 0;
    let mut place = Duration::ZERO;
    while place <= FAR && most < ENOUGH && began.elapsed() < FAR {
        match pictures.reach(place, &frames) {
            Ok(true) => place += STEP,
            Ok(false) => {
                let _ = woken.recv_timeout(STEP);
                continue;
            }
            Err(_) => break,
        }
        let shown = frames.take();
        if let Some(frame) = shown {
            let bright = bright(&frame);
            if best.is_none() || bright > most {
                (best, most) = (Some(frame), bright);
            }
        }
    }
    best
}

/// How many percent of its pixels are not nearly black.
fn bright(frame: &VideoFrame) -> usize {
    let (pixels, _) = frame.data.as_chunks::<4>();
    let bright = pixels
        .iter()
        .filter(|[red, green, blue, _]| *red.max(green).max(blue) > 48);
    bright.count() * 100 / pixels.len().max(1)
}

#[cfg(test)]
mod tests {
    use super::{
        super::tests::{clip, film_of, number, picture, video, voice},
        *,
    };

    #[test]
    fn a_still_is_the_first_picture_that_is_not_black() {
        // The first one of these has no white block yet. It looks every 100 ms.
        let shown = |clip: &Clip| still(clip, 640).as_ref().map(number);
        assert_eq!(shown(&video()), Some(3));
        let dark_until = |start| film_of(30, move |n| picture(if n < start { 0 } else { n }));
        assert_eq!(shown(&clip(dark_until(50), None)), Some(51));
        assert_eq!(shown(&clip(dark_until(200), None)), Some(0));
        assert_eq!(shown(&voice()), None);
    }

    #[test]
    fn a_still_has_no_long_side() {
        let frame = still(&video(), 40).unwrap();
        assert_eq!((frame.width, frame.height), (40, 24));
    }

    #[test]
    fn what_is_nearly_black_is_not_bright() {
        let frame = |bright: usize| VideoFrame {
            width: 10,
            height: 10,
            data: [[0, 0, 200, 255]]
                .repeat(bright)
                .into_iter()
                .chain([[40, 40, 40, 255]].repeat(100 - bright))
                .flatten()
                .collect::<Vec<_>>()
                .into(),
        };
        assert_eq!(bright(&frame(0)), 0);
        assert_eq!(bright(&frame(12)), 12);
    }
}
