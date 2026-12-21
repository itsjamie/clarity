#!/usr/bin/env bash
# Linux only. The test permits loopback peers and must never use the production config.
set -euo pipefail
cd "$(dirname "$0")/../.."
mode=${1:-udp}
voice_transport=
case "$mode" in
  voice-udp|voice-tcp|voice-tls)
    mode=${mode#voice-}
    voice_transport=$mode
    ;;
esac
case "$mode" in
  udp|mesh) disable=no-tcp ;;
  tcp|tls|native|mixed) disable=no-udp ;;
  *) echo 'usage: bash deploy/coturn/test-relay.sh [udp|tcp|tls|mesh|native|mixed|voice-udp|voice-tcp|voice-tls]' >&2; exit 2 ;;
esac

umask 077
tmp=$(mktemp -d /tmp/clarity-relay.XXXXXXXX)
readonly tmp
cleanup() {
  if [[ -n ${pid:-} ]]; then
    kill "$pid" 2>/dev/null || true
    wait "$pid" 2>/dev/null || true
  fi
  [[ "$tmp" == /tmp/clarity-relay.???????? ]] && rm -rf -- "$tmp"
}
trap cleanup EXIT
secret=$(openssl rand -hex 32)
cat > "$tmp/test.conf" <<EOF
realm=clarity.test
listening-ip=127.0.0.1
relay-ip=127.0.0.1
listening-port=13478
min-port=55000
max-port=55063
no-dtls
no-cli
no-multicast-peers
allow-loopback-peers
denied-peer-ip=0.0.0.0-255.255.255.255
allowed-peer-ip=127.0.0.1
fingerprint
use-auth-secret
static-auth-secret=$secret
userdb=$tmp/turn.db
pidfile=$tmp/turn.pid
log-file=stdout
$disable
EOF
unset TURN_TLS_CERT_PATH TURN_TLS_KEY_PATH
export TURN_PORT=13478 TURN_HOST=127.0.0.1
if [[ $mode == tls ]]; then
  # Keep plain TURN URLs pointed at an unused port. Only the TURNS URL
  # reaches this service. Trust the test CA only in a disposable browser home.
  export TURN_PORT=13479 TURNS_PORT=13549
  export TURN_TLS_CERT_PATH="$tmp/leaf.pem" TURN_TLS_KEY_PATH="$tmp/leaf.key"
  openssl req -x509 -newkey rsa:2048 -nodes -days 1 -subj /CN=ClarityTestCA \
    -addext basicConstraints=critical,CA:true -keyout "$tmp/ca.key" -out "$tmp/ca.pem"
  openssl req -new -newkey rsa:2048 -nodes -subj /CN=127.0.0.1 \
    -keyout "$TURN_TLS_KEY_PATH" -out "$tmp/leaf.csr"
  printf '%s\n' 'subjectAltName=IP:127.0.0.1' 'extendedKeyUsage=serverAuth' \
    'basicConstraints=critical,CA:false' > "$tmp/extensions"
  openssl x509 -req -in "$tmp/leaf.csr" -CA "$tmp/ca.pem" -CAkey "$tmp/ca.key" \
    -CAcreateserial -days 1 -extfile "$tmp/extensions" -out "$TURN_TLS_CERT_PATH"
  for db in "$tmp/home/.pki/nssdb" "$tmp/home/.local/share/pki/nssdb"; do
    mkdir -p "$db"
    certutil -N --empty-password -d "sql:$db"
    certutil -A -d "sql:$db" -n ClarityTestCA -t 'C,,' -i "$tmp/ca.pem"
  done
  printf 'tls-listening-port=%s\ncert=%s\npkey=%s\n' \
    "$TURNS_PORT" "$TURN_TLS_CERT_PATH" "$TURN_TLS_KEY_PATH" >> "$tmp/test.conf"
else
  echo no-tls >> "$tmp/test.conf"
fi
turnserver -c "$tmp/test.conf" > "$tmp/turn.log" 2>&1 &
pid=$!
for _ in {1..50}; do
  kill -0 "$pid" || { echo 'coturn exited during startup' >&2; exit 1; }
  [[ -s "$tmp/turn.pid" ]] && break
  sleep 0.1
done
[[ -s "$tmp/turn.pid" ]] || { echo 'coturn did not start' >&2; exit 1; }

if [[ $mode == tls ]]; then
  timeout 10 openssl s_client -connect "127.0.0.1:$TURNS_PORT" -verify_ip 127.0.0.1 \
    -verify_return_error -CAfile "$tmp/ca.pem" -brief </dev/null
  export PLAYWRIGHT_BROWSERS_PATH="${PLAYWRIGHT_BROWSERS_PATH:-${XDG_CACHE_HOME:-$HOME/.cache}/ms-playwright}"
  export RUSTUP_HOME="${RUSTUP_HOME:-$HOME/.rustup}" CARGO_HOME="${CARGO_HOME:-$HOME/.cargo}"
  export HOME="$tmp/home" XDG_DATA_HOME="$tmp/home/.local/share" XDG_CONFIG_HOME="$tmp/home/.config"
fi
export TURN_SHARED_SECRET="$secret" CLARITY_FORCE_RELAY=1
if [[ $mode == native ]]; then
  CLARITY_MEDIA_HEADLESS=1 cargo test --locked -p clarity-media --test native_turn -- --ignored --exact relay_rotation --nocapture
  exit 0
fi
cd web
if [[ -n $voice_transport ]]; then
  CLARITY_VOICE_RELAY="$voice_transport" node scripts/test-voice.mjs
elif [[ $mode == mesh ]]; then
  CLARITY_TEST_MESH=1 node node_modules/@playwright/test/cli.js test tests/resilience.spec.ts
elif [[ $mode == mixed ]]; then
  TURN_CREDENTIAL_TTL_SECONDS=20 CLARITY_NATIVE_TESTS=1 CLARITY_TEST_NATIVE_ROTATION=1 \
    node node_modules/@playwright/test/cli.js test tests/native.spec.ts -g 'native receiver'
else
  TURN_CREDENTIAL_TTL_SECONDS=20 CLARITY_TEST_ROTATION=1 \
    node node_modules/@playwright/test/cli.js test tests/relay.spec.ts
fi
