# Browser and TURN verification

Use an isolated Linux development machine with Rust 1.96+, Node 24, pnpm
11.9.0, OpenSSL, coturn and certutil (Ubuntu package `libnss3-tools`). The test starts its own coturn process. No
system service or production secrets are needed. From the repository root run

```sh
pnpm --dir web install --frozen-lockfile
pnpm --dir web build
cargo build --locked -p clarity-server
pnpm --dir web exec playwright install --with-deps chromium firefox webkit
bash deploy/coturn/test-relay.sh udp
bash deploy/coturn/test-relay.sh tcp
bash deploy/coturn/test-relay.sh tls
bash deploy/coturn/test-relay.sh mesh
# With the native GStreamer dependencies installed
bash deploy/coturn/test-relay.sh native
cargo build --locked -p clarity-client --example browser_viewer
bash deploy/coturn/test-relay.sh mixed
pnpm --dir web playwright:admission
```

The relay script binds to 127.0.0.1 on port 13478, uses relay ports
55000–55063 and writes a fresh shared secret into a temporary private
configuration. The local test allows only loopback peers. Never deploy this
configuration. The TCP test uses TCP from browsers to coturn. The relay
allocations themselves carry UDP. Playwright starts a fresh app and Vite
on 3000 and 5173. Override these with CLARITY_TEST_SERVER_PORT and
CLARITY_TEST_WEB_PORT if needed.

The TLS run creates a disposable local CA and a one-day certificate for
127.0.0.1, imports the CA into a temporary Chromium home and verifies the
TLS handshake with OpenSSL. Only the TURNS URL points to a running listener
on 13549. Leave 13479 unused. The test does not change system trust.

The Chromium presenter sends synthetic video to an independent viewer.
Both must report a relay path. The test waits until both initial 20-second
credentials expire, checks for newer credentials on the live peer
connections, triggers Restart ICE and verifies a new negotiated ICE
generation, continued video frames and relay selection on both ends.
Playwright traces are disabled for these tests. No credential values or
SDP leave the probe.

For a local direct-path check without coturn, run
`pnpm --dir web playwright:rotation` with the default development settings.
This exercises the same refresh, restart and media assertions but cannot
establish whether coturn accepts the refreshed credentials.

## Browser presenter and native viewer

The mixed check forces TCP TURN on both ends. Chromium shares a synthetic
VP8 source and test tone. After the initial 20-second credential expires,
the test requires fresh presenter credentials and a changed ICE generation
on restart. It checks the presenter relay badge and at least three more
reports from the native viewer. Each report requires changing video and
at least ten additional decoded audio buffers. This validates delivery and
does not measure latency or establish that a new allocation was needed.

## Release CLI over UDP-only TURN

Use an isolated coturn fixture on another machine with a fresh REST
secret. Configure one IPv4 listener with `no-tcp`, `no-tls`, `no-dtls`,
`use-auth-secret` and `fingerprint`. Allow only the relay's own IP as a
peer. Both allocations are on that relay. Publish only the UDP listener
to the test machine. Confirm there is no TCP listener or forwarding rule
on either advertised port. Windows GStreamer can fail to gather UDP
relay candidates against a loopback listener.

Build the web assets, then run from the repository root with Node 24
and the native GStreamer runtime. Set `TURN_SHARED_SECRET` through the
test environment. Use the fixture's reachable IPv4 address for
`TURN_HOST`, its UDP port for `TURN_PORT` and an unused TCP port for
`TURNS_PORT`. Never use a production secret.

```sh
cargo build --locked --release -p clarity-client --bin clarity -p clarity-server --bin clarity-server
CLARITY_UDP_LAB=1 node scripts/test-native-udp.mjs
```

The [test](../scripts/test-native-udp.mjs) starts local signaling and
two release CLI processes with `--force-relay`. Signaling advertises
STUN, TURN over UDP and TCP, and TURNS over TCP. The clients receive
the complete list. With both TCP paths unavailable, video delivery
requires UDP TURN. The script relies on the operator to enforce that
network condition. It checks positive VP8 bitrate reports and counts
GStreamer video decoder completions in five consecutive three-second
windows. GStreamer must support the `videodecoder` debug category.
Child logs stay in memory. The synthetic invitation is briefly visible
in the viewer command line, so use a private test machine. Discard the
relay and secret after testing. This check covers video delivery only.

## Ten-viewer and outage checks

The mesh run forces UDP relay. First it closes both signaling sockets while
media is flowing and blocks reconnection. Video must continue briefly, then
capture and playback must stop at the 18-second room deadline. The second
test fills a ten-viewer room, checks all ten paths, and samples video frame
progress on every viewer for 20 seconds. It requests simulated loss and delay
on one Chromium target, closes that viewer, and checks the remaining nine
before and after departure. The impairment request is a browser simulation.
It does not establish a measured packet-loss rate at the network interface.

Use `CLARITY_MESH_SECONDS=600 bash deploy/coturn/test-relay.sh mesh` for a
longer run. Valid durations are 1–28500 seconds, allowing five minutes for
setup and teardown inside the maximum room duration. With no coturn installed,
use `CLARITY_TEST_MESH=1 pnpm --dir web exec playwright test tests/resilience.spec.ts`
for the direct equivalent. The single-host test exercises session isolation
and frame delivery. Measure bitrate and sustainable quality separately with
clients on independent machines.

The admission suite checks Firefox and WebKit invitation cleanup and denied
entry. WebKit uses a Chromium presenter. WebKit builds without WebRTC must
show an actionable error and the test annotates that narrower coverage.
The default Chromium suite also runs admission.

## Capacity and deployment checks

The production user quota of 64 allows for ten presenter peers, up to three
transports and two overlapping ICE generations per peer on a single interface.
Several interfaces or additional retries may use more allocations. The default
relay range has 101 ports per address, shared by all sessions. It can fill
before the global 200 allocation limit. Measure concurrent allocations and
allocation failures on the target host during a ten-viewer relayed share,
including restarts. Increase ports and firewall rules together if necessary.

At 5 Mbps per stream and ten relayed viewers, plan for about 50 Mbps inbound
and 50 Mbps outbound plus overhead, or roughly 22.5 GB outbound per hour.
Multiply measured outbound GB by the provider's billed rate. Monitor NIC
utilization, remaining monthly quota and relay allocation failures.

The local tests do not validate public DNS, NAT forwarding, production TURNS
certificates or production load. Follow [deployment](DEPLOYMENT.md) and
[diagnostics](WEBRTC-DIAGNOSTICS.md) from separate networks. Verify TURNS
with a trusted hostname and a test network that permits only TCP 5349 to the
relay server. Confirm the browser selects the TLS relay and video resumes
after a restart. Record browser versions, target host, path and results.
