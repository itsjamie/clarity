# Production readiness

**Public release recommendation — NO-GO pending environment validation.**
The implementation retains a single in-memory signaling service, direct
per-viewer WebRTC connections and optional TURN. A restart loses rooms.
Local measurements support staging trials with synthetic content. They
do not establish a public concurrency or bandwidth guarantee.

## Implemented and reviewed

- [x] Enforce server-derived room deadlines and a 60-second recovery budget
  in browser and native clients. Detect silent links and release capture,
  replacement tracks, peers and stored credentials on terminal transitions.
  A suspended process can run local cleanup only when execution resumes.
- [x] Refresh ICE configurations, bound pending candidates and isolate peer
  recovery. Native peers rebuild on an incomplete or exhausted relay update
  budget. See [native media](NATIVE.md) and [state machines](STATE-MACHINES.md).
- [x] Bound rooms, unclaimed reservations, WebSockets, handshake slots,
  pending viewers, presence history, rate-limit keys and signaling queues.
  [Capacity](CAPACITY.md) lists defaults and sizing assumptions.
- [x] Drain with readiness withdrawn, reject new room creation, preserve
  existing rooms during the grace period and await presence shutdown.
- [x] Add private metrics, optional first-party browser playback reports,
  dashboards, alerts and [operating procedures](OPERATIONS.md). Reports are
  disabled by default and exclude native clients.
- [x] Protect desktop identities with current-user DPAPI on Windows and
  optional Secret Service on Linux. Preserve codes on migration, reject
  stale profile writes and bind presence to the saved identity and server.
- [x] Add isolated relay CI, dependency automation, audits, image scanning,
  versioned artifact preparation and trusted signature verification.
  [Release instructions](RELEASING.md) cover rollback with archived images.
- [x] Conduct independent reviews. Fixed shared-NAT authentication limits,
  server clock skew in renewal scheduling, partial relay setup, browser
  playback reporting, source-swap cancellation, stale identity and presence
  state, slow presence consumers, heartbeat races and signature verification.

## Local evidence on Windows x64, 2026-12-20

Work began at 80c7de8. Baseline server tests and 268 frontend tests passed.
Results below are from this implementation branch. Use [Testing](TESTING.md)
to reproduce them.

| Check | Result |
| --- | --- |
| Rust workspace | Format and strict Clippy passed. 410 passed, zero failed and 10 opt-in tests excluded from the default run. |
| Web | Frozen install, protocol regeneration, TypeScript, ESLint, 295 unit tests and production guards passed. Vite warned about a minified chunk over 500 kB. |
| Dependency checks | RustSec went from 18 vulnerabilities to zero. Four unmaintained-package warnings remain for ttf-parser, zbus_names, zvariant and zvariant_derive. pnpm went from 32 high or critical findings to zero known vulnerabilities. |
| Native | Windows capture, source closure with Edge, muted WASAPI process mixing and all five extended synthetic audio tests passed. The 300-second audio run ended with a cumulative difference of −13 ms. |
| Browser | Ten Chromium tests passed, including admission, synthetic source changes, removal, chat and both native interoperability directions. Firefox admission passed. WebKit on this host exercised the unsupported WebRTC path only. |
| Relay | Disposable loopback Pion TURN with REST credentials. Chromium passed UDP, TCP, short-lived renewal, restart, outage expiry and ten-viewer isolation. Chromium to native TCP passed rotation with progressing video and audio. Native TCP passed decoded samples on first negotiation, after renewal and restart, and on a replacement connection. Native UDP gathered no relay candidates on this host. |
| Repeated relay checks | One combined short-TTL mesh run stalled and one TCP run missed renewal. Separate repeats passed three of three for each with 20-second credentials. Cause remains unconfirmed. Run isolated coturn checks on release hardware. |
| Signaling | Three waves of 100 rooms and 1,100 sockets admitted in 889, 896 and 864 ms. Actors and sockets returned to zero. 500 abandoned rooms expired with the test override. |
| Builds | Windows release CLI, GUI, unsigned MSIX with SHA-256 checksum and embedded server passed. The Linux x86-64 server cross-built with a linker flag warning. Local production HTTP smoke passed for the frontend, health, readiness and metrics isolation. |
| Operations | Compose rendering including monitoring, four Prometheus rules, workflow lint and local signed-bundle rejection tests passed. No image was published or deployed. |

## Endurance

- [ ] Complete eight hours of decoded synthetic native media and verify
  natural expiration at both ends. An interrupted first run reached 18
  minutes. A separate run started at 04:30 UTC using the development
  build before the final dependency and presence changes. Record completed
  results independently.

## External release gates

- [ ] Run all hosted workflows on the exact candidate. Build, smoke-test
  and scan the Docker image on Linux. Verify Secret Service migration,
  Linux GUI and CLI packaging and the monitored Compose rollback procedure.
- [ ] Run isolated coturn UDP, TCP and trusted TLS on Linux, then check
  paths across real networks, certificate renewal, port and bandwidth
  headroom and sustained ten-viewer load on the deployment host. Include
  native UDP, mixed-client rotation and repeated network interruption.
- [ ] Complete the interactive [hardware matrix](TESTING.md) on Windows
  and Linux. Include monitor removal, audio-device changes, physical audio
  exclusion, suspend through expiry, Wi-Fi changes, multiple GPU drivers,
  portal and PipeWire behavior, and WebKit media on a supported device.
- [ ] Confirm the measured operating envelope and playback indicators in
  staging. Test public DNS, Caddy, TURN firewall rules and rollback.
  Sign final artifacts with authorized publisher credentials and verify
  installation and upgrade in disposable profiles before distribution.

No live deployment, external infrastructure change, signing with publisher
credentials or publication is part of these local results.
