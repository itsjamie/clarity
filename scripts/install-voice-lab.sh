#!/usr/bin/env bash
# Linux amd64. Verify the pinned server before extracting it.
set -euo pipefail
cd "$(dirname "$0")/.."
lab=${1:-target/voice-lab}
mkdir -p "$lab"
curl --fail --location --retry 3 --max-time 90 --output "$lab/server.tar.gz" \
  https://github.com/livekit/livekit/releases/download/v1.14.1/livekit_1.14.1_linux_amd64.tar.gz
echo "29343c0fec9fd0ef87e68fd339eb7aae4b8c9c22217db7b5695bb0290f91eb54  $lab/server.tar.gz" | sha256sum --check
tar -xzf "$lab/server.tar.gz" -C "$lab" livekit-server
