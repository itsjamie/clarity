# WebRTC diagnostics

## What the UI reports

In the browser everything technical is in the **Stats** tab of a room. **People** only says in words how well each viewer is reached.

The presenter's Stats begin with your own capture, also before anybody watches: the size and the pictures a second that the browser captures now, and the most that one viewer is sent. They list each viewer with the connection (Direct or Through the server, which is the TURN relay), measured bitrate, encoded picture size, frame rate, round trip, packet loss, codec, requested quality level and number of restarts. A line below says why the quality is lower, for as long as it is. The Upload graph plots the sum of the measured sender bitrates over a trailing 30-second window.

The viewer's values come from inbound RTP and the selected ICE candidate pair. A dash means the browser omitted that statistic; it is not converted into zero. Bitrate is calculated from byte-counter deltas rather than the cumulative counter.

Packet loss in the desktop app is what nobody could repair. For a viewer these are the packets that didn't come in time, and for the presenter the ones that got lost and weren't sent again. A browser also counts the packets that were sent again and came in time.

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
3. Check the candidate path under Connection. `Finding a way…` during ICE setup is normal; a persistent dash suggests no selected pair statistic.
4. For direct failures, verify coturn DNS, `3478/udp`, `3478/tcp`, external-IP mapping, and the entire relay UDP range from a remote network.
5. For video without motion, compare requested profile with measured FPS and inspect browser CPU/hardware encoder pressure.
6. For one poor viewer, use **Restart connection** in Stats, which restarts only that viewer's ICE. Do not lower other viewers unless their independent stats require it.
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
