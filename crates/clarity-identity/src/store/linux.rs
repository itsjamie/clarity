//! Optional Secret Service storage. A protected file is authoritative even
//! when opened by a process that did not opt in to migration.
use super::{Identity, Path, StoreError, StoredIdentity, read_json, remove, write_json};
use base64::{Engine as _, engine::general_purpose::URL_SAFE_NO_PAD};
use ring::rand::{SecureRandom, SystemRandom};
use serde::{Deserialize, Serialize};
use zeroize::Zeroizing;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Storage {
    PrivateFile,
    Keyring,
}

#[cfg(target_os = "linux")]
impl Storage {
    pub(super) fn from_env() -> Result<Self, StoreError> {
        match std::env::var("CLARITY_IDENTITY_STORAGE") {
            Err(std::env::VarError::NotPresent) => Ok(Self::PrivateFile),
            Ok(value) if value == "file" => Ok(Self::PrivateFile),
            Ok(value) if value == "secret-service" => Ok(Self::Keyring),
            _ => Err(StoreError::StorageSetting),
        }
    }
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Reference {
    secret_service_v1: [u8; 16],
    public_key: [u8; 32],
    display_name: String,
    device_name: String,
    created_at: u64,
}

impl Reference {
    fn id(&self) -> String {
        format!("v1-{}", URL_SAFE_NO_PAD.encode(self.secret_service_v1))
    }
}

#[derive(Deserialize)]
#[serde(untagged)]
enum File {
    Protected(Reference),
    Local(StoredIdentity),
}

/// Check the prior key before any Secret Service mutation. A protected
/// reference carries the public key, so ordinary edits need no prompt.
pub(super) fn saved_key(path: &Path) -> Result<Option<[u8; 32]>, StoreError> {
    match read_json::<File>(path)? {
        None => Ok(None),
        Some(File::Protected(reference)) => Ok(Some(reference.public_key)),
        Some(File::Local(stored)) => Identity::from_stored(stored)
            .map(|identity| Some(identity.public_key()))
            .map_err(|_| StoreError::Corrupt {
                path: path.to_owned(),
            }),
    }
}

pub(super) trait Service {
    fn store(&self, id: &str, key: &str) -> Result<(), StoreError>;
    fn lookup(&self, id: &str) -> Result<Zeroizing<String>, StoreError>;
    fn clear(&self, id: &str) -> Result<(), StoreError>;
}

#[cfg(target_os = "linux")]
pub(super) struct SecretTool;

#[cfg(target_os = "linux")]
impl SecretTool {
    fn command(
        action: &str,
        id: &str,
        input: Option<&str>,
    ) -> Result<Zeroizing<Vec<u8>>, StoreError> {
        use std::io::Write;
        use std::process::{Command, Stdio};
        let mut cmd = Command::new("/usr/bin/timeout");
        cmd.args(["-k", "2s", "15s", "/usr/bin/secret-tool", action]);
        if input.is_some() {
            cmd.arg("--label=Clarity Share identity");
        }
        let mut child = cmd
            .args(["application", "clarity-share", "identity", id])
            .stdin(if input.is_some() {
                Stdio::piped()
            } else {
                Stdio::null()
            })
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|_| StoreError::Keyring)?;
        // Drop stdin before waiting. A trailing newline would become part
        // of the secret. Always reap the process even if writing failed.
        let sent = match input {
            Some(key) => child
                .stdin
                .take()
                .is_some_and(|mut pipe| pipe.write_all(key.as_bytes()).is_ok()),
            None => true,
        };
        let output = child.wait_with_output().map_err(|_| StoreError::Keyring)?;
        let bytes = Zeroizing::new(output.stdout);
        if !sent || !output.status.success() {
            return Err(StoreError::Keyring);
        }
        Ok(bytes)
    }
}

