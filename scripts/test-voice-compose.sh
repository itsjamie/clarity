#!/usr/bin/env bash
# Linux CI. Bind only a disposable loopback media port. Never read .env.
set -euo pipefail
cd "$(dirname "$0")/.."
project="claritytest$(openssl rand -hex 8)"
override=$(mktemp)
cat > "$override" <<'EOF'
services:
  app:
    restart: "no"
    volumes: !reset []
    tmpfs:
      - /data:rw,noexec,nosuid,nodev,size=16m,mode=0700,uid=10001
  voice:
    restart: "no"
EOF
export APP_ENV=development VOICE_MEDIA_IP=127.0.0.1 DRAIN_SECONDS=1
# Required during interpolation, replaced by the isolated tmpfs above.
export CLARITY_GROUPS_VOLUME="$project-unused"
export CLARITY_VOICE_IMAGE
CLARITY_VOICE_IMAGE=${1:-$(docker image inspect --format '{{.Id}}' clarity-voice:1.14.1)}
export CLARITY_IMAGE
CLARITY_IMAGE=${2:-$(docker image inspect --format '{{.Id}}' clarity-share:ci)}
export GROUPS_CREATOR_KEY VOICE_API_SECRET ROOM_TOKEN_HMAC_KEY RESUME_TOKEN_HMAC_KEY TURN_SHARED_SECRET
GROUPS_CREATOR_KEY=$(openssl rand -base64 32)
VOICE_API_SECRET=$(openssl rand -hex 32)
ROOM_TOKEN_HMAC_KEY=$(openssl rand -hex 32)
RESUME_TOKEN_HMAC_KEY=$(openssl rand -hex 32)
TURN_SHARED_SECRET=$(openssl rand -hex 32)
lab() {
  docker compose --project-name "$project" --env-file .env.example \
    -f deploy/compose.yaml -f deploy/voice.yaml -f deploy/release.yaml \
    -f deploy/release-voice.yaml -f "$override" "$@"
}
trap 'lab down --volumes; rm -f "$override"' EXIT
lab up -d --no-build --pull never app voice
test "$(docker inspect --format '{{.Image}}' "$(lab ps -q app)")" = "$CLARITY_IMAGE"
test "$(docker inspect --format '{{.Image}}' "$(lab ps -q voice)")" = "$CLARITY_VOICE_IMAGE"
probe() { lab exec -T app /usr/local/bin/clarity-server --probe-voice; }
wait_voice() {
  for attempt in {1..15}; do
    if probe; then return 0; fi
    sleep 1
  done
  return 1
}
wait_voice
if lab exec -T -e VOICE_API_SECRET="$(openssl rand -hex 32)" app /usr/local/bin/clarity-server --probe-voice; then
  echo "Voice accepted incorrect credentials" >&2
  exit 1
fi
lab stop voice
if probe; then exit 1; fi
lab exec -T app /usr/local/bin/clarity-server --probe /readyz
lab start voice
wait_voice
