#!/usr/bin/env bash
# Exercise the production entrypoint without starting a network service.
set -euo pipefail
cd "$(dirname "$0")"
work=$(mktemp -d)
trap 'rm -rf -- "$work"' EXIT
sed -e 's|/etc/coturn/turnserver.conf|turnserver.conf|' \
    -e 's|/tmp/turnserver-runtime|"$work"/turnserver-runtime|' start.sh > "$work/start.sh"
export work PATH="$work:$PATH"
cat > "$work/turnserver" <<'SH'
#!/bin/sh
set -eu
test "$1" = -c
test -z "${TURN_SHARED_SECRET+x}"
test "$(stat -c %a "$2")" = 600
grep -qx 'static-auth-secret=disposable' "$2"
if [ -n "${TURN_TLS_CERT_PATH:-}" ]; then
  grep -q '^cert=' "$2"
  grep -q '^pkey=' "$2"
  ! grep -qx no-tls "$2"
else
  grep -qx no-tls "$2"
fi
SH
chmod +x "$work/turnserver"
export TURN_REALM=localhost TURN_EXTERNAL_IP=127.0.0.1 TURN_SHARED_SECRET=disposable
unset TURN_TLS_CERT_PATH TURN_TLS_KEY_PATH TURN_PORT TURNS_PORT TURN_RELAY_MIN_PORT TURN_RELAY_MAX_PORT
sh "$work/start.sh"
TURN_TLS_CERT_PATH=turnserver.conf TURN_TLS_KEY_PATH=turnserver.conf sh "$work/start.sh"
for invalid in TURN_PORT=0 TURNS_PORT=65536 TURN_RELAY_MIN_PORT=abc TURN_RELAY_MAX_PORT=1000 TURN_TLS_CERT_PATH=turnserver.conf; do
  if env "$invalid" sh "$work/start.sh" 2>/dev/null; then
    echo "Accepted invalid fixture $invalid" >&2
    exit 1
  fi
done
