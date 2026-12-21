#!/usr/bin/env bash
# Build and remove only a disposable relay, then exercise its restored image.
set -euo pipefail
cd "$(dirname "$0")/.."
app=${1:-$(docker image inspect --format '{{.Id}}' clarity-share:ci)}
build_tag="clarity-voice-check:$(openssl rand -hex 12)"
work=$(mktemp -d)
archive=$work/voice.tar.gz
tag=
cleanup() {
  rm -rf -- "$work"
  for image in "$build_tag" "${tag:-}"; do
    if [[ -n $image ]] && docker image inspect "$image" >/dev/null 2>&1; then
      docker image rm "$image" >/dev/null
    fi
  done
}
trap cleanup EXIT
id=$(bash scripts/build-voice-image.sh "$build_tag")
record=$(bash scripts/voice-archive.sh save "$id" "$archive")
tag=${record##* }
if bash scripts/voice-archive.sh save "$id" "$archive" 2>/dev/null; then
  echo "Overwrote an existing archive" >&2
  exit 1
fi
head -c 1024 "$archive" > "$work/truncated"
if bash scripts/voice-archive.sh load "$work/truncated" "$record" 2>"$work/error"; then exit 1; fi
grep -Fxq 'Voice archive checksum mismatch' "$work/error"
if docker image inspect "$tag" >/dev/null 2>&1; then exit 1; fi
docker image rm "$build_tag" >/dev/null
if docker image inspect "$id" >/dev/null 2>&1; then exit 1; fi
echo "Disposable image absent before restore"
CLARITY_VOICE_IMAGE=$(bash scripts/voice-archive.sh load "$archive" "$record")
export CLARITY_VOICE_IMAGE
test "$CLARITY_VOICE_IMAGE" = "$id"
docker run --rm --network none --read-only --cap-drop ALL --entrypoint /livekit-server "$CLARITY_VOICE_IMAGE" --version
bash scripts/test-voice-compose.sh "$CLARITY_VOICE_IMAGE" "$app"
