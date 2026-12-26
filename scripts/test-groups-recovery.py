"""CLI rehearsal with synthetic data, no listeners or deployment configuration."""
import argparse
from contextlib import closing
import hashlib
import os
from pathlib import Path
import re
import signal
import sqlite3
import subprocess
import tempfile

if os.name == "posix":
    import resource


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


def schema(db, through=None):
    root = Path(__file__).resolve().parents[1] / "crates/clarity-server/src/groups"
    migrations = {}
    for path in root.glob("*.sql"):
        sql = path.read_text(encoding="utf-8")
        version = re.search(r"PRAGMA user_version\s*=\s*(\d+)", sql)
        if not version or int(version[1]) in migrations:
            raise RuntimeError("missing or duplicate migration version")
        migrations[int(version[1])] = sql
    for version in range(1, (through or len(migrations)) + 1):
        db.executescript(migrations[version])


def disk_full(image, source, digest):
    """Exercise actual ENOSPC without filling a host filesystem."""
    for action in ("backup", "restore", "restore-retire-codes"):
        args = ["--groups-" + action, "/source.db", "/out/result.db"]
        if action != "backup":
            args.append(digest)
        for size in ("64k", "8m"):
            result = subprocess.run([
                "docker", "run", "--rm", "--pull=never", "--network=none",
                "--read-only", "--cap-drop=ALL", "--security-opt=no-new-privileges",
                "--memory=128m", "--pids-limit=32", "--cpus=1",
                "--user", f"{os.getuid()}:{os.getgid()}",
                "--mount", f"type=bind,src={source},dst=/source.db,readonly",
                "--tmpfs", f"/out:rw,noexec,nosuid,nodev,size={size},mode=0700,uid={os.getuid()}",
                image, *args,
            ], capture_output=True, timeout=30)
            if size == "64k":
                errors = result.stderr.lower()
                if (result.returncode != 1 or result.stdout or
                        not any(msg in errors for msg in (b"database or disk is full", b"no space left", b"diskfull"))):
                    raise RuntimeError(f"{action} expected disk full, got {result.stderr[:300]!r}")
            elif (result.returncode or not re.fullmatch(rb"[a-f0-9]{64}", result.stdout.strip()) or
                  (action == "restore" and result.stdout.strip().decode() != digest)):
                raise RuntimeError(f"{action} retry failed: {result.stderr[:300]!r}")
        print(f"Passed {action} on 64 KiB full volume and 8 MiB retry")


def verify_contents(binary, archive, digest):
    if run(binary, "--groups-verify", archive, digest) != digest:
        raise RuntimeError("verification digest mismatch")
    copy = archive.with_name("check.db")
    for change, error in (
        ("UPDATE attachments SET payload=x'FF'", b"invalid attachment content or name"),
        ("UPDATE attachments SET name='private.exe'", b"invalid attachment content or name"),
        ("UPDATE attachments SET kind='png'", b"attachment type mismatch"),
        ("UPDATE attachments SET preview=x'00'", b"attachment preview mismatch"),
        ("UPDATE channels SET kind='voice'", b"attachment on deleted or non-text post"),
        ("INSERT INTO bans(group_id,code) SELECT group_id,code FROM members", b"conflicting membership and ban"),
        ("UPDATE attachments SET payload=NULL,name=NULL,kind=NULL", None),
    ):
        copy.write_bytes(archive.read_bytes())
        db = sqlite3.connect(copy)
        try:
            db.execute(change)
            db.commit()
            if db.execute("PRAGMA integrity_check").fetchone() != ("ok",):
                raise RuntimeError("invalid structural fixture")
        finally:
            db.close()
        before = copy.read_bytes()
        actual = hashlib.sha256(before).hexdigest()
        for expected, reason in ((digest, b"snapshot SHA-256 mismatch"), (actual, error)):
            result = subprocess.run([binary, "--groups-verify", copy, expected],
                                    capture_output=True, timeout=30)
            if reason is None:
                if result.returncode or result.stdout.strip() != actual.encode():
                    raise RuntimeError("expiry marker rejected")
            elif (result.returncode != 1 or result.stdout or
                  result.stderr.strip() != b"Error: " + reason):
                raise RuntimeError("unexpected snapshot verification failure mode")
            if reason is not None:
                dest = copy.with_name("rejected.db")
                rejected = subprocess.run(
                    [binary, "--groups-restore-retire-codes", copy, dest, expected],
                    capture_output=True, timeout=30)
                if (rejected.returncode != 1 or rejected.stdout or dest.exists() or
                        rejected.stderr.strip() != b"Error: " + reason or
                        list(copy.parent.glob(".clarity-*"))):
                    raise RuntimeError("restore failed to reject invalid input cleanly")
            if copy.read_bytes() != before or list(copy.parent.glob("check.db-*")):
                raise RuntimeError("verification modified the snapshot or created sidecars")
    print("Passed read-only checks for checksum, attachments, expiry and conflicting access")


