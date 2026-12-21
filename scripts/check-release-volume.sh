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
import json, os, sys
cfg = json.load(sys.stdin)
mounts = [m for m in cfg["services"]["app"]["volumes"] if m["target"] == "/data"]
if len(mounts) != 1 or mounts[0]["type"] != "volume":
    sys.exit("Expected one named volume at /data")
volume = cfg["volumes"][mounts[0]["source"]]
if not volume.get("external") or volume["name"] != os.environ["CLARITY_GROUPS_VOLUME"]:
    sys.exit("Release must reuse the existing external data volume")
'
