//! Desktop exports always get a fresh local name. A remote filename never
//! participates in path resolution, including when Downloads is redirected.
use clarity_protocol::FileKind;
use std::{
    fs::OpenOptions,
    io::{self, Write},
    path::{Path, PathBuf},
};
use uuid::Uuid;

pub(crate) enum Export {
    Attachment(FileKind),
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
        Export::Report => format!("clarity-report-{id}.json"),
    };
    let path = dir.join(name);
    create(&path, bytes)?;
    Ok(path)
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
