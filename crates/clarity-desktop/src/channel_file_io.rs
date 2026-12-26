//! Private file selection, bounded local reads and create-only downloads.
//! Never launch a file here, or use a remote filename as a filesystem path.
use clarity_client::presence::{MAX_FILE_BYTES, MediaFile};
use image::{
    DynamicImage, ImageDecoder as _, ImageFormat, ImageReader, imageops::FilterType,
    metadata::Orientation,
};
use std::{
    io::Read,
    path::{Path, PathBuf},
    sync::Arc,
};
use uuid::Uuid;

#[cfg(all(test, windows))]
#[path = "channel_picker_windows_test.rs"]
mod picker_test;

/// What goes out with a message. The nonce keeps a second try from sharing it twice.
#[derive(Clone)]
pub(crate) struct Draft {
    pub nonce: String,
    pub contents: Contents,
    /// A small preview of a pasted image or the still of a video, for whoever sends it.
    pub picture: Option<egui::TextureHandle>,
    /// Something that was recorded here, which is nowhere else.
    pub unique: bool,
}

#[derive(Clone)]
pub(crate) enum Contents {
    /// A picture or a text file.
    File {
        name: String,
        bytes: Arc<[u8]>,
    },
    Media(MediaFile),
}

impl Draft {
    pub fn new(contents: Contents) -> Self {
        Self {
            nonce: Uuid::new_v4().to_string(),
            contents,
            picture: None,
            unique: false,
        }
    }

    pub fn name(&self) -> &str {
        match &self.contents {
            Contents::File { name, .. } => name,
            Contents::Media(file) => &file.name,
        }
    }

    pub fn size(&self) -> usize {
        match &self.contents {
            Contents::File { bytes, .. } => bytes.len(),
            Contents::Media(file) => file.bytes.len(),
        }
    }
}

/// Run a dialog on a thread of its own. The runtime waits for its blocking
/// tasks when it shuts down, so a dialog left open there would keep the app
/// from quitting.
#[cfg(windows)]
async fn detached<T: Send + 'static>(run: impl FnOnce() -> T + Send + 'static) -> Result<T, ()> {
    let (tx, rx) = tokio::sync::oneshot::channel();
    std::thread::Builder::new()
        .name("file-picker".into())
        .spawn(move || {
            let _ = tx.send(run());
        })
        .map_err(|_| ())?;
    rx.await.map_err(|_| ())
}

#[cfg(windows)]
pub(super) async fn pick(videos: bool) -> Result<Option<PathBuf>, ()> {
    detached(move || {
        use std::os::windows::ffi::OsStringExt;
        use windows_sys::Win32::UI::Controls::Dialogs::*;
        let mut path = vec![0u16; 32768];
        let filter = match videos {
            true => {
                "Images, videos and text\0*.png;*.jpg;*.jpeg;*.txt;*.mp4;*.m4v;*.mov;*.webm\0\0"
            }
            false => "Images and text\0*.png;*.jpg;*.jpeg;*.txt\0\0",
        };
        let filter: Vec<u16> = filter.encode_utf16().collect();
        let mut dialog = OPENFILENAMEW {
            lStructSize: std::mem::size_of::<OPENFILENAMEW>() as u32,
            lpstrFile: path.as_mut_ptr(),
            nMaxFile: path.len() as u32,
            lpstrFilter: filter.as_ptr(),
            Flags: OFN_FILEMUSTEXIST
                | OFN_PATHMUSTEXIST
                | OFN_NOCHANGEDIR
                | OFN_DONTADDTORECENT
                | OFN_EXPLORER,
            ..Default::default()
        };
        // SAFETY: both buffers live through the synchronous call. The path
        // capacity is measured in UTF-16 units and the filter ends in two NULs.
        if unsafe { GetOpenFileNameW(&mut dialog) } == 0 {
            // SAFETY: this thread just returned from the common dialog.
            return if unsafe { CommDlgExtendedError() } == 0 {
                Ok(None)
            } else {
                Err(())
            };
        }
        let end = path.iter().position(|c| *c == 0).ok_or(())?;
        Ok(Some(std::ffi::OsString::from_wide(&path[..end]).into()))
    })
    .await?
}

