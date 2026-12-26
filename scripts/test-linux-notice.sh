#!/usr/bin/env bash
# Exercise the real portal and inspect what the notification daemon displayed.
set -euo pipefail
binary=$(realpath "${1:?provide the clarity-gui test executable}")
test -x "$binary"
root=$(mktemp -d)
trap 'rm -rf -- "$root"' EXIT
export HOME="$root" XDG_RUNTIME_DIR="$root/runtime" XDG_CURRENT_DESKTOP=GTK
export XDG_CONFIG_HOME="$root/config" XDG_DATA_HOME="$root/data"
export XDG_CACHE_HOME="$root/cache" XDG_STATE_HOME="$root/state"
export GDK_BACKEND=x11 GSETTINGS_BACKEND=memory LC_ALL=C.UTF-8
unset WAYLAND_DISPLAY DBUS_SESSION_BUS_ADDRESS DBUS_STARTER_ADDRESS XAUTHORITY
mkdir -m 700 "$XDG_RUNTIME_DIR" "$XDG_CONFIG_HOME"
mkdir "$XDG_CONFIG_HOME/xdg-desktop-portal"
printf '%s\n' '[preferred]' 'default=gtk' > "$XDG_CONFIG_HOME/xdg-desktop-portal/portals.conf"
timeout 35s xvfb-run -a -s '-screen 0 1280x800x24 -nolisten tcp' \
  dbus-run-session -- bash -seu -o pipefail -- "$binary" <<'NOTICE'
dunst &
daemon=$!
trap 'kill "$daemon" 2>/dev/null || true' EXIT
until /usr/bin/python3 -c 'import dbus, sys; sys.exit(not dbus.SessionBus().name_has_owner("org.freedesktop.Notifications"))'; do
  kill -0 "$daemon"
  sleep 0.1
done
dunstctl set-paused true
test "$(dunstctl is-paused)" = true
CLARITY_NOTICE_TEST=1 "$1" private_group_notice_reaches_desktop_portal \
  --ignored --test-threads=1 --nocapture | tee "$HOME/result"
grep -Fq 'test result: ok. 1 passed;' "$HOME/result"
until test "$(dunstctl count waiting)" = 1; do sleep 0.1; done
test "$(dunstctl count displayed)" = 0
echo 'Dunst queued the notice while paused'
dunstctl set-paused false
until test "$(dunstctl count displayed)" = 1; do sleep 0.1; done
dunstctl close-all
/usr/bin/python3 -c '
import dbus, sys
service = dbus.SessionBus().get_object("org.freedesktop.Notifications", "/org/freedesktop/Notifications")
[notice] = dbus.Interface(service, "org.dunstproject.cmd0").NotificationListHistory()
if (notice["summary"], notice["body"]) != (
    "Clarity Share", "You have new messages. Open Clarity Share to read them."
):
    sys.exit("Unexpected group notice content")
print("Dunst displayed one private group notice")
'
NOTICE
