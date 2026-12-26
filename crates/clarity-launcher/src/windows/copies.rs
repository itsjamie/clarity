//! Clarity's own folder of GStreamer copies.
//!
//! - `1.28.9`, or another version, is a finished copy. It appears and disappears by
//!   renaming, so a copy is either whole or not there, however setup ends.
//! - `unfinished` holds everything an attempt writes: the download, the installer's
//!   temporary files and the copy it unpacks.
//! - `setup.lock` is held open by the one setup that may change the folder.

use super::{download::disk, runtime, setup::Problem};
use std::{
    fs, io,
    os::windows::fs::OpenOptionsExt,
    path::{Path, PathBuf},
    thread,
    time::{Duration, Instant},
};
use windows_sys::Win32::Foundation::{ERROR_ACCESS_DENIED, ERROR_SHARING_VIOLATION};

/// A stopped attempt still ends its installer and deletes its files, and a virus
/// scanner looks at new files for a moment. Both are over well within this time.
const PATIENCE: Duration = Duration::from_secs(10);

fn failed_with(error: &io::Error, codes: &[u32]) -> bool {
    error
        .raw_os_error()
        .is_some_and(|code| codes.contains(&(code as u32)))
}

/// Repeats what Windows refuses while another program has a file open.
fn patiently<T>(mut act: impl FnMut() -> io::Result<T>) -> io::Result<T> {
    let until = Instant::now() + PATIENCE;
    loop {
        match act() {
            Err(error)
                if failed_with(&error, &[ERROR_ACCESS_DENIED, ERROR_SHARING_VIOLATION])
                    && Instant::now() < until =>
            {
                thread::sleep(Duration::from_millis(50));
            }
            done => return done,
        }
    }
}

fn delete(folder: &Path) -> io::Result<()> {
    patiently(|| match fs::remove_dir_all(folder) {
        Err(error) if error.kind() != io::ErrorKind::NotFound => Err(error),
        _ => Ok(()),
    })
}

/// Windows refuses to write to a library that a program has loaded.
fn in_use(copy: &Path) -> bool {
    fs::OpenOptions::new()
        .write(true)
        .open(copy.join(r"bin\gstreamer-1.0-0.dll"))
        .is_err_and(|error| failed_with(&error, &[ERROR_SHARING_VIOLATION]))
}

/// "1.28.9" as numbers, so that 1.28.10 is newer.
fn version(folder: &Path) -> Option<Vec<u32>> {
    folder
        .file_name()?
        .to_str()?
        .split('.')
        .map(|part| part.parse().ok())
        .collect()
}

/// The finished copies, newest first.
pub fn finished(base: &Path) -> Vec<PathBuf> {
    let mut copies: Vec<_> = fs::read_dir(base)
        .into_iter()
        .flatten()
        .flatten()
        .map(|entry| entry.path())
        .filter_map(|path| Some((version(&path)?, path)))
        .collect();
    copies.sort_by(|a, b| b.cmp(a));
    copies.into_iter().map(|(_, path)| path).collect()
}

/// The right to change the folder. Windows takes it back when the process ends,
/// however it ends.
pub struct Copies {
    base: PathBuf,
    _lock: fs::File,
}

impl Copies {
    pub fn lock(base: &Path, stopped: &dyn Fn() -> bool) -> Result<Self, Problem> {
        Self::lock_within(base, PATIENCE, stopped)
    }

    fn lock_within(
        base: &Path,
        patience: Duration,
        stopped: &dyn Fn() -> bool,
    ) -> Result<Self, Problem> {
        fs::create_dir_all(base).map_err(|e| disk(&e))?;
        let until = Instant::now() + patience;
        loop {
            let lock = fs::OpenOptions::new()
                .write(true)
                .create(true)
                .truncate(false)
                .share_mode(0)
                .open(base.join("setup.lock"));
            match lock {
                Ok(lock) => {
                    return Ok(Self {
                        base: base.to_owned(),
                        _lock: lock,
                    });
                }
                Err(error) if failed_with(&error, &[ERROR_SHARING_VIOLATION]) => {
                    if stopped() || Instant::now() >= until {
                        return Err(Problem::Busy);
                    }
                    thread::sleep(Duration::from_millis(50));
                }
                Err(error) => return Err(disk(&error)),
            }
        }
    }

