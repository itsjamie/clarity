#!/usr/bin/env bash
# Use a new display with no window manager or other desktop clients.
set -euo pipefail
cd "$(dirname "$0")/.."
test_name=groups::group_voice::screens::popout::native_window_close_restores_only_one_of_four_picture_in_picture_streams
runtime=$(mktemp -d)
trap 'rm -rf -- "$runtime"' EXIT
export XDG_RUNTIME_DIR="$runtime"
unset WAYLAND_DISPLAY
cargo test --locked --all-features -p clarity-desktop --bin clarity-gui --no-run
timeout 60s xvfb-run -a -s '-screen 0 1280x800x24 -nolisten tcp' \
  cargo test --locked --all-features -p clarity-desktop --bin clarity-gui \
  -- --ignored --exact "$test_name" --test-threads=1 --nocapture | tee "$runtime/results"
grep -Fq 'test result: ok. 1 passed;' "$runtime/results"