#[cfg(target_os = "linux")]
#[path = "channel_picker_linux.rs"]
mod linux;

#[cfg(target_os = "linux")]
pub(super) async fn pick(videos: bool) -> Result<Option<PathBuf>, ()> {
    linux::pick(videos).await
}

#[cfg(not(any(windows, target_os = "linux")))]
pub(super) async fn pick(_videos: bool) -> Result<Option<PathBuf>, ()> {
    Err(())
}

pub(super) fn read(path: &Path) -> Result<Draft, ()> {
    let stem = path.file_stem().ok_or(())?.to_string_lossy();
    let ext = path.extension().and_then(|s| s.to_str()).ok_or(())?;
    let known = ["png", "jpg", "jpeg", "txt"];
    if !known.contains(&ext.to_ascii_lowercase().as_str()) || !path.is_file() {
        return Err(());
    }
    let file = std::fs::File::open(path).map_err(|_| ())?;
    let meta = file.metadata().map_err(|_| ())?;
    if !meta.is_file() || !(1..=MAX_FILE_BYTES as u64).contains(&meta.len()) {
        return Err(());
    }
    let mut bytes = Vec::with_capacity(meta.len() as usize);
    file.take(MAX_FILE_BYTES as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| ())?;
    if bytes.len() as u64 != meta.len() {
        return Err(());
    }
    Ok(Draft::new(Contents::File {
        name: shared_name(&stem, ext),
        bytes: bytes.into(),
    }))
}

/// The name that the others see. The server takes letters, digits and " _-()" before the extension,
/// and many files have more than that, such as a screenshot with its time.
pub(super) fn shared_name(stem: &str, ext: &str) -> String {
    const LONGEST: usize = 120;
    let plain = |c: char| c.is_alphanumeric() || " _-()".contains(c);
    let mut stem: String = stem
        .trim()
        .chars()
        .map(|c| if plain(c) { c } else { '_' })
        .collect();
    while stem.len() + 1 + ext.len() > LONGEST {
        stem.pop();
    }
    match stem.trim_end() {
        "" => format!("File.{ext}"),
        stem if is_device(stem) => format!("{stem}_.{ext}"),
        stem => format!("{stem}.{ext}"),
    }
}

/// Windows keeps these names for its devices, and the server takes no file that has one.
fn is_device(stem: &str) -> bool {
    let stem = stem.to_ascii_uppercase();
    let numbered = |port| {
        let number = stem.strip_prefix(port).map(|rest| rest.chars());
        number.is_some_and(|mut it| it.next().is_some_and(char::is_numeric) && it.next().is_none())
    };
    ["CON", "PRN", "AUX", "NUL"].contains(&&*stem) || ["COM", "LPT"].into_iter().any(numbered)
}

/// What the user calls it.
pub(super) fn name(path: &Path) -> String {
    let name = path.file_name().unwrap_or_default();
    name.to_string_lossy().into_owned()
}

/// The still of a video, which the server made itself.
pub(in crate::groups) fn still(bytes: &[u8]) -> Result<egui::ColorImage, ()> {
    const LARGEST: u32 = 640;
    let mut reader = ImageReader::with_format(std::io::Cursor::new(bytes), ImageFormat::Jpeg);
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(LARGEST);
    limits.max_image_height = Some(LARGEST);
    limits.max_alloc = Some(16 * 1024 * 1024);
    reader.limits(limits);
    let picture = reader.decode().map_err(|_| ())?.into_rgb8();
    let size = [picture.width() as usize, picture.height() as usize];
    Ok(egui::ColorImage::from_rgb(size, &picture))
}

