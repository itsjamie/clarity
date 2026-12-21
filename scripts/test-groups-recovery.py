"""Linux CLI rehearsal with synthetic data, no listeners or deployment configuration."""
import hashlib
from pathlib import Path
import re
import resource
import signal
import sqlite3
import subprocess
import sys
import tempfile


def limit_file():
    # Fail writes to a single file without filling a shared filesystem.
    signal.signal(signal.SIGXFSZ, signal.SIG_IGN)
    resource.setrlimit(resource.RLIMIT_FSIZE, (65536, 65536))


def run(binary, *args, limited=False):
    result = subprocess.run(
        [binary, *args], capture_output=True, timeout=30,
        preexec_fn=limit_file if limited else None,
    )
    if limited:
        if result.returncode != 1 or result.stdout:
            raise RuntimeError("write limit did not produce a clean failure")
    elif result.returncode:
        raise RuntimeError("snapshot command failed")
    return result.stdout.decode().strip()


def schema(db):
    root = Path(__file__).resolve().parents[1] / "crates/clarity-server/src/groups"
    migrations = {}
    for path in root.glob("*.sql"):
        sql = path.read_text(encoding="utf-8")
        version = re.search(r"PRAGMA user_version\s*=\s*(\d+)", sql)
        if not version or int(version[1]) in migrations:
            raise RuntimeError("missing or duplicate migration version")
        migrations[int(version[1])] = sql
    for version in range(1, len(migrations) + 1):
        db.executescript(migrations[version])


def drill(binary, root):
    live = root / "live.db"
    archive = root / "snapshot.db"
    fresh = root / "new"
    fresh.mkdir()
    target = fresh / "restored.db"
    db = sqlite3.connect(live)
    db.executescript("PRAGMA journal_mode=WAL; PRAGMA wal_autocheckpoint=0; PRAGMA foreign_keys=ON;")
    schema(db)
    payload = b"synthetic content " * 16384
    db.execute("INSERT INTO identities VALUES('clr-AAAA-AAAA',zeroblob(32))")
    db.execute("INSERT INTO groups VALUES('group','Friends','clr-AAAA-AAAA')")
    db.execute("INSERT INTO members(group_id,code) VALUES('group','clr-AAAA-AAAA')")
    db.execute("INSERT INTO channels VALUES('chat','group','General','text')")
    db.execute("""INSERT INTO channel_messages(id,channel,author,signer,nonce,body,sent_at)
        VALUES(?, 'chat', 'clr-AAAA-AAAA', 'clr-AAAA-AAAA', ?, 'synthetic post', 1)""",
               ("1" * 36, "2" * 36))
    db.execute("INSERT INTO attachments VALUES(1,4102444800,'test.txt','text',?,NULL)", (payload,))
    db.commit()
    db.execute("DELETE FROM attachments")
    run(binary, "--groups-backup", live, archive, limited=True)
    if archive.exists() or list(root.glob(".clarity-*")):
        raise RuntimeError("partial backup survived")
    digest = run(binary, "--groups-backup", live, archive)
    if digest != hashlib.sha256(archive.read_bytes()).hexdigest():
        raise RuntimeError("unexpected digest")
    db.commit()
    db.close()
    live.unlink()
    run(binary, "--groups-restore", archive, target, digest, limited=True)
    if list(fresh.iterdir()):
        raise RuntimeError("partial restore survived")
    if run(binary, "--groups-restore", archive, target, digest) != digest:
        raise RuntimeError("restored digest mismatch")
    if target.stat().st_mode & 0o077:
        raise RuntimeError("restore permissions too broad")
    restored = sqlite3.connect(target)
    row = restored.execute("""SELECT body, payload FROM channel_messages
        JOIN attachments USING(sequence) JOIN channels ON channels.id=channel
        JOIN members ON members.group_id=channels.group_id AND members.code=author""").fetchone()
    if row != ("synthetic post", payload):
        raise RuntimeError("lost history, membership or bytes")
    restored.close()
    print("Passed WAL snapshot, limited writes, retry, checksum, permissions and restore")


if __name__ == "__main__":
    with tempfile.TemporaryDirectory(prefix="clarity-recovery-") as directory:
        drill(Path(sys.argv[1]).resolve(strict=True), Path(directory))
