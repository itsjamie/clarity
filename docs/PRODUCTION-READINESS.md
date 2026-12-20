# Production readiness

Work started from `80c7de8`. The baseline server tests and 268 web tests passed
on Windows. This revision already preserves outstanding heartbeat deadlines,
shards rate limits, and includes a Windows workflow.

## Implemented and locally tested

- [x] Cap room admission atomically and release capacity on expiry. Verify
  concurrent creation, unclaimed expiry and HTTP 503 at capacity.
- [x] Bound initial authentication and detected signaling loss to 60 seconds
  in both clients. Use the shorter of remaining room life and recovery time.
  Client limits are independent of configurable server resume windows.
- [x] Test browser terminal authentication cleanup, wake and expiry transitions.
  Suspended browser pages can run cleanup only when JavaScript resumes.
- [x] Bring native GStreamer peers live, sever both signaling sockets and
  verify both sessions independently report room expiry.
- [x] Apply refreshed ICE servers to existing browser peers, retry on restart,
  and cap pre-SDP candidate queues at 128 per peer. Tests use simulated peers.

## Open release checks

- [ ] Verify outages, device sleep and recovery with real browsers and native
  clients, including connections where the socket has not yet reported loss.
- [ ] Verify native TURN rotation and run forced relay CI with short-lived
  credentials. Measure ten-viewer relay capacity and allocation limits.
- [ ] Bound concurrent sockets, unauthenticated sessions, rate-limit keys
  and presence storage. Load-test the defaults and run an eight-hour soak.
- [ ] Implement draining, readiness transitions, bounded shutdown and rollback.
- [ ] Add private metrics, dashboards, alerts and operational guidance.
- [ ] Review identity storage, container secrets and production configuration.
- [ ] Verify desktop capture, audio exclusion, hardware fallback and teardown.
- [ ] Verify cross-browser, Linux, Windows and container release builds.
- [ ] Complete release automation, documentation and independent review.

## Verification

On Windows, run the checks in [AGENTS.md](../AGENTS.md) with the GStreamer
MSVC tools on PATH. The first milestone passed TypeScript checks for both
projects, ESLint, 280 Vitest cases and the Vite production build including
synthetic capture guards. Vite warned about the main chunk exceeding 500 kB.

Rust formatting and strict workspace Clippy passed. The Windows workspace run
passed 365 tests, ignored seven and failed two interactive capture tests in
the sandbox. Both passed outside the sandbox, first serially and then with
the original workspace test binary at default parallelism. Real relay traffic
and production capacity remain unverified.
