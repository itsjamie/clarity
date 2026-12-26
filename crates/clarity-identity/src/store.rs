//! On-disk home for the client's local state. The store owns *where* and *how*
//! identity, contacts, and settings persist; callers mutate the in-memory
//! values and ask the store to persist the matching one.
//!
//! Files live under `$CLARITY_CONFIG_DIR`, else `$XDG_CONFIG_HOME/clarity`,
//! else (Windows) `%LOCALAPPDATA%\Clarity`, else `~/.config/clarity`. Writes
//! use private, same-directory temporary files and atomic replacement.
//! Windows protects the identity with the current user's DPAPI credentials.

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use zeroize::Zeroizing;

use serde::Serialize;
use serde::de::DeserializeOwned;

use crate::identity::StoredIdentity;
use crate::settings::readable;
use crate::{Contacts, Identity, Settings};

#[cfg(any(target_os = "linux", test))]
mod linux;

#[derive(Debug, thiserror::Error)]
pub enum StoreError {
    #[error(
        "Another copy of Clarity Share changed your identity. Restart this one before you change it here."
    )]
    IdentityChanged,
    #[error("Another copy of Clarity Share is changing your identity. Try again in a moment.")]
    IdentityBusy,
    #[error("CLARITY_IDENTITY_STORAGE must be file or secret-service")]
    StorageSetting,
    #[error(
        "Can't read or save the protected identity. Check the Secret Service keyring and libsecret-tools."
    )]
    Keyring,
    #[error("Clarity Share can't find the folder for its settings.")]
    NoConfigDir,
    #[error("Couldn't access {path}: {source}")]
    Io {
        path: PathBuf,
        source: std::io::Error,
    },
    #[error("{path} is corrupt and couldn't be read")]
    Corrupt { path: PathBuf },
}

const IDENTITY_FILE: &str = "identity.json";
const CONTACTS_FILE: &str = "contacts.json";
const SETTINGS_FILE: &str = "settings.json";

pub struct Store {
    dir: PathBuf,
    // Independent of the public, editable identity. persist_identity(&self)
    // also commits rotations and deletions, so it must advance this baseline.
    saved_key: Mutex<Option<[u8; 32]>>,
    #[cfg(target_os = "linux")]
    storage: linux::Storage,
    /// `None` until the user creates one during onboarding.
    pub identity: Option<Identity>,
    pub contacts: Contacts,
    pub settings: Settings,
}

impl Store {
    /// The folder of this profile.
    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// Opens the store, creating the config directory if needed. A missing file
    /// is the normal first-run state and loads as a default (identity `None`);
    /// a present-but-unreadable file is an error, so a typo or disk fault is
    /// surfaced rather than silently discarding a user's identity.
    pub fn open() -> Result<Self, StoreError> {
        Self::open_at(
            config_dir()?,
            #[cfg(target_os = "linux")]
            linux::Storage::from_env()?,
        )
    }

    /// A profile in a folder of its own, for tests and demos. The identity
    /// goes to a file there on every platform, never to the keyring.
    pub fn open_in(dir: impl Into<PathBuf>) -> Result<Self, StoreError> {
        Self::open_at(
            dir.into(),
            #[cfg(target_os = "linux")]
            linux::Storage::PrivateFile,
        )
    }

    fn open_at(
        dir: PathBuf,
        #[cfg(target_os = "linux")] preferred: linux::Storage,
    ) -> Result<Self, StoreError> {
        fs::create_dir_all(&dir).map_err(|source| StoreError::Io {
            path: dir.clone(),
            source,
        })?;

        #[cfg(not(target_os = "linux"))]
        let identity = read_identity(
            &dir.join(IDENTITY_FILE),
            #[cfg(windows)]
            true,
        )?;
        #[cfg(target_os = "linux")]
        let (identity, storage) = {
            let path = dir.join(IDENTITY_FILE);
            let read = lock_profile(&dir, true)?;
            // Existing references always load from the keyring. Only a
            // legacy file opting into migration needs exclusive access.
            let (identity, actual) =
                linux::load(&path, linux::Storage::PrivateFile, &linux::SecretTool)?;
            if identity.is_none() {
                (None, preferred)
            } else if preferred == linux::Storage::Keyring && actual == linux::Storage::PrivateFile
            {
                drop(read);
                let _write = lock_profile(&dir, false)?;
                linux::load(&path, preferred, &linux::SecretTool)?
            } else {
                (identity, actual)
            }
        };
        let contacts = read_json(&dir.join(CONTACTS_FILE))?.unwrap_or_default();
        let settings = read_json(&dir.join(SETTINGS_FILE))?;
        let settings = settings.map(readable).unwrap_or_default();

        Ok(Self {
            dir,
            saved_key: Mutex::new(identity.as_ref().map(Identity::public_key)),
            #[cfg(target_os = "linux")]
            storage,
            identity,
            contacts,
            settings,
        })
    }

