//! Voice messages, videos and screen recordings as files.
//!
//! Files come from friends, but a friend's computer can be taken over. So a
//! file is hostile until it is read, and only safe Rust reads one. No demuxer
//! of GStreamer ever sees it. The modules for files have no I/O and no threads,
//! and know nothing of GStreamer.

mod ebml;
mod facts;
#[cfg(test)]
pub(crate) mod fixtures;
pub(crate) mod frames;
mod mp4;
mod opus;
mod player;
#[cfg(not(windows))]
mod thumbnail;
#[cfg(windows)]
#[path = "clip/thumbnail_windows.rs"]
mod thumbnail;
mod vorbis;
pub(crate) mod webm;
mod writer;

pub use facts::{ChosenFile, FileFacts, FileKind, NoFacts, PictureKind, look_at};
use gstreamer as gst;
pub use player::{Player, PlayerProblem, PlayerState, Speed};
use std::{ops::Range, sync::Arc, time::Duration};
pub use webm::Unplayable;
use webm::{Contents, Entry, PictureTrack, SoundTrack};
pub(crate) use {
    opus::OpusHead,
    writer::{ClipWriter, Full, Packet},
};

/// No larger file is read, written or sent.
pub(crate) const MAX_FILE: usize = 50 * 1024 * 1024;

/// A voice message or a video that was read and can be played. A clone shares the file, and
/// nobody copies it.
#[derive(Clone)]
pub struct Clip(Arc<(Arc<Vec<u8>>, Contents)>);

impl Clip {
    /// Reads a whole WebM file. That takes a fraction of a second at most, also if somebody made
    /// the file to harm. If GStreamer lacks a part that it takes to play it, the reason names it.
    pub fn read(file: impl Into<Arc<Vec<u8>>>) -> Result<Self, Unplayable> {
        let file = file.into();
        let contents = webm::read(&file)?;
        let clip = Self(Arc::new((file, contents)));
        crate::ensure_gstreamer().map_err(|_| Unplayable::Missing("plugins"))?;
        match player::missing(&clip) {
            Some(element) => Err(Unplayable::Missing(element)),
            None => Ok(clip),
        }
    }

    pub fn file(&self) -> &Arc<Vec<u8>> {
        &self.0.0
    }

    pub fn length(&self) -> Duration {
        self.0.1.length
    }

    /// How large the picture is shown, if there is one.
    pub fn size(&self) -> Option<(u32, u32)> {
        self.pictures().map(|track| track.size)
    }

    pub fn has_sound(&self) -> bool {
        self.sound().is_some()
    }

    fn pictures(&self) -> Option<&PictureTrack> {
        self.0.1.picture.as_ref()
    }

    fn sound(&self) -> Option<&SoundTrack> {
        self.0.1.sound.as_ref()
    }

    fn packet(&self, entry: &Entry) -> gst::Buffer {
        gst::Buffer::from_slice(Part(self.file().clone(), entry.place()))
    }
}

/// A part of a file, where it is.
struct Part(Arc<Vec<u8>>, Range<usize>);

impl AsRef<[u8]> for Part {
    fn as_ref(&self) -> &[u8] {
        &self.0[self.1.clone()]
    }
}
