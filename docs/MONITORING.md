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

Prometheus evaluates the included rules locally. The default discovery
list is empty. No notifications leave the host. A co-located monitor
cannot alert during a total host outage. Use an independent HTTPS probe
of /readyz for that case.

### Scheduled group backups

When private groups are enabled, Prometheus expects evidence of a
[verified off-host backup](GROUP-RECOVERY.md#storage-and-schedule).
`ClarityGroupBackupUnverified` fires after one minute if the result
is missing, failed, older than 26 hours or over one minute in the future.
Guest-only installations have no group worker and need no receipt.

On Linux create a dedicated directory owned by the scheduled job user,
with group 10001 and mode 0750 for the standard app image. Set
`CLARITY_BACKUP_STATUS_DIR` to its absolute path in the private Compose
environment and in the scheduler. Add `-f deploy/backup-monitoring.yaml`
after the monitoring overlay when provisioning or replacing the app.
This mounts only the status directory read-only. Keep backups, keys and
logs elsewhere. Use a different directory for each deployment and start
with an empty one after restoring or changing volumes.

Have the daily scheduler run the following from the repository root,
replacing the example executable with the operator's synchronous job.
It must create a fresh snapshot, verify it, transfer it encrypted and
verify retrieval and decryption off-host before returning zero.

```bash
bash scripts/monitor-group-backup.sh /opt/operator/backup-and-verify-clarity
```

The wrapper uses `flock` to reject concurrent runs. It atomically writes
the job start time on success or zero on failure and returns the job's
exit code. The private scrape exposes only this Unix timestamp as
`clarity_group_backup_verified_timestamp_seconds`. A missing or malformed
file reports zero. Check scheduler failures independently, including a
killed job or unwritable status directory that leaves an older timestamp.
The timestamp reflects the job's exit status. Verify a restore before
trusting the job and configure the webhook below for external delivery.

### Optional operator webhook

Use a private HTTPS endpoint that accepts Alertmanager webhook JSON and
returns a 2xx response. The receiver gets rule names, labels, timestamps,
internal service URLs and operator guidance. Treat its URL as a secret.
Do not use a chat webhook that requires a different payload format.

On the Linux host, put only the URL on one line in a file outside the
checkout. Set `CLARITY_WEBHOOK_FILE` in the private .env to its absolute
path. Compose mounts the file into Alertmanager. Keep its parent directory
private and give the container's unprivileged user read access to the file.
Do not put the URL in the environment, shell history or Git.

On an existing monitored stack, keep any voice and release overrides
in the Compose command. With the app already running, update only the
two monitoring services. For example, on a base monitored installation

```bash
stack=(docker compose --env-file .env -f deploy/compose.yaml -f deploy/monitoring.yaml -f deploy/alerting.yaml)
"${stack[@]}" config --quiet &&
  "${stack[@]}" up -d --no-deps --force-recreate prometheus alertmanager
```

Alertmanager listens only on 127.0.0.1:9093 inside the app network
namespace. Clustering is disabled. The route groups by alert name,
waits ten seconds for a new group, sends updates at one-minute intervals
and repeats ongoing alerts every four hours. It sends resolutions
and refuses HTTP redirects. Verify both firing and resolution at the
chosen destination in an authorized rehearsal. A successful scrape
alone cannot confirm delivery.

The **Optional operator webhook** panel uses the same private discovery
file as notification routing. It stays empty without the overlay.
Prometheus scrapes Alertmanager on loopback and retains configuration
health and aggregate webhook request and notification counts alongside
its own scrape statistics. No receiver URL is needed in Grafana.

If reachability or configuration health drops to zero, check the running
container, shared network namespace, configuration and secret file access.
Failed attempts can be transient. A failed notification means the send
did not succeed. Check the receiver's availability, TLS and response
codes without copying its URL into logs or tickets. Verify a test delivery
after remediation. An unavailable Alertmanager cannot notify you of its
own outage, so monitor the check below independently.

Keep the overlay on upgrades and rollback. After rotating the file,
recreate Alertmanager to refresh its mount. To disable delivery, stop
and remove only Alertmanager with the overlay, then recreate Prometheus
without the alerting overlay to restore empty discovery. Keep its data
volume and the other services intact.

Run `bash scripts/test-alerting.sh` on Linux with Docker Compose
supporting `!reset` to exercise the route without contacting an operator.
The disposable project shares a network namespace with only loopback.
It increments the unconfirmed eviction counter while voice control is
healthy, then triggers a separate control outage after the first alert
has reached the receiver. For each alert the receiver rejects the first
firing request with HTTP 503, accepts the retry and requires a resolution.
Allow up to eight minutes for scrapes, evaluation, expiry of the real
five-minute window and delivery.

### Check the provisioned stack

Wait at least a minute for two scrapes and a rule evaluation. On the host
or through a trusted loopback SSH forward, use the current Grafana admin
password, which may have changed since provisioning. In Bash run

```bash
(
  read -rs -p 'Grafana password: ' GRAFANA_ADMIN_PASSWORD && echo &&
  export GRAFANA_ADMIN_PASSWORD &&
  python3 scripts/check-monitoring.py --voice
)
```

Use `--groups` for groups without voice, omit both flags for a guest-only
host and set `--port` for a different local forward. The check compares
panel titles, types, positions, legends, data sources, queries and alert
names with the checkout. It queries Prometheus through Grafana and
requires finite samples, healthy scrapes and inactive rules. A pending
alert also fails the check.

With `--groups` or `--voice`, the check also queries the latest backup
receipt directly. It requires one positive timestamp within the last
26 hours and tolerates up to 60 seconds of forward clock skew. This
catches a failed job as soon as Prometheus scrapes it, even before the
next alert evaluation. After a successful retry, allow the alert to clear.

To rehearse this on Linux, cache the Prometheus and Grafana images from
`deploy/monitoring.yaml`, `python:3.13-alpine` and a local Clarity app
image. Run `bash scripts/test-backup-stack.sh clarity-share:ci` with
your app image name. The disposable project uses loopback only and
checks missing, successful, failed and recovered job results through
Grafana. The job commands simulate outcomes without copying any data.

Add `--alerting` if the operator webhook is enabled. For example, use
`python3 scripts/check-monitoring.py --voice --alerting` with the password
provided as above. This requires a single local Alertmanager destination,
a healthy scrape, a successful configuration load and no final webhook
failures observed over the last 15 minutes. Individual failed attempts
remain visible even if the retry succeeds. This read-only check sends
no test alert. Keep the separate receiver delivery rehearsal.

If a provisioned panel differs after an upgrade, check that the mounted
JSON matches the release. Recreate just the Grafana service with the
same Compose files and environment to refresh the file mount and reload
provisioning. Retain the dashboard volume. Repeat the check.

For a layout check, open the six-hour view with data in all panels.
Scroll to the private group panels to load the lower rows. Check both
columns at desktop width and the single column at phone width. Verify
that all eight playback event labels fit and that the signs of an outage
are readable. Test external notification delivery separately.

## Private group workload

The private listener emits the following fixed series only when groups
are enabled. Scraping uses in-memory counters and never queries SQLite.
A missing series may mean the group configuration is absent. Confirm that
the intended instance is serving groups before interpreting a quiet graph.

- `clarity_group_worker_up` reports whether the SQLite queue accepts
  senders. Zero for a minute warrants checking shutdown and worker logs.
  A stalled worker can still show one. Compare `clarity_group_queue_depth`
  with `clarity_group_queue_capacity` (64 jobs). The alert fires after
  one minute above 80% or a sustained five-minute window containing a
  rejected submission (`clarity_group_queue_rejected_total`). Check disk
  latency, CPU and transaction contention before increasing limits.
- `clarity_group_unavailable_total` counts unavailable replies observed
  after successful submission, including lost replies and disabled voice.
  Five in five minutes or any failure to remove expired files
  (`clarity_group_expiry_errors_total`) triggers the storage alert after
  one minute. Check disk space, permissions and voice configuration.
  Preserve the database and WAL together when investigating failed writes.
- `clarity_group_rate_limited_total` counts group commands refused by
  the socket or shared source budget, or the one for recovery and device
  codes. Check for synchronized polling behind one address and repeated
  attempts with such codes. Consult
  [shared address sizing](CAPACITY.md#shared-address-workload) before
  changing the source allowance.
- `clarity_group_file_transfers` counts occupied slots out of four.
  `clarity_group_file_busy_total` counts attempts denied a slot. Check for
  slow transfers and retry with backoff.
  `clarity_group_media_transfers` and `clarity_group_media_busy_total` say
  the same about voice messages and videos, which have four slots of their
  own. One of 50 MB can take half an hour on a slow line.
- `clarity_group_gif_requests_total` counts requests to
  [GifSnap](GROUPS.md#gifs). `clarity_group_gif_errors_total` counts
  searches and pictures that failed. Either GifSnap did not answer or sent
  nothing usable, or too many requests were waiting. A GIF that no longer
  exists or is above 8 MB is no error, and neither are words that GifSnap
  refuses. If errors keep rising, check DNS and outgoing HTTPS. If both work,
  GifSnap may have changed its service. The log says at most once a minute
  that the provider cannot be reached. `clarity_group_gif_cache_bytes` is
  the memory for cached pictures, up to 64 MB. All three stay zero while GIFs
  are off.
- `clarity_group_voice_enabled` reports configuration.
  When enabled, `clarity_voice_control_up` checks an authenticated
  loopback request at scrape time. A minute of failures triggers
  `ClarityVoiceControlUnavailable`. Check the voice container, shared
  app network namespace and matching credentials. Avoid printing the
  environment. Repeat the [voice probe](DEPLOYMENT.md#optional-group-voice).
  Guest readiness stays independent. If control is healthy but audio
  fails, check the advertised IPv4, UDP 17882 and TURN allocation.
  `clarity_group_voice_tasks` counts held permits out of 128 including
  admission and eviction work. Verify SFU health and eviction if it stays
  high after users leave. It cannot establish successful audio delivery.
- Check the routing plan alongside the host's network graph. These gauges
  sum all calls without participant or room labels. A link is one source
  going to one recipient. A screen and its optional sound count together.
  - `clarity_group_voice_peer_microphone_links` and
    `clarity_group_voice_peer_screen_links` count peer deliveries. TURN can
    still carry their encrypted packets through the host.
  - `clarity_group_voice_requested_links` counts deliveries through LiveKit
    by user choice. `clarity_group_voice_capacity_links` counts deliveries
    moved after sustained pressure.
  - `clarity_group_voice_sfu_microphone_sources` and
    `clarity_group_voice_sfu_screen_sources` count distinct sources routed
    through LiveKit. Two people speaking directly with one watched screen
    produce two peer microphone links, one peer screen link and zero SFU
    sources. Two viewers moved to LiveKit for the same screen produce two
    capacity links and one SFU screen source.
  - `clarity_group_voice_legacy_seats` counts connected clients without
    peer signaling. Their own uploads are outside the plan. All gauges
    describe authorized routes. Use transport counters to confirm actual
    bytes, negotiated paths and successful playback.
- `clarity_group_voice_unconfirmed_evictions_total` counts claimed voice
  grants for which all removal attempts failed to confirm departure.
  It includes follow-on removals when Clarity retires the rest of a room.
  One incident can affect several grants. The counter carries no labels.
  A positive increase over five minutes triggers
  `ClarityVoiceEvictionUnconfirmed` even if the room-list probe succeeds.
  See **Private group errors over 5 minutes** in Grafana.

### Responding to an unconfirmed voice removal

Treat the old media room as potentially active. Clarity closes its
signaling connections and moves future admissions to a fresh room.
Standard clients stop capture and authorized users can rejoin muted.
If continued media access is unacceptable, stop the voice service using
the active Compose overlays. This interrupts every voice channel and
shared screen on the relay. Keep the app running for chat.

Check the app's `Voice eviction could not be confirmed` warnings, relay
availability, credentials, room administration permissions and timeouts
on `RemoveParticipant`. Keep requests, tokens and participant details
out of logs. After remediation, start the relay if stopped, run the
[voice probe](DEPLOYMENT.md#optional-group-voice) and check a disposable
call through join and leave. Confirm the counter stays flat after
cleanup. A cleared alert only means the recent increase aged out.

Run `promtool test rules deploy/monitoring/alerts.test.yml` from the
repository root to check firing and recovery without sending notifications.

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
- HTTP 503 includes draining readiness probes and GIFs that GifSnap did not
  deliver. Check lifecycle logs and the GIF errors before interpreting these
  responses as capacity exhaustion. HTTP 429 includes rejected playback
  reports and GIF requests. Watch process uptime for restarts.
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
