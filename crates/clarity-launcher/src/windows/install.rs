//! Installs GStreamer into Clarity's own folder with one click.
//!
//! GStreamer's installer has a portable mode: it unpacks to a folder and adds no
//! registry entries, environment variables, services or uninstaller, and needs no
//! administrator. Clarity uses it unmodified, straight from GStreamer's website.

use super::{
    copies::{self, Copies, Unfinished},
    download::{Package, disk, download, verified},
    job::Contained,
    runtime,
    setup::{Event, Problem, Step},
};
use std::{
    fs,
    os::windows::ffi::OsStrExt,
    path::{Path, PathBuf},
    process::Command,
    thread,
    time::Duration,
};
use tokio::sync::mpsc::UnboundedSender;
use windows_sys::Win32::Storage::FileSystem::GetDiskFreeSpaceExW;

pub const VERSION: &str = "1.28.9";
pub const DOWNLOAD: u64 = 541_131_503;
/// Size of the installed runtime. Only used for progress and the space check.
pub const INSTALLED: u64 = 351_973_739;
const SPARE: u64 = 200_000_000;

pub fn official() -> Package {
    let url = format!(
        "https://gstreamer.freedesktop.org/pkg/windows/{VERSION}/msvc/gstreamer-1.0-msvc-x86_64-{VERSION}.exe"
    );
    // Lets a development build be tested with a slow or broken server. The file
    // still has to be the official one.
    #[cfg(debug_assertions)]
    let url = std::env::var("CLARITY_SETUP_URL").unwrap_or(url);
    Package {
        url,
        size: DOWNLOAD,
        sha256: "ce4008705e8c6fe92803535b82fb3d6551e183f438e6ef26682ac4d0aca61076",
    }
}

fn free_space(path: &Path) -> Option<u64> {
    let wide: Vec<u16> = path.as_os_str().encode_wide().chain([0]).collect();
    let mut free = 0;
    // SAFETY: null-terminated path and one writable number.
    let ok = unsafe {
        GetDiskFreeSpaceExW(
            wide.as_ptr(),
            &mut free,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
        )
    };
    (ok != 0).then_some(free)
}

fn enough_space(free: Option<u64>) -> Result<(), Problem> {
    let needed = DOWNLOAD + INSTALLED + SPARE;
    match free {
        Some(free) if free < needed => Err(Problem::NoSpace { needed, free }),
        _ => Ok(()),
    }
}

fn written(folder: &Path) -> u64 {
    fs::read_dir(folder)
        .into_iter()
        .flatten()
        .flatten()
        .map(|entry| match entry.metadata() {
            Ok(data) if data.is_dir() => written(&entry.path()),
            Ok(data) => data.len(),
            Err(_) => 0,
        })
        .sum()
}

/// Waits for the installer. Closing the attempt's channel ends its whole tree.
fn wait(
    mut installer: Contained,
    tx: &UnboundedSender<Event>,
    progress: impl Fn() -> u64,
) -> Result<(), Problem> {
    loop {
        match installer.ended() {
            Ok(Some(status)) if status.success() => return Ok(()),
            Ok(Some(status)) => {
                return Err(Problem::Installer(format!(
                    "The GStreamer installer stopped ({status})"
                )));
            }
            Ok(None) => {}
            Err(error) => return Err(Problem::Installer(error.to_string())),
        }
        if tx.send(Event::Step(Step::Installing(progress()))).is_err() {
            return Err(Problem::Installer("Setup was stopped".into()));
        }
        thread::sleep(Duration::from_millis(200));
    }
}

/// Unpacks a verified installer to `new`. The installer keeps its own temporary
/// files in `temp`, where they go when the attempt does.
fn unpack(
    installer: &Path,
    new: &Path,
    temp: &Path,
    tx: &UnboundedSender<Event>,
) -> Result<(), Problem> {
    for folder in [new, temp] {
        fs::create_dir_all(folder).map_err(|e| disk(&e))?;
    }
    let mut target = std::ffi::OsString::from("/DIR=");
    target.push(new);
    let program = Contained::start(
        Command::new(installer)
            .args([
                "/CURRENTUSER",
                "/portable=1",
                "/VERYSILENT",
                "/SUPPRESSMSGBOXES",
                "/NORESTART",
                "/SP-",
                "/TYPE=runtime",
            ])
            .arg(target)
            .env("TEMP", temp)
            .env("TMP", temp),
    )
    .map_err(|e| runtime::start_problem(&e, Problem::Installer))?;
    wait(program, tx, || written(new))
}

/// Downloads, verifies and unpacks the official installer.
fn fetch(copy: &Path, attempt: &Unfinished, tx: &UnboundedSender<Event>) -> Result<(), Problem> {
    enough_space(free_space(&attempt.path("")))?;
    let package = official();
    let installer = attempt.path(&format!("gstreamer-{VERSION}.exe"));
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|e| Problem::Offline(e.to_string()))?
        .block_on(download(&package, &installer, tx))?;
    let held = verified(&package, &installer)?;
    let _ = tx.send(Event::Step(Step::Installing(0)));
    let new = attempt.path("runtime");
    unpack(&installer, &new, &attempt.path("temp"), tx)?;
    drop(held);
    attempt.publish(&new, copy)
}

