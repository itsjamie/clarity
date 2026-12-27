# Architecture

## Runtime topology

Clarity Share runs on one public Linux VPS:

```text
Browser -- HTTPS/WSS --> Caddy --> clarity-server
Browser -- STUN/TURN ----------------> coturn
Presenter == encrypted WebRTC media ==> Viewer 1..10
clarity-server -- HTTPS --> GifSnap (GIFs for groups, optional)
```

Caddy terminates application HTTPS and proxies HTTP and WebSocket traffic. `clarity-server` serves the embedded React build and owns all application policy. Coturn provides STUN and TURN only. Media flows directly between browsers when ICE permits, or as encrypted packets through coturn. It never passes through Axum. GifSnap is the only outside service that the server contacts. It does so [for members of a group](GROUPS.md#gifs), so that their apps do not have to.

## Group calls

With [voice enabled](VOICE-LAB.md#opt-in-clarity-integration), Clarity
admits each member to one channel. A one-use ticket opens
`/api/v1/voice/peers` before the separately authorized LiveKit connection.
Both belong to the same grant and retire together. LiveKit remains
connected for presence and for forwarding when needed. A connected
LiveKit participant is not evidence of a media upload.

Each open microphone goes to the other participants over WebRTC.
Each watched screen gets a separate connection to each viewer, including
its optional sound. Peer connections can use TURN when ICE cannot find
a direct path. TURN forwards encrypted packets and does not combine
uploads. The [room routing policy](../crates/clarity-server/src/groups/peer_routes.rs)
assigns each link a source, endpoints and negotiation ID. Only those
endpoints can exchange descriptions and candidates for that ID.

A server choice at either end routes the pair through LiveKit. Otherwise
the sender checks outgoing connections about every two seconds. An
encoder limited by bandwidth or a fresh receiver report with at least
5% packet loss counts as a poor sample. Three consecutive poor samples
on each of at least two links for one source move those recipients to
one shared upload. Other recipients and sources keep their paths. One
recipient experiencing loss alone cannot trigger forwarding. A shared
route ends when fewer than two recipients need it. The remaining
recipient returns to peer delivery unless either end chose the server.

The browser publishes a clone only for a forwarded source or to announce
an idle screen to an older viewer after the sender opts in. The idle
announcement sends no media. Desktop encodes once and distributes RTP before its LiveKit
transport, which can negotiate a track without sending media. Clients
subscribe only to the selected forwarded tracks. The SFU operator can
access forwarded media. No group credentials are issued by a guest room.

Both clients request microphone audio explicitly. Browsers can include display audio. Desktop can
send one selected application on a separate Opus track. The publisher
rechecks the selection after ICE and avoids a system mix during calls.
Desktop sends one layer using hardware AV1 when available or
software VP8. The first video line advertises both usable payloads
because LiveKit derives its bundled codec map from that line even
after it becomes inactive. Capture supports up to 1080p, targeting 30 fps
for Text and 60 fps for Motion. A separate capture pipeline isolates
source loss from the microphone. Each viewer
selects up to four video publication IDs. Both clients pair audio by
the presenter's call identity and mix it separately from speech. Native
viewers request VP8 or AV1 video and optional Opus sound only for watched
screens. The native mixer checks each audio publication against the
subscriber offer and the current roster. Each decoded frame
must match the selected participant and publication in the current
subscriber SDP or authenticated peer link before replacing the latest frame
in the GUI slot. Both clients and the routing service limit each viewer to
four screens. The SFU grant permits subscription to forwarded media in
the channel. A screen announcement is visible to later arrivals without
starting a media upload.

The native publisher derives its [screen audience](../crates/clarity-client/src/voice/peers/plan.rs)
from the existing routing plan. It matches outgoing screen links to the
current video and counts each subscriber once across direct and forwarded
routes. Names come from the call roster and diagnostics include only the
count. The list describes subscriptions. It cannot confirm playback or
attention. On older servers without a routing plan the list is unavailable.

## Group storage

The [optional group service](GROUPS.md) uses a separate authenticated
WebSocket and a single bounded worker thread for SQLite. Each request
executes in an immediate transaction. The response snapshot reflects that
transaction and is sent only after commit. No socket holds a cached role.
A [DM request](GROUPS.md#direct-messages) references two current memberships
in the same group. On acceptance, the worker creates a separate two-account
membership with a single text channel. It excludes that pair from ordinary
role checks, invitations, voice, presence and group management. A request
or conversation appears only in that pair's authorized projections.
Ending a DM replaces the pair with one archive membership in the same
transaction. The remaining account can only read history and erase the
archive. Both active and archived spaces are excluded from group roles.
Text channel history lives in the same database. The worker filters by
membership, channel and blocks before paginating by insertion order.
Each membership has a read position per text channel. Advances require
a currently visible message ID and never move backward. Snapshots include
the requesting account's unread counts, capped at 100, and for each text
channel a [number](GROUPS.md#text-channels) that moves with every change this
reader can see. The worker keeps these numbers in memory for each connection.
Files lie in the same database. Pictures and text files are one row each.
[Voice messages and videos](STATE-MACHINES.md#group-file-transfers) are cut
into parts of 256 KiB, because all requests share the one worker. It writes
and reads each part in a job of its own, and removes up to a megabyte between
two jobs. So 50 MB delay a message by one such step, not by the whole file,
and no transfer keeps the file in memory. The server removes place and camera
data from the bytes on their way in and never decodes sound or video.
Message bodies are returned only to a requesting client. Live group
roster updates never include channel messages. Each account can store one
[name](GROUPS.md#names). A snapshot carries it beside the account's code, so
it reaches the people who can see that code. An invitation shows the name
without the code. The operator can read it. SetProfile with an empty name
clears it. Guest rooms, presence, media and guest room chat remain ephemeral.

The same worker holds the [codes that link a device](GROUPS.md#link-or-revoke-a-device)
in memory. It handles one job after the other, so using a code never races the
removal of a device or the recovery of an account. When a code is used, the
worker checks again that the device that made it may link others.

Only one question about groups needs no identity: where an invitation leads.
It is a plain HTTP request, so that a new browser can ask it first.

## Rust workspace

### `clarity-protocol`

The protocol crate is the source of truth for HTTP payloads, access policies, roles, room/viewer states, ICE configuration, errors, and every client/server WebSocket variant. Serde-tagged unions use `type`, camel-case fields, protocol version 5, request IDs for request/response correlation, and server timestamps on live events. Schemars and ts-rs feed deterministic artifacts in `web/src/generated`. `GifLink` reads and writes the link that puts a GIF into a message. Its examples in `gif-links.json` let the web prove that it does the same. It also holds rules that every Rust program can use: `links` reads and writes links into a group or for a device, `qr` draws a QR code, and `profile` says what a name may be. The web has its own code for these. The command that writes the artifacts adds examples of links and QR codes to test it with, `app-links.json` and `qr-examples.json`.

Its `emoji` module holds the one list of emoji that can be reactions, with their names and the search. The web app gets the list as `emoji.ts`, and `emoji-search.json` with results its own search has to match.

### `clarity-core`

- `crypto`: URL-safe OS-random room IDs and secrets, codes that link a device, domain-separated HMAC-SHA-256 digests, constant-time verification, and redacted secret wrappers.
- `room`: the registry, one bounded-command actor per room, public, approval-required or friends-only admission, capacity rules, resume records, signal authorization, expiration, and deterministic cleanup.
- `turn`: short-lived coturn REST usernames and HMAC-SHA-1 credentials.
- `clock`: system and injectable test clocks.

The global registry holds only room IDs and actor handles. Exactly one Tokio task owns each room's mutable state; network writers receive messages through bounded queues. No room lock is held across an await.

### `clarity-server`

- `config`: development defaults plus strict production validation.
- `app`: health/readiness, room creation, exact-origin validation, response headers, API errors, and embedded SPA routing.
- `ws`: upgrade authentication, frame limits, one reader and writer per socket, heartbeats, session limits, redacted logging, and room-command routing.
- `rate_limit` uses sharded rolling windows and a fixed key budget.
- `limits` reserves socket and authentication permits before upgrade. The permits follow the connection and release on drop.
- `lifecycle` gates room creation while allowing reconnects during draining.
- `gifs` searches GifSnap and passes on its pictures for members of a group: a fetcher with limits, a memory cache with one request per thing, and thin routes.
- `metrics` serves aggregate counters on an optional, separate loopback listener. Browser reporting is opt-in.
- `main`: structured logging, listener startup, signals, registry shutdown, and graceful drain.

### Desktop and identity

The egui desktop in `clarity-desktop` drives the native client. Before every
frame, and while its window is hidden, `App::logic` drives presence,
[groups](STATE-MACHINES.md#desktop-groups) and the current room. It applies what
arrived, sends what the user chose and decides
[what may start](STATE-MACHINES.md#desktop-app-clarity-desktop). Drawing only
reads that state and queues choices, so no screen owns a connection and leaving
one ends nothing. Pages read a call through `CallModel`, which a real session or
the demo in debug builds fills. The
`clarity-identity` store holds local names, keys, contacts and settings.
With groups, the client also [shares the display name](STATE-MACHINES.md#shared-names),
which the server stores. Contact names stay local and win over shared ones.
On Windows, `clarity-dpapi` protects the identity for the current user.
An authenticated presence socket shares contact requests, mutual status, the
names friends chose and hosted rooms. The server verifies hosting proof and forwards room changes
from the room actors. Only the friends on its list hear of a friends-only room.
A device identity proves possession of the signing key.
It does not establish the user's real name.

Chat and temporary stage markers travel over peer data channels. The presenter
forwards chat to other viewers. The signaling service does not store chat
history. See [identity storage](IDENTITY.md) for migration behavior.

### `clarity-media`

Media engine for native clients. `Playback` receives one presenter's WebRTC stream and renders it into a dedicated window: presenter offers and ICE candidates go in as protocol domain values, and the SDP answer, local candidates, connection states, and receive statistics come out on an event channel. Remote candidates are accepted in any order relative to the offer, repeated offers renegotiate the same connection, and missing audio is reported rather than failed. Codec preferences follow the presenter's offer order filtered to what the machine can decode, and the answer preserves the transport-wide congestion control extension the presenter's bandwidth ramp depends on. Pictures that no window shows are not decoded, while the sound goes on.

`Broadcast` sends one video source to up to the room's viewer capacity, each viewer on an independent connection with its own encoder, mirroring the per-viewer quality model of the web presenter. Video is encoded with NVENC AV1 where supported, with VP9 and VP8 software options; the source is normalized once to the chosen encoder's pixel format ahead of the tee, so per-viewer branches only encode. The broadcast is the offerer; viewer ids are caller-chosen, operations on unknown viewers are ignored, per-viewer bitrate is adjustable live, and pausing stops media flow without renegotiation. Sources are a synthetic test pattern or a screen capture: `CaptureStream` negotiates the compositor's ScreenCast portal — system picker, cursor embedding, and opt-in restore tokens for silent reuse — and hands `Broadcast` a live PipeWire stream that is revoked when the broadcast ends. By default no grant is retained anywhere and the picker appears on every run.

Each adaptive viewer negotiates transport-wide congestion control and is steered by its own controller in the style of Google Congestion Control: delay overuse or heavy loss multiplicatively decreases the rate anchored to the observed receive rate, mild loss holds, and a clean window ramps toward the configured ceiling. Loss is an average of about half a second, so packets lost here and there leave the rate alone. Fixed viewers hold their ceiling regardless of feedback.

Both engines repair what gets lost on the way (`repair.rs`). A viewer asks for a lost packet again, and it usually comes within the time that the queue waits for a late one anyway, so this adds no delay. When it doesn't come, no picture that needs it is shown. The last good one stays until a whole one arrives, which the viewer asks for at once (`Gate` in [STATE-MACHINES.md](STATE-MACHINES.md#media-engine-clarity-media)). What is sent again is part of a viewer's rate. It takes at most a quarter, and the encoder gets the rest. Calls repair shared screens in the same way, from the presenter to the media server and from there to each viewer. The server has no such limit, so a viewer doesn't ask while more than one packet in eight is lost, for the sake of the voices. Microphones are never repaired, because their queues are shorter than the way there and back.

Every picture leaves as BT.709, as it does in Chromium. VP9 and AV1 say so in their stream, and VP8 in a note that a packet carries. `colors.rs` decides what a picture that says nothing is taken for. In a room that is BT.601, because only Firefox says nothing there. In a call it is BT.709, because the call server does not pass the note on. A recording carries its colors in the file.

Audio rides each viewer's connection as a second Opus stream with in-band FEC: the system mix (the default output's monitor) by default, or a mix of specific PipeWire playback streams — one application on its own, or the system's audio with named applications (a voice call, say) filtered out. The picked window cannot select its own audio automatically, because the ScreenCast portal does not disclose which application owns a window and has no audio channel at all; per-application audio is therefore resolved client-side against the applications currently playing, snapshotted when sharing starts. An audio source that cannot be captured downgrades the broadcast to video-only rather than failing, and pause stops both streams without renegotiation.

`Recorder` makes files instead: a voice message, or a display or window with the sound of an app and a microphone. It opens the same sources as a call, in a pipeline and on a thread of its own, so it works beside one. It writes WebM with Opus and VP9 in memory, which every browser plays, and hands over the length, the size and the bars of a voice message with it. The browser makes the same bars by the steps in `record/bars.rs`. A recording never grows past the limit of the server: pictures get coarser first, and it ends by itself before the file is full.

Media steps wait for a time on a clock: the next picture of a screen, the next piece of the mix, the moment at which a lost packet is given up. Windows ends such waits up to 16 ms late unless a program asks for better. Some graphics drivers ask on behalf of every program with a window. `OnTime` in `timers_windows.rs` relies on none of them and asks while something is shared, watched or heard.

Voice messages and videos that friends send are played from memory. A friend's computer can be taken over, so every file is hostile until it was read, and no demuxer of GStreamer ever sees one. The modules under `clip/` read WebM in safe Rust, with a limit on everything, and make an index of its packets. That also makes length and seeking exact for the files of a browser's recorder, which say nothing about either. `Player` hands the packets one by one to software decoders for VP8, VP9, AV1, Opus and Vorbis. What a packet or a header says about itself was checked before, because a few bytes can make a decoder take gigabytes or end the whole program. Its sound goes through the mix of a call that uses the same speakers, because echo cancellation knows only what the call plays. `ClipWriter` makes such files from encoded packets. Clarity never decodes H.264 or H.265, so of MP4 and MOV files it reads only what the boxes say: length, size, turn and kind of picture. `look_at` tells all of this about a chosen file, with a still. For MP4 and MOV the still comes from Windows.

GStreamer is the hidden implementation of all of this and does not cross the crate boundary. `CLARITY_MEDIA_HEADLESS` consumes media without a window or audio device for tests and displayless environments.

### `clarity-client`

The native client binary (`clarity`). A signaling client owns the WebSocket lifecycle — authentication, session resume, heartbeat replies, and the same bounded reconnect backoff as the web client — and sends the exact `Origin` the server allowlists, derived from the invitation or server URL. `ViewerSession` mirrors the web viewer session's state machine and drives one `Playback`; `PresenterSession` mirrors the web presenter's admission model, treating the server's room snapshot as the authority on which viewer connections exist, and drives one `Broadcast`. `clarity view <invitation-url>` joins a room as a viewer; `clarity present` creates a room over HTTP, prints the viewer invitation, and streams until the room ends. Secrets are parsed once and never logged.

Peer recovery mirrors the web presenter. A viewer connection that fails triggers an ICE restart; if it has not recovered within an eight-second grace window, the presenter tears that connection down and rebuilds it from a fresh encoder and transport, and the viewer recreates its `Playback` when the resulting plain offer arrives over an existing connection. A viewer that detects its own connection failing asks the presenter to restart, covering asymmetric breaks. A short signaling outage normally preserves media. Re-authentication with the resume token keeps the broadcast and every viewer connection running, refreshing only ICE configuration in case TURN credentials rotated.

## Frontend dependency direction

The frontend follows Bulletproof React's feature-oriented structure:

```text
src/main.tsx
  -> app/                 composition, providers, routes
     -> features/         shell, settings, groups, voice
                          room-creation, presenter, viewer
        -> shared modules components/, config/, hooks/, lib/, utils/
```

Shared modules do not import application or feature code, and features do not import the application. `presenter`, `viewer` and `room-creation` import no other feature. `settings` builds on `groups`, which builds on `voice`, and `shell` ties them together. ESLint enforces the zones, cycles, strict type-aware rules, and the ban on `any`.

React renders state and invokes focused session objects. `PresenterSession` and `ViewerSession` own reconnection/resumption and coordinate dedicated WebRTC services outside the component lifecycle.

### The app around the pages

`RootRoute` is above every route. It provides the one `GroupsSession`, what is known right now about people (`LiveProvider`), the call, the question before another page ends it, the search and the dialogs that create a room and add a friend. `ShellRoute` draws the frame of Home, Friends, Groups and Settings around the current page. Rooms, `/welcome`, the first run and the pages for links have no frame.

Components read groups through `useGroups()` and never keep a copy. `useCommand()` runs one command and holds its progress and failure for the control that gave it. Names of people come only from `features/groups/names.ts`.

| Address | Page |
| --- | --- |
| `/`, `/friends` | What is going on, and friends |
| `/groups` | One pane: a conversation, the call, the settings of a group, or adding one. The address names none of them. |
| `/settings/:section` | One section of the app settings |
| `/join`, `/link` | What a link opens: an invitation into a group, or the groups of another device. The code follows `#`, and the page takes it out of the address at once. |
| `/present/:roomId`, `/r/:roomId` | A room |

From 1200 pixels a side panel stands beside the content, and below that it lies over it. Under 760 pixels, and on a phone held sideways, the list and the content are two levels, and the browser's Back returns to the list. The history entry says which level it is.

An error in a page replaces only that page, so a call goes on.

The session also has the one `VoicePlayer`, so a voice message goes on without its card, and the one `ScreenRecorder`, whose bar and dialogs lie over every page. `transfer()` moves every file over a socket of its own and tells `Progress` how far it is. The files of `MediaRecorder` say nothing about their length and have no index. `indexed` in `src/lib/media/webm.ts` adds both and leaves the sound as it is, so every browser shows the right time and can seek at once.

### Components and styles

`src/components/ui` holds the components every screen is made of. Screens compose them and do not draw a second version of a control. `src/components/room` holds what the pages of the presenter and the viewer have in common, and a call takes some of it, such as **Save bandwidth**. Colors and radii come from the desktop's `theme.rs` through `theme-values.css`. `index.css` adds what only a browser needs, such as text sizes that follow the browser's setting and larger controls for touch.

Both clients draw the same icons, from `crates/clarity-desktop/assets/icons`. The web build inlines them. `IconName` lists every file, and a test fails when the list and the folder differ. The picture on the first run and on `/welcome` is the `coast.svg` next to that folder.

The base styles and `ui.css` are in cascade layers. Rules outside a layer win over both, so a screen can adjust a component with a single class.

Menus, popovers, tooltips and dialogs open on the browser's top layer. Nothing clips them, and they work in full screen without a z-index or a portal. In the page, a menu or popover stays a child of the element that opened it, and keeps its clicks and control keys from that element. Render a dialog beside the menu that opens it, not in it, because the menu closes first.

`Picker` and `PickerPanel` are the frame of everything to search and pick from, such as emoji. The frame has the search, the keys and the focus, and draws only what is in view. On a phone it takes the lower half of the screen, where the keyboard was, and the page stays above it. In a low window, where above and below its button there is too little room for it, it goes beside the button or over it.

## Media lifecycle

The presenter calls `getDisplayMedia` only from a Start Sharing or Change Source user gesture. Text and Motion modes select distinct content hints and requested constraints. Capture resolution defaults to 2560 x 1440 and can be raised to 3840 x 2160; the target is applied directly to the browser-native capture track without an application canvas or extra scaling pass. Shared audio is requested by default but can be disabled before capture; window selection prefers application audio when the browser supports it. Microphone capture is never requested. A single captured video track, plus shared audio if the browser provides it, is attached to one independent `RTCPeerConnection` per approved viewer.

Invitation authentication always precedes admission. Public rooms immediately admit invitation holders while capacity remains. Approval-required rooms keep authenticated viewers pending and prohibit SDP exchange until the presenter approves them. Friends-only rooms additionally require a signed challenge from a key on the allowlist.

Each presenter peer has its own sender, encoding profile, stats collector, adaptation controller, ICE recovery counter, and lifecycle. Adding, removing, degrading, or restarting ICE for one viewer does not intentionally touch any other peer. Change Source uses `RTCRtpSender.replaceTrack`, preserving negotiated peer connections where the browser allows it.

## Quality model

Requested encoding limits and measured receiver/sender statistics are reported separately. Bitrate is derived from byte-counter deltas. The UI reports available resolution, FPS, codec, loss, RTT, limitation reason, and direct/relay path.

Adaptive mode uses smoothed samples, three limited samples before a lower level, fifteen healthy samples before a better one, separate cooldowns, and a longer wait each time a better level did not last. A low bandwidth estimate counts as a limit only while the picture uses most of it and it has stopped rising: a still page keeps it low on any connection. A slow connection gets the level that fits at once. `QualityAdaptationController` in `web/src/lib/webrtc/quality-adaptation.ts` holds the full rule. The level alone sets the size of the picture, so the browser is asked to keep it. Text profiles preserve resolution longer; Motion profiles preserve frame rate longer. Fixed mode bypasses automatic profile changes. Total estimated presenter upload is the selected per-viewer ceiling multiplied by active viewers; actual total is the sum of peer stats.

## Session recovery

Each recovery path below is an explicit state machine on every side of the connection; [STATE-MACHINES.md](STATE-MACHINES.md) maps them. WebSocket loss schedules bounded reconnect attempts using the opaque resume token stored in `sessionStorage`. Healthy media remains open during signaling recovery. Presenter and viewer records have configurable grace windows. A presenter who leaves without closing the room has that long to come back, and the Home of the browser shows how long it is. ICE failure triggers an isolated restart for that peer. Ending capture releases the source while the room can stay open. Room closure, expiry and server shutdown also end the associated signaling, media and actor lifetimes.
