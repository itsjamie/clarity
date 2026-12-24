# State machines

Every flow in Clarity Share that changes over time is modelled as an explicit state machine: sessions, links, admission, capture, recovery and UI overlays. This catalog shows where each machine lives, what its states are, and how the machines in different layers fit together.

The authoritative specification of each machine is the doc comment on its type. It lists the transitions and invariants and is kept next to the code. This file is the map. The rules for adding or changing a machine are in [AGENTS.md](../AGENTS.md#state-machines).

## How the layers fit together

The same concept appears in several layers. A change to one machine usually means checking its counterparts.

| Concept | Server | Native client | Desktop app | Media engine | Web app |
| --- | --- | --- | --- | --- | --- |
| Signaling link | `Link`, `Heartbeat` | `signaling::Link` → `SignalingState` | `WatchPhase` banner, `OpenRoom.reconnecting` | — | `SignalingState` |
| Which session is running | — | — | `Session` | — | routes |
| Viewer admission | `Admission`, `Removal` | `viewer::Admission`; presenter `Viewer::Pending` | `WatchPhase`; `OpenRoom.requests` | — | `ViewerPhase` (`pending`/`admitted`); presenter `NoticeState` |
| Viewer media | — | `viewer::Media`, `IceRestartScheduler` | `WatchPhase::Live { recovering }` | `ChatLink`, `Volume` | `ViewerPhase.media` |
| Presenter capture | `SharingState` (wire) | presenter `Media`, `AudioPlan` | `HostPhase`, `Share` (picker tickets) | `Share`, `AudioHead` | `Capture`, `SharingSync` |
| Per-viewer connection and recovery | — | presenter `Viewer::Active { recovery }` | — | `Incarnation`, `OfferPacing`, `VideoBranch`, `CandidateQueue` | `PeerRecovery` |
| Room close | `RoomLifecycle` | presenter `Room` | `HostPhase` (`closing`, `Ended`) | — | `Capture.ended` |
| Overlays and first run | — | — | `Overlay`, `Mode` | — | `ShellOverlay`, `CreateRoomFormState` |
| Friends and presence | `Edge`, closed-room tombstones | `PresenceState` | `PresenceLinkState` | — | `PresenceState`, `IdentityState` |

## Server (`clarity-core`, `clarity-server`)

**Service lifecycle: `Phase`** (`crates/clarity-server/src/lifecycle.rs`)
- Binding the public and optional private listeners moves Starting to Ready.
  Draining waits for admitted room creation requests before closing admission.
  Existing rooms retain signaling access. Stopping is terminal and wakes socket
  readers. Tests cover every transition and in-flight admission.

**Peer link: `Link`** (`crates/clarity-core/src/room.rs`)
- States: `Attached { connection_id, outbound, close }` and `Detached { since, resume_until }`.
- Transitions:
  - Detaching happens on a matching `Disconnect`, on a failed send, or on `Abandon`, when authentication fails after the room committed the peer.
  - A detached link keeps its first deadline.
  - Resume or a fresh presenter authentication re-attaches it.
- A resume token always works while the link is attached, and works while detached until `resume_until`.
- Only an attached link can send, and only to its own connection. That fencing stops a superseded socket from acting for its replacement.
- Tests: `room.rs` unit tests (`a_resume_while_still_attached_succeeds_past_the_grace_window`, `an_authentication_abandoned_after_commit_leaves_no_ghost`, `a_failed_send_detaches_with_a_deadline_and_is_announced`, …) and `crates/clarity-server/tests/application.rs`.

**Viewer admission: `Admission`, `Removal`** (`room.rs`)
- States: `Pending { requested_at }` → `Approved`.
- An approved viewer requesting a fresh transport enters `ApprovedAwaitingOffer`. It remains approved on the wire. Successful notification returns it to `Approved`. Presenter attachment retries outstanding requests for connected viewers, and a newer viewer resume supersedes the old request.
- Removal is terminal and drops the record: rejected, kicked, `RequestExpired` or `LinkExpired`.
- An expired request is told with `viewer:rejected` and no request id, and the presenter receives a fresh snapshot.
- The wire `ViewerState` is a projection of admission × link.

**Room lifecycle: `RoomLifecycle`** (`room.rs`)
- The first presenter must authenticate before both room expiry and the unclaimed deadline. Viewer activity cannot claim a room. Once claimed, presenter detachment uses resume grace. Authentication checks the deadline even between cleanup ticks.
- States: `Open` → `Closed` | `Expired`. Both endings are terminal; the actor exits.
- Creation reserves a room slot and an unclaimed slot atomically. The first successful presenter authentication releases the unclaimed slot. Exit releases any remaining reservation.
- A fresh presenter authentication resets `SharingState` to idle, because the new connection has captured nothing. A resume keeps it.

**WebSocket heartbeat: `Heartbeat`** (`crates/clarity-server/src/ws.rs`)
- States: `Idle` → `AwaitingPong { nonce, deadline }` → `Idle`, or the connection times out.
- An outstanding ping is never replaced, so its deadline always holds.
- Group sockets use WebSocket control frames with the same nonce check.
  Other frames cannot postpone the deadline. Policy eviction closes the
  authenticated group socket with code 4003 and stops browser recovery.

**Friend-request edge: `Edge`** (`crates/clarity-core/src/presence.rs`)

- A personal block in either direction hides the pair's presence and pending requests while preserving subscriptions and edge clocks. The server queues the stored block list before accepting connections. Changes replace affected snapshots before acknowledgment. Removing the last direction restores normal visibility subject to expiry.
- The server accepts Ping and Pong while awaiting Hello. Control frames never extend the authentication deadline.
- Each connection owns a bounded outbound queue. A missed update invalidates only that connection. The reader disconnects so the client resubscribes and fetches a fresh snapshot and request list. Tests cover two devices sharing one identity with only one queue full.
- On graceful shutdown the server waits for socket cleanup, drains the room event bridge, then waits for the presence actor to release its sessions. All three steps share the server shutdown deadline.
- States: `Requested { since }`, `Mutual { since }` and `Lapsed { since }`.
- A lapsed edge stays while its subscriber keeps asserting it, so an ended friendship is never reissued as a new request.
- Closed-room tombstones drop a hosting announcement that arrives after its room closed.
- The actor indexes live session IDs by identity and hosted room. Visibility requires reciprocal subscriptions across the identities’ live devices. Moving a device to another room removes it from the previous room’s index before subsequent updates or closure.

## Room signaling on browser and native clients

**Silent socket detection, `LinkWatch`** (`crates/clarity-client/src/signaling.rs` and `web/src/lib/signaling/link-watch-machine.ts`)
- Each socket starts in `Authenticating`. Authentication enters `Listening`. Valid server traffic resets the silence clock, including the usual server pings.
- After 30 seconds without valid traffic, `Probing` sends one `ice:refresh` with a fresh request ID. A matching configuration or error within ten seconds returns to `Listening`. Other traffic cannot move this deadline.
- The ten-second deadline enters `Lost`, terminal for that socket. The client redials under the existing session recovery budget without awaiting TCP closure. A new socket gets a fresh watch.
- Tests in `signaling.rs`, `link-watch-machine.test.ts` and `signaling-client.test.ts` cover delayed and mismatched replies, silence, stale socket events and resumption.

## Native client (`clarity-client`)

**Native room deadline: `SessionGuard`** (`crates/clarity-client/src/session_guard.rs`)
- Both media loops move from `Joining` to `Active` on authentication. A lost connection enters `Recovering`. Initial authentication and each recovery have a 60-second budget that retries cannot extend.
- Server snapshots set the remaining room lifetime. Later snapshots can only shorten it. The earlier of the wall and monotonic deadlines wins. `Ended(Expired | Unreachable)` releases media and is terminal.
- Tests in `session_guard.rs` cover retries, resume, expiry during outages, suspend and clock rollback.

**Signaling: `Link`, `Backoff`** (`crates/clarity-client/src/signaling.rs`)
- States: `Connecting → Authenticating { resuming } → Connected`, then `Backoff { until }` while reconnecting, with `Closed` and `Failed` as terminals.
- A rejected resume redials with fresh credentials. A rejected fresh authentication is `Failed`.
- Sends never move the link, so they never cut a backoff short.
- A viewer that must replace its transport requests a resume without sending a leave. This follows the normal loss and backoff path and sets `needs_offer` during resume.
- The public projection is `SignalingState`.
- Tests: `signaling.rs` unit tests and `tests/signaling.rs`.

**Presence: `PresenceState`** (`presence.rs`)
- Shares `Backoff` with signaling, and the backoff resets after every handshake.
- `Failed` is terminal for an unusable endpoint or a refused identity.

**Presenter per-viewer: `Viewer`, `Viewers`** (`presenter.rs`)
- States: `Pending { announced, approval: NotSent | Sent { request_id } }` → `Active { recovery: Healthy | Restarting { deadline } | Rebuilt, connection }`.
- A failed automatic restart gets one rebuild. `Rebuilt` waits for connection success or an explicit request before another restart.
- The recovery deadline lives in the state, so it can't outlive its episode.
- At the recovery deadline, the presenter checks the connection's current state. A verified, approved viewer can also request an immediate rebuild on resume if its local WebRTC transport is gone. The new transport supersedes the old deadline.
- A rebuild carries the viewer's chat name across `remove_viewer`/`add_viewer`.
- A refused approval is matched back by `request_id` and retried.

**Presenter media, room and audio: `Media`, `Room`, `AudioPlan`** (`presenter.rs`)
- `Media`: `Starting { source, … }` → `Running { broadcast, events }` → `Ended`, with one `apply_sharing()` that owns the pause valves.
- `Room`: `Open` → `Closing { deadline }`. A close the server never confirms ends as `PresenterEnd::CloseUnconfirmed`.
- A Windows capture loss carries its source element identity. `Running` parks the matching head, announces `Idle`, and reports the cause. The room, viewer connections, and chat stay open. Duplicate and retired-source reports have no effect.
- `AudioPlan` is fixed or watches the application audio graph. Each successful poll supplies the target IDs and their display names. An inspection failure preserves the current mix and supplies a reason when the mix is empty.

**Viewer: `Admission`, `Media`, `IceRestartScheduler`** (`viewer.rs`)
- `Admission`: `Unauthenticated → Pending { peer_id } → Approved { peer_id }`.
- `Media`: `None | AwaitingResume | Active { playback, presenter, session_id, established }`. Media is dropped when the peer id changes. When relay updates require replacement, `AwaitingResume` discards offers until successful authentication returns the viewer to `None`.
- On resume, `Media::None` requests a fresh offer even if approval happened while detached. Active playback keeps its transport.
- `ViewerPhase` is derived from admission, media and the restart timer. A failure after the third request reports `RetryNeeded`. Manual retry returns to negotiation and successful recovery restores live video.
- The ICE-restart scheduler (`Idle | Scheduled { at } | Held | Exhausted`) suspends automatic retries after three requests without a connection. Manual retries remain available. A successful connection resets the count.
- `EndReason::RequestExpired` is distinct from a rejection.

## Desktop app (`clarity-desktop`)

**Windows runtime setup, Setup** (crates/clarity-launcher/src/windows.rs)

The MSIX starts the launcher before the desktop. An existing usable runtime
starts Clarity directly. Background activation never prompts. Otherwise Choose
accepts a download or a trusted local selection. Working owns a private reply
channel for download progress, installer completion and the runtime check.
Manual selection skips to the check. Only the active channel can enter Ready.
Failures return to Choose. Successful launch enters terminal Launched once.
Closing setup ends the flow without starting a new session.

**Welcome and navigation, `Mode`** (`state.rs`)

FirstRun asks for a display name and an editable server address. A build
can suggest an address only for an unconfigured first run. Saving the
profile opens Main at Home. Failure stays on FirstRun with an error.
Home shortcuts and the sidebar use the same Main navigation as the command
palette. Moving between screens dismisses the overlay and commits the server
draft. Navigation stays unavailable during FirstRun.

**Running session: `Session`** (`crates/clarity-desktop/src/state.rs`)
- States: `None | Hosting { link, view } | Watching { link, view }`. Each link lives inside its variant, so two sessions can never run at once.
- Starting a session goes through the pure policy `decide(role, start)`:
  - A running hosted room refuses both Open and Join, offering "Go to your room".
  - Joining the room you already watch just shows it.
  - Anything else leaves the old session first.
- While a session runs, the sidebar row and the title-bar pill lead back to it from every screen.

**Windows Quick Share shortcut** (`quick_share.rs`)
- Enabling registers the shortcut and moves `Off` to `Listening` or `Unavailable`. Disabling releases it. A newly created Quick Share room copies its invite on the first live sharing event. Capture failure or dropping the presenter cancels the pending copy.

**Background sharing and Settings** (quick_share.rs, tray.rs, screens.rs)
- Changing a binding releases the old listener and its queued presses. Each press carries the foreground window at that instant. Missing targets return to Settings before a room opens.
- Tray commands carry the room ID and sharing state shown when the menu opened. The current hosted room handles matching commands through its existing transitions.
- During a group call the tray shows the microphone and share state, derived from the call and share machines, and offers only Mute, Stop sharing and Leave. These commands carry the call's ID. They still apply if the microphone or share changed while the menu was open, and never reach a later call. Hiding the window keeps the call and shows a notice pointing to the tray controls.
- With Quick Share enabled, a separate stop listener follows the live or paused room. A room change retires the old receiver. Idle releases it. A background launch requires an identity and a working tray before hiding. Taskbar recreation restores the current snapshot. Losing the icon makes the window visible.
- Startup (startup.rs) starts Unknown. Opening settings, retrying or requesting a change enters Pending with a private reply channel. Windows returns Ready with its actual status or Unavailable on failure. Only the active channel can settle.
- Attendance (tray.rs) starts Waiting. A nonzero viewer count enters Occupied for this room. Losing the last viewer with auto-close enabled enters Grace for five minutes. Rejoining cancels the deadline. Pending approvals, reconnecting, room replacement or disabling auto-close invalidate the timer. Expiry emits one close and returns to Waiting.
- A live notification carries the contact and room IDs. Activation rechecks presence, friendship, pin, notification preference, current room and local session before joining.
- AudioScope selects Off, Filtered, All, Unsupported or one Application executable on Windows. The presenter resolves the filter against current processes. SoundCheck (sound_check.rs) moves from Idle or Reading to Measuring on request. The current channel supplies the Reading. A scope change or dismissal drops the token and invalidates late results.
- CodecScan starts idle. Expanding Advanced video starts a worker, whose private channel settles into Ready or Failed. Refresh replaces the scan.

**Stage interactions** (host.rs, room.rs, watch.rs)
- StageFit selects Fit, Fill or Native with a normalized focal point. Click selects Native, another click or F returns to Fit. Shift-click sends a point without changing zoom.
- Pointer accepts points while enabled, replaces a visible marker after a short cooldown, and hides it after two seconds. Disabling drops the marker. Receipt accepts the first decoded-frame report once per hosted room.
- The optional StageSignal envelope travels on the peer data channel. Viewers can submit coordinates or acknowledge a frame. Only a presenter stamps and broadcasts a marker.

**Hosted room: `HostPhase`, `Share`** (`host.rs`)
- `HostPhase`: `Creating → Open(OpenRoom { share, closing, reconnecting, requests }) | Ended { end, opened }`. `Ended` is terminal.
- `Share`: `Idle | Picking { prior, ticket } | Starting { prior } | Live | Paused`.
- A picker result starts sharing only while the share is still `Picking` with that result's ticket. Stop, Pause, Close and Ended invalidate the ticket, so a pick made after Stop never shares.
- `PresenterView::on(HostEvent) -> HostEffect` is the only transition.

**Watched room: `WatchPhase`** (`watch.rs`)
- States: `Connecting | AwaitingApproval | Negotiating | RetryNeeded | Live { recovering } | Ended(WatchEnd)`, alongside signaling, sharing and presenter presence.
- Stage label, banner, headline and status dot are each one function of that state. Precedence runs: an ending, then approval, then presenter away, then the room's sharing state, then media.

**Overlays and first run: `Overlay`, `Mode`** (`state.rs`)
- `Overlay`: one at a time, `None | Palette | Create | Join | Busy | SourcePicker`.
  - Shortcuts are inert under a modal and during first run.
  - Esc closes one layer.
  - The Windows picker snapshots displays, windows and eligible audio sources on open and refresh. It derives the audio scope from the running room, including explicit full-mix selection. The picker closes when its pick ends.
- `Mode`: `FirstRun { error } | Main { screen }`. Onboarding shows its own errors.

**Presence link: `Binding`, `PresenceLinkState`** (`presence.rs`, `state.rs`)
- States: `Off | InvalidServer | Running(PresenceState)`. The Settings banner tells every state apart.
- `Binding` transitions from `Off` to `Bound { server, key }` on identity creation and returns to `Off` on removal. Changing the configured server or the saved public key retires the old signer, discards pending presence events, resets the view and starts a fresh subscription. Renaming the device or failing a rotation leaves the binding unchanged.
- The new link announces a hosted room only on its original server. Switching servers cannot forward the previous room's presenter credential.
- Tests in desktop `presence.rs` cover binding and room routing. Native `tests/presence.rs` checks retiring a signer while a handshake is stalled.

## Media engine (`clarity-media`)

**Viewer connection identity: `Incarnation`** (`crates/clarity-media/src/broadcast.rs`)
- States: `Live → Retired`. Retired is terminal.
- Every closure on a connection holds its own incarnation: signals, promises and the caps re-offer.
- A retired incarnation emits nothing and creates no offer. A rebuilt viewer under the same id therefore never inherits its predecessor's events or negotiation state.

**Offer pacing: `OfferPacing`** (`broadcast.rs`)
- States: `Stable | Awaiting { again, restart, superseded }`.
- At most one unanswered offer per connection. Requests made in between fold into one follow-up round.
- It settles on every exit, including unreadable answers and offers that fail to serialize.
- An answer to an offer superseded by an ICE restart is dropped. Limit: two restarts in flight are not told apart.

**Remote candidates: `CandidateQueue`** (`broadcast.rs`, `playback.rs`)
- States: `Queuing` (newest 64 candidates on either peer) → `Direct` once a description is applied.

**Relay updates: `RelayRotation`** (`ice.rs`)
- `Ready` stores installed endpoints and the remaining update budget. A restart with unchanged endpoints preserves the budget. An install failure or a fifth changed set enters terminal `Rebuild` for that transport.
- Initial installation tries every relay. Any refused endpoint starts that peer in `Rebuild` even when other endpoints succeeded. Healthy media continues until a restart is requested.
- The presenter replaces only that viewer. The viewer resumes with an offer request so the presenter can replace its transport too. A new transport starts with the latest endpoints.

**Share: `Share`** (`broadcast.rs`)
- States: `Idle | Live | Paused`.
- A committed valve drops media exactly while `Paused`.
- Parking clears a pause; a new source keeps it, so a newly picked window never shows while paused.
- Its lock is taken before the viewers lock, so a pause can't miss a valve being installed.

**Video branch: `VideoBranch`** (`broadcast.rs`)
- States: `Pending | Attached(AttachedVideo) | Unavailable { reason }`.
- An install registers its elements for error attribution before it joins the pipeline, and taps the tee last.
- Every failure rolls back through one path. An install error can't end the broadcast for other viewers.
- Stats report a codec only while `Attached`.

**Audio head: `AudioHead`** (`broadcast.rs`)
- States: `Absent | Plain { source, kind } | Mix | Degraded { reason, remains, retry_at }`, under one lock with the mix targets.
- A decrease in interruption or concealment counters starts a fresh viewer diagnostics history so the previous baseline cannot mask a new glitch.
- A capture error leaves video and chat running. While live, the presenter retries a degraded head with an existing audio tail after ten seconds. A failure schedules the next attempt. The current source mode and stream targets are preserved. Swapping sources replaces the deadline and stale element errors are ignored.
- The presenter's outgoing audio display derives from the installed head and its attached application sources. A failed application leg is removed only if the failed element still belongs to it. A degraded head supplies the capture error. The meter samples the shared PCM before encoding and treats samples older than half a second as silence.

**Playback chat and volume: `ChatLink`, `Volume`** (`crates/clarity-media/src/playback.rs`)
- `ChatLink`: `Pending(queue) → Open → Closed`. Opening and draining happen under one lock, so no message is stranded.
- `Volume { level, element }`: one lock, so a level set while the sink attaches is not lost.

## Web app (`web/src`)

**Browser room deadline: `SessionDeadline`** (`lib/signaling/session-deadline-machine.ts`)
- Connecting has a 60-second budget. Authentication starts the room clock from the snapshot's remaining lifetime. Socket loss enters recovery for at most 60 seconds. Only authentication clears recovery. Later snapshots can only shorten room life.
- Expiry and timeout end the session and release media. The earlier of the wall and monotonic deadlines wins. Focus, pageshow and visibility changes recheck deadlines on wake. Old timers cannot end a replacement session.
- Tests in `session-deadline-machine.test.ts` cover initial joins, recovery and clock changes.

**Optional playback measurements: `Playback`** (`features/viewer/session/playback-machine.ts`)
- First admission to a live share starts timing. The first decoded-frame sample
  records one interval. If the route is still unknown, a later sample can supply
  it. The complete state accepts failure reports until teardown. Ended ignores
  every sample. Each new join starts idle. Tests cover all timing buckets.

**Signaling: `SignalingState`** (`lib/signaling/signaling-client.ts`)
- States: `idle → connecting → authenticating → connected ⇄ reconnecting`, ending in `closed` or `failed`.
- `failed` means only a definitive authentication rejection. Protocol errors reconnect.

**Viewer: `ViewerPhase`** (`features/viewer/session/viewer-machine.ts`)
- States: `idle → joining { retrying } → pending → admitted { media, presenter, sharing, reconnecting } → ended { reason }`.
- `media` comes only from `RTCPeerConnectionState`.
- `presenter` is seeded from the snapshot on every authentication.
- `ended` ignores every event and tears down media and signaling.
- An offer whose SDP session id changed (the presenter rebuilt the peer) replaces the viewer's `RTCPeerConnection` (`viewer-peer-connection.ts`).

**Per-viewer video and adaptive content** (broadcast.rs, presenter-connection-manager.ts, content-machine.ts)
- Each peer starts with normal video. A reduced request limits only that peer. Normal restores the current adaptation decision. Native VideoRate compares both target and peak against the attached encoder’s last settings, retains the requested rate across encoder attachment and clamps both target and peak to 5000 kbps when reduced. Audio is independent.
- Adaptive browser Motion starts with zero still samples. Four consecutive samples with at most 2% change select Detail. At least 10% change selects Motion immediately. Replacing the source discards its samples.
- Browser picture-in-picture follows the document's active video element. Pause and teardown exit the viewer's own floating playback.

**Viewer pointers and frame receipts** (lib/webrtc/pointer-machine.ts, viewer-session.ts)
- Disabled ignores points. Enabled accepts a point from a live stream. Shift-drag appends at most 32 samples, starting a fresh trail on a name change or a gap of 300 ms. Only the current visible marker can expire. Source changes and disabling clear it.
- The viewer reports its first rendered frame for the current stream. A presenter moves from waiting to received to dismissed once per session.

**Viewer name editor: `NameEditor`** (`features/viewer/session/name-editor-machine.ts`)
- States: `closed | editing { draft, error? } | saving { draft, requestId }`. A save settles only on its own reply, or from the next authentication's snapshot.

**Presenter capture: `Capture`, `SharingSync`** (`features/presenter/session/capture-machine.ts`)
- States: `idle → acquiring { op } → live { stream } → suspending { op, target } → paused | idle`, with `ended` terminal.
- Acquisition checks video after sender replacement. An ended track follows `FAILED`, releasing senders and restoring idle or paused.
- A suspend always completes locally; only the server sync waits for signaling.
- Every authentication re-announces the state the capture implies.
- Each capture lifetime has an abort signal. Stopping invalidates pending picker results and stops replacement tracks immediately. A cancelled swap cannot attach tracks to later peers or adopt its source.
- Header, stage, preview and presence announcement all render from `Capture`.

**Presenter notices, connection and capacity: `NoticeState`, `PresenterConnection`, `CapacityDraft`** (`features/presenter/session/*-machine.ts`)
- Notices: failures of approve, reject and kick are matched by request id and shown only while that action is unsettled.
- Connection: `connecting | connected | reconnecting | rejected`. It gates the controls that need the server; Pause and Stop never wait for it.
- Capacity draft: `pristine | editing | submitting`. Only `pristine` follows the room's limit.

**Presenter per-peer recovery: `PeerRecovery`** (`features/presenter/webrtc/peer-recovery-machine.ts`)
- States: `healthy | restarting { attempt } | stalled { attempt } | rebuilding`.
- A failure, the viewer's restart request and the manual button all fold into the one restart in flight.
- A restart that can't be signaled stalls and resumes on the next authentication.

**Shell overlay and room creation: `ShellOverlay`, `CreateRoomFormState`** (`features/shell/lib/overlay-machine.ts`, `features/room-creation/components/create-room-form-machine.ts`)
- One overlay at a time: `none | palette | create-room`.
- The form runs `editing → submitting → created`, and `created` is final, so it closes its dialog.

**Identity and presence: `IdentityState`, `PresenceState`** (`lib/identity/identity-machine.ts`, `lib/presence/presence-client.ts`)
- Only `ready` carries keys, friends and requests, so no stale data is shown outside it.
- A failed key rotation keeps the working identity.

Explicit already, and unchanged: `IceRestartScheduler`, `IceRefreshScheduler`, `QualityAdaptationController`, `ChatEntry`.

**Browser invite and key copying: `InviteCopy`** (hooks/invite-copy-machine.ts)

- Idle starts copying. Success shows a timed confirmation, and a blocked clipboard offers manual copying. Both presenter controls share one request. Each Groups field has its own instance, replaced when its value changes. Retry replaces the request so an old result or timer cannot change the new one.

**Browser WebRTC stats collection** (`lib/webrtc/stats-collector.ts`)

- Idle allows manual samples. Start enables periodic sampling. Stop clears the bitrate baseline and invalidates pending reads. Only the latest request can publish metrics. Polling can restart.

## Audio adaptation across clients

Native `AudioRate` in `broadcast.rs` and browser `AudioRate` in `audio-rate-machine.ts` start full (128 kbps). An estimate below 712 kbps starts timing only at the video floor (600 kbps native, low profile in browsers). Six continuous seconds permit 64 kbps. Leaving the floor or losing evidence of congestion cancels timing. Reduced audio holds through small fluctuations and restores at 728 kbps before raising video. The native stats tick rechecks a stationary estimate. Fixed quality keeps full audio. Each peer owns its controller and retiring the peer discards it. There is no terminal state.

## Known gaps

These were found and deliberately left alone, because changing them needs a protocol or product decision:

- **Orphaned server sockets stay open.** That covers a superseded presenter tab, and kicked or expired viewers. Closing them safely needs a client-visible "don't reconnect" signal, which is a wire change.
- **Contacts have no "removed by them" state.** The store records only `pending` and `added_at` (`crates/clarity-identity`). A lapsed friend request therefore comes back as a fresh request after a server restart.
- **The web presenter handles signaling messages unserialized.** Restarts are folded together, but a plain renegotiation can still overlap one.
- **`gcc/`, the congestion-control port, keeps its internal flags.** They are part of the ported algorithm.

## Desktop groups

**Desktop navigation, `Directory` and `Workspace`** (`groups.rs`)

Home starts one List from Empty. Loading owns its receiver until a result
or foreground snapshot sets Ready. The rail retains only IDs and names
on hide. Changing server or account clears the cache. Selecting an icon
moves Directory to Opening until a current roster confirms membership.
Selected opens the first text channel once and retains subsequent choices.
Removal, leaving Groups or choosing the directory clears selection.

**GIF search, `Search`** (`gif_picker.rs`)

Submitting a query replaces Idle or any previous search with Queued.
Loading owns the only receiver that may deliver Finished results or an
error. Changing conversation drops the picker. Selection inserts a URL
into the draft and sending still requires the normal send action.

Group availability is a projection of device consent, membership, blocks
and authenticated presence connections. The last socket for a signing key
removes its in-memory entry. The browser and desktop use the server's
acknowledged snapshot for both checkboxes. Voice channel visibility
requires an additional opt-in on the exact signing device, group and
account of an active Connected seat. Issued and retired seats never
appear. Disabling online status deletes both choices. A new block hides
cached availability immediately. Removing a block waits for a fresh
snapshot because the clients cannot identify other people's signing keys.

**Server roster, `Watch`** (`crates/clarity-server/src/groups/roster.rs`)

Legacy sockets stay Disabled. An explicit watch enters Waiting. A solicited
snapshot or invitation with a list enters Following for the selected account.
Changing accounts without a new list returns to Waiting. Presence leases,
voice claims and cancellations, and policy commits advance a local revision.
Once per second a changed revision triggers at most one authorized List per
following socket through the ordinary bounded queue and heartbeat deadline.
A busy queue retries next tick. Access denial closes the socket. Only a
changed recipient roster normally produces a snapshot with request ID zero.
A successful MarkRead puts the following socket's projection in AfterRead.
The next authorized snapshot returns to Known even when a concurrent post
left the count unchanged. A solicited snapshot also returns to Known.
A change of account discards the projection.

An Alerts socket accepts a single List. After authorization the database
worker assigns the first live ticket for the primary account to that
socket. The owner follows the usual snapshot path. A competing socket
receives Conflict and follows with a Standby projection. Its authorized
refreshes stay silent until it wins the ticket. Dropping the owner wakes
watchers by advancing the revision. Promotion always sends a fresh
snapshot, even for an empty account. Access denial ends the subscription.

Each alert ticket owns [Activity](../crates/clarity-server/src/groups/roster.rs)
per visible, unmuted channel. The first snapshot or a different mode
starts revision zero. The newest eligible unread sequence can advance
the revision once per snapshot, even at the badge limit. Reads and
deletions cannot move the sequence backwards. Losing the channel, muting
it or ending the socket discards that baseline. Only the local revision
appears on the alert connection. The database sequence stays private.

The server filters archives before comparing or sending lists unless the
socket requested archive support. This also applies to invitation replies.
The comparison excludes invitation metadata so expiry alone cannot reveal
the timing of unrelated activity. No revision or source identity is sent.

**Private groups, `View`** (`crates/clarity-desktop/src/groups.rs`)

Opening sends List. Initial, Roster, Loaded and Failed accept a single
request and move to Waiting. Only the matching reply channel can move
the view to Roster for a snapshot, Loaded for other replies or Failed.
Roster consumes the latest socket update without moving its deadline.
Loaded invitations also accept roster changes. If the invitation is no
longer listed, discard the token and return to Roster with a fresh deadline.
After 30 seconds Roster can enter Refreshing if no user command is pending.
Manual Refresh from Roster or a displayed invitation enters Refreshing
with ReloadLatest, dropping the invitation token immediately. Only the
matching snapshot can trigger the history read after access reconciliation.
Timed refreshes use Timed, notification changes use CheckUnread.
A busy or rate-limited timed refresh returns to Roster for another 30 seconds.
The open chat, its draft and any upload stay across commands, other
replies and transient failures. They are hidden until the roster returns.
Every snapshot compares access with the previous one and closes a chat
that lost it. A Forbidden reply to a list closes the chat at once, also
when the list follows a lost socket. That is how a revoked device learns
it lost access, because the server only closes its socket. Other refusals
concern only their own command.
A Timed refresh leaves the page usable, so typing keeps its focus. The
socket takes one command at a time, so the latest one chosen meanwhile
is held in that refresh, then passed to Roster and sent. Any other outcome
drops both. Typed
text stays in its field until the server accepts the command that uses it,
so a refusal never costs a pasted code.
Other refreshes make the list read-only. The list follows incoming pushes. A matching snapshot schedules
the next refresh. An unexpected reply or failure clears the old list.
Loaded never refreshes automatically. Switching group accounts drops outstanding replies and
forms. Hiding the screen keeps only the selected account until restart or
a change of server or signer. A timeout never
replays a write. A recovery code remains in Loaded until cleared or retired.
On successful recovery, the view resets to Initial with the original account
public key, then requests a fresh list. Unit tests cover selection and retry.

**Desktop socket, `Binding`** (`crates/clarity-desktop/src/groups.rs`)

Detached starts a [GroupSession](../crates/clarity-client/src/presence/group_session.rs)
on the first command. Attached retains that worker for this view, signing
key and account. Its bounded queue serializes commands. The worker answers
idle pings. Only a matching increasing ID completes a command. Snapshot
  zero replaces a single socket-local mailbox entry even during a command.
  On an alert socket, Handoff starts Opening. A List conflict moves
  it to Standby. The first push after that conflict also goes to a
  one-use receiver and ends Handoff in Inactive. All other initial
  replies enter Inactive directly. Ordinary sessions stay Inactive.
  Closing the socket retires the receiver with its session.
A separate watch cursor lets the desktop preview changes while waiting.
This keeps a push received just after a reply available until the UI has
applied that reply. Snapshot and invitation replies supersede earlier
pushes. Other replies leave the mailbox alone. Handshake
and individual commands each have a 15-second deadline. Socket loss,
unexpected data or expiry detaches the binding and fails the view.
The worker reports policy closes (4003 or 1008) as terminal access denials
both while idle and during a command. If RTC drops first, native voice
stops media and waits up to 500 ms for this denial before scheduling a
retry. Every retry still requires fresh authorization.
Hiding or changing accounts drops the worker and its reply channels.
There is no automatic redial. The next user action can open a new socket.

## Browser groups

**Private group session, `GroupsState`** (`web/src/features/groups/groups-machine.ts`)

- Each socket moves from `connecting` through `authenticating` and `loading` to `ready`. Only a matching list response reveals group data.
- [AccountSelection](../web/src/features/groups/account-machine.ts) starts from storage as own, linked or recovered. A valid key or a return to own replaces it. An invalid key changes nothing.
- Choosing a primary key remounts the client for that account and site. [PrimaryKey](../web/src/features/groups/primary-key-machine.ts) moves from checking to resolved with the account code, or to invalid. The local key always signs. Switching back creates a new socket. Linked denial clears the snapshot even during a write. Only matching device-management replies can display linked keys.
- A matching issue request displays the recovery secret only in memory until dismissal, a mutation, loss of membership or disconnect. A matching own-account recovery reply enters terminal `recovered`, closes the socket and mounts a new session under the original account public key. The server checks controller authority independently of the selected UI mode.
- Only matching block, unblock or list-blocks replies show the selected account's private block list. The list survives ordinary refresh and membership loss until dismissal, another command, disconnect or account switch.
- Only `ready` and `pending` apply snapshot zero. It retires invalidated secrets without completing a command or extending its deadline.
- While Groups is mounted, the shell sidebar renders a portal from the
  same roster, chat and voice session. A busy socket disables history requests.
  A text or active DM shortcut requests history only when switching.
  Other targets move focus to their controls. Only a connected matching
  call replaces the opt-in list with live speech, mute and sharing status.
  Failure, a lost socket and unmount remove the shortcuts.
- Voice recovery shows its own panel above the page and hides the call and
  join controls. While the socket stays usable, the roster, open chat and
  unsent text remain, including after the recovery window expires. Losing
  the socket still discards the view.
- `pending` keeps the last view while one command is in flight. The request ID guards the response. A 30-second refresh and the Refresh button both request a new snapshot. Only the creator sees a new invitation code, until dismissal, another mutation, removal or disconnect.
- The pending list command records a manual Refresh locally. The wire
  request stays identical to the timer request. Snapshot zero cannot
  consume this intent while the list reply is pending.
- An automatic read (poll, timed list, read marker or relay renewal) leaves
  every control enabled, since disabling one drops its keyboard focus. Pending
  holds one command chosen meanwhile, which disables the controls, and the
  client requests it after the read, behind any voice command. The next
  `ready` checks it again. A lost socket drops it, except that an unsent post
  becomes a retry. Closing the chat retires the read. During any other
  command, including a manual Refresh, group command buttons are disabled.
  Drafts and expiry selections remain editable, and form submissions are
  ignored without clearing input or queuing a mutation. [Entry](../web/src/features/groups/entry-machine.ts)
  forms clear only once the server accepts them, so a refusal keeps the text. Local copying and independent
  file transfers remain available.
- A closing socket accepts no commands and stays in its current state until
  the close event. Its code decides between a terminal access denial and
  voice recovery, even when media stops first.
- `failed` discards the view on disconnect, timeout, invalid data or a refused list. A busy or rate-limited refresh keeps the view, voice and chat for the next one, and only a manual refresh reports it. A refused relay renewal changes nothing, because it can mean that voice just disconnected. Voice recovery handles that. Reconnect starts a fresh socket and never repeats a mutation. Key changes replace the client. Socket identity guards retired signatures, responses and timers.

## Conversation notification settings

- [GroupAlerts](../crates/clarity-identity/src/settings.rs) defaults to Off.
  Settings can opt in, pause, resume or turn alerts off. The Windows
  tray can only pause Enabled or resume Quiet. Repeated or stale actions
  cannot opt in. The desktop processes the tray command before polling
  unread activity so a Pause applied in that frame silences the update.
  A save failure keeps the local choice and offers retry.
- [Liveness](../crates/clarity-client/src/presence/liveness.rs) watches an
  idle GroupSession or presence connection. Every 30 seconds Heard sends a
  ping and enters Asked. Any frame returns to Heard. A check that finds
  Asked ends the connection, which starts the usual reconnect.
- The desktop [Monitor](../crates/clarity-desktop/src/group_alerts.rs)
  starts Dormant. Enabled opens an independent GroupSession for List.
  Conflict moves Opening to Standby until a pushed snapshot arrives.
  The first snapshot in Opening or Standby establishes a silent baseline.
  Standby consumes the preserved handoff snapshot before checking the
  latest roster in the same frame. A later post cannot replace the baseline
  while the desktop is waiting to repaint. A socket that closed still
  delivers its last snapshots before Backoff.
  Following compares counts and optional alert revisions per group,
  channel and mode. A positive matching count with a count increase
  or an advancing revision emits one generic alert per update. A
  conversation whose newest message is in view in the focused window never
  alerts, but its counts are still replaced. Both
  snapshots must supply the revision for that comparison. Snapshot
  replacement forgets removed or muted channels.
  An initial denial enters Denied. Other failures enter Backoff for 30
  seconds. Quiet, Off or a change of server, signer or primary account
  retires the worker, mailbox, pending reply and counts. Navigating away
  from Groups keeps only this background subscription and account choice.

- The selected account's text channel projection includes an acknowledged
  mode and unread mention count. The browser's GroupsState enters pending
  and desktop View enters Refreshing when changing a mode. The previous
  selection stays visible until a matching reply. Neither client retries
  writes on a disconnect. An older server with no mode hides the controls.
- [Browser](../web/src/features/groups/notifications.ts) and
  [desktop](../crates/clarity-desktop/src/channel_notifications.rs) derive
  the activity summary from the latest snapshot, with one entry per
  conversation and no event queue. All uses unread posts, Mentions uses
  unread mentions, and Muted suppresses the entry. The composer inserts
  plain text. The server alone resolves mention targets and visibility.

## Direct conversations

- [DirectState](../crates/clarity-protocol/src/groups.rs) projects a pending
  request as Outgoing for its sender and Incoming for its recipient. Only
  the recipient can accept. Either can dismiss the exact request while
  it remains visible to the signing device. A cached ID grants no access
  after a device-specific block or ban. A new
  request has a new ID. A block, loss of source membership, ban on the
  issuing signer, revocation or controller replacement retires a request.
- [SQLite](../crates/clarity-server/src/groups/store/direct.rs) atomically
  replaces a pending request with one Active pair and a single text channel.
  Active persists independently of the source group. There is no transition
  back to pending. Blocks suppress visibility and access without changing
  consent. Shared group commands cannot alter the pair.
- Either participant can confirm EndDirect on an Active ID. The caller
  loses its membership. The peer transitions to Archived, preserving
  only read access and the right to confirm EraseArchive. Erasure is
  terminal. New consent creates a separate pair and channel. Losing a
  final membership retires grants and recovery codes in the transaction.
- Both clients derive controls from the projected state. A pending request
  cannot open chat or confer account privileges. Active uses the ordinary
  channel machine. Losing the projection closes the conversation. The
  roster watch includes the peer and consent state in its comparison.
  Active becoming Archived discards the editor, draft and retry even
  though the IDs stay the same. Desktop drops the receiver. Browser
  ChannelState enters retired until an outstanding reply drains or its
  socket ends. Opening an archive requires a new explicit history request.

## Group file transfers

- [Desktop State](../crates/clarity-desktop/src/channel_files.rs)
  starts Idle. Picking a file enters Running, then Chosen. Send enters
  Running with an immutable selection and nonce, retained in Retry on
  failure. Reading an available file can produce a Preview even in an
  archive. Other results enter Notice or return to Idle on cancellation.
  A pick can only be cancelled in its own dialog.
  Each job owns a unique receiver. Dismissal or denial drops that
  receiver and any draft or texture. A history read waiting for retry
  retires only reads and previews. Selections and uploads carry on. A missing or expired attachment
  retires its read and preview when the page refreshes.
  The Linux chooser accepts exactly one local file URI. Cancel and
  Escape return to Idle. GTK can report Escape as the generic portal
  response Other, so that response also dismisses the picker. Transport
  errors and invalid selections enter Notice.

- [Browser Transfer, Selection and FileView](../web/src/features/groups/file-machine.ts).
  Selection keeps a file local until submission, binds a send nonce and
  retries only on user action. Acknowledgement or cancellation releases
  it. Sending an ordinary text message, a failed post or an interrupted
  history refresh keeps the file selection and any upload. A fresh
  Transfer authenticates the selected account on its own socket. It
  requires matching upload receipts or exact download metadata and chunk
  lengths. Timeout, dismissal or disconnect retires the operation.
  FileView accepts only the current ticket. Preview pixels are drawn on
  a canvas. Leaving the message releases the bitmap and aborts pending
  reads. File controls remain active during background group requests,
  including a read marker triggered by focusing Download. Only an explicit
  download creates a temporary local blob URL.

- [Server Progress](../crates/clarity-server/src/groups/file_socket.rs)
  belongs to a single authenticated upload. After permission and size
  checks it accepts exact binary chunks through the last remainder.
  Wrong lengths enter Invalid. Complete allows decoding off the database
  thread. Both states are terminal. Disconnect or timeout drops partial
  data. A completed upload may commit even if the acknowledgement is lost.
- The SQLite transaction rechecks the principal and write access before
  storing the file with its message. A repeated nonce must match both
  caption and file. Each fetch checks the current reader, signer, blocks,
  message and expiry. Deletion and retention remove the file. Expiry
  leaves only a marker until the parent message is removed.

## Text channel history

- Browser ChannelState and desktop Chat submit reactions through their
  existing pending command state. A visible message revision and confirmed
  counts determine whether to set or remove a specific choice. Matching
  responses replace the same history or search page. A successful reaction
  preserves the draft, reply target and cursor. No client automatically
  retries a reaction. Desktop retries a history read on transient failure.
  Archives expose counts only. The server transaction checks membership,
  both sides of blocks, revision and cursor before committing the write.

- [Browser ReplyChoice](../web/src/features/groups/channel-machine.ts)
  and [desktop ReplyChoice](../crates/clarity-desktop/src/channel_chat.rs)
  start plain. Selecting a message pins its ID and revision. Another
  selection replaces them. Missing or changed originals disable new
  sends until the selected revision is visible again or the user cancels
  or reselects. Cancel preserves the draft. Pending sends and explicit
  retries bind the same target and nonce. The browser empties the composer
  on Send. Acknowledgement retires the target in place, keeping focus, text
  typed since and any open message editor. A refused post returns its text
  in front of anything newer, and an unconfirmed one keeps the newer text. Closing or losing access retires the composer.

- Browser and desktop accept SearchMessages wherever history is readable.
  Search enters the same pending and reply transitions as history. A
  filtered page preserves the term for refresh and older requests, with
  explicit retry on desktop after a transient failure in a writable chat.
  Filtered pages never offer an automatic or manual read marker.
  Browser Latest, desktop Clear search and successful post, edit or delete clear the filter.

- [Browser ChannelState](../web/src/features/groups/channel-machine.ts)
  starts closed. A matching history, read, post, edit or delete response with the right
  channel, group and acknowledgement opens one page. GroupsState serializes
  all commands. An idle roster push or a successful non-channel reply
  checks for a rising unread count, unread messages missing from the
  latest page or more visible unread posts than the account now has
  after a linked read. This includes a push while the socket was busy.
  A gap on a partially unread page with older history can belong to that
  history. A successful manual Refresh also requests the accessible
  latest page when counts are unchanged, so edits become visible.
  A fresh history request restarts the five-second poll.
  Channel replies never chain another history request. Closed, retired,
  retry, older and filtered views ignore that hint.
  The fallback refresh replaces the same page. Polls, unread refreshes,
  reactions and in-place updates preserve the query object and scroll
  position. A finished upload reloads only an open latest page, never an
  older page or search. Explicit navigation replaces the query even when
  its fields match. Older starts at the top, Latest and fresh searches at the bottom.
  A poll or unread refresh that is rate limited or temporarily unavailable
  keeps the page and any open message editor, and the next poll tries again.
  If navigation fails this way, Interrupted retains the requested query and last sent nonce.
  It drops the page, read marker and previews. Typing can
  continue, but polling and sending stop. Retry history requests only that
  query. Success restores the page and dismisses the transient warning.
  Another transient failure stays interrupted. If someone deletes the
  message an older or search page was read from, Interrupted keeps the
  composer and offers the latest page instead. A rejected reply, reaction
  or read marker on a changed or deleted message keeps the current page
  and draft. A retried post rejected this way stays in Retry with its text.
  Only a read without a cursor that finds nothing closes the view,
  since the channel is gone. A disconnect, denial or access loss clears
  the interrupted view and draft.
  Sending returns to latest. On a transport loss or transient post failure Retry
  retains the unconfirmed post for an explicit retry after authorization.
  Closing, denial, losing the channel or account, or a new visible block
  clears the view. If a roster push reveals a new block, a change in
  direct-message state or lost channel access during a channel command,
  Retired keeps only the request ID, even on initial load. The reply or
  disconnect closes the view without showing history or offering a send
  retry. Restoring access before the reply cannot revive the request.
- [Desktop Chat](../crates/clarity-desktop/src/channel_chat.rs) starts
  Closed. Selecting a channel opens a fresh Conversation and authenticated
  worker. Switching discards the previous receiver and draft. The Groups
  sidebar passes a single-frame Jump with group and optional channel IDs.
  Only a current text channel or active unblocked DM can open a chat.
  Targeting the open conversation keeps its draft. Group details scrolls
  to the roster without closing chat. Close chat, the inline DM toggle,
  hiding, changing accounts or losing access closes chat. Initial requests
  latest. Enter in the focused composer requests the same validated send
  as the Send button. Shift+Enter inserts a line. Pending owns one reply
  receiver. Only the correct channel and
  acknowledgement enter Ready. Near the top, Ready requests rows before
  the first loaded ID with the current filter. Pending prevents duplicate
  requests. A matching reply prepends unseen rows. An empty or duplicate
  page stops pagination. Refresh replaces the overlapping tail, falling
  back to the new page if there is no overlap. An older reaction requests
  the slice ending at its target and updates that row in place.
  A pushed or requested roster with a changed unread
  count moves the latest page's deadline forward on a mismatch.
  Pending coalesces the count, including zero after a linked device
  marks the conversation read, and checks the matching reply before
  scheduling one follow-up read. Manual Refresh advances that deadline
  even when counts match. During a pending command, the manual hint
  supersedes unread counts and survives later pushes until the reply.
  Expanded conversations still refresh the newest page. Searches and
  archives ignore both hints. The five-second timer repeats the displayed
  filter on writable conversations.
  A busy or rate-limited timer refresh keeps the page and any open edit
  until the next one. A refused read marker keeps the page too, even when
  its message was just deleted, and automatic marking pauses until that
  refresh. A page covered by a dialog is not being read. A socket lost
  meanwhile saves that exact query for Retry.
  Each page carries a one-use Position. Explicit navigation and an
  acknowledged send enter Reset only on the matching reply. The first
  render resets the conversation's scroll area and consumes Reset into
  Preserve. Fresh conversations and searches start at the bottom.
  Prepend measures the new rows once, offsets the viewport by their
  height and returns to Preserve. A failed scroll-back retries from
  the newest page of the same filter after losing the anchor.
  Refresh, reactions, read markers and changes within the
  latest page preserve the reader's position. Leaving a filtered or
  older view after a successful edit or deletion resets to latest.
  New visible blocks retire the page and outstanding
  receiver before rendering. Failed transport and throttling enter Retry with the
  original request. A reply, reaction, edit, deletion or page
  cursor rejected because its message changed or was deleted enters Retry
  with a latest read and keeps the draft and pinned reply. A denial, a
  missing channel or a malformed reply clears the draft and enters
  terminal Denied until a new conversation opens.
- [Browser Editor](../web/src/features/groups/channel-machine.ts) starts
  reading. Edit pins one owned message and copies its text into an
  independent draft above the list, so replacing the page cannot drop it.
  Input changes the draft and cancel discards it. If the message changes or
  leaves the page, retired keeps the text to copy until dismissed, unless
  the message already reads as intended. Submit freezes the text in saving, and a
  refused save returns it to editing. Delete uses a confirmation dialog.
- [Desktop Change](../crates/clarity-desktop/src/message_change.rs) starts
  Idle. Editing or Confirming binds an owned post ID and revision. A
  changed target shows the edited text to copy until dismissed, unless the message already reads as
  the edit intended. Only a matching target can submit. An edit waits in
  Saving with its text frozen. Success clears it. A failed save or a lost
  connection returns to Editing, retries the same page and resumes the edit
  once that history arrives. A submitted or interrupted deletion clears.
- Edits and confirmed deletions return the latest page without resetting
  the composer. SQLite checks visibility, ownership and revision inside
  the transaction. Repeating the same change against the preceding
  revision has no effect. Deleted posts remain hidden until pruned.
- Both clients advance only through the last displayed ID of the latest
  page. Automatic submission requires focus, the bottom in view and an
  unread message on that page. The browser checks the marker's full
  height and horizontal midpoint against the visual viewport before
  hit testing. Panning and resizing that viewport recheck the marker,
  including changes that leave the page layout unchanged. Desktop checks
  the lower edge after attachments, inline previews and reactions against
  the panel's clip rectangle. Seeing the caption alone cannot advance
  the shared read position. Explicit marks can cover older unread
  messages. A pending mark preserves the draft and suppresses duplicate
  writes. The browser allows manual retry for an unchanged submitted
  marker. Desktop retries a failed mark by fetching fresh history.
- SQLite serializes membership checks and writes. Retained posts are
  unique by channel, selected account and client nonce. Replays require
  identical content. History uses the oldest visible ID as an exclusive
  cursor and sorts by insertion order independently of wall-clock changes.
  Each membership's per-channel read position only moves forward through
  authorized, visible IDs. Leaving removes it. Joining starts at the tail.

## Group voice

- [Desktop audio setup](../crates/clarity-desktop/src/voice_setup.rs)
  starts Ready. Scanning owns a private reply channel and ends in Ready
  or ScanFailed. Testing owns a local meter and ends in TestEnded.
  Cancellation drops either handle and returns to Ready. Late replies
  cannot affect a later scan. A busy setup or missing selected endpoint
  blocks join. Each call snapshots its microphone and output routes.
  Processing support starts Unknown. A scan enters Available or Unavailable
  independently of device enumeration. The first successful probe enables
  the controls with both effects off. A refresh retains choices while the
  plugin stays available. Losing it clears the effects. The mic test and
  call use the same noise and gain settings, fixed before capture starts.
  WithEcho also offers call-only cancellation, initially off. Losing the
  probe or live mixer returns to Available and clears only the echo choice.
- [Microphone test](../crates/clarity-media/src/voice_test.rs) creates a
  private Measuring meter at zero. Each S16LE buffer replaces the peak.
  Stop, failure, end of stream or timeout after ten seconds enters
  terminal Stopped. Late buffers cannot revive the meter. The worker
  checks cancellation before starting capture and discards audio locally.

- [Desktop voice controls](../crates/clarity-desktop/src/group_voice.rs)
  accept a new session from Idle, AudioUnavailable or Ended. The group
  and channel IDs identify the current destination. Sidebar Join and Switch
  intents require a matching enabled voice channel in the current roster,
  available audio routes and permission to join. They preserve chat.
  Selecting a different
  channel detaches the old session from any active state, releases its
  shortcut and starts Joining with a fresh receiver. Joining becomes
  Muted on connection, or Deafened if a switch retained deafen.
  Explicit unmute enters Opening, then Live on publication or
  InputFailed for listen-only retry. Muting waits for the worker to
  confirm mute. Mute also cancels an Opening microphone. The worker confirms once per open period, so a release
  and a mute request that cross cannot leave a second answer to cancel a
  later Opening. Recovering keeps Leave and channel switching, releases any
  held or global shortcut and hides the audio controls. Fresh ICE restores only Muted or Deafened.
  A lost worker or failed command submission ends the call. A Groups
  snapshot that lacks the group, enabled voice or the original voice
  channel also ends it, including while joining or recovering. Dropping
  the session retires capture and discards late worker events.
  AudioUnavailable drops the session, including any shortcut, on a
  pipeline error or a missing named device. Invalidate the device list
  once on entry. Preserve both choices so an explicit replacement or
  successful rescan is necessary. Dismiss returns to Idle. Join starts
  a new muted session. A rejected initial mic open can still enter
  InputFailed and retain listening access.
  Leaving, changing identities or closing Groups drops the session and
  its private event receiver. A new join always starts muted.
  Deafen waits in Deafening for Deafened. Undeafen waits in Restoring
  for Listening and returns to Muted. Each remote participant has a
  separate Volume. Dragging previews the value until release. Muted
  retains the previous percentage and restores it on local unmute.
  The mix applies only to the current participant session.
- The [native route monitor](../crates/clarity-client/src/voice/audio.rs)
  checks named devices before dialing and during the entire call, including
  recovery. Only one monitor scan can run at once. A finished scan without
  the device ends the owner at once. A failed or timed-out scan is Unknown.
  It prevents dialing, and ends a call only after three in a row. System defaults are not tied to a physical ID.
- [CaptureGate](../crates/clarity-media/src/voice_tx.rs) starts Silent.
  Explicit permission opens gain, mute returns to Silent. A capture
  error or explicit retirement moves either state to terminal Failed
  and closes microphone gain and every screen and application audio valve
  before worker cleanup. Pending first packets stay blocked until unlink.
  Only an error notifies the worker. Late permissions, answers, new tracks
  and resume requests cannot reopen this publisher. Ordinary microphone
  mute leaves sharing intact.
- [Trial](../crates/clarity-media/src/voice_tx.rs) decides whose errors end
  the publisher while a microphone starts. Idle passes every pipeline error
  to the capture gate. Opening claims the errors of the one source being
  started or replaced. The first moves it to Refused, which keeps claiming
  them. Finish returns either state to Idle and reports whether the source
  started without an error. A refused source ends only that unmute.
- [Native speech detection](../crates/clarity-media/src/voice_speech.rs)
  runs separately on each post-volume track. Two consecutive voiced
  16 ms frames take Quiet through Confirming to Reported. A miss clears
  confirmation. Reports are suppressed for 250 ms before a fresh pair
  is required. A gap or discontinuity resets the detector and frame buffer.
- [RemoteMic](../crates/clarity-client/src/voice.rs) derives Silent or Open
  from each full SFU participant update. Only an unmuted microphone audio
  track counts as Open. Silent clears recent speech. Local volume follows
  the participant SID and account through mute changes. Leaving retires
  the row. Both clients display media activity only inside the connected
  group and channel. Other channels keep the consent-filtered group view.
- Desktop participant activity starts Quiet. A report marks that peer
  Speaking for 600 ms. A newer timestamp extends the deadline. The UI
  hides the label while muted or deafened, derives silence at expiry,
  retains activity across roster refreshes and discards it on departure.

- [Desktop push-to-talk](../crates/clarity-desktop/src/talk.rs) starts
  Manual and can switch to Window while muted. F8 enters Holding until
  release. Hidden or unfocused frames cancel a hold and require an
  observed release before a new press. A down during a dialog or
  unfocused frame also enters AwaitRelease, even from Idle. A release
  followed by a press in one frame retires the old guard and waits for
  another release. The last F8 event preserves evidence of a held key
  when focus loss clears the framework's key state.
  Each key-down yields one press. If it arrives while an earlier press,
  mute or starting share settles, the call keeps the latest one until it
  can open the microphone. Deafening, a reconnection or a dialog drops it.
  Windows and Linux can request Global. A dialog cancels a global hold
  and refuses new presses without giving up the shortcut. Disabling or losing an active
  global listener requires a focused F8 release before window use.
  If registration fails, Unavailable keeps the window binding. The
  [Windows worker](../crates/clarity-desktop/src/talk_windows.rs)
  waits for key-up to arm Ready. A new press enters Held for the current
  foreground window. Release returns to Ready. Foreground changes or
  ambiguous repeated presses cancel the guard and wait for another up.
  The [Linux portal](../crates/clarity-desktop/src/talk_linux.rs)
  moves from Waiting to Bound only after a grant, even one that does not
  describe its key. Each activation can
  transfer one press. Duplicate activation, a dialog, loss of Clarity focus or
  a 60-second timeout enters AwaitRelease until deactivation. Session
  closure, reconfiguration, failure or cancellation enters Closed and
  releases the microphone even if the UI has yet to poll.
- [Press permission](../crates/clarity-client/src/voice/press.rs)
  moves from Pending to Bound at most once. Releasing either half
  permanently retires it. The key listener cuts gain on release without
  waiting for the UI or signaling. A release during setup cancels an
  unannounced publisher or finishes the announced negotiation silently.
  A deferred release cannot mute a later transmission. Unmute or a press
  during a silent negotiation, such as a share stopped while starting, is
  Queued. It opens once the sender settles silent, unless released first.
  An unmute carries the same permission. The call keeps the other half until
  the next mute or deafen, which revokes it at once, so a microphone still
  opening cannot go live afterwards.

- [Native voice](../crates/clarity-client/src/voice.rs) owns a dedicated
  Groups socket, signaling socket and subscriber per call. Joining waits
  for subscriber ICE before Listening. Unmute or a first screen share refreshes authorization
  before creating a sender. Announcing waits for the matching track ID,
  Offered for an answer and Connecting for publisher ICE. The three
  stages share a 15-second deadline. Active can be muted to Silent.
  Deafen moves Listening to Deafened or Sending to Paused with a silent
  sender. Undeafen restores only listening. A new call never reuses media.
  Heartbeat moves Ready to Waiting on ping and returns only for a matching
  pong before expiry. Time spent handling input extends that expiry, since a
  pong cannot be read meanwhile. Timeout and transport loss retire the media. A Leave
  that asks for a reconnection counts as transport loss. Any other Leave ends the call.
  Neither side silently retries microphone capture. A relay-only join
  applies to both GStreamer transports for the life of this connection.
  A direct local candidate ends the attempt. Relay candidate notifications
  are diagnostic only and never advance the ICE state.
- [Native share](../crates/clarity-client/src/voice/share.rs) waits for
  publisher ICE. Preparing then prepares the encoder and revalidates any selected audio
  source while the call keeps handling signals and controls. A failed
  capture returns to Idle and a stop takes effect once it settles. Auto prefers a working hardware AV1 encoder and falls back
  to VP8. Explicit VP8 stays on software. Live and Paused carry the
  actual codec. Before announcement, a failed hardware start retries
  the same source once with software. The first encoded RTP packet
  confirms startup. An application that sends no sound for a second starts
  with silence. Later errors retire only the affected share. Pending Video
  waits for a matching acknowledgement. With sound, Pending Sound retains
  the video ID while registering a second track. Both use the same
  deadline. The final acknowledgement sends a single offer.
  On entering Live, the sender releases the first RTP packets. A cancelled
  offer instead unlinks the capture before discarding the held packets.
  Stop retires the source and removes its SSRC from the offer. The call
  keeps one reusable transceiver per video codec and one for app audio.
  Each new source gets a fresh track ID derived from its SSRC.
  Pause gates frames
  and resume keeps the same track. Stop discards a waiting source or
  silences a pending offer until its answer, then removes the track.
  The removal answer returns to Idle. Negotiation timeout retires the
  transport. Recovery never reopens the source.
- [Desktop share](../crates/clarity-desktop/src/group_share.rs) moves
  from Idle or Failed through a Windows source list or Linux portal to
  Starting. Cancel discards the picker receiver. Only the current call
  can report Live or Paused. Switch waits for Idle after stopping before
  choosing again. Stop ignores late successful starts.
  Sound starts Off. Find enters Loading with a dedicated receiver,
  then Available or Unavailable. An explicit choice enters Selected.
  Cancel, failure, switching or stopping clears the choice and retires
  outstanding discovery. Pause gates both tracks and retains the choice.
- [Native voice rate](../crates/clarity-media/src/voice_tx/rate.rs)
  starts Initial at 32 kbps. Full keeps that target while recording the
  last receiver report. Loss of at least 13/256 lowers the target by
  8 kbps to Limited, bounded at 16 kbps. Three consecutive fresh reports
  at or below 2/256 recover one step. Other fresh loss breaks the streak.
  Only advancing extended RTP sequence numbers for this publisher count.
  Muted calls stop requesting stats. A new publication starts fresh.
- [Microphone binding](../crates/clarity-client/src/voice.rs) starts
  Vacant. Each new gated publisher replaces the Bound weak reference.
  Drop or switch enters terminal Retired and permanently closes the
  current publisher's gain. Late setup cannot bind. Switching waits for
  worker shutdown before fresh authentication. VoiceLine holds a weak
  reference to the subscriber lease across Leave and hiding Groups.
  Switches, reconnects and immediate rejoins wait up to 15 seconds for
  the previous subscriber to reach Null before requesting a new seat.
  Cancelling an intermediate join does not release the earlier worker's
  lease. A fresh join resets hearing and the participant mix even when
  the previous subscriber is retiring. Independent lines never wait for
  one another. Once teardown ends and the last call drops, the weak
  reference expires. Only a switch or overlapping rejoin can retry an
  initial seat conflict once after 500 ms inside the original admission
  deadline. Any first join repeats an unavailable reply after 500, 1,000
  and 1,500 ms within that deadline, because the server refuses a channel
  while it evicts someone who just left. Leave cancels the wait. Denial never restores the previous call.
- [Native recovery](../crates/clarity-client/src/voice/recovery.rs)
  begins Joining. Only an Online call can start a recovery window.
  Signaling loss, missing pongs or lost WebRTC transport enter Waiting.
  Delays start at 1.5 seconds and double to a maximum of 10 seconds.
  Attempting uses a new Groups authentication, JoinVoice ticket and
  media stack. The first loss starts a single 60-second deadline using
  both monotonic and wall time. Expiry, denial, device failure or initial
  join failure enters Ended. Dropping the call cancels the worker.
  Successful subscriber ICE returns to Online with a fresh command
  channel. The receiver starts deafened and restores per-person volume
  only for matching session IDs and friend codes before enabling sound.
  A prior deafen stays in effect. Capture requires a new user action.
- [Native mix](../crates/clarity-media/src/voice_rx.rs) starts Listening
  at unity gain. Deafened silences present and incoming tracks while
  retaining changes to individual volumes. With echo cancellation, the
  post-volume signals feed one 48 kHz mixer and a uniquely named playback
  probe. Each departing decoder releases its mixer pad. A screen-first publisher
  negotiates with a Dormant silent source. Explicit unmute configures
  the microphone. If that microphone cannot start, the silent source goes
  back in place. If it cannot restart after a mute, it stays stopped. Either
  way only the unmute fails, so the call and the screen share continue and
  unmute can be tried again. The capture gate starts Silent, opens on consent and
  returns to Silent on mute. Failed permanently rejects further opens. A weak reference
  routes capture errors to that sender and excludes another publisher
  until teardown removes its bin. The next capture waits up to five
  seconds for that teardown. For a shared echo pipeline, the two
  background workers serialize capture bin removal and the parent
  transition to Null. Each call has its own lock. Capture is silenced
  before the worker starts. Leaving removes the session
  settings. The [publisher](../crates/clarity-media/src/voice_tx.rs)
  gates audio before suspending capture. The input queue answers allocation
  queries locally so stopping the source never needs a remote answer.
  Both reuse CandidateQueue to
  hold early ICE candidates until the remote description is installed.
- [Native audio routing](../crates/clarity-media/src/voice_rx/audio.rs)
  begins Direct for standalone playback. Installing a roster permanently
  enters Group. Each pad binds to its SDP line, participant and track.
  New offers and roster updates silence unknown or retired bindings.
  A line reused for another publication keeps its pad. The first packet
  from a source listed in the new offer moves the binding to it.
  Before a mix change can restore a silent microphone, discard its
  packet counts and sequence history. Local mute, deafen and loss of
  routing therefore require a fresh loss baseline on resumption.
  Positive gain changes preserve the interval for audible microphones.
  On departure, remove both microphone and screen audio routes in the
  same mix update that forgets the participant's local volume. Pads still
  waiting for teardown stay silent.
  Screen audio uses its own gain and never feeds the speech indicator.
  The direct speaker paces the decoder through a bounded 80 ms queue.
  The upstream RTP queue can still shed packets during a stall. The
  echo reference mixer retains a separate leaky queue for each input.

- [Server admission](../crates/clarity-server/src/groups/voice.rs) starts in
  `Issued` after a membership check. A matching, unexpired token upgrades
  once to `Connected`. Expiry, socket loss, leave, switch, revoked authority
  or shutdown retires the grant. The cleanup task uses its unique grant ID.
  A channel with an outstanding removal blocks new occupants until the SFU
  confirms eviction. Failed eviction cancels all remaining seats in that
  room. An empty channel always gets a fresh media room. Selection and
  reservation hold the same lock so cleanup cannot retire a room between them.
  RefreshVoice leaves Connected unchanged and issues fresh ICE settings
  only after checking the socket, grant, signing key and membership again.
  An unused ticket or retired session cannot renew.
- [Browser session](../web/src/features/groups/voice-session-machine.ts)
  moves from idle through requesting and connecting to connected. A matching
  group request ID ties the grant to one media instance. Cancellation or
  failure stops media immediately. A roster that loses the group, voice
  capability or selected channel cancels both the session and recovery,
  even while another request is pending. Releasing ignores a late grant
  even if access returns. Only the leave command waits for the group
  command slot. A queued release still drains if the response freeing
  the slot cancels recovery. Socket loss resets to idle.
  An unavailable reply to a new join enters Waiting for 500, then 1,000,
  then 1,500 ms. Its timer carries the denied request ID and enters Due.
  The next free command slot repeats the join and counts the attempt. A
  fourth refusal enters Failed. Leave from Waiting or Due returns to idle,
  as the server holds no grant. Recovery keeps its own backoff.
  The [ICE scheduler](../web/src/lib/webrtc/ice-refresh-scheduler.ts)
  uses server time and requests renewal 60 seconds before expiry or
  halfway through a shorter lifetime, whichever comes later. A busy
  command slot or rejected configuration leaves a three-second retry
  armed. Only the matching reply updates a connected session. Retiring
  the session cancels the timer.
- [Browser media](../web/src/features/groups/media-machine.ts) starts Idle.
  A grant enters Loading with a ticket while the voice code downloads. The
  matching ticket mounts one engine and enters Active. Updates apply only
  to that engine. Stop returns to Idle, so a late load cannot start audio.
- [Voice recovery](../web/src/features/groups/voice-recovery-machine.ts)
  retains only the channel target and timing when an established call
  drops. Waiting advances to attempting on a matching timer. Authentication,
  membership refresh and a new single-use ticket precede media. Transport
  loss, a busy first roster or transient admission failure retries with
  backoff. Success,
  cancellation, denial and expiry clear the target. The deadline is one
  minute from first interruption, checked against wall and monotonic time.
  Expiry releases any grant and reports the lost call. It ends the group
  session only if that session is not ready.
  A retired socket, timer or engine cannot authorize a replacement.
  Account-scoped controls stay in memory across attempts. Deafen and
  push-to-talk mode are restored, but capture always starts off.
- [Native roster](../crates/clarity-client/src/voice.rs) starts each
  connection empty with automatic subscriptions disabled. Join and
  participant updates request each new microphone audio SID once,
  including muted microphones. Unpublish and departure retire those SIDs.
- [Native screen selection](../crates/clarity-client/src/voice/screens.rs)
  moves from None to Available on publication. Watch selects up to two
  current publications. Watching retains its frame slot across pause and
  resume. Pause clears the frame, keeps the slot counted against the limit
  and resets the quality recovery streak while retaining the quality mode.
  The receiver unsubscribes the paused video only. Resume requests a
  fresh video subscription and reapplies any low layer request.
  Stop requires the same slot and returns to Available. Replacement
  or removal retires the slot. Recovery never replays Watch.
  A display audio publication follows its participant's selected video
  even if it arrives later. Its level starts at 100% and survives audio
  replacement. Pause silences playback without changing the stored level.
  The desktop slider previews while dragging and sends on release.
  Mute preserves the previous level. Audio replacement cancels a drag.
  [Media routing](../crates/clarity-media/src/voice_rx/screens.rs) checks
  both the latest subscriber offer and the selected participant and
  publication before delivering a decoded frame. On a retained pad,
  a replacement publication must match an SSRC in the latest offer.
  The decoder is isolated from the voice bus and replaced when the
  publication or encoding changes. Pause retires the delivery route.
  Resume creates a new route even for the same publication and frame
  slot, so late decoder callbacks cannot deliver pre-pause frames.
  Each decoder's Startup moves from Preparing to Waiting on the first
  RTP packet. The receiver advertises PLI feedback and requests a
  keyframe with the current packet's SSRC and payload type, including
  on retries after a source change. While packets arrive without a decoded frame, it
  retries after intervals of one, two and four seconds. The first decoded
  frame or the final retry ends startup in Done. Later depayloader
  keyframe requests still pass through to WebRTC.
  [FirstFrame](../crates/clarity-client/src/voice/screens.rs) belongs to
  the selected screen. It starts Waiting and enters
  Missing on a two-second sample with incoming video but no decoded frame.
  No traffic resets the streak. A second consecutive missing sample
  enters Refreshing. The desktop shows Restarting video and unsubscribes
  only that video, retiring its decoder route. After 500 ms the call
  restores the subscription and selected layer and enters RetryWaiting.
  Two more consecutive samples with traffic and no decoded frame move
  through RetryMissing to a final Refreshing attempt. This waits two
  seconds, then restores video and enters Done. Successful decode ends
  monitoring in Done. No traffic clears the streak within the current
  attempt. Feedback cannot shorten or extend either timer. The call loop
  checks the earliest current deadline and restores only due screens.
  Pause resets to Waiting and cancels a pending return. Removal discards
  the machine and deadline.
- [GStreamer 1.22 screen negotiation](../crates/clarity-media/src/voice_sdp.rs)
  keeps source-free, stopped media lines reusable inside webrtcbin. The
  publisher unlinks capture before marking the pending local offer. It
  sends the original offer on the wire. The subscriber derives routes from
  the original offer and answers inactive for those lines. Its mapping
  lasts only for that negotiation. A remote marker cannot select a line.
  GStreamer 1.24 and newer use normal direction changes.
- [Native screen quality](../crates/clarity-client/src/voice/quality.rs)
  starts Auto for each new subscription. A loss estimate of at least 5%
  limits that screen, or all automatic screens for audible microphone
  loss. Three consecutive video samples at or below 1% lift the limit.
  A still picture sends fewer than ten packets, so an interval that lost
  none of them counts, and one without packets changes nothing.
  Missing samples or zero decoded frames break recovery. Use actual
  frame counts so slow Text updates count even at a rounded zero fps.
  Saving keeps the low layer until Auto.
  Only commands matching the participant and live frame slot apply.
  Stop, replacement and recovery discard quality and measurements.
- [Native RTP intervals](../crates/clarity-media/src/voice_rx/metrics.rs)
  start empty. The first packet begins tracking. A changed SSRC resets
  tracking. A packet more than 64 behind or 3,000 ahead enters Confirming.
  A second consecutive outlier with the next sequence number starts a
  new window at that second packet. A different outlier replaces the
  candidate and normal traffic cancels it. A 64-packet window corrects
  late arrivals once. Sampling every two seconds drains counts and gaps,
  retaining the high sequence and any candidate. Loss requires at least
  ten expected packets. Layer decisions use the unrounded loss fraction.
  Replacing a subscription discards its counters.
- [Desktop screen placement](../crates/clarity-desktop/src/group_screens.rs)
  starts Inline for each subscription. Pop out opens Window. Return or
  window close restores Inline. Pause clears the texture but preserves
  placement. The subscription owns both and discards them on retirement.
- [Browser share](../web/src/features/voice/share-publisher-machine.ts)
  starts idle. A user gesture requests a picker from idle or failed.
  Choosing has no time limit. Publication fails after 60 seconds.
  Publication success goes live. Pause and resume keep the source.
  Switching retains the old capture until a choice succeeds. Cancellation
  restores live. A new source starts a fresh publication. If the old
  capture ends or fails while choosing, the open picker continues as a new
  request. Stop or any other capture end returns to idle. Only matching tickets can complete. Disposal is
  terminal and stops capture even if publication is still pending.
- [Viewing](../web/src/features/voice/share-view-machine.ts) starts empty.
  Watch selects up to two current video publication IDs and their display
  audio. Stop, departure and publication loss remove selections. A new
  publication requires a fresh choice. Leaving closes the viewer permanently.
  Zero screen volume mutes the local sink and requests a forwarding pause
  for only its display audio. A video pause immediately detaches its
  audio sink even if the separate audio mute arrives later. Forwarding
  resumes when video is active and volume is positive.
  The selected video ID owns the volume across audio track replacement.
  Microphones and video stay subscribed throughout.
  The native browser dialog owns expanded viewing. Opening reuses the
  selected video stream. Closing detaches the expanded player. Replacing
  or removing the track retires both players and closes the dialog.
  Returning to a visible page retries paused video and previously active
  audio. A rejected play exposes a gesture control. A late failure
  cannot change the controls of a replacement stream.
- [Screen quality](../web/src/features/voice/share-quality-machine.ts)
  starts automatic for each subscription. Five percent packet loss in a
  video interval limits that screen. The same loss on any audible microphone
  limits all automatic screens. Before reading stats, the browser records
  the current playback period for each audible microphone. A result from
  a retired period cannot set a baseline or reduce quality. Only samples
  from the same uninterrupted period can contribute a loss estimate.
  Three consecutive video samples with at most one percent loss lift the
  cap. A loss rate needs at least ten packets. A smaller interval that lost
  none counts as healthy, and one without packets neither counts nor breaks
  the streak. If the browser reports
  decoded frames, that counter must advance in each recovery interval.
  No progress, a reset or a change in counter availability breaks the
  streak. When both readings omit the counter, use packet loss alone.
  Pause retains the quality mode but replaces the monitor, discarding
  pending reads, counters and recovery progress. Pausing every watched
  screen also clears the microphone baseline.
  Manual saving keeps the low layer until Auto. Removing the subscription
  discards the monitor and its counters, even if another screen stays
  open. Samples compare the same track object across reads. Reusing a
  track ID and SSRC cannot carry old loss across track replacement.
- [Browser media](../web/src/features/voice/voice-machine.ts) joins muted.
  A manual action or push-to-talk press requests capture. Only the current
  request can open the microphone. Hiding the page cancels pending
  requests and held push-to-talk capture. It preserves an established
  manual microphone. Release, loss of focus in push-to-talk,
  device loss or deafen stops capture. A failed or interrupted connection
  requires a new join. Session identities reject late callbacks.
  The browser maps focus entering an editing field and talk-key release
  to the same up event before controls can stop propagation. Only a fresh,
  unmodified key outside composition can request capture. Overlapping
  holds share one request. Releasing or cancelling either closes it.
  Changing inputs mutes capture and invalidates outstanding device scans.
  Only the latest scan can report a missing input. An output with the
  same ID cannot stand in for it. A missing, denied or ended input is the
  Unavailable microphone state, muted with its reason. It lasts until the
  device returns, the user chooses another input or a new request starts.
  With the system default, any newly connected input counts as returned.
  A list without device IDs, as before permission, proves nothing returned.
  Deafening drops the reason, and undeafening scans the devices again.
  The first successful publication stays with the session. Each mute stops
  capture synchronously. A later open attaches a fresh user-provided input
  to that publication. The open state must still own the request after
  replacement before unmuting. Rejoining discards the publication.
  While joined, [voice path diagnostics](../web/src/features/voice/voice-path.ts)
  report an interruption if either transport is disconnected or failed.
  This supersedes stale selected pairs until the next healthy sample.
  Temporary loss alone leaves the existing capture controls available.
  A session failure stops capture and hands off to voice recovery.
- [Browser audio playback](../web/src/features/voice/voice-playback-machine.ts)
  tracks each voice or screen audio element separately. Routing keeps it
  silent. Starting and playing respect volume, local mute and deafen.
  Per-person mute or zero volume also pauses microphone forwarding for
  this listener. The mixer silences playback before requesting the pause.
  A new subscription uses the same account settings, even on a fresh grant.
  Forwarding resumes only when local mute is off and volume is positive.
  Each sink owns a playback period. Local or remote mute, zero volume,
  deafen, pause, retry and sink replacement invalidate it. A positive
  gain change preserves it. Late pause events affect only their own sink.
  The speaker's display sound has independent controls.
  A failed route or play requires an explicit retry. Wake resumes only
  previously playing elements that paused. Retry leaves healthy streams
  alone. Switching outputs detaches the old elements permanently. Tickets
  prevent stale completions from affecting a newer attempt.
  When a scan loses the named output, both mixers detach their streams.
  Existing and newly subscribed tracks wait without a media source.
  The same output ID returning or a new selection creates fresh elements
  with current mute and volume settings. Identical scans do nothing.
  An empty selection follows the system default throughout.
- [Local microphone test](../web/src/features/groups/mic-test-machine.ts)
  starts from idle or failed on an explicit request. The first sample
  changes requesting to measuring. Stop, expiry or hiding the page returns
  to idle. Denial, timeout or device loss fails the attempt. Only matching
  tickets publish levels. Closing the panel releases the local track.
