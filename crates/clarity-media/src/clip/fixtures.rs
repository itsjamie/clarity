//! Small files for tests. All of them show a colored canvas with a moving white box or
//! GStreamer's test pattern in 160 × 90 pixels, and have a tone of 440 Hz as sound.

macro_rules! fixtures {
    ($($name:literal),* $(,)?) => {
        [$(($name, include_bytes!(concat!("fixtures/", $name)).as_slice())),*]
    };
}

/// - `chromium-*` and `firefox-*` are from the `MediaRecorder` of Chromium 161 and
///   Firefox 162. In those named `resized` the canvas got another shape after half of
///   the time, and in the one named `paused` the recorder paused there. The sound is
///   from an oscillator, or from Firefox's fake microphone.
/// - `ffmpeg-vp9` is `chromium-vp9` after `ffmpeg -i … -c copy`.
/// - `svt-resized-av1` is from `videotestsrc` with 160 × 96 pixels, `svtav1enc` with
///   `resize-mode=2` and `webmmux`. Each picture has a size of its own.
/// - `gst-*` are from `audiotestsrc`, `videotestsrc`, `vorbisenc`, `vp8enc`, and
///   `webmmux` or `matroskamux`.
pub(crate) const FILES: [(&str, &[u8]); 14] = fixtures![
    "chromium-opus.webm",
    "chromium-vp8.webm",
    "chromium-vp9.webm",
    "chromium-av1.webm",
    "chromium-paused.webm",
    "chromium-resized-vp9.webm",
    "chromium-resized-av1.webm",
    "firefox-opus.webm",
    "firefox-vp8.webm",
    "firefox-resized.webm",
    "ffmpeg-vp9.webm",
    "svt-resized-av1.webm",
    "gst-vorbis.webm",
    "gst-vorbis-vp8.mkv",
];

/// - `chromium-av1` is from the `MediaRecorder` of Chromium 161.
/// - `gst-vp9` has the packets of `chromium-vp9`, put together by `mp4mux`.
/// - `gst-turned` is from `videotestsrc`, `vp9enc` and `qtmux`, with
///   `image-orientation=rotate-90`.
/// - `gst-pieces` is from `mp4mux` with a `fragment-duration` of 400 ms.
pub(crate) const MOVIES: [(&str, &[u8]); 4] = fixtures![
    "chromium-av1.mp4",
    "gst-vp9.mp4",
    "gst-turned.mov",
    "gst-pieces.mp4",
];

/// The file whose name begins like this.
pub(crate) fn file(name: &str) -> &'static [u8] {
    let mut files = FILES.into_iter().chain(MOVIES);
    files.find(|file| file.0.starts_with(name)).unwrap().1
}

/// Always the same numbers, so what fails once fails again.
pub(crate) struct Dice(pub(crate) u64);

impl Dice {
    pub(crate) fn roll(&mut self, sides: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 % sides as u64) as usize
    }

    /// Changes, removes or adds something somewhere.
    pub(crate) fn damage(&mut self, file: &mut Vec<u8>) {
        const NASTY: [&[u8]; 9] = [
            &[0],
            &[0xFF],
            &[0x01, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF],
            &[0x1F, 0x43, 0xB6, 0x75],
            &[0x1F, 0x43, 0xB6, 0x75, 0xFF],
            &[0xE7, 0x88, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF],
            &[0xA3, 0x84],
            &[0xA0, 0x8F, 0xA1],
            &[0x18, 0x53, 0x80, 0x67],
        ];
        let at = self.roll(file.len());
        let end = (at + 1 + self.roll(40)).min(file.len());
        match self.roll(6) {
            0 | 1 => file[at] ^= 1 << self.roll(8),
            2 => file[at] = self.roll(256) as u8,
            3 => drop(file.drain(at..end)),
            4 => drop(file.splice(at..at, file[at..end].to_vec())),
            _ => {
                let nasty = NASTY[self.roll(NASTY.len())];
                let end = (at + nasty.len()).min(file.len());
                file[at..end].copy_from_slice(&nasty[..end - at]);
            }
        }
    }
}
