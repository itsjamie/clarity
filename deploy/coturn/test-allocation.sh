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
image=coturn/coturn:4.14.0-r0@sha256:0c0e8fc0c263b85a134e9e4242b5e46e1f4c077c5029633511191c05b5c2c814
if ! docker image inspect "$image" >/dev/null 2>&1; then
  docker pull "$image" || { sleep 3; docker pull "$image"; }
fi
for mode in quota_reached capacity_exhausted; do
  quota=2
  [[ $mode == capacity_exhausted ]] && quota=10
  fixture=$(docker run --rm -d -p 127.0.0.1::3478/udp --env TURN_SHARED_SECRET \
    --entrypoint /bin/sh "$image" -ec '
      umask 077
      echo "static-auth-secret=$TURN_SHARED_SECRET" >/tmp/turn.conf
      exec turnserver -c /tmp/turn.conf --use-auth-secret --realm=test.invalid \
        --fingerprint --stale-nonce=600 --user-quota=64 --mobility \
        --no-tls --no-dtls --no-cli --pidfile=/tmp/turn.pid --total-quota="$1" \
        --min-port=49160 --max-port=49161' sh "$quota")
  port=$(docker port "$fixture" 3478/udp)
  export TURN_PORT=${port##*:}
  python3 - "$mode" <<'PY'
import os
import runpy
import sys
import time
from contextlib import ExitStack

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

# Coturn acknowledges zero lifetime before retiring an allocation. Keep
# successful reservations while waiting for the next slot to become free.
def reserve(count):
    deadline = time.monotonic() + 10
    with ExitStack() as held:
        for _ in range(count):
            while True:
                result = held.enter_context(probe["allocation"](os.environ))
                if result == "ok":
                    break
                if result not in ("quota_reached", "capacity_exhausted") or time.monotonic() >= deadline:
                    raise AssertionError(result)
                time.sleep(0.5)
        if count == 2:
            result = check(os.environ)
            assert result == sys.argv[1], result
            print(result)

reserve(2)
reserve(1)
PY
  cleanup
  fixture=
done
