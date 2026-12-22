#!/usr/bin/env bash
# Wrap one synchronous job which takes, transfers and verifies a fresh snapshot.
set -euo pipefail
dir=${CLARITY_BACKUP_STATUS_DIR:?Set the private status directory}
[[ $dir == /* && -d $dir && $# -gt 0 ]] || exit 2
umask 077
exec 9>"$dir/job.lock"
flock -n 9 || exit 1
tmp=$(mktemp "$dir/.verified.XXXXXXXX")
trap 'rm -f -- "$tmp"' EXIT
# Use the start time so a slow transfer cannot make an old snapshot look fresh.
started=$(date +%s)
status=0
"$@" 9>&- || status=$?
if (( status != 0 )); then started=0; fi
printf '%s\n' "$started" > "$tmp"
chmod 644 "$tmp"
mv -fT -- "$tmp" "$dir/verified"
exit "$status"
