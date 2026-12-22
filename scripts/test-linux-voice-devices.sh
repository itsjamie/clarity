#!/usr/bin/env bash
# Exercise device removal and synthetic playback without touching desktop audio.
set -euo pipefail
media=$(realpath "${1:?provide the clarity-media unit test executable}")
client=$(realpath "${2:?provide the clarity-client unit test executable}")
for binary in "$media" "$client"; do
  [[ -f "$binary" && -x "$binary" ]] || { echo "Expected one executable per test suite" >&2; exit 1; }
done
root=$(mktemp -d /tmp/clarity-pulse.XXXXXXXX)
cleanup() {
  if [[ -n ${tone:-} ]]; then
    kill "$tone" 2>/dev/null || true
    wait "$tone" || true
  fi
  if [[ -n ${daemon:-} ]]; then
    kill "$daemon" 2>/dev/null || true
    wait "$daemon" || true
  fi
  rm -rf -- "$root"
}
trap cleanup EXIT
export HOME="$root" XDG_RUNTIME_DIR="$root" XDG_CONFIG_HOME="$root/config"
export XDG_CACHE_HOME="$root/cache" PULSE_RUNTIME_PATH="$root/run"
export CLARITY_TEST_PULSE_SOCKET="$root/native"
export PULSE_SERVER="unix:$CLARITY_TEST_PULSE_SOCKET"
unset PULSE_SOURCE PULSE_SINK PULSE_CLIENTCONFIG DBUS_SESSION_BUS_ADDRESS
mkdir -m 700 "$PULSE_RUNTIME_PATH"
# No default configuration, hardware discovery, or TCP listener.
pulseaudio -n --daemonize=no --exit-idle-time=-1 --disable-shm=yes \
  -L "module-native-protocol-unix socket=$CLARITY_TEST_PULSE_SOCKET" \
  -L "module-null-sink sink_name=clarity_default_out" \
  -L "module-null-source source_name=clarity_default_in" >"$root/server.log" 2>&1 &
daemon=$!
for _ in {1..100}; do
  if pactl info >/dev/null 2>&1; then break; fi
  kill -0 "$daemon" 2>/dev/null || break
  sleep 0.1
done
pactl info >/dev/null || { tail -20 "$root/server.log"; exit 1; }
check() {
  timeout 50s "$1" --ignored --exact "$2" --nocapture | tee "$root/result"
  grep -Fq 'test result: ok. 1 passed;' "$root/result"
}
check "$media" voice_devices::tests::enumerated_endpoints_round_trip_without_starting_capture
check "$client" voice::audio::tests::named_voice_routes_survive_preflight_and_repeat_scans
check "$client" voice::audio::tests::losing_a_named_pulse_route_stops_the_call_and_blocks_stale_rejoin

# Neither selected endpoint is the default. Only the named source has a tone.
# Feed a paced signal. PulseAudio's sine source can deliver multi-second bursts.
pactl load-module module-null-sink sink_name=clarity_feed rate=48000 >/dev/null
pactl load-module module-remap-source master=clarity_feed.monitor source_name=clarity_tone >/dev/null
gst-launch-1.0 -q audiotestsrc is-live=true freq=400 volume=0.5 ! audioconvert ! pulsesink device=clarity_feed sync=false &
tone=$!
pactl load-module module-null-sink sink_name=clarity_selected_out rate=48000 >/dev/null
pactl set-default-source clarity_default_in
pactl set-default-sink clarity_default_out
check "$media" voice_devices::pulse::named_voice_reaches_only_the_selected_sink_and_respects_mute
check "$media" voice_devices::pulse::echo_reference_mix_reaches_only_the_selected_sink_and_respects_mute
