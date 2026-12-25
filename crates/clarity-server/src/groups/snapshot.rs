//! Operator-only snapshot commands. Never start listeners, load service
//! secrets, migrate a database or replace an existing file.
use super::store::MIGRATIONS;
use anyhow::{Context, Result, ensure};
use rusqlite::{
    Connection, OpenFlags,
    backup::{Backup, StepResult},
};
use sha2::{Digest, Sha256};
use std::{
    ffi::OsString,
    fs::{self, File, OpenOptions},
    io,
    path::{Path, PathBuf},
    time::Duration,
};
use uuid::Uuid;

/// Print only the SHA-256 of a successfully published or verified standalone file.
pub fn command(args: &[OsString]) -> Result<()> {
    let digest = match args {
        [flag, src, dst] if flag == "--groups-backup" => backup(src.as_ref(), dst.as_ref())?,
        [flag, src, hash] if flag == "--groups-verify" => {
            verify_archive(src.as_ref(), hash.to_str().context("invalid SHA-256")?)?
        }
        [flag, src, dst, hash] if flag == "--groups-restore" => restore(
            src.as_ref(),
            dst.as_ref(),
            hash.to_str().context("invalid SHA-256")?,
        )?,
        [flag, src, dst, hash] if flag == "--groups-restore-retire-codes" => {
            restore_retiring_codes(
                src.as_ref(),
                dst.as_ref(),
                hash.to_str().context("invalid SHA-256")?,
            )?
        }
        _ => anyhow::bail!(
            "expected --groups-backup SOURCE NEW_FILE, --groups-verify SNAPSHOT SHA256, --groups-restore SNAPSHOT NEW_FILE SHA256 or --groups-restore-retire-codes SNAPSHOT NEW_FILE SHA256"
        ),
    };
    println!("{digest}");
    Ok(())
}

fn open(path: &Path, flags: OpenFlags) -> Result<Connection> {
    let db = Connection::open_with_flags(path, flags | OpenFlags::SQLITE_OPEN_NO_MUTEX)?;
    db.busy_timeout(Duration::from_secs(2))?;
    db.execute_batch("PRAGMA trusted_schema=OFF; PRAGMA temp_store=MEMORY;")?;
    Ok(db)
}

fn schema(db: &Connection) -> Result<Vec<String>> {
    let mut query = db.prepare("SELECT sql FROM sqlite_schema WHERE sql IS NOT NULL AND name NOT GLOB 'sqlite_*' ORDER BY type,name")?;
    Ok(query
        .query_map([], |row| Ok(row.get::<_, String>(0)?.replace("\r\n", "\n")))?
        .collect::<rusqlite::Result<_>>()?)
}

