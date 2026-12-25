//! A video as it goes to a conversation: with its length, its size and a small picture of it.
use crate::downloads::VIDEOS;
use clarity_client::{
    VideoFrame,
    clip::{FileFacts, FileKind, Recorded},
    presence::MediaFile,
};
use clarity_protocol::MediaKind;
use egui::ColorImage;
use image::{RgbImage, codecs::jpeg::JpegEncoder};
use std::{path::Path, sync::Arc, time::Duration};

/// The most bytes that the server takes for a still. It makes its own from it.
const LARGEST_STILL: usize = 256 * 1024;

/// What a recording of the screen is called for the others.
pub const RECORDING: &str = "Screen recording.webm";

/// What the server takes.
const LONGEST: Duration = Duration::from_secs(6 * 60 * 60);
const LARGEST_SIDE: u16 = 8192;

pub fn is_video(path: &Path) -> bool {
    path.extension()
        .is_some_and(|ending| VIDEOS.iter().any(|it| ending.eq_ignore_ascii_case(it)))
}

/// The ending under which the others get it. The server wants one that says what is in the file.
pub fn ending(path: &Path, kind: FileKind) -> Option<&'static str> {
    let own = path.extension()?.to_str()?.to_ascii_lowercase();
    Some(match (kind, &*own) {
        (FileKind::Webm, _) => "webm",
        (FileKind::Mp4, "m4v") => "m4v",
        (FileKind::Mp4, "mov") | (FileKind::Mov, _) => "mov",
        (FileKind::Mp4, _) => "mp4",
    })
}

/// A video from a file, to be sent. None if nobody can tell how long it is.
pub fn chosen(facts: &FileFacts, name: String) -> Option<MediaFile> {
    let length = facts.length.filter(|length| !length.is_zero())?;
    let side = |side: u32| {
        u16::try_from(side)
            .ok()
            .filter(|it| (1..=LARGEST_SIDE).contains(it))
    };
    let sides = facts.size;
    Some(MediaFile {
        kind: MediaKind::Video,
        name,
        bytes: facts.file.clone(),
        milliseconds: length.min(LONGEST).as_millis().max(1) as u32,
        sides: sides.and_then(|(width, height)| side(width).zip(side(height))),
        waveform: None,
        still: facts.still.as_ref().and_then(still).map(Arc::new),
    })
}

/// The picture as a JPEG that the server takes.
pub fn still(frame: &VideoFrame) -> Option<Vec<u8>> {
    let rgb: Vec<u8> = frame
        .data
        .as_chunks::<4>()
        .0
        .iter()
        .flat_map(|[r, g, b, _]| [*r, *g, *b])
        .collect();
    let picture = RgbImage::from_raw(frame.width, frame.height, rgb)?;
    [85, 60, 30].into_iter().find_map(|quality| {
        let mut file = vec![];
        JpegEncoder::new_with_quality(&mut file, quality)
            .encode_image(&picture)
            .ok()?;
        (file.len() <= LARGEST_STILL).then_some(file)
    })
}

pub fn image(frame: &VideoFrame) -> ColorImage {
    let size = [frame.width as usize, frame.height as usize];
    ColorImage::from_rgba_unmultiplied(size, &frame.data)
}

/// A recording of the screen that is to be sent.
pub fn recorded(recorded: &Recorded, still: Option<Arc<Vec<u8>>>) -> MediaFile {
    MediaFile {
        kind: MediaKind::Video,
        name: RECORDING.into(),
        bytes: recorded.file.clone(),
        milliseconds: recorded.milliseconds.max(1),
        sides: recorded.size,
        waveform: None,
        still,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use clarity_client::clip::{ChosenFile, look_at};

    macro_rules! fixture {
        ($name:literal) => {
            include_bytes!(concat!("../../clarity-media/src/clip/fixtures/", $name)).to_vec()
        };
    }

    #[test]
    fn a_video_is_told_by_its_ending() {
        for name in ["a.webm", "b.MP4", "c.m4v", "d.e.Mov"] {
            assert!(is_video(Path::new(name)), "{name}");
        }
        for name in ["a.mkv", "mp4", "b.mp4.exe", "c.webm ", ""] {
            assert!(!is_video(Path::new(name)), "{name}");
        }
    }

    #[test]
    fn the_ending_says_what_is_in_the_file() {
        use FileKind::*;
        for (name, kind, says) in [
            ("a.webm", Webm, "webm"),
            ("a.mp4", Webm, "webm"),
            ("a.M4V", Mp4, "m4v"),
            ("a.MP4", Mp4, "mp4"),
            ("a.webm", Mp4, "mp4"),
            // The server takes both kinds under this one.
            ("a.mov", Mp4, "mov"),
            ("a.mp4", Mov, "mov"),
        ] {
            assert_eq!(ending(Path::new(name), kind), Some(says), "{name}");
        }
    }

    #[tokio::test]
    async fn a_chosen_video_goes_with_its_length_its_sides_and_a_still() {
        let file = ChosenFile::Bytes(Arc::new(fixture!("chromium-vp9.webm")));
        let mut facts = look_at(file).await.unwrap();
        let video = chosen(&facts, "Lake.webm".into()).unwrap();
        assert_eq!(video.kind, MediaKind::Video);
        assert!(video.milliseconds > 500);
        assert!(video.sides.is_some());
        let still = video.still.unwrap();
        assert!(image::load_from_memory(&still).is_ok() && still.len() <= LARGEST_STILL);
        // The server says no to sides like these, so it hears of none.
        for size in [(0, 10), (10, 8193), (70_000, 10)] {
            facts.size = Some(size);
            assert_eq!(chosen(&facts, "a.webm".into()).unwrap().sides, None);
        }
        facts.length = Some(Duration::from_secs(100 * 60 * 60));
        let most = chosen(&facts, "a.webm".into()).unwrap().milliseconds;
        assert_eq!(most, 6 * 60 * 60 * 1000);
        for length in [None, Some(Duration::ZERO)] {
            facts.length = length;
            assert!(chosen(&facts, "a.webm".into()).is_none());
        }
    }

    #[tokio::test]
    async fn a_video_that_does_not_play_here_can_be_sent() {
        let file = ChosenFile::Bytes(Arc::new(fixture!("chromium-av1.mp4")));
        let facts = look_at(file).await.unwrap();
        assert!(facts.clip.is_err());
        let video = chosen(&facts, "Lake.mp4".into()).unwrap();
        assert!(video.milliseconds > 1 && video.sides.is_some());
    }
}
