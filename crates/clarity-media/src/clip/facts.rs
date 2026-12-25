//! What is known about a file that somebody chose.
use super::{Clip, MAX_FILE, Unplayable, frames::PictureCodec, mp4, player, thumbnail};
use crate::VideoFrame;
use std::{
    fs::File,
    io::Read,
    path::{Path, PathBuf},
    sync::Arc,
    thread,
    time::Duration,
};

/// No side of a still is longer.
const LONGEST: u32 = 640;

/// A file on this computer, or one that is already in memory, such as a recording.
pub enum ChosenFile {
    Path(PathBuf),
    Bytes(Arc<Vec<u8>>),
}

/// What a file is, by its first bytes and not by its name.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FileKind {
    Webm,
    Mp4,
    Mov,
}

/// What the pictures of a file are made with.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PictureKind {
    Vp8,
    Vp9,
    Av1,
    H264,
    H265,
    Other,
}

/// What is known about a file. What is None is not in the file, or makes no sense there.
pub struct FileFacts {
    /// All of it. Nobody has to read it again to send it.
    pub file: Arc<Vec<u8>>,
    pub kind: FileKind,
    pub length: Option<Duration>,
    /// How large its pictures are shown.
    pub size: Option<(u32, u32)>,
    pub pictures: Option<PictureKind>,
    /// For a [`Player`](crate::Player), or why Clarity does not play it. It plays only WebM.
    pub clip: Result<Clip, Unplayable>,
    /// A picture near the beginning, with no side longer than 640. For MP4 and MOV it comes from
    /// Windows, which needs the path of the file. Linux has none for these.
    pub still: Option<VideoFrame>,
}

/// Why nothing is known about a file.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum NoFacts {
    #[error("the file cannot be read")]
    Unreadable,
    #[error("the file is larger than 50 MB")]
    TooLarge,
    #[error("the file is not a WebM, MP4 or MOV file")]
    Unknown,
}

/// Reads a file and finds out what it is.
///
/// All of it happens on a thread of its own, so nobody is held up by a slow disk or by Windows,
/// which gets five seconds to make a still. Whoever drops the future does not have to wait.
pub async fn look_at(file: ChosenFile) -> Result<FileFacts, NoFacts> {
    let (tell, told) = tokio::sync::oneshot::channel();
    let look = move || drop(tell.send(look(file)));
    let thread = thread::Builder::new().name("clip-facts".into());
    thread.spawn(look).map_err(|_| NoFacts::Unreadable)?;
    told.await.unwrap_or(Err(NoFacts::Unreadable))
}

fn look(file: ChosenFile) -> Result<FileFacts, NoFacts> {
    let (file, path) = match file {
        ChosenFile::Path(path) => (Arc::new(read(&path)?), Some(path)),
        ChosenFile::Bytes(file) => (file, None),
    };
    if file.len() > MAX_FILE {
        return Err(NoFacts::TooLarge);
    }
    let kind = FileKind::of(&file).ok_or(NoFacts::Unknown)?;
    if kind == FileKind::Webm {
        let clip = Clip::read(file.clone());
        let playable = clip.as_ref().ok();
        return Ok(FileFacts {
            file,
            kind,
            length: playable.map(Clip::length),
            size: playable.and_then(Clip::size),
            pictures: playable
                .and_then(Clip::pictures)
                .map(|track| track.codec.into()),
            still: playable.and_then(|clip| player::still(clip, LONGEST)),
            clip,
        });
    }
    let movie = mp4::read(&file);
    Ok(FileFacts {
        file,
        kind,
        length: movie.and_then(|movie| movie.length),
        size: movie.and_then(|movie| movie.size),
        pictures: movie.and_then(|movie| movie.picture),
        clip: Err(Unplayable::NotWebm),
        // Windows would only waste its time with a damaged one.
        still: path
            .filter(|_| movie.is_some())
            .and_then(|path| thumbnail::still(&path, LONGEST)),
    })
}

/// Reads no more than what can be sent.
fn read(path: &Path) -> Result<Vec<u8>, NoFacts> {
    // Opening something else, such as a pipe, can take forever.
    if !path.is_file() {
        return Err(NoFacts::Unreadable);
    }
    let file = File::open(path).map_err(|_| NoFacts::Unreadable)?;
    let length = file.metadata().map_or(0, |about| about.len());
    if length > MAX_FILE as u64 {
        return Err(NoFacts::TooLarge);
    }
    let mut bytes = Vec::with_capacity(length as usize);
    // It can grow meanwhile.
    let mut most = file.take(MAX_FILE as u64 + 1);
    most.read_to_end(&mut bytes)
        .map_err(|_| NoFacts::Unreadable)?;
    Ok(bytes)
}

impl FileKind {
    fn of(file: &[u8]) -> Option<Self> {
        if file.starts_with(&[0x1A, 0x45, 0xDF, 0xA3]) {
            return Some(Self::Webm);
        }
        match file.get(4..8)? {
            b"ftyp" if file.get(8..12) == Some(b"qt  ") => Some(Self::Mov),
            b"ftyp" => Some(Self::Mp4),
            // Old ones do not say what they are.
            b"moov" | b"mdat" | b"wide" | b"free" => Some(Self::Mov),
            _ => None,
        }
    }
}