#[cfg(target_os = "linux")]
impl Service for SecretTool {
    fn store(&self, id: &str, key: &str) -> Result<(), StoreError> {
        Self::command("store", id, Some(key)).map(drop)
    }
    fn lookup(&self, id: &str) -> Result<Zeroizing<String>, StoreError> {
        let bytes = Self::command("lookup", id, None)?;
        let key = std::str::from_utf8(&bytes).map_err(|_| StoreError::Keyring)?;
        Ok(Zeroizing::new(key.to_owned()))
    }
    fn clear(&self, id: &str) -> Result<(), StoreError> {
        Self::command("clear", id, None).map(drop)
    }
}

pub(super) fn load(
    path: &Path,
    preferred: Storage,
    service: &impl Service,
) -> Result<(Option<Identity>, Storage), StoreError> {
    let corrupt = || StoreError::Corrupt {
        path: path.to_owned(),
    };
    match read_json::<File>(path)? {
        None => Ok((None, preferred)),
        Some(File::Local(stored)) => {
            let identity = Identity::from_stored(stored).map_err(|_| corrupt())?;
            if preferred == Storage::Keyring {
                save(path, &identity, preferred, service)?;
            }
            Ok((Some(identity), preferred))
        }
        Some(File::Protected(reference)) => {
            let mut key = service.lookup(&reference.id())?;
            let identity = Identity::from_stored(StoredIdentity {
                key: std::mem::take(&mut key),
                display_name: reference.display_name,
                device_name: reference.device_name,
                created_at: reference.created_at,
            })
            .map_err(|_| StoreError::Keyring)?;
            if reference.public_key != identity.public_key() {
                return Err(StoreError::Keyring);
            }
            Ok((Some(identity), Storage::Keyring))
        }
    }
}

pub(super) fn save(
    path: &Path,
    identity: &Identity,
    storage: Storage,
    service: &impl Service,
) -> Result<(), StoreError> {
    // Recheck the disk format so an older, still running file-backed
    // process cannot write a plaintext identity after migration.
    let previous = match read_json::<File>(path)? {
        Some(File::Protected(previous)) => Some(previous),
        _ => None,
    };
    let mut stored = identity.to_stored();
    if storage == Storage::PrivateFile && previous.is_none() {
        return write_json(path, &stored);
    }
    let mut reference = Reference {
        secret_service_v1: [0; 16],
        public_key: identity.public_key(),
        display_name: std::mem::take(&mut stored.display_name),
        device_name: std::mem::take(&mut stored.device_name),
        created_at: stored.created_at,
    };
    if let Some(old) = &previous
        && old.public_key == reference.public_key
    {
        // Editing profile names needs no keyring round trip.
        reference.secret_service_v1 = old.secret_service_v1;
        return write_json(path, &reference);
    }
    SystemRandom::new()
        .fill(&mut reference.secret_service_v1)
        .map_err(|_| StoreError::Keyring)?;
    let id = reference.id();
    // Stage under a fresh identifier and verify before committing. The old
    // entry remains usable on every failure before the atomic replacement.
    service.store(&id, &stored.key)?;
    let commit = service.lookup(&id).and_then(|returned| {
        if *returned != stored.key {
            return Err(StoreError::Keyring);
        }
        write_json(path, &reference)
    });
    if let Err(error) = commit {
        let _ = service.clear(&id);
        return Err(error);
    }
    if let Some(old) = previous {
        let _ = service.clear(&old.id());
    }
    Ok(())
}

