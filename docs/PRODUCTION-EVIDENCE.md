# Production verification history

See [production readiness](PRODUCTION-READINESS.md) for the current decision and remaining work.
Results describe the builds and environments tested at the time. Later entries may supersede earlier observations.

Guest rooms use in-memory signaling and end on server restart. Guest
screen-sharing measurements do not establish capacity for persistent
groups, voice or combined traffic. Local tests used synthetic content.

## Identity, groups and channels

- [x] Phase 1 increment. Authenticated [group management](GROUPS.md),
  SQLite WAL, bounded requests, key pinning, roles, channels and single-use
  invitations. Windows tests covered restart, simultaneous redemption,
  expiry, revocation, ownership changes, bans and guest compatibility.
  Two Chromium profiles exercised create, invite, join, reload and ban.
  The native client redeemed an invitation against a real local server.
- [x] Phase 1 linked group identities and desktop management. Tested
  migration from schema 1, persistence and revocation across restart,
  two Chromium profiles and a native client. A revoked key loses access
  on its next request. Presence and contacts still use local identities.
- [x] Group recovery. Schema 3 stores a one-time digest. Tests cover
  replacement, replay, restart, lost replies and old controller denial.
  Three Chromium profiles exercised replacement and reload. Recovery
  excludes local contacts, presence and guest signing keys.
- [x] Schema 4 personal blocks. Real presence sockets lost visibility in
  both directions. Blocks survived group deletion and restart. Unblocking
  restored mutual visibility without a new subscription.
- [x] Schema 5 opt-in member availability. Chromium exercised opt-in,
  visibility from another profile and suppression after blocking. Unit
  tests cover multiple sockets, grant revocation and group isolation.
- [x] Local Windows verification for the roster milestone. All 454
  non-ignored Rust workspace tests passed including TLS and capture.
  Ten were ignored. Formatting, workspace Clippy, 312 web tests, lint,
  types, the production frontend build and three Chromium flows passed.
- [x] Schema 6 opt-in voice channel lists on desktop and web. Windows tests
  verified migration from online-only consent, exact signer and group,
  revocation, unclaimed grants, account and signer blocks in both directions,
  desktop refresh and stale replies. Two Chromium profiles checked visibility
  before joining, opt-in and withdrawal.
- [x] Live group rosters. Two Chromium profiles verified opt-in, departure,
  rejoin and withdrawal without manual refresh. Scripted native WebSockets
  exercised idle and in-flight updates. A linked native client received a
  block change and policy close on revocation from the local server.
  Desktop view transitions were unit tested. Interactive desktop and staging
  checks remain open. One browser recovery run timed out during edits.
  All seven enabled Chromium scenarios passed on a clean rerun.
- [x] Joined channel activity. Two Chromium profiles checked muted,
  speaking and deafen transitions. Native unit tests checked mute,
  playback volume and speech expiry. The Windows native peer initially
  stopped decoding after a browser mute cycle. Reusing the publication
  with a fresh input restored decoded samples after unmute in the local
  LiveKit lab. The final cross-client run verified silence during browser
  mute and a visible mute label after native key release. All seven enabled
  browser scenarios passed with the repeatable WAV input. Windows ran
  180 client and desktop tests with two ignored, plus 371 web tests.
  Workspace Clippy, Linux desktop cross-check, frontend lint, types and
  production build passed. Interactive hardware and Linux runtime checks
  remain open.
- [x] Desktop Groups sidebar with conversation shortcuts, unread counts,
  visible members and voice rosters. Headless tests cover navigation,
  draft preservation, blocked members and sharing or pause labels.
- [x] Browser Groups sidebar. Seven Chromium scenarios passed, including
  draft preservation, DM consent, unread mentions, blocking and loss of
  access. A separate two-profile loopback LiveKit run with synthetic audio
  verified muted and speaking labels. The web suite passed 419 tests,
  including simulated sharing and pause updates. Lint, types and the
  production bundle checks passed.

## Group voice

- [x] Phase 2 [local ten-peer comparison](VOICE-LAB.md). One upstream
  per speaker reduced measured ICE upload from 470 to 48 kbps per person.
