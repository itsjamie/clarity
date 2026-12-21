#!/usr/bin/env bash
# Linux only. Use locally built images, never a live volume or real backup.
set -euo pipefail
cd "$(dirname "$0")/.."
current=$(docker image inspect --format '{{.Id}}' "${1:?Expected the candidate image}")
old=
if [[ -n ${2:-} ]]; then
  old=$(docker image inspect --format '{{.Id}}' "$2")
fi
work=$(mktemp -d)
project="clarity-recovery-$(openssl rand -hex 10)"
stack=(--project-name "$project" --env-file .env.example -f deploy/compose.yaml
       -f deploy/release.yaml -f deploy/recovery.yaml -f "$work/isolated.yaml")
export CLARITY_IMAGE="$current" CLARITY_GROUPS_VOLUME="$project-upgrade"
export GNUPGHOME="$work/gpg"
mkdir -m 700 "$GNUPGHOME"
volumes=()
lab() { docker compose "${stack[@]}" "$@"; }
cleanup() {
  local status=$?
  lab down --volumes >/dev/null || status=1
  for volume in "${volumes[@]}"; do docker volume rm "$volume" >/dev/null || status=1; done
  gpgconf --kill all || status=1
  rm -rf -- "$work"
  exit "$status"
}
cat > "$work/isolated.yaml" <<'EOF'
services:
  app:
    mem_limit: 256m
    cpus: 1
EOF
trap cleanup EXIT
export GROUPS_CREATOR_KEY ROOM_TOKEN_HMAC_KEY RESUME_TOKEN_HMAC_KEY TURN_SHARED_SECRET
GROUPS_CREATOR_KEY=$(openssl rand -base64 32)
ROOM_TOKEN_HMAC_KEY=$(openssl rand -hex 32)
RESUME_TOKEN_HMAC_KEY=$(openssl rand -hex 32)
TURN_SHARED_SECRET=$(openssl rand -hex 32)
export APP_ENV=production DRAIN_SECONDS=1 GROUPS_HISTORY_LIMIT=1000
server=/usr/local/bin/clarity-server
tool() {
  docker run --rm --pull=never --network none --read-only --cap-drop ALL \
    --mount "type=volume,src=$CLARITY_GROUPS_VOLUME,dst=/data" \
    --mount "type=bind,src=$work/input.db,dst=/input.db,readonly" "$current" "$@"
}
start() {
  CLARITY_IMAGE=$1
  lab up -d --no-build --no-deps app
  bash scripts/check-release-volume.sh "${stack[@]}"
  for attempt in {1..15}; do
    if lab exec -T app "$server" --probe /readyz; then return 0; fi
    sleep 1
  done
  return 1
}
restore() {
  local digest restored checked
  CLARITY_IMAGE=$3
  CLARITY_GROUPS_VOLUME="$project-$1"
  if docker volume inspect "$CLARITY_GROUPS_VOLUME" >/dev/null 2>&1; then exit 1; fi
  docker volume create "$CLARITY_GROUPS_VOLUME" >/dev/null
  volumes+=("$CLARITY_GROUPS_VOLUME")
  cp "$work/$2.db" "$work/input.db"
  # The parent remains private. Only this synthetic file is mounted.
  chmod 644 "$work/input.db"
  digest=$(cat "$work/$2.sha")
  test "$(tool --groups-verify /input.db "$digest")" = "$digest"
  restored=$(tool --groups-restore-retire-codes /input.db /data/groups.sqlite3 "$digest")
  checked=$(tool --groups-verify /data/groups.sqlite3 "$restored")
  test "$checked" = "$restored"
  bash scripts/check-release-volume.sh --restore "$project-$1" 1000 "${stack[@]}"
}
snapshot() {
  local digest
  digest=$(tool --groups-backup /data/groups.sqlite3 "/data/$1.db")
  test "$(tool --groups-verify "/data/$1.db" "$digest")" = "$digest"
  docker cp "$(lab ps -q app):/data/$1.db" "$work/$1.db"
  echo "$digest" > "$work/$1.sha"
  python3 - "$work/$1.db" "$2" "$3" <<'PY'
import sqlite3, sys
db = sqlite3.connect(sys.argv[1])
version = db.execute("PRAGMA user_version").fetchone()[0]
if version != int(sys.argv[2]):
    sys.exit("Wrong schema after startup")
if db.execute("SELECT 1 FROM invites UNION ALL SELECT 1 FROM recovery_tokens").fetchone():
    sys.exit("Restored a stale invitation or recovery code")
if db.execute("SELECT body FROM channel_messages").fetchall() != [("synthetic post",)]:
    sys.exit("Lost history")
if db.execute("SELECT owner FROM groups").fetchall() != [("clr-AAAA-AAAA",)] or \
   db.execute("SELECT code, moderator FROM members ORDER BY code").fetchall() != [
       ("clr-AAAA-AAAA", 0), ("clr-BBBB-BBBB", 1)] or \
   db.execute("SELECT code FROM bans").fetchall() != [("clr-CCCC-CCCC",)]:
    sys.exit("Changed permissions")
if sys.argv[3] == "file" and db.execute("SELECT payload FROM attachments").fetchall() != [
        (b"synthetic content " * 16384,)]:
    sys.exit("Lost attachment")
PY
}

