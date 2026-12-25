//! Desktop exports always get a fresh local name. A remote filename never
//! participates in path resolution, including when Downloads is redirected.
//! Nothing that was saved is ever opened but a video, see [`open`].
use clarity_protocol::FileKind;
use std::{
    fs::OpenOptions,
    io::{self, Read, Write},
    path::{Path, PathBuf},
};
use uuid::Uuid;

pub(crate) enum Export {
    Attachment(FileKind),
    /// A voice message or a video that the server gave this name. Only its ending counts.
    Media(String),
    Report,
}

/// The first usable folder. A stale setting must not block a save, and a
/// minimal install may have no Downloads folder at all.
fn directory() -> io::Result<PathBuf> {
    let home = dirs::home_dir();
    let candidates = [
        std::env::var_os("XDG_DOWNLOAD_DIR").map(PathBuf::from),
        dirs::download_dir(),
        home.as_ref().map(|home| home.join("Downloads")),
        home,
    ];
    usable(candidates).ok_or_else(|| io::ErrorKind::NotFound.into())
}

fn usable(candidates: impl IntoIterator<Item = Option<PathBuf>>) -> Option<PathBuf> {
    candidates
        .into_iter()
        .flatten()
        .find(|path| path.is_absolute() && path.is_dir())
}

pub(crate) fn save(export: Export, bytes: &[u8]) -> io::Result<PathBuf> {
    let dir = directory()?;
    let id = Uuid::new_v4();
    let name = match export {
        Export::Attachment(FileKind::Png) => format!("clarity-{id}.png"),
        Export::Attachment(FileKind::Jpeg) => format!("clarity-{id}.jpg"),
        Export::Attachment(FileKind::Text) => format!("clarity-{id}.txt"),
        Export::Media(name) => format!("clarity-{id}.{}", media_ending(&name)),
        Export::Report => format!("clarity-report-{id}.json"),
    };
    let path = dir.join(name);
    create(&path, bytes)?;
    Ok(path)
}

/// The endings of the videos that the server takes.
pub(crate) const VIDEOS: [&str; 4] = ["webm", "mp4", "m4v", "mov"];

/// One of those that the server takes, or one that opens nothing.
fn media_ending(name: &str) -> &'static str {
    let ending = name.rsplit_once('.').map_or("", |(_, ending)| ending);
    let known = VIDEOS.iter().find(|it| it.eq_ignore_ascii_case(ending));
    known.copied().unwrap_or("bin")
}

