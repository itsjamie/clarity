# Ten-person voice experiment

This is an isolated browser benchmark. It does not enable microphone access
in Clarity or configure a public voice service.

## Reproduce on Windows

Install the web dependencies and Playwright Chromium. Use a disposable
checkout with local ports 17880 and 17882 free. The script expects the
following downloads under the ignored `target/voice-lab` directory.

- Extract `livekit-server.exe` from the
  [LiveKit 1.14.1 Windows amd64 archive](https://github.com/livekit/livekit/releases/tag/v1.14.1).
  The ZIP SHA-256 used here is
  `e97e314cde8907ed0a99aebca43f569f9e1ddb0a04e995c37bd04c4acf202734`.
- Extract `package/dist/livekit-client.umd.js` from
  [livekit-client 2.26.3](https://www.npmjs.com/package/livekit-client/v/2.26.3).
  The npm tarball integrity value is
  `sha512-KCSbg8+TLPjTMmGRs2orkpnqigpRheJO6l/gBmhjYDfUj6owe2uRi8T9eRUdKpen4uQ5u/Qb+9sZ8ckEvtJ39g==`.

From `web/`, run `node scripts/voice-benchmark.mjs`. Use `--mesh-only` to
run without LiveKit or `--sfu-only` to run only the forwarding case. The
script launches headless Chromium with muted output and a throwaway
loopback server with random credentials for the forwarded run. It closes
both after measurement. No microphone, real invitations or user data are
needed. Do not expose the laboratory endpoint.

## Method

Ten peers in one Chromium instance publish synthetic continuous tones.
The mesh creates 45 bidirectional connections. LiveKit forwards ten
publishers to nine subscribers each. Both paths require audible energy
on all 90 decoded tracks. After a warm-up the harness samples RTP and ICE
counters over ten seconds, times five rising edges from Web Audio source
to analyser, then disconnects participant zero. It requires all 72
remaining streams to be audible after departure and all 90 to return on
rejoin. This checks eventual delivery. It cannot rule out brief gaps.
The pulse samples cover one sender and receiver. Rejoin times include
connection setup and time until decoded energy is detected again.

CPU is process CPU seconds per elapsed second, summed across the browser
process tree via DevTools. SFU CPU uses the Windows process counter because
the bundled server reports that its internal capacity monitoring is
unavailable on Windows. The result combines ten peers in one browser and
does not predict an individual gaming PC's cost. ICE candidate-pair bytes
exclude some network overhead. Pulse latency excludes hardware devices.
Rejoin measures an orderly departure and return, not a network outage.

## Local results, 2026-12-20

Chromium 161.0.8219.4 on Windows, mono Opus with a 32 kbps target.
The benchmark disabled redundant audio on the forwarded path for parity.
An exploratory run with redundancy produced about 67 kbps per publisher.
Do not extrapolate the figures below to packet-loss protection settings.

| Measurement | Direct mesh | LiveKit SFU |
| --- | ---: | ---: |
| Outgoing tracks across ten peers | 90 | 10 |
| Incoming tracks across ten peers | 90 | 90 |
| Measured RTP per sender, kbps | 32.40 | 32.39 |
| ICE upload per person, kbps | 469.9 | 48.3 |
| ICE download per person, kbps | 469.9 | 395.2 |
| Chromium CPU, equivalent cores | 0.79 | 0.45 |
| SFU CPU, equivalent cores | 0 | 0.13 |
| Median pulse delay, ms | 64 | 67 |
| Initial setup, ms | 361 | 968 |
| Rejoin, ms | 138 | 325 |
| Received packets | 45,626 | 45,008 |
| Reported lost packets | 0 | 0 |
| TURN candidate pairs | 0 | 0 |

The SFU delivered one upstream per speaker and independent downstream
tracks. Its aggregate client receive rate implies about 3.95 Mbps of SFU
media egress, roughly 1.78 decimal GB per hour at this continuous load
before additional overhead. Direct connections needed no media server
egress here. Forced TURN could change that substantially. No provider bill,
WAN loss, relay traffic, hardware microphone latency or gaming load was
measured. These are single-run observations.

## Integration decision

Prefer LiveKit for the next private voice prototype. Keep guest screen
sharing on its existing WebRTC path. The SFU operator has access to
unencrypted audio inside the service and sees connection and track
metadata. The experiment does not provide end-to-end encryption.
Evaluate a separate native voice client alongside GStreamer capture and
playback. Verify actual native-to-browser audio and call exclusion before
enabling any shared-audio source. Browser results cannot establish native
interoperability.

Clarity must authorize each join and reconnect for a specific voice
channel, account, signing key and current membership. Keep SFU credentials
server-side. Restrict publication to microphone audio. A ban, removal or
revocation must end affected live sessions and prevent stale rejoin.
[LiveKit's self-hosted token rules](https://docs.livekit.io/frontends/reference/tokens-grants/)
allow issued tokens to outlive participant removal. Short expiry alone
cannot enforce immediate revocation. Keep the signaling endpoint private
and gate reconnects through Clarity. Verify stale token rejection, including
refreshed tokens, before exposing voice. Test the
[deployment ports](https://docs.livekit.io/transport/self-hosting/ports-firewall/)
and measure the real staging host before fixing the operating envelope.

## Opt-in Clarity integration

Run `node scripts/test-voice.mjs` from `web/` with the verified server
binary above. Leave ports 3187 and 5317 free too. The harness generates
disposable keys and a separate SQLite database, launches a loopback SFU
and uses Chromium fake devices. It disables traces and video recordings.
The benchmark's standalone SDK download is unnecessary for this test.

For a local manual test, enable [groups](GROUPS.md) and set
`VOICE_ADDRESS` to the private SFU signaling socket (for example
`127.0.0.1:17880`), `VOICE_API_KEY` to the issuer and
`VOICE_API_SECRET` to its matching random secret of at least 32 bytes.
Keep these out of frontend builds. Leave the address unset to disable
voice and deny microphone use through Permissions-Policy. Use localhost
or HTTPS. The browser requires explicit microphone permission to speak.

Keep the LiveKit HTTP, WebSocket and admin API listener on loopback
with no public proxy or port mapping. Never record query strings, headers,
frames or credentials in proxy or SFU logs. Only Clarity's two signaling
upgrade routes are exposed. Clarity checks the group socket's signing key,
device grant, channel, blocks and membership before issuing a 30-second
single-use ticket. The SFU sees the account code, transport addresses,
a random room and participant ID, track activity and decrypted audio.
A microphone source restriction cannot establish what a modified client
actually captures. There is no end-to-end encryption.

One account can occupy one active seat. Limits are ten per channel and
64 across the process. Leaving Groups or losing either socket ends the
call. Join again explicitly after network loss. A block prevents sharing
a channel and ends both affected sessions if already together. Removal
from a group or loss of device authority closes affected group sockets.
Clarity requests participant removal and isolates future joins if it
cannot confirm cleanup. Loss of the SFU control plane can delay removal
of existing media transports. Keep voice experimental until failure and
recovery tests establish the cutoff on the intended host.

The default Compose deployment has no SFU. A separate container's
loopback interface is unreachable from the app without a shared network
namespace. Public media ports, TURN, host firewall policy, monitoring,
native clients and Internet reliability remain unverified.
