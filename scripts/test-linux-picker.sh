#!/usr/bin/env bash
# Always start a private display, bus and home before driving the GTK picker.
set -euo pipefail
binary=$(realpath "${1:?provide the clarity-gui test executable}")
test -x "$binary"
root=$(mktemp -d)
trap 'rm -rf -- "$root"' EXIT
export CLARITY_PICKER_ROOT="$root" HOME="$root" XDG_RUNTIME_DIR="$root/runtime"
export XDG_CONFIG_HOME="$root/config" XDG_CURRENT_DESKTOP=GTK
export XDG_DATA_HOME="$root/data" XDG_CACHE_HOME="$root/cache" XDG_STATE_HOME="$root/state"
export GDK_BACKEND=x11 GTK_USE_PORTAL=0 GSETTINGS_BACKEND=memory LC_ALL=C.UTF-8
unset WAYLAND_DISPLAY XDG_DOWNLOAD_DIR DBUS_SESSION_BUS_ADDRESS DBUS_STARTER_ADDRESS XAUTHORITY
mkdir -m 700 "$XDG_RUNTIME_DIR" "$XDG_CONFIG_HOME" "$root/My Downloads"
printf '%s\n' 'XDG_DOWNLOAD_DIR="$HOME/My Downloads"' > "$XDG_CONFIG_HOME/user-dirs.dirs"
timeout 50s xvfb-run -a -s '-screen 0 1280x800x24 -nolisten tcp' \
  dbus-run-session -- bash -seu -o pipefail -- "$binary" <<'PICKER'
window() {
  local id
  while kill -0 "$pid" 2>/dev/null; do
    if id=$(xdotool search --onlyvisible --name '^Attach a file$'); then
      printf '%s\n' "$id"
      return
    fi
    sleep 0.1
  done
  cat "$HOME/result" >&2
  return 1
}
"$1" linux_attachment_picker_selects_and_cancels --ignored --test-threads=1 --nocapture >"$HOME/result" &
pid=$!
first=$(window)
files=("$HOME/My Downloads"/clarity-*.txt)
test "${#files[@]}" = 1
test -f "${files[0]}"
# GTK opens the location entry when the first slash is typed.
xdotool sleep 0.5 windowfocus --sync "$first" keydown slash sleep 0.2 keyup slash
xdotool type --delay 10 -- "${files[0]#/}"
xdotool sleep 0.5 key Return
while xdotool getwindowname "$first" &>/dev/null; do sleep 0.05; done
second=$(window)
xdotool sleep 0.5 windowfocus --sync "$second" key alt+c
while xdotool getwindowname "$second" &>/dev/null; do sleep 0.05; done
third=$(window)
xdotool sleep 0.5 windowfocus --sync "$third" key Escape
wait "$pid"
cat "$HOME/result"
grep -Fq 'test result: ok. 1 passed;' "$HOME/result"
PICKER
