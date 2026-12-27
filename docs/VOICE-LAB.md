# Ten-person voice experiment

For deployment see [optional group voice](DEPLOYMENT.md#optional-group-voice).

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

The experiment above compared two fixed topologies. Current group calls
keep a LiveKit presence connection and route microphones and watched
screens peer to peer first. A server preference or sustained upload
pressure can select one SFU upload for multiple receivers. The operator
sees signaling metadata and has access to forwarded media. Guest rooms
have their own signaling and media lifecycle.
The native client uses LiveKit protocol bindings with GStreamer
webrtcbin, separate Opus publisher and subscriber transports and the
same Clarity proxy as the browser. This avoids an additional native
WebRTC runtime. Native calls require a subscriber-primary SFU.
If the SFU mandates relay-only transport, both GStreamer peers use TURN.
Joining a desktop room and joining voice are mutually exclusive. The desktop
asks before one ends the other.

Clarity must authorize each join and reconnect for a specific voice
channel, account, signing key and current membership. Keep SFU credentials
server-side. Restrict publication to microphone, screen video and screen
audio sources. A ban, removal or
revocation must end affected live sessions and prevent stale rejoin.
[LiveKit's self-hosted token rules](https://docs.livekit.io/frontends/reference/tokens-grants/)
allow issued tokens to outlive participant removal. Short expiry alone
cannot enforce immediate revocation. Keep the signaling endpoint private
and gate reconnects through Clarity. Verify stale token rejection, including
refreshed tokens, before exposing voice. Test the
[deployment ports](https://docs.livekit.io/transport/self-hosting/ports-firewall/)
and measure the real staging host before fixing the operating envelope.

## Verifying the media path

From `web/`, run `node scripts/test-voice.mjs --routing` for browser calls.
Build `cargo build -p clarity-server --bin clarity-server -p clarity-client --example voice_peer`
and set `CLARITY_VOICE_NATIVE=1` for the browser and GStreamer version.
The test uses the selected peer address's port and increasing RTP byte
counters inside the test browser. The lab SFU listens on UDP 17882.
Its connection can remain open the whole time. No addresses, SDP or
credentials are included in the results.

The local `--routing` run also reserves loopback port 3189 for the
[monitoring listener](MONITORING.md). It compares the planned delivery
counts with actual browser RTP on the selected paths. The browser tests
check two direct microphones, an unwatched screen, voluntary forwarding
and one shared upload for two constrained viewers. A viewer watching four
presenters keeps four peer connections while moving the screens into
separate windows. Stopping two shares leaves two direct videos.

The unwatched-screen cases mute the call microphone, keep a moving
screen and display audio open locally, and count outbound RTP payload
bytes. Starting, joining the call and changing the source must all
leave both counts at zero. Watch must decode the selected picture and
send sound. Stop and the last viewer leaving must return to idle, with
the local preview still available. The lab withholds the peer ticket, or both control tickets, to
exercise previous clients and servers. It checks both directions between
a peer client and a screen-only client. The native media tests
`peer_routing_withholds_screen_and_sound_from_livekit_until_forwarded` and
`unwatched_screen_and_its_sound_send_no_rtp_to_the_server` count buffers at
the server transport for both routing modes.

Check audio, then a screen before and after Watch, a server choice and
a return to direct. The native cases check decoded frames and screen
audio in both directions, first between two desktop processes and then
between desktop and browser. The two-desktop case prints each screen's
negotiated codec and exercises both screens simultaneously. The
three-browser case injects sustained
bandwidth pressure into two direct screen connections. The four-browser
case injects packet loss into two microphone reports, checks that both
listeners receive audio through LiveKit and the third stays direct, then
mutes and reopens the microphone. All three listeners start direct again.
The congestion inputs are synthetic. Capture, ICE, RTP, playback and
the handoffs use real WebRTC and LiveKit connections.

Run `node scripts/test-voice.mjs --packet-loss` with the local Chromium
lab to exercise unmodified RTCP reports. The test enables 12% packet
loss and 5 ms latency at the publisher before it opens the call. It
requires increasing loss counters at both listeners, confirms one
microphone upload through LiveKit, clears the impairment and checks that
the last listener returns to a peer connection after the other leaves.
With `CLARITY_VOICE_NATIVE=1`, the same command applies loss to both
viewers of a desktop screen. The GStreamer sender has to detect sustained
loss from the receivers' reports. Both viewers must receive the screen
and its sound via LiveKit, then the last viewer must return to the peer
connection when the other stops watching.

## Opt-in Clarity integration

Run `node scripts/test-voice.mjs` from `web/` with the verified server
binary above. Leave ports 3187 and 5317 free too. The harness generates
disposable keys and a separate SQLite database, launches a loopback SFU
and uses Chromium fake devices. The microphone loops a temporary 48 kHz
mono WAV with an 850 ms harmonic sweep and a short quiet interval. This
gives the SFU multiple opportunities to sample activity. The test checks
the listener's speaking and muted labels as well as incoming audio energy.
The roster-loss scenario stalls a Groups refresh and injects an empty
roster while the real relay still admits the caller. It requires capture
to stop within five seconds, before releasing the delayed request.
Restoring the actual roster must send exactly one leave and keep the
microphone closed. A separate ban test exercises real server eviction.
It disables traces and video recordings. The default lab splits group
management and chat across eight sequential Playwright runs. Each gets
a fresh database so the shared creator stays within the 16-group limit
even when tests retry. Direct messages, voice calls, screen compatibility tests and the
ten-profile scenario get fresh servers so earlier loopback connections
cannot exhaust their connection allowance.
The benchmark's standalone SDK download is unnecessary for this test.

### Screen uploads

Current clients choose a screen on the authenticated
`/api/v1/voice/peers` socket before the first video publication. The
previous protocol uses `/api/v1/voice/screens` for discovery and LiveKit
for media. Both ticket fields redeem the same single-use grant. When
clients use different protocols, the current client must opt into
forwarding before they can exchange media. The lab checks that two
viewers can share one upload until the last viewer stops watching.
An older viewer needs a single video encoding to discover the screen
through SDP without a first frame. Multiple quality layers are available
when the share starts with current clients. The voice overlay and the lab
set `video.dynacast_pause_delay` to 100 ms so native publishers receive
the final unsubscribe promptly.

### Relay process restart

From `web/`, run `node scripts/test-voice.mjs --restart` without other
lab switches. Two Chromium profiles join the same channel and unmute.
Once both report increasing received audio energy, the test kills its
own loopback LiveKit child. It waits for both microphones to stop and
both connected indicators to clear, then leaves the relay down for
another three seconds. It launches a new process with the same settings.
Both profiles must replace their media connections within one minute,
keep the original group sockets and remain muted without acquiring any
new microphone tracks. The final check unmutes both profiles and requires
increasing audio energy in both directions.

For the mixed case, build the [native peer](#native-interoperability),
set `CLARITY_VOICE_NATIVE=1` and repeat the restart command. Leave port
3188 free for the native loopback forwarder. One browser and the native
peer start with two-way audio. After relay loss the browser must release
capture and the peer must report recovery. After both rejoin, the browser
unmutes first. The peer must receive fresh decoded audio while it remains
muted. The test checks for no native publication and zero incoming browser
audio energy before explicitly unmuting the peer and checking for energy.

The first two times start at the request to kill the relay. The last
interval starts when both participants have rejoined and includes both
unmute actions and polling for audio. These measurements on one host
exclude physical microphone, output and WAN behavior.

### Failed participant removal

Run `node scripts/test-voice.mjs --eviction-outage` from `web/` without
other lab switches. Leave TCP ports 17881 and 3189 free for the loopback
proxy and private metrics listener. The proxy passes voice signaling and
room listing to the real relay and returns HTTP 503 for participant
removal. Media continues over UDP. The owner bans a member
while both are sending and receiving synthetic audio. The test checks
that the member loses access and the owner stops capture after failed
eviction attempts. The owner must recover muted with the original Groups
socket. After explicit unmute a newly invited listener must receive audio
while the banned browser stays disconnected.

The authenticated control gauge must stay healthy while six failed
requests produce two unconfirmed removals. The proxy then resumes
forwarding removal requests. Both remaining callers leave and the drill
checks that all voice tasks finish without another counter increase.

The timings start just before clicking Ban and include UI and polling
delays. They measure the behavior of standard Clarity clients. The
server-side stalled RPC test separately checks that no new ticket can
reuse the retired room after cleanup. Neither test bounds how long two
modified clients could continue exchanging media in the abandoned room.

### Touch viewer

Set `CLARITY_VOICE_MOBILE=1` to isolate the Chromium touch check.
Run `node scripts/test-voice.mjs` without other lab switches. The viewer starts at
360 by 800 and rotates to 800 by 360. A separate desktop profile sends
chat, audio and moving video. The test pauses the viewer's JavaScript
during a post. After resuming it zooms to 160% and checks that a message
below the visible screen stays unread until zooming out reveals it.
It then searches, checks screen pixels and frame
progress, and verifies full screen and return to the call.

Install full Chromium with `pnpm exec playwright install chromium` in
`web/`. The viewer uses a synthetic microphone without the fake permission
dialog, which can allow capture even when the browser reports denial.
The test permits loopback ICE candidates for the local relay. Joining with
site permission denied must make zero capture requests. The first unmute
must return `NotAllowedError` while incoming audio energy keeps increasing.
Revoking permission during capture must stop the track. Restoring
permission must leave capture off until another tap, after which the
other peer must receive audio again.

The lab also simulates missing capture and output selection APIs,
a late grant while hidden and a blocked audio restart. With both voice
and screen audio playing, the test pauses one element and rejects its
first restart. A tap must restore both streams without calling play on
the healthy element. The test also removes the selected microphone from
the device list and checks that choosing the system default stays muted
until explicit unmute. It disconnects media in full screen and checks
muted recovery and touch cancellation. The viewer checks for live
microphone tracks when focus moves to a text field, a control consumes
key-up, Space drives the talk button, and touch is cancelled with V held.

This lab cannot establish phone behavior during actual OS suspension.
A Chromium lifecycle freeze command did not produce a freeze event in
the local headless browser. For a physical trial use a private HTTPS
origin with a voice server. Repeat on iOS Safari and Android Chrome.
Record device, OS, browser, network, permissions and audio route without
recording friend codes, URLs, screenshots of private chat or raw audio.

1. Join muted, deny the mic, verify listening and retry with permission.
   Switch between speaker and headphones. Check that mute and deafen
   remain effective across the switch.
2. Search chat and preview an image. Watch a desktop share in both
   orientations, open it in full screen and return. Check on-screen keyboard overlap
   and that the leave button remains reachable.
3. Hold to talk and switch apps. Confirm the other participant hears no
   further speech. Return, lock the device briefly and reopen. Repeat
   with a lock longer than a minute. Record interruption, playback and
   recovery behavior. Verify no automatic unmute after reconnection.
4. Repeat while changing from Wi-Fi to cellular. Check the selected
   route, resume playback and leave. Verify microphone release.

Set `CLARITY_VOICE_TEN=1` to isolate the ten-profile test. The ten profiles
can open 90 microphone links on one machine. For this scenario Vite uses
the production React runtime to reduce CPU load and keeps `--mode test`
for the lab controls.

Two synthetic 640 × 360 canvas sources send changing frames directly to the viewer.
The test checks decoded colors and advancing frames, independent volume controls,
zero inbound video bytes for an unselected listener, source replacement,
presenter departure and voice continuity. Picture-in-picture runs where
Chromium exposes it. Set `CLARITY_REQUIRE_PIP=1` to fail if unavailable.
The viewer opens the first screen in picture-in-picture, checks that the
second keeps playing, exits and checks both videos and voice. It opens
the replacement again and verifies automatic closure when the presenter
leaves. At 640 by 360 one viewer requests the lower layer on the first
screen, checks decoded dimensions and statistics, checks full size on the
second screen, then turns **Save bandwidth** off again.

The ordinary local run also selects a Chromium audio output and checks
nine voices and one screen audio track on that device. It hides outputs
from device enumeration and dispatches a device change. All observed
elements must release their streams and the UI must warn that the mic
is still live. Restoring the list must route all ten tracks to the same
output and restore the decoded 440 Hz screen tone. This simulates the
browser event, not OS routing during a physical unplug.

For a more demanding local check, set both `CLARITY_VOICE_TEN=1` and
`CLARITY_VOICE_QUALITY=1`. The ten profiles share two 1920 × 1080 sources.
The Text source includes 14 px monospace text. The test compares a decoded
crop with the original rendering, subtracting the absolute red-channel
pixel error divided by the reference ink intensity from one. It requires
a score above 0.80. The Motion source moves a rectangle at a requested
30 fps. The foreground viewer must present over 20 frames per second
over three seconds, with full resolution checked at both ends. The lab
uses browser frame callbacks and scrolls the video into view to avoid
background rendering suppression. These thresholds describe this synthetic
check only. Manual saving on HD Text requests a 225 kbps, 5 fps layer
at up to 1080p. The test checks the readout, repeats the glyph comparison
and turns **Save bandwidth** off. It then requests 540p on Motion and verifies that
Text stays at 1080p. HD Motion budgets 200 kbps and up to 24 fps at
half width and height. These encoder limits exclude audio, retransmits
and transport overhead. Real desktop legibility, sustained gaming load and
WAN loss still need separate measurements.

The standalone quality run also turns **Save bandwidth** on and off
four times on the original connection. Each switch has 15 seconds to
reach 1–6 fps or 8–12 fps respectively at 1080p with glyph fidelity
above 0.80. These ranges apply to the moving 10 fps Text fixture.
Each switch requires a new played frame. After each pair of switches,
another listener must receive fresh energy from all nine microphones.
The log includes time since the first sample, played frame count, viewer
readout, estimated outgoing capacity when available and encoder limits
and frame counts per layer. Compare successive samples. An enabled layer
can stop producing frames even when the viewer reports zero packet loss.

In a Windows loopback failure, the high layer stopped at 21 frames
before the first quality change. Chromium reported a bandwidth limit
while the low layer kept encoding. Enabling Dynacast and separately
reducing the fallback bitrate both reproduced the stall. Matching the
encoder ceiling to the capture rate passed three runs but missed the
15-second deadline on the fourth. In that run the reported upload
estimate grew from 882 to 4,648 kbps. The high layer had encoded only
15 additional frames when the viewer still reported 5 fps. None of
these experiments changed the shipped encoding configuration. Compare
the time of encoder recovery with the viewer's two-second sampling
window before attributing a delay to the relay or viewer.

With both endpoints sampled, the original Text encoder stayed at 22
frames for 13.7 seconds after Auto while the low layer advanced by 69.
The reported upload estimate held at 517 kbps for nearly 12 seconds.
Scaling the high bitrate to capture rate missed the deadline on run
four. Using the detail hint missed it on run three. The browser now
uses the motion hint for HD sources and keeps the Text profile's
resolution preference and 30 fps ceiling. With the original bitrates
this passed 20 returns to Auto across five calls. A constrained call
then showed Motion settling at 7–8 fps. Reducing the Text fallback
alone reproduced that result on the second attempt. The combined
fallback limits leave more of the constrained link available to audio.

### Constrained viewer

Set `CLARITY_VOICE_LINK=1` alongside `CLARITY_VOICE_TEN=1` and
`CLARITY_VOICE_QUALITY=1`. Run `node scripts/test-voice.mjs` from
`web/`. The local SFU uses ICE Lite. The third participant opts into
forwarding and redirects its media candidates through loopback UDP
sockets in [voice-link.ts](../web/tests/voice-link.ts). That participant
receives nine microphones through LiveKit. Another listener receives
eight directly and one through LiveKit. The test checks both paths
against the selected candidate pairs and the current proxy ports.

For a local comparison, set `CLARITY_VOICE_PROBE=padding` or
`CLARITY_VOICE_PROBE=media` in that command's environment. Leave it
unset to match the overlay's media probes. This option changes only the local
lab relay. LiveKit 1.14.1 defaults to padding probes. Its
[media probe](https://github.com/livekit/livekit/blob/v1.14.1/pkg/sfu/streamallocator/streamallocator.go#L1320-L1387)
tries a higher layer on a track below its desired quality. Check audio
concealment and capped playback as well as recovery when comparing modes.

Two additional local `CLARITY_VOICE_PROBE` values change the
[padding probe calculation](https://github.com/livekit/livekit/blob/v1.14.1/pkg/sfu/streamallocator/streamallocator.go#L1355-L1387).
LiveKit requests an increase based on the next layer's estimated extra
bandwidth, subject to a minimum. The minimum applies to the increase,
not the total stream rate. Both alternatives keep send-side estimation.

| Value | Minimum increase | Percentage of estimated increase |
| --- | ---: | ---: |
| `padding` | 200 kbps | 120% |
| `padding-50k` | 50 kbps | 120% |
| `padding-50k-exact` | 50 kbps | 100% |

While the viewer is speaking and watching both screens, the proxy
permanently discards traffic in both directions on the original ports.
Only new peer connections get replacement ports. The test requires an
interruption notice, automatic release of capture, a fresh connection
on the same group socket and nine incoming microphones. The viewer must
reselect both screens. A listener without screen subscriptions measures
fresh audio energy on nine tracks before the cut, eight after recovery
and nine after explicit unmute. This simulates a lost UDP route while
signaling remains reachable. It does not switch physical interfaces.

The notice reflects the last sampled browser transport state. Capture
can remain active until the session fails. A temporary interruption can
clear on its own, so use mute to stop the microphone or leave voice to
stop all capture. A replacement session always starts with capture off.

After recovery and manual layer checks, the replacement path uses
a 1.2 Mbps downstream queue for twelve seconds. Arrivals exceeding
80 ms of queued traffic are dropped. Both viewer transports share one
FIFO. Lifting the limit releases queued packets before later traffic.
Cutting a route discards its backlog. The limit counts UDP payload
bytes, including encrypted media and control traffic. The uplink,
signaling and the other nine browsers remain unrestricted.

Add `CLARITY_VOICE_LONG_CAP=1` to the constrained viewer command for a
continuous minute at 1.2 Mbps. This works with either a local or a
disposable remote relay. The proxy never opens between the five
12-second windows. Each must independently meet the two-interval
playback requirement below. The log reports passing intervals, completed
Motion freeze time, worst microphone concealment and lost microphone
packets per window. The recovery clock starts after the final window.
Use the same relay, clients and proxy settings when comparing runs.

The `Capped viewer total` line summarizes the 30 capped intervals only.
Each window still has to pass separately. The rates are arithmetic
means of interval RTP rates across all incoming microphones and the
separate shared sound track. `noNewText` counts intervals without a
fresh Text frame. Completed Motion freezes count even if enough frames
played later in that interval to meet the playback target.

#### Browser microphone budget

Two ten-profile Windows loopback calls used the default sweep, media
probes and the continuous minute at 1.2 Mbps. The second changed only
the browser microphone Opus ceiling in `VoiceEngine`. Both retained
redundant audio, passed all five windows and kept nine microphones
active. Replaying the interval logs reproduced all ten window summaries.

| Ceiling per microphone | Nine microphones | Passing intervals | No new Text | Motion freezes | Lost mic packets | Peak mic concealment | Full recovery |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| 32 kbps | 642 kbps | 23/30 | 4 | 3.924 s | 71 | 4.4% | 10.102 s |
| 24 kbps | 507 kbps | 28/30 | 1 | 4.645 s | 42 | 4.7% | 6.067 s |

The lower ceiling saved 135 kbps across nine inputs. Shared sound
averaged 103 and 104 kbps respectively. Both runs reached 3.4% peak
shared sound concealment. The lower ceiling did not reduce total
freeze time in this comparison. One call per setting cannot establish
a consistent effect or whether real speech retains its quality.
The browser keeps the 32 kbps ceiling.

#### Audio and video checks

The test identifies all nine incoming microphones before subscribing
to shared audio. Before the cap, it sets screen volume to zero and
checks that one second delivers zero screen audio RTP bytes while all
nine microphones advance. Restoring volume must bring back the 440 Hz
tone. In a Windows loopback comparison the muted second went from
13,209 bytes to zero when the viewer paused forwarding at the relay.

With screen sound restored, the viewer mutes that presenter for
themselves. Allow up to eight seconds to observe a one-second sample
with zero bytes on one microphone and fresh audio on the other eight
and the display. Another listener must still hear all nine microphones.
Unmuting must restore all nine at the viewer before the route cut.
On Windows loopback, all nine streams previously delivered about 9 KB
each per second during local mute. With relay control the muted stream
delivered 5,459 bytes in the first second and zero in the next sample.

Shared audio is on during the cap. Every two seconds the test reports
received RTP rates including headers for the microphones together and
screen sound separately. It requires fresh decoded energy and samples
from each stream and reports microphone packet loss, worst jitter and
the highest fraction of concealed samples. The lab fails if any one
microphone or screen sound has at least 10% concealment in any baseline, capped or
recovery interval. It compares the unrounded fraction and keeps
collecting recovery evidence. This lab threshold flags roughly 200 ms
of substituted samples per two seconds of audio. They can be scattered
throughout the interval. It is not a measure of perceived quality or
the duration of a single dropout. These intervals detect
sustained silence but can miss shorter dropouts. A moving counter and
14 px text test the Text layer. Both frame rates use played frames
excluding drops, rounded to the nearest fps. Compare the Text sender's
layer counters with the viewer's played rate to identify an encoder stall.

For short audio dropouts, add `CLARITY_VOICE_GAPS=1` to the viewer link
command. This replaces the sweep's intentional 150 ms pause every second
with continuous input. Compare runs using the same fixture. A browser
AudioWorklet reads decoded audio from each receiver separately. It counts
consecutive render blocks below -60 dBFS RMS, carrying unfinished runs
across reporting boundaries. Each interval reports the longest quiet run
on any microphone (`micGapMs`) and on the display (`displayGapMs`).
Do not sum overlapping intervals. A separate oscillator checks a known
200 ms silence within 6 ms before measurement and stays on as a reference.
The meter outputs silence and sends only durations to the test runner.
These results include browser audio processing. Concealment can fill a
gap with non-silent samples. Neither metric measures intelligibility or
physical speaker output.

Check `meterMs` and `referenceGapMs` before interpreting silence.
Less than 1.8 seconds of processed audio per interval or any quiet
reference block invalidates both gap values. The lab records them as
`null`, fails the test and continues gathering video recovery evidence.
Two Windows trials measured only 1,309 and 1,611 ms despite an unbroken
reference. A separate silent sink also missed the threshold at 1,771 ms.
The cause remains unknown.

For a disposable remote relay with a packaged app, rebuild the test
frontend with `vite build --mode test` before embedding it. The test
asset loads from the same origin. The production distribution check
rejects it.

With continuous input on Windows loopback, ten profiles passed all five
windows at 1.2 Mbps. The reference measured 197 ms. Across 35 intervals,
only capped interval 14 registered quiet blocks, with an 8 ms peak on
both microphone and display audio. The simultaneous readings could
reflect a local rendering interruption. Peak concealment reached 4.0%
on a microphone and 2.7% on display sound. Motion accumulated 5.56 s
of completed freezes and both shares recovered after 8.11 s.

In a separate ten-profile Windows loopback run with the default sweep
and the minute-long cap, the
37 intervals across baseline, cap and recovery averaged 643 kbps for
microphones and 104 kbps for shared sound. Peak concealment was 3.9%
and 2.9% respectively. All five windows passed, with 7.38 seconds of
completed Motion freezes in total. Both shares recovered in 12.14 seconds.

The constrained test also draws six pairs of black and white stripes on
the moving rectangle. Four times per interval it reads two decoded video
rows at a normalized width of 960 pixels. One row locates the white
rectangle against lime. The other measures the mean difference between
white and black stripe interiors in the red channel, divided by 255.
The log's `pattern` entries give the left edge and percentage contrast,
or null for an unreadable marker. The `moving` check requires two positions
at least 16 normalized pixels apart with at least 70% contrast at each.
This tests a change of position and retention of coarse detail. It can
miss short stalls and cannot establish the quality of a complex game.

The baseline and both recovery intervals require this check. During
the cap, at least two of six intervals must show it alongside 960 × 540
Motion at 10 fps or more and at least one new Text frame. Earlier results
without the striped marker measured frame delivery only.

After the cap lifts, two consecutive two-second samples must pass
within 15 seconds. Both streams must be 1920 × 1080 with no automatic
quality reduction, a glyph score above 0.80, Text at 8–12 fps and Motion
above 20 fps. Each interval must have zero completed Motion freeze time.
Both screens must have submitted a frame in the last 300 ms at sampling
time and show no completed gap of 300 ms or more with zero skipped
callbacks. This checks the moving test patterns, including the changing
Text counter. A static document would need a different freshness check.
The clock starts when the proxy lifts the cap. The test reports the end
of the second passing interval and continues looking for late recovery
for up to a minute. Recovery after 15 seconds fails the test.
Failed capped playback checks still fail the run while allowing recovery
measurements to continue. Earlier runs that required only an advancing
Text frame cannot establish full-rate recovery.

In a Windows loopback run with the 15-second check and frame ages,
both shares recovered after 12.177 seconds. The run failed during the
first 12 seconds at 1.2 Mbps. Only one interval passed. Motion was
already 960 × 540 at each sample. The low layer encoded 23–25 fps
throughout, while the viewer played 4, 1, 5, 6, 7 and 23 fps. The first
two intervals reported 88 and 9 lost Motion packets. Interval three
reported no new loss, one PLI and 3.14 seconds of completed freezes.
The full capped minute had 18 passing intervals out of 30, three with
no new Text frame and 10.012 seconds of completed Motion freezes.
The sender kept encoding during the drop. Receiver counters alone
cannot separate relay forwarding decisions from downstream losses.

Each subsequent sample includes `motionProxy` for the primary Motion
RTP stream identified by the browser. The proxy counts packets and
frame-end markers on arrival (`arrivals`, `markers`) and when handed
to the viewer socket (`sent`, `sentMarkers`). `drops` counts packets
rejected by the shared queue. Queued packets can cross interval
boundaries. A marker does not guarantee a complete frame. Separate
retransmission streams and control packets still consume bandwidth
but are excluded from these counts. The trace omits stream identifiers.

In a ten-profile Windows loopback run with the continuous minute at
1.2 Mbps, capped interval 12 had 23 fps on the publisher's low layer.
Only 12 markers arrived over two seconds. All 24 primary packets left
the queue, the receiver reported zero loss and decoded 12 frames.
The reduced rate was already present upstream of the simulated bottleneck.
In intervals 15 and 16 Motion reached 1920 pixels wide, then fell back
to 960. The queue dropped 112 of 167 and 46 of 94 primary packets.
The compositor recorded a 1.917-second gap without skipped callbacks.
All five windows passed with 20 of 30 passing intervals, five without
fresh Text, 5.65 seconds of completed Motion freezes and full recovery
after 12.153 seconds. The test did not change forwarding or adaptation.

The local server and optional Compose overlay enable
`rtc.congestion_control.use_send_side_bwe`. In one ordered-queue
Windows loopback run with the default estimator, the publisher kept
encoding about 10 fps while the viewer still played about 5 fps after a
minute. The last sample showed Motion at 29 fps, Text at 5 fps and no
active client limit. Four runs with send-side estimation passed in
8.09, 8.08, 8.08 and 14.14 seconds. The final two used the overlay's
`GOMAXPROCS=2` and `GOMEMLIMIT=320MiB`. These runs used one Windows
machine and synthetic sources. Capacity and latency on a deployed
Linux host can differ.

An earlier send-side trial missed the capped Motion target with the
old proxy. That proxy used independent timers and could release new
packets ahead of queued packets when the cap lifted. The current test
retains the capped playback target and reports recovery even if that
target fails. During the fourth passing run two capped intervals had
no new Text frames. A legible crop alone can come from a frozen frame.

For Motion, compare played fps with the receiver's packet, decoded
frame, decoded keyframe and picture loss indication (PLI) deltas.
The receiver also reports `motionFramesReceived`, `motionFramesDropped`,
`motionNacks` and `motionRetransmissions` per interval. NACKs count
feedback messages, which can cover more than one missing packet.
Retransmissions count received packets and are null if the browser
omitted the counter from either reading. A frame received in one
interval can be decoded or dropped in another. Compare adjacent
samples before attributing a stall to the decoder.
The `timeline` in each viewer sample records Text and Motion separately
on the browser's monotonic clock in milliseconds. Quality changes mark
the displayed reason for limiting a screen or the return to Auto.
Width changes mark frames submitted for composition. A gap event spans
two submissions at least 300 ms apart. When `skippedCallbacks` is
positive, intermediate frames reached the compositor, so the full span
cannot be attributed to a stall. These events supplement Chromium's
freeze counter. A low-rate Text stream can legitimately have long gaps.

A recorded two-second Motion interval received 66 packets with zero
reported packet loss and no decoded frames. The next interval reported
3,124 ms of completed freezes. A packet-only check would count that
first interval toward a quality upgrade. Both viewers now require a
decoded frame in each of three consecutive low-loss recovery intervals
when frame counts are available. They use frame counts before rounding
fps so a single Text update still counts. A browser that never supplies
decoded frame counts uses loss alone. A stalled interval breaks recovery
without forcing a new downgrade. These rules cannot detect a stall
that begins and ends between two advancing frame counts.

In a Windows ten-profile continuous-input run with the minute-long cap,
Motion returned to Auto 20.64 s after the baseline reading. Its first
1920-wide frame appeared at 26.25 s. A 2.52 s gap began at 26.75 s
without skipped callbacks. The voice limit appeared at 28.65 s and the
next frame at 29.27 s was 960 wide. Window three passed only one of six
intervals. The indicator change followed the start of this gap.

Two discarded browser experiments passed all five windows once each.
Requiring six healthy samples after microphone loss still produced
7.22 s of completed Motion freezes. Doubling the minimum retry delay
after rapid renewed loss reduced microphone packet loss from 245 to
46 in one comparison, but recorded 5.30 s of freezes versus 4.38 s
and recovered in 20.28 s versus 14.33 s. Additional calls missed the
initial 20 fps requirement or had incomplete meter coverage. These
runs do not establish a reliable improvement.

Two Windows loopback experiments deferred an upgrade by one healthy
sample when the other screen was under pressure. Both used the default
sweep and a continuous minute at 1.2 Mbps. Counting either a stalled
decoder or at least 5% loss on the other screen yielded 7.544 seconds
of completed Motion freezes and 12.165 seconds to recover. It also
failed the independent decoder recovery unit test. Counting only
packet loss never triggered a deferral during measurement. Window two
failed, with 10.685 seconds of freezes across all windows and recovery
in 10.149 seconds. Neither change was retained.

In the second run the proxy dropped three primary Motion packets in
interval nine. In interval ten it sent 25 packets including 13 markers
with no new drops. The browser reported zero new loss, zero decoded
frames and no PLI. Interval eleven recorded one PLI, one decoded
keyframe and 3.153 seconds of completed freezes. The video stayed at
540p throughout these samples. Investigate the time to resume decoding
after a loss burst independently of the layer selection.

#### Padding probe size

Three ten-profile Windows loopback calls used the default microphone
sweep and a minute at 1.2 Mbps. Each row represents one call. Queue
drops count primary Motion packets. Recovery requires both screens to
sustain full playback with the cap removed.

| Probe | Passing intervals per window | Queue drops | Motion freezes | Lost mic packets | Peak mic concealment | Recovery |
| --- | --- | ---: | ---: | ---: | ---: | --- |
| `padding` | 3, 3, 5, 6, 4 | 495 | 7.616 s | 61 | 3.8% | 14.173 s |
| `padding-50k` | 5, 5, 3, 3, 6 | 284 | 5.080 s | 51 | 4.5% | Failed at 60 s |
| `padding-50k-exact` | 2, 5, 5, 6, 6 | 125 | 1.795 s | 80 | 6.0% | Failed at 60 s |

Both smaller probes passed every capped window but missed the 15-second
recovery target. In each final sample Motion reached 29 fps while Text
remained at 5 fps with no active viewer limit. The ordinary padding
run ended at 29 and 10 fps respectively. The smaller probes remain
local comparison options only. These results do not justify replacing
the deployed media probe setting.

#### Early keyframe requests

Three ten-profile Chromium 161 calls used the default sweep, media
probes and a continuous minute at 1.2 Mbps on Windows loopback. An
experimental receive worker passed Motion frames through unchanged.
After 700 ms without a new presentation it called `sendKeyFrameRequest`
once per uninterrupted gap, subject to the cooldown below.

| Motion receiver | Requests resolved | Passing intervals | Completed freezes | Peak mic concealment | Recovery |
| --- | ---: | ---: | ---: | ---: | ---: |
| Ordinary | 0 extra | 14/30 | 9.684 s | 4.7% | 10.134 s |
| Worker, 4 s cooldown | 3 | 20/30 | 7.370 s | 4.2% | 12.143 s |
| Worker, 1 s cooldown | 5 | 21/30 | 12.282 s | 3.8% | 10.149 s |

The four-second variant failed all six intervals in window two.
One frame arrived 69 ms after a request resolved, followed by a
3.116-second gap during cooldown. With the shorter cooldown, requests
resolved during three gaps lasting 3.095–3.117 seconds, each with over
two seconds remaining before presentation resumed. Resolution does
not confirm delivery of a usable keyframe. The shorter variant passed
each window but had the most freeze time. The worker was removed.
These runs do not establish a consistent improvement or isolate relay
feedback handling from losses on the return path.

Each snapshot reads both publishers and the viewer concurrently.
`sender` reports Text and `motionSender` reports Motion. Compare the
cumulative encoded frames in each layer with the interval's received
and decoded counts. Each layer's `kbps` uses the change in outbound
RTP bytes sent over the sampling interval. `cap` is the configured
ceiling in bits per second. The two ceilings must be distinct and
stable for each publisher. These uplink rates cannot establish what
the relay forwarded. `motionBufferMs` divides the change in jitter buffer
delay by the number of frames emitted in that interval. It is null when
no frames emerge. This average excludes frames still waiting for delivery.
`motionFreezeMs` counts completed freezes. A freeze spanning two
samples can appear in the later sample even when playback has resumed.
The counters come from the selected video's track. The lab fails if
Chromium omits them and keeps track IDs inside the browser.

In one Windows run the first capped interval ended at 540p with
79 packets received and 77 lost on Motion. The next interval saw 92
received and 17 lost. Three frames decoded but playback rounded to
0 fps. The following interval had no new loss, one PLI, one decoded
keyframe and 3,050 ms of completed freezes. Both screens were already
limited during the stall. Lowering the selected layer again would
have no effect. These samples associate the stall with burst loss and
decoder recovery but cannot isolate retransmission and playout delay.

A repeat with subscription-scoped counters passed the recovery check
after 20.25 seconds. Chromium counted 1,126 ms frozen in the first
capped interval. Nine microphones advanced throughout, but the worst
microphone had 8.9% concealed samples in that interval. The runs varied
in packet loss, so the shorter freeze cannot be attributed to the
subscription change.

With microphone loss restricted to audible playback, a Windows loopback
run kept all nine microphones active and recovered full playback in
10.12 seconds. During the cap, Motion recorded 5.08 seconds of freezes.
Only one two-second interval met both the 540p Motion target of at least
10 fps and the requirement for an advancing Text frame. Two are required.

An experiment polling every second on Auto kept the two-second recovery
windows. One run passed and one missed the same capped playback target.
Motion freezes totaled 3.82 and 4.21 seconds respectively. Full playback
returned in 10.12 and 12.14 seconds. Both runs had intervals without a
new Text frame. All nine microphones advanced, with up to 4.9% concealed
samples in one interval. Loss varied across runs. The browser retains
two-second polling because the faster checks showed no consistent benefit.

With both publishers instrumented, a 350 kbps Motion fallback encoded
about 24 fps even while playback stopped. The high layer kept encoding
about 30 fps. The browser now budgets 200 kbps for the HD Motion fallback
to leave room for voice, Text and retransmissions. The full layer is
unchanged. Windows loopback results with ten profiles follow. A passing
capped interval requires 540p Motion at least 10 fps and an advancing
Text frame. The lab requires two of six intervals.

| Motion fallback | Passing intervals | Completed Motion freezes | Worst mic concealment | Full playback after uncapping |
| --- | ---: | ---: | ---: | ---: |
| 350 kbps | 0 | 7.30 s | 4.2% | 10.09 s |
| 200 kbps | 4 | 1.50 s | 5.1% | 14.13 s |
| 200 kbps | 4 | 2.12 s | 5.4% | 14.13 s |
| 200 kbps | 3 | 5.20 s | 4.2% | 10.09 s |

Nine microphones advanced throughout the cap and Text scored at least
0.936. In the last trial one interval averaged 417 ms in the Motion
jitter buffer. Burst loss varied. These synthetic runs cannot establish
unchanged voice quality or show how much detail the lower bitrate loses
on complex game scenes.

Two subsequent Windows loopback calls with the striped marker and the
same 200 kbps fallback **failed recovery**. Two capped intervals passed
in the first call and one in the second. Each call had a two-second
interval with all four marker readings at the same position despite
100% rounded contrast. Completed Motion freezes totaled 4.70 and 4.36
seconds during the cap. Nine microphones advanced in every interval.

Neither call showed a single 1080p Motion sample in the minute after
uncapping. Both ended at 960 × 540 and 23 fps with no client quality
limit, no new Motion packet loss and Text at 1080p and 10 fps. In the
first call the high encoder continued at about 30 fps. A client request
for high quality does not establish which layer the relay forwarded.

Two more striped calls used the original padding probes with temporary
filtered relay diagnostics. In the failed call the last reported probe
capacity was 454 kbps while the high Motion sender continued at about
920 kbps. These are different paths. In the passing call the relay
selected the high spatial layer after congestion and playback recovered
in 8.08 seconds. A low probe result alone cannot explain the failure.

The following Windows loopback comparison kept both the pixel checks
and the 1.2 Mbps queue. The first three calls used filtered diagnostics.
The final call used the new lab default without a probe override.

| Probe | Passing capped intervals | Motion freezes during cap | Worst mic concealment | Full playback after uncapping |
| --- | ---: | ---: | ---: | ---: |
| Padding | 3 | 1.88 s | 5.5% | Still 540p after 60 s |
| Padding | 3 | 1.66 s | 4.0% | 8.08 s |
| Media | 3 | 1.93 s | 3.6% | 12.13 s |
| Media | 5 | 2.61 s | 5.5% | 10.12 s |
| Media | 4 | 1.08 s | 3.8% | 12.13 s |
| Media | 4 | 1.41 s | 3.8% | 14.15 s |

All nine microphones advanced throughout. The media runs kept Text
fidelity at or above 0.935. These results support trying media probes
on staging. They do not establish reliable recovery on real networks.
Repeat with sustained congestion to check for repeated losses when
the relay tries a higher layer before capacity returns.

### Sustained congestion on Hetzner

At `c3ebc8a`, ten synthetic profiles on one Windows machine used an
isolated Linux Compose project on staging. The app was a cross-compiled
release build with embedded production web assets. Both binaries were
mounted read-only in temporary Debian containers. LiveKit 1.14.1 used
the voice overlay, with only the probe mode changed for the comparison.
Signaling used an SSH tunnel. The viewer's replacement UDP path stayed
at 1.2 Mbps for thirty two-second intervals. Each group of six needed
at least two passing intervals.

| Probe | Passes per window | Motion freeze time | Intervals without new Text | Mic packets lost | Peak concealment | Recovery |
| --- | --- | ---: | ---: | ---: | ---: | ---: |
| Media | 3, 1, 4, 4, 3 | 7.89 s | 6 | 71 | 4.6% | 14.18 s |
| Padding | 5, 5, 6, 6, 5 | 7.28 s | 1 | 237 | 3.8% | 10.12 s |

**Media failed window two.** The initial 12 seconds alone would have
passed. Both calls kept nine microphones active and Text at 1080p with
glyph fidelity at least 0.936. Peak microphone jitter reached 10 ms
with media and 8 ms with padding. Padding saw higher total packet loss
on microphones despite lower peak concealment. One completed call per
mode cannot establish a preferred setting across networks.

A repeat with media probes timed out waiting for the tenth participant's
invitation, before the cap started. The lab now reports the participant
number after a 12-second wait for the code and does not automatically
retry a mutation. Each project rejected an invalid
voice credential and kept guest readiness during relay shutdown. The
temporary projects were removed and the existing app passed readiness.

The browser previously intercepted clicks on an enabled Create invitation
button during a background list request. A route test reproduced that
state. The browser now disables the button during a pending command.
In a local Chromium test, holding a list request disabled both invitation
actions. Releasing it and clicking once issued one code that a second
profile redeemed. The staging timeout did not capture request timing,
so its precise cause remains unconfirmed.

Both Hetzner repeats at `97be4f0` completed the nine redemptions and
joined ten profiles with incoming audio. The lab checked the served
JavaScript entry against the local release build. Each trial used a
fresh database and keys. All nine microphones advanced in every capped
interval. Both modes sustained 1080p playback again after 10.11 seconds.

| Probe | Passes per window | Motion freeze time | Intervals without new Text | Mic packets lost | Peak concealment |
| --- | --- | ---: | ---: | ---: | ---: |
| Media | 3, 5, 5, 4, 3 | 15.73 s | 2 | 64 | 4.9% |
| Padding | 4, 5, 3, 5, 3 | 7.60 s | 3 | 100 | 4.4% |

The window check alone can pass with substantial freezes. In the media
run, loss bursts coincided with the viewer releasing its quality limits.
An experiment requiring five healthy samples after immediate renewed
loss recorded 6.54 seconds of freezes and recovered in 8.09 seconds,
but no interval passed in window two. That change was discarded.

A second experiment delayed one screen by a sample when both would
upgrade together. With media probes, two runs passed every video window
and recovered in 8.10 and 10.12 seconds. Completed freezes totaled 5.96
and 10.90 seconds. Microphones lost 137 and 129 packets respectively.
One microphone in the second run had 26.4% concealment in one interval
even though all nine still had decoded energy. This prompted the 10%
lab check above. The original runs predate that check. Both timing
experiments were removed pending evidence of a voice-safe improvement.
The small sample cannot establish the cause of the loss.

#### Continuous audio on the staging relay

At `ca70f2e`, two fresh groups each joined ten Chromium profiles on
one Windows computer. The isolated Linux app embedded the test build
with the same-origin audio meter. Each LiveKit 1.14.1 instance used
the voice overlay's congestion settings with the indicated probe mode.
Both calls recovered nine incoming microphones after UDP route loss.
The viewer reopened both screens and its own microphone before the
minute at 1.2 Mbps. Both meters read the 200 ms reference as 197 ms.

| Probe | Passing intervals per window | Completed Motion freezes | Intervals without new Text | Peak mic / display concealment | Recovery |
| --- | --- | ---: | ---: | ---: | ---: |
| Media | 3, 5, 5, 6, 5 | 9.18 s | 2 | 3.0% / 2.9% | 10.13 s |
| Padding | 2, 5, 6, 5, 5 | 5.65 s | 4 | 5.4% / 5.5% | 12.12 s |

All nine microphones and display sound advanced in every capped
interval. The longest quiet run was 8 ms for both sources in both
calls. Microphones lost 142 packets with media probes and 129 with
padding. Peak sampled microphone jitter was 8 ms and 10 ms respectively.
Both passed the per-track concealment check. The continuous source
differs from the default sweep in earlier trials.

With media probes, the number of automatically limited screens rose
from zero or one to two in capped intervals 9, 14, 19, 23 and 27.
Those five intervals accounted for 5.05 s of completed Motion freezes.
With padding, the equivalent intervals were 12, 25 and 30, accounting
for 2.78 s. Freeze counters update when playback resumes. These timings
alone cannot show whether an upgrade caused the freeze. One call per
mode on a shared client network is insufficient to change the default.
The disposable containers, image, network, files and tunnel were
removed. The existing staging app passed its readiness probe.

For a local manual test, enable [groups](GROUPS.md) and set
`VOICE_ADDRESS` to the private SFU signaling socket (for example
`127.0.0.1:17880`), `VOICE_API_KEY` to the issuer and
`VOICE_API_SECRET` to its matching random secret of at least 32 bytes.
Keep these out of frontend builds. Leave the address unset to disable
voice. With `GROUPS_MEDIA_MB=0` as well, Permissions-Policy denies the
microphone. Use localhost
or HTTPS. The browser requires explicit microphone permission to speak.

Keep the LiveKit HTTP, WebSocket and admin API listener on loopback
with no public proxy or port mapping. Never record query strings, headers,
frames or credentials in proxy or SFU logs. Clarity checks the group
socket's signing key, device grant, channel, blocks and membership before
issuing a 30-second admission. A current client redeems its peer ticket
on `/api/v1/voice/peers` before redeeming the separate LiveKit ticket
through Clarity. Each ticket works once. LiveKit sees the account code,
transport addresses, a random room and participant ID, and its track
announcements. Direct media stays between the peers. LiveKit can access
the audio and video it forwards. A source restriction cannot establish
what a modified client actually captures.

One account can occupy one active seat. Limits are ten per channel and
64 across the process. Leaving Groups ends the call. Losing the group,
peer or LiveKit socket stops capture and releases the media connections.
For an established call both clients retry transient failures with fresh
authorization for up to 60 seconds and rejoin muted. A block prevents sharing
a channel and ends both affected sessions if already together. Removal
from a group or loss of device authority closes affected group sockets.
Clarity requests participant removal and isolates future joins if it
cannot confirm cleanup. Loss of the SFU control plane can delay removal
of existing media transports. Keep voice experimental until failure and
recovery tests establish the cutoff on the intended host.

The default Compose deployment has no SFU. The [optional voice overlay](DEPLOYMENT.md#optional-group-voice)
shares the app's network namespace so Clarity can reach the relay on
loopback. Before opening access, verify the public media path, WAN TURN,
firewall policy, alerts and real devices on the intended networks.
The local restart tests cover loss of the whole relay process. They do
not establish how long existing media continues during a control-only outage.

## Native interoperability

With GStreamer configured as in the [native guide](NATIVE.md) and the
verified lab server installed, build the peer from the repository root
with `cargo build --locked -p clarity-client --example voice_peer`.
From `web/`, set `CLARITY_VOICE_NATIVE=1` and run
`node scripts/test-voice.mjs`. Use a fresh lab for this test so the
browser suite and this peer have independent admission budgets and
credential lifetimes. The example accepts one invitation
on stdin and uses a disposable identity. Keep tracing and video off.

The native peer enables both noise suppression and automatic gain when
the WebRTC audio processing plugin is available. Run
`cargo test -p clarity-media --lib voice_processing -- --nocapture` to
measure generated noise and tone levels. The signal tests skip when the
plugin is absent. Check for both printed RMS measurements before claiming
processing coverage. These tests cannot assess real speech quality.

When the WebRTC echo probe is available, the native peer
also enables echo cancellation. The production graph uses one 48 kHz
stereo playback mix and a named probe in the same pipeline as the gated
microphone bin, following the [GStreamer webrtcdsp requirements](https://gstreamer.freedesktop.org/documentation/webrtcdsp/webrtcdsp.html).
Run `cargo test -p clarity-media --lib voice_rx::tests` for the synthetic
Opus loopback, final sink silence and speakers that change or fail. The
ten-source test checks ten tones on one local mixer and pad removal.
`voice_tx::tests` covers a microphone that fails to start or is lost, and
`cargo test -p clarity-client --lib voice::worker_test` runs a whole call
against a stand-in media server on 127.0.0.1 while devices come and go.
The full gaming trial still requires ten separate clients.

For a separate real-time signal measurement run
`cargo test --locked -p clarity-media --test voice_echo -- --ignored --nocapture`.
The fixture injects a delayed reflection and an independent local signal
into a nested microphone bin. Check that the test prints RMS values,
since it skips if the plugins are absent. This measures a simulated
40 ms path. Test real speakers, changing latency and simultaneous
speech separately.

The Windows loopback run paired Chromium and a native GStreamer peer
through the Clarity proxy. The browser also posts to general while joined.
The native peer reads the retained text and posts its own acknowledgement.
The browser verifies delivery without a manual refresh. Both clients
decoded synthetic audio.

The native participant selected the first browser's red screen, observed
pause and resumed decoding, then selected its new blue publication. A
second Chromium profile shared a green screen. The native test checks
the center pixel of each decoded frame. It required blue and green frames
while subscribed to both, then green and microphone samples after dropping
blue. Neither switch required voice recovery. These checks use the same
frame slots as the GUI. They do not open a desktop viewport.

The red and blue sources include a synthetic 440 Hz tone. The native
peer monitors decoded samples after each track's volume control.
It mutes the screen and microphone separately, checks that only the other
track remains audible, then deafens both while still receiving frames.
The lab requires sound to return after undeafen, resume and source
replacement. Stopping the blue subscription silences its audio while
speech and green video continue. This does not exercise real speakers
or verify which applications an OS picker includes.

While watching both screens, the native peer requests the lowest layer
for blue. It checks that the decoded blue frames and the native interval
readout change from 640 × 360 to 320 × 180. The green source must still
decode at 640 × 360 alongside incoming microphone and display audio.
Switching blue to Auto must restore 640 × 360. The test requires nonzero
decoded frame rate and RTP bitrate for each measured size. Packet-loss
responses are covered separately by deterministic sequence and layer
selection tests.

The native peer begins listening with no publisher. After 21 seconds
it requests fresh TURN credentials for a screen-first publisher.
The lab starts with Motion on Auto, forces VP8 for Text, then returns
to Auto with zero microphone energy. It repeats Motion with an active
microphone, then starts and stops two shares with a separate 880 Hz Opus
track. That tone plays on the left only, and the browser must hear it at least
20 dB louder there. Each stop must remove the viewer and the Watch button.
Chromium matches the live video track to its inbound RTP
statistics and checks the actual decoded codec for each share.
Set `CLARITY_EXPECT_AV1=1` on a hardware runner to require AV1
for every Auto share. Chromium checks decoded sound on playing elements, turns the
screen volume down and up, pauses and resumes, then stops the share.
The 440 Hz microphone must stay audible when the screen is silent.
The microphone has automatic gain and noise suppression when supported.
The test requires a peak above -55 dB and 15 dB above nearby bins on a
playing, unmuted sink. The display tone must exceed -32 dB.
All stops must leave voice connected.

The native loopback test `screen_reoffers_bound_media_lines_and_retain_the_microphone`
runs twelve offers on one publisher. It checks at most two video sections
and two audio sections, fresh track IDs, cancellation before the first
frame and decoded video after a software retry. A second injected
encoder fault after negotiation must leave the microphone usable. A separate video
section per codec avoids LiveKit interpreting a VP8 restart as AV1.
After a stop the publisher offers receive-only with no source identifiers.
The publisher has no subscriptions. The subscriber transport handles all
playback. The [Pion fork used by the lab](https://github.com/livekit/webrtc-pion/blob/v4.2.25-warp.5/peerconnection.go#L1312-L1322)
stops a transceiver when it receives an inactive offer.

These checks use synthetic video and bypass the system picker. Both
Opus tracks use payload type 111.
A separate mapping of 112 for screen audio passed local negotiation
but failed the Chromium tone check through LiveKit.

The Windows interactive workflow also runs a native gallery check.
On an unlocked desktop with the GStreamer environment configured, run

```powershell
cargo test --locked -p clarity-desktop --bin clarity-gui native_window_close_restores -- --ignored --test-threads=1
```

The test opens four synthetic screens in separate picture-in-picture
windows. It checks that each window is resizable, stays on top and starts
at a distinct position. Closing one returns that screen to the gallery
while the other three remain open. All four textures keep receiving
frames. It needs no account, network, microphone or capture grant.

The separate `audio_exclusion` integration test checks the Windows
process list and measures the guest broadcast path. To exercise the
desktop group picker through LiveKit, run the following on an unlocked
Windows desktop in a fresh PowerShell session with the lab dependencies
above. It opens a moving test window and plays two quiet tones on the
default output. Leave the window visible. It requires Windows process
loopback, `wasapi2sink`, `d3d11videosink` and the MSVC SDK.

```powershell
cargo build --locked -p clarity-desktop --example voice_picker_peer
$env:CLARITY_VOICE_NATIVE = "1"
$env:CLARITY_TEST_PICKER = "1"
Set-Location web
node scripts/test-voice.mjs
```

The lab launches two tagged playback processes. The picker peer sends
pointer events to the desktop share controls in an offscreen egui
context. It verifies that both apps are playing, the simulated call
is excluded and the music app is offered. Before clicking, it filters
the lists to the test app and its own window, identified by process ID.
Opening the picker also makes small still pictures of what is on the desktop.
They stay in the memory of the peer until the picker closes.
The normal capture and admission checks run again before publication.
Chromium checks for 880 Hz music above -55 dB and at least 24 dB above
the excluded 1520 Hz tone before pause and after resume. Muting the
screen and pausing must each silence the music while preserving the
440 Hz microphone. The test uses a synthetic microphone, two real
WASAPI processes and Windows Graphics Capture. It does not exercise
a physical microphone or arbitrary third-party apps.

The initial credentials lived for 20 seconds. The browser
observed silence on native mute and deafen, continued silence on
undeafen and new audio after explicit unmute. Native sample checks
verified local volume zero and restoration. The native peer also observed
the browser microphone open, mute and reopen and decoded new audio after
the replacement input resumed on the same publication. A loopback TCP forwarder
on port 3188 cut both native sockets while publishing, then again while
deafened. The lab adds the forwarder's authority only during the native
scenario because the Groups signature binds the server port. The forwarder
copies opaque bytes and closes with the test process.
The Windows run verified muted recovery, retained individual
mute, explicit playback restoration, retained deafen and fresh unmute.
The native peer then moved from Lounge to Study while deafened.
Chromium observed departure, followed it to Study and published audio.
Native playback stayed silent until explicit listening resumed. With
the microphone active, the native peer moved back to Lounge. Chromium
followed, measured zero incoming audio energy and heard the new
publication only after a fresh unmute. The current test repeats the live
switch back to Study and once more to Lounge. After each switch it
checks the previous seat disappeared, native transmission stayed muted
and both directions delivered audio after explicit unmute. Banning the
participant ends its worker and removes the peer from the browser.

One Windows run of the single-switch check lost the native process with
exit code 3221225477 (0xC0000005) after Chromium followed it to Lounge.
The last successful check saw the participant in Lounge. The next check
read the process exit after 900 ms. This timing does not locate the
fault. A fresh single-switch run and a three-switch run passed. If it
recurs, record the faulting module and native stack on the synthetic
test host. Keep crash dumps private because they may contain credentials.

### Repeating browser screen resumes

Build the optimized synthetic peer as described below. From `web/`, set
`CLARITY_VOICE_NATIVE=1` and `CLARITY_VOICE_RELEASE=1` and run
`node scripts/test-voice.mjs --resume-only`. Add `CLARITY_VOICE_QUALITY=1`
for a 1920×1080 canvas instead of 640×360. These are source dimensions.
The relay can forward a lower layer.

Text and Motion each run eight pause and resume cycles without test
retries. Windows nightly uses the 1080p source. For a longer local
check set `CLARITY_VOICE_RESUME_STRESS=1` to run 24 cycles per profile.
The browser changes the canvas color while both display tracks
are disabled. The native peer must keep receiving the microphone, with
no display sound or colored frames during the paused sample. Resume
must restore both tracks and deliver the new color and display audio
twice without reconnecting. The logged time runs from the resume action
through the first successful checks, including Playwright polling.
The log marks a cycle `direct` if the native roster reported no video
subscription restart before the checks passed, `refreshed` for one
restart and `retried` for a second attempt.
It is not a glass-to-glass latency measurement. Stop must release the
browser capture tracks. Removing the native viewer must end its process
cleanly. A timeout waiting for resumed media logs the number of frames
the publisher sent, whether the microphone and display audio were heard,
and available native bitrate and decoded frame samples. Samples are
reported on roster changes, so unchanged readings may appear only once.

### Repeating native voice switches

With the synthetic peer built, set both `CLARITY_VOICE_NATIVE=1` and
`CLARITY_VOICE_SWITCH_STRESS=1` for `node scripts/test-voice.mjs` in
`web/`. This runs nine live switches instead of three after the same
screen, recovery and deafen checks. Each move requires a fresh unmute
on both sides. The ban check still runs at the end. Start a fresh lab
for each run to keep the existing admission budgets.

For a shorter reproduction, set `CLARITY_VOICE_NATIVE=1` and run
`node scripts/test-voice.mjs --switch-only` in `web/`. The native peer
leaves and immediately rejoins Lounge three times while the browser
stays connected. It must hear the browser after each fresh join.
The browser checks that inbound audio energy stays flat until the peer
explicitly unmutes. Then both make nine moves with live audio. Each
move checks that the previous seat disappears, capture requires fresh
consent and both sides can hear again. Removal must end the native
process cleanly. This mode omits chat, sharing, relay restart and device
checks. The nightly Windows job runs this mode with the release peer
and no Playwright retries. Run the full stress test as well before
accepting a fix.

For the optimized synthetic peer, build from the repository root with
`cargo build --locked --release -p clarity-client --example voice_peer`.
Set `CLARITY_VOICE_RELEASE=1` alongside both variables above. The lab
then uses `target/release/examples/voice_peer` and never falls back to
the debug binary. The browser still uses the test build for synthetic
capture. After the ban ends the call, the harness closes stdin and
requires a clean process exit within 15 seconds. The synthetic peer
fails if its media cleanup takes longer than ten seconds.

To isolate GStreamer playback and capture teardown, run this separately
from the repository root on a host with the echo plugin installed.

    cargo test --locked -p clarity-media --lib voice_rx::tests::switching_live_echo_calls_releases_every_shared_pipeline -- --exact --ignored --nocapture

Each of 20 calls sends a synthetic Opus stream through a local WebRTC
connection into its own echo reference mix. Odd calls use echo cancellation
alone. Even calls also use noise suppression and automatic gain. The test
waits for decoded audio before dropping the publisher and receiver in
both orders for each processing configuration. Only
after the last call does it drain teardown workers and check that no
playback pipeline is still referenced. The Windows workflow runs this
in its own process. It excludes the browser, relay and real audio devices.

### Native voice over TURN

For native relay testing on Linux, build the same peer, install the
[relay CI](../.github/workflows/ci.yml) dependencies and run from the root:

    CLARITY_VOICE_NATIVE=1 bash deploy/coturn/test-relay.sh voice-udp
    CLARITY_VOICE_NATIVE=1 bash deploy/coturn/test-relay.sh voice-tcp

Each fixture permits a single TURN transport. The synthetic native
peer opts into LiveKit forwarding and uses TURN for both of its
LiveKit connections. The test requires subscriber and publisher
relay candidates, bidirectional audio and fresh candidates after redial.
A candidate alone does not prove media flowed. The browser's own relay
path is covered separately below.

On Windows, the native test passed twice with a local Pion TURN server
restricted to loopback peers. The UDP-only run took 43.1 seconds and
the TCP-only run took 42.8 seconds. Both used 20-second credentials
and started publishing after 21 seconds. Each forced two disconnects
and verified the new publisher after the second recovery. These runs
did not exercise coturn, native TLS or an Internet link.

Push-to-talk uses the same release handle as the desktop. The test
discards an expired press, checks remote audio during a hold and silence
after release, then releases an old hold during a later publication and
checks that audio continues. The isolated Windows registration test
requires an available F8 key. Run it with
`cargo test -p clarity-desktop global_f8_detects -- --ignored`.

Only synthetic input and discarded test output bind loopback. Real
capture and playback use normal network interfaces. The example uses
the same client as the desktop controls. It does not exercise the GUI,
physical devices, room acoustics, interacting applications or an Internet path.

## Native Opus rate under loss

Run the hardware-independent loopback regression with GStreamer installed:

    cargo test --locked -p clarity-media --lib native_voice_adapts -- --nocapture

The test drops every fifth packet after RTP packetization. A real
WebRTC subscriber sends RTCP receiver reports. The publisher samples
every two seconds, as in the desktop call. The test waits for the
16 kbps target, restores delivery and requires recovery to 32 kbps.
It measures two seconds of encoded Opus before packetization at each
target and checks that payload throughput increased after recovery.

On Windows the synthetic tone reached the lower target after 12.05 s.
Restoring delivery took another 32.13 s to reach the upper target.
The two payload samples were 12,244 and 26,349 bits/s respectively.
Opus uses variable bitrate. This excludes packet headers and traffic
in the other direction. Timing depends on RTCP cadence. This test
exercises the native publisher and receiver directly. Repeat under WAN
load through the SFU with speech to assess intelligibility. Browser
voice uses browser congestion control and a 32 kbps audio preset.

## Named audio device recovery

On a desktop with at least one input and one output, run these local
checks. Neither changes the endpoint state from NULL.

    cargo test --locked -p clarity-media --lib enumerated_endpoints_round_trip_without_starting_capture -- --ignored --nocapture
    cargo test --locked -p clarity-client --lib named_voice_routes -- --ignored --nocapture

Linux CI also exercises the call supervisor with a private PulseAudio
server. To repeat as an ordinary user, install the Linux build dependencies,
`pulseaudio`, `pulseaudio-utils`, `gstreamer1.0-pulseaudio`,
`gstreamer1.0-tools`, `gstreamer1.0-plugins-bad` and `jq`.
From the repository root, run the following in Bash.

```bash
set -euo pipefail
unit_binary() {
  cargo test --locked --all-features -p "$1" --lib --no-run --message-format=json |
    jq -r 'select(.reason == "compiler-artifact" and .profile.test and .executable != null) | .executable'
}
media=$(unit_binary clarity-media)
client=$(unit_binary clarity-client)
bash scripts/test-linux-voice-devices.sh "$media" "$client"
```

The script starts a server with only virtual devices on a private Unix
socket. It verifies the monitor is excluded, then removes and restores
an explicitly selected input and output in turn. A different default
remains available throughout. The devices of a call must say that the
selected one is gone, never use the default instead, and find it again.
Nothing dials or captures sound.

The next two tests send a paced 400 Hz tone from a named virtual input
through the native publisher, WebRTC, Opus decoder and named PulseAudio
output. One keeps its devices and the other changes both while the call
runs. Independent `parec` readers measure both sink monitors at 16 kHz
without saving samples. The selected output must produce 50 consecutive
20 ms frames at the expected level for each phase. The absolute peak in
signed 16-bit PCM must exceed 1,000 after unmute and each restore, and
stay below 100 during the initial gate, deafen and self-mute checks.
The default output must remain below 100 throughout. Missing samples
cannot satisfy a silence check. These are signal presence checks. They
do not measure intelligibility, acoustic echo suppression or WAN latency.

For a hardware check, select a headset by name, join a private test
channel and have a consenting peer verify speech and silence. Unplug
the headset during a held push-to-talk press. The call must go on, the peer
must hear nothing more, and the page must say that neither the speakers nor
the microphone work. Reconnect it. The speakers must play again by
themselves within a few seconds, and the peer must hear nothing before a new
unmute or key press. Repeat with the output removed while listening, with
another device chosen while the first is gone, and with input removed
during network recovery. Record the OS, driver, observed delay and
whether any other microphone or speaker became active. System default
routing is controlled by the OS and needs separate testing.

## Browser voice over TURN

Voice uses the [deployment](DEPLOYMENT.md) TURN service. Match
`TURN_HOST`, `TURN_PORT`, `TURNS_PORT` and `TURN_SHARED_SECRET` to
coturn. Keep the secret on the server. Check that coturn can reach
the SFU's advertised media address under its peer restrictions.
Keep loopback and private-network protections in place on public hosts.
The browser can reach TURN over UDP, TCP or TLS. A TURN relay can carry
an encrypted peer connection or a connection to LiveKit. Clarity proxies
signaling separately. LiveKit can access the audio it forwards.

The grant includes temporary credentials. The browser renews them
on the authenticated Groups socket and updates the media transports
in place. Revocation stops future renewals. Issued credentials can
remain usable until expiry (`TURN_CREDENTIAL_TTL_SECONDS`).

The lab runs once with peer audio and once with **Use the server for
this call** enabled. It checks the relay protocol and the destination of
the audio separately. On a rejoin, each direct microphone connection gets
a new identity, while the uninterrupted listener keeps its LiveKit
connection. With forwarding, that listener keeps both media transports.

On Windows, two Chromium profiles used a loopback Pion relay with a
20-second credential lifetime over UDP and then TCP. Both sent and
decoded audio beyond the initial expiry on the same connections.
The test observed changed credentials and the TURN indicator, then
dropped a group socket and checked a fresh muted join. An existing
allocation can survive credential expiry, so continued audio alone
does not prove that an allocation reauthenticated.

For Linux amd64, follow the dependency setup in
[relay CI](../.github/workflows/relay.yml), then run from the repo root

```bash
bash scripts/install-voice-lab.sh
bash deploy/coturn/test-relay.sh voice-udp
bash deploy/coturn/test-relay.sh voice-tcp
bash deploy/coturn/test-relay.sh voice-tls
```

The loopback coturn fixture uses a temporary browser home for TLS trust.
Repeat the checks on the intended network before a trial.

## Hetzner staging comparison

On 2026-12-20 (Atlantic time), the same Windows Chromium build ran the
ten synthetic participants with a local mesh, then sent the media to a
temporary Linux LiveKit 1.14.1 process on the two-vCPU staging VPS.
Signaling used a private SSH tunnel. All media on the SFU path went over
the public network using UDP. Local direct traffic stayed on one machine.
The difference in latency includes geography and network transit.
This experiment bypassed the Clarity app and measured the media paths.

| Metric | Local direct | Hetzner SFU |
| --- | ---: | ---: |
| Continuous Opus per sender, kbps | 32.41 | 32.39 |
| ICE upload per person, kbps | 470.4 | 48.1 |
| ICE download per person, kbps | 470.4 | 394.8 |
| Aggregate Chromium CPU in cores | 0.79 | 0.45 |
| Median pulse, ms | 57 | 197 |
| Setup, ms | 350 | 3,736 |
| Orderly rejoin, ms | 139 | 1,025 |
| Received packets | 45,674 | 45,018 |
| Reported lost packets | 0 | 0 |
| Mean of final stream jitter readings, ms | 0.70 | 0.73 |
| TURN candidate pairs | 0 | 0 |

All 90 tracks carried audio, 72 remained after departure and 90 returned
after rejoin. The relay averaged 0.115 CPU cores over the sample with
131 MiB peak RSS up to the second reading. Whole-host outbound traffic
averaged 5.49 Mbps, about 2.47 decimal GB per hour if sustained. This
includes protocol overhead and unrelated host traffic. The staging stack
remained running and ready. No paid resource was added. Actual monthly
cost depends on the host plan, included traffic and usage.

### Redundancy and operating cost

With the browser app's redundant audio and discontinuous transmission
settings enabled, all ten senders negotiated RED alongside Opus. The
continuous tones leave no silence for DTX to suppress. Chromium reported
Opus, and RTP rose to 66.80 kbps per publisher. The ten-peer sample
measured 82.45 kbps up and 704.52 kbps down per person at the ICE layer.
All 90 tracks were audible. There were 45,023 received packets, zero
reported losses, 0.24 ms mean final jitter, 197 ms median pulse delay,
3,703 ms setup and 1,055 ms orderly rejoin. The browser used 0.50 cores
and the SFU used 0.136 cores with 134 MiB peak RSS at the second sample.

Whole-host egress was 8.59 Mbps, equivalent to 3.86 decimal GB per hour.
At two hours per day for 30 days that would be approximately 232 GB.
This is a planning example, excluding screen shares, TURN and backups.
It does not establish a monthly invoice, peak capacity or performance
with actual microphones. No test process or lab listeners remained.
Readiness passed and all five existing containers retained their uptime.

The earlier local result and these two runs support a single upstream
per speaker. Before a friend trial, measure conversational delay between
separate physical clients, loss and forced TURN, abrupt reconnects,
and the effect of gaming and screen sharing. One short, loss-free
sample cannot establish the benefit of redundancy during packet loss.

### Reproduce with an approved temporary staging host

Use an x86-64 Linux SSH host with a user systemd manager, Python 3.11+,
curl, an eth0 interface, an assigned public IPv4 address and a free,
reachable UDP port. Reserve a dedicated port for repeat tests. The test
does not change the firewall. Check for other users of the port first.
Set `VOICE_LAB_HOST` to the SSH alias, `VOICE_LAB_IP` to the IPv4 address
and `VOICE_LAB_PORT` to the UDP port. From `web/`, run
`node scripts/voice-benchmark.mjs --ssh-lab`. Add `--sfu-only --red` to
measure the browser app's redundancy settings. The helper verifies
the Linux archive digest and caps the transient unit at one CPU,
512 MiB and three minutes. Its private directory, process and listeners
should be gone after exit. Check the host after interrupted runs.

## Native speech detection

Each incoming microphone sends a bounded copy of post-volume audio to a
local Earshot detector after the receiver decides when to play or drop it.
The meter waits for the same clock and cannot delay the playback branch.
Two consecutive 16 ms frames at 16 kHz mono must peak above 128 in signed
16-bit samples and score at least 0.95, or 0.75 with a crest factor over
2.5. Reports can refresh after 80 ms. The ring lasts 200 ms from the
latest report. Detection has no effect on transmitted or received audio.

Run `cargo test --locked -p clarity-media --lib the_speaker_highlight`
for the delayed Opus playout and discard regression.

Run `cargo test --locked -p clarity-media --lib voice_speech` for the
frame tests. To check the complete Opus path, set
`CLARITY_TEST_SPEECH_WAV` to the absolute path of a local 5 to 10 second
synthesized speech WAV and run the following from the repository root.

```sh
cargo test --locked -p clarity-media --lib speech_survives_opus -- --ignored --nocapture
```

The Windows run used 16 kHz, mono, signed 16-bit speech from the local
system synthesizer. The test repeats the same file with gain set to
zero. It exercises the production decoder and detector, discarding all
output. The test does not need a microphone, speakers or a voice server.

## Mixed voice, screen and chat endurance

Install Chromium and the verified LiveKit server above. From the repository
root, build the web assets before compiling the server that embeds them.

```sh
(cd web && pnpm build)
cargo build --locked --release -p clarity-server
cd web
CLARITY_VOICE_SOAK_SECONDS=28800 node scripts/test-voice.mjs
node scripts/report-voice-soak.mjs ../target/voice-lab/mixed-RUNID/samples.jsonl
```

Replace the directory name with the one printed at startup. For a quick
check use 30 seconds and pass 30 as the report's second argument. In
PowerShell set the duration with
`$env:CLARITY_VOICE_SOAK_SECONDS='28800'` before invoking Node.
Keep the machine awake. Ports 3190, 17980 and 17982 are local to this run.
Each run uses a private copy of the executable, a fresh test database
and synthetic identities. Remove the run directory after retaining
the aggregate log and stopping the processes. Keep database files private.

Ten Chromium profiles send synthetic microphone audio. One viewer watches
two 1080p canvas shares with one display tone. A different pair exchanges
chat probes every five minutes. The run checks cumulative audio energy on
all 91 inbound tracks, live capture, video frame progress, resolution,
unchanged peer connection counts and scheduling gaps once per minute.
Short runs under five minutes sample every ten seconds and send every
twenty. The ordinary quality test exercises manual layer switching separately.

Require both a passing Playwright exit and a successful report. The report
checks coverage and excludes setup from packet and freeze deltas. Examine
the freeze, loss, concealment and message latency distributions separately.
Short interruptions can fall between samples. Jitter and round-trip time
are sampled maxima across receivers. Chat lag includes browser polling
and test observation. Inbound payload excludes protocol overhead.
Windows records aggregate process counters. Chromium process churn can
affect CPU and memory deltas. Other platforms only sample browser CPU.
These loopback measurements cannot establish gaming performance, WAN
quality, subjective speech quality or VPS capacity.

### Remote browser lab setup

Use only a disposable Linux [voice project](DEPLOYMENT.md#optional-group-voice)
with a fresh database, synthetic users and embedded web assets. Generate
a disposable group creator on the browser machine from `web/` in Bash.

```bash
export CLARITY_TEST_GROUP_KEY=$(node -e 'console.log(JSON.stringify(require("node:crypto").generateKeyPairSync("ed25519").privateKey.export({format:"jwk"})))')
node -e 'console.log(Buffer.from(JSON.parse(process.env.CLARITY_TEST_GROUP_KEY).x,"base64url").toString("base64"))'
```

Only the printed public key goes to the lab as `GROUPS_CREATOR_KEY`.
Use development mode, a shared command allowance of 600 and
`http://127.0.0.1:3187` for the public URL and allowed origin. Publish
the app only on host loopback port 3187, forward it over SSH to local
port 3187 and keep the advertised media UDP port reachable. Never use
the credentials of a real group. Check that the embedded app serves
`/onboarding` over the tunnel before opening any browser profiles.

### Remote screen quality

Use the [remote browser lab setup](#remote-browser-lab-setup) above.
Set `VOICE_MEDIA_IP` in the browser shell to the same IPv4 address as
the disposable relay. Run each case with a fresh database and keys.

```bash
CLARITY_VOICE_REMOTE_IP="${VOICE_MEDIA_IP:?Set the disposable relay IPv4}" \
  CLARITY_VOICE_TEN=1 CLARITY_VOICE_QUALITY=1 node scripts/test-voice.mjs
```

This checks repeated manual switches. For the separate [congestion and
route loss check](#constrained-viewer), add `CLARITY_VOICE_LINK=1` to
the command. The viewer proxy connects outbound to the named IPv4 on
UDP 17882. Its browser-facing sockets listen on loopback only. The
other profiles send media directly to the remote relay. Only the app's
HTTP and WebSocket traffic goes through the SSH tunnel. Remove the
temporary project and tunnel and unset `CLARITY_TEST_GROUP_KEY` after
each run.

### Remote mixed media check

Use the [remote browser lab setup](#remote-browser-lab-setup) above.
In the same browser-side shell run

```bash
CLARITY_SOAK_REMOTE=1 CLARITY_VOICE_SOAK_SECONDS=120 node scripts/test-voice.mjs
unset CLARITY_TEST_GROUP_KEY
node scripts/report-voice-soak.mjs ../target/voice-lab/mixed-RUNID/samples.jsonl 120 --remote
```

The remote mode skips local servers and reports browser CPU only.
Measure server resources separately. Sample the app network namespace's
`/sys/class/net/eth0/statistics/{tx_bytes,rx_bytes}` every second from a
read-only helper with the same network namespace. Use synchronized UTC
clocks and select an interval wholly inside the two-share window.
Remove the disposable project, keys and tunnel after testing.

During the [Helsinki measurement](CAPACITY.md#private-group-traffic-and-cost)
all 13 samples had 91 active audio paths and two playing 1080p streams.
Text and motion medians were 10.0 and 30.0 fps. Initial normalized glyph
fidelity was 0.935. Aggregate inbound RTP was 7.03 Mbps. Receivers
counted 559,736 packets received and 54 lost. Audio concealment affected
1,795,014 of 524,203,680 samples (0.34%). Maximum sampled jitter was
37 ms and RTT peaked at 313 ms (median 123 ms). There were three freezes
totaling 1.057 seconds after setup, plus a 2.34-second startup freeze.
Seven messages arrived in 0.87–5.98 seconds (median 1.38). The run passed
the continuity checks despite the interruption. Test real gaming content,
more viewers and separate networks before extrapolating.

A separate 30-second run using the remote runner and fresh lab database
passed all four samples. It recorded 140,113 received packets, zero
reported losses, zero video freezes and two delivered messages. Audio
concealment still affected 513,382 of 131,150,880 samples (0.39%).
Both runs used synthetic audio, so listening tests remain necessary.