    /// Commit the replacement before exchanging the in-memory key. Failure
    /// leaves the current identity and the previous file in place.
    pub fn save_identity(&mut self, identity: Identity) -> Result<(), StoreError> {
        self.commit_identity(Some(&identity))?;
        self.identity = Some(identity);
        Ok(())
    }

    pub fn persist_identity(&self) -> Result<(), StoreError> {
        self.commit_identity(self.identity.as_ref())
    }

    fn commit_identity(&self, next: Option<&Identity>) -> Result<(), StoreError> {
        let _lock = lock_profile(&self.dir, false)?;
        let mut expected = self
            .saved_key
            .lock()
            .map_err(|_| StoreError::IdentityBusy)?;
        let path = self.dir.join(IDENTITY_FILE);
        #[cfg(target_os = "linux")]
        let current = linux::saved_key(&path)?;
        #[cfg(not(target_os = "linux"))]
        let current = read_identity(
            &path,
            #[cfg(windows)]
            false,
        )?
        .as_ref()
        .map(Identity::public_key);
        if *expected != current {
            return Err(StoreError::IdentityChanged);
        }
        #[cfg(target_os = "linux")]
        match next {
            Some(identity) => linux::save(&path, identity, self.storage, &linux::SecretTool)?,
            None => linux::delete(&path, &linux::SecretTool)?,
        }
        #[cfg(not(target_os = "linux"))]
        match next {
            Some(identity) => write_identity(&path, identity)?,
            None => remove(&path)?,
        }
        *expected = next.map(Identity::public_key);
        Ok(())
    }

    pub fn persist_contacts(&self) -> Result<(), StoreError> {
        write_json(&self.dir.join(CONTACTS_FILE), &self.contacts)
    }

    pub fn persist_settings(&self) -> Result<(), StoreError> {
        write_json(&self.dir.join(SETTINGS_FILE), &self.settings)
    }
}

/// The identity file is replaced by rename. Lock a stable object instead.
/// On Windows protected profiles need no writes or locks for normal reads.
fn lock_profile(dir: &Path, shared: bool) -> Result<fs::File, StoreError> {
    let access = |source| StoreError::Io {
        path: dir.to_owned(),
        source,
    };
    #[cfg(windows)]
    let file = {
        use std::os::windows::fs::OpenOptionsExt;
        fs::OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .share_mode(3) // allow other openers, prevent deletion while locked
            .open(dir.join("identity.lock"))
            .map_err(access)?
    };
    #[cfg(not(windows))]
    let file = fs::File::open(dir).map_err(access)?;
    let result = if shared {
        file.try_lock_shared()
    } else {
        file.try_lock()
    };
    result.map_err(|error| match error {
        std::fs::TryLockError::WouldBlock => StoreError::IdentityBusy,
        std::fs::TryLockError::Error(source) => access(source),
    })?;
    Ok(file)
}

fn config_dir() -> Result<PathBuf, StoreError> {
    if let Some(dir) = std::env::var_os("CLARITY_CONFIG_DIR") {
        return Ok(PathBuf::from(dir));
    }
    if let Some(xdg) = std::env::var_os("XDG_CONFIG_HOME").filter(|v| !v.is_empty()) {
        return Ok(PathBuf::from(xdg).join("clarity"));
    }
    // Windows usually has no `HOME`. Local rather than roaming AppData: the
    // identity is this device's key pair and must not follow a roaming
    // profile to other machines.
    #[cfg(windows)]
    if let Some(local) = std::env::var_os("LOCALAPPDATA").filter(|v| !v.is_empty()) {
        return Ok(PathBuf::from(local).join("Clarity"));
    }
    let home = std::env::var_os("HOME").ok_or(StoreError::NoConfigDir)?;
    Ok(PathBuf::from(home).join(".config").join("clarity"))
}

fn read_json<T: DeserializeOwned>(path: &Path) -> Result<Option<T>, StoreError> {
    let bytes = match fs::read(path) {
        Ok(bytes) => bytes,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(source) => {
            return Err(StoreError::Io {
                path: path.to_owned(),
                source,
            });
        }
    };
    serde_json::from_slice(&Zeroizing::new(bytes))
        .map(Some)
        .map_err(|_| StoreError::Corrupt {
            path: path.to_owned(),
        })
}