pub(in crate::groups) fn thumbnail(bytes: &[u8]) -> Result<egui::ColorImage, ()> {
    let decoder = png::Decoder::new_with_limits(
        bytes,
        png::Limits {
            bytes: 4 * 1024 * 1024,
        },
    );
    let mut reader = decoder.read_info().map_err(|_| ())?;
    let info = reader.info();
    if info.width > 384
        || info.height > 384
        || info.bit_depth != png::BitDepth::Eight
        || info.color_type != png::ColorType::Rgba
        || info.animation_control.is_some()
    {
        return Err(());
    }
    let mut rgba = vec![0; reader.output_buffer_size()];
    let frame = reader.next_frame(&mut rgba).map_err(|_| ())?;
    Ok(egui::ColorImage::from_rgba_unmultiplied(
        [frame.width as usize, frame.height as usize],
        &rgba[..frame.buffer_size()],
    ))
}

/// What the server accepts for a picture.
pub(super) const LONGEST: u32 = 8192;
pub(super) const PIXELS: u64 = 12_500_000;

/// A picture as it was shared, no larger than the graphics card takes. With it comes one for a
/// window that is smaller.
pub(in crate::groups) fn original(
    bytes: &[u8],
    card: usize,
    window: egui::Vec2,
) -> Result<(egui::ColorImage, Option<egui::ColorImage>), ()> {
    let reader = ImageReader::new(std::io::Cursor::new(bytes));
    let mut reader = reader.with_guessed_format().map_err(|_| ())?;
    if !matches!(reader.format(), Some(ImageFormat::Png | ImageFormat::Jpeg)) {
        return Err(());
    }
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(LONGEST);
    limits.max_image_height = Some(LONGEST);
    limits.max_alloc = Some(16 * PIXELS);
    reader.limits(limits);
    let mut decoder = reader.into_decoder().map_err(|_| ())?;
    let (width, height) = decoder.dimensions();
    if u64::from(width) * u64::from(height) > PIXELS {
        return Err(());
    }
    let turn = decoder.orientation().unwrap_or(Orientation::NoTransforms);
    let mut whole = DynamicImage::from_decoder(decoder).map_err(|_| ())?;
    whole.apply_orientation(turn);
    let within = |image: &DynamicImage, room: egui::Vec2| {
        let (across, down) = ((room.x as u32).max(1), (room.y as u32).max(1));
        let fits = image.width() <= across && image.height() <= down;
        (!fits).then(|| image.resize(across, down, FilterType::CatmullRom))
    };
    if let Some(smaller) = within(&whole, egui::Vec2::splat(card as f32)) {
        whole = smaller;
    }
    let shown = |image: &DynamicImage| {
        let size = [image.width() as usize, image.height() as usize];
        egui::ColorImage::from_rgba_unmultiplied(size, image.to_rgba8().as_raw())
    };
    let fit = within(&whole, window);
    Ok((shown(&whole), fit.as_ref().map(shown)))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn a_selection_is_immutable_and_rejects_oversize_files() {
        let path = std::env::temp_dir().join(format!("{}.txt", Uuid::new_v4()));
        std::fs::write(&path, b"before").unwrap();
        let selected = read(&path).unwrap();
        std::fs::write(&path, b"changed").unwrap();
        assert!(
            matches!(&selected.contents, Contents::File { bytes, .. } if **bytes == *b"before")
        );
        std::fs::File::create(&path)
            .unwrap()
            .set_len(MAX_FILE_BYTES as u64 + 1)
            .unwrap();
        assert!(read(&path).is_err());
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn a_file_gets_a_name_that_the_server_takes() {
        for (stem, name) in [
            ("map (2)", "map (2).png"),
            (
                "Screenshot 2026-12-24 at 10.30.15",
                "Screenshot 2026-12-24 at 10_30_15.png",
            ),
            (" Übersicht #3, neu ", "Übersicht _3_ neu.png"),
        ] {
            assert_eq!(shared_name(stem, "png"), name);
        }
        // Windows keeps these names for its devices, so the server refuses them.
        for stem in ["aux", "Con", "NUL", "prn", "com1", "LPT9"] {
            assert_eq!(shared_name(stem, "webm"), format!("{stem}_.webm"));
        }
        for stem in ["auxiliary", "com", "com10"] {
            assert_eq!(shared_name(stem, "webm"), format!("{stem}.webm"));
        }
        let long = shared_name(&"é".repeat(90), "jpeg");
        assert!(long.len() <= 120 && long.ends_with("é.jpeg"));
    }

    #[test]
    fn a_still_is_a_jpeg_no_larger_than_the_server_makes_them() {
        let encode = |width, format| {
            let mut bytes = std::io::Cursor::new(vec![]);
            let picture = image::RgbImage::from_pixel(width, 2, image::Rgb([200, 0, 0]));
            picture.write_to(&mut bytes, format).unwrap();
            bytes.into_inner()
        };
        let jpeg = |width| encode(width, image::ImageFormat::Jpeg);
        assert_eq!(still(&jpeg(640)).unwrap().size, [640, 2]);
        assert!(still(&jpeg(641)).is_err());
        assert!(still(&jpeg(640)[..100]).is_err());
        assert!(still(b"broken").is_err());
    }

    #[test]
    fn preview_only_accepts_small_rgba_images() {
        let encode = |width| {
            let mut bytes = vec![];
            let mut encoder = png::Encoder::new(&mut bytes, width, 1);
            encoder.set_color(png::ColorType::Rgba);
            encoder
                .write_header()
                .unwrap()
                .write_image_data(&vec![255; width as usize * 4])
                .unwrap();
            bytes
        };
        assert_eq!(thumbnail(&encode(384)).unwrap().size, [384, 1]);
        assert!(thumbnail(&encode(385)).is_err());
        assert!(thumbnail(b"broken").is_err());
    }

    fn shared(width: u32, height: u32, format: ImageFormat) -> Vec<u8> {
        let mut bytes = std::io::Cursor::new(vec![]);
        let image = DynamicImage::new_rgb8(width, height);
        image.write_to(&mut bytes, format).unwrap();
        bytes.into_inner()
    }

    #[test]
    fn an_original_comes_whole_and_once_more_for_a_smaller_window() {
        for format in [ImageFormat::Png, ImageFormat::Jpeg] {
            let bytes = shared(1200, 800, format);
            let sizes = |card, window| {
                let (whole, fit) = original(&bytes, card, egui::Vec2::splat(window)).unwrap();
                (whole.size, fit.map(|fit| fit.size))
            };
            assert_eq!(sizes(8192, 600.0), ([1200, 800], Some([600, 400])));
            assert_eq!(sizes(8192, 1200.0), ([1200, 800], None));
            // The graphics card takes no more than that.
            assert_eq!(sizes(600, 1200.0), ([600, 400], None));
        }
    }

    #[test]
    fn an_original_stands_upright() {
        let plain = shared(40, 20, ImageFormat::Jpeg);
        // What a camera adds that was held sideways.
        let mut turned = plain[..2].to_vec();
        turned.extend(b"\xff\xe1\x00\x22Exif\0\0II*\0\x08\0\0\0\x01\0");
        turned.extend(b"\x12\x01\x03\0\x01\0\0\0\x06\0\0\0\0\0\0\0");
        turned.extend(&plain[2..]);
        for (bytes, size) in [(plain, [40, 20]), (turned, [20, 40])] {
            let (whole, _) = original(&bytes, 8192, egui::Vec2::splat(100.0)).unwrap();
            assert_eq!(whole.size, size);
        }
    }

    #[test]
    fn an_original_that_the_server_would_not_take_is_refused() {
        let window = egui::Vec2::splat(100.0);
        for bytes in [
            shared(40, 20, ImageFormat::Gif),
            shared(8193, 1, ImageFormat::Png),
            shared(4000, 3200, ImageFormat::Png),
            b"broken".to_vec(),
        ] {
            assert!(original(&bytes, 8192, window).is_err());
        }
    }
}
