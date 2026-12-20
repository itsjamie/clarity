#!/bin/sh
set -eu

: "${TURN_REALM:?TURN_REALM is required}"
: "${TURN_SHARED_SECRET:?TURN_SHARED_SECRET is required}"
: "${TURN_EXTERNAL_IP:?TURN_EXTERNAL_IP is required}"
: "${TURN_PORT:=3478}"
: "${TURNS_PORT:=5349}"
: "${TURN_RELAY_MIN_PORT:=49160}"
: "${TURN_RELAY_MAX_PORT:=49260}"

for port in "$TURN_PORT" "$TURNS_PORT" "$TURN_RELAY_MIN_PORT" "$TURN_RELAY_MAX_PORT"; do
  case "$port" in
    *[!0-9]*|0*|??????*) echo 'Invalid TURN port' >&2; exit 1 ;;
  esac
  if [ "$port" -gt 65535 ]; then
    echo 'Invalid TURN port' >&2
    exit 1
  fi
done
if [ "$TURN_RELAY_MIN_PORT" -gt "$TURN_RELAY_MAX_PORT" ]; then
  echo 'TURN relay port range is reversed' >&2
  exit 1
fi
if [ -n "${TURN_TLS_CERT_PATH:-}" ] || [ -n "${TURN_TLS_KEY_PATH:-}" ]; then
  if [ ! -r "${TURN_TLS_CERT_PATH:-}" ] || [ ! -r "${TURN_TLS_KEY_PATH:-}" ]; then
    echo 'Both TURN TLS files must be mounted and readable' >&2
    exit 1
  fi
fi

umask 077
runtime_config=$(mktemp /tmp/turnserver-runtime.XXXXXXXX)
cat /etc/coturn/turnserver.conf > "$runtime_config"
{
  printf 'realm=%s\n' "$TURN_REALM"
  printf 'static-auth-secret=%s\n' "$TURN_SHARED_SECRET"
  printf 'listening-port=%s\n' "$TURN_PORT"
  printf 'tls-listening-port=%s\n' "$TURNS_PORT"
  printf 'min-port=%s\n' "$TURN_RELAY_MIN_PORT"
  printf 'max-port=%s\n' "$TURN_RELAY_MAX_PORT"
  if [ -n "${TURN_PRIVATE_IP:-}" ]; then
    printf 'external-ip=%s/%s\n' "$TURN_EXTERNAL_IP" "$TURN_PRIVATE_IP"
  else
    printf 'external-ip=%s\n' "$TURN_EXTERNAL_IP"
  fi
  if [ -n "${TURN_TLS_CERT_PATH:-}" ] && [ -n "${TURN_TLS_KEY_PATH:-}" ]; then
    printf 'cert=%s\n' "$TURN_TLS_CERT_PATH"
    printf 'pkey=%s\n' "$TURN_TLS_KEY_PATH"
  else
    printf 'no-tls\n'
    printf 'no-dtls\n'
  fi
} >> "$runtime_config"

unset TURN_SHARED_SECRET
exec turnserver -c "$runtime_config"