#[cfg(windows)]
#[derive(Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct ProtectedIdentity {
    dpapi_current_user_v1: String,
}

#[cfg(not(target_os = "linux"))]
fn read_identity(
    path: &Path,
    #[cfg(windows)] migrate_legacy: bool,
) -> Result<Option<Identity>, StoreError> {
    let corrupt = || StoreError::Corrupt {
        path: path.to_owned(),
    };
    #[cfg(windows)]
    let stored = {
        use base64::{Engine as _, engine::general_purpose::STANDARD};
        #[derive(serde::Deserialize)]
        #[serde(untagged)]
        enum File {
            Protected(ProtectedIdentity),
            Legacy(StoredIdentity),
        }
        match read_json::<File>(path)? {
            None => return Ok(None),
            Some(File::Protected(file)) => {
                let blob = STANDARD
                    .decode(file.dpapi_current_user_v1)
                    .map_err(|_| corrupt())?;
                let bytes = clarity_dpapi::unprotect(&blob).map_err(|source| StoreError::Io {
                    path: path.to_owned(),
                    source,
                })?;
                serde_json::from_slice::<StoredIdentity>(&bytes).map_err(|_| corrupt())?
            }
            Some(File::Legacy(stored)) => {
                if migrate_legacy {
                    let _lock = lock_profile(path.parent().expect("store directory"), false)?;
                    // A rotation or another migration could have won since
                    // the first read. Protect only the current document.
                    let current = read_identity(path, false)?;
                    if let Some(identity) = &current {
                        write_identity(path, identity)?;
                    }
                    return Ok(current);
                }
                stored
            }
        }
    };
    #[cfg(not(windows))]
    let Some(stored) = read_json::<StoredIdentity>(path)? else {
        return Ok(None);
    };
    Identity::from_stored(stored)
        .map(Some)
        .map_err(|_| corrupt())
}

#[cfg(not(target_os = "linux"))]
fn write_identity(path: &Path, identity: &Identity) -> Result<(), StoreError> {
    #[cfg(windows)]
    {
        use base64::{Engine as _, engine::general_purpose::STANDARD};
        let plain = Zeroizing::new(serde_json::to_vec(&identity.to_stored()).map_err(|_| {
            StoreError::Corrupt {
                path: path.to_owned(),
            }
        })?);
        let blob = clarity_dpapi::protect(&plain).map_err(|source| StoreError::Io {
            path: path.to_owned(),
            source,
        })?;
        write_json(
            path,
            &ProtectedIdentity {
                dpapi_current_user_v1: STANDARD.encode(blob),
            },
        )
    }
    #[cfg(not(windows))]
    write_json(path, &identity.to_stored())
}

fn write_json<T: Serialize>(path: &Path, value: &T) -> Result<(), StoreError> {
    let body = serde_json::to_vec_pretty(value).map_err(|_| StoreError::Corrupt {
        path: path.to_owned(),
    })?;
    let body = Zeroizing::new(body);
    let write = || -> std::io::Result<()> {
        // NamedTempFile creates the file with mode 0600 on Unix. On Windows
        // the identity is already protected before a file is opened.
        let mut tmp = tempfile::NamedTempFile::new_in(path.parent().expect("store directory"))?;
        tmp.write_all(&body)?;
        tmp.as_file().sync_all()?;
        tmp.persist(path).map_err(|err| err.error)?;
        Ok(())
    };
    write().map_err(|source| StoreError::Io {
        path: path.to_owned(),
        source,
    })
}