/// Whether a file with this ending that begins like this is a video. The ending decides which app
/// opens it, so both have to say the same.
fn is_video(path: &Path, start: &[u8]) -> bool {
    match path.extension().and_then(|ending| ending.to_str()) {
        Some("webm") => start.starts_with(&[0x1A, 0x45, 0xDF, 0xA3]),
        Some("mp4" | "m4v") => start.get(4..8) == Some(b"ftyp"),
        // Old ones do not say what they are.
        Some("mov") => matches!(
            start.get(4..8),
            Some(b"ftyp" | b"moov" | b"mdat" | b"wide" | b"free")
        ),
        _ => false,
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum NotOpened {
    /// It is something else, or can't be read.
    NoVideo,
    NoApp,
}

/// Shows a video that [`save`] saved in the app that this computer has for it. Anything else stays
/// where it is: nothing that a friend sends may ever run.
pub(crate) fn open(path: &Path) -> Result<(), NotOpened> {
    let mut start = [0; 8];
    let read = std::fs::File::open(path).and_then(|mut file| file.read_exact(&mut start));
    if read.is_err() || !is_video(path, &start) {
        return Err(NotOpened::NoVideo);
    }
    // Neither a test nor somebody who only tries the app out may start another one.
    if cfg!(test) || crate::trial() {
        return Ok(());
    }
    launch(path).map_err(|_| NotOpened::NoApp)
}

#[cfg(windows)]
fn launch(path: &Path) -> io::Result<()> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::UI::{Shell::ShellExecuteW, WindowsAndMessaging::SW_SHOWNORMAL};
    let wide = |text: &std::ffi::OsStr| text.encode_wide().chain([0]).collect::<Vec<u16>>();
    let (verb, file) = (wide("open".as_ref()), wide(path.as_os_str()));
    let none = std::ptr::null();
    // SAFETY: both strings end in a NUL and live through the call. A video has no parameters.
    let answer = unsafe {
        ShellExecuteW(
            std::ptr::null_mut(),
            verb.as_ptr(),
            file.as_ptr(),
            none,
            none,
            SW_SHOWNORMAL,
        )
    };
    match answer as isize {
        ..=32 => Err(io::ErrorKind::NotFound.into()),
        _ => Ok(()),
    }
}

#[cfg(not(windows))]
fn launch(path: &Path) -> io::Result<()> {
    let status = std::process::Command::new("xdg-open").arg(path).status()?;
    match status.success() {
        true => Ok(()),
        false => Err(io::ErrorKind::NotFound.into()),
    }
}

fn create(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let mut options = OpenOptions::new();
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

#[cfg(test)]
mod tests {
    use super::*;
    use std::{fs, process::Command};

    #[test]
    fn a_missing_downloads_folder_falls_back_to_the_next_usable_one() {
        let home = std::env::temp_dir();
        let gone = home.join(format!("missing-{}", Uuid::new_v4()));
        let relative = PathBuf::from(".");
        let find = |list: &[&PathBuf]| usable(list.iter().map(|path| Some((*path).clone())));
        assert_eq!(find(&[&gone, &relative, &home]), Some(home.clone()));
        assert_eq!(find(&[&gone, &relative]), None);
        assert_eq!(usable([None, Some(home.clone())]), Some(home));
    }

    #[test]
    fn only_a_video_is_opened() {
        let webm = &[0x1A, 0x45, 0xDF, 0xA3, 1, 2, 3, 4][..];
        let boxes: [&[u8]; 5] = [
            b"\0\0\0\x20ftyp",
            b"\0\0\0\x20moov",
            b"\0\0\0\x20mdat",
            b"\0\0\0\x20wide",
            b"\0\0\0\x20free",
        ];
        let is = |name: &str, start: &[u8]| is_video(Path::new(name), start);
        assert!(is("a.webm", webm));
        assert!(is("a.mp4", boxes[0]) && is("a.m4v", boxes[0]));
        for (i, start) in boxes.into_iter().enumerate() {
            assert!(is("a.mov", start));
            assert_eq!(is("a.mp4", start), i == 0);
            assert!(!is("a.webm", start));
        }
        // What runs is never one, whatever its name or its first bytes say.
        for start in [webm, boxes[0], b"MZ\x90\0\x03\0\0\0", b"#!/bin/s", b""] {
            for name in [
                "a.exe",
                "a.webm.exe",
                "a.bat",
                "a.lnk",
                "a.bin",
                "a",
                "a.mp4 ",
            ] {
                assert!(!is(name, start), "{name}");
            }
        }
        for name in ["a.webm", "a.mp4", "a.mov"] {
            assert!(!is(name, b"MZ\x90\0\x03\0\0\0") && !is(name, b"ftyp"));
        }
        // The same through a file. A test starts no other app.
        let path = std::env::temp_dir().join(format!("{}.webm", Uuid::new_v4()));
        assert_eq!(open(&path), Err(NotOpened::NoVideo));
        for (bytes, opened) in [(webm, Ok(())), (b"MZ", Err(NotOpened::NoVideo))] {
            fs::write(&path, bytes).unwrap();
            assert_eq!(open(&path), opened);
        }
        fs::remove_file(path).unwrap();
    }

    #[test]
    fn redirected_downloads_are_private_and_never_overwrite() {
        // Change the environment only for a child process. Other tests
        // may already have started native threads.
        const CHILD: &str = "CLARITY_DOWNLOAD_TEST_ROOT";
        if let Some(root) = std::env::var_os(CHILD) {
            let root = PathBuf::from(root);
            assert_eq!(directory().unwrap(), root);
            let mut saved = vec![];
            for (export, ext) in [
                (Export::Attachment(FileKind::Text), "txt"),
                (Export::Attachment(FileKind::Jpeg), "jpg"),
                (Export::Attachment(FileKind::Png), "png"),
                (Export::Media("Voice message.webm".into()), "webm"),
                (Export::Media("Lake.MOV".into()), "mov"),
                (Export::Media("Lake.mp4.exe".into()), "bin"),
                (Export::Report, "json"),
                (Export::Report, "json"),
            ] {
                let path = save(export, b"original").unwrap();
                assert_eq!(path.parent(), Some(root.as_path()));
                assert_eq!(path.extension().unwrap(), ext);
                assert_eq!(
                    create(&path, b"changed").unwrap_err().kind(),
                    io::ErrorKind::AlreadyExists
                );
                assert_eq!(fs::read(&path).unwrap(), b"original");
                #[cfg(unix)]
                {
                    use std::os::unix::fs::PermissionsExt;
                    assert_eq!(fs::metadata(&path).unwrap().permissions().mode() & 0o077, 0);
                }
                saved.push(path);
            }
            for path in saved {
                fs::remove_file(path).unwrap();
            }
            return;
        }
        let root = std::env::temp_dir().join(format!("Clarity téléchargements {}", Uuid::new_v4()));
        fs::create_dir(&root).unwrap();
        let mut child = Command::new(std::env::current_exe().unwrap());
        child
            .args(["--exact", std::thread::current().name().unwrap()])
            .env(CHILD, &root)
            .env("XDG_DOWNLOAD_DIR", &root);
        assert!(child.status().unwrap().success());
        #[cfg(target_os = "linux")]
        {
            let config = root.join("user-dirs.dirs");
            fs::write(
                &config,
                format!("XDG_DOWNLOAD_DIR=\"{}\"\n", root.display()),
            )
            .unwrap();
            child
                .env_remove("XDG_DOWNLOAD_DIR")
                .env("XDG_CONFIG_HOME", &root);
            assert!(child.status().unwrap().success());
            fs::remove_file(config).unwrap();
        }
        fs::remove_dir(root).unwrap();
    }
}