def seed(db, version=None):
    schema(db, version)
    payload = b"synthetic content " * 16384
    db.execute("INSERT INTO identities VALUES('clr-AAAA-AAAA',zeroblob(32))")
    db.execute("INSERT INTO groups VALUES('group','Friends','clr-AAAA-AAAA')")
    db.execute("INSERT INTO members(group_id,code) VALUES('group','clr-AAAA-AAAA')")
    db.execute("INSERT INTO channels VALUES('chat','group','General','text')")
    db.execute("""INSERT INTO channel_messages(id,channel,author,signer,nonce,body,sent_at)
        VALUES(?, 'chat', 'clr-AAAA-AAAA', 'clr-AAAA-AAAA', ?, 'synthetic post', 1)""",
               ("1" * 36, "2" * 36))
    if version is None or version >= 15:
        db.execute("INSERT INTO attachments VALUES(1,4102444800,'test.txt','text',?,NULL)", (payload,))
    db.commit()
    return payload


def drill(binary, root, image=None):
    live = root / "live.db"
    archive = root / "snapshot.db"
    fresh = root / "new"
    fresh.mkdir()
    target = fresh / "restored.db"
    db = sqlite3.connect(live)
    db.executescript("PRAGMA journal_mode=WAL; PRAGMA wal_autocheckpoint=0; PRAGMA foreign_keys=ON;")
    payload = seed(db)
    db.execute("""INSERT INTO invites(id,group_id,issuer,digest,expires_at)
        VALUES('pending','group','clr-AAAA-AAAA',?,4102444800)""", (os.urandom(32),))
    db.execute("INSERT INTO recovery_tokens VALUES('clr-AAAA-AAAA',?)", (os.urandom(32),))
    db.commit()
    db.execute("DELETE FROM attachments")
    if os.name == "posix":
        run(binary, "--groups-backup", live, archive, limited=True)
        if archive.exists() or list(root.glob(".clarity-*")):
            raise RuntimeError("partial backup survived")
    digest = run(binary, "--groups-backup", live, archive)
    if digest != hashlib.sha256(archive.read_bytes()).hexdigest():
        raise RuntimeError("unexpected digest")
    db.commit()
    db.close()
    live.unlink()
    verify_contents(binary, archive, digest)
    if image:
        disk_full(image, archive, digest)
    if os.name == "posix":
        run(binary, "--groups-restore", archive, target, digest, limited=True)
        if list(fresh.iterdir()):
            raise RuntimeError("partial restore survived")
    if (run(binary, "--groups-restore", archive, target, digest) != digest or
            target.read_bytes() != archive.read_bytes()):
        raise RuntimeError("restored digest mismatch")
    if os.name == "posix":
        print("Passed limited writes, cleanup and retry")
    service = fresh / "service.db"
    retired = run(binary, "--groups-restore-retire-codes", archive, service, digest)
    if run(binary, "--groups-verify", service, retired) != retired:
        raise RuntimeError("service restore digest mismatch")
    check_restore(target, payload, 1)
    check_restore(service, payload, 0)
    if hashlib.sha256(archive.read_bytes()).hexdigest() != digest:
        raise RuntimeError("restore modified the archive")
    print("Passed WAL snapshot, checksum, exact restore and service code retirement")


def check_restore(target, payload, expected_codes):
    if os.name == "posix" and target.stat().st_mode & 0o077:
        raise RuntimeError("restore permissions too broad")
    with closing(sqlite3.connect(target)) as restored:
        counts = restored.execute("""SELECT (SELECT count(*) FROM invites),
            (SELECT count(*) FROM recovery_tokens)""").fetchone()
        if counts != (expected_codes, expected_codes):
            raise RuntimeError("wrong invitation or recovery code count")
        row = restored.execute("""SELECT body, payload FROM channel_messages
            JOIN attachments USING(sequence) JOIN channels ON channels.id=channel
            JOIN members ON members.group_id=channels.group_id AND members.code=author""").fetchone()
        if row != ("synthetic post", payload):
            raise RuntimeError("lost history, membership or bytes")


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("binary", type=Path)
    parser.add_argument("--docker-image", help="Local candidate image for bounded disk-full checks")
    args = parser.parse_args()
    with tempfile.TemporaryDirectory(prefix="clarity-recovery-") as directory:
        drill(args.binary.resolve(strict=True), Path(directory), args.docker_image)
