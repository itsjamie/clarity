#!/usr/bin/env bash
# Pass the same Compose options as the subsequent upgrade or rollback.
# --restore VOLUME LIMIT checks an isolated recovery without an app container.
# --adopt VOLUME accepts a new, empty volume for the one upgrade from a
# release that predates groups and never had any group data.
set -euo pipefail
expected=${CLARITY_GROUPS_VOLUME:?Export the data volume from the deployment record}
recorded=
adopting=
if [[ ${1:-} == --adopt ]]; then
  if [[ ${2:-} != "$expected" ]]; then
    echo 'Selected volume differs from the volume to adopt' >&2
    exit 1
  fi
  : "${CLARITY_IMAGE:?Verify and load the release image first}"
  adopting=1
  shift 2
  docker volume inspect -- "$expected" >/dev/null
elif [[ ${1:-} == --restore ]]; then
  if [[ ${2:-} != "$expected" ]]; then
    echo 'Selected volume differs from the verified restore destination' >&2
    exit 1
  fi
  recorded=${3:?Supply the original history limit from the backup record}
  shift 3
  docker volume inspect -- "$expected" >/dev/null
fi
compose=(docker compose "$@")
container=$("${compose[@]}" ps --all --quiet app)
if [[ -n $recorded ]]; then
  if [[ -n $container ]]; then
    echo 'Use a fresh Compose project for isolated recovery' >&2
    exit 1
  fi
elif [[ ! $container =~ ^[0-9a-f]{12,64}$ ]]; then
  echo 'Expected one existing app container, including stopped containers' >&2
  exit 1
elif [[ -n $adopting ]]; then
  # Any sign of an earlier group database means there is data to carry over.
  mounted=$(docker inspect --type container --format '{{range .Mounts}}{{if eq .Destination "/data"}}found{{end}}{{end}}' "$container")
  configured=$(docker inspect --type container --format '{{range .Config.Env}}{{println .}}{{end}}' "$container" |
    sed -n '/^GROUPS_DB_PATH=/s/.*/found/p')
  if [[ -n $mounted || -n $configured ]]; then
    echo 'The existing app already has a data volume. Upgrade it without --adopt' >&2
    exit 1
  fi
  project=$(docker inspect --type container --format '{{index .Config.Labels "com.docker.compose.project"}}' "$container")
  volumes=$(docker volume ls --quiet \
    --filter "label=com.docker.compose.project=$project" \
    --filter label=com.docker.compose.volume=groups_data)
  for volume in $volumes; do
    if [[ $volume != "$expected" ]]; then
      echo "This project already has a group data volume: $volume" >&2
      exit 1
    fi
  done
  # Read the volume through a container that never starts. Skip the initial
  # copy so the volume still takes its ownership from the image later.
  probe=$(docker create --network none \
    --mount "type=volume,src=$expected,dst=/data,readonly,volume-nocopy" "$CLARITY_IMAGE" /never-start)
  trap 'docker rm "$probe" >/dev/null' EXIT
  entries=$(docker cp "$probe:/data" - | tar -tf -)
  if [[ $entries != data/ ]]; then
    echo 'The volume to adopt is not empty. Use isolated recovery instead' >&2
    exit 1
  fi
else
  current=$(docker inspect --type container --format '{{range .Mounts}}{{if eq .Destination "/data"}}{{.Name}}{{end}}{{end}}' "$container")
  if [[ $current != "$expected" ]]; then
    echo 'Existing app data mount differs from the deployment record' >&2
    exit 1
  fi
fi
"${compose[@]}" config --format json | python3 -c '
import json, os, re, subprocess, sys
cfg = json.load(sys.stdin)
app = cfg["services"]["app"]
mounts = [m for m in app["volumes"] if m["target"] == "/data"]
if len(mounts) != 1 or mounts[0]["type"] != "volume":
    sys.exit("Expected one named volume at /data")
if mounts[0].get("volume", {}).get("subpath") or any(
    m["target"].startswith("/data/") for m in app["volumes"]
):
    sys.exit("Expected the full data volume without nested mounts")
volume = cfg["volumes"][mounts[0]["source"]]
if not volume.get("external") or volume["name"] != os.environ["CLARITY_GROUPS_VOLUME"]:
    sys.exit("Release must reuse the existing external data volume")

def history_limit(env):
    if env.get("GROUPS_DB_PATH") != "/data/groups.sqlite3":
        sys.exit("Expected the standard group database path in both containers")
    limit = env.get("GROUPS_HISTORY_LIMIT", "1000")
    if not isinstance(limit, str) or not re.fullmatch(r"[1-9][0-9]{0,3}|10000", limit):
        sys.exit("Expected a history limit from 1 to 10000")
    return int(limit)

proposed = history_limit(app["environment"])
# Lowering this removes nothing, so there is no need to compare it.
media = app["environment"].get("GROUPS_MEDIA_MB", "1024")
if not isinstance(media, str) or not re.fullmatch(r"[0-9]{1,5}", media) or int(media) > 16384:
    sys.exit("Expected 0 to 16384 MB for voice messages and videos")
if sys.argv[2]:
    if app.get("network_mode") != "none" or app.get("restart") != "no":
        sys.exit("Recovery requires disabled networking and automatic restarts")
    if str(proposed) != sys.argv[2]:
        sys.exit("Recovery requires the original history limit from the backup record")
    sys.exit(0)
if sys.argv[3]:
    sys.exit(0)

# Keep container secrets out of process arguments and diagnostics.
entries = json.loads(subprocess.check_output([
    "docker", "inspect", "--type", "container", "--format", "{{json .Config.Env}}", sys.argv[1]
]))
current = history_limit(dict(entry.split("=", 1) for entry in entries if "=" in entry))
if proposed < current and os.getenv("CLARITY_CONFIRM_HISTORY_REDUCTION") != f"{current}:{proposed}":
    sys.exit(f"History limit would drop from {current} to {proposed}. Check the backup and retention policy.")
' "$container" "$recorded" "$adopting"
