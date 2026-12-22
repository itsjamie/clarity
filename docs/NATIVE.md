# Native media reliability

## Offline voice diagnostic

Run `clarity check-voice` to check the local GStreamer installation before
joining a group call. It loads the platform audio, WebRTC, ICE and secure
RTP element factories without opening audio devices or a network connection.
It then encodes one second of 440 Hz synthetic audio with the voice Opus
settings, packetizes and depacketizes it locally, and checks the decoded
tone. It exits nonzero for missing elements, pipeline failure, timeout or
an unexpected signal. A pass leaves real audio routing, optional speech
processing, relay connectivity and microphone permissions untested.

## Process shutdown

The CLI and desktop app drop their session runtime before waiting up to
ten seconds for background media cleanup. The wait includes decoder
cleanup started by a retiring receiver. A timeout writes a warning to
standard error. During normal calls, channel changes and window closures
do not wait for this process-wide drain.

## Expiry and recovery

The presenter and viewer use the room's remaining lifetime from the server.
Joining and each detected signaling outage have a 60-second budget. A
successful handshake clears the outage deadline. Later snapshots can
shorten the room deadline. Elapsed wall and monotonic time cover suspend
and clock rollback. A forward wall-clock correction can cause early
expiry. This favors stopping capture over extending the room after suspend.
A throttled browser tab can also exhaust its recovery budget before a
retry runs. Rejoin manually if the room remains open. Local room expiry applies independently of socket state.

Both native and web clients check authenticated room signaling for silence.
After 30 seconds without server traffic, they request a new ICE configuration
and allow ten seconds for a correlated response. Failure starts normal
reconnect recovery. This allows longer server heartbeat intervals without
assuming a fixed ping schedule. Native connection attempts have a 15-second
limit and individual writes have a ten-second timeout.

Allow up to two extra signaling messages per minute per quiet client when
setting rate limits. A server or proxy that suppresses ICE refresh replies,
strips request IDs or regularly delays responses more than ten seconds can
trigger repeated reconnects. A suspended process checks deadlines when
execution resumes. These probes cover room signaling, not friend presence.

Each side queues at most 64 remote ICE candidates before applying the first
remote description. The presenter retries a failed transport once and
rebuilds it if recovery fails. The viewer pauses automatic requests after
three attempts without a successful connection. A user can still retry.

Refresh scheduling uses the difference between server time and credential
expiry. It requests renewal a minute before expiry or halfway through a
shorter lease, with a minimum delay of one second.
Credential refreshes update the configuration for the next ICE restart or
new peer. Healthy connections keep streaming. Before an in-place restart,
both ends install changed relay URLs with GStreamer's
[add-turn-server](https://gstreamer.freedesktop.org/documentation/webrtc/index.html)
on the affected peer. The [GStreamer Nice implementation](https://raw.githubusercontent.com/GStreamer/gstreamer/main/subprojects/gst-plugins-bad/gst-libs/gst/webrtc/nice/nice.c)
keeps added URLs and adds them to existing streams. Initial setup tries
each relay even if another one fails. A partial setup can carry direct
video or use a working relay until the next ICE restart, when that peer
requires a fresh transport. Each peer accepts four
changed sets before requiring a clean transport. If installation fails or
the budget runs out, the presenter rebuilds that viewer's connection. A
viewer in the same situation drops playback and resumes its existing
admission with a fresh offer request. A rejected resume follows the usual
fresh authentication path and may require presenter approval.

## Synthetic endurance check

Install the GStreamer dependencies in the [README](../README.md). Run the
following command from the repository root. Set `CLARITY_MEDIA_HEADLESS=1`
in the test process. Set `CLARITY_SOAK_SECONDS=60` for a short check or
leave it unset for an eight-hour room.

```sh
cargo test --locked -p clarity-client --test presenter synthetic_media_endurance -- --exact --ignored --nocapture
```

The test runs an in-process signaling server and a direct synthetic VP8
stream at 640 × 360 and 15 fps. It checks once per second for a newly
decoded frame, allows 40 seconds for startup and fails after ten seconds
without another frame. Each sample means at least one decoded frame in
that interval. The sample count does not measure frame rate. The full run
requires both clients to report room expiry. Use the logged process ID
to track memory and CPU with an external collector.

## Native TURN rotation

Use an isolated loopback TCP relay supporting TURN REST authentication,
credential expiry and relay-to-relay traffic. Allow only the test's local
relay addresses as peers. Set `TURN_SHARED_SECRET` in the test environment
to the same disposable value as the fixture. Do not use production keys.
Set `TURN_HOST=127.0.0.1`, `TURN_PORT=13479` (or the fixture port) and
`CLARITY_MEDIA_HEADLESS=1`. With GStreamer available, run from the root

```sh
cargo test --locked -p clarity-media --test native_turn -- --ignored --exact relay_rotation --nocapture
```

This opt-in test forces both native peers through TURN and exchanges
only relay trickle candidates. It requires five decoded video samples
after each answer. It starts with 20-second REST credentials, installs
renewed 120-second credentials, waits for the initial credentials to
expire and restarts ICE in place. A restart can reuse an existing
allocation. A final replacement connection requires new relay candidates
on both sides to prove that fresh allocations also work. This exercises
the media API directly. The test does not start a signaling server.

## Release checks

- Run `cargo test --locked -p clarity-client --test presenter` for live media,
  admission, reconnect and expiry under a forced signaling outage.
- Run `cargo test --locked -p clarity-media --test loopback ice_restart_keeps_media_flowing`
  for a GStreamer update on an established direct connection.
- Separately force relay with a real coturn deployment. Rotate short-lived
  credentials, wait for the previous credentials to expire, restart ICE
  and verify continued decoded video and a new relay allocation. Repeat
  for a native viewer and a native presenter paired with browser peers.
- On Windows and Linux, change capture sources, unplug a display, suspend
  and resume, disconnect audio devices, and confirm the selected source
  and audio exclusions after each change. Confirm session teardown releases
  capture, audio and playback. Use synthetic content and test audio.

The default synthetic suite does not establish forced relay, hardware
capture, audio isolation, or performance at production resolutions.
