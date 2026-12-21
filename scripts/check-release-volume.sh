#!/usr/bin/env bash
# Pass the same Compose options as the subsequent upgrade or rollback.
set -euo pipefail
expected=${CLARITY_GROUPS_VOLUME:?Export the data volume from the deployment record}
compose=(docker compose "$@")
container=$("${compose[@]}" ps --all --quiet app)
if [[ ! $container =~ ^[0-9a-f]{12,64}$ ]]; then
  echo 'Expected one existing app container, including stopped containers' >&2
  exit 1
fi
current=$(docker inspect --type container --format '{{range .Mounts}}{{if eq .Destination "/data"}}{{.Name}}{{end}}{{end}}' "$container")
if [[ $current != "$expected" ]]; then
  echo 'Existing app data mount differs from the deployment record' >&2
  exit 1
fi
"${compose[@]}" config --format json | python3 -c '
import json, os, re, subprocess, sys
cfg = json.load(sys.stdin)
app = cfg["services"]["app"]
mounts = [m for m in app["volumes"] if m["target"] == "/data"]
if len(mounts) != 1 or mounts[0]["type"] != "volume":
    sys.exit("Expected one named volume at /data")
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

# Keep container secrets out of process arguments and diagnostics.
entries = json.loads(subprocess.check_output([
    "docker", "inspect", "--type", "container", "--format", "{{json .Config.Env}}", sys.argv[1]
]))
current = history_limit(dict(entry.split("=", 1) for entry in entries if "=" in entry))
proposed = history_limit(app["environment"])
if proposed < current and os.getenv("CLARITY_CONFIRM_HISTORY_REDUCTION") != f"{current}:{proposed}":
    sys.exit(f"History limit would drop from {current} to {proposed}. Check the backup and retention policy.")
' "$container"
