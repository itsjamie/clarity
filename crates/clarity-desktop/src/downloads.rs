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

fn directory() -> io::Result<PathBuf> {
    let path = std::env::var_os("XDG_DOWNLOAD_DIR")
        .map(PathBuf::from)
        .or_else(dirs::download_dir)
        .or_else(|| dirs::home_dir().map(|home| home.join("Downloads")));
    path.filter(|p| p.is_absolute() && p.is_dir())
        .ok_or_else(|| io::ErrorKind::NotFound.into())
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
