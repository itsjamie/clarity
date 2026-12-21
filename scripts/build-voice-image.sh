#!/usr/bin/env bash
# The build context contains only the checksum-verified Linux amd64 server.
set -euo pipefail
cd "$(dirname "$0")/.."
umask 077
work=$(mktemp -d)
trap 'rm -rf -- "$work"' EXIT
bash scripts/install-voice-lab.sh "$work"
chmod 0555 "$work/livekit-server"
rm "$work/server.tar.gz"
docker build --network none -t clarity-voice:1.14.1 -f - "$work" <<'DOCKER'
FROM scratch
COPY livekit-server /livekit-server
USER 10001:10001
ENTRYPOINT ["/livekit-server", "--bind", "127.0.0.1"]
DOCKER
docker run --rm --network none --read-only --cap-drop ALL --entrypoint /livekit-server clarity-voice:1.14.1 --version
