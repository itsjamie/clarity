#!/usr/bin/env bash
# Disposable Compose project. The metrics fixture and webhook share only
# loopback with the two monitoring processes. No operator secrets are read.
set -euo pipefail
cd "$(dirname "$0")/../deploy"
lab=$(mktemp -d)
export CLARITY_WEBHOOK_FILE="$lab/url" GRAFANA_ADMIN_PASSWORD=unused
printf '%s\n' 'http://127.0.0.1:9091/alerts' > "$lab/url"
chmod 644 "$lab/url"
cat > "$lab/lab.yaml" <<'EOF'
services:
  app:
    image: python:3.13-alpine
    network_mode: none
    ports: !reset []
    command: [python, -u, /fixture.py]
    volumes:
      - ../scripts/alert-fixture.py:/fixture.py:ro
  prometheus:
    restart: "no"
  alertmanager:
    restart: "no"
EOF
stack=(docker compose --env-file /dev/null -p "clarity-alert-test-$$"
  -f monitoring.yaml -f alerting.yaml -f "$lab/lab.yaml")
cleanup() {
  "${stack[@]}" down -v --timeout 5
  rm -f "$lab/url" "$lab/lab.yaml"
  rmdir "$lab"
}
trap cleanup EXIT
"${stack[@]}" up -d app prometheus alertmanager
# Allow the actual five-minute increase window to expire, followed by
# rule evaluation and Alertmanager's one-minute group interval.
for attempt in {1..96}; do
  if "${stack[@]}" exec -T app test -f /tmp/delivered; then
    "${stack[@]}" logs app
    exit 0
  fi
  sleep 5
done
"${stack[@]}" logs app prometheus alertmanager
exit 1
