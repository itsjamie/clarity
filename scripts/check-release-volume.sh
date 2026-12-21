#!/usr/bin/env bash
# Pass the same Compose options as the subsequent upgrade or rollback.
set -euo pipefail
expected=${CLARITY_GROUPS_VOLUME:?Export the data volume from the deployment record}
recorded=
if [[ ${1:-} == --restore ]]; then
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
if sys.argv[2]:
    if app.get("network_mode") != "none" or app.get("restart") != "no":
        sys.exit("Recovery requires disabled networking and automatic restarts")
    if str(proposed) != sys.argv[2]:
        sys.exit("Recovery requires the original history limit from the backup record")
    sys.exit(0)

# Keep container secrets out of process arguments and diagnostics.
entries = json.loads(subprocess.check_output([
    "docker", "inspect", "--type", "container", "--format", "{{json .Config.Env}}", sys.argv[1]
]))
current = history_limit(dict(entry.split("=", 1) for entry in entries if "=" in entry))
if proposed < current and os.getenv("CLARITY_CONFIRM_HISTORY_REDUCTION") != f"{current}:{proposed}":
    sys.exit(f"History limit would drop from {current} to {proposed}. Check the backup and retention policy.")
' "$container" "$recorded"
