//! Linux has no service that every system has and that makes stills of videos.
use crate::VideoFrame;
use std::path::Path;

pub(super) fn still(_path: &Path, _longest: u32) -> Option<VideoFrame> {
    None
}