impl From<PictureCodec> for PictureKind {
    fn from(codec: PictureCodec) -> Self {
        match codec {
            PictureCodec::Vp8 => Self::Vp8,
            PictureCodec::Vp9 => Self::Vp9,
            PictureCodec::Av1 => Self::Av1,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::clip::fixtures;

    /// A file of its own for each test, removed at the end.
    struct Kept(PathBuf);

    impl Kept {
        fn new(name: &str, content: &[u8]) -> Self {
            let name = format!("clarity-facts-{}-{name}", std::process::id());
            let path = std::env::temp_dir().join(name);
            std::fs::write(&path, content).unwrap();
            Self(path)
        }
    }

    impl Drop for Kept {
        fn drop(&mut self) {
            let _ = std::fs::remove_file(&self.0);
        }
    }

    async fn at(path: &Path) -> Result<FileFacts, NoFacts> {
        look_at(ChosenFile::Path(path.into())).await
    }

    async fn of(name: &str) -> FileFacts {
        let bytes = Arc::new(fixtures::file(name).to_vec());
        look_at(ChosenFile::Bytes(bytes)).await.unwrap()
    }

    #[test]
    fn the_first_bytes_say_what_a_file_is() {
        for (name, file) in fixtures::FILES {
            assert_eq!(FileKind::of(file), Some(FileKind::Webm), "{name}");
        }
        let kind = |name| FileKind::of(fixtures::file(name));
        assert_eq!(kind("chromium-av1.mp4"), Some(FileKind::Mp4));
        assert_eq!(kind("gst-turned"), Some(FileKind::Mov));
        for old in [b"moov", b"mdat", b"wide", b"free"] {
            let file = [&[0, 0, 0, 8], &old[..]].concat();
            assert_eq!(FileKind::of(&file), Some(FileKind::Mov));
        }
        for other in [
            &b""[..],
            b"GIF89a",
            b"\0\0\0\x08mda",
            b"\x89PNG\r\n\x1a\n",
            b"Hello, world",
        ] {
            assert_eq!(FileKind::of(other), None);
        }
    }

    #[tokio::test]
    async fn a_video_that_clarity_plays_has_a_clip_and_a_still() {
        let facts = of("chromium-vp9.webm").await;
        assert_eq!(
            (facts.kind, facts.pictures),
            (FileKind::Webm, Some(PictureKind::Vp9))
        );
        let clip = facts.clip.unwrap();
        assert!(Arc::ptr_eq(clip.file(), &facts.file), "nobody copies it");
        assert_eq!(
            (facts.length, facts.size),
            (Some(clip.length()), Some((160, 90)))
        );
        let still = facts.still.unwrap();
        assert_eq!((still.width, still.height), (160, 90));
        let voice = of("chromium-opus").await;
        assert!(voice.clip.is_ok() && voice.length.is_some());
        assert!(voice.size.is_none() && voice.pictures.is_none() && voice.still.is_none());
    }

    #[tokio::test]
    async fn a_video_for_other_apps_says_how_long_and_large_it_is() {
        for (name, kind, size, pictures) in [
            ("gst-vp9.mp4", FileKind::Mp4, (160, 90), PictureKind::Vp9),
            ("gst-turned.mov", FileKind::Mov, (90, 160), PictureKind::Vp9),
        ] {
            let file = Kept::new(name, fixtures::file(name));
            let facts = at(&file.0).await.unwrap();
            assert_eq!(
                (facts.kind, facts.size, facts.pictures),
                (kind, Some(size), Some(pictures))
            );
            assert!(facts.length.is_some());
            assert_eq!(facts.clip.err(), Some(Unplayable::NotWebm));
            // Whether there is one depends on what Windows can decode.
            if let Some(still) = facts.still {
                println!("{name}: {} x {}", still.width, still.height);
                assert!(still.width.max(still.height) <= LONGEST);
            } else {
                println!("{name}: no still");
            }
        }
    }

    #[tokio::test]
    async fn a_damaged_file_still_is_what_it_is() {
        let webm = &fixtures::file("chromium-vp9.webm")[..40];
        let facts = look_at(ChosenFile::Bytes(Arc::new(webm.to_vec())))
            .await
            .unwrap();
        assert_eq!(
            (facts.kind, facts.clip.err()),
            (FileKind::Webm, Some(Unplayable::Broken))
        );
        assert!(facts.length.is_none() && facts.still.is_none());
        let file = Kept::new("damaged.mp4", &fixtures::file("gst-vp9.mp4")[..40]);
        let facts = at(&file.0).await.unwrap();
        assert_eq!((facts.kind, facts.length), (FileKind::Mp4, None));
        assert!(facts.size.is_none() && facts.pictures.is_none() && facts.still.is_none());
    }

    #[tokio::test]
    async fn what_is_no_video_has_a_reason() {
        let text = Kept::new("text.webm", b"Hello, world");
        assert_eq!(at(&text.0).await.err(), Some(NoFacts::Unknown));
        let empty = Kept::new("empty.webm", b"");
        assert_eq!(at(&empty.0).await.err(), Some(NoFacts::Unknown));
        let huge = Kept::new("huge.webm", b"");
        let file = File::options().write(true).open(&huge.0).unwrap();
        file.set_len(MAX_FILE as u64 + 1).unwrap();
        assert_eq!(at(&huge.0).await.err(), Some(NoFacts::TooLarge));
        assert_eq!(
            at(&std::env::temp_dir()).await.err(),
            Some(NoFacts::Unreadable)
        );
        assert_eq!(
            at(Path::new("clarity-nothing.webm")).await.err(),
            Some(NoFacts::Unreadable)
        );
        let bytes = Arc::new(vec![0; MAX_FILE + 1]);
        assert_eq!(
            look_at(ChosenFile::Bytes(bytes)).await.err(),
            Some(NoFacts::TooLarge)
        );
    }
}