/// Gets Clarity's own copy and checks it. A copy that is already complete is used,
/// unless the person asked to replace it.
pub fn install(replace: bool, tx: &UnboundedSender<Event>) -> Result<PathBuf, Problem> {
    let base = runtime::own_copies().ok_or(Problem::Installer("Missing LocalAppData".into()))?;
    let copy = base.join(VERSION);
    let stopped = || tx.is_closed();
    let copies = Copies::lock(&base, &stopped)?;
    if replace || !runtime::complete(&copy) {
        // The download is gone before the check, which takes a while the first time.
        let attempt = copies.unfinished()?;
        fetch(&copy, &attempt, tx)?;
    }
    let _ = tx.send(Event::Step(Step::Checking));
    let copy = runtime::check(vec![copy], &stopped).map_err(|problem| match problem {
        Problem::Missing => Problem::Installer("The installed copy is incomplete".into()),
        other => other,
    })?;
    // Clarity's own copies are always found, so an earlier choice no longer counts.
    runtime::forget_choice();
    copies.keep_only(&copy);
    Ok(copy)
}

/// Deletes what an attempt left when Windows ended it. The app is running by now,
/// so nobody waits for this.
pub fn clean() {
    if let Some(base) = runtime::own_copies() {
        copies::clean(&base);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::sync::mpsc::unbounded_channel;

    fn cmd(script: &str) -> Contained {
        Contained::start(Command::new("cmd").args(["/d", "/c", script])).unwrap()
    }

    #[test]
    fn progress_counts_what_is_on_disk() {
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir_all(dir.path().join("lib/deep")).unwrap();
        fs::write(dir.path().join("a"), [0; 10]).unwrap();
        fs::write(dir.path().join("lib/deep/b"), [0; 32]).unwrap();
        assert_eq!(written(dir.path()), 42);
        assert_eq!(written(&dir.path().join("gone")), 0);
    }

    #[test]
    fn a_full_drive_is_reported_before_the_download() {
        assert!(matches!(
            enough_space(Some(DOWNLOAD)),
            Err(Problem::NoSpace { .. })
        ));
        enough_space(Some(DOWNLOAD * 3)).unwrap();
        // An answer Windows does not give must not stop setup.
        enough_space(None).unwrap();
        assert!(free_space(&std::env::temp_dir()).unwrap() > 0);
    }

    #[test]
    fn the_installers_result_decides() {
        let (tx, _rx) = unbounded_channel();
        wait(cmd("exit 0"), &tx, || 0).unwrap();
        assert!(matches!(
            wait(cmd("exit 4"), &tx, || 0),
            Err(Problem::Installer(text)) if text.contains('4')
        ));
    }

    #[test]
    fn closing_setup_stops_waiting_for_the_installer() {
        let (tx, rx) = unbounded_channel();
        drop(rx);
        let started = std::time::Instant::now();
        assert!(wait(cmd("ping -n 30 127.0.0.1 >nul"), &tx, || 0).is_err());
        assert!(started.elapsed() < Duration::from_secs(10));
    }

    /// Uses the real installer. Point `CLARITY_GSTREAMER_INSTALLER` at a copy to
    /// skip the download. Writes only below a temporary folder.
    #[test]
    #[ignore = "installs the official 541 MB package into a temporary folder"]
    fn the_official_installer_unpacks_privately() {
        // A space, and a name that is not ASCII.
        let dir = tempfile::Builder::new()
            .prefix("Clarity é ")
            .tempdir()
            .unwrap();
        let (tx, mut rx) = unbounded_channel();
        let package = official();
        let copies = Copies::lock(dir.path(), &|| false).unwrap();
        let attempt = copies.unfinished().unwrap();
        let installer = match std::env::var_os("CLARITY_GSTREAMER_INSTALLER") {
            Some(path) => PathBuf::from(path),
            None => {
                let path = attempt.path("installer.exe");
                let started = std::time::Instant::now();
                tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build()
                    .unwrap()
                    .block_on(download(&package, &path, &tx))
                    .unwrap();
                eprintln!(
                    "Downloaded {} bytes in {:?}",
                    package.size,
                    started.elapsed()
                );
                path
            }
        };
        let held = verified(&package, &installer).unwrap();
        let new = attempt.path("runtime");
        unpack(&installer, &new, &attempt.path("temp"), &tx).unwrap();
        assert_eq!(written(&new), INSTALLED);
        let copy = dir.path().join(VERSION);
        attempt.publish(&new, &copy).unwrap();
        // Nothing in the copy may point back to where it was unpacked.
        for file in ["share", "etc"].map(|name| copy.join(name)) {
            assert!(!mentions(&file, "unfinished"), "{}", file.display());
        }
        drop((held, attempt));
        drop(copies);
        let left: Vec<_> = fs::read_dir(dir.path())
            .unwrap()
            .map(|entry| entry.unwrap().file_name())
            .collect();
        assert_eq!(left, [VERSION, "setup.lock"]);
        let mut last = 0;
        while let Ok(event) = rx.try_recv() {
            if let Event::Step(Step::Installing(now)) = event {
                assert!(now >= last);
                last = now;
            }
        }
        assert!(last > 0, "no progress was reported");
    }

    fn mentions(folder: &Path, word: &str) -> bool {
        fs::read_dir(folder)
            .into_iter()
            .flatten()
            .flatten()
            .any(|entry| {
                let path = entry.path();
                if path.is_dir() {
                    mentions(&path, word)
                } else {
                    fs::read(&path)
                        .unwrap()
                        .windows(word.len())
                        .any(|part| part == word.as_bytes())
                }
            })
    }
}
