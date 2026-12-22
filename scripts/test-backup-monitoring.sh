#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/.."
python3 - <<'PY'
import runpy
verify = runpy.run_path("scripts/check-monitoring.py")["verify_backup"]
for age in (-60, 0, 26 * 3600):
    verify([age])
for ages in ([], [1, 2], [-61], [26 * 3600 + 1], [float("nan")], [float("inf")]):
    try:
        verify(ages)
    except SystemExit as error:
        if not error.code:
            raise
    else:
        raise RuntimeError("Accepted invalid backup age")
PY
dir=$(mktemp -d)
trap 'rm -rf -- "$dir"' EXIT
export CLARITY_BACKUP_STATUS_DIR="$dir" GRAFANA_ADMIN_PASSWORD=unused
docker compose --env-file .env.example -f deploy/compose.yaml -f deploy/monitoring.yaml \
  -f deploy/backup-monitoring.yaml config --format json | python3 -c '
import json, os, sys
mount, = (v for v in json.load(sys.stdin)["services"]["app"]["volumes"]
          if v["target"] == "/run/clarity-backup")
if mount["source"] != os.environ["CLARITY_BACKUP_STATUS_DIR"] or not mount["read_only"]:
    sys.exit("Unexpected backup status mount")
'
job=(bash scripts/monitor-group-backup.sh)
before=$(date +%s)
"${job[@]}" true
stamp=$(cat "$dir/verified")
(( stamp >= before && stamp <= $(date +%s) ))
if flock "$dir/job.lock" "${job[@]}" false; then exit 1; fi
test "$(cat "$dir/verified")" = "$stamp"
status=0
"${job[@]}" bash -c 'exit 42' || status=$?
test "$status" = 42
test "$(cat "$dir/verified")" = 0
"${job[@]}" true
test "$(cat "$dir/verified")" -gt 0
test "$(stat -c %a "$dir/verified")" = 644
