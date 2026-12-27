# Single-VPS deployment

For existing Windows checkouts, Git can leave CRLF files on disk after an
attributes change. Deploy from a fresh checkout or use
`git archive --format=tar -o deploy.tar HEAD deploy scripts .env.example`
and extract on Linux. Keep the host's private environment file separate.

Compose binds the app to `0.0.0.0:8080` inside its container so Caddy
can reach it at `app:8080`. The `APP_BIND_ADDRESS` setting in the sample
environment applies to standalone runs only.

## Optional private groups

Follow [Groups setup and recovery](GROUPS.md) to configure the creator's
public key and protect the persistent `groups_data` volume. The default
configuration leaves group access disabled. Set up [group backups and restore drills](GROUP-RECOVERY.md) before inviting members. Never use `down -v` on a host
with persistent data. Record the actual volume name after provisioning
or recovery. [Reviewed releases](RELEASING.md#running-the-reviewed-server-image)
require it as `CLARITY_GROUPS_VOLUME`, including on guest-only deployments.
A host running a release from before groups has no such volume yet. Create
and adopt one during its
[first upgrade](RELEASING.md#first-upgrade-from-a-release-without-groups).

With groups enabled, the server fetches [GIFs](GROUPS.md#gifs) from GifSnap
for its members. It connects to `gifsnap.com` and `media.gifsnap.com` on
port 443, directly and without regard to proxy settings. Set
`GROUPS_GIFS=off` if it must not do that. If the host blocks these
connections, only GIFs fail. The image contains the certificate authorities
that the server trusts, and rebuilding it with `--pull` updates them.
Outside the image the server uses those of the operating system.

Voice messages and videos can add 1 GB to the database and to every backup
that you keep. `GROUPS_MEDIA_MB` in the private environment file changes this
space, and `0` takes no new ones. See [the limits](GROUPS.md#limits-and-recovery)
and [the space for backups](GROUP-RECOVERY.md#storage-and-schedule).

## Optional group voice

On Linux amd64, enable private groups first. For a host with a directly
assigned public IPv4, set `VOICE_MEDIA_IP` to that address and store a new
`openssl rand -hex 32` value as `VOICE_API_SECRET` in the private .env.
Allow UDP 17882 through the host and provider firewalls. Keep TCP 17880
on loopback. Clarity authorizes signaling through the existing HTTPS
origin. Proxy both the LiveKit signaling socket and `/api/v1/voice/peers`
through Clarity. Direct audio and watched screens travel between clients.
The LiveKit operator can access media forwarded on request or when upload
is limited. Keep coturn configured for clients that cannot use direct UDP.

The optional voice overlay and the local call lab enable LiveKit's
[send-side bandwidth estimation](https://github.com/livekit/livekit/blob/v1.14.1/config-sample.yaml#L125-L141).
They also set `rtc.congestion_control.stream_allocator.probe_mode` to
`media` for [recovery after congestion](VOICE-LAB.md#constrained-viewer).
Apply the overlay during a planned call drain. Confirm playback and
microphone continuity on the target networks. If higher-layer probes
cause dropouts on a constrained link, restore `probe_mode: padding` and
recreate the voice service after draining calls. Removing the whole
`rtc.congestion_control` block also reverts send-side estimation.

From the repository root on a new host, after configuring the base stack,
build the separate checksum-pinned LiveKit 1.14.1 image and start both
services with the overlay. For reviewed deployments and upgrades, first
[preserve the current relay](RELEASING.md#preserving-and-restoring-group-voice)
and follow the [release instructions](RELEASING.md#running-the-reviewed-server-image)
to pin both image IDs and drain calls before replacement.

```bash
bash scripts/build-voice-image.sh &&
docker compose --env-file .env -f deploy/compose.yaml -f deploy/voice.yaml up -d --build &&
docker compose --env-file .env -f deploy/compose.yaml -f deploy/voice.yaml exec -T app /usr/local/bin/clarity-server --probe-voice
```

Retry the probe after startup. It makes an authenticated, randomly
filtered room query. Also join with two members on separate networks,
unmute, share a screen and verify playback in each direction. Check
[voice monitoring](MONITORING.md#private-group-workload) if the probe fails.
Keep the overlay on subsequent Compose commands.

Voice and the monitoring services join the app's network namespace. If
the app container restarts by itself, for example after a crash, they can
stay in the old namespace and calls stop working. Check the probe after
any unplanned app restart. If it fails, recreate them with the overlays
in use:

```bash
docker compose --env-file .env -f deploy/compose.yaml -f deploy/voice.yaml up -d --no-deps --force-recreate voice
```

To disable voice, drain
calls, run `stop voice` and `rm -f voice` with the overlay, then recreate
the app and any monitoring services without the voice overlay. Close
UDP 17882. Preserve the group volume.

## Room admission

`MAX_ROOMS` defaults to 500 per server, including rooms waiting for a presenter.
The separate `MAX_UNCLAIMED_ROOMS` cap defaults to 128. Either limit
returns HTTP 503 on creation. Existing rooms remain available.
`UNCLAIMED_ROOM_TTL_SECONDS` defaults to 120. The first presenter must
authenticate within that window even if viewers have already joined.
Both settings must be positive. Size the cap using load tests on your host.
The default does not predict how many relayed streams your network can carry.

Upgrading from the old example configuration? Raise AUTH_RATE_LIMIT from 10 to 30 to permit a presenter and ten viewers behind one NAT to authenticate and reconnect. Existing .env values override the new defaults. See [capacity](CAPACITY.md) for all shared budgets.

## Host requirements

Use a public Linux VPS with Docker Engine, Compose v2, a stable public IPv4 address, enough CPU for encrypted packet forwarding, and enough network quota for the intended relay bitrate. The host must expose UDP; platforms limited to HTTP/TCP cannot run a complete TURN deployment.

The supplied Compose file uses host networking for coturn. This is deliberate: it avoids publishing a large relay-port range through Docker's userland/NAT layer and gives ICE candidates predictable addresses. It also removes container-network isolation for coturn, so run this stack only on a dedicated, hardened Linux host and bind no unrelated coturn services.

The application container is exposed only on the private Compose network. The
Compose file sets `TRUSTED_PROXY_HOPS=1`, allowing per-client rate limits to use
Caddy's immediate client address. Direct deployments must leave this at `0`;
only raise it when every hop between the public listener and the application is
controlled and trusted.

## DNS

Create these records before starting Caddy:

| Record | Example | Target |
| --- | --- | --- |
| `A` | `share.example.com` | VPS public IPv4 |
| `A` | `turn.example.com` | the same VPS public IPv4 |

Set `APP_DOMAIN`/`PUBLIC_BASE_URL` to the share name and `TURN_HOST`/`TURN_REALM` to the TURN name. Add `AAAA` records only after configuring and testing IPv6 listeners, external addresses, and firewall rules; a broken IPv6 path is worse than no AAAA record.

## Firewall

Allow at minimum:

- `80/tcp` and `443/tcp` for Caddy and WSS.
- `3478/udp` and `3478/tcp` for STUN/TURN.
- `5349/tcp` only when TURNS is configured.
- `49160-49260/udp`, or the exact `TURN_RELAY_MIN_PORT` through `TURN_RELAY_MAX_PORT` range.

The default range provides 101 relay ports. Capacity depends on traffic shape and address family; widen it for sustained concurrency, then update both the firewall and environment atomically. TCP relay candidates use the allocated relay range as well when negotiated, so permit the configured TCP range if your policy enables that mode. Restrict SSH separately to trusted administration sources.

## Configure secrets and addresses

```bash
cp .env.example .env
chmod 600 .env
```

Replace every `REPLACE_WITH` value with an independent random value. Set:

- `PUBLIC_BASE_URL=https://share.example.com`
- `ALLOWED_ORIGINS=https://share.example.com`
- `APP_DOMAIN=share.example.com`
- `TURN_HOST=turn.example.com`
- `TURN_REALM=turn.example.com`
- `TURN_EXTERNAL_IP` to the public IPv4 address.

If the VPS has the public address directly on an interface, leave `TURN_PRIVATE_IP` empty. If the provider maps a public address onto a private interface, set `TURN_PRIVATE_IP` to that interface address so coturn emits `external-ip=PUBLIC/PRIVATE`. Verify the mapping with a remote client; do not guess it from container-local addresses.

## TLS and TURN transport

Caddy automatically obtains the application certificate for `APP_DOMAIN`. This secures HTTPS and WSS only. TURN UDP/TCP on 3478 uses DTLS-SRTP media encryption negotiated by WebRTC but is not a `turns:` control connection.

TURNS is optional. To enable it, obtain a certificate valid for `TURN_HOST`, mount its certificate and private key read-only into the coturn container, uncomment/update the certificate volume in `deploy/compose.yaml`, and set `TURN_TLS_CERT_PATH` and `TURN_TLS_KEY_PATH` to the in-container paths. The Rust service adds the `turns:` URL only when both paths are nonempty. Ensure the coturn process can read the files and open `5349/tcp`.

## Start and verify

```bash
docker compose --env-file .env -f deploy/compose.yaml pull
docker compose --env-file .env -f deploy/compose.yaml build --pull
docker compose --env-file .env -f deploy/compose.yaml up -d
docker compose --env-file .env -f deploy/compose.yaml ps
docker compose --env-file .env -f deploy/compose.yaml logs --tail=100 app caddy coturn
curl --fail https://share.example.com/healthz
curl --fail https://share.example.com/readyz
```

Create a short-lived room from the UI, join from a different network, let the viewer in, and confirm that the screen appears and that Stats shows a Direct connection or one through the server, which is the TURN relay. Then execute the forced-relay test described in [WebRTC diagnostics](WEBRTC-DIAGNOSTICS.md#forced-relay-acceptance-test).

## Upgrades and rollback

```bash
docker compose --env-file .env -f deploy/compose.yaml pull
docker compose --env-file .env -f deploy/compose.yaml build --pull
docker compose --env-file .env -f deploy/compose.yaml up -d --remove-orphans
```

On SIGTERM the service withdraws readiness and rejects new rooms while keeping existing rooms available for up to DRAIN_SECONDS (default 60). Allow five additional seconds for cleanup. Set COMPOSE_STOP_GRACE above this total (default 75s). A process restart loses remaining rooms. For verified-image deployment, rollback and monitored installations follow [Releasing](RELEASING.md) and [Operations](OPERATIONS.md).

Back up `.env` securely and the Compose/config files. Caddy's `caddy_data` volume contains account and certificate state and should be included in host backups. Rooms and their live media are never stored. The database of private groups has [backups of its own](GROUP-RECOVERY.md). Never copy the TURN shared secret into the frontend or Caddy configuration.

## Operations

Application and proxy logs go to container stdout; production Rust logs are structured JSON. Configure Docker log rotation or a host collector that does not ship sensitive browser payloads. Monitor disk, memory, container restarts, certificate renewal, relay port exhaustion, and aggregate network ingress/egress. `docker stats` and provider bandwidth graphs are useful first checks.

Four independent high-bitrate peers can require roughly four times one stream of presenter upload. If all four relay, the VPS receives the presenter traffic and sends a copy toward each viewer; billing and NIC capacity can become the limiting factors. Coturn adds latency and is not a transcoder.

Symmetric NAT, enterprise firewalls, carrier networks, or UDP blocking often force relay. TURN-over-TCP/TLS improves reachability but can perform poorly under packet loss due to head-of-line blocking. Keep UDP enabled as the preferred relay transport.
