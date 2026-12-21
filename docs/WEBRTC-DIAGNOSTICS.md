# WebRTC diagnostics

## What the UI reports

Presenter peer cards show connection/ICE state, direct or TURN relay path, measured bitrate, encoded resolution, FPS, RTT, packet loss, codec, requested sender profile, and the latest adaptation reason. The P2P upload panel plots the sum of those measured sender bitrates over a trailing 30-second window and keeps that measured total separate from the estimated upload for the requested profile.

Viewer HUD values come from inbound RTP and the selected ICE candidate pair. `Unavailable` means the browser omitted that statistic; it is not converted into zero. Bitrate is calculated from byte-counter deltas rather than the cumulative counter.

Browser diagnostics retain a bounded timeline, event names and signaling
error codes. They omit free-form browser and server errors, which can echo
signaling input. The collector also filters sensitive fields such as
credentials, SDP, candidates, device labels, display names and room IDs.

Desktop **Export redacted report** saves a new JSON file in Downloads.
The presenter report includes each viewer's transport measurements without
their names or peer IDs. Neither desktop role exports room codes or invite
links. Review reports before sharing them. Media dimensions, codecs,
timing and the number of viewers can still distinguish a session.

## Troubleshooting order

1. Confirm `/readyz`, WSS signaling, exact origin, and the expected public or approval-required admission state.
2. Confirm both peers received a non-expired ICE configuration.
3. Check the candidate path. `Determining` during ICE setup is normal; persistent `Unavailable` suggests no selected pair statistic.
4. For direct failures, verify coturn DNS, `3478/udp`, `3478/tcp`, external-IP mapping, and the entire relay UDP range from a remote network.
5. For video without motion, compare requested profile with measured FPS and inspect browser CPU/hardware encoder pressure.
6. For one poor viewer, restart only that viewer's ICE. Do not lower other viewers unless their independent stats require it.
7. For signaling reconnects with healthy media, allow the resume grace period; media should remain open.

Browser `chrome://webrtc-internals` or equivalent tools contain raw IPs, ICE candidates, and SDP. Treat exports as sensitive and do not attach them to public issues.

## Forced-relay acceptance test

The regular browser run skips forced relay. Follow [relay verification](RELAY.md) to run the isolated UDP, TCP, TLS and ten-viewer tests. Test-only relay policy and synthetic capture are excluded from production builds.

When the test server is not on the TURN host, `TURN_EXTERNAL_IP` still belongs to coturn, while the Rust process needs `TURN_HOST` and the matching `TURN_SHARED_SECRET`. If coturn is behind NAT, set `TURN_PRIVATE_IP` correctly. Run the browsers from a network that can reach the advertised address; loopback-only testing does not validate public relay behavior.

## ICE and media limitations

- Capture constraints are requests. Browsers may reduce resolution or FPS.
- Candidate classification depends on standards-based stats that vary by engine/version.
- A WebSocket reconnect does not repair an already failed ICE path; ICE restart does.
- TURN is relay-only and cannot fix insufficient presenter encoder capacity or insufficient VPS bandwidth.
- TCP/TLS relay can connect through restrictive networks but is usually less resilient than UDP for live media.

## Investigating intermittent audio

Export viewer diagnostics soon after a glitch. The rolling history covers up to the last minute of audio counters and timing measurements. It contains no audio samples. Compare interruptions, jitter and concealment around the incident. Counter resets establish a new baseline. Audible distortion can occur without packet loss, so a clean history alone cannot rule it out.

If a native capture source fails while the Opus track is available, the live presenter retries after ten seconds. Missing encoder components still require a working installation. The Windows nightly job runs synthetic Opus tests and muted Edge interoperability checks. It skips the physical WASAPI test.