python3 - "$work" <<'PY'
import hashlib, os, pathlib, runpy, sqlite3, sys
seed = runpy.run_path("scripts/test-groups-recovery.py")["seed"]
for version in (14, 15):
    path = pathlib.Path(sys.argv[1]) / f"{version}.db"
    db = sqlite3.connect(path)
    db.execute("PRAGMA foreign_keys=ON")
    seed(db, version)
    for code in ("clr-BBBB-BBBB", "clr-CCCC-CCCC"):
        db.execute("INSERT INTO identities VALUES(?,?)", (code, os.urandom(32)))
    db.execute("INSERT INTO members VALUES('group','clr-BBBB-BBBB',1)")
    db.execute("INSERT INTO bans VALUES('group','clr-CCCC-CCCC')")
    db.execute("""INSERT INTO invites(id,group_id,issuer,digest,expires_at)
        VALUES('pending','group','clr-AAAA-AAAA',?,4102444800)""", (os.urandom(32),))
    db.execute("INSERT INTO recovery_tokens VALUES('clr-BBBB-BBBB',?)", (os.urandom(32),))
    db.commit()
    db.close()
    path.with_suffix(".sha").write_text(hashlib.sha256(path.read_bytes()).hexdigest())
PY

restore upgrade 14 "${old:-$current}"
if [[ -n $old ]]; then
  start "$old"
  snapshot before 14 empty
  lab stop app
  CLARITY_IMAGE=$current
  bash scripts/check-release-volume.sh "${stack[@]}"
fi
start "$current"
snapshot migrated 15 empty
lab stop app
if [[ -n $old ]]; then
  # Only try the incompatible binary on this disposable migrated database.
  CLARITY_IMAGE=$old
  lab up -d --no-build --no-deps app
  test "$(timeout 20 docker wait "$(lab ps --all -q app)")" = 1
  lab logs --no-color app >"$work/rejected" 2>&1
  grep -q 'unsupported groups database version' "$work/rejected"
  lab down
  restore rollback before "$old"
  start "$old"
  snapshot rolled-back 14 empty
  lab stop app
  echo 'Older server rejected upgraded data and recovered on a fresh volume'
fi
lab down
restore source 15 "$current"
start "$current"
snapshot full 15 file
lab down
key=$(openssl rand -hex 32)
crypt() {
  gpg --batch --no-symkey-cache --pinentry-mode loopback --passphrase-fd 0 "$@" <<<"$key"
}
crypt --output "$work/archive.gpg" --symmetric "$work/full.db"
rm -- "$work/full.db"
crypt --output "$work/retrieved.db" --decrypt "$work/archive.gpg"
cp "$work/full.sha" "$work/retrieved.sha"
restore clean retrieved "$current"
start "$current"
snapshot recovered 15 file
echo 'Verified migration and encrypted round trip with history, roles, ban and attachment'
