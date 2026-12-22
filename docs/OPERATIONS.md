# Operating a single Clarity host

Use [Deployment](DEPLOYMENT.md) to provision DNS, the firewall, Caddy and
coturn. Use [Releasing](RELEASING.md) for the exact image and rollback
commands. Keep the previous verified bundle, its matching Compose files,
a protected copy of the environment and the Caddy data volume. Test restores
on an isolated host. Guest rooms, their chat and live presence cannot be
restored. For persistent group messages and attachments, follow
[private group backup and recovery](GROUP-RECOVERY.md).

The server image contains a static executable running as UID 10001.
For an in-container check run `docker compose --env-file .env -f deploy/compose.yaml exec -T app /usr/local/bin/clarity-server --probe /readyz`.
The probe also accepts /healthz and /. There is no shell in the image.

## Before admitting users

1. Validate the private configuration on the host. Run the following from
   the repository root. Include the voice, monitoring, alerting and image override files
   used at installation in every Compose invocation.

   ```sh
   docker compose --env-file .env -f deploy/compose.yaml config --quiet
   docker compose --env-file .env -f deploy/compose.yaml ps
   docker compose --env-file .env -f deploy/compose.yaml stats --no-stream
   ```

   Avoid printing the rendered configuration. It contains secrets.
2. Probe /healthz and /readyz over the public HTTPS origin. Confirm the
   metrics listener is private and the expected proxy hop count matches
   the deployment. Verify both certificate chains if TURNS is configured.
3. Create a short-lived room with test content. Join from another network,
   confirm video, audio, authorization and removal, then close it. Check
   both a direct path and a forced relay using [diagnostics](WEBRTC-DIAGNOSTICS.md).
4. If using the [operator webhook](MONITORING.md#optional-operator-webhook),
   verify the intended receiver gets both outage and recovery notifications
   in a rehearsal. Keep an independent probe for loss of the entire host.
5. Record the build digest, time, success counts, resource peaks and route
   types. Exclude URLs with fragments, identities and transport payloads.

## During operation

Review [service indicators](MONITORING.md) and [capacity](CAPACITY.md).
Track admission failures, playback, process restarts, relay allocation
errors, free disk, file descriptors, NIC saturation and transfer allowance.
Check certificate renewal before expiry. Rate limits are per source so
users behind shared gateways can affect one another.

When load approaches the tested envelope, pause new invitations and check
the limiting resource. Preserve existing sessions where possible. A larger
room limit cannot create relay ports or presenter upload capacity. Collect
aggregate changes over the incident window and follow [Troubleshooting](TROUBLESHOOTING.md).

## Maintenance and rollback

Schedule a quiet period and warn users that a restart ends remaining rooms.
Wait for active usage to fall. Send SIGTERM with Compose stop on the app
service. The server withdraws readiness, refuses creation and lets existing
rooms run until empty or DRAIN_SECONDS elapses. Allow five more seconds
for cleanup and additional stop margin. Keep the reverse proxy and relay
available while draining. A forced kill bypasses close notifications.

Verify a [pre-upgrade snapshot](GROUP-RECOVERY.md) and the existing data
mount using the [release procedure](RELEASING.md). Keep the stopped app
container for that check. Start the verified replacement. Check readiness,
new admission and a decoded frame before reopening access. On failure,
check schema and retention compatibility before rolling back. If incompatible,
recover the previous snapshot in isolation and reconcile access changes.
Restore the previous image and compatible settings, recreate the monitoring
sidecars with the app and repeat the checks. A single host has a service gap
during replacement. Multiple independent replicas cannot share room state.

Rotate the two HMAC keys independently. Rotate the TURN shared secret on
the server and relay together during maintenance. For suspected exposure
prioritize revocation over waiting for sessions to finish. Replace affected
credentials, restrict access to logs and backups, and retest with a new
invitation. Never ask a user to send a private identity or an invitation
for incident diagnosis.
