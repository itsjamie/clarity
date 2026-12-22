#!/usr/bin/env bash
# Exercise private scrapes and Grafana with synthetic job outcomes on loopback.
set -euo pipefail
cd "$(dirname "$0")/.."
export CLARITY_TEST_IMAGE GRAFANA_ADMIN_PASSWORD GROUPS_CREATOR_KEY CLARITY_BACKUP_STATUS_DIR
export ROOM_TOKEN_HMAC_KEY RESUME_TOKEN_HMAC_KEY TURN_SHARED_SECRET DRAIN_SECONDS=1
CLARITY_TEST_IMAGE=$(docker image inspect --format '{{.Id}}' "${1:?Expected a local app image}")
GRAFANA_ADMIN_PASSWORD=$(openssl rand -hex 24)
GROUPS_CREATOR_KEY=$(openssl rand -base64 32)
ROOM_TOKEN_HMAC_KEY=$(openssl rand -hex 32)
RESUME_TOKEN_HMAC_KEY=$(openssl rand -hex 32)
TURN_SHARED_SECRET=$(openssl rand -hex 32)
lab=$(mktemp -d)
CLARITY_BACKUP_STATUS_DIR="$lab/status"
mkdir -m 755 "$CLARITY_BACKUP_STATUS_DIR"
cat > "$lab/test.yaml" <<'EOF'
services:
  app:
    image: ${CLARITY_TEST_IMAGE}
    build: !reset null
    ports: !reset []
  grafana:
    restart: "no"
  prometheus:
    restart: "no"
EOF
stack=(docker compose --env-file .env.example --project-name "clarity-backup-$(openssl rand -hex 8)"
  -f deploy/compose.yaml -f deploy/monitoring.yaml -f deploy/backup-monitoring.yaml
  -f deploy/recovery.yaml -f "$lab/test.yaml")
cleanup() {
  local status=$?
  "${stack[@]}" down --volumes --timeout 5 || status=1
  rm -rf -- "$lab"
  exit "$status"
}
trap cleanup EXIT
"${stack[@]}" up -d --no-build --pull never app grafana prometheus
app=$("${stack[@]}" ps -q app)
test "$(docker inspect --format '{{.HostConfig.NetworkMode}}' "$app")" = none
check() {
  docker run --rm --pull=never --network "container:$app" --read-only --cap-drop ALL \
    --user "$(id -u):$(id -g)" \
    -e GRAFANA_ADMIN_PASSWORD -v "$PWD/scripts/check-monitoring.py:/check/scripts/check-monitoring.py:ro" \
    -v "$PWD/deploy/monitoring:/check/deploy/monitoring:ro" \
    python:3.13-alpine python /check/scripts/check-monitoring.py --groups
}
expect() {
  local result
  for attempt in {1..24}; do
    if result=$(check 2>&1); then
      if [[ $1 == healthy ]]; then echo "$result"; return 0; fi
    elif [[ $1 == failed && $result == *"Missing, failed or stale backup verification"* ]]; then
      echo "$result"
      return 0
    fi
    sleep 5
  done
  echo "Expected $1, got $result" >&2
  return 1
}
job=(bash scripts/monitor-group-backup.sh)
expect failed
"${job[@]}" true
expect healthy
if "${job[@]}" false; then exit 1; fi
expect failed
"${job[@]}" true
expect healthy