    /// An empty folder for a new attempt. What a cut off one left in it is deleted.
    pub fn unfinished(&self) -> Result<Unfinished<'_>, Problem> {
        let folder = self.base.join("unfinished");
        delete(&folder)
            .and_then(|()| fs::create_dir(&folder))
            .map_err(|e| disk(&e))?;
        Ok(Unfinished {
            folder,
            _copies: self,
        })
    }

    /// Deletes the copies of other versions, except one that a program is using.
    pub fn keep_only(&self, copy: &Path) {
        let others = finished(&self.base)
            .into_iter()
            .filter(|other| other != copy);
        for (number, other) in others.enumerate() {
            if let Ok(unfinished) = self.unfinished() {
                let _ = unfinished.retire(&other, number);
            }
        }
    }
}

/// Everything one attempt writes. Deleted with this value.
pub struct Unfinished<'a> {
    folder: PathBuf,
    _copies: &'a Copies,
}

impl Unfinished<'_> {
    pub fn path(&self, name: &str) -> PathBuf {
        self.folder.join(name)
    }

    /// Moves a complete copy to where Clarity looks for it, in place of one that is
    /// there and doesn't work.
    pub fn publish(&self, new: &Path, copy: &Path) -> Result<(), Problem> {
        if !runtime::complete(new) {
            return Err(Problem::Installer(
                "The installed copy is incomplete".into(),
            ));
        }
        if copy.exists() {
            self.retire(copy, 0)
                .map_err(|error| Problem::Installer(format!("{}: {error}", copy.display())))?;
        }
        patiently(|| fs::rename(new, copy)).map_err(|e| disk(&e))
    }

    fn retire(&self, copy: &Path, number: usize) -> io::Result<()> {
        if in_use(copy) {
            return Err(io::Error::other(
                "a program is using this copy. Quit Clarity Share, then try again",
            ));
        }
        patiently(|| fs::rename(copy, self.path(&format!("old-{number}"))))
    }
}

impl Drop for Unfinished<'_> {
    fn drop(&mut self) {
        let _ = delete(&self.folder);
    }
}