fn remove(path: &Path) -> Result<(), StoreError> {
    match fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(source) => Err(StoreError::Io {
            path: path.to_owned(),
            source,
        }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn disposable_store(dir: &Path) -> Result<Store, StoreError> {
        Store::open_at(
            dir.to_owned(),
            #[cfg(target_os = "linux")]
            linux::Storage::PrivateFile,
        )
    }

    #[test]
    fn migrating_and_reopening_preserves_the_legacy_identity() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(IDENTITY_FILE);
        let identity = Identity::create("Disposable", "test").unwrap();
        let expected = identity.friend_code();
        write_json(&path, &identity.to_stored()).unwrap();
        for _ in 0..2 {
            let store = disposable_store(dir.path()).unwrap();
            assert_eq!(store.identity.unwrap().friend_code(), expected);
        }
        #[cfg(windows)]
        assert!(read_json::<ProtectedIdentity>(&path).unwrap().is_some());
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(fs::metadata(path).unwrap().permissions().mode() & 0o077, 0);
        }
    }

    #[test]
    fn failed_rotation_does_not_replace_the_active_key_or_touch_a_predictable_temp_file() {
        let dir = tempfile::tempdir().unwrap();
        let mut store = disposable_store(dir.path()).unwrap();
        let decoy = dir.path().join("identity.tmp");
        fs::write(&decoy, b"untouched").unwrap();
        let identity = Identity::create("Disposable", "device").unwrap();
        let code = identity.friend_code();
        store.save_identity(identity).unwrap();
        assert_eq!(fs::read(decoy).unwrap(), b"untouched");
        store.dir = dir.path().join("missing");
        let mut replacement = store.identity.clone().unwrap();
        replacement.rotate().unwrap();
        assert!(store.save_identity(replacement).is_err());
        assert_eq!(store.identity.as_ref().unwrap().friend_code(), code);
        assert_eq!(
            disposable_store(dir.path())
                .unwrap()
                .identity
                .unwrap()
                .friend_code(),
            code
        );
    }

    #[test]
    #[cfg(target_os = "linux")]
    fn concurrent_readers_can_open_a_profile_and_defer_writes() {
        let dir = tempfile::tempdir().unwrap();
        let reader = lock_profile(dir.path(), true).unwrap();
        let mut other = Store::open_at(dir.path().to_owned(), linux::Storage::Keyring).unwrap();
        assert!(matches!(
            other.save_identity(Identity::create("First", "test").unwrap()),
            Err(StoreError::IdentityBusy)
        ));
        drop(reader);
        assert!(other.identity.is_none());
    }

    #[test]
    fn stale_process_cannot_restore_a_rotated_key_by_renaming_or_deleting() {
        let dir = tempfile::tempdir().unwrap();
        let mut first = disposable_store(dir.path()).unwrap();
        let mut before_creation = disposable_store(dir.path()).unwrap();
        let original = Identity::create("Original", "test").unwrap();
        first.save_identity(original.clone()).unwrap();
        assert!(matches!(
            before_creation.save_identity(Identity::create("Other", "test").unwrap()),
            Err(StoreError::IdentityChanged)
        ));
        let mut stale = disposable_store(dir.path()).unwrap();
        let mut rotated = original.clone();
        rotated.rotate().unwrap();
        first.save_identity(rotated.clone()).unwrap();
        let path = dir.path().join(IDENTITY_FILE);
        let saved = fs::read(&path).unwrap();
        let mut rename = original.clone();
        rename.set_display_name("Stale");
        assert!(matches!(
            stale.save_identity(rename),
            Err(StoreError::IdentityChanged)
        ));
        assert_eq!(stale.identity.as_ref().unwrap().display_name(), "Original");
        stale.identity = None;
        assert!(matches!(
            stale.persist_identity(),
            Err(StoreError::IdentityChanged)
        ));
        assert_eq!(fs::read(&path).unwrap(), saved);
        assert_eq!(
            disposable_store(dir.path())
                .unwrap()
                .identity
                .unwrap()
                .public_key(),
            rotated.public_key()
        );
    }

    #[test]
    fn exclusive_write_is_short_lived_and_failed_attempts_can_retry() {
        let dir = tempfile::tempdir().unwrap();
        let mut store = disposable_store(dir.path()).unwrap();
        let other = disposable_store(dir.path()).unwrap();
        store.identity = Some(Identity::create("First", "device").unwrap());
        let lock = lock_profile(dir.path(), false).unwrap();
        assert!(matches!(
            store.persist_identity(),
            Err(StoreError::IdentityBusy)
        ));
        drop(lock);
        store.persist_identity().unwrap();
        store.identity.as_mut().unwrap().rotate().unwrap();
        store.persist_identity().unwrap();
        let mut stale = disposable_store(dir.path()).unwrap();
        store.identity = None;
        store.persist_identity().unwrap();
        assert!(matches!(
            stale.save_identity(stale.identity.clone().unwrap()),
            Err(StoreError::IdentityChanged)
        ));
        assert!(other.identity.is_none());
        assert!(disposable_store(dir.path()).unwrap().identity.is_none());
    }

    #[test]
    fn unreadable_identity_is_never_silently_replaced() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(IDENTITY_FILE);
        let broken = br#"{"dpapi_current_user_v1":"AAAA"}"#;
        fs::write(&path, broken).unwrap();
        assert!(disposable_store(dir.path()).is_err());
        assert_eq!(fs::read(path).unwrap(), broken);
    }
}
