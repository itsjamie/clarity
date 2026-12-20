#!/usr/bin/env bash
# Disposable loopback-only TURN, independent of the host's Clarity installation.
set -euo pipefail
cd "$(dirname "$0")/../.."
export TURN_SHARED_SECRET
TURN_SHARED_SECRET=$(openssl rand -hex 32)
fixture=
cleanup() {
  if [[ -n $fixture ]]; then docker stop -t 1 "$fixture" >/dev/null; fi
}
trap cleanup EXIT
for mode in quota_reached capacity_exhausted; do
  quota=2
  [[ $mode == capacity_exhausted ]] && quota=10
  fixture=$(docker run --rm -d -p 127.0.0.1::3478/udp --env TURN_SHARED_SECRET \
    --entrypoint /bin/sh coturn/coturn:4.14.0-r0 -ec '
      umask 077
      echo "static-auth-secret=$TURN_SHARED_SECRET" >/tmp/turn.conf
      exec turnserver -c /tmp/turn.conf --use-auth-secret --realm=test.invalid \
        --no-tls --no-dtls --no-cli --pidfile=/tmp/turn.pid --total-quota="$1" \
        --min-port=49160 --max-port=49161' sh "$quota")
  port=$(docker port "$fixture" 3478/udp)
  export TURN_PORT=${port##*:}
  python3 - "$mode" <<'PY'
import os
import runpy
import sys
import time

probe = runpy.run_path("scripts/check-turn.py")
check = probe["check"]
for attempt in range(10):
    try:
        result = check(os.environ)
    except OSError:
        time.sleep(0.2)
    else:
        assert result == "ok", result
        break
else:
    raise SystemExit("coturn failed to start")
assert check(dict(os.environ, TURN_SHARED_SECRET="wrong")) == "auth_failed"

# Coturn acknowledges zero lifetime before retiring the allocation.
time.sleep(2)
# Hold two live allocations. The third must report the configured limit.
allocate = probe["allocation"]
with allocate(os.environ) as first, allocate(os.environ) as second:
    results = [first, second, check(os.environ)]
assert results == ["ok", "ok", sys.argv[1]], results
time.sleep(2)
assert check(os.environ) == "ok"
print(results)
PY
  cleanup
  fixture=
done