/// Deletes what an attempt left when Windows ended it.
pub fn clean(base: &Path) {
    if base.join("unfinished").exists()
        && let Ok(copies) = Copies::lock_within(base, Duration::ZERO, &|| false)
    {
        drop(copies.unfinished());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::{
        Foundation::FreeLibrary,
        System::LibraryLoader::{DONT_RESOLVE_DLL_REFERENCES, LoadLibraryExW},
    };

    const NEVER: &dyn Fn() -> bool = &|| false;

    /// A copy with every file Clarity asks for. The library is a real one.
    fn copy(folder: &Path, mark: &str) {
        for file in runtime::NEEDED {
            let path = folder.join(file);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, mark).unwrap();
        }
        let system = PathBuf::from(std::env::var_os("SystemRoot").unwrap());
        fs::copy(
            system.join(r"System32\version.dll"),
            folder.join(r"bin\gstreamer-1.0-0.dll"),
        )
        .unwrap();
    }

    fn mark(folder: &Path) -> String {
        fs::read_to_string(folder.join(runtime::NEEDED[1])).unwrap()
    }

    /// Loads the copy's library, like a running Clarity.
    struct Running(*mut std::ffi::c_void);
    impl Running {
        fn from(folder: &Path) -> Self {
            let library = folder.join(r"bin\gstreamer-1.0-0.dll");
            let wide: Vec<u16> = library.as_os_str().encode_wide().chain([0]).collect();
            // SAFETY: a null-terminated path. Nothing in the library is called.
            let handle = unsafe {
                LoadLibraryExW(
                    wide.as_ptr(),
                    std::ptr::null_mut(),
                    DONT_RESOLVE_DLL_REFERENCES,
                )
            };
            assert!(!handle.is_null());
            Self(handle)
        }
    }
    impl Drop for Running {
        fn drop(&mut self) {
            // SAFETY: loaded in `from` and freed once.
            unsafe { FreeLibrary(self.0) };
        }
    }

    #[test]
    fn only_one_setup_changes_the_folder_at_a_time() {
        let dir = tempfile::tempdir().unwrap();
        let first = Copies::lock(dir.path(), NEVER).unwrap();
        assert!(matches!(
            Copies::lock_within(dir.path(), Duration::ZERO, NEVER),
            Err(Problem::Busy)
        ));
        // Closing the second window does not wait for the first setup.
        let started = Instant::now();
        assert!(Copies::lock(dir.path(), &|| true).is_err());
        assert!(started.elapsed() < Duration::from_secs(5));
        drop(first);
        Copies::lock_within(dir.path(), Duration::ZERO, NEVER).unwrap();
    }

    #[test]
    fn a_new_attempt_waits_for_a_stopped_one_to_clean_up() {
        let dir = tempfile::tempdir().unwrap();
        let first = Copies::lock(dir.path(), NEVER).unwrap();
        let base = dir.path().to_owned();
        let second = thread::spawn(move || Copies::lock(&base, NEVER).map(drop).is_ok());
        thread::sleep(Duration::from_millis(200));
        drop(first);
        assert!(second.join().unwrap());
    }

    #[test]
    fn an_attempt_leaves_nothing_and_clears_what_was_left() {
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir_all(dir.path().join("unfinished/temp")).unwrap();
        fs::write(dir.path().join("unfinished/temp/old"), b"").unwrap();
        let copies = Copies::lock(dir.path(), NEVER).unwrap();
        let attempt = copies.unfinished().unwrap();
        assert!(fs::read_dir(attempt.path("")).unwrap().next().is_none());
        fs::write(attempt.path("download"), b"half").unwrap();
        drop(attempt);
        assert!(!dir.path().join("unfinished").exists());
    }

    #[test]
    fn leftovers_are_cleared_unless_a_setup_is_running() {
        let dir = tempfile::tempdir().unwrap();
        let left = dir.path().join("unfinished");
        clean(dir.path());
        assert!(!dir.path().join("setup.lock").exists(), "nothing to do");
        fs::create_dir_all(left.join("temp")).unwrap();
        let running = Copies::lock(dir.path(), NEVER).unwrap();
        clean(dir.path());
        assert!(left.exists());
        drop(running);
        clean(dir.path());
        assert!(!left.exists());
    }

    #[test]
    fn a_copy_appears_whole_or_not_at_all() {
        let dir = tempfile::tempdir().unwrap();
        let copies = Copies::lock(dir.path(), NEVER).unwrap();
        let attempt = copies.unfinished().unwrap();
        let (new, place) = (attempt.path("runtime"), dir.path().join("1.28.9"));
        copy(&new, "new");
        fs::remove_file(new.join(runtime::NEEDED[4])).unwrap();
        assert!(matches!(
            attempt.publish(&new, &place),
            Err(Problem::Installer(_))
        ));
        assert!(!place.exists());
        copy(&new, "new");
        attempt.publish(&new, &place).unwrap();
        assert_eq!(mark(&place), "new");
        assert!(!new.exists());
    }

    #[test]
    fn a_copy_in_use_is_never_replaced_or_deleted() {
        let dir = tempfile::tempdir().unwrap();
        let old = dir.path().join("1.28.8");
        copy(&old, "old");
        let running = Running::from(&old);
        let copies = Copies::lock(dir.path(), NEVER).unwrap();
        {
            let attempt = copies.unfinished().unwrap();
            let new = attempt.path("runtime");
            copy(&new, "new");
            assert!(matches!(
                attempt.publish(&new, &old),
                Err(Problem::Installer(text)) if text.contains("Quit Clarity")
            ));
        }
        copies.keep_only(&dir.path().join("1.28.9"));
        assert_eq!(mark(&old), "old");
        drop(running);
        copies.keep_only(&dir.path().join("1.28.9"));
        assert!(!old.exists());
        assert!(!dir.path().join("unfinished").exists());
    }

    #[test]
    fn a_broken_copy_is_replaced() {
        let dir = tempfile::tempdir().unwrap();
        let place = dir.path().join("1.28.9");
        copy(&place, "broken");
        let copies = Copies::lock(dir.path(), NEVER).unwrap();
        let attempt = copies.unfinished().unwrap();
        let new = attempt.path("runtime");
        copy(&new, "new");
        attempt.publish(&new, &place).unwrap();
        assert_eq!(mark(&place), "new");
    }

    #[test]
    fn copies_are_listed_newest_first() {
        let dir = tempfile::tempdir().unwrap();
        for name in ["1.28.9", "1.28.10", "1.30.0", "unfinished", "1.29.x"] {
            fs::create_dir(dir.path().join(name)).unwrap();
        }
        let names: Vec<_> = finished(dir.path())
            .iter()
            .map(|path| path.file_name().unwrap().to_str().unwrap().to_owned())
            .collect();
        assert_eq!(names, ["1.30.0", "1.28.10", "1.28.9"]);
        assert!(finished(&dir.path().join("gone")).is_empty());
    }
}