- [x] Opt-in [browser voice](VOICE-LAB.md#opt-in-clarity-integration).
  Ten isolated Chromium profiles on Windows joined muted and published
  synthetic microphone audio through Clarity and a loopback LiveKit server.
  All ten received audio and saw nine peers. After the first left, all
  nine remaining profiles saw eight peers and received more audio.
  A separate two-profile run checked deafen, push-to-talk release on blur,
  and stopping capture on ban. Server tests exercise replay, device
  revocation, blocks, text channel denial and bans. The microphone
  level test produced no incoming audio at the listener. Switching
  channels stopped the active input and required a new unmute.
- [x] Voice milestone on Windows. The workspace passed 459 Rust tests
  with ten ignored. The web suite passed 354 tests, lint, types, the
  production build and six Chromium scenarios. Workspace Clippy passed.
  The final voice availability flag was checked separately with focused
  tests. The Linux voice CI step still needs a hosted run.
- [x] [Hetzner staging](VOICE-LAB.md#hetzner-staging-comparison) with
  ten synthetic peers over UDP. With browser redundancy enabled, the SFU
  used 0.136 cores and the whole host sent 8.59 Mbps. The median synthetic
  pulse took 197 ms. The isolated server was removed and readiness verified.
- [x] Browser voice recovery on Windows. Two Chromium profiles exercised
  independent group and media socket interruptions. Fresh connections
  kept the microphone closed, restored deafen and push-to-talk mode and
  carried audio again after unmute. Leave cancelled a pending retry.
  Tests covered late grants after wake and policy eviction. A real group
  WebSocket timed out despite stale pongs and a separate test held the
  SQLite write lock across the heartbeat deadline. The server suite
  passed 79 tests with one ignored. All 361 frontend tests, lint,
  type checks, production build, Rust formatting and server Clippy passed.
- [x] [Browser voice TURN](VOICE-LAB.md#browser-voice-over-turn) on
  Windows loopback. Two Chromium profiles verified audio over Pion UDP
  and TCP, credential updates, continued audio after expiry and a muted
  rejoin. All 368 web tests passed, along with lint, types, production
  build and 115 server and protocol tests (one ignored). The ten-person
  and switch scenarios failed during concurrent web work. Two isolated
  reruns passed all seven standard Chromium scenarios. Linux coturn
  and trusted TLS still need a voice run.
- [x] Persistent desktop Groups connection. Nine client integration
  tests and nine desktop group tests passed on Windows. They cover idle
  pings, revoked authority on a reused socket, stale replies and leaving
  during a pending command.
- [x] [Native voice interoperability](VOICE-LAB.md#native-interoperability).
  Windows Chromium and GStreamer exchanged synthetic audio through the
  local SFU. Tested late unmute, local mute, microphone mute, deafen,
  restoration and eviction. Desktop controls have transition tests.
  Local verification passed 477 workspace tests (ten ignored), 368 web
  tests, workspace Clippy, formatting, lint, types and production build.
  Seven browser scenarios and one native interoperability scenario passed
  on separate fresh servers. Combining them hit the default 60 Groups
  connections per IP per minute from loopback. The limit remains unchanged.
- [x] Native voice recovery on Windows loopback. The Chromium and native
  peer lab dropped both native signaling sockets twice. Reauthorization
  preserved local mute and deafen, left the microphone closed, allowed
  fresh unmute and ended on a ban. Unit tests cover bounded backoff,
  cancellation, stale commands and late ICE. Socket tests cover idle and
  in-flight policy closes.
- [x] Desktop voice channel switching. Windows Chromium and the native
  GStreamer peer switched twice via LiveKit on both direct and forced
  TCP TURN paths. Chromium observed departure and rejoin. Native deafen survived the first switch and Chromium measured
  silence on the second until explicit unmute. Tests also cover switching
  during pending states, stale microphone permissions and conflicting
  seats. Desktop GUI interaction with physical devices remains open.
- [x] Native voice over TURN on Windows loopback. Separate UDP-only and
  TCP-only Pion runs passed with Chromium, LiveKit and a GStreamer peer.
  Each verified subscriber and publisher relay candidates, synthetic
  audio after credential expiry, two reconnects and removal by ban.
  Linux coturn CI, native TLS and real network changes remain open.
- [x] [Desktop push-to-talk](NATIVE-GROUPS.md#voice). On Windows the
  registration test reserved F8, detected a conflict and reserved it
  again after drop. Tests covered hidden frames, blur and held keys.
  The native peer test verified remote silence after release and
  rejected stale presses. Additional egui event tests reproduced and
  fixed a press during a dialog becoming live on refocus. They also
  covered release and repress in one frame with and without focus loss.
  These tests used synthetic UI events. Physical keyboard testing remains open.
- [x] Linux GlobalShortcuts. The [private bus test](TESTING.md#desktop-acceptance)
  ran seven times in a disposable Debian container on Hetzner. The native
  driver handled denial and a simulated F9 grant while unfocused. Key-up,
  binding changes, session closure and service loss retired held presses
  without further UI polling. Unit tests also covered early release,
  duplicate activation, focus loss and timeout. This uses a simulated
  service and no physical keyboard or microphone.
- [x] Linux native suites on 2026-12-21. In the isolated Debian 13
  container with Rust 1.96 and GStreamer 1.26.2, 133 desktop, 97 client
  and 128 media tests passed. Ten opt-in tests were excluded by default.
  Separate runs covered both desktop tests and synthesized speech through
  Opus. The receiver reported speech 16 times with gain and zero times
  after local mute. Seven opt-in media or client tests remain outside
  these results.
- [x] Chromium touch simulation on Windows reproduced a live synthetic
  microphone after focus moved to a text field during a V hold. After
  the fix, focus transfer, a key-up consumed by a control, Space release
  on the talk button and touch cancellation with V held all left zero
  live microphone tracks. Modified and composing key presses were
  covered by component tests.
- [x] Desktop per-person audio activity. The local Chromium and native
  test matched decoded samples to a current peer, stopped reporting
  after local mute and resumed after restore. Unit tests covered expiry
  and participant replacement. Raw audio checks remain in the test peer.
- [x] Desktop speaking indicators use per-track voice detection. Windows
  synthetic speech passed through Opus and triggered 12 reports at unity
  gain and none on mute. The detector rejected silence, a 440 Hz tone and
  seeded white noise in the unit test. See [voice lab](VOICE-LAB.md#native-speech-detection).
- [x] Desktop input and output selection before joining and a local
  microphone test. Windows enumerated two inputs and three outputs.
  All IDs round-tripped in NULL state without opening devices. Synthetic
  tests checked the meter, cancellation and timeout. The local native
  peer and Chromium exchanged voice with synthetic devices.
- [x] Optional desktop noise suppression and automatic microphone gain.
  Windows GStreamer 1.28.9, synthetic 48 kHz mono PCM, four seconds per
  signal. Over the last second, white-noise RMS fell from 1513 to 364
  with suppression. Quiet sine RMS rose from 231 to 771 with gain control
  (signed 16-bit units). The processed native peer passed the local
  Chromium audio, mute, deafen, push-to-talk and removal checks.
- [x] Optional desktop echo cancellation. On Windows the [voice lab](VOICE-LAB.md#native-interoperability)
  verified processed Chromium interoperability and post-mix mute.
  A mixer test detected all ten synthetic input frequencies in one
  10 ms output frame and verified that removal released every mixer pad.
  A separate synthetic 40 ms reflection test reduced echo RMS from
  2373.9 to 123.0. Subsequent independent local noise measured 4534.7
  after processing versus 4716.5 before. These are synthetic PCM levels.
- [x] [Native Opus rate under loss](VOICE-LAB.md#native-opus-rate-under-loss).
  Windows GStreamer loopback reduced the encoder target from 32 to
  16 kbps during 20% synthetic RTP loss and returned to 32 kbps after
  delivery recovered. Encoded payload rose from 12.2 to 26.3 kbps.
  Speech quality under gaming load and SFU loss remains unmeasured.
- [x] Windows named device checks. With no capture, two inputs and three
  outputs round-tripped through GStreamer. Two initial scans took 6.10 and
  6.37 s. Six subsequent checks took 115 to 122 ms each. Simulated removal and stalled
  scans retired the call. Synthetic GStreamer capture errors closed gain
  before error delivery with and without the shared echo pipeline. A late
  open could not restore gain. See [desktop routing](NATIVE-GROUPS.md#voice).
- [x] Phase 2. Three Windows loopback [relay process restarts](VOICE-LAB.md#relay-process-restart)
  with two Chromium profiles stopped both synthetic microphone tracks
  and cleared connected indicators in 14–16 ms. Both profiles rejoined
  muted in 3,965–3,991 ms including a deliberate three-second hold.
  Group sockets stayed open. No fresh capture occurred before manual
  unmute. Both unmute actions and detection of rising received audio
  energy in both directions took another 442–460 ms.
- [x] Phase 2. Three Windows loopback [mixed relay restarts](VOICE-LAB.md#relay-process-restart)
  paired Chromium with the native GStreamer peer. Browser capture stopped
  and native recovery was observed within 879 ms. Both rejoined muted
  in 6,903–6,912 ms including the three-second hold. The native peer
  received audio while muted and Chromium reported zero incoming energy
  before native unmute. The two unmute actions and audio checks took
  877–891 ms. These timings include polling and use synthetic devices.
- [x] Three Windows Chromium [failed eviction drills](VOICE-LAB.md#failed-participant-removal)
  kept media available during HTTP 503 control failures. From the Ban
  click, the removed browser showed lost access and stopped capture
  within 41–43 ms. The owner's microphone stopped after 1,118–1,241 ms.
  The owner rejoined muted and a new listener heard synthetic audio after
  unmute. A server test stalled removal RPCs and checked that admission
  closed during cleanup and the next grant used a fresh room. These
  checks do not guarantee immediate removal of a modified relay client.
- [x] Windows Chromium touch test with a synthetic microphone and local
  relay. Removing all audio inputs from the browser's reported device
  list stopped capture. Selecting **System default** kept capture off
  until explicit unmute. Unit tests covered delayed scans, matching
  input and output IDs, and missing microphone and speaker selections.
- [x] Windows Chromium [touch check](VOICE-LAB.md) with simultaneous
  microphone and screen audio. After a simulated browser rejection,
  one audio element remained playing. Explicit retry restored both
  with zero additional play calls on the healthy element. This measures
  browser playback state, not sound at the physical speakers.
- [x] Two consecutive local ten-profile Chromium runs passed the simulated
  speaker loss check. Nine voice elements and one screen audio element
  disconnected on device loss and reconnected to the same output ID on
  return. The 440 Hz screen tone decoded again. The viewer retained one
  active microphone with a visible warning. An earlier run timed out
  on screen statistics during frontend edits after passing the audio check.
- [x] [Native endpoint discovery and route checks](VOICE-LAB.md#named-audio-device-recovery).
  Windows enumerated two inputs and three outputs and applied their IDs
  with all elements in NULL. Three named route checks took 118–122 ms.
  An isolated Debian Bookworm PulseAudio 16.1 server exposed one virtual
  input and one output to Clarity. The output monitor stayed out of the
  microphone picker. Removing a second, selected input or output ended
  the simulated call despite an available default. Both stale selections
  blocked rejoin until the endpoint returned.
- [x] Linux virtual playback on GStreamer 1.22 and PulseAudio 16.1.
  The original direct speaker queue dropped decoded audio while waiting
  for the playback clock and failed the [sustained output check](VOICE-LAB.md#named-audio-device-recovery)
  after unmute. Keeping the 80 ms queue bounded and letting the speaker
  pace decoding restored continuous output. Direct playback and the echo
  reference mixer passed the gate, mute, deafen and restore checks with
  a silent default speaker. Both used local WebRTC and synthetic input.
- [x] Phase 2. Desktop Groups checks voice access on roster pushes and
  replies, including during a pending refresh and while showing an invite.
  A scripted socket test reproduced the missed push before the fix and
  now checks delivery before the delayed reply. Desktop unit tests cover
  destination loss, late connection events and clearing a removed invite.
  These tests did not measure physical microphone shutdown latency.
- [x] Phase 2. Browser voice now stops on a roster revocation even with
  a Groups request in flight. Route tests reproduced a delayed capture
  stop, a late grant starting media after channel restoration, a retry
  after voice was disabled and a queued leave stuck on recovery loss.
  In the [loopback lab](VOICE-LAB.md#opt-in-clarity-integration), a
  simulated roster loss stopped the synthetic microphone before the
  delayed refresh returned. Exactly one leave followed. The actual ban,
  ten-profile call, relay restart, eviction outage, browser and native
  recovery and linked-reader restart tests passed. Browser TURN tests
  passed over local Pion UDP and TCP with 20-second credentials.
  TLS and physical networks were outside this run. The DM reload test
  hit HTTP 429 after other profiles used the same loopback address.
  Running it on a fresh server passed without changing rate limits.
- [x] Phase 2. Native audio tests reproduced a stale loss signal after
  unmute. Mute, deafen and route removal now require a fresh baseline.
  A departing participant loses microphone and display audio routes
  together with their gain, preventing a temporary return to full
  volume. Tests checked the remaining listener's gain and loss tracking.
  Windows enumerated two inputs and three outputs without capture.
  Three repeat route checks took 118–133 ms after 6.29 s initial discovery.
- A Windows native peer crashed during a [live channel switch](VOICE-LAB.md#repeating-native-voice-switches).
  No faulting module was available. The single-switch retry and expanded
  three-switch call passed. Three further Windows runs on GStreamer
  1.28.9 passed all nine live switches each, twice with a local exception
  logger and once with the ordinary synthetic peer. Six isolated runs
  released all 120 echo pipelines. The Windows CI test also passed
  locally with 20 more pipelines alternating echo alone and additional
  noise suppression and automatic gain. None reproduced the crash.

### Windows release peer

The optimized synthetic Windows peer completed nine live channel
switches with Chromium and exited cleanly after removal. The browser
used synthetic capture and a local relay. This run used the new exit
drain before the change to serialize shared echo pipeline teardown.

With teardown serialized, the isolated test released all 20 pipelines
across both shutdown orders. The Windows media suite passed 149 tests
with nine ignored. The release desktop and CLI built, and the CLI
decoded the offline Opus/RTP tone.

Two fresh [release peer runs](VOICE-LAB.md#repeating-native-voice-switches)
failed at different stages.

- The first timed out after 18 seconds waiting for a fresh red video
  frame after the browser resumed sharing. It never reached the switches.
- The second reached the second live switch, back to Study. After the
  browser rejoined, the peer exited with code 3221225477 (`0xC0000005`).
  No faulting module or crash dump was available. Serializing echo
  teardown was insufficient to prevent the access violation.

Two subsequent runs with a local exception logger each passed all nine
switches and exited cleanly. Neither produced a fault trace.

The native screen decoder now retries a missed startup keyframe while
RTP continues to arrive. All nine Windows screen receiver tests passed,
including a live VP8 test that discarded the first encoded frame and
suppressed the first 800 ms of upstream keyframe requests. A later
request reached the upstream pad and a fresh red frame decoded.

The rebuilt optimized peer without the logger passed a fresh Chromium
run. After resume the test observed the watching state, a decoded red
frame and display audio. All nine live switches, removal and clean exit
passed. The earlier timeout did not identify which packets arrived, so
this run does not establish its cause or rule out the intermittent crash.

The [focused switch test](VOICE-LAB.md#repeating-native-voice-switches)
reproduced the access violation on the first move to Study in 3.3 seconds
without prior sharing or recovery. A local exception logger recorded
`gstsctp.dll+0x1200e` with three more SCTP frames followed by
`gstwebrtc.dll` on Windows GStreamer 1.28.9. Waiting for all background
media cleanup passed nine moves in 59.2 seconds but also delayed calls
behind unrelated work.

The first fix waited only for the previous subscriber in the same call
to shut down before negotiating its replacement. A regression test
blocked pipeline shutdown and verified that dropping the worker's
receiver did not release the subscription early. The Windows client and
receiver suites passed 35 and 29 tests respectively, with three ignored.

The optimized synthetic peer passed six fresh nine-switch runs with
the change. One focused run used the logger. The ordinary binary passed
three focused runs (26.9–27.1 seconds each), the full Chromium call with
screen resume and recovery, and a local run with CI settings and a debug
app server. All 54 moves required explicit unmute and restored audio in
both directions. All six processes exited cleanly after removal. The
nightly workflow now runs the focused test without retries. These local
results do not cover hosted CI, installed devices or a fresh call
started immediately after leaving.

#### Immediate rejoin

Extending the lab to drop the call and immediately rejoin Lounge
reproduced a separate failure. The first attempt ended with
`voice transport unavailable` before connecting. No access violation
was logged. A fresh join now uses the same shutdown wait as switching,
including after hiding Groups. The wait happens before requesting a new
seat. No audio settings, participant data or credentials are stored in
the weak reference used for that wait.

An instrumented optimized run passed one immediate rejoin and nine
switches. Two ordinary release runs each passed three immediate rejoins
and nine switches in 32.9 and 33.1 seconds. The browser stayed connected
throughout each rejoin. The native peer received audio while muted,
browser inbound audio energy stayed flat for 500 ms and increased only
after explicit unmute. The native process exited cleanly after removal
in both runs. A separate full Chromium run also passed screen resume,
signaling recovery, nine switches and removal with the ordinary release
peer. These tests used synthetic audio on loopback.

The Windows client voice tests passed 36 cases and the desktop Groups
suite passed 102, with three ignored across the two suites. The release
desktop and CLI built and the offline Opus/RTP check passed.

#### Screen resume

The [repeated resume lab](VOICE-LAB.md#repeating-browser-screen-resumes)
reproduced an 18-second Text timeout on the sixth resume. Two diagnostic
runs then passed 32 cycles. In a longer run Text failed on the second
resume. Chromium sent 256 frames and both capture tracks were enabled.
The Windows viewer reported Watching and received microphone and display
audio. Native video samples showed 47–131 kbps and zero decoded frames.

The native viewer now advertises picture loss indication (PLI) feedback.
It uses the current RTP packet's source identifier and payload type on
each startup keyframe request. The receiver tests verify those fields
across a source change, including masking the RTP marker bit. All nine
screen receiver tests passed.

With the change, the optimized Windows peer and Chromium passed 24 Text
and 24 Motion resumes on a local relay with synthetic 1920×1080 sources.
The checks confirmed the changed color, watching state and both kinds
of audio in 372–916 ms for Text and 371–898 ms for Motion, including
polling. Each cycle also required another matching frame and display
sound. Both runs released capture tracks and exited cleanly. These
results did not hold in the next run with local CI settings. Motion
stalled on resume three despite 916 outbound frames, 763–901 kbps at
the receiver and working audio. No video frame decoded in 18 seconds.

Replacing the decoder alone after two consecutive intervals of traffic
without a first frame failed on Text resume 13 with 271 outbound frames.
The first subscription fix dropped the affected video for one feedback
interval and restored it with its selected layer. This happened once per
watch or resume. Tests cover continued display audio and a second video,
restoring the bandwidth cap and cancelling the return on pause.

That version passed 24 Text and 24 Motion resumes in a local CI-style run with
the optimized Windows peer and 1080p synthetic browser sources. Of 48
first checks, 45 completed within one second. The remaining checks took
1.914, 5.931 and 6.955 seconds including polling. Each resume produced
two matching frames and display audio without a voice reconnect.
The lab did not count subscription refreshes, so the timings alone
cannot identify which resumes used recovery. Hosted Windows CI and
installed viewers on independent networks remain unverified.

Moving the video resubscription to an independent 500 ms timer reduced
the wait after detecting a stall. The lab recorded a refresh on Text
resume 9 and Motion resume 8, verified after 4.935 and 5.952 seconds
respectively. Text resume 23 still timed out after 18 seconds with
268 frames sent, incoming video traffic and working audio.

The viewer now allows one final two-second refresh only after two more
samples show traffic without a decoded frame. Unit tests cover separate
deadlines for two screens, cancellation on pause or replacement, and
the two-attempt limit. The first local run passed all 48 resumes without
triggering either refresh.

After rebuilding the optimized Windows peer, Chromium passed another
24 Text and 24 Motion resumes on the local relay. Of 48 first checks,
45 finished within one second including polling. Text resume 5 took
5.931 seconds with one refresh and Text resume 16 took 10.972 seconds
with both attempts. Motion resume 16 took 1.902 seconds without a
refresh. These delays remain visible even when recovery succeeds.

### Browser recovery

- [x] Phase 2. [UDP path loss in a ten-profile browser call](VOICE-LAB.md#constrained-viewer).
  The viewer showed an interruption at 7.4 seconds, stopped capture by
  16.3 seconds and received nine voices muted by 17.3 seconds. Both
  screens decoded after reselection on replacement ports. A separate
  listener measured eight active microphones until explicit unmute
  restored nine. The group socket stayed up on this Windows loopback test.

## Persistent conversations

- [x] Manual desktop Groups refresh. A regression test reproduced the
  transition that discarded an open draft. The desktop suite now covers
  keeping the editor and scroll position, coalescing a refresh during
  send, changed messages at zero unread and retiring a pending read on
  access loss. A local server and two signed identities verified a
  linked reader saw the original post, edit and deletion at zero unread.
  Revocation closed the session and denied a new history request.
  Windows passed 164 desktop tests and 14 native presence tests.
  Five interactive desktop tests were excluded from this run.
- [x] Phase 3 increment. Schema 7 [channel messages](GROUPS.md#text-channels)
  use authenticated Groups requests. Windows server tests covered a restart
  while a member was offline, identical history for their primary and linked
  device, denial on both sockets after a ban, pagination, count retention,
  signer and account blocks, and retry deduplication while retained. Two
  Chromium profiles verified offline delivery, automatic reply refresh,
  plain-text rendering and closing the chat after removal. The desktop
  transitions passed unit tests. Interactive desktop chat is still unverified.
  Chromium and the native peer exchanged retained messages alongside voice.
  Two combined lab runs stalled before the tenth caller joined. The harness
  now gives the ten-profile scenario a fresh server and connection budget.
  All eight enabled browser scenarios passed across the separate runs.
  Local Rust checks passed across client, protocol, server and desktop. Workspace Clippy, Linux desktop cross-check,
  375 web tests, frontend lint, types and the production build passed.
- [x] Phase 3 read positions. Schema 8 tests covered upgrade from schema 7,
  linked devices, delayed updates, restart, blocks, retention, leaving
  and rejoining, and revoked access. Chromium verified offline unread
  counts, explicit read advancement in an unfocused document and one copy
  after dropping a committed acknowledgement and retrying on reconnect.
  The native interoperability lab exposed duplicate browser history lists
  after sending. Separate React keys fixed the regression and the lab passed.
  Desktop transitions passed on Windows. Linux desktop was cross-checked only.
  Manual retries after retention can post again. Both clients warn before retry.
- [x] Phase 3 offline chat and linked read positions. Three consecutive local
  [Chromium runs](TESTING.md#private-groups) used fresh databases and the
  Windows release server. Two linked profiles recovered both messages in
  order after an abrupt restart. Marking them read on one cleared the badge
  and stale divider on the other without losing its draft. The read position
  survived a second restart. Desktop coverage here is limited to unit tests.
- [x] Phase 3 and 5 [linked desktop chat](TESTING.md#desktop-acceptance)
  passed three consecutive runs on Windows. Two headless
  Windows egui contexts used separate signing keys, real Groups sockets
  and a disposable local server. Both received a third identity's post.
  Focusing the primary cleared the linked unread divider. Both views
  picked up the edit and deletion, preserving the linked draft. Pausing
  the primary moved alerts to the linked reader. Revoking that key
  closed its conversation. Resuming the primary with one unread post
  established a silent baseline. The next post reached the primary.
  This exercises alert requests in one process. Two installed clients,
  OS delivery, suppression and lock-screen privacy remain unverified.
- [x] Phase 3 and 5 [desktop alerts](NATIVE-GROUPS.md#conversation-notifications).
  Three extended Windows runs received one new alert while a read and
  a post left the unread badge at two. The database test exercised both
  changes in a single snapshot, the 100-post cap, deletion, mentions,
  muting and a block against the linked signer. Ordinary rosters omitted
  the alert revision. Older peers still depend on badge increases.
- [x] Phase 5 [delayed desktop handoff](TESTING.md#desktop-acceptance).
  At `68688b0` the standby worker received the handoff and a new post
  before the next desktop frame. Only the second snapshot survived and
  the first alert was lost. With a separate one-use handoff snapshot,
  the next frame requested exactly one alert in three consecutive
  Windows loopback runs. The test checks requests before OS delivery.
- [x] Phase 3 browser chat refresh. With polling disabled, five consecutive
  Chromium runs delivered two posts apiece in 0.87 to 1.39 seconds without
  losing the recipient's draft. The server refreshes the reading socket's
  projection after a read even if a new post keeps the count unchanged.
  Filtered and older views still depend on normal refresh.
- [x] Phase 3 browser catch-up. With polling and roster pushes suppressed,
  Refresh left a new message missing before the fix.
  The corrected client checks latest history after a requested snapshot
  or a push during a successful non-channel command. The isolated test
  passed three consecutive times with the draft intact. The combined
  push and refresh test passed alongside the other six non-voice group
  scenarios. All 414 web unit tests passed. This covers one
  cause of a missed update. The cause of the 5.98-second WAN observation
  remains unconfirmed.
- [x] Phase 3 channel edits and confirmed deletion. Schema 9 tests covered
  ownership, linked devices, restart, stale revisions, send ID reuse,
  device blocks, bans, retry after deletion and metadata pruning. Two
  Chromium profiles verified edits, deletion and draft preservation.
  The native test peer edited and deleted a post during a voice call and
  Chromium observed both changes. All eight enabled Groups scenarios and
  the separate native lab passed. Local checks passed 380 web tests and
  Rust tests across client, protocol, server and desktop.
  Workspace Clippy, Linux desktop cross-check, lint, types and build passed.
- [x] Phase 3 [direct messages](GROUPS.md#direct-messages). Schema 10
  tests covered consent, stale requests, quota release, outsider denial,
  recovery, device bans, restart, linked read positions, two-way blocks
  and continued device revocation with only hidden conversations.
  Chromium verified decline and re-request, acceptance, offline delivery
  and live chat removal on block. A native test peer requested a DM
  and exchanged private messages with Chromium during a voice call.
  Local checks passed 382 web tests and 359 Rust tests (five ignored,
  excluding the nested presenter subprocess from the pass count). Nine
  Chromium scenarios passed plus the native lab. Workspace Clippy, Linux
  desktop cross-check, lint, types and the production browser build passed.
  Interactive desktop verification remains open.
- [x] Phase 3 [mentions and notification preferences](GROUPS.md#mentions-and-notifications).
  Schema 11 tests covered linked settings, restart, duplicate tags, edits,
  deletion, retention, blocks and membership turnover. Chromium verified
  an offline mention, one summary entry without previews and muting with
  the unread badge preserved. The native peer and Chromium exchanged DM
  mentions during a call. These are in-app indicators only. Local checks
  passed 386 web tests, 366 Rust tests (five ignored), nine Chromium
  scenarios, the native lab, Clippy, Linux desktop cross-check, lint,
  types and production browser build.
- [x] Phase 3 [ending DMs](GROUPS.md#direct-messages). Schema 12 tests
  covered slot recovery, private read-only history after restart, erasure,
  fresh consent, blocks and device revocation. Legacy clients received
  compatible group lists. During a local voice call Chromium ended a DM
  and the native peer read and erased the archive. Nine Chromium scenarios
  passed, including a ten-profile call. Local checks passed
  388 web tests, 373 Rust tests (five ignored), workspace Clippy, Linux
  desktop cross-check, lint, types and the production browser build.
- [x] Phase 3 desktop chat refresh. A headless egui frame requested
  latest history immediately after a higher unread count arrived on a
  requested roster. Tests covered draft preservation, updates during a
  post, older pages, searches, archives and late replies after a visible
  block or removal. Windows passed 144 desktop tests, desktop Clippy
  and workspace formatting. The two interactive tests were skipped.
- [x] Phase 3. Chromium at 160% zoom reproduced an automatic read
  advance when the marker was below the visible screen but still in
  the layout viewport. After the fix, the marker remained unread on
  focus and cleared after zooming out. Unit tests covered keyboard-sized
  viewport changes and panning. A separate Windows release server test
  verified offline delivery and linked read positions across two restarts.
  A draft survived the other device marking the conversation read.
  Physical mobile keyboard testing remains open.
- [x] Phase 3. Chromium reproduced Latest messages leaving the reader
  830 pixels above the bottom. After the fix it reached the newest post
  from a scrolled history and from search without clearing a draft.
  In a second profile at 390 by 480, both a pushed message and a
  requested roster refresh preserved the reader's position and draft.
- [x] Phase 3. A headless desktop frame reproduced Latest leaving the
  chat at offset 42 with the tail at 580. After the fix a refresh and
  a pending request preserved 42, Latest and an acknowledged post reached
  580, and Older opened at zero. A failed search refresh retried the
  displayed filter and cursor without marking messages read.
- [x] Phase 3. Reproduced a premature desktop read update when the
  caption was visible but the download control was clipped. A headless
  egui regression test now verifies that the read position waits for
  the end of the reaction row and can advance after a tall preview
  scrolls the caption out of view.
- [x] Phase 3. A browser route test reproduced a delayed history reply
  reopening chat after a block. It now stays closed until an explicit
  open fetches fresh history. Transition tests cover initial loads,
  refreshes, send retries and loss of membership or channel access,
  including access restored before the response arrives.
- [x] Phase 3. Reproduced browser draft loss after a throttled roster
  refresh. A Chromium test injected a rate limit on the periodic history
  request after a confirmed post. History disappeared, the draft stayed
  editable and Retry history restored the post with the revised draft
  intact. The socket recorded exactly one post across the test.
- [x] Phase 3. Browser Refresh reloads latest history after an edit
  even when the unread count stays constant. Chromium reproduced the
  stale text with timer polling and pushes suppressed. Three runs after
  the fix showed the edit while preserving the draft and scroll position.

## Screen sharing in voice

- [x] Phase 4 browser [group sharing](GROUPS.md#share-a-screen-inside-a-call).
  Ten local Chromium profiles exchanged voice on LiveKit. One viewer
  decoded both synthetic screens and a 440 Hz display tone. Muting the
  screen sink preserved voice volume. A non-viewer received zero video
  bytes. The lab covered pause, resume, source change, unsubscribe,
  presenter departure and stop. Native microphone subscription and
  recovery passed the separate interoperability lab.
- [x] Phase 4 browser quality and diagnostics. In the [local voice lab](VOICE-LAB.md#opt-in-clarity-integration)
  one screen dropped from 1920 × 1080 to 960 × 540 and returned to full
  resolution. The second stayed full size at the comparison point. With
  ten profiles the foreground Motion sample presented 28.7 fps over three
  seconds. The Text crop scored 0.927. Synthetic counter tests cover
  microphone and video loss, stale samples and recovery.
- [x] Phase 4 [native screen viewing](NATIVE-GROUPS.md#watch-a-screen).
  The Windows interoperability lab decoded two simultaneous browser
  screens, changed sources and released one subscription while voice
  and the other screen continued. Tests covered independent texture
  uploads, placement, stale updates and subscription limits.
- [x] Native screen audio. The local Chromium and GStreamer lab verified
  independent mute, deafen with continued video, pause, replacement and
  unsubscribe using synthetic sound. The media, client and desktop suites
  passed 374 tests with 14 ignored. Workspace Clippy, the Linux desktop
  cross-check, browser type checking and test lint passed.
- [x] Native viewer quality and diagnostics. The [interoperability lab](VOICE-LAB.md#native-interoperability)
  verified independent layer changes from 640 × 360 to 320 × 180 and
  back, with the second screen at full size and both audio sources active.
  Tests covered RTP sequence wrap, reordering, gaps, microphone loss,
  automatic recovery and stale controls.
- [x] Native group video publishing. Chromium decoded synthetic Text and
  Motion shares through LiveKit. The first started after credential expiry
  with a silent sender. Pause, resume and removal kept the call connected.
  The second ran with microphone audio. Windows media, client and desktop
  suites passed 390 tests with 14 ignored. Linux desktop cross-check,
  workspace Clippy, browser type checking and test lint passed.
- [x] Opt-in application audio for desktop group shares. The native
  [interoperability lab](VOICE-LAB.md#native-interoperability) detected
  separate application and microphone tones through LiveKit and verified
  screen mute, pause, resume and stop. Windows process discovery offered
  the music fixture and excluded the simulated call. The Linux desktop
  target passed cross-compilation checks.
- [x] Native hardware H.264 group sharing and VP8 compatibility. On
  Windows with an RTX 5090, the [native lab](VOICE-LAB.md#native-interoperability)
  required hardware H.264 on Auto and verified decoded Chromium RTP
  codecs through H.264, VP8 and back to H.264 with voice and app audio.
  Native loopback decoded frames after an injected encoder startup
  failure and preserved voice after a live encoder error. Windows client,
  media and desktop suites passed 399 tests with 14 ignored. Workspace
  and Linux cross-target Clippy, web type checking and test lint passed.
- [x] Phase 4. Bound native group screen negotiation across switches.
  On Windows, twelve offers including a cancelled start retained at most
  two video and two audio sections. The local LiveKit and Chromium test
  decoded six native shares including H.264 to VP8 and back, repeated
  application audio and microphone isolation. It passed after the first
  TURN credential expired. See [the voice lab](VOICE-LAB.md).
- [x] Phase 4. Ten headless Chromium profiles on Windows with two
  synthetic 1080p shares and picture-in-picture required. The viewer
  checked manual exit and automatic closure on presenter departure,
  continued playback of the other share and voice. The final run
  measured 0.925 glyph fidelity and 28 fps. This exercises the browser
  API and page controls, leaving OS window interaction unverified.
- [x] Phase 4. The interactive Windows gallery test found a visible
  native pop-out, posted a close request and confirmed both synthetic
  screens consumed new frames inline with the same distinct textures.
  It starts with the window selected and bypasses the network.
- [x] Phase 4. [Windows group picker](VOICE-LAB.md#native-interoperability)
  with real WASAPI playback processes and a dedicated captured window.
  Two local runs measured the excluded tone at least 54 dB below the
  selected application before pause and after resume. Chromium verified
  independent microphone and screen audio through LiveKit. The picker
  used simulated pointer input and the microphone was synthetic.
- [x] Phase 4. [Constrained viewer](VOICE-LAB.md#constrained-viewer)
  with ten local Chromium profiles and two 1080p shares. The original
  half-size text fallback scored about 0.08. With the new lower frame
  rate, Text stayed at 1080p and scored 0.932 to 0.937 during twelve
  seconds at 1.2 Mbps. All nine microphones advanced in every two-second
  interval. Peak microphone jitter was 8 ms and the highest concealed
  sample fraction was 3.8% in one interval. Motion fell to 540p, stalled
  for one interval and then reached 15 fps. Both streams were back at
  1080p with motion above 20 fps 26.2 seconds after the cap lifted.
  The text stream was still updating at about 5 fps at that point.
- [x] Phase 4. [Motion stall investigation](VOICE-LAB.md#constrained-viewer).
  The receiver recorded burst loss and a 3.05-second freeze across
  intervals while already on the low layer. All nine microphones
  advanced and the recovery check passed 24.3 seconds after uncapping.
  Separate viewer regressions reproduced stale loss history on rewatch
  and track replacement. History now follows the subscription and track.
- [x] Phase 4. The [native pop-out check](TESTING.md#desktop-acceptance)
  passed four times on private Xvfb displays in Debian with Rust 1.96.
  The X11 client found its mapped viewport, requested a window-manager
  close and observed both original textures consuming new frames inline.
  Both Windows opt-in tests passed again, including the F8 conflict check.
- [x] Phase 4. [Browser layer switching](VOICE-LAB.md#constrained-viewer).
  With the HD motion hint and both fallback budgets, three ten-profile
  Chromium calls on Windows passed 12 returns to Auto at 1080p in
  1.54–3.84 seconds. Initial glyph scores ranged from 0.895 to 0.933.
  All switches cleared 0.80 and a listener measured fresh energy on nine
  microphones after each cycle. Full-size Motion started at 21–23.7 fps.
- [x] Phase 4. Two separate loopback calls with the same HD parameters
  passed the UDP interruption and 1.2 Mbps downstream test. Capped
  samples retained 1080p Text and at least 0.935 glyph fidelity. All
  nine microphones advanced in each interval. Worst concealment in one
  interval reached 4.3%. Motion still froze for up to 3.12 seconds in
  a sample. After the cap lifted, both screens reached 1080p with
  advancing Text and Motion above 20 fps after 2.03 and 28.30 seconds.
  The second run still showed only 10 new Text frames in two seconds.
- [x] Phase 4. [Sustained automatic recovery](VOICE-LAB.md#constrained-viewer)
  on Windows loopback. With an ordered viewer queue, the default relay
  estimator missed the one-minute deadline. Four ten-profile calls with
  send-side estimation restored both 1080p streams at the target rates
  for two consecutive samples in 8.08–14.14 seconds. All nine microphones
  advanced in every sample. Peak jitter was 9 ms and worst microphone
  concealment was 5.1% in one interval. The largest completed Motion
  freeze total in a sample was 1.58 seconds. Text stalled in two capped
  intervals on the fourth run. The synthetic native peer and browser
  also passed audio exchange, muted recovery and removal.
- [x] Phase 4. [Remote screen quality](VOICE-LAB.md#remote-screen-quality)
  on Hetzner, 2026-12-21. Two isolated calls used ten Chromium profiles
  on one Windows machine, SSH-forwarded signaling and UDP 17882 to
  LiveKit 1.14.1. With the voice overlay at `cba14ac`, four manual
  returns to Auto took 1.55–2.31 seconds. Initial glyph fidelity was
  0.936 and Motion presented 25.3 fps. The second call cut one viewer's
  UDP routes. Interruption appeared after 5.36 seconds, capture stopped
  after 15.25 seconds and nine incoming microphones returned with the
  viewer muted after 17.95 seconds. Reopening the mic required user action.
  Both replacement transports passed the proxy port checks.
- [x] Phase 4. The replacement path sustained a 1.2 Mbps cap for 12
  seconds. All nine voices advanced in every sample, with peak jitter
  7 ms and worst concealment 4.3%. Text remained at 1080p and scored
  at least 0.935, but one two-second interval had no new Text frames.
  Motion recorded 3.32 seconds of completed freezes in one interval.
  Both streams met the two-sample recovery target 8.09 seconds after
  uncapping. The temporary projects used a cross-compiled debug server
  with embedded web assets and read-only binary mounts in Debian containers.
  They rejected bad voice credentials and preserved guest readiness while
  the relay was stopped. Existing staging services remained up. These
  runs excluded public HTTPS, TURN, independent client networks and
  signed production images.
- [x] Phase 4. Three ten-profile [Windows loopback trials](VOICE-LAB.md#constrained-viewer)
  passed the capped playback check with a 200 kbps HD Motion fallback.
  Both shares recovered in 10.09 to 14.13 seconds. Motion still recorded
  up to 5.20 seconds of freezes during the 12-second cap.
- [x] Phase 4. Four ten-profile Windows [striped marker tests](VOICE-LAB.md#constrained-viewer)
  recovered both 1080p shares in 10.12 to 14.15 seconds with media probes.
  Three of four earlier calls using padding probes stayed at 540p for
  a minute. The optional overlay now uses media probes. Its embedded
  configuration passed a local LiveKit startup check with loopback
  addresses and disposable credentials.
- [x] Phase 4. Both [Hetzner retests](VOICE-LAB.md#sustained-congestion-on-hetzner)
  at `97be4f0` redeemed nine invitations, joined ten profiles with audio,
  passed all five playback windows and recovered in 10.11 seconds.
  Three further experimental calls also completed onboarding. The
  original invitation timeout's cause remains unconfirmed.
- [x] Phase 2. A [ten-profile browser call](VOICE-LAB.md#constrained-viewer)
  verified that local mute paused one microphone at the relay, preserved
  screen audio and left a second listener receiving all nine microphones.
  Unmuting restored all nine at the first listener.
- [x] Phase 4. In the [constrained viewer lab](VOICE-LAB.md#constrained-viewer),
  muting a screen paused its audio forwarding while nine microphones
  continued. The tone returned on unmute. With sound restored, all five
  windows passed on Windows loopback. Independent networks remain untested.
- [x] Phase 6. Measured [decoded audio gaps](VOICE-LAB.md#constrained-viewer)
  in a ten-profile Chromium call under a minute of congestion. The
  longest quiet run was 8 ms on both microphone and display audio.
  This synthetic loopback check leaves real device quality open.
- [x] Phase 4. [Both staging probe modes](VOICE-LAB.md#continuous-audio-on-the-staging-relay)
  passed five consecutive windows and the per-track concealment checks
  at `ca70f2e`. Both had 8 ms peak quiet runs on continuous synthetic
  input. All ten browsers shared one Windows machine.
- [x] Phase 4. Native packet tracking now waits for a second sequential
  packet before accepting a discontinuity on the same source. Replaying
  packet 35 after 100 and then receiving 101 previously reported 97%
  loss on a complete stream. It now reports zero. Losing one of 99
  packets also breaks the recovery streak, even though the UI displays
  1.0%. Seven deterministic RTP tests passed, along with the Windows
  native and Chromium loopback call covering independent screen quality,
  audio, muted recovery and removal. This does not measure WAN freezes.
- [x] Phase 4. Browser quality decisions now require continuous microphone
  playback across stats reads. Tests reproduced false limits when local
  mute, deafen, zero volume, remote mute or reattachment interrupted a
  pending read. A positive gain change still preserves genuine loss.
  In a ten-profile Chromium loopback call the viewer recovered nine
  incoming microphones while muted 18.30 s after UDP loss. Four of
  six capped intervals passed with 1.40 s of completed Motion freezes.
  Both screens regained full resolution and frame rate 12.14 s after
  the cap lifted. This was a single 12-second cap on one machine.
- [x] Phase 4. Regression tests in both clients reproduced automatic
  upgrades during decoder stalls. Recovery now requires frame progress
  when measured. A ten-profile [loopback test](VOICE-LAB.md#constrained-viewer)
  with continuous synthetic audio and a one-minute 1.2 Mbps cap passed
  4, 2, 4, 5 and 6 intervals per window. Peak microphone silence was
  8 ms. Full playback returned after 14.20 s. Motion freezes totaled
  5.44 s during the cap. No capped Motion interval with ten or more
  received packets and at most 1% loss had zero decoded frames in this
  run, so the run cannot establish a reduction in freezes from this fix.
- [x] Phase 4. Isolate paused screen playback. Browser tests cover
  delayed display audio mute, in-flight stats and loss while all screens
  are paused. Native tests cover late decoder callbacks, the two-screen
  limit and preserving the requested layer. In a Windows GStreamer and
  Chromium loopback call, replacing the decoder and requesting a keyframe
  alone left video stalled for 18 seconds. Resubscribing the video on
  resume passed the same call with display audio and microphone checks.
- One sustained congestion run missed a measurement window. Minute-long caps recorded
  9.18 seconds of Motion freezes with media and 5.65 with padding.
  A [frame trace](VOICE-LAB.md#constrained-viewer) on loopback caught a
  2.52 s gap after a return to 1080p. Neither tested retry policy showed
  a reliable improvement.
- [x] Browser invitation controls during polling. A pending list request
  could swallow clicks on an enabled button. Route tests cover preserved
  input and expiry, and Chromium verified exactly one invitation issued
  and redeemed after a delayed refresh.

## Everyday usability

- [x] Phase 5. Channel, DM and archive search on browser and desktop.
  Store tests cover paging, revoked access, blocks, edits, deletion and unread
  counts. Client tests cover filter preservation and read suppression.
  Two local Chromium profiles verified filtered refresh after deletion
  and loss of channel access. Real mobile and desktop trials remain open.
- [x] Phase 5. Browser and desktop replies. Two isolated Chromium profiles
  verified cancellation, dropped acknowledgement, retry and edit redaction.
  Desktop tests cover stale selection and retry. Store tests cover schema
  12 upgrade, archive restart, visibility, pruning and deletion. The local
  Windows native voice peer replied to a browser DM. Chromium showed the
  preview and the native peer verified it again after archival.
- [x] Phase 5. Message reactions on browser and desktop. Two Chromium
  profiles verified changes, removal, refresh and cleanup on edit. A
  Windows native peer saw a Chromium reaction in a DM and verified its
  removal after the browser account ended the DM. Desktop tests cover
  stale revisions, drafts and search. SQLite tests cover device blocks,
  membership loss, pruning, restart and migration failure rollback.
- [x] Phase 5. Attachment protocol and SQLite storage. Tests cover quota
  rollback, expiry, preview validation, linked-device blocks, deletion and
  an authenticated transfer interrupted by removal from the group.
- [x] Phase 5. Browser file sharing. Two Chromium profiles including a
  390-pixel touch viewport verified invalid image rejection, separate
  text and file drafts, thumbnail pixels and width, byte-for-byte PNG
  download, text upload, preview removal on deletion and access loss
  after a ban. Actual mobile devices remain unverified.
- [x] Phase 5. Desktop attachment controls. Windows unit tests cover
  immutable selections, retry, late picker results, preview retirement,
  bounded decoding and create-only saves. The Linux desktop targets
  cross-checked successfully. A Windows native test peer fetched a
  640-pixel PNG and 384-pixel thumbnail sent by Chromium, then uploaded
  8,193 bytes twice with the same nonce. Chromium saw one post and
  verified the downloaded bytes. Two browser profiles also verified a
  mouse download while marking a new message read.
- [x] Phase 5. Opt-in desktop alerts, local quiet mode and Windows tray
  pause and resume. Desktop tests cover silent baselines, counts, mute,
  denial, disconnect and stale menu commands. A linked native subscription
  against the local server received a mention, a mute and a read from the
  primary device. Linux desktop targets passed a cross-check.
- [x] Phase 5. [Touch browser lab](VOICE-LAB.md#opt-in-clarity-integration).
  A 360 by 800 Chromium viewer received a post sent during a JavaScript
  pause, searched it, joined muted, watched moving video and expanded it
  in landscape. A hidden late grant and blocked playback recovered.
  A media interruption closed the expanded view and rejoined muted.
  Cancelling a touch released push to talk.
- [x] Three consecutive Windows runs of the [touch viewer](VOICE-LAB.md#touch-viewer)
  in full Chromium with a synthetic microphone. Browser site permission
  denial prevented capture while incoming voice continued. Revoking
  permission ended the active track. Granting access again left the
  call muted until a tap restored outgoing audio. Playwright controlled
  site permissions. OS prompts and physical mobile devices remain open.
- [x] Phase 5. Attachment and diagnostic saves to a redirected directory
  with spaces and accented characters passed on Windows and in an isolated
  Linux test on Hetzner. The Linux test also verified XDG user directory
  configuration and owner-only permissions. Repeated reports were distinct
  and attempts to overwrite an existing file preserved the original bytes.
- [x] Phase 5. The Windows interactive test passed three times with
  the real common dialog and system Downloads folder. It saved a synthetic
  text attachment, selected and read it, cancelled another dialog, checked
  the working directory and removed the file.
- [x] Phase 5. The cross-compiled Linux picker and download modules ran
  against the GTK file chooser portal on private Xvfb displays in a
  disposable Debian container on Hetzner. Selection from an XDG path with
  spaces preserved the file bytes. Cancel and Escape both dismissed the
  chooser. A separate test rejected a missing or empty response.
- [x] Phase 5. Windows accessibility invoked the real tray menu commands.
  Pause and Resume persisted across settings reloads in a disposable
  profile. Off hid both commands. Windows sent NIN_BALLOONSHOW for a
  silent test notice while a minimized eframe window remained minimized.
- [x] Phase 5. Windows loopback tests with primary and linked credentials
  verified one active alert subscription, independent chat updates, read
  synchronization and takeover after disconnect or revocation. Alert
  sockets rejected account changes. Desktop tests verified silent takeover
  followed by a notice on the next increase.
- [x] Phase 5. The [interactive Windows test](TESTING.md) used a temporary
  server database, a sender and two linked readers in one minimized eframe
  app. The primary requested a notice on the first post. After it entered
  Quiet the linked reader took over silently and requested a notice on the
  second post. Explorer reported both notices displayed via NIN_BALLOONSHOW.
  The delivery test passed in 4.60 seconds on the final run.
- [x] Phase 5. The cross-compiled Linux [notice module](../crates/clarity-desktop/src/group_notice.rs)
  ran as an unprivileged user in isolated containers on Hetzner. The
  GTK portal delivered to Dunst 1.12.2 on Debian 13 and Dunst 1.9.2
  on Ubuntu 24.04, each on a private Xvfb display. While
  paused, Dunst queued one notice and displayed none. On resume it
  displayed one notice with the exact generic title and body. This test
  invoked the delivery module directly, outside the installed app.

## Recovery, operations and packaging

- [x] Phase 6. [Snapshot and restore commands](GROUP-RECOVERY.md).
  Windows tests and an isolated Linux run on Hetzner with synthetic data
  covered all 15 schema versions, broken references, corrupted input,
  stale sidecars, no-overwrite publication, WAL and an open transaction.
  A fresh directory retained group history, member access, a ban and
  original and preview bytes. A failed migration left schema 14 intact.
  A restored copy upgraded to 15 and a second restore recovered 14.
  SQLite page limits rolled back an upload and allowed retry. The Linux
  CLI drill limited backup and restore writes to 64 KiB, verified cleanup
  and retried successfully. The running staging stack stayed in place.
- [x] Phase 6. Read-only snapshot verification passed all 15 schema
  versions on Windows. Tests accepted a PNG and JPEG and rejected a
  truncated JPEG and missing or altered thumbnails. An isolated Hetzner
  CLI drill rejected invalid text, names, types, previews, voice-channel
  attachments and simultaneous membership and ban records even with
  matching checksums. Cleared expiry markers passed. The synthetic files
  stayed unchanged and no sidecars remained.
- [x] Phase 6. [Concurrent writes](CAPACITY.md#concurrent-group-messages).
  Fifteen local writers received 150 acknowledgements. Replaying 15
  nonces after restart left every message in history exactly once.
- [x] Phase 6. Isolated Hetzner disk-full and encrypted transfer drills.
  Both snapshot commands failed on a 64 KiB tmpfs and passed on 8 MiB.
  The lab mounted a Linux test executable and libraries in network-disabled
  containers. Staging encrypted a synthetic snapshot to a disposable public
  key. A fresh Windows directory restored it with the release executable
  and the separately recorded SHA-256. Schema 15, foreign keys, membership,
  message text and all 294,912 attachment bytes matched. Temporary keys
  and staging files were removed. All five services retained their uptime.
- [x] Phase 6. [Live disk exhaustion](GROUP-RECOVERY.md#live-writes-when-disk-space-runs-out).
  An isolated Hetzner Linux test filled an 8 MiB tmpfs during an upload.
  The upload and chat post both returned Unavailable. After space returned,
  history was unchanged. Both retries succeeded on the same running server.
  A restart preserved exactly three posts and all 8,192 attachment bytes.
- [x] Phase 6. [Shared-address pressure and recovery](CAPACITY.md#shared-address-workload).
  Fifteen Linux clients sharing the default allowance hit rate limits,
  then resumed posting on the same sockets. At 600 commands per source
  and 240 per socket all 504 expected deliveries succeeded in 36 rounds.
  The isolated run left staging configuration and service uptime intact.
- [x] Phase 6. [Disposable Compose recovery](GROUP-RECOVERY.md#disposable-compose-recovery-drill).
  On 2026-12-21 isolated Hetzner containers ran Linux release builds from
  `49b19d2` and `e0be510` with synthetic data. The new server migrated
  schema 14 to 15. The older server rejected the new schema, then passed
  readiness on a fresh volume restored from the pre-upgrade snapshot.
  A live schema 15 snapshot survived local GnuPG encryption and recovery
  on clean storage. A separate copy encrypted for a disposable Windows
  recipient was retrieved, decrypted, verified and restored on Windows.
  Both hosts retained the post, owner, moderator, ban and all 294,912
  attachment bytes. The Windows private key stayed off the VPS. Disk-full
  tests failed safely at 64 KiB and succeeded on retry at 8 MiB.
  These were temporary glibc images, with no public ingress, user accounts
  or signed bundles. Permission checks inspected stored rows only.
- [x] Phase 6. [Authenticated recovery](GROUP-RECOVERY.md#authenticated-recovery-drill).
  Four Windows loopback identities exercised a live CLI backup and fresh
  restore. The owner could rename the group and the moderator could invite
  and ban but could not rename it. A prior ban denied invitation redemption,
  history, search and a file request using the original message ID. A later
  ban needed replay. Until then the member could read and download again.
  After replay both bans survived a restart and the moderator still received
  the original file bytes. These checks used synthetic identities and data.
- [x] Phase 6. [Retire codes on restore](GROUP-RECOVERY.md).
  The service restore command passed all 15 schema versions. Authenticated
  test clients on Windows spent an invitation and an account recovery code
  after backup. The restored server rejected both and accepted fresh
  replacements. The original archive still verified. On isolated Hetzner
  storage the Linux build rejected damaged input without publishing a file,
  failed safely on a full 64 KiB volume and succeeded on an 8 MiB retry.
  The Compose drill cleared codes while retaining history, roles, bans
  and attachment bytes. Existing devices and controllers still require
  reconciliation against the operator's records.
- [x] Phase 6. Built unsigned Windows MSIX revision 22 locally. Both
  unpacked executables matched their release binaries. The [offline voice
  check](NATIVE.md#offline-voice-diagnostic) passed with a fresh registry
  and bundled plugins, then again with automatic discovery. A separate
  plugin directory without `gstopus.dll` failed with missing `opusenc`.
  The unit test also rejected a decoded 880 Hz tone in place of 440 Hz.
  The updated fresh-VM job, signed installation and device tests remain open.
- [x] Phase 6. Built both Linux amd64 clients together from `56aa4c9`
  using Rust 1.96.0 on isolated Hetzner staging. The [archive check](RELEASING.md#linux-client-archive)
  passed dynamic linking, CLI startup, offline Opus/RTP and GUI startup
  on a private X11 display in a separate Ubuntu 24.04 runtime container.
  A missing executable, an executable that opened no window and a CLI
  runtime missing the Opus plugin each failed their corresponding checks.
  Repacking the same files produced identical bytes. Independent rebuild
  reproducibility, hosted packaging and real desktop interaction remain open.
- [x] Phase 6. Windows packaging produced unsigned revisions 23 and 24
  with SHA-256 files. [Upgrade checks](WINDOWS-RELEASE.md#check-an-upgrade)
  passed before and after rebuilding revision 24. PowerShell 5.1 and 7
  fixtures rejected altered bytes, filename and publisher mismatches,
  equal versions and downgrades. Two existing development packages
  (0.1.0.0 and 0.1.0.1) passed offline checks with locally calculated
  checksums and valid signatures from the same development signer.
  The new two-install VM workflow has not run. Publisher-signed upgrades
  with existing profiles remain unverified.
- [x] Phase 6. [Release volume selection](RELEASING.md#running-the-reviewed-server-image).
  An isolated Hetzner rehearsal with Compose 5.3.1 created containers
  from two disposable images and rolled back to the first. Each selected
  the same external data volume. The guard rejected a stale deployment
  record and a conflicting Compose override at every step. A missing
  volume setting failed configuration. A standalone bind override left
  the Compose upstream at port 8080. No app process ran in this rehearsal.
  Restoring real operator data and checking schema compatibility remain open.
- [x] Phase 6. Release retention checks. The original guard accepted a
  drop from 3,000 to 1,000 messages per channel on the same volume.
  In an isolated Hetzner upgrade and rollback, the revised guard rejected
  the drop, stale confirmations, invalid limits and a changed database
  path. It accepted unchanged and higher limits and an exact confirmation
  of the reduction. The containers never started, so no history was pruned.
- [x] Phase 6. [Offline restore](GROUP-RECOVERY.md#restore-and-rehearse-an-upgrade).
  The preflight rejected networking, a different volume or database path,
  changed retention and a project with an existing app. A separate Hetzner
  drill used a local Linux server build in a temporary image with networking
  disabled. Schema 14 migrated to 15. A synthetic encrypted schema 15
  backup restored to a fresh volume with its message, attachment, owner,
  moderator and ban intact. This used a temporary passphrase on one host.
- [x] Phase 6. [Scheduled backup monitoring](MONITORING.md#scheduled-group-backups).
  On isolated Hetzner test inputs the wrapper rejected a concurrent job,
  propagated exit 42 and replaced the failure receipt on success. Compose
  resolved a read-only status mount. Prometheus 3.5.0 rule tests covered
  missing, failed, future and stale receipts and recovery. Windows server
  tests checked parsing and the private scrape. The operator schedule,
  off-host verification and external notification remain untested.
- [x] Phase 6. [Backup monitoring through Grafana](MONITORING.md#check-the-provisioned-stack).
  A disposable Hetzner project ran a local Linux build with groups enabled,
  Prometheus and Grafana on loopback. The deployment check rejected a
  missing receipt, passed after a simulated success, rejected a failed
  job and passed after retry. Both healthy checks verified 29 dashboard
  queries and 10 inactive rules. The drill used synthetic job results
  without sending notifications or transferring backup data.
- [x] Phase 6. [Two-host encrypted recovery](GROUP-RECOVERY.md#two-host-encrypted-recovery-drill).
  A Linux server build on Hetzner snapshotted synthetic schema 15 data
  with an open WAL connection. Windows decrypted the archive, verified
  its digest and restored it with the native server CLI. The message,
  294,912-byte attachment, owner, moderator and ban survived. One invitation
  and one recovery code were present before restore and absent afterwards.
  Both hosts discarded their temporary directories. The drill used a
  disposable recipient key and did not access operator backups.
- [x] Phase 6. [Optional voice overlay](DEPLOYMENT.md#optional-group-voice).
  In a disposable Hetzner project on 2026-12-21, ten Chromium profiles
  on one Windows host exchanged synthetic audio and watched two shares
  with picture-in-picture and first-speaker departure (49.6 seconds).
  Signaling used SSH forwarding to a Linux debug app with embedded web
  assets. Media used UDP 17882. TCP 17880 listened on loopback only.
  A wrong secret failed the probe. Stopping and restarting LiveKit
  changed the control gauge from 1 to 0 to 1 while guest readiness held.
  The test used temporary keys and storage and excluded public HTTPS,
  TURN fallback and the signed release image.
- [x] Phase 6. [Mixed-media trial](VOICE-LAB.md#mixed-voice-screen-and-chat-endurance).
  A 30-second Windows loopback pilot delivered all 91 audio paths, two
  1080p shares (median 10.0 and 29.5 fps) and two chat probes (1.90 and
  7.01 seconds). Receivers counted 140,507 packets with zero loss and
  7.15 Mbps aggregate payload. A separate quality transition stayed at
  5 fps after returning to Auto once and passed on retry. Repeat under
  controlled load before treating layer recovery as reliable.
- [x] Phase 6. [Group metrics and dashboard](MONITORING.md#private-group-workload).
  The worker test exercised full and closed queues and unavailable replies.
  Promtool 3.5.0 checked nine rules and synthetic alert firing and recovery.
- [x] Phase 6. [Unconfirmed voice removals](MONITORING.md#responding-to-an-unconfirmed-voice-removal).
  Three Windows Chromium drills kept the authenticated room-list gauge
  healthy during six failed removal requests. Each run counted two
  unconfirmed grants. After restoring the endpoint, both callers left,
  task count reached zero and the counter stayed flat. A separate isolated
  Hetzner run with a Linux debug server returned all 30 dashboard queries
  through Grafana and nine inactive rules after scrape warm-up.
  Promtool also verified the alert's firing and resolution.
- [x] Phase 6. [Monitoring data path](MONITORING.md#check-the-provisioned-stack).
  On 2026-12-21 a second isolated Hetzner run with Grafana and Prometheus
  passed the ten-profile browser call in 57.3 seconds. All 29 panel
  queries returned data through Grafana. Voice tasks peaked at ten in
  sampled data. After the call, stopping LiveKit alone raised the voice
  alert to pending at 32 seconds and firing at 93 seconds. The scrape
  and SQLite worker remained healthy. After restart the gauge recovered
  at eight seconds and the alert cleared at 28 seconds. The checker
  rejected the outage and a wrong Grafana password, then verified all
  eight rules inactive on the healthy stack.
- [x] Phase 6. [Mixed WAN traffic and estimated cost](CAPACITY.md#private-group-traffic-and-cost).
  Ten Chromium profiles, two 1080p presenters and one viewer on one
  Windows machine passed a 120-second test against the temporary HEL1
  stack. The network namespace sent 9.75 Mbps across 100 seconds.
  [Receiver measurements](VOICE-LAB.md#remote-mixed-media-check) show
  three freezes after startup and a peak RTT of 313 ms despite every
  sample passing. Repeat on separate networks under gaming load.
- [x] Phase 6. [Dashboard layout](MONITORING.md) on isolated Hetzner
  staging with Grafana 12.3.1 and six hours of synthetic Prometheus data.
  Chromium rendered ten panels and 36 series at 1366×768, 1024×768
  and 390×844 without clipped legends. Replaced raw counter labels that
  implied totals on rate and interval panels. The dashboard comparison
  accepted the provisioned model and rejected six independently altered
  copies. This used browser viewports and synthetic series.
- [x] Phase 6. [Optional operator webhook](MONITORING.md#optional-operator-webhook).
  On isolated Hetzner staging, Prometheus 3.5.0 and Alertmanager 0.30.1
  delivered a synthetic voice failure and recovery twice. The final run
  reached the loopback receiver after 105 seconds, retried its HTTP 503
  at 106 seconds and delivered resolution at 165 seconds. The lab had
  only a loopback interface. Default discovery was empty and the overlay
  rejected an unset receiver path. No real operator received a message.
- [x] Phase 6. A second loopback scenario on Hetzner delivered the
  unconfirmed eviction alert at 57 seconds with a healthy control gauge.
  Its first request returned 503 and its retry succeeded at 58 seconds.
  A subsequent control outage triggered a separate alert at 147 seconds
  and a successful retry at 148 seconds. Alertmanager reported two
  failed requests and zero failed notifications. The receiver accepted
  separate resolutions for both alerts under the real rule timings.
- [x] Phase 6. Isolated Hetzner monitoring with `--voice --alerting`
  verified 34 dashboard queries through Grafana and nine inactive rules.
  Stopping Alertmanager left the 30 non-webhook queries healthy. The
  alerting check failed on the unreachable target, then passed again
  after restart. This check does not send notifications.
- [x] Phase 6. Partial mixed-media run on Windows at `8034f05`.
  Cancelled on request after 7,800 seconds. All minute samples through
  that point were healthy with 27 chat probes, 91 incoming audio paths
  and two 1080p screens. Chromium counted two freezes totaling 6.0 seconds
  including startup. This is partial evidence only. The eight-hour run
  was discontinued and has no passing result.
- [x] Phase 6. Candidate `fe41b18` built on Windows and as a production
  image on isolated Hetzner staging. Chromium compared eight direct routes
  and the complete web asset directory with the Windows release server,
  loaded the bundled fonts and verified linked history across two restarts.
  Guest admission passed in Chromium, Firefox and WebKit. Ten local
  Chromium guest viewers decoded video while one degraded and left.
  The read-only Linux container served eight routes, all three font files
  and their notices. Backup and both restore modes failed cleanly on a
  64 KiB volume and succeeded on an 8 MiB retry. These disposable checks
  used synthetic data and left the existing staging services running.
## Implemented and reviewed

- [x] Private group review on 2026-12-21. Independent reviewers found
  delayed screen shutdown, stale linked-device authority over DM requests
  and the deployment issues covered in Phase 6. A synthetic WebRTC pair
  verified both screen and sound valves closed on publisher retirement,
  including late resume and answer handling before worker cleanup.
  The server reproduced unauthorized dismissal before the fix. Tests now
  cover blocked and banned signers for both request directions while the
  primary retains control. Windows passed 136 media and 97 server library
  tests with all features, with eight media tests ignored. Clippy passed
  for both crates. Real capture-device stalls remain a hardware check.
- [x] [Diagnostic export privacy](WEBRTC-DIAGNOSTICS.md). Desktop tests
  verified that presenter and viewer reports omit names, peer identifiers
  and room codes while retaining measurements. Browser tests verified
  nested identity and error text filtering while retaining error codes.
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

## Verification on merged main

The following push workflows passed on `0228239` on 2026-12-20.

- [x] [Linux CI](https://github.com/itsjamie/clarity/actions/runs/50589058571)
  checked generated files, Rust and frontend validation, release builds,
  container configuration and native TCP and browser-to-native TURN rotation.
- [x] [Browser and TURN](https://github.com/itsjamie/clarity/actions/runs/50589058138)
  exercised isolated coturn over UDP, TCP and trusted TLS, signaling loss,
  ten-viewer isolation and Firefox and WebKit admission checks. Admission
  checks allow an unsupported-browser result where WebRTC is unavailable.
- [x] [Release checks](https://github.com/itsjamie/clarity/actions/runs/50589058199)
  tested Secret Service migration, dependency advisories and disposable-key
  bundle verification. The production image passed its smoke test, Trivy
  scan and Rust inventory check. The push did not archive a release image.
- [x] [Windows](https://github.com/itsjamie/clarity/actions/runs/50589058122)
  ran desktop-independent tests and installed a development-signed MSIX
  on a fresh VM. The interactive capture and nightly jobs were outside
  this run. Locally, unsigned MSIX revision 21 passed checksum verification
  and both packaged executables matched the Windows release binaries.
- [x] The separate [candidate build](https://github.com/itsjamie/clarity/actions/runs/50635268411)
  scanned and archived the server image and packaged the Linux CLI and GUI.
  The downloaded candidate matched the full commit and all five manifest
  checksums. The Docker archive tag and configuration matched IMAGE and
  IMAGE_ID. The configuration and layer hashes matched their blob names.
  This unsigned candidate still requires publisher verification and signing.

## Windows codec verification

- [x] Tested the native media code from `0228239` on Windows x64 build
  26300, GeForce RTX 5090, driver 617.14 and GStreamer 1.28.9. A local
  headless harness based on [codec fallback](../crates/clarity-media/tests/codec_fallback.rs)
  used a synthetic 1280 × 720 source at 30 fps, a 4,000 kb/s encoder
  target, direct WebRTC and no audio. Each process started with the default
  codec ranking. Successively denying higher-ranked viewer decoders with
  `CLARITY_DECODE_DENY` produced AV1, H265, H264, VP9 and VP8 in order.
  The first three used hardware encoders. Each run required the expected
  codec in playback stats, 50 fresh 720p frame samples at 100 ms intervals
  and completion of media teardown. All five passed on repeat.
- [x] With an isolated GStreamer registry and plugin directory excluding
  nvcodec, mediafoundation, qsv and amfcodec, the inventory reported all
  three hardware codecs unavailable. VP9 passed with default settings and
  VP8 passed when the viewer denied VP9. Both met the same decode and
  teardown criteria. The installed plugins were unchanged.

These checks establish negotiation and decoding on one driver. The source
rate and bitrate target are inputs. Sustained output rate, visual quality,
physical capture and mid-session device loss require separate measurements.

## Endurance

- [x] Two independent [native endurance tests](NATIVE.md#synthetic-endurance-check)
  each completed 28,800 seconds with 28,792 one-second samples containing
  fresh decoded video. The presenter and viewer both reported room expiry
  in each run. Neither triggered the ten-second stall threshold. An earlier
  interrupted 18-minute trial is excluded.

| Windows x64 build, start (UTC) | Working set (MiB) | Private bytes (MiB) | Handles |
| --- | ---: | ---: | ---: |
| Development before final dependency and presence changes, 04:30 | 221.40–223.77 | 628.04–629.08 | 964–1,049 |
| Merged `0228239`, 06:06 | 219.85–221.76 | 625.90–626.96 | 965–1,050 |

Both runs started on 2026-12-20 and overlapped on one machine. Each
process included the test server and both native peers. Ranges use 470
minute samples per process after discarding the first ten. CPU was only
spot-checked. This measures synthetic direct VP8 continuity and cleanup.
It does not establish frame rate, sustained relay capacity, physical
capture reliability or behavior during suspend.

## Hetzner staging rehearsal, 2026-12-20

- [x] Deployed the unsigned candidate from `0228239` on a two-vCPU Linux
  host after archiving the previous image and configuration. Verified the
  archive checksum and the OCI manifest, configuration and layer digests.
  Reverted to the previous image, checked health, then redeployed the
  candidate. Prometheus reported the app up, Grafana reported a healthy
  database and public /metrics returned 404.
- [x] With a presenter and viewer connected and a 12-second test drain,
  SIGTERM produced 503 for readiness and room creation and 200 for health.
  The app stopped in 13 seconds with exit code zero. The continuous
  playback probe saw the peer close and exited with its media-loss error
  after shutdown, as expected for this interruption.
- [x] From Windows, Chromium decoded synthetic video over forced relay
  using UDP (30 seconds), TCP (ten viewers for two minutes) and TLS
  (25 seconds). All ten TCP viewers progressed and refreshed credentials.
  A native viewer decoded both motion and audio during a 45-second run
  with a browser presenter, 20-second credentials and an ICE restart
  after renewal. Both selected relay candidates. Only the browser's
  transport was confirmed as UDP. These clients shared one Windows host.
- [x] Corrected CRLF in the staging coturn startup files. The candidate
  returned 404 for direct requests to four frontend routes. A staging
  Caddy rewrite temporarily served the index until the server fix shipped.
- [x] Verified public DNS and HTTPS through Caddy. After allowing TCP 5349
  in the host firewall, Chromium confirmed TLS relay delivery. The staging
  certificate sync checks every six hours. A forced refresh with the current
  certificate verified the served fingerprint. An active room deferred it.
- [x] In a separate five-minute UDP test, ten viewers decoded fresh video at
  all 60 checks. Total received video averaged 48.7 Mb/s between the first
  and last samples. Of 600 viewer samples, 543 were 480p and 57 were 720p.
  All four Prometheus rules fired and cleared with simulated metrics.

## Follow-up on merged commit `c88303a`

- [x] The [candidate workflow](https://github.com/itsjamie/clarity/actions/runs/50657456819)
  passed after the main push checks. Verified the unsigned archive and
  loaded image, deployed it and removed the temporary Caddy rewrite.
  Direct HTTPS requests to /welcome, /onboarding, /friends and /settings
  returned the same shell as /, with no rewrite in the running proxy.
- [x] A disposable Windows viewer build restricted the server-provided
  TURN URLs to UDP before handing them to the unmodified media library.
  With Chromium also restricted to UDP and both peers forced to relay,
  the native viewer decoded motion and audio before and after an ICE
  restart during a 45-second run. This used the normal credential lifetime.
- [x] Closed the signaling WebSocket three times per browser participant,
  alternating between presenter and viewer. Reauthentication took
  1,005–1,200 ms. Decoded frame counts advanced after all six interruptions
  with relay candidates selected at both ends.
- [x] Blocked both participants' signaling reconnects while leaving UDP
  media available. The viewer decoded 120 additional frames in eight
  seconds. The presenter ended both synthetic capture tracks at 60.017 s.
  Both peer connections closed and the viewer removed its video element.
  Each side attempted nine reconnects. This exercised signaling loss on
  one Windows machine, without a physical network handoff.
- Linux media unit tests aborted in the allocator before the
  test environment write was removed. Ten parallel Linux suite runs on
  the reviewed head passed, but the original cause remains unconfirmed.

### Linux allocator investigation

Compared `24fa6a7` (the revision that aborted in CI) with `c88303a`
in an isolated Ubuntu 24.04 container on Hetzner using Rust 1.96.0,
GStreamer 1.24.2 and four test threads. The media library test binaries
were built with `cargo test --locked --all-features -p clarity-media --lib
--no-run` and test profile debug level 1. Each revision passed ten runs
with `MALLOC_PERTURB_=137` and `GLIBC_TUNABLES=glibc.malloc.tcache_count=0`,
then three runs with GCC's libasan preloaded and leak detection disabled.
Each run passed 89 tests with five opt-in tests ignored. Preloading checks
allocator calls without instrumenting every memory access.

One Valgrind Memcheck run per revision reported zero address errors with
undefined-value checks and leak detection disabled. Each run passed 87
tests and failed two. Both missed the audio/video startup deadline. The
earlier revision also missed synthetic tone samples and the merged build
missed the rebuilt peer's offer deadline. Neither reproduced the abort.
Keep the original timeouts and capture a native backtrace if it recurs.

The separate integration binaries also used to write process-wide playback
settings while other tests could be running. Loopback, presenter, audio
exclusion and codec fallback now start an isolated test process when their
settings are missing. Windows capture already supplies both output sinks.
All five suites forbid unsafe code. On Windows with four test threads,
libtest reported 11 loopback, eight presenter and one codec fallback pass.
With `CLARITY_MEDIA_HEADLESS=1` set before startup, all 11 loopback cases
also passed in one process. libnice warned once that component 1 in stream
1 was missing. The interactive Edge and endurance cases stayed ignored. Hardware-dependent
tests can return early. This run did not exercise Windows capture or audio
exclusion and does not establish the cause of the Linux unit-test abort.

The Linux workspace test step now uses a [GDB runner](TESTING.md#linux-media-crash-diagnostics)
for the media unit binary. In a disposable Ubuntu 24.04 container, GDB
15.1 preserved a normal exit and code 101, captured a deliberate abort
without the argument marker, and printed the waiting thread's stack on
timeout with exit 124. The original allocator abort remains unexplained.

At `a69068a`, an isolated Debian Bookworm container on Hetzner with
only loopback available reproduced two media timeouts. The Opus quality
test and the viewer error isolation test both failed again individually.
The guest unit fixtures now bind both peers to 127.0.0.1 when no ICE
servers are configured. Production and integration builds retain normal
interface discovery.

With GLib critical errors fatal, GDB also stopped on a null
`gst_mini_object_unref` in the simulated lost-keyframe test on GStreamer
1.22.0. The upstream probe now reports the consumed request as handled.
The loss interval starts on the first request so a slow pipeline cannot
bypass it. This test arrived in `7d5b09e`, after the original abort.

The [Linux diagnostics](TESTING.md#linux-media-crash-diagnostics) fixture
confirmed glibc's debug allocator was mapped in the child. It also
checked rejection of an unexpected test executable, exit codes, stack
capture and suppression of argument values.

After the fixture fixes, three direct runs and three GDB runs with
glibc heap checking each passed 145 tests with ten ignored on Debian
Bookworm, Rust 1.96.1 and GStreamer 1.22.0. Windows passed 152 with
nine ignored. All runs used four threads and fatal GLib critical errors.
After adding candidate assertions and anchoring the simulated loss to
the first request, the three affected tests passed again on Windows
and under GDB with heap checking on Linux. The original allocator
abort did not recur. Hosted Ubuntu CI still needs to confirm the runs.

### Native group media on GStreamer 1.22

Reproduced a separate screen restart failure on Debian Bookworm with and
without GDB. After stopping a share, webrtcbin rejected the change from
inactive back to receiving. The compatibility path keeps the internal
direction stable while the wire still reports the stop. The twelve-round
synthetic share test and two SDP checks also passed on Ubuntu 24.04 with
GStreamer 1.24.2 after changing the screen encoder's EOS handling.

The same investigation caught a mute hang before negotiation completed.
GDB showed the source waiting on a queue query while mute waited for
`gst_pad_stop_task`. The raw audio source can now use the default allocator
without waiting on the transport. The RTP decoder fixture now paces its
400 ms video sample at 30 fps to avoid flooding a 200 ms queue. The
production buffer limits and five-second frame deadline are unchanged.

With GLib critical errors fatal and four test threads, the media library
passed 132 tests under GDB on Debian (GStreamer 1.22.0, seven ignored)
and 139 on Windows (1.28.9, eight ignored). On Debian the rapid mute,
explicit unmute and RTP decoder cases also passed ten consecutive runs
without the debugger. The separate Windows synthetic speech test passed
with local mute. These checks used synthetic sources, without a physical
microphone or a live group relay.

## Staging relay monitoring

- [x] Verified a local authenticated allocation and release against the
  staging relay. A host-local cron entry logs the result every five minutes
  on staging. No notification destination is configured.
  Disposable coturn fixtures separately rejected mismatched credentials,
  returned 486 at quota and 508 on port exhaustion, and accepted new
  allocations after cleanup. See [monitoring](MONITORING.md).

## Release image verification

- [x] Isolated Hetzner recovery of LiveKit 1.14.1 rejected archive
  overwrite and truncation, removed the disposable build image, then
  restored the expected image ID offline. Compose ran both pinned IDs
  with a cross-built Linux debug app and loopback media binding. Voice
  probes accepted the correct secret, rejected a wrong one, failed while
  the relay was stopped and recovered after restart. App readiness passed
  during the outage. This did not exercise media or publisher signing.

- [x] On isolated Hetzner staging, Docker 29.6.2 and Compose 5.3.1
  saved and reloaded two synthetic images. After replacing the verified
  tag each time, Compose created containers for the expected first,
  second and first image IDs in order. The test inspected the merged
  deployment configuration and used a network-disabled fixture for
  container creation. It started no services.

- [x] Release image verification passed seven isolated Linux tests.
  The saved `c88303a` archive also passed the builder check and both
  directions of configuration and manifest ID comparison using simulated
  Docker inspection data.

- [x] Isolated Hetzner production build on 2026-12-21 from committed
  inputs at `b885296`. Docker 29.6.2 and Compose 5.3.1 ran the scratch
  image as 10001:10001. All 438 web tests passed in the build. Initial
  readiness, health and home probes passed without networking. Removing
  the test tag and loading the saved archive returned the same manifest
  ID, `sha256:9a1a66bcb3d7004f7c961315ced1d10a950fbca51b4c245ce5d5454535d7514e`.
  OCI chain, layer and revision checks passed. Fresh volumes verified
  schema 14 to 15 migration and encrypted recovery of a post, permissions,
  ban and attachment with stale codes retired. Backup and both restore
  modes failed safely at 64 KiB and passed at 8 MiB.
- [x] A temporary Git checkout exercised the revised release script
  and reload step with an invalid untracked TypeScript file. Using
  the same builder cache, the reloaded executable matched the first
  byte for byte. The two tags, temporary builder and test volumes
  were removed. Staging remained healthy. Hosted CI, Trivy, publisher
  signing and the operator's real backup remain separate gates.

- [x] [Release CLI over UDP-only TURN](RELAY.md#release-cli-over-udp-only-turn)
  on 2026-12-21. The Windows presenter and viewer from `f162598` used
  unmodified release binaries and the full server ICE list. Both forced
  relay through an isolated Hetzner coturn 4.14.0 container exposing
  UDP 17882 only. The second run also checked for conflicting TCP
  listeners and Docker publications on 17882 and 17883 before startup.
  Five three-second samples per run counted 451 and 450 decoded 640×360
  VP8 frames respectively, with 3,115–3,201 kbps reported. The earlier
  Windows loopback failure reproduced locally. This verifies the remote
  path with synthetic video on one Windows machine. It excludes the
  signed installer, physical capture, relay rotation and independent peers.

## SQLite dependency follow-up, 2026-12-21

The earlier Hetzner image used `libsqlite3-sys` 0.35.0, subsequently
flagged by RustSec as RUSTSEC-2026-0459. Rebuild before use. The new
lockfile uses `rusqlite` 0.44.0 and `libsqlite3-sys` 0.41.0 with bundled
SQLite 3.55.0. No schema change is required. Cargo audit 0.23.0 reported
zero vulnerabilities with advisory database revision `6fe4086`. Five
unmaintained dependency warnings remain for chrono, ttf-parser, zbus_names,
zvariant and zvariant_derive in native client dependency trees. The pnpm
11.9.0 audit reported zero advisories.

On Windows, 138 standard server tests passed. Both debug and release
servers passed the [CLI recovery drill](GROUP-RECOVERY.md#reproducible-checks).
A separate WAL fixture created using SQLite 3.54.1 retained its committed
post and 294,912 attachment bytes through both restore modes, even with
an uncommitted deletion during backup. Only the service restore removed
the invitation and recovery code.

On isolated Hetzner staging, the production Dockerfile built `82c8651`
with 438 web tests passing. The reloaded Linux amd64 image retained
manifest ID `sha256:fdda11448cb849b3c3eae6e5e220ae15d9d93e2b2a8b2210258a6fa299e181f6`.
Trivy 0.70.0 scanned the saved archive offline with the 2026-12-21
11:02 UTC database. It found 198 Rust packages and reported zero high
or critical vulnerabilities. The report matched the image configuration
digest, both layer IDs and the locked versions of axum, rusqlite and
libsqlite3-sys. This does not cover statically linked musl.

The executable restored a SQLite 3.46.1 fixture and wrote the SQLite
3.55.0 version into the database header. The Linux CLI passed exact
restore, code retirement and disk-full retries. Two Compose runs passed
migration and encrypted recovery on fresh volumes. Nine verifier tests
passed on Windows and Linux. The revised workflow commands were exercised
directly, outside GitHub Actions. The test image was removed. The live
staging stack was neither upgraded nor restarted. Hosted checks and
publisher verification of the final candidate remain open.

The Windows release build ran the [shared address workload](CAPACITY.md#shared-address-workload)
on loopback for 175 seconds with the 600-command allowance. All 1,170
commands succeeded and 15 users recorded 504 of 504 reader deliveries.
Median latency was 2.59 ms, p95 was 6.02 ms and maximum was 29.12 ms.
These local timings do not establish WAN or VPS capacity.

The public host served staging during the rehearsal. No publisher signing or release publication was performed.