fn verified_snapshot(path: &Path) -> Result<(Connection, usize)> {
    let db = open(path, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    let journal: String = db.query_row("PRAGMA journal_mode", [], |row| row.get(0))?;
    ensure!(journal == "delete", "expected a standalone snapshot");
    let version: usize = db.query_row("PRAGMA user_version", [], |row| row.get(0))?;
    ensure!(
        (1..=MIGRATIONS.len()).contains(&version),
        "unsupported groups schema"
    );
    let reference = Connection::open_in_memory()?;
    reference.execute_batch("PRAGMA foreign_keys=ON; PRAGMA trusted_schema=OFF;")?;
    for script in &MIGRATIONS[..version] {
        reference.execute_batch(script)?;
    }
    ensure!(
        schema(&db)? == schema(&reference)?,
        "unexpected groups schema"
    );
    let check: String = db.query_row("PRAGMA integrity_check(1)", [], |row| row.get(0))?;
    ensure!(check == "ok", "SQLite integrity check failed");
    ensure!(
        !db.prepare("PRAGMA foreign_key_check")?.exists([])?,
        "broken group references"
    );
    Ok((db, version))
}

fn validate_digest(expected: &str) -> Result<()> {
    ensure!(
        expected.len() == 64 && expected.bytes().all(|b| b.is_ascii_hexdigit()),
        "invalid SHA-256"
    );
    Ok(())
}

fn checksum(mut file: File, expected: Option<&str>) -> Result<String> {
    let mut hash = Sha256::new();
    io::copy(&mut file, &mut hash)?;
    let digest = format!("{:x}", hash.finalize());
    if let Some(expected) = expected {
        ensure!(
            digest.eq_ignore_ascii_case(expected),
            "snapshot SHA-256 mismatch"
        );
    }
    Ok(digest)
}

/// Run the costly content checks separately so a damaged source can still
/// be preserved. The operator supplies a private, immutable snapshot.
pub(super) fn verify_archive(path: &Path, expected: &str) -> Result<String> {
    validate_digest(expected)?;
    ensure!(path.is_file(), "missing backup");
    standalone(path)?;
    let digest = checksum(File::open(path)?, Some(expected))?;
    let (db, version) = verified_snapshot(path)?;
    ensure!(
        !db.prepare("SELECT 1 FROM members JOIN bans USING(group_id,code)")?
            .exists([])?,
        "conflicting membership and ban"
    );
    if version >= 15 {
        super::store::files::verify_attachments(&db)?;
    }
    super::store::media::verify_media(&db)?;
    Ok(digest)
}

pub(super) fn backup(source: &Path, destination: &Path) -> Result<String> {
    ensure!(source.is_file(), "missing groups database");
    let source = open(source, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    let stage = Stage::new(destination)?;
    {
        let mut target = open(&stage.0, OpenFlags::SQLITE_OPEN_READ_WRITE)?;
        // One SQLite read snapshot includes committed WAL frames. Busy or
        // locked must fail instead of publishing a partial copy.
        {
            let copy = Backup::new(&source, &mut target)?;
            ensure!(
                matches!(copy.step(-1)?, StepResult::Done),
                "database busy during snapshot"
            );
        }
        let journal: String =
            target.query_row("PRAGMA journal_mode=DELETE", [], |row| row.get(0))?;
        ensure!(journal == "delete", "could not finalize snapshot");
        target.close().map_err(|(_, error)| error)?;
    }
    stage.publish(destination, None)
}

fn stage_restore(source: &Path, destination: &Path, expected: &str) -> Result<Stage> {
    validate_digest(expected)?;
    ensure!(source.is_file(), "missing backup");
    standalone(source)?;
    let stage = Stage::new(destination)?;
    let mut input = File::open(source)?;
    let mut output = OpenOptions::new().write(true).open(&stage.0)?;
    io::copy(&mut input, &mut output)?;
    Ok(stage)
}

pub(super) fn restore(source: &Path, destination: &Path, expected: &str) -> Result<String> {
    stage_restore(source, destination, expected)?.publish(destination, Some(expected))
}

/// A one-use code spent after backup would otherwise become usable again.
/// Verify the staged bytes before mutation. Never publish a partially
/// reconciled copy or change the operator's original snapshot.
fn restore_retiring_codes(source: &Path, destination: &Path, expected: &str) -> Result<String> {
    let stage = stage_restore(source, destination, expected)?;
    verify_archive(&stage.0, expected)?;
    let mut db = open(&stage.0, OpenFlags::SQLITE_OPEN_READ_WRITE)?;
    db.execute_batch("PRAGMA foreign_keys=ON; PRAGMA synchronous=FULL;")?;
    let tx = db.transaction()?;
    tx.execute("DELETE FROM invites", [])?;
    // Recovery tokens first appeared in schema 3. Do not migrate during restore.
    if tx.query_row("PRAGMA user_version", [], |row| row.get::<_, usize>(0))? >= 3 {
        tx.execute("DELETE FROM recovery_tokens", [])?;
    }
    tx.commit()?;
    db.close().map_err(|(_, error)| error)?;
    stage.publish(destination, None)
}

const SIDECARS: [&str; 3] = ["-wal", "-shm", "-journal"];

fn sidecar(path: &Path, suffix: &str) -> PathBuf {
    let mut name = path.as_os_str().to_owned();
    name.push(suffix);
    name.into()
}

fn absent(path: &Path) -> io::Result<bool> {
    // A dangling symlink is still a directory entry SQLite may follow later.
    match fs::symlink_metadata(path) {
        Ok(_) => Ok(false),
        Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(true),
        Err(err) => Err(err),
    }
}

fn standalone(path: &Path) -> Result<()> {
    for suffix in SIDECARS {
        ensure!(absent(&sidecar(path, suffix))?, "unexpected SQLite sidecar");
    }
    Ok(())
}

// Keep an unpublished copy in the destination directory. The caller owns
// this private directory exclusively. A hard link publishes without clobbering.
struct Stage(PathBuf);

impl Stage {
    fn new(destination: &Path) -> Result<Self> {
        let name = destination
            .file_name()
            .context("missing destination name")?
            .to_string_lossy()
            .to_ascii_lowercase();
        ensure!(
            !SIDECARS.iter().any(|suffix| name.ends_with(suffix)),
            "reserved SQLite suffix"
        );
        ensure!(absent(destination)?, "destination already exists");
        standalone(destination)?;
        let path = destination.with_file_name(format!(".clarity-{}.partial", Uuid::new_v4()));
        let mut options = OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        options.open(&path)?;
        Ok(Self(path))
    }

    fn publish(self, destination: &Path, expected: Option<&str>) -> Result<String> {
        let file = OpenOptions::new().read(true).write(true).open(&self.0)?;
        file.sync_all()?;
        let digest = checksum(file, expected)?;
        standalone(&self.0)?;
        verified_snapshot(&self.0)?;
        standalone(destination)?;
        fs::hard_link(&self.0, destination).context("cannot publish to a fresh file")?;
        drop(self);
        #[cfg(unix)]
        {
            let dir = destination
                .parent()
                .filter(|p| !p.as_os_str().is_empty())
                .unwrap_or(Path::new("."));
            File::open(dir)?
                .sync_all()
                .context("published but directory sync failed")?;
        }
        Ok(digest)
    }
}

impl Drop for Stage {
    fn drop(&mut self) {
        for suffix in SIDECARS {
            let _ = fs::remove_file(sidecar(&self.0, suffix));
        }
        let _ = fs::remove_file(&self.0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::groups::store::Store;

    #[test]
    fn snapshot_checks_all_supported_migration_prefixes_and_rejects_altered_schema() {
        let source = std::env::temp_dir().join(format!("clarity-{}.db", Uuid::new_v4()));
        let dest = source.with_extension("snapshot");
        let db = Connection::open(&source).unwrap();
        for (index, migration) in MIGRATIONS.iter().enumerate() {
            db.execute_batch(&migration.replace("\r\n", "\n")).unwrap();
            assert_eq!(
                db.query_row("PRAGMA user_version", [], |r| r.get::<_, usize>(0))
                    .unwrap(),
                index + 1
            );
            let digest = backup(&source, &dest).unwrap();
            assert_eq!(
                verify_archive(&dest, &digest.to_uppercase()).unwrap(),
                digest
            );
            let restored = source.with_extension("retired");
            let output = restore_retiring_codes(&dest, &restored, &digest).unwrap();
            let (copy, version) = verified_snapshot(&restored).unwrap();
            assert_eq!(version, index + 1);
            drop(copy);
            assert_eq!(verify_archive(&restored, &output).unwrap(), output);
            fs::remove_file(restored).unwrap();
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                assert_eq!(dest.metadata().unwrap().permissions().mode() & 0o077, 0);
            }
            fs::remove_file(&dest).unwrap();
        }
        db.execute_batch(
            "PRAGMA foreign_keys=OFF; INSERT INTO bans(group_id,code) VALUES('unknown','missing')",
        )
        .unwrap();
        assert!(backup(&source, &dest).is_err());
        assert!(!dest.exists());
        db.execute_batch("DELETE FROM bans; DROP TRIGGER clear_attachment")
            .unwrap();
        assert!(backup(&source, &dest).is_err());
        assert!(!dest.exists());
        db.execute_batch("PRAGMA user_version=9999").unwrap();
        assert!(backup(&source, &dest).is_err());
        assert!(!dest.exists());
        drop(db);
        fs::remove_file(source).unwrap();
    }

    #[test]
    fn snapshot_never_clobbers_data_or_publishes_after_checksum_failure() {
        let dir = std::env::temp_dir().join(format!("clarity-{}", Uuid::new_v4()));
        fs::create_dir(&dir).unwrap();
        let db = dir.join("groups.db");
        let archive = dir.join("backup");
        let dest = dir.join("new.db");
        assert!(backup(&db, &archive).is_err());
        assert!(!db.exists());
        drop(Store::open(&db).unwrap());
        let digest = backup(&db, &archive).unwrap();
        assert!(backup(&db, &archive).is_err());
        assert!(restore(&archive, &db, &digest).is_err());
        assert!(restore_retiring_codes(&archive, &db, &digest).is_err());
        assert!(restore_retiring_codes(&archive, &dest, &"0".repeat(64)).is_err());
        assert!(!dest.exists());
        for suffix in SIDECARS {
            let stale = sidecar(&dest, suffix);
            fs::write(&stale, b"preserve").unwrap();
            assert!(restore(&archive, &dest, &digest).is_err());
            assert!(backup(&db, &dest).is_err());
            assert_eq!(fs::read(&stale).unwrap(), b"preserve");
            fs::remove_file(stale).unwrap();
        }
        #[cfg(unix)]
        {
            let link = sidecar(&dest, "-wal");
            std::os::unix::fs::symlink(dir.join("missing"), &link).unwrap();
            assert!(restore(&archive, &dest, &digest).is_err());
            assert!(link.is_symlink());
            fs::remove_file(link).unwrap();
        }
        let stage = Stage::new(&dest).unwrap();
        fs::copy(&archive, &stage.0).unwrap();
        fs::write(&dest, b"raced").unwrap();
        assert!(stage.publish(&dest, Some(&digest)).is_err());
        assert_eq!(fs::read(&dest).unwrap(), b"raced");
        fs::remove_file(&dest).unwrap();
        fs::write(&archive, b"truncated").unwrap();
        assert!(restore(&archive, &dest, &digest).is_err());
        let digest = format!("{:x}", Sha256::digest(b"truncated"));
        assert!(restore(&archive, &dest, &digest).is_err());
        assert!(!dest.exists());
        // Opening a WAL database read-only may create empty source
        // sidecars. Only SQLite's last writer may clean them up.
        drop(Store::open(&db).unwrap());
        fs::remove_file(db).unwrap();
        fs::remove_file(archive).unwrap();
        fs::remove_dir(dir).unwrap();
    }
}
