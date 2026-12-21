#!/usr/bin/env bash
# The build context contains only the checksum-verified Linux amd64 server.
set -euo pipefail
cd "$(dirname "$0")/.."
umask 077
work=$(mktemp -d)
trap 'rm -rf -- "$work"' EXIT
tag=${1:-clarity-voice:1.14.1}
bash scripts/install-voice-lab.sh "$work" >&2
chmod 0555 "$work/livekit-server"
rm "$work/server.tar.gz"
docker build --network none -t "$tag" -f - "$work" >&2 <<'DOCKER'
FROM scratch
COPY livekit-server /livekit-server
USER 10001:10001
ENTRYPOINT ["/livekit-server", "--bind", "127.0.0.1"]
DOCKER
id=$(docker image inspect --format '{{.Id}}' "$tag")
docker run --rm --network none --read-only --cap-drop ALL --entrypoint /livekit-server "$id" --version >&2
echo "$id"