pub(super) fn delete(path: &Path, service: &impl Service) -> Result<(), StoreError> {
    let previous = read_json::<File>(path)?;
    remove(path)?;
    if let Some(File::Protected(old)) = previous {
        service.clear(&old.id())?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{cell::RefCell, collections::HashMap, fs};

    #[derive(Default)]
    struct Fake {
        keys: RefCell<HashMap<String, String>>,
        fail_readback: bool,
    }

    impl Service for Fake {
        fn store(&self, id: &str, key: &str) -> Result<(), StoreError> {
            assert!(
                self.keys
                    .borrow_mut()
                    .insert(id.into(), key.into())
                    .is_none()
            );
            Ok(())
        }
        fn lookup(&self, id: &str) -> Result<Zeroizing<String>, StoreError> {
            if self.fail_readback {
                return Err(StoreError::Keyring);
            }
            self.keys
                .borrow()
                .get(id)
                .cloned()
                .map(Zeroizing::new)
                .ok_or(StoreError::Keyring)
        }
        fn clear(&self, id: &str) -> Result<(), StoreError> {
            self.keys.borrow_mut().remove(id);
            Ok(())
        }
    }

    fn migrate_rotate_delete(service: &impl Service) {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("identity.json");
        let mut identity = Identity::create("Test", "device").unwrap();
        save(&path, &identity, Storage::PrivateFile, service).unwrap();
        assert_eq!(saved_key(&path).unwrap(), Some(identity.public_key()));
        let (migrated, mode) = load(&path, Storage::Keyring, service).unwrap();
        assert_eq!(mode, Storage::Keyring);
        assert_eq!(saved_key(&path).unwrap(), Some(identity.public_key()));
        assert_eq!(migrated.unwrap().public_key(), identity.public_key());
        let original_id = read_json::<Reference>(&path).unwrap().unwrap().id();
        identity.set_display_name("Renamed");
        save(&path, &identity, Storage::PrivateFile, service).unwrap();
        assert_eq!(
            read_json::<Reference>(&path).unwrap().unwrap().id(),
            original_id
        );
        identity.rotate().unwrap();
        save(&path, &identity, mode, service).unwrap();
        assert!(service.lookup(&original_id).is_err());
        let (restored, mode) = load(&path, Storage::PrivateFile, service).unwrap();
        let restored = restored.unwrap();
        assert_eq!(mode, Storage::Keyring);
        assert_eq!(restored.public_key(), identity.public_key());
        assert_eq!(restored.display_name(), "Renamed");
        delete(&path, service).unwrap();
        assert!(!path.exists());
    }

    #[test]
    fn protected_profiles_stay_protected_through_metadata_edits_rotation_and_reopen() {
        let service = Fake::default();
        migrate_rotate_delete(&service);
        assert!(service.keys.borrow().is_empty());
    }

    #[test]
    fn failed_migration_and_rotation_preserve_the_previous_identity_and_clean_staging() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("identity.json");
        let mut service = Fake::default();
        let mut identity = Identity::create("Test", "device").unwrap();
        let original = identity.public_key();
        write_json(&path, &identity.to_stored()).unwrap();
        let legacy = fs::read(&path).unwrap();
        service.fail_readback = true;
        assert!(load(&path, Storage::Keyring, &service).is_err());
        assert_eq!(fs::read(&path).unwrap(), legacy);
        assert!(service.keys.borrow().is_empty());
        service.fail_readback = false;
        load(&path, Storage::Keyring, &service).unwrap();
        let protected = fs::read(&path).unwrap();
        service.fail_readback = true;
        assert!(load(&path, Storage::PrivateFile, &service).is_err());
        identity.rotate().unwrap();
        assert!(save(&path, &identity, Storage::Keyring, &service).is_err());
        assert_eq!(service.keys.borrow().len(), 1);
        assert_eq!(fs::read(&path).unwrap(), protected);
        service.fail_readback = false;
        let (restored, _) = load(&path, Storage::PrivateFile, &service).unwrap();
        assert_eq!(restored.unwrap().public_key(), original);
        let id = read_json::<Reference>(&path).unwrap().unwrap().id();
        service
            .keys
            .borrow_mut()
            .insert(id, identity.to_stored().key.clone());
        assert!(load(&path, Storage::Keyring, &service).is_err());
    }

    #[cfg(target_os = "linux")]
    #[test]
    #[ignore = "requires a disposable CI D-Bus session and keyring"]
    fn isolated_linux_keyring() {
        assert_eq!(
            std::env::var("CLARITY_DISPOSABLE_KEYRING").as_deref(),
            Ok("1")
        );
        migrate_rotate_delete(&SecretTool);
    }
}
