"""Two-host synthetic recovery drill. No deployed database or operator key is used."""
import argparse
from contextlib import closing, contextmanager
import hashlib
import os
from pathlib import Path
import re
import runpy
import sqlite3
import subprocess
import sys
import tarfile
import tempfile


ROOT = Path(__file__).resolve().parents[1]
fixture = runpy.run_path(str(ROOT / "scripts/test-groups-recovery.py"))
run = fixture["run"]
recipient = "Clarity recovery drill <drill@example.invalid>"


@contextmanager
def keyring(work):
    home = work / "keys"
    home.mkdir(mode=0o700)
    # Git for Windows GnuPG interprets drive-letter paths as relative.
    env = dict(os.environ, GNUPGHOME=home.name)

    def gpg(*args):
        return subprocess.check_output(["gpg", "--batch", "--no-options", *args],
                                       cwd=work, env=env, timeout=60)

    try:
        yield gpg
    finally:
        subprocess.run(["gpgconf", "--kill", "all"], cwd=work, env=env, check=True, timeout=15)


def produce():
    # This entry point runs only inside the fresh remote directory.
    server = ROOT / "server"
    if Path.cwd() != ROOT or not server.is_file() or not (ROOT / "recipient.gpg").is_file():
        raise RuntimeError("Missing isolated drill inputs")
    Path("source.db").touch(exist_ok=False)
    with closing(sqlite3.connect("source.db")) as db:
        db.executescript("PRAGMA journal_mode=WAL; PRAGMA wal_autocheckpoint=0; PRAGMA foreign_keys=ON;")
        fixture["seed"](db, 15)
        for code in ("clr-BBBB-BBBB", "clr-CCCC-CCCC"):
            db.execute("INSERT INTO identities VALUES(?,?)", (code, os.urandom(32)))
        db.execute("INSERT INTO members VALUES('group','clr-BBBB-BBBB',1)")
        db.execute("INSERT INTO bans VALUES('group','clr-CCCC-CCCC')")
        db.execute("""INSERT INTO invites(id,group_id,issuer,digest,expires_at)
                    VALUES('pending','group','clr-AAAA-AAAA',?,4102444800)""", (os.urandom(32),))
        db.execute("INSERT INTO recovery_tokens VALUES('clr-BBBB-BBBB',?)", (os.urandom(32),))
        db.commit()
        digest = run(server, "--groups-backup", "source.db", "snapshot.db")
    if run(server, "--groups-verify", "snapshot.db", digest) != digest:
        raise RuntimeError("Source verification failed")
    with keyring(ROOT) as gpg:
        gpg("--import", "recipient.gpg")
        gpg("--trust-model", "always", "--recipient", "drill@example.invalid",
            "--output", "archive.gpg", "--encrypt", "snapshot.db")
    sys.stdout.buffer.write(digest.encode() + b"\n" + Path("archive.gpg").read_bytes())


def retrieve(host, linux, work, public):
    if not re.fullmatch(r"[A-Za-z0-9][A-Za-z0-9_.-]*", host):
        raise ValueError("Use an SSH host alias")
    with tempfile.TemporaryFile() as upload:
        with tarfile.open(fileobj=upload, mode="w:gz") as tar:
            tar.add(linux, "server")
            tar.add(public, "recipient.gpg")
            for path in [Path(__file__).resolve(), ROOT / "scripts/test-groups-recovery.py",
                         *sorted(ROOT.glob("crates/clarity-server/src/groups/*.sql"))]:
                tar.add(path, path.relative_to(ROOT))
        upload.seek(0)
        command = """set -eu
umask 077
work=$(mktemp -d /var/tmp/clarity-offhost.XXXXXXXX)
trap 'rm -rf -- "$work"' EXIT
cd "$work"
tar -xzf -
chmod 700 server
python3 scripts/test-offhost-recovery.py --produce
"""
        data = subprocess.check_output(["ssh", "-T", "-o", "BatchMode=yes", host, command],
                                       stdin=upload, timeout=180)
    digest, archive = data.split(b"\n", 1)
    if not re.fullmatch(rb"[a-f0-9]{64}", digest) or not archive:
        raise RuntimeError("Missing synthetic snapshot or digest")
    (work / "archive.gpg").write_bytes(archive)
    return digest.decode()


def verify(server, work, digest):
    snapshot = work / "snapshot.db"
    if hashlib.sha256(snapshot.read_bytes()).hexdigest() != digest:
        raise RuntimeError("Retrieved bytes differ")
    if run(server, "--groups-verify", snapshot, digest) != digest:
        raise RuntimeError("Destination verification failed")
    with closing(sqlite3.connect(snapshot.as_uri() + "?mode=ro&immutable=1", uri=True)) as db:
        counts = db.execute("SELECT (SELECT count(*) FROM invites), (SELECT count(*) FROM recovery_tokens)")
        if counts.fetchone() != (1, 1):
            raise RuntimeError("Expected one invitation and one recovery code before restore")
    target = work / "restored.db"
    restored = run(server, "--groups-restore-retire-codes", snapshot, target, digest)
    if restored == digest or run(server, "--groups-verify", target, restored) != restored:
        raise RuntimeError("Restored file verification failed")
    with closing(sqlite3.connect(target.as_uri() + "?mode=ro", uri=True)) as db:
        for query, expected in [
            ("SELECT owner FROM groups", [("clr-AAAA-AAAA",)]),
            ("SELECT code, moderator FROM members ORDER BY code", [("clr-AAAA-AAAA", 0), ("clr-BBBB-BBBB", 1)]),
            ("SELECT code FROM bans", [("clr-CCCC-CCCC",)]),
            ("SELECT body FROM channel_messages", [("synthetic post",)]),
            ("SELECT payload FROM attachments", [(b"synthetic content " * 16384,)]),
            ("SELECT 1 FROM invites UNION ALL SELECT 1 FROM recovery_tokens", []),
        ]:
            if db.execute(query).fetchall() != expected:
                raise RuntimeError("Restored synthetic data differs")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("host", help="Linux SSH alias for the disposable source")
    parser.add_argument("linux_server", type=Path)
    parser.add_argument("local_server", type=Path)
    args = parser.parse_args()
    with tempfile.TemporaryDirectory() as directory:
        work = Path(directory).resolve()
        with keyring(work) as gpg:
            gpg("--pinentry-mode", "loopback", "--passphrase", "",
                "--quick-generate-key", recipient, "rsa3072", "encr", "1d")
            public = work / "recipient.gpg"
            public.write_bytes(gpg("--export", "drill@example.invalid"))
            digest = retrieve(args.host, args.linux_server, work, public)
            gpg("--output", "snapshot.db", "--decrypt", "archive.gpg")
        verify(args.local_server.resolve(), work, digest)
    print("Verified off-host restore, history, attachment, roles, ban and retired codes")


if __name__ == "__main__":
    if sys.argv[1:] == ["--produce"]:
        produce()
    else:
        main()
