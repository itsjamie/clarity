//! Private file selection, bounded local reads and create-only downloads.
//! Never launch a file or use a remote filename as a filesystem path.
use clarity_client::presence::MAX_FILE_BYTES;
use clarity_protocol::FileKind;
use std::{
    io::{Read, Write},
    path::{Path, PathBuf},
    sync::Arc,
};
use uuid::Uuid;

#[derive(Clone)]
pub(crate) struct Draft {
    pub name: String,
    pub bytes: Arc<[u8]>,
    pub nonce: String,
}

#[cfg(windows)]
pub(super) async fn pick() -> Result<Option<PathBuf>, ()> {
    tokio::task::spawn_blocking(|| {
        use std::os::windows::ffi::OsStringExt;
        use windows_sys::Win32::UI::Controls::Dialogs::*;
        let mut path = vec![0u16; 32768];
        let filter: Vec<u16> = "Images and text\0*.png;*.jpg;*.jpeg;*.txt\0\0"
            .encode_utf16()
            .collect();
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
    .await
    .map_err(|_| ())?
}

#[cfg(target_os = "linux")]
pub(super) async fn pick() -> Result<Option<PathBuf>, ()> {
    use ashpd::desktop::file_chooser::{FileFilter, SelectedFiles};
    let request = SelectedFiles::open_file()
        .title("Attach a file")
        .multiple(false)
        .filter(
            FileFilter::new("Images and text")
                .mimetype("image/png")
                .mimetype("image/jpeg")
                .mimetype("text/plain"),
        )
        .send()
        .await
        .map_err(|_| ())?;
    let Ok(selection) = request.response() else {
        return Ok(None);
    };
    let Some(uri) = selection.uris().first() else {
        return Ok(None);
    };
    url::Url::parse(uri.as_str())
        .map_err(|_| ())?
        .to_file_path()
        .map(Some)
}

#[cfg(not(any(windows, target_os = "linux")))]
pub(super) async fn pick() -> Result<Option<PathBuf>, ()> {
    Err(())
}

pub(super) fn read(path: &Path) -> Result<Draft, ()> {
    let name = path
        .file_name()
        .and_then(|n| n.to_str())
        .ok_or(())?
        .to_owned();
    let ext = path
        .extension()
        .and_then(|s| s.to_str())
        .ok_or(())?
        .to_ascii_lowercase();
    if !matches!(ext.as_str(), "png" | "jpg" | "jpeg" | "txt") || !path.is_file() {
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
    Ok(Draft {
        name,
        bytes: bytes.into(),
        nonce: Uuid::new_v4().to_string(),
    })
}

pub(super) fn save(bytes: &[u8], kind: FileKind) -> std::io::Result<PathBuf> {
    let home = std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" })
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .ok_or(std::io::ErrorKind::NotFound)?;
    let dir = std::env::var_os("XDG_DOWNLOAD_DIR")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute() && p.is_dir())
        .unwrap_or_else(|| home.join("Downloads"));
    let ext = match kind {
        FileKind::Png => "png",
        FileKind::Jpeg => "jpg",
        FileKind::Text => "txt",
    };
    let path = dir.join(format!("clarity-{}.{ext}", Uuid::new_v4()));
    create(&path, bytes)?;
    Ok(path)
}

fn create(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options.open(path)?;
    if let Err(error) = file.write_all(bytes).and_then(|()| file.sync_all()) {
        drop(file);
        let _ = std::fs::remove_file(path);
        return Err(error);
    }
    Ok(())
}

pub(super) fn thumbnail(bytes: &[u8]) -> Result<egui::ColorImage, ()> {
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

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn a_selection_is_immutable_and_download_cannot_replace_existing_data() {
        let path = std::env::temp_dir().join(format!("{}.txt", Uuid::new_v4()));
        create(&path, b"before").unwrap();
        assert!(create(&path, b"after").is_err());
        let selected = read(&path).unwrap();
        std::fs::write(&path, b"changed").unwrap();
        assert_eq!(&*selected.bytes, b"before");
        std::fs::File::create(&path)
            .unwrap()
            .set_len(MAX_FILE_BYTES as u64 + 1)
            .unwrap();
        assert!(read(&path).is_err());
        std::fs::remove_file(path).unwrap();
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
}
