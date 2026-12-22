#!/usr/bin/env bash
# Only run on the trusted client archive just built by the packaging job.
# Development packages on the builder can hide missing runtime libraries.
set -euo pipefail
archive=${1:?supply the Linux client archive}
test -s "$archive"

runtime=$(docker build --quiet --load - <<'DOCKERFILE'
FROM ubuntu:24.04
RUN apt-get update && DEBIAN_FRONTEND=noninteractive apt-get install -y --no-install-recommends \
    gstreamer1.0-nice gstreamer1.0-plugins-base gstreamer1.0-plugins-good \
    gstreamer1.0-plugins-bad gstreamer1.0-pulseaudio gstreamer1.0-pipewire \
    libwayland-client0 libxkbcommon-x11-0 libx11-6 libegl1 mesa-vulkan-drivers \
    fonts-dejavu-core xvfb xauth xdotool \
    && rm -rf /var/lib/apt/lists/*
DOCKERFILE
)
# Stream only the archive into the runtime. No host libraries, display,
# audio devices or network are available to the unpacked clients.
docker run --rm -i --network none --cap-drop ALL --security-opt no-new-privileges \
  --user 65534:65534 --workdir /tmp --env HOME=/tmp "$runtime" bash -euc '
    tar -xzf - --no-same-owner -- clarity clarity-gui
    for binary in clarity clarity-gui; do
      test -x "./$binary"
      LC_ALL=C ldd -r "./$binary" > dependencies 2>&1 || { cat dependencies; exit 1; }
      if grep -E "not found|undefined symbol" dependencies; then exit 1; fi
    done
    ./clarity --help >/dev/null
    timeout 60s ./clarity check-voice
    export XDG_RUNTIME_DIR
    XDG_RUNTIME_DIR=$(mktemp -d)
    check_gui() {
      ./clarity-gui > startup.log 2>&1 &
      pid=$!
      trap "kill $pid 2>/dev/null || true" EXIT
      for attempt in {1..100}; do
        kill -0 "$pid" 2>/dev/null || break
        if xdotool search --onlyvisible --all --pid "$pid" --name "^Clarity$" >/dev/null; then
          sleep 2
          # The profile-error fallback also opens a Clarity window.
          if kill -0 "$pid" && ! grep -q "^clarity:" startup.log; then
            echo "Packaged Clarity window visible on X11"
            return
          fi
          break
        fi
        sleep 0.2
      done
      cat startup.log >&2
      echo "Packaged Clarity window did not start cleanly" >&2
      exit 1
    }
    timeout 40s xvfb-run -a -s "-screen 0 1440x900x24 -nolisten tcp" \
      bash -euc "$(declare -f check_gui); check_gui"
  ' < "$archive"
