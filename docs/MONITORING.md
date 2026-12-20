# Private monitoring

The server disables metrics by default. Set METRICS_BIND_ADDRESS to
127.0.0.1:9091 for a local Prometheus scrape at /metrics. Non-loopback
addresses fail startup. The public HTTP router never mounts the scrape
handler. Keep this property when adding a reverse proxy.

## Optional Compose stack

Add GRAFANA_ADMIN_PASSWORD to the private root .env. Use a unique random
password. From the repository root on the Linux deployment host run

```sh
docker compose --env-file .env -f deploy/compose.yaml -f deploy/monitoring.yaml config --quiet
docker compose --env-file .env -f deploy/compose.yaml -f deploy/monitoring.yaml up -d --build
```

Prometheus and Grafana share the app's network namespace. Keep both files
in subsequent Compose operations so the sidecars follow app replacement.
Only the dashboard is published on the host loopback interface. Forward
port 3030 over SSH and open http://127.0.0.1:3030 with user admin. The
password initializes the new Grafana volume. Rotate it in Grafana afterwards.
The Clarity Share dashboard and data source are provisioned automatically.
Retention is limited to 14 days or 1 GB of Prometheus data.

Prometheus evaluates the included rules locally. Add your own Alertmanager
routing for notifications. A co-located monitor cannot alert during a total
host outage. Use an independent HTTPS probe of /readyz for that case.

## Interpreting measurements

- Room count includes unclaimed rooms. Closures include administrative
  shutdown. Expirations include missed claim deadlines.
- Presenter and viewer counts measure authenticated signaling transports.
  Pending viewers and superseded open sockets may contribute. Authentication
  successes include resumes. Failures include rejected or timed-out attempts.
- ICE restart signals count requests and offers separately. Refresh counts
  are successful replies queued for delivery. Heartbeat timeouts count
  connections whose pong deadline passed. Full queues and command depth are
  instantaneous samples. A short spike between scrapes can be missed.
- HTTP 503 includes draining readiness probes. Check lifecycle logs before
  interpreting these responses as capacity exhaustion. HTTP 429 includes
  rejected playback reports. Watch process uptime for restarts.
- Use docker stats for container memory, CPU and network traffic and monitor
  the Linux host separately for file descriptor, disk and interface pressure.
  Coturn has separate allocation and bandwidth limits. Inspect its local
  logs and provider network metrics. Never forward raw payloads.

## Local TURN allocation probe

On the Linux Compose host with Python 3.10+ and coturn on host networking,
run this from a trusted checkout as the operator with Docker access.
Keep the pipe private. The app environment contains credentials. Never
run the inspect command alone, log its output or enable shell tracing.

```bash
set -o pipefail
docker inspect --format '{{json .Config.Env}}' clarity-share-app-1 |
  python3 -I scripts/check-turn.py
```

The probe uses the app's TURN secret to request one short-lived UDP
allocation on 127.0.0.1 and immediately requests its release. It sends no
media. A successful probe prints `clarity_turn_allocation=ok` and exits
zero. Sample every five minutes and alert on two consecutive failures or
missing samples. Keep only the fixed result, never the raw response.

| Result | Investigate |
| --- | --- |
| quota_reached (486) | Total concurrent allocations and overlapping ICE generations. The probe cannot establish another user's remaining quota. |
| capacity_exhausted (508) | Relay port range, sockets, file descriptors and memory |
| auth_failed | Shared secret agreement and host clock |
| unreachable | Socket error or timeout during the initial challenge or authenticated allocation. Check listener, port and container health. |
| release_failed | Missing or unsuccessful zero-lifetime refresh after allocation |
| Other nonzero result | Probe configuration, challenge, allocation or release exchange |

Loopback success cannot establish external reachability, TLS validity,
remaining bandwidth or delivery of real media. Check those separately.
Run `bash deploy/coturn/test-allocation.sh` to exercise disposable
loopback fixtures for bad credentials, quota, port exhaustion and recovery.

## Optional browser reports

Set VITE_PLAYBACK_METRICS=true **at build time and server startup** to enable
anonymous first-party browser reports. The default is off. Inform users
before enabling. Reports are individual fixed strings sent to /api/v1/playback
without cookies or referrers. There are no peer, room or device identifiers.
The server checks the origin, rejects payloads over 32 bytes and accepts
only known event names. It limits reports to 120 per source per minute.
These best-effort reports are untrusted and unsuitable for billing.

The denominator is a viewer's first admission to a live share. The numerator
for the ten-second indicator sums frame_under_3s and frame_3_to_10s. A frame
means the first browser stats sample showing decoded video. Stats polling
can add delay. The route is reported once when known. ICE failed observations
and terminal failure interruptions are separate counts. Native clients do
not contribute browser samples. Window boundaries, dropped reports and
short visits affect ratios. The initial alert threshold is below 95% over
15 minutes with at least 20 starts for five consecutive minutes. Investigate
with a fresh direct and forced relay test before attributing cause.

Other rules flag scrape failure for one minute, over 80% total or unclaimed room usage for five
minutes, and sustained full queues for one minute. Tune after collecting
a representative baseline.
