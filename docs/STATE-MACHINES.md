# State machines

Every flow in Clarity Share that changes over time is modelled as an explicit state machine: sessions, links, admission, capture, recovery and UI overlays. This catalog shows where each machine lives, what its states are, and how the machines in different layers fit together.

The authoritative specification of each machine is the doc comment on its type. It lists the transitions and invariants and is kept next to the code. This file is the map. The rules for adding or changing a machine are in [AGENTS.md](../AGENTS.md#state-machines).

## How the layers fit together

The same concept appears in several layers. A change to one machine usually means checking its counterparts.

| Concept | Server | Native client | Desktop app | Media engine | Web app |
| --- | --- | --- | --- | --- | --- |
| Signaling link | `Link`, `Heartbeat` | `signaling::Link` → `SignalingState` | `WatchStage` (`ServerLost` or a banner), `OpenRoom.reconnecting` | — | `SignalingState` |
| Which session is running | — | — | `Session`, `Starting` | — | routes |
| Viewer admission | `Admission`, `Removal` | `viewer::Admission`; presenter `Viewer::Pending` | `WatchPhase`; `OpenRoom.requests` | — | `ViewerPhase` (`pending`/`admitted`); presenter `NoticeState` |
| Viewer media | — | `viewer::Media`, `IceRestartScheduler` | `WatchPhase::Live { recovering }` → `WatchStage` | `Life`, `ChatLink`, `Volume`, `VideoLimit` | `ViewerPhase.media` |
| Presenter capture | `SharingState` (wire) | presenter `Media`, `AudioPlan` | `HostPhase`, `Share` (picker tickets) → `HostStage`, `ShareCheck` | `Share`, `AudioHead` | `Capture`, `SharingSync` |
| Place and volume of a watched screen | — | — | `Placement`, `Volume`, `Attention` | — | `Viewing` |
| Per-viewer connection and recovery | — | presenter `Viewer::Active { recovery }` | — | `Incarnation`, `OfferPacing`, `VideoBranch`, `CandidateQueue` | `PeerRecovery` |
| Room close | `RoomLifecycle` | presenter `Room` | `HostPhase` (`closing`, `Ended`) | — | `Capture.ended` |
| Overlays and first run | — | — | `Overlay`, `Mode`, `Stack`, `Question`, the room's `Sheet` | — | `ShellOverlay`, `CreateRoomFormState`, `Onboarding`, `Popup` |
| Friends and presence | `Edge`, closed-room tombstones | `PresenceState` | `PresenceLinkState`, `Live` | — | `PresenceState`, `IdentityState` |
| Notices outside the window | `Activity` | `Handoff` | `Monitor`, `Doorbell` | — | — |
| Name shared with groups | — | — | `Publisher` | — | `ProfileSync` |
| Linking a device with a code | `DeviceCodes` | — | `LinkSheet`, `Linking` | — | `LinkSheet`, `LinkPage`, `DeviceLink` |
| Groups connection and commands | `Watch` | `Handoff`, `Creation` | `Link`, `Requests` | — | `Connection`, `GroupsState` |
| Place in groups | — | — | `Places`, `RoomReturn` | — | `Place`, `Places` |
| Conversation | — | — | `Chats`, `State`, `Delivery` | — | `ChannelState` |
| GIFs | `Slot` | — | `At`, `Load`, `Shown` | — | `GifSearchState`, `GifState` |
| Screen upload in a call | `Access`, `Member`, `Selection` | `Audience`, `Catalog` | — | `ScreenSender` | `Channel`, `Audience`, `Viewing` |
| Group call | groups `Admission` | `Recovery`, `Share` | `Call`, `Phase` | `CaptureGate` | `VoiceSession`, `VoiceState` |
| Recording a voice message or the screen | — | — | `Phase` | `Take`, `Film` | `Recording`, `ScreenRecording` |
| Playing a voice message or video | — | — | — | `State`, `Hearing`, `Device` | `Player`, `VideoState` |

## Server (`clarity-core`, `clarity-server`)

**Service lifecycle: `Phase`** (`crates/clarity-server/src/lifecycle.rs`)
- Binding the public and optional private listeners moves Starting to Ready.
  Draining waits for admitted room creation requests before closing admission.
  Existing rooms retain signaling access. Stopping is terminal and wakes socket
  readers and whoever waits for a GIF. HTTP answers that are still being sent
  get two more seconds. Tests cover every transition and in-flight admission.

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
- The name an identity chose arrives with its subscription. Friends and people with an open request from it see the name and every change. Whoever asked learns nothing until both sides added each other. The server refuses the same names as in groups. It keeps a name as long as the identity is online or in the offline history, and a block hides it like everything else. A client that sends no name leaves it as it was.
- Each connection owns a bounded outbound queue. A missed update invalidates only that connection. The reader disconnects so the client resubscribes and fetches a fresh snapshot and request list. Tests cover two devices sharing one identity with only one queue full.
- On graceful shutdown the server waits for socket cleanup, drains the room event bridge, then waits for the presence actor to release its sessions. All three steps share the server shutdown deadline.
- States: `Requested { since }`, `Mutual { since }` and `Lapsed { since }`.
- A lapsed edge stays while its subscriber keeps asserting it, so an ended friendship is never reissued as a new request.
- Closed-room tombstones drop a hosting announcement that arrives after its room closed.
- The room says who may hear of it (`Audience`): every friend of the presenter, or for a friends-only room only the codes on its list. A friend who was left out sees the presenter online without a room.
- The actor indexes live session IDs by identity and hosted room. Visibility requires reciprocal subscriptions across the identities’ live devices. Moving a device to another room removes it from the previous room’s index before subsequent updates or closure.

**Codes for devices: `DeviceCodes`** (`crates/clarity-server/src/groups/device_codes.rs`)
- States of a code: `Open` → `Used` by one device → gone. A code that ran out, was replaced or was withdrawn leaves the list, and nobody can tell it from a code that never was.
- An open code works for any device, a used one only for the device that got in with it. That device can send it again if the answer was lost.
- The database worker owns the list and asks the database between the transitions, so a code never races a removal or a recovery. If the database refuses a device, the code stays as it was.
- After every change of members and devices the worker withdraws the codes whose issuer may not link devices any more, and those whose device was removed. They do not come back, even if the access does.
- The list of devices says what became of the last code of the account: it is open, this device used it, or no code works. So the device that shows a code learns that another one came in, even if that one was on the list before.
- An account has at most one code. There is no limit for the server, because one person with many accounts could use it up for everybody. The limits of groups and direct messages are enough. A code lasts ten minutes. A restart forgets them all.
- Tests: the module covers every transition, `store/tests/devices.rs` the rules that need the database, and `tests/presence/links.rs` the answers on a socket.

**GIFs from the provider: `Slot`** (`crates/clarity-server/src/gifs/cache.rs`)
- States: `Asking` → `Known { answer, took, until, used }`. A search or picture without a slot is unknown.
- Everybody who asks while a request is under way joins it. The slot does not keep the request alive. It ends when the last asker goes away, and the thing is unknown again.
- What is known becomes unknown when its time is over: five minutes for a search, a day for a picture or for one that is too large, ten seconds for any other failure. It goes earlier when the cache is full and it was used least recently.
- `took` is how long the provider needed. An answer from memory waits as long, up to two seconds, so its time tells nobody what others have asked for.
- There is at most one living request for a thing, so its answer is never out of date.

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
- The public projection is `SignalingState`. For whoever only asks whether the server is out of reach, `SignalingState::server_lost` answers: from `Reconnecting` until `Connected`. A socket that opens in between is no answer yet.
- Tests: `signaling.rs` unit tests and `tests/signaling.rs`.

**Presence: `PresenceState`** (`presence.rs`)
- Shares `Backoff` with signaling, and the backoff resets after every handshake.
- `Failed` is terminal for an unusable endpoint or a refused identity.
- Every connection applies the latest subscription, name and hosted room again.

**Presenter per-viewer: `Viewer`, `Viewers`** (`presenter.rs`)
- States: `Pending { announced, approval: NotSent | Sent { request_id } }` → `Active { recovery: Healthy | Restarting { deadline } | Rebuilt, connection }`.
- A failed automatic restart gets one rebuild. `Rebuilt` waits for connection success or an explicit request before another restart.
- The recovery deadline lives in the state, so it can't outlive its episode.
- At the recovery deadline, the presenter checks the connection's current state. A verified, approved viewer can also request an immediate rebuild on resume if its local WebRTC transport is gone. The new transport supersedes the old deadline.
- A rebuild carries the viewer's chat name across `remove_viewer`/`add_viewer`.
- A refused approval is matched back by `request_id` and retried.

**Presenter media, room and audio: `Media`, `Room`, `AudioPlan`** (`presenter.rs`)
- `Media`: `Starting { source, … }` → `Running { broadcast, events }` → `Ended`, with one `apply_sharing()` that owns the pause valves.
- `Room`: `Open` → `Closing { deadline }`. Closing stops the share at once, whether or not the server answers. A close the server never confirms ends as `PresenterEnd::CloseUnconfirmed`.
- A session that ends without closing leaves the room open. Whenever the server lets it in, it also says for how long (`PresenterUpdate::Grace`). Until then another session with the same secret finds whoever was let in. `close_room` (`rooms.rs`) closes a room that no session runs, and goes on trying for as long as the room stays open without one.
- However a session ends, the last thing it says is that sharing stopped. Whoever stays in the room doesn't wait for a picture that is gone.
- The session remembers the presenter's `LimitVideo` and passes it to every new broadcast.
- A Windows capture loss carries its source element identity. `Running` parks the matching head, announces `Idle`, and reports the cause. The room, viewer connections, and chat stay open. Duplicate and retired-source reports have no effect.
- `AudioPlan` is fixed or watches the application audio graph. Each successful poll supplies the target IDs and their display names. An inspection failure preserves the current mix and supplies a reason when the mix is empty. The first poll comes as soon as the broadcast runs, and nothing is reported about the sound of single apps before it.

**Viewer: `Admission`, `Media`, `IceRestartScheduler`** (`viewer.rs`)
- `Admission`: `Unauthenticated → Pending { peer_id } → Approved { peer_id }`.
- `Media`: `None | AwaitingResume | Active { playback, presenter, session_id, established }`. Media is dropped when the peer id changes. When relay updates require replacement, `AwaitingResume` discards offers until successful authentication returns the viewer to `None`.
- On resume, `Media::None` requests a fresh offer even if approval happened while detached. Active playback keeps its transport.
- A connection that is `Closed` returns the viewer to `None`, and the session goes on. The presenter closed it, by loading the page again or by building another one, or it broke inside. The presenter's own offer usually follows, and if the room closed, the server says so. When neither comes within a second of a presenter who is there, the scheduler asks for a new connection through `AwaitingResume`.
- `ViewerPhase` is derived from admission, media and the restart timer. A failure after the third request reports `RetryNeeded`. Manual retry returns to negotiation and successful recovery restores live video.
- The ICE-restart scheduler (`Idle | Scheduled { at } | Held | Exhausted`) suspends automatic retries after three requests without a connection. Manual retries remain available. A successful connection resets the count.
- `EndReason::RequestExpired` is distinct from a rejection.

## Desktop app (`clarity-desktop`)

**Windows self-updates, `Phase`** ([updates.rs](../crates/clarity-desktop/src/updates.rs))

- The matching per-user Inno Setup installation fixes the channel and version. Only signed stable and development installs can fetch [GitHub updates](WINDOWS-UPDATES.md).
- **Check for updates** takes Idle, Current or Failed to Checking. A reply enters Current or Available. **Download update** takes Available through Downloading and Preparing to Ready. Failure or loss of a worker enters Failed. Each attempt owns its reply channel, so a late reply cannot affect another attempt.
- Automatic downloads are opt-in. A check runs at startup and 12 hours after a Current or Failed result. When enabled, Available starts the download. Manual retries can start immediately. Leaving About or hiding in the tray lets the work continue.
- Ready owns the verified installer. Home links to About. **Restart and update** requests `SessionStart::Update` through `Starting`. Cancelling leaves Ready intact. A normal quit discards the file.
- Only a confirmed Update transfers the installer to the main loop and enters terminal Restarting. A failed transfer enters Failed and leaves the app open. Only a clean window exit starts the helper. It waits for the process to end and reopens the launcher only after Setup succeeds and registers the expected version.

**Windows runtime setup, `Setup`** (`crates/clarity-launcher/src/windows/setup.rs`)

The per-user EXE installs a Start shortcut to the launcher, which finds GStreamer and starts the desktop with it. An upgrade keeps the profile and rejects an older version. A first install imports at most one MSIX profile into an empty native profile, staging and checking the files before installing the identity last. Ambiguous input or a failed copy stops Setup and leaves the original intact.
- States: `Choose(reason) | Working(step, attempt) | Launched`. Every start begins in `Working(Starting)` without a window. The window opens only when that check fails or takes longer than 0.7 seconds, and a background start never opens it.
- Steps of an attempt: `Starting`, or `Downloading(bytes)`, `Installing(bytes)` and `Checking`, then `Opening`. The attempt itself starts the app and watches its first moments, so an app that dies while loading returns to `Choose`.
- `Downloading(bytes)` counts the bytes written across all parts of the installer, even when they finish out of order. If the server does not honor byte ranges, setup switches to a single download from the beginning.
- `Reconnecting(bytes)` follows `Downloading` when the connection is lost, for up to about half an hour, and returns to it when more arrives. Each unfinished part resumes at its next missing byte. A server that was never reached fails after one retry instead.
- An attempt owns the only channel it can answer on. Cancel, or closing the window, drops it. The attempt's thread then ends its programs with all their child processes and deletes the download and any part of a copy. A copy that was complete when its check was stopped stays, so trying again needs no second download. A stopped attempt can never answer for a later one.
- The state follows its attempt while the window is minimized. A failure then asks for attention in the taskbar.
- `Choose` offers the action that can help: a blocked runtime, a failed app start and a copy that Clarity has just installed are tried again without another download.
- Only one setup at a time may change Clarity's folder of copies (`copies.rs`). Another one waits up to ten seconds for it and then says that setup is running. A copy appears there by renaming, so it is whole or absent, and a copy that a program has loaded is never replaced or deleted. What a killed setup leaves is deleted by the next setup or start.

**Running copy, `Running`** (`instance_windows.rs`)

- Clarity runs once per profile. The running copy owns a named lock from before its window opens until the window is gone.
- Opening Clarity again asks that copy for its window and leaves when it has shown it, also from the notification area. A background start leaves without asking.
- Copies ask one after the other. However many are opened while the first one starts, each gets its own answer, and no link replaces another.
- A background start hides its window before it answers, so a click in its first moments still shows it.
- A link that Clarity is opened with goes to that copy in a file of the profile folder. The new copy writes it before it asks. The running one deletes it as it reads it, and answers when it has shown its window.
- When the running copy quits before it answers, the lock passes on and the new copy runs, with its link. It also runs when no answer comes within 30 seconds, beside one that hangs, and quits without waiting for that one. A copy that becomes the running one deletes a file that is still there and doesn't follow it.
- On Linux closing the window ends Clarity, so there is no hidden copy to bring back, and a link opens in a copy of its own.

**A window that ended by a fault, `Faults`** (`again.rs`)

- What draws the window can't go on when the graphics driver is replaced or gives up. Clarity then opens a new copy in its place, without taking the focus, and Home says what happened until its owner presses OK. A call or a room is not joined again by itself.
- `Faults(n)` counts the copies in a row that ended like this. The next one gets the count on its command line. A fault in the first minute adds one, a later one starts at one again.
- Each next copy waits 1, 2, 4, 8 and then 16 seconds before its window, since a new driver needs some time. After the fifth in a row nothing opens any more. A message says so, as it does at once when a first start gets no window at all.
- The old copy lets go of the lock of the running copy first, so the new one never meets it. Quitting opens nothing.

**Welcome and navigation, `Mode`** (`state.rs`)

- `Mode`: `FirstRun(step) | Main { screen }`. The app starts in FirstRun until it has an identity whose owner was asked for a name. Nothing leads back to it.
- `FirstRun`: `Name { wrong } | Code`, one short step each.
  - Name asks what others should call this person, and for the link that a friend sent or the address of a server. That field can stay empty where the app came with an address or one was in use before.
  - The link of another device needs no name, because that device brings it along. Its question is a sheet over Name, which stays until there is a name from that device or from the user. Linking needs an identity first, so there is one by then. The setting `first_run` brings Name back after a restart, and a name given then goes to that same identity.
  - `wrong` says why **Continue** did not go on: the name, the link, or a profile that could not be saved. It stands next to what it is about and goes away with the next change in a field.
  - Only the origin of an address is kept, so no link leaves its secret in the settings. A word alone is no address, because it can be a code. A build can suggest an address only for an unconfigured first run.
  - A name leads to Code, which shows the friend code. **Go to Home** opens Main at Home. Whoever closes the app at Code starts at Home the next time. Whoever came with a link skips Code and gets to the page that asks about it.
  - A link that was opened in a browser meanwhile fills in the field and waits for **Continue** like a pasted one.
  - Guests open the room link in their browser.
- A link whose server is not in use yet waits in memory: in the first run until the identity is saved, and later while the address in Settings is being changed to that server. `link_to_follow` hands it out once its server is in use, and forgets it when the user keeps another one.
- The rail, the sidebar, Home and the command palette share the Main navigation. Moving between screens dismisses the overlay and drops a server address that was only typed. Navigation, overlays and shortcuts stay unavailable during the first run.

`SettingsPlace` remembers the section while the app runs, and the screen that
Settings was opened from. Back and Esc return there once.

**Unread on Home, both clients** (`home.rs`, `features/shell/lib/unread-list-machine.ts`)

- `UnreadList` starts in `Summary` on each visit. It shows up to eight conversations, with mentions and direct messages first. **Show more** switches to `Expanded` and **Show fewer** returns to `Summary`. Neither state is terminal.
- The button stays after the eighth row so Tab reaches the first additional conversation. The roster supplies the rows and counts in both states. Reading a message elsewhere updates the list immediately. Leaving Home discards the choice.

**What may start: `decide`, `Starting`, `Leaving`** (`state.rs`)
- `decide(role, call, start)` is the only policy, and it is pure. It answers Proceed, Show, Refuse or Ask.
  - A hosted room that is still running refuses another room, because that would strand its viewers. A call may follow it once the user agrees to close it. Going back into a room that you left counts as opening one.
  - Joining the room you watch or the call you are in shows it.
  - A room and a group call never run together. Both use the user's sound and screen, so starting one while in the other asks first.
  - Moving to another voice channel asks only if that ends a shared screen.
  - Quitting asks before it loses a voice message or a screen recording that the server does not have, before it ends a call, or the user's own room for everyone in it. Otherwise it just quits, also while watching a room. Nothing else asks about a recording: a voice message stays in its conversation, and a screen recording goes on beside calls, shared screens and rooms.
- `Starting`: `Nothing | Asked(start) | Agreed(leaving, start)`.
  - Every entry point goes through it: Home, the sidebars, the palette, the Create and Join dialogs, a friend's Join, a tray notification, the Quick Share shortcut and voice channels. Quitting and restarting for an update use the same leave policy. The latest request wins.
  - The start holds what the user typed or chose, so a question in between never costs them that.
  - Agreeing covers exactly what the user was asked about. If something else is in the way by then, that is a new question.
  - Closing a hosted room takes a round trip, so Agreed waits for it. Only quitting doesn't wait for a server that is away: without its presenter the room ends there by itself. Moving a call replaces the old one and its shared screen in one step, so that starts at once.
- The button of a friend's room gets its label from the same policy (`way_in`): **Open** for the room you are in, else **Join**.
- Tests in `state.rs` cover every pair of role, call and start. `app_test.rs` checks the entry points on the whole app.

**Running session: `Session`** (`crates/clarity-desktop/src/state.rs`)
- States: `None | Hosting { link, view } | Watching { link, view }`. Each link lives inside its variant, so two sessions can never run at once. Each room view owns its own unsent draft, which is discarded on session replacement.
- While a session runs, one thing in the sidebar leads back to it from every screen: a row in the Home sidebar, a card at the foot beside the others. It has the state of the stage below its name, "Your room" or the host's name. While somebody asks to come in, your room says that first, with a red number. The title-bar pill stands on every page but the room's own while your screen is shared, in a room or in a call.
- Each desktop room message carries `ChatOrigin`. Local sends stay Sent. Incoming messages start Unread and become Read when the Chat tab shows the latest one in a focused window without a modal. The badge counts retained Unread entries. Eviction and session replacement discard those entries. What others write is also said once to somebody who listens, while the chat is open or when it opens again (`Told` in `room_panel.rs`).
- The message field derives `Draft` (`Empty | Ready | TooLong(over)`) from what is typed. A message that is too long stays in the field, with how many characters it is over.
- The host can answer only a current request in a connected, open room, above its stage or on Home. Both read the requests of `OpenRoom`. Each row binds input to its peer ID. Answering consumes the request through `RequestGone`, so a late click cannot approve a replacement, and the second click of a double click answers nobody.
- On both surfaces, **Let in** and **Decline** describe the caller by their proven code or warn that their name is unverified. Only confirmed contacts are labeled **Friend**.

**Room return, `RoomReturn`** (`state.rs`)
- `Home | Conversation`. Entering the room from the groups screen remembers Conversation, and leaving the room uses it once. The groups keep their place meanwhile, so nothing else has to be stored.
- A look at Settings or a conversation during the room changes nothing. Going to Home or Friends resets it, and so does losing the place, such as with another server or account.

**Settings: `SettingsPlace`** (`state.rs`, `settings.rs`)
- `SettingsPlace` is the open section, the screen Settings was opened from, and the server address being typed. One section shows at a time, and Clarity remembers which while it runs. Back and Esc return once, or to Home when a room ended meanwhile.
- A section that opens reads again what may have changed outside of Clarity: startup, the name of the chosen display, and a format check that failed. A section that closes drops a half typed address.
- A setting counts at once and is saved at once. `settings_save` is how the last save went. While it failed, every section says so and offers another try.
- Names under Profile are saved on Enter, which leaves the cursor in the field, when their field loses focus, when the section closes and when Clarity quits. They are never saved while they are typed. `typed_name` is the name as groups will see it. An empty one is right and clears it. A friend code is refused and not kept.
- `IdentityTrouble`: `Names(why) | Replacement(why)` or nothing. Names that couldn't be saved stay in their fields until a save works or the saved ones are typed again.
- `told_name_shows` in the settings file means that the owner of the display name knows that others see it. The first run and the field under Profile say so, so whoever chooses one there knows. The profile of an older version has no such record, and Home says it once.
- `FriendForm` is what became of the last code in the form on the Friends page: `Open | Refused(why) | Asked(code)`. Another code or another page starts over. The line about a request that was asked goes with the request, so it never speaks of somebody who is a friend by now.
- `CursorTo` names a field on another page that something leads to: the friend code for **Add a friend**, the display name for **Change name**. That field takes the cursor once, as soon as it is drawn.

**Server address: `ServerAddress`** (`settings.rs`)
- `Shown | Opening(text) | Typing(text) | Refused(text) | Closing`. Change opens the field with the address in use selected. Connect or Enter takes an address, or moves to `Refused` until the text changes. Cancel and Esc close the field, and Change gets the focus back. Another section or screen goes straight to `Shown`.
- Nothing connects to a new address before the user says so. Only its origin counts, so any link works too. It is encrypted unless `http://` is typed. The connections notice the new address by themselves.
- **Use** in the dialog about a link of another server opens the field with that server in it. An address that an older version saved with more than its origin is cut to it at the start.

**Windows Quick Share shortcut: `Hotkey`, `Press`, `Awaits`** (`quick_share.rs`)
- `Off | Listening(binding, listener) | Unavailable(binding, refusal, since)`. Turning Quick Share on registers the shortcut and leads to `Listening` or `Unavailable`. Turning it off releases it, and so does another binding. `ShareCheck` runs as soon as it is on. If this computer can't share, a press says why, and the next one checks again.
- Only one app can have a shortcut. A refused one is tried again every ten seconds, and at once when the binding changes, so Clarity takes over by itself when the other app quits. The refusal says whether another app has it.
- `Press` is what a press does now: `Share | Copy | Wait | Refuse(why)`. It shares in a new room, or in the open one once nothing is shared there. While something is shared or paused, it copies the invite again. While the press before is still at work it adds nothing, because that one says how it went. Whatever else is in the way a notice says: a question open in the window, a room that you watch, a server that can't be reached, or a room that is busy with something else. During a group call it brings the window to the front and asks, like every other start.
- `Awaits` is what a press that shares still waits for: `Nothing | Share | Sound(since)`. Once its share is on, it waits for the first measurement of the sound that goes along, two seconds at most. Then it copies the invite, and the notice says who can watch and what they get. So the notice never promises sound that nobody hears. While the server is out of reach nobody could join: a notice says that once, and the press goes on waiting.
- Whatever somebody decides in the window meanwhile, such as another source or Stop, takes the place of the press. A room that can't be opened or a capture that fails ends it too, and then a notice says so. The copy result or failure travels with the notice so it follows the same sound preference as other notifications.

**Closing the window and quitting: `Exit`** (`closing.rs`)
- States: `Stays | Leaves`. `Leaves` is terminal, and the only state that lets the window go.
- The close button, Alt+F4 and **Close window** in the taskbar all ask the same way. On Windows the window then hides and Clarity goes on in the system tray, with its call, its rooms and its messages. That needs the setting **Keep running when I close the window**, which is on at first, a tray icon to come back by, and a finished first run. Otherwise, and always on Linux, closing asks to quit.
- **Quit Clarity Share** in the tray menu, Ctrl+Q and the search ask to quit whatever the setting says. `Starting` handles that like any other start: it asks before a recording, a call or the user's own room ends, leaves that first, and then moves `Exit` to `Leaves`.
- A notice says what goes on without the window, and the first time that Clarity itself does. Minimize only minimizes.

**Background sharing and Settings** (quick_share.rs, tray.rs, settings.rs)
- Changing a binding releases the old listener and its queued presses. Each press carries the foreground window at that instant. Missing targets return to Settings before a room opens.
- Tray commands carry the room ID and sharing state shown when the menu opened. The current hosted room handles matching commands through its existing transitions.
- During a group call the tray shows the microphone and share state, derived from the call and share machines, and offers only Mute, Stop sharing and Leave call. These commands carry the call's ID. They still apply if the microphone or share changed while the menu was open, and never reach a later call. While watching a room it offers only Leave room, for that room.
- A screen recording shows beside any of these, with Stop recording first. That command carries what names the recording, and never stops a later one.
- The tray menu has three parts, made from the same state by one pure function: what goes on now, whether new messages are announced, and the app. It never offers to unmute. Quit is always there, because quitting asks first.
- With Quick Share enabled, a separate stop listener follows the live or paused room. A room change retires the old receiver. Idle releases it. A background launch requires an identity and a working tray before hiding. Taskbar recreation restores the current snapshot. Losing the icon makes the window visible.
- `Startup` (startup.rs): `Stale(before) | Asking { shown, then, reply } | Known(answer)`. Windows owns this setting, so Known becomes Stale when the section opens again and when the window gets the focus, and the row then asks. Every request has a reply channel of its own and only one runs. The switch shows a choice at once. One made during a request waits in `then` and goes out after the answer, so the last choice stays. What Windows answers has the final say. On Windows only the registered installation can offer the switch. It writes its own per-user Run entry for the launcher with `--background` and respects the user's Windows startup override. A portable copy stays unavailable.
- The main window delegates primary title-bar drags to the OS. A double-click toggles maximization. In a restored window the four edges and four corners each request a native resize in their own direction. The bottom-right grip marks the larger corner target. Maximizing or going full screen removes these targets.
- Attendance (tray.rs) starts Waiting. The first admission enters Occupied with this room and its peer IDs. A new ID wins over simultaneous departures. Renames and statistics do nothing. Muting suppresses alerts while the list keeps changing. Reconnecting takes a silent baseline on return. Losing the last viewer with auto-close enabled enters Grace for five minutes. Rejoining, a pending approval, reconnecting, another room or disabling auto-close cancels the deadline. Expiry emits one close and returns to Waiting. There is no terminal state.
- A live notification carries the contact and room IDs. Activation rechecks presence, friendship, pin, notification preference, current room and local session before joining.
- AudioScope selects Off, Filtered, All, Unsupported or one Application executable on Windows. The presenter resolves the filter against current processes. SoundCheck (sound_check.rs) moves from Idle or Reading to Measuring on request. The current channel supplies the Reading: how loud the loudest moment was, or why viewers would hear nothing and what to do about it. A scope change or dismissal drops the token and invalidates late results.
- CodecScan (settings.rs) starts when Settings > Video opens. A worker's private channel settles it into Ready or Failed. Opening Video again or **Try again** repeats a scan that failed. Ready stays until Clarity quits, or until **Check again**, which also finds what was installed since the start (`look_for_plugins` in `clarity-media`). A look that somebody asked for remembers what there was before, and its Ready says whether that changed until Video opens again. Nothing may use GStreamer while its list of plugins changes, so **Check again** is offered only outside of calls and of rooms that go on, and what starts meanwhile waits for the list.

**Stage interactions** (host.rs, room.rs, watch.rs)
- StageFit selects Fit, Fill or Native with a normalized focal point. Click selects Native, another click or F returns to Fit. With Pointer on, or with Shift, a click sends a point without changing zoom, and dragging draws. Only a picture that plays takes clicks, so nobody points at an old one.
- Pointer accepts points while enabled, replaces a visible marker after a short cooldown, and hides it after two seconds. Disabling or a share that stops drops the marker. Receipt accepts the first decoded-frame report once per hosted room. It holds the peer ID. The header resolves that peer's current name while connected. The audience button lists only connected viewers during a share. Admission creates a named card, connection or a first frame marks it connected, and departure removes it. Renames, measurements and connection updates for a departed peer are ignored.
- The optional StageSignal envelope travels on the peer data channel. Viewers can submit coordinates or acknowledge a frame. Only a presenter stamps and broadcasts a marker.

**Can this computer share: `ShareCheck`** (`share_check.rs`)
- States: `Unknown → Checking → Ready | Unavailable(problem)`. Hosting a room or turning Quick Share on starts it. It looks for the capture and encoding parts of GStreamer on its own thread.
- Only `Unavailable` stops anyone. The idle stage then says that screen sharing isn't available here and why, with Check again instead of Share screen, and Stats names the missing part. A check that dies counts as `Ready`, because sharing itself reports what is wrong.
- The answer belongs to the computer, so it survives from one room to the next.

**Hosted room: `HostPhase`, `Share`, `RoomSound`, `HostStage`** (`host.rs`)
- `HostPhase`: `Creating { offline } → Open(OpenRoom { share, closing, reconnecting, requests }) | Ended { end, opened }`. `Ended` is terminal. `Lost` is for a room that the server no longer has. A room that was left is `Creating` until the server lets this app back in, so nothing says that it is open while nobody can know. A new room opens as soon as the server has made it. One that Quick Share opens is `Starting` from the first moment, because what it shares is on its way.
- `Share`: `Idle | Picking { prior, ticket } | Starting { prior } | Live | Paused`. Changing the source keeps the current share until the new one starts, and a failed or cancelled pick keeps it too. Another source ends a pause. It is shown right away, and the old one never is again.
- `RoomSound`: `On { heard, told } | Off`. **Share sound** moves it at any time, and the session holds the sound back or lets it go at once. `heard` is the last measurement of this share, and before the first nobody knows what goes along. The icon of **Sound**, its bars and its words come from it in one place, so a look tells what the others hear now. A source that gives no sound although it was wanted is told once, above the stage (`told`). Which sound a room can have was chosen when it opened, and a room without any has no switch. While it is off, the source picker says so too.
- `HostStage` is what the stage, the header, the sidebar and the title bar read, so they can't disagree: `Ended | Opening | Closing | Live { picture } | Paused | Choosing | Starting | Idle`, the first that applies.
- LIVE in the header and green in the sidebar are one decision, `PresenterView::live`: a picture goes out and the server can be reached.
- Idle drops the preview, and frames that arrive while nothing is shared are dropped. The next share never starts under an old picture.
- A share that failed or stopped by itself leaves a `Problem` until it is dismissed or the next share begins. What the computer reported goes to Stats only. Whoever isn't looking at the window hears from a notice how a share ended that nobody there stopped, in a room and in a call: what was shared is gone, or the room, the call or its connection ended.
- A reviewed source name travels with its picker ticket. A stale result is discarded before StartReviewedShare. The local presenter echoes SourceApplied only after accepting the capture, before the Live update. A failed replacement leaves the confirmed name alone. Pausing keeps it and Idle clears it. Window titles stay out of signaling and redacted reports.
- A picker result starts sharing only while the share is still `Picking` with that result's ticket. Stop, Pause, Resume, Close and Ended invalidate the ticket, so a pick made after Stop never shares.
- `PresenterView::on(HostEvent) -> HostEffect` is the only transition. A CreateFailed ending before the room opens offers Retry. This dismisses the ended session and opens the Create dialog again. Invalid configuration, denial and unconfirmed closure never trigger automatic retries.

**Rooms you left: `LeftRooms`** (`left_room.rs`)
- **Leave room** ends the session and not the room. The server keeps it for as long as it said, counted from when it lost this app, and never past the end of the room itself (`PresenterView::stays_until`). It is offered only while there is such a time, and it asks first while something is shared or somebody is there.
- States of a room: `open` until its time is over, then nothing, or `closing` until the app loop has told the server. Home shows an open one first, with the seconds that are left, **Close room** and **Go back**. Closing takes it off the list at once and goes on in the background.
- **Go back** runs the room as it was opened, with the settings of now. Nothing is shared at first, a sound that was switched off stays off, and the chat starts empty. Whoever cancels before the server has answered finds the row on Home again. The server closes a room by its own clock. If it was faster, the page says that the room has ended.
- The list is never saved, because the secret of a room is not. After a restart nothing leads back, and the server closes the room.

**Watched room: `WatchPhase`, `WatchStage`** (`watch.rs`)
- States: `Connecting | AwaitingApproval | Negotiating | RetryNeeded | Live { recovering } | Ended(WatchEnd)`, alongside signaling, sharing and presenter presence.
- `WatchStage` derives the one thing that the stage says, and the sidebar and the title bar say the same. The first that applies:
  1. the end, which is final. A refusal after admission means that the server lost the room, for example when it restarted, and says so (`Lost`).
  2. `Watching`, with one `WatchBanner` over a picture that still plays. A lost server outranks an absent presenter, because without it nobody here can know how the presenter is doing.
  3. `ServerLost { picture }`. Nothing brings a picture back without the server, so there is no Try again. The last picture stays, dimmed, for as long as it is still what is shared.
  4. `Reconnecting { picture }` while the session gets the picture back by itself, with the last one in the same way, then `PictureLost` with Try again.
  5. `Joining` or `Waiting` to be let in, then `PresenterAway`, then what the presenter shares.
- A friend's room says how many are here, because the server tells friends. Nothing else does, so other rooms say nothing about it, and neither does a friend's while the server is out of reach.
- LIVE, and green in the sidebar, need a picture, a healthy link and a connected presenter: `Watching` without a banner. Controls for the picture are there only while there is one.
- Chat opens after admission. Idle clears the last picture and its marker, and late frames are dropped, so a new share never starts under the old one.
- Joining the same room again after it failed keeps the presenter's name, the name this user goes by there and the message that was being written.
- A friend's room goes by the friend's name, which stays after the end, when the friend no longer lists it. After the end their direct messages are one click away, unless the way back leads there already.

**Room notifications** ([`RoomAlerts`](../crates/clarity-desktop/src/notice.rs))
- Each visit begins in `Listening`. `CaughtUp(next)` remembers the next message number even when the chat drops old entries. An unread incoming post produces one alert for the batch. In a focused window `Review(next)` first gives the visible chat one frame to mark it read. Sent and read posts stay silent. Pause, opt-out or disabling room chat advances the cursor silently.
- The bell switches to `Muted` for this visit. Returning to the end forgets everything received while muted. Room requests, audience changes, first-frame notices and automatic share interruptions also stay quiet. The room's audio, people, messages and unread state keep working. Leaving discards the machine.

**Room screen: `Panel`, `Sheet`, `Focus`, `DataSaver`** (`room_layout.rs`)
- One layout serves presenter and viewer. `RoomUi` holds what it remembers between frames, with the [`Placement`](#shared-screens-in-rooms-and-calls) of the picture. A new session starts it over.
- `Panel` keeps its tab, and whether it is open for each `Place`: `Beside` the stage from 1100 points on, `Over` it in a smaller window and while the picture has the window to itself. It starts open beside the stage and closed over it.
  - A room that has ended keeps the tabs that still have something to show, until its page is left: Chat without the box to write in, and Stats, whose last minute stands still. Nobody is there any more, so People goes. A tab that has nothing left closes the panel, and nothing opens by itself. Whoever was never let in has no panel.
  - Over a picture that has the window to itself the panel is a `Card` of at most 300 by 420 points, which people move by its grip. It starts in the lower right corner and always lies whole between the title bar and the controls. A drag that goes past an edge keeps the mouse on the same point of the grip.
- `Sheet`: `None | Details | Leave | Close | Remove { peer_id, name }`. The end of the room closes it.
- `Focus` names the control that takes the keyboard when the one it was on is gone, such as the same answer for the next person at the door. `Step` stands for whatever comes next: Share screen or Back to Home on the stage, or else the button for the chat and people. It waits while the room offers nothing, is forgotten when the keyboard or the mouse is used elsewhere, and never follows from a text field.
- `DataSaver` repeats the request for a smaller picture on every new connection, because the sender forgets it with the old one.
- A new frame draws the app once, and only while the stage is on the screen. On another page or in the tray only the first frame of a share is taken, so that LIVE is right everywhere and the app rests.
- In theatre the title bar comes and goes with the controls, except above a notice. A room that fills the display has none.
- Esc closes the top-most thing only: a menu, then the panel over the stage, then theatre or full screen.

**Overlays: `Overlay`** (`state.rs`)
- `Overlay`: one at a time, `None | Palette | Create | Join | Elsewhere | Busy | Leave | SourcePicker | ReplaceIdentity | RenameFriend | RemoveFriend`.
  - Editing a palette query resets the highlighted row. Arrows move within the filtered list. The highlight belongs to what the row stands for, so it moves along when the list is sorted anew, and goes to the first row when its own is gone. It follows the pointer only while that moves. With focus in the field, Enter activates only an existing result. **Clear search** empties the field and returns focus there. **Cancel** and Esc close the palette.
  - The palette reads a pasted link, the code of an invitation or of another device, or a friend code as its first result and does nothing before that is picked. Even then it only opens the page or sheet that asks, because joining tells the group about you, and a linked device can do everything there.
  - `Join { draft, wrong }` takes the same. The link of a room is joined from here, and the rest leads to where it is asked about. `wrong` says that the draft can't be read, until it changes. `pasted.rs` reads links and codes for every field, and hides the ones that let somebody in like a password.
  - `Elsewhere(link)` explains a link of another server. An invitation can open in the browser. **Use** its server goes to the address in Settings, where nothing changes before **Connect**.
  - `Leave { leaving, then, back }` asks before a start ends a call, a shared screen or a room. Staying, Esc and the thing ending by itself all return to the dialog the start came from, with everything typed in it. Agreeing hands over to `Starting`.
  - Create starts with the access of the last room and with the text or motion of the settings. While the access is **Friends only** and there are no friends, it starts with **Ask me first** instead and leaves the setting alone. A choice that nobody could join says so and creates nothing.
  - ReplaceIdentity stores the reviewed public key. Cancel dismisses it. Confirmation consumes the review and acts only on the same identity.
  - RenameFriend and RemoveFriend hold the code of the friend, so a list that changes beneath never changes whom they mean.
  - Shortcuts are inert under a modal and during first run.
  - Esc closes one layer.
  - `SourcePicker` holds the [list of what to share](#shared-screens-in-rooms-and-calls) in a room on Windows. It says who can watch and which sound goes along, derived from the running room, including an explicit full mix. It closes when its pick ends. On Linux the picker of the desktop opens instead.

**Menus, popovers and sheets: `Stack`, `Stage`, `Within`** (`ui/layer.rs`)
- `Overlay` decides which dialog the app shows. `Stack` knows every open layer of a window, bottom first, and decides what the keyboard does in it. Only the top layer gets keys, and the app sees Esc only while nothing is open. A layer is in front of what it was opened from.
- `Stage`: `Opening | Open(rect) | Dismissed(rect)`.
  - A layer is `Opening` in the pass that measures it, which nobody sees.
  - Esc closes the top menu or popover. It moves a sheet to `Dismissed`, which the owner reads once and answers by closing the sheet or keeping it. A panel with a search asks for its Esc in the same way while there is something in the search, and empties that first.
  - There is no closed state. A layer leaves the stack when something in it is picked, when a press lands outside it, or when its owner stops drawing it. A menu also leaves once its trigger is out of sight for two passes in a row, because a row that changes may be laid out wrong for one. A press never closes a sheet, its backdrop reports the click.
- `Within`: `Due(control) | Idle(control) | On(control)`, where focus is inside a layer. Sheets, and layers opened from the keyboard, start `Due`, so focus is inside from the first frame. A sheet keeps focus until a click takes it away.
- One press of Esc, Enter or Space does one thing, however long the key is held. A layer that closes from the keyboard returns focus to the control it was opened from, and a panel that writes returns it to its text field. A frame never says that focus is on something it did not draw, because a screen reader would bring the app down with that.
- Some people press everything twice. When a press takes away what it was on, such as "Send" or an emoji in a panel, the second one within 0.4 seconds does nothing (`ignore_second_press`). For the pointer it has to be in the same place.
- When that control is gone, its `heir` gets the focus: the same button of the row that took its place, else of the row above, else the nearest control, else what came next. It is on the same page, in the same list or in the same popover, which `keep_focus` marks out. Without that mark there is none, or the button that closes the window could be the nearest one. `keep_focus` also passes the focus on for a row that leaves its list without a question. It acts only after the user's own keyboard command on that row. A click leaves no focus, and a row that somebody else took away passes nothing on. A control that is still there but turned off, such as "Up" on the first row, passes the focus on in its own row.
- Without an heir, and on a page that the keyboard led to, the title of the page gets the focus (`starts_here`). A screen reader says where that is, no key does anything there, and Tab goes on below it. A click leads to a page without any focus.
- A window that closes loses its stack, so nothing is open or held in it when it opens again.

### Shared screens in rooms and calls

A screen looks and works the same in a room and in a call. `screen_tools.rs` has one set of controls, words and keys for both.

**What to share: `List`, `Choice`** (`share_picker.rs`)
- A click only chooses, and the button shares it, because one wrong click must not show anybody the wrong window. A double click does both. The list has the screens and windows of this computer with a picture of each, made when it was asked for. On Linux the desktop has a picker of its own, which asks which one.
- `Choice`: `Nothing | Made(place) | Gone`. The list looks again on request and when the window has the focus again. A choice stays when what was chosen is still there: a window by its target and application, whatever its title says by now, and a display by everything that is known about it. Else it is `Gone` until something else is chosen. A minimized window has no picture to send, so it counts as gone and can't be chosen.
- Sharing looks for the choice in a fresh list once more. It shares the fresh entry, or moves to `Gone` and shares nothing.
- The list owns the receiver of its pictures. The worker that makes them one by one stops when that is dropped, so none is made after the picker has closed. Its debug output leaves out the titles of windows, so none ends up in a log.
- `Recent` keeps the last two things that were shared, in rooms and calls alike. They stand first the next time and are never saved.

**Where it is shown: `Placement`** (`placement.rs`)
- `Stage | Theatre | Full | Window(size, full, on top)`. Every screen starts on the `Stage` of its page. `Theatre` gives it the window of the app and exists in rooms only. `Full` also fills the display. `Window` is a window of its own in the shape of the picture. It stays open on every page and remembers whether it fills the display and stays on top. Every way back leads to the `Stage`.
- **Open in a window** starts a normal resizable window. **Picture in picture** starts a compact window with **Keep on top** enabled in the first free corner. The corner sets its initial position only. Each of four subscriptions owns its own window and close action. Closing it returns just that picture to the stage. `Stop watching` retires its subscription.
- The screens of a call stand there in the order they were chosen, as in the browser. One more moves none, and one that comes back from its own window stands where it was.
- At most one screen has the app's window to itself. The next one takes its place, and leaving the page ends it.
- A window that is minimized or in the tray takes no pictures, so the engine decodes none for it. A screen in a window of its own goes on meanwhile.
- A pause keeps the place and the shape of the last picture. The end of the screen and a replacement drop it, so a late close can't move the next one. So does a lost connection in a call, where every screen is announced again. A room only waits for its presenter.

**How loud it is: `Volume`** (`volume.rs`)
- `Playing(percent) | Dragging(percent) | Muted(percent)`, for each person in a call and for each watched screen. A microphone starts at the level saved for that friend code, or 100. It can go up to 200. Screens start at 100 and go no higher.
- Dragging the slider only previews. Releasing it commits the level. Only committed microphone levels follow a person into other calls on this device, scoped to the listener's account. A saved zero is silent. Returning to 100 removes the override.
- Muting keeps the percentage for later. The local mute ends with this participant. A new sound of the same screen keeps the screen level but drops an unfinished drag.

**Controls over a moving picture: `Attention`** (`ui/tools.rs`)
- `Awake { until } | Asleep`. A movement of the pointer, a key or a control in use wakes them for 2.5 seconds. Without a sign they fall asleep, and at once when pointer and keyboard are somewhere else.
- Asleep controls stay in the Tab order and for screen readers. A click only wakes them, because nobody sees what it would hit.
- A picture that has a window to itself starts Awake, to show the way out, and hides the pointer while Asleep.

### Feedback and presence

**Copy buttons: `Copying`** (`ui/feedback.rs`)
- `Ready | Copied { until }`. A button that was used says "Copied" for two seconds. Using it again starts over.

**Letters that the app has no font for: `SystemFonts`** (`system_fonts.rs`)
- It rests, or it is `reading` the font of one script. A letter on screen that no font has starts it, such as one of a Japanese name. A thread reads the file, so no frame waits for it.
- What else is missing waits until that font is in use, because it may have it: a Japanese one has Chinese signs.
- It looks for each script once, and the answer is final. Without a font its letters stay empty boxes.

**Somebody at the door: `Doorbell`** (`notice.rs`)
- `Quiet | Rang { room, at } | Alone { room, at }`. It decides when somebody who asks to come into your room is told outside the window: once, until you have the window in front of you. Everybody else who asks meanwhile doesn't ring.
- `Alone` means that nobody asks any more. The next one rings, but not sooner than a minute after the last time, so nobody can keep a computer ringing by asking over and over.
- The window in front of you and another room lead back to `Quiet`.
- Like the notice for new messages it has fixed words, because others may see the desktop, too. **Somebody asks to join my room** under Settings > Notifications turns it off.

**Windows notification sounds** ([`Sounds`](../crates/clarity-desktop/src/notification_sound.rs))
- `Silent | Ready | Waiting(alert, deadline, reply) | Playing(alert, deadline, speakers, player) | Cooling(alert, deadline, speakers) | PreviewFailed`. No terminal state. It starts `Silent`. Allowing sound brings it to `Ready`. **Off**, deafen, a call still connecting, a silent room being watched, recording and sharing the full output mix return it to `Silent`, retiring any reply or player.
- A tray notice, an in-app event or **Preview** takes `Ready` to `Waiting`. Windows audio is disabled on visual notices. A refused notice cancels its associated sound. Audience, call and in-window interruption cues can play without a balloon. The Shell must allow automatic sounds, as must the notification mode and app setting where available. **Preview** plays the selected cue locally and sends no notice.
- Each request has a private reply channel. A worker reads an embedded clip. Only the current reply can start `Playing`, on the selected call speakers. Automatic alerts expire after one second. An explicit **Preview** allows up to ten seconds for the first GStreamer plugin scan. A refused, lost, expired or disabled automatic alert returns to `Ready`. A change of speakers retires the player. Replacing a room retires its sounds, including a late answer for its doorbell. Unrelated alerts keep their turn.
- When the current player ends or fails, an automatic sound enters `Cooling` for the rest of the two seconds from playback start. At the deadline both `Cooling` and a stalled automatic player return to `Ready`. A change of speakers clears the interval.
- A viewer change, join request or interruption can replace a lower-priority alert while `Waiting`, or during `Cooling` at least 650 ms after playback started. A new alert never cuts off a playing melody. A first frame within two seconds of the join stays silent. Other bursts are discarded. Visual notices, message subscriptions and the doorbell keep their own rules. Nothing replays on resume.
- Turning off message sounds leaves visual alerts on. A change of group scope retires an anonymous pending message sound. The call ID, connection, local group and voice mutes and category switches are checked before playback. A watch cue for a call also requires a live local screen.
- Settings shows **Loading preview…** while a preview waits. Selecting a different sound cancels the pending preview or clears its error. A preview that has started plays through to the end and returns to `Ready`. If it fails or times out, `PreviewFailed` explains the problem in Settings. It accepts a retry or a new alert just like `Ready`.

**Color emoji: `SystemFont`** (`color_emoji.rs`)
- `Reading | Ready(font) | Missing`. A thread reads the emoji font of the system at the start, so no frame waits for the file. It answers once, and the answer is final.
- Emoji have one color unless the font is `Ready`. What this font does not have in color stays like that too, such as the flags of countries on Windows.
- A frame draws new emoji for 6 ms at most. The others follow in the next frames, and then the app rests again. No frame waits for an emoji that can't be drawn. It keeps one color.

**Who is here: `Live`** (`live.rs`)
- `Unknown | Known | Doubted(since)`. Friends and groups have a connection each to the same server, and each has one of these. A lost connection is often back at once. For 1.5 seconds it changes nothing.
- After that it is `Unknown`, and what the connection told about others is forgotten: which friends are online or have a room open, and in the groups who is online or in a call. So no page needs a condition of its own. Nobody has a dot then, the members of a group stand in one list, and the row of a friend shows the code. Not knowing is not the same as offline. Only the call you are in still knows who else is there.
- The groups, their names, unread marks, drafts and requests stay. A first connection that fails counts at once.
- For the groups only a list makes it `Known`. After an outage another command can be answered first, such as "Try again" on a page, and that says nothing about who is here. The page keeps saying that it waits until the list is there, a moment later.
- A friend request is an entry in the list of friends, so without a connection it waits for the next one. Until then the contact is `unsent`, also after a restart, and every page that shows it says so.

**Presence link: `Binding`, `PresenceLinkState`** (`presence.rs`, `state.rs`)
- States: `Off | InvalidServer | Running(PresenceState)`. The row under Settings > Server and network tells every state apart.
- A lost connection waits half a second and later up to ten between two tries. **Try now** ends the wait, and so do the groups when their own connection works again.
- `Binding` transitions from `Off` to `Bound { server, key }` on identity creation and returns to `Off` on removal. Changing the configured server or the saved public key retires the old signer, discards pending presence events, resets the view and starts a fresh subscription. Renaming the device or failing a rotation leaves the binding unchanged.
- The new link announces a hosted room only on its original server. Switching servers cannot forward the previous room's presenter credential.
- `learn` confirms contacts that presence reveals and saves the names they chose. A friend whose app tells no name keeps the last one.
- Tests in desktop `presence.rs` cover binding, learning and room routing. Native `tests/presence.rs` checks retiring a signer while a handshake is stalled.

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
- `VideoLimit` (`Normal | Reduced`) exists once for the whole broadcast and once for each viewer. A viewer gets the stricter of the two, at most 5 Mb/s when reduced. A change applies at once, and to viewers who join later.
- Its lock is taken before the viewers lock, so a pause can't miss a valve being installed.

**Video branch: `VideoBranch`** (`broadcast.rs`)
- States: `Pending | Attached(AttachedVideo) | Unavailable { reason }`.
- An install registers its elements for error attribution before it joins the pipeline, and taps the tee last.
- Every failure rolls back through one path. An install error can't end the broadcast for other viewers.
- Stats report a codec only while `Attached`.

**Audio head: `AudioHead`** (`broadcast.rs`)
- States: `Absent | Plain { source, kind } | Mix | Degraded { reason, remains, retry_at }`, under one lock with the mix targets.
- The presenter can hold the sound of a room back. The head is silence then, whatever is shared, and nothing is captured. Letting go builds the head for the current source at once. Swapping sources and retries keep it held.
- A decrease in interruption or concealment counters starts a fresh viewer diagnostics history so the previous baseline cannot mask a new glitch.
- A capture error leaves video and chat running. While live, the presenter retries a degraded head with an existing audio tail after ten seconds. A failure schedules the next attempt. The current source mode and stream targets are preserved. Swapping sources replaces the deadline and stale element errors are ignored.
- The presenter's outgoing audio display derives from the installed head and its attached application sources. A failed application leg is removed only if the failed element still belongs to it. A degraded head supplies the capture error. The meter samples the shared PCM before encoding and treats samples older than half a second as silence.

**Playback: `Life`, `ChatLink`, `Volume`** (`crates/clarity-media/src/playback.rs`)
- `Life`: `Open → Closed → Ended`, or `Open → Ended`. An error inside the connection and the end of all streams mean `Closed`: the presenter's goodbye arrives as either. An error of what decodes or plays means `Ended`. Each is reported once.
- `ChatLink`: `Pending(queue) → Open → Closed`. A viewer has one, and the presenter has one for each viewer. What either side writes before the channel is open goes out when it opens. Opening and draining happen under one lock, so no message is stranded.
- `Volume { level, element }`: one lock, so a level set while the sink attaches is not lost.

**Recording: `Take`** (`crates/clarity-media/src/record/take.rs`)
- States: `Loading → Opening { since, awaits } → Running → Ending { ended } → Writing → Done | Refused`. The last two are terminal. A recording is refused when it ends before it began, when nothing has begun five seconds after its devices started to open, and when its file would have nothing in it. A recording of the screen needs a picture.
- No device opens once it was stopped: the thread asks before every step. A driver can keep that thread for long, so the five seconds also count whenever the interface reads the state.
- The first sound begins a voice message. The first picture begins a recording of the screen, but not before the first sound of its microphone has passed the cleanup.
- It ends when somebody asks, at its longest, before the file is too large, and when a source is lost. A microphone that delivers nothing for three seconds is lost too. The first reason counts, and the file is complete whatever it was. What comes from before the end is still kept, for which nobody waits longer than three seconds. Words arrive after they were said, so with a microphone the sound ends 300 ms later.
- `Arrival` in `record/arrival.rs` keeps the time of a microphone close to the clock. Its source alone would be wrong for good after its device stopped for a while.
- The larger the file is for its length, the coarser its pictures get. Where that is not enough, some are left out.
- `Recorder` in `record.rs` owns the thread that opens and closes the devices. The interface draws `Recording`, which shows this state and is never set by anybody else. Dropping the recorder closes the devices and keeps nothing.

**Pictures of a recording: `Film`** (`record/film.rs`)
- States: `New → Rolling { last, due, key }`. No state is terminal.
- It takes up to 30 pictures a second, however many come. A picture becomes a key frame when the next one might come more than two seconds after the last key frame.

**Playing a clip: `State`** (`crates/clarity-media/src/clip/player/state.rs`)
- States: `Waiting { turn, at, then } | Playing { turn, at, since, began } | Paused { at } | Ended | AtEnd { since } | Failed { at, why } | Closed`. A new player is `Paused` at the start. `Closed` is terminal.
- `Waiting` makes sound and picture ready at one place. Then it plays, or shows the picture and is paused. Every start, every seek, another speed and another way for the sound go through it.
- A place replaces the one that was waited for, so dragging along the bar queues nothing up. Each one has a new turn, and what the player's thread says about an earlier turn changes nothing.
- While it is `Playing`, the place follows what the speakers have played, and the pictures follow the place. Without sound a clock does.
- `Paused` closes the speakers and keeps only the decoder of the pictures. `Ended`, `AtEnd` and `Failed` keep nothing. None of them wakes the thread.
- `play` starts over where nothing is left to play, and tries again after a failure. A seek from `Ended` or `Failed` is paused there.
- `AtEnd` is an end that came within two seconds after the clip began somewhere. Whoever drags along the bar often touches the end, or stays close to it until it comes. So a seek in the next two seconds plays on. A later one is paused.
- The interface sees `PlayerState`, which is derived from it. To it `AtEnd` is an end like any other.
- Tests in `state.rs` cover every transition. Those in `player/tests.rs` play real clips.

**Speakers of a clip: `Hearing`, `Device`** (`clip/player.rs`, `clip/player/speakers.rs`)
- `Hearing`: `Closed | Open | Lost { output, since }`. They open when the clip starts, stay open when it goes on somewhere else, and close when it is paused or over. Lost ones are tried again with another output, or when the clip starts somewhere at least two seconds later.
- `Device`: `Opening → Open → Lost`. Lost is terminal. The next try has speakers of its own.
- Without speakers a video goes on in silence. A voice message fails and says why.
- A clip joins the mix of a call that plays through the same speakers. Echo cancellation takes only that mix out of the microphone, so the others would hear a clip that plays beside it. When a call begins or ends, the player waits once more and the sound goes the other way.
- Sound has a number. A seek raises it, so nothing from the place before is heard any more.

**The newest picture of a stream: `Look`** (`playback.rs`)
- `Read | Unread(frame, since) | Unseen(frame, back)`, for each watched screen of a room or a call. The engine puts every frame there, and the window that shows the screen takes the newest one. A frame that nobody takes for two seconds makes it `Unseen`: every window that would show it is minimized or in the tray, or shows something else.
- Nothing is decoded while it is `Unseen`. Packets, statistics and sound go on.
- A look leads back to `Read`. It gives the last picture and runs what the engine left for this moment, which asks for a frame that needs no earlier one. Discarding the picture after a pause isn't a look.

**What a room decodes: `Gate`** (`playback.rs`)
- `Open | Resting | Waiting(asked)`, moved by each frame in front of the video decoder. `Resting` drops them while nobody looks. After a look it is `Waiting` for a frame that needs no earlier one, asks for it every second, and opens with it.
- A call lets go of its decoder instead, and the first packet after a look makes a new one. In a room the decoder shares a pipeline with the sound, which must not stop for that.
- With the native overlay on Wayland the system shows the frames by itself. Nobody can tell there whether somebody looks, so all of them are decoded.

**Pictures without a smear: `Gate`** (`crates/clarity-media/src/repair.rs`)
- States: `Waiting(due) | Open(due) | Resting`. One stands in front of the decoder of every watched screen, in rooms and in calls.
- A lost packet is asked for again and usually comes in time. The gate doesn't notice that. When the wait for one is over, the last good picture stays, and only a picture that needs no earlier one opens the gate.
- A picture that could harm the decoder counts as missing (`is_harmless`). Whoever shares a screen decides what is in it, and some values would end the whole program of everybody who watches. The same reader checks the files of voice messages and videos (`clip/frames.rs`), with a lower limit for the size.
- It asks for that picture at once, and again every 500 ms as long as packets come and none was whole. Requests keep that distance after it opened, too. Nothing else asks: what a depayloader or a decoder asks for goes through the gate.
- A presenter in a room begins with a whole picture by itself, so the first request waits 500 ms. In a call it goes out with the first packet.
- It rests while nobody takes the pictures out of the `FrameSlot`, and asks as soon as somebody does. A room keeps its decoder. A call ends it, and the next one gets a gate of its own, so that late pictures can't open that.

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
- `resumeNow()` replaces a working socket at once. Only a resume can ask for a new offer (`needsOffer`), so a viewer whose connection is closed uses it.

**Viewer: `ViewerPhase`** (`features/viewer/session/viewer-machine.ts`)
- States: `idle → joining { retrying, friendsOnly } → pending { sharing, reconnecting } → admitted { media, presenter, sharing, reconnecting } → ended { reason }`. A failed end also carries its `failure`: the server's code, or `lost`, `unsupported`, `friends-only` or `not-on-list`.
- `media` comes only from `RTCPeerConnectionState`. `closed` arrives only when the browser closed the connection itself. Chrome does that to every connection when the computer goes to sleep, and tells it with `signalingstatechange` alone. It counts as `recovering`, and the viewer asks for a new offer at once.
- `presenter` is seeded from the snapshot on every authentication.
- `ended` ignores every event and tears down media and signaling. Asking again starts a new session.
- An offer whose SDP session id changed (the presenter rebuilt the peer) replaces the viewer's `RTCPeerConnection` (`viewer-peer-connection.ts`).
- `viewerView` (`features/viewer/components/viewer-view.ts`) turns the phase and the `Picture` into what the page says: the form, one message on the stage, or the picture with at most one warning over it. `LIVE` comes from the same answer. It shows only while the picture moves and nothing is wrong, so it never stands next to a reconnecting notice.

**The viewer's picture: `Picture`, `ViewerSound`, `Framing`** (`features/viewer/components/*-machine.ts`)
- `Picture`: `waiting → showing { width, height }`, with `held` while the browser wants a press before it plays. Only a frame of the stream it holds makes a picture. Events of another stream change nothing.
- `ViewerSound`: `on | muted | blocked`, each with its volume. `blocked` is the browser's doing. It is offered as "Turn on sound" and never saved as a choice.
- `Framing`: `fit | fill | actual { zoom, from }`. A press on the picture goes to `actual` and the next one goes back to where it came from. With the picture focused, Enter or Space presses the center of the visible picture. Arrow keys pan in actual size. Shift+Enter places a marker at the center.

**The room page: `StageView`, `StageBar`, `RoomPanelState`, `ChatFollow`** (`components/room/*-machine.ts`)
- Presenter and viewer share these. The page keeps one of each and drops them on leaving.
- `StageView`: `page | theatre | fullscreen { back }`. The browser decides about full screen, and `entered` and `left` report what it did.
- One Esc closes one layer: a menu or dialog, then a panel over the picture, then theatre.
- `StageBar`: `shown { since } | hidden`, for the controls over the picture in theatre and full screen. Only the timer of the current `since` hides them, and not while the pointer, the keyboard or an open menu uses them. A tap on the picture shows or hides them. Each screen that you watch in a call has one of its own. It counts only what happens on that picture, and the tools leave with the pointer. While that screen has no picture, because it is paused or on its way, they stay.
- While Pointer is active, taps place markers and the viewer controls stay visible so Pointer can be turned off.
- `RoomPanelState`: `resting | called | dismissed`, with the tab. Beside or below the stage it shows by itself. As a drawer or a card over the picture it waits to be called. A change of layout ends `called`. The toggle stays available after a resize, including on phones. Where the floating card has room to move, dragging and the **Move panel** menu both keep it above the controls.
- Its `read` is the last chat entry that was on screen. Only a visible chat moves it, and never back. Later messages from others count toward the badge.
- `ChatFollow`: `following | reading { seen }`. While someone reads further up, new messages do not move the list and count on "Jump to latest".
- The session's `ChatLog` owns the unsent draft, so it survives a closed panel. A new session starts without it.

**Per-viewer video and adaptive content** (broadcast.rs, presenter-connection-manager.ts, content-machine.ts)
- Each peer starts with normal video. A reduced request limits only that peer. Normal restores the current adaptation decision. Native VideoRate compares both target and peak against the attached encoder’s last settings, retains the requested rate across encoder attachment and clamps both target and peak to 5000 kbps when reduced. Audio is independent.
- Adaptive browser Motion starts with zero still samples. Four consecutive samples with at most 2% change select Detail. At least 10% change selects Motion immediately. Replacing the source discards its samples.
- Browser picture-in-picture follows the document's active video element. While a screen is paused or cut off, a few words take the place of its picture there. Only leaving the room, an ended share, **Stop watching** or the person closes that window.

**Viewer pointers and frame receipts** (lib/webrtc/pointer-machine.ts, viewer-session.ts)
- Disabled ignores points. Enabled accepts a point from a live stream. Shift-drag appends at most 32 samples, starting a fresh trail on a name change or a gap of 300 ms. Only the current visible marker can expire. Source changes and disabling clear it.
- The viewer reports its first rendered frame for the current stream. The presenter's receipt goes `waiting → received { peerId, name } → dismissed` once per session. The header names that viewer for four seconds, and only while the picture reaches them.

**Viewer name editor: `NameEditor`** (`features/viewer/session/name-editor-machine.ts`)
- States: `closed | editing { draft, error? } | saving { draft, requestId }`. It opens with the current name, or with the one this browser suggests. A save settles only on its own reply, or from the next authentication's snapshot.

**Presenter capture: `Capture`, `SharingSync`** (`features/presenter/session/capture-machine.ts`)
- States: `idle → acquiring { op, from } → live { stream } → suspending { op, target } → paused { by } | idle`, with `ended { reason }` terminal.
- `by` says who paused, `you` or the `source`. `reason` is `closed` or `expired`, and the first one stays.
- Acquisition checks video after sender replacement. An ended track follows `FAILED`, releasing senders and restoring idle or paused.
- A suspend always completes locally; only the server sync waits for signaling.
- Every authentication re-announces the state the capture implies.
- Each capture lifetime has an abort signal. Stopping invalidates pending picker results and stops replacement tracks immediately. A cancelled swap cannot attach tracks to later peers or adopt its source.
- **Share sound** turns the captured sound track on or off. All connections send that one track, also those made later, so nobody hears it from then on, and it comes back without another question from the browser. Sound that ends while the picture goes on is missing from then on, which `SOUND_ENDED` tells. The icon and every sentence about sound come from one `sharedSound`: `on`, `off` or `missing`.
- Header, stage and controls render from one `presenterView` of `Capture` and the connection (`features/presenter/components/presenter-view.ts`). `LIVE` needs a live capture and a connected server. Presence announces what `Capture` implies.

**Presenter notices, connection and viewer limit: `NoticeState`, `PresenterConnection`, `ViewerLimitChange`** (`features/presenter/session/*-machine.ts`)
- Notices: failures of approve, reject and kick are matched by request id and shown only while that action is unsettled.
- Connection: `connecting | connected | reconnecting { since } | rejected { reason }`. It gates the controls that need the server; Pause and Stop never wait for it. `rejected` also covers a page that was `replaced`, because the room is open in another tab now. It stops sharing and offers **Use this tab**, which takes the room back.
- Viewer limit: `settled | sending { requestId, limit } | failed { reason }`. A choice is sent as soon as it is picked and shows while it is on its way. Otherwise the room's own limit shows. A late reply to an earlier choice changes nothing.

**Rooms you left: `KnownRoom`** (`lib/rooms/left-rooms-machine.ts`)
- The server closes a room some time after its presenter went away. Until then the browser lists it, with the time when it closes. **Leave room** puts it there, and so do another page and a closed tab. After a lost connection the time runs from the loss. It never goes past the end of the room itself.
- The room leaves the list when a page runs it again, when it is closed or refuses you, and when its time is over. The storage of the browser holds the list, so a reload and the other tabs know it too. Every change starts with what is stored, and time alone writes nothing there, so a tab that wakes up late can't undo what another one did.
- States: `running { page, closesAt }` or `left { closesAt }`. The same room can be open in two tabs, but the server knows only the one it let in last, and tells the other one nothing. `page` is that tab. Only its going away lists the room. The other one sees there that it was replaced, and gives the room up.
- Home shows such a room with the seconds that are left, **Close room** and **Go back**. The way to Home is marked as for the room of a friend, also on Friends. Guests have no Home. While they have such a room, everything that needs an identity leads them to `/welcome` instead of the first run, and it shows there.
- **Close room** takes the room off the list at once and tells the server in the background. Without a connection it goes on trying until the server has closed the room itself.

**Presenter per-peer recovery: `PeerRecovery`** (`features/presenter/webrtc/peer-recovery-machine.ts`)
- States: `healthy | restarting { attempt } | stalled { attempt } | rebuilding`.
- A failure, the viewer's restart request and the manual button all fold into the one restart in flight.
- A restart that can't be signaled stalls and resumes on the next authentication.
- A connection that the browser closed (`CLOSED`, see `ViewerPhase`) is rebuilt from every state, because nothing restarts it. While the server is out of reach the viewer has no connection. The snapshot of the next authentication creates it again.

**Shell overlay, search and room creation: `ShellOverlay`, `Palette`, `CreateRoomFormState`** (`features/shell/lib/overlay-machine.ts`, `features/shell/lib/palette-machine.ts`, `features/room-creation/components/create-room-form-machine.ts`)
- One overlay at a time: `none | palette { entry } | create-room | add-friend { code }`. `entry` says whether the search opens for words, or for a link or a code. `code` is a friend code that was pasted into the search. Only an identity can ask somebody, so without one every way to add a friend leads to the first run instead, and a room doesn't offer it. While one of the two dialogs is open, the shortcuts for the search, the other dialog and other pages do nothing.
- Inside the search, `Palette` moves from `search` to `link`. An `invalid` link stays editable. Clear edits the current field to empty and focuses it. Back and Esc clear the link and return to `search`, or close a search that was opened for a link. **Cancel** closes either view. Room shortcuts and Esc affect only the palette while it is open. Ctrl/Cmd+K still toggles it. The selection is the ID of a result, because results move while the search is open. When that one is gone, the first one takes its place. Closing discards the query.
- Phones and tablets omit **Create a room** from the suggested actions. Searching for it explains that sharing requires a computer.
- What the search lists is worked out each time (`palette-items.ts`) and kept nowhere. Before anything is typed, that is where you were last, what is new, people, the rooms and calls that go on, and actions. Each stands there once, and the place on screen not at all. After a reload nothing knows where you were, and your groups take that part. A pasted link, the code of an invitation or a friend code is the only result. So is the short code of another device as that one shows it, and in any other form where a link is asked for. A link for another server opens there, in a new tab. Nobody is taken out of a room: the search says to leave it first.
- The form runs `editing → submitting → created`, and `created` is final, so it closes its dialog. Closing the dialog before that gives up the request. The server may still make the room, but nothing opens it or keeps its secret, and it expires unused.
- A friends-only room requires at least one selected, confirmed friend. If a selected friend is no longer confirmed when someone accepts **Leave call**, `selectionChanged` keeps the form in `editing` and asks them to review the list. The call stays connected and creating the room requires a new submission.

**First run: `Onboarding`** (`features/shell/lib/onboarding-machine.ts`)
- States: `naming { failure } → creating → done`. A failure returns to `naming` with the reason. `done` shows the friend code before Home. Someone with an identity never enters it, unless nobody asked them for a name yet (`isIntroduced`). Someone who is on another device already goes to `/link` from here.
- A browser that cannot make or keep a key gets no form. The page says what does not work there and leads to `/welcome`, where a guest creates a room or joins one. From there it reaches Screen sharing and Server and network in the settings, because rooms use those. Its settings list no others, and its search leaves out friends and groups as well.

**Call or room, not both** (`features/shell/components/room-guard.tsx`)
- Pages outside the shell show no call: rooms, `/welcome`, `/join` and `/link`. So whatever opens one of them during a call waits for an answer, also the browser's own Back and a room on another server. Staying changes nothing: the search and the form for a room wait under the question with what was typed, and the new room does not exist yet. A code for another device is forgotten. Going on ends the call first, and then opens the page.

**What is known right now: `LiveProvider`** (`features/groups/session/live-provider.tsx`)
- It follows the groups and the presence connection for all pages together, so no two of them disagree about who is here. A lost connection is often back at once. For 1.5 seconds it changes nothing.
- After that, every page drops status dots, open rooms and the calls of others, and the shell says that the server can't be reached. The members of a group stand in one list, without a word about who is online. The last roster, unread marks and drafts stay. The shell says the same when the first attempt to connect failed or takes five seconds.
- While a friend has a room open, the way to Home says so in its name and with a green mark, on every page but Home and Friends. The same goes for a room of yours that you left, for as long as the server keeps it open. The number of what waits for you takes the place of the mark.
- `untold` means that nobody has told about your friends for 1.5 seconds. Home then says that you'll see who is online once you're connected, and your own picture shows you offline. Before that neither claims anything.

**Identity and presence: `IdentityState`, `PresenceState`** (`lib/identity/identity-machine.ts`, `lib/presence/presence-client.ts`)
- Only `ready` carries keys, friends and requests. Pages read friends and requests through `LiveProvider`, which keeps them for that moment.
- Every way in makes the identity where there is none: the first run, joining with a link and linking this browser. Looking for one and saving a new one are a single step in the database, so an identity that another tab made in the meantime stays and is used. Only **Replace your identity** replaces one.
- The name is null until somebody was asked for one. Linking this browser makes the identity first and learns the name from the other device, so an attempt that fails leaves null, also for the next visit. The first run and the invitation then ask for a name. An empty name is a choice, and nobody asks again.
- A browser that cannot read its database would keep no identity either, so it is `unsupported` before anybody types a name. Where site data is blocked, even a look at the storage throws. `lib/storage/browser-storage.ts` then gives a stand-in that lasts as long as the page, so every page opens and rooms work.
- A failed key rotation keeps the working identity.
- `nameExplained` means that the owner of the name knows that others see it. The first run and the field in Settings say so beside the name, so whoever chooses one there knows. A name from before that has no such record, and Home says it once. A full storage can't keep the answer, so the next visit asks again. Until there is a record, the word that the app once saved for an empty name counts as no name.
- What another tab saves arrives in this one. A name comes as `renamed`, so no tab shares an old one with your groups. Friends and ignored requests are read again (`lib/storage/other-tabs.ts`), so no tab writes its older list over them.
- Friends get the display name with the list of contacts, a new one at once, and both again after every reconnect. A friend request is an entry in that list, so without a connection it waits for the next one. Until then it is `unsent`, and every page that shows it says so. `presence-service.ts` confirms the contacts that presence reveals and saves the names they chose. A friend whose app tells no name keeps the last one.
- Settings uses `Replacement` in `features/settings/replace-identity-machine.ts`. Idle, done and failed can review the current key. Cancel returns to idle. Only that key can confirm and enter saving. Only the matching ticket can finish with done or failed.

Explicit already, and unchanged: `IceRestartScheduler`, `IceRefreshScheduler`, `ChatEntry`.

**Quality for one viewer: `QualityAdaptationController`** (`lib/webrtc/quality-adaptation.ts`)
- The state is one of four levels per mode: high, medium, constrained, low. Every measurement is an event, two seconds apart.
- Three limited samples in a row go down. `cpu` and `network` go one level down, `bandwidth` goes to the level that fits the estimate. The estimate counts only while the picture uses most of it and it has stopped rising.
- Fifteen healthy samples in a row go one level up when the picture takes less than it may or the estimate has room. That waits 30 seconds after the last change, and twice as long each time a better level did not last a minute.
- Another source starts the samples over and keeps the level. A fixed strategy ignores measurements. A viewer who saves bandwidth gets the lowest level over it, which changes nothing underneath.

**A viewer's connection, as the host reads it: `ConnectionStrength`** (`features/presenter/webrtc/connection-strength-machine.ts`)
- States: `good { limited }`, `slow` after three measurements in a row that `bandwidth` or `network` limits, and `lowered` once one of them costs a level. The last two show as "Weak connection". Its events are what `QualityAdaptationController` made of each measurement, and it changes nothing there.
- `slow` ends with the first measurement that the connection does not limit. `lowered` ends when the best level is back, also while that viewer saves bandwidth, or when the computer lowers it further.
- The slow start of every share and a busy computer never count. Another picture or strategy starts the count over and keeps `lowered` while the level is missing. A picture that a viewer refuses puts the old state back.

**An invitation in the browser: `Invitation`** (`features/groups/session/invitation-machine.ts`)
- States: `looking { ticket } → offered { offer, problem } → joining { ticket } → joined`, or `member`, `refused` or `gone` instead. `unreached { why }` had no answer and looks again. Looking asks the server where the code leads (`api/preview-invitation.ts`). It needs no profile, uses nothing up and gives up after 15 seconds, also in the middle of an answer.
- `/join` and the review in the app both render from it, so they say the same. `InvitationControl` does everything that joining takes: it makes the profile, waits for the groups and sends the code. Only the ticket of the last question or attempt counts, so a double click joins once. While it joins, "Not now" waits too, because leaving would not stop it.
- The next roster settles an answer that got lost. When the group is not in it, the code was not used and can be tried again. When nobody looks any more, the shell says what went wrong.
- The offer has the ID of the group. When the server refuses because someone is a `member` already, that ID opens the group. A code that turns out to be used up while they join, because another tab was faster or an earlier answer got lost, is checked against their groups by it first. A used code has no offer any more, so this browser remembers where the last 20 led, by their digests (`used-invitations.ts`), and the link in someone's messages opens the group again.
- The server refuses with one word when the group is full and when the person is in too many groups. So the browser looks once more, and the offer says whether the group is full.
- The code of a link waits in the session storage of its tab until it is used or turned down. A pasted one is a place in Groups, which only memory has.
- A link to a room in the field for a group says so and opens the room. It never goes into a command for groups.

**A code for another device: `LinkSheet`, `LinkPage`, `DeviceLink`** (`features/settings/link-sheet-machine.ts`, `features/shell/lib/link-page-machine.ts`, `features/groups/session/device-link-machine.ts`)
- `LinkSheet` belongs to the device with the groups: `closed { last } → asking { ticket } → showing { code } → linked { device }`. `failed` and `ended` ask for another code. Closing keeps a code that still works, and opening shows it again.
- As long as a device could come in with the code, the section asks for the list of devices every three seconds, also behind a closed sheet. Each list says what became of the code of that id: which device used it, or nothing once it is over. The browser needs no clock of its own for that.
- `LinkPage` is the page `/link` on the new device. It starts as `asked { code }` for a link or as `typing { text }` without one, and both keep the problem of the last attempt. From there `linking { from, code, ticket } → linked`, or `refused { why }` for the code of a link that is over or that this device made, and from that to an empty field. The code waits in the session storage of its tab until it is used, refused or turned down, so a dead one never comes back. Then a phone opens Groups and everything else Home.
- An account that this browser recovered gets no question there, because only a recovery code leads back to it. Settings asks before it leaves such an account. Someone who lost the access to it can link at once.
- `DeviceLink` is the connection of the new device: `challenge → signing → authenticating → asking → redeeming → linked | failed`, on a socket of its own. So the groups on screen stay as they are until it worked, and it helps a browser whose account is refused. Asking finds out whether the server knows these codes, because an older one closes the socket on them.
- Around it, the session makes a profile without a name where there is none, and then switches the account and takes over the name of the other device. It does not link a profile that replaced the one it started with.

**Invitation routing on the desktop**
- A link or a code in any field leads to [a page for the invitation](#desktop-groups), where only "Join group" redeems it.

**Menus, popovers and hints: `Popup`, `Hint`, `LongPress`** (`components/ui/popup-machine.ts`, `tooltip-machine.ts`, `long-press-machine.ts`)
- `Popup` is `closed` or `open { anchor, point, entry, origin }`. Its trigger toggles it, beside the trigger or what that stands for, such as a whole row. A right click, a long press or the Menu key opens it at a point, or moves it there. A right click on a link in a text is left to the browser. Esc, a press or focus elsewhere, a picked item and an anchor out of sight all send `close`. `origin` then gets focus back. The focus may also go to the trigger while the popup is open. A panel along the lower edge of a phone waits until a tap beside it has done what it does there, and stays while a finger scrolls.
- `Hint` goes `hidden → waiting { ticket } → shown { by } → leaving { ticket } → hidden`. Keyboard focus shows it at once and keeps it. So does a finger that rests on a control with more to say than its name, such as who reacted, or that taps one that is off. Esc, a press or a click hides it until the pointer, the focus or a finger arrives again. Only the timer of the current ticket counts.
- `LongPress` goes `idle → resting { at, ticket } → opened`. Moving, lifting early or scrolling returns to `idle`. `opened` uses up the lift and the click that follows it, so the control under the finger does not act and the menu keeps the focus. Where one element with a long press is inside another, only the inner one hears the finger.
- A hint never stands in the way. A pointer on its way to a control under it hides it. A control that comes to a pointer at rest, as after a press that changed the page, gets its hint only once the pointer moves.

**A finger on a slider: `Finger`** (`components/ui/slider-machine.ts`)
- States: `up → resting { at } → sliding`. The finger may be there to scroll the page, so it moves nothing at first. Lifting from `resting` is a tap, and sets the slider. Going along the slider leads to `sliding`, and the slider follows.
- When the browser takes the finger to scroll, nothing has changed. The same goes for a finger that opened the menu of what the slider is in, which `LongPress` marks with `data-long-press="opened"`.
- A mouse and the keyboard stay in `up`. The browser moves the slider for them.

**Browser invite and key copying: `InviteCopy`** (hooks/invite-copy-machine.ts)

- Idle starts copying. Success shows a timed confirmation, and a blocked clipboard offers manual copying. Every `CopyButton` has its own instance, replaced when its value changes, and so has every menu that copies. Retry replaces the request so an old result or timer cannot change the new one.

**Browser WebRTC stats collection** (`lib/webrtc/stats-collector.ts`)

- Idle allows manual samples. Start enables periodic sampling. Stop clears the bitrate baseline and invalidates pending reads. Only the latest request can publish metrics. Polling can restart.

## Audio adaptation across clients

Native `AudioRate` in `broadcast.rs` and browser `AudioRate` in `audio-rate-machine.ts` start full (128 kbps). An estimate below 712 kbps starts timing only at the video floor (600 kbps native, low profile in browsers). Six continuous seconds permit 64 kbps. Leaving the floor or losing evidence of congestion cancels timing. Reduced audio holds through small fluctuations and restores at 728 kbps before raising video. The native stats tick rechecks a stationary estimate. Fixed quality keeps full audio. Each peer owns its controller and retiring the peer discards it. There is no terminal state.

## Known gaps

These were found and deliberately left alone, because changing them needs a protocol or product decision:

- **Orphaned server sockets stay open.** That covers kicked or expired viewers, and a superseded presenter that shares no browser storage with the new one. Closing them safely needs a client-visible "don't reconnect" signal, which is a wire change.
- **Contacts have no "removed by them" state.** The store records only `pending` and `added_at` (`crates/clarity-identity`). A lapsed friend request therefore comes back as a fresh request after a server restart.
- **The web presenter handles signaling messages unserialized.** Restarts are folded together, but a plain renegotiation can still overlap one.
- **`gcc/`, the congestion-control port, keeps its internal flags.** They are part of the ported algorithm.

## Desktop groups

`Groups::drive` (`crates/clarity-desktop/src/groups.rs`) runs every frame from
`App::logic`, on every screen and while the window is hidden. The connection,
the place, conversations with their drafts and the call therefore survive a
visit to Home, Friends, Settings or a room. They end only when the server,
the identity or the group account changes, which replaces them all.

`Groups::linked_account` derives what to keep of the account in use, and
`App::logic` saves it in `settings.json` with the server and this device's key.
The next start uses it only if both still match. Another server, another
identity, this device's own groups and a refused list all drop it. A server
that can't be reached or has no groups says nothing about access, so it stays.

Pages always draw the last roster the server confirmed. A running command, a
failure or a lost connection never empties it. Without a connection nobody in
it is online or in a call, see `Live`. `Connection` and the banner are
projections of the machines below. They are not stored.

**Whose groups, `Account`** (`group_account.rs`)
- `Own | Linked(key) | Recovered(key)`. A code of another device leads to Linked, also from one to the next, a recovery code to Recovered, and **Use this device's own groups** back to Own.
- Nothing but a recovery code brings a recovered account back. The app asks before it gives one up, and it sends a link of another device to that question first.
- The server lists the devices of an account only for the one that looks after it. That answer turns Linked into Recovered and a refusal turns it back, so whoever enters the account code after recovering was cut off is asked as well.

**Place, `Places`** (`group_place.rs`)
- `Place` has `Add | Invitation | Group { group, pane } | Direct { group }`. The panes are `Conversation(channel) | Voice(channel) | Empty | Settings { section, back }`. No place means Home.
- Opening a group uses its last selected channel on this device, scoped to the account and signaling server. The channel ID and kind must still match. Otherwise choose the first text channel, the first voice channel, or `Empty` in that order. A group absent from the roster can be rejoined later with its choice intact.
- A voice pane shows the matching call or offers to join. Restoring it never requests access. Settings go back to the previous pane. Ending a call returns to the group's chat when available. Neither action changes the saved choice.
- A place opened before the first roster waits for it.
- Every confirmed roster checks the place. A lost channel falls back to the group's landing channel, a lost group or conversation to Home, and a settings section the role no longer has to Overview. One line says why, until the next page opens or it is dismissed. What the user gave up with a command needs no explanation.
- `recent` lists the conversations opened last, each once and the latest first, for the palette. One that is gone or whose person was blocked leaves the list. It is never saved.

**Connection, `Link`** (`group_requests.rs`)
- `Idle | Up | Down { until } | Refused | Unusable`. The roster and the open conversations each have one.
- A lost connection waits 1, 2, 4, 8, 16 and then 30 seconds. An answer starts the waits over. The wait also ends when the user asks for something, or when another connection to the same server works. A try that is under way at that moment may have begun too early, so the wait after it is 1 second.
- A refused list means that this device has no access. It drops the roster and everything that waits. This is also how a revoked device finds out, because the server only closes its socket.
- After that only the user tries again. A new socket keeps the reason, so nothing says "Connecting" until the server has answered.
- Each socket owns its replies and pushes, so a late one dies with it.

**Commands, `Requests`** (`group_requests.rs`)
- `Idle | Timed(reply) | Asked(command, reply)`, with a queue of what the user chose. The server answers one command at a time. They go out in the order they were chosen, and the same command never waits twice.
- The roster is due 30 seconds after the last one, and at once after a lost connection. Timed reads it when nothing else waits. An answer without a roster doesn't put it off. Pushes usually arrive first, so this covers one that got lost. A busy server is not reported, because nobody asked.
- A sent command is never sent again by itself, because the server may have done it. A waiting one goes out on the next connection.
- A failure keeps the command and its reason for the page that asked, until the next command, a retry or its dismissal. `Task` projects idle, running or failed for one command, so progress and errors show where it was started and nothing else is blocked.
- A page asks by itself for the list it shows. `untried` allows that once: not while the same is on its way, and not again after it failed for this page. The next page asks anew.
- A `quiet` request looks whether something has changed. It doesn't wait for the next connection, and nobody hears when it fails. What the user did before keeps its result.
- The new roster is the only sign of success. Typed text stays until the server accepts the command that uses it, so a refusal never costs a pasted code.
- A refresh the user asked for also reads the open conversation again, even if its counts are the same.

**Private page content, `Private`** (`group_private.rs`)
- Holds what only the open page may show: pasted links and codes, a new invitation or recovery code, blocked people, linked devices and the code for one more. The pages are Add, one group's Invitations and the Privacy, Linked devices and Account recovery sections of Settings.
- Every page that opens gets a new ticket. An answer is kept only while the page that asked is still open. Closing the page drops everything it holds.
- A code is shown once. Dismissal and a lost connection drop it, and so does a refresh or the end of its invitation. The one for a device follows `LinkSheet` below. A new invitation is copied as it arrives, unless its page is closed by then.
- `Access`: `Unknown | Denied | Known(devices)`, for Linked devices and Account recovery. It is whether this device looks after the account or was only let in. The server says so with its answer to the list of devices. Denied is an answer and no failure, and those pages then leave out what this device can't do.
- `Life`: `Hour | Day | Week`, how long the next invitation works. Each visit to the page starts with a day.

**Following an invitation, `Lead`** (`group_invitation.rs`)
- `Wanted | Asked | Told | Offline | Busy | Gone | Refused | Member`. Every link and code of an invitation leads to `Place::Invitation`, which asks the server where it leads and shows that. Only **Join group** there sends the code. The page belongs to its place, so another one drops the code.
- Asking uses nothing up. An older server can't say more, so Told may know nothing about the group. Offline and Busy wait for **Try again**.
- Gone, Refused and Member are how joining can end instead. A limit asks once more, because the answer says whether the group is the one that is full. Anything else shows the reason above the button.
- Neither "joining" nor "already in it" is a state here. The page derives them from `Requests` and the roster. A lost answer may still have let the user in, so a failure reads the roster soon, and the group in it opens as if the answer had arrived.
- The settings keep digests of the last 20 codes that worked, each with its group. A link that was used here opens that group again.

**A code for another device, `LinkSheet`** (`group_devices.rs`)
- `Closed(last code) | Asking | Failed(error) | Showing(code) | Ended | Linked(name)`. The sheet of the device that has the groups. It keeps its size in every state.
- The server says what became of the code with every list of the devices: the one that came in with it, or nothing once it is over. While a device can come in, the page asks for that list every three seconds, quietly, also behind a closed sheet, but not while the window is hidden. No clock runs here.
- Closing keeps the code, because somebody may be typing it. Opening shows it again as long as it works. Closing the page or losing access drops it.

**The code of another device, `Linking`** (`group_linking.rs`)
- `Idle | Offered(code) | Wanted(attempt) | Asked(attempt, reply) | Failed(attempt, problem)`. A link or a pasted code is Offered in a sheet over any screen. What is typed under Linked devices goes to Wanted at once, because the button there is the answer. Each shows its own progress and problem.
- The code goes out on a connection of its own (`redeem_device_link` in `clarity-client`), so the groups on screen stay until it worked, and a device whose account is refused can use one too. Success moves to the other account and takes over its name where this device has none.
- The sheet says what changes here: whose groups go or stay, what is being typed, and the call. It starts at **Not now**. While a code is on its way neither button works, because closing the sheet would not take the code back.
- A code works again for the device that used it, so one more try after a lost answer does no harm. An attempt that is under way goes on when its page closes, and nothing else starts meanwhile.

**Where this device stands, `Standing`** (`group_account.rs`)
- `Unknown | Trouble(why) | Own { member } | Linked(key) | Recovered(key) | Removed(key) | Retired`. Derived each frame from the connection and `Account`, never stored. The three account sections draw from it.
- Removed means that the other device doesn't let this one in any more. Retired means that this device's own account refuses it, because another device recovered that account.
- The field for a recovery code also takes the account code, which leads back to an account that this device recovered before the answer got lost.

**Names in group settings, `Forms` and `Focus`** (`groups.rs`)
- A name being typed has an entry under its group and `Field`. A field that is not open has none. Entries hold nothing secret, so they survive a visit elsewhere. The server's acceptance of the command that used one removes it, unless its text changed since. Save without a change, Cancel and Esc remove it too, and so does the end of its group or channel.
- `Focus`: `Stay | Into(field) | Back(field)`. A field that opens takes the cursor with its text selected. A name that closes while the keyboard is in it, or on a button beside it, passes the focus to the button that opened it. When the user has gone elsewhere meanwhile, the focus stays there. The field for a new channel is only emptied and keeps the cursor. A recovery code that doesn't work sends the cursor back into its field. Putting a new one away sends the focus back to the button that made it, and so does recovering an account, because its code is used up. `goes_on` in `ui/layer.rs` gives it there only after a key press, and only if the user hasn't gone on to something else since. Whatever leaves nothing on its page, such as the last ban you lift, or takes the page along, such as a conversation you end, needs no state here: the title of the page has the focus then.

**Questions, `Question`** (`group_question.rs`)
- `None | Open(command, page) | Sent(command, page)`. Commands that can't be undone or that give power away go through one sheet above the app.
- Sent stays until the server accepts the command. A failure shows in the sheet and can be confirmed again. Cancel closes it, but a command that went out may still succeed.
- When the server refuses what was typed, which `wrong_entry` decides, the question goes away. The page says what is wrong under the field until something else is typed there. Only a recovery code can be wrong in this way.
- The question belongs to its place and to the ticket of its private content. It disappears with either.

**A new channel, `NewChannel`** (`group_new_channel.rs`)
- `Closed | Open { group, kind, name }`. The sheet asks for the name over the page that is there. `Requests` knows how the command for the name in the field is doing, so a failure shows there and an edited name is a new entry.
- It closes when a roster that answers the user's own command has the channel. A text channel then opens. A new voice channel appears in the list and leaves the current selection alone.
- Cancel, another page, a lost group and a lost right to change channels close it too. A command that went out may still succeed.

**Marks: `mark`, `Tile`** (`group_lists.rs`)
- One rule derives the number beside a conversation, wherever it is listed. Red counts what calls the user: mentions, message requests, and in a direct message whatever its notification mode makes news. White counts anything else that is unread. A muted conversation counts in grey beside its bell and adds to nothing.
- A tile in the rail adds up exactly the red numbers of its sidebar, and Home adds the friend requests and whoever asks to come into your room. Nothing counts on its own, so they can't disagree.
- On every page but Home and Friends, Home also says which friend has a room open that you could join. A room of yours that you left comes first while it is open, on the Friends page too. A green mark shows either while there is no red number.

**Desktop socket, `Creation` and `Handoff`** (`crates/clarity-client/src/presence/group_session.rs`)
- Each socket owns its `Creation` permission. Waiting hides Create until a matching command reply reports Allowed, Restricted or Legacy. A primary device on an older server can still attempt creation. Linked devices stay Restricted. Roster pushes never grant permission. Retiring the socket discards it. The server checks the signing key on every Create.
- The worker's bounded queue serializes commands and it answers idle pings. Only a matching increasing ID completes a command. Snapshot zero replaces a single socket-local mailbox entry even during a command. A separate watch cursor lets the desktop preview changes while waiting. This keeps a push received just after a reply available until the UI has applied that reply. Snapshot and invitation replies supersede earlier pushes. Other replies leave the mailbox alone.
- On an alert socket, Handoff starts Opening. A List conflict moves it to Standby. The first push after that conflict also goes to a one-use receiver and ends Handoff in Inactive. All other initial replies enter Inactive directly. Ordinary sessions stay Inactive. Closing the socket retires the receiver with its session.
- The handshake and every command have a 15-second deadline. Socket loss, unexpected data and expiry end the worker. `Link` then decides when to dial again.
- The worker reports policy closes (4003 or 1008) as terminal access denials both while idle and during a command. If RTC drops first, native voice stops media and waits up to 500 ms for this denial before scheduling a retry. Every retry still requires fresh authorization.

**Looking for a GIF, `At`** (`gifs/search.rs`)
- `Typing { since } | Wanted { page } | Asked { page, answer, pass } | More(page) | End | Busy { page } | Failed { page }`. The panel opens in Wanted without words, which finds what is popular. Closing it drops the search with its words.
- Other words drop the GIFs at once and start over with Typing. The search begins 300 ms after the last key, or with Enter. Only Asked owns a receiver, so an answer to an older question reaches nobody and its request ends.
- More becomes Wanted before the end is on screen. Three pages in a row without anything new end the search. Busy, after too many searches, asks again every five seconds. Failed waits for **Try again** or for the pass of a server that started again.
- A picked GIF goes to the outbox at once with the chosen reply. The draft stays as it is.

**The file of a GIF, `Load`** (`gifs/load.rs`)
- `Wanted | Going { answer, pass } | Here(bytes) | Failed { why, pass, at }`, one for each file. A file that no place on screen or close to it wants is dropped with its request. One that is Here stays while there is room.
- Only a GIF that is gone, or that nobody can read, waits for the user. Anything else is asked for again by itself, after 5 seconds when the server was busy and after 15 otherwise. Another pass ends Going and Failed, and leaves Here alone.

**What a place shows, `Shown`** (`gifs.rs`)
- `Empty | Opening { film, before } | Running { film, picture, due } | Resting(picture) | Whole(picture)`, one for each place in a conversation and each tile of the panel. A place far out of view is dropped. It belongs to its GIF: when an edit puts another one into the message, that one starts anew.
- A film reads its file on a thread of its own, one picture ahead. Running takes the next one only when it is due and the place moves: played, on screen and in the window in front. Otherwise the thread waits, and nothing takes time.
- All open files together have a limit in pixels. When it is reached, those that stand still close and keep their picture.
- What is on screen stays until there is something newer. A message that moves from the outbox to its page hands its picture over.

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
A changed revision wakes every following socket, which runs one authorized
List through the ordinary bounded queue and heartbeat deadline. Eight do so at
the same time and the others wait their turn outside the queue. Then it rests
for a quarter of a second, so a rush of changes goes out in few lists. A busy
queue is tried again after that rest. Access denial closes the socket. Only a
changed recipient roster normally produces a snapshot with request ID zero.
Shared names are part of that comparison, so a rename reaches every
following roster that shows the person. The `activity` of its text channels is
compared apart. If nothing else changed, the first five pushes do not wait, and
then one goes out every three seconds. A push that has to wait leaves the old
revision in place, so the next tick looks again. Unread messages do not wait.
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

**Numbers of a connection, `Readers`** (`crates/clarity-server/src/groups/activity.rs`)

The database worker keeps a number for each live conversation in the last
roster of a socket. It starts at a random value and goes up by one with each
change that this account and device can see a part of. Changes by the same
account always count. A roster and a page of messages carry the numbers of the
moment they were read. A closed socket or another account ends them all, and a
roster without the conversation ends that one. Voice channels, archives, Alerts
sockets and sockets without a roster have none. A block by somebody else changes
pages but no number, because that would announce it.

The server filters archives before comparing or sending lists unless the
socket requested archive support. This also applies to invitation replies.
The comparison excludes invitation metadata so expiry alone cannot reveal
the timing of unrelated activity. No revision or source identity is sent.

## Browser groups

[GroupsSession](../web/src/features/groups/session/groups-session.ts) is created
above every route. It holds the account, the connection, the call, the place
and the drafts, so moving between Home, Friends, Groups and Settings opens no
second socket, ends no call and loses no text. It connects while the shell is on
screen. Opening a room ends the call and disconnects. The place, the drafts and
the last roster wait in memory. Another identity or account starts from nothing.
The key of a linked or recovered account is stored, and digests of used
invitations with the IDs of their groups. The app puts no name, ID or code of a
group into the address or the browser history, and no name of one into storage.
The code of a link waits in the session storage of its tab until it is used or
turned down.

**Account: `AccountSelection`, `PrimaryKey`, `Account`** (`features/groups/session/account-machine.ts`, `primary-key-machine.ts`)

- The selection starts from storage as `own`, `linked` or `recovered`. A valid key or a return to own replaces it. An invalid key changes nothing.
- The server lists the devices of an account only for the one that manages it. That answer turns `linked` into `recovered`, so someone who enters the account code by hand, because recovering was cut off, has the account back.
- A selected key moves from `checking` to `resolved` with the account's code, or to `invalid`. Only an account with a code connects.
- The local key always signs. Switching starts over with a new client and a new socket. The previous client has no say from then on, also about the recovery that caused the switch.

**Connection: `Connection`** (`features/groups/session/connection-machine.ts`)

- States: `closed { last } → connecting { attempt, denied } → online ⇄ reconnecting { attempt, last }`, or `failed { error }`.
- `reconnecting` keeps the last confirmed roster on screen. The network or the tab coming back dials at once.
- A socket closed over access drops the roster and tries once more. A second denial, a refused list and a reply that makes no sense end in `failed` until the user tries again.
- A server without groups ends in `failed` too. The client asks it every minute, and when the tab comes back, and connects once it has them. Nothing went wrong there, so only the page that adds a group says it (`lacksGroups`). Any other failure without a roster has a page that says why, with another try.

**One socket: `GroupsState`** (`features/groups/session/groups-machine.ts`)

- Each socket moves from `connecting` through `authenticating` and `loading` to `ready`. Only a matching list response reveals group data. Socket identity guards retired signatures, responses and timers.
- `pending` keeps the view while one request is in flight. Its ID guards the response. Commands given meanwhile wait in `held`, in the order they were given, so no control has to be disabled. The next `ready` checks each one again. Voice commands go first, then held commands, reads and the [shared name](#shared-names).
- Listeners see the next request together with the commands still waiting. A queued join keeps the call view open while earlier commands finish. Leaving or losing the channel can still cancel it.
- A roster comes every 30 seconds, when the network or the tab returns, and by itself as snapshot zero. That one updates groups and retires private replies they no longer allow. It never completes a command or extends its deadline.
- Creating or joining a group carries the choice whether its members may see this device. The server gets that choice as a request of its own, once the answer has brought the group. The session sends it wherever the user is by then, and the shell says so if it fails.
- A matching authenticated reply can supply `canCreateGroup`. `ready` and `pending` keep it through roster pushes and commands. Omission means that the own account may try. Replacing the socket discards it.
- A matching reply also says whether the server knows links for devices. Without that, no code is asked for.
- `notice` is the private reply to an invitation, recovery, device or block command. The list of devices and the code for one more stand side by side in it. It stays in memory until its section closes, another one replaces it, or a roster, a lost socket or an account switch retires it. Only matching replies fill it, and the block list carries the name each person had when the block was made.
- A matching own-account recovery reply enters terminal `recovered`, closes the socket and starts a session as the recovered account. The server checks controller authority on its own.
- `failed` is terminal for this socket. A busy or rate-limited refresh keeps the view, the call and the chat for the next one. A refused relay renewal changes nothing, because it can mean that voice just disconnected. Voice recovery handles that.
- A closing socket accepts no commands. Its close code decides between lost access and a lost transport, even when media stops first.

**How a command ends: `Outcome`, `CommandState`** (`features/groups/session/command-outcome.ts`)

- Every command ends as `done`, `refused { error }`, `unconfirmed` (sent, but the connection went before the reply) or `unsent { reason }`. The reason can also be a server that is too old for the command, or a browser that keeps no profile. Nothing repeats a command by itself.
- Each control owns a `CommandState`: `idle → running { ticket } → idle | failed { outcome }`. It shows the progress and the reason where the command was given, and offers a retry only where that can help. If the control is gone by then, the shell shows the failure. It leaves out a private list that a page only wanted to show. After a success nothing follows: no page opens under someone who has moved on, nothing is copied, and a code that nobody looks at is forgotten.

**Where you are: `Place`, `Places`** (`features/groups/session/place-machine.ts`)

- The places are `none | add | invitation { code } | group | conversation | voice | direct | call | group-settings { section }`. Each group opens to its last selected channel on this origin and account. Restore reads only channel IDs and kinds from local storage. A missing or changed channel falls back to the first text channel, then the first voice channel, then the empty group. Leaving a group keeps its choice for a later rejoin.
- A `voice` place names the channel. It shows the matching call or offers to join. Restoring a choice sends no join request. A call whose channel disappears uses `call` to show its own end notice once.
- The last text channel of each group stays available beside its call even after it leaves the recent conversations list. Only the selected channel is saved across reloads.
- A browser history entry holds the number of a visit and whether a phone shows the list at that point. `Places` maps the number to the place in memory for Back and Forward. A number from before a reload is unknown and leads to the first group.
- The Back button of a page takes one step back in the history. It goes up to the list when nothing of the app is before the page, or when a window became as narrow as a phone. While that window was wide, the list stood beside the page, so no step leads to it (`hooks/use-back.ts`).
- `levelOf` (`features/shell/lib/level.ts`) turns the path and that entry into what a phone shows: `page`, `list` or `content`. The first two keep the tabs. Someone without a group has no channels to list, so the Groups tab is the page that adds one, or the one that says why there are none. The bar with the groups stands beside the channels of a group only.
- A roster that takes away the place on screen says so once in `loss`. The user's own change does not. Ending the selected call returns to the previous non-voice visit when available. The saved channel stays the same until the user makes another selection.

**The call in one word: `Call`** (`features/groups/session/call-state.ts`)

- Derived from the voice session, its recovery and a join that still waits: `none | joining | connected | reconnecting | leaving | failed { reason }`. The call view, the panel beside every page, the channel rows, the search and the room guard all render from it, so two of them cannot disagree.
- `useCallStatus` is its word on screen. A connected call whose media stopped flowing says Reconnecting as well, and the row of its channel is green only while the word is Connected.
- The reason tells a call that was `lost` or `removed` from one that never began. `callEnds` in `errors.ts` has the title, the text and the button for each, with the same words as the desktop.

**What arrives while you read: `News`** (`features/groups/session/news-machine.ts`)

- States: `none | caughtUp { at } | arriving { at, unread, ticket }`. A new message counts as unread until it is on screen and the server knows that. In the conversation that someone is reading to its end, the lists wait 1.5 seconds with the mark for it, so it does not come and go with every message.
- News begins only where everything was read. Each other number of unread messages starts over with a ticket of its own, and only the timer of that ticket ends the wait. Looking elsewhere ends it at once.
- It changes only what is shown (`withoutNews`). What gets marked as read depends on the numbers of the server.

**What you were writing: `Drafts`, `Draft`, `Editor`** (`features/groups/session/drafts-machine.ts`)

- One draft per conversation, in memory: the text with its reply, a file or a recording, posts on their way and an open message editor. Moving around, a lost connection and a full reload of the roster never touch it.
- It goes when access to its conversation changes, which includes a new block in the group, and all drafts go with the account. Each confirmed roster is compared with the one before it, also when the connection between them failed or was refused. So losing one group takes no other draft along. A recording of the screen that waited in it comes back to the look (`recordingsLost`), because it exists nowhere else.
- Send moves the text and the reply into `outbox` and empties the composer. Each item there keeps what was typed, when it left and the message it answers. The outcome removes a confirmed post, keeps an unconfirmed one for another try under the same nonce, or puts a refused text back in front of anything newer.
- A GIF goes there without touching the text, and takes only the reply along. Nobody typed it, so a refused one keeps its place with the reason until it is discarded.
- A voice message or a video on its way has its reply in `fileReply`. Canceling the upload gives it back, unless there is a newer one, and so the next try asks the server for the same thing.
- A recording and a file on its way go with the page. `GroupsSession` has the browser ask before that.
- The editor is `reading | editing { original, typed, body, failure } | saving { original, typed, body } | retired { typed }`. `typed` is what the text field shows, with the names of people, and `body` is the same for the server, with their friend codes. It moves to another message only while nothing was typed.
- A page with another revision of the message, or without it where the history would show it, ends the edit. `retired` keeps the text to copy until dismissed, unless the message already reads as intended. The results of a search, and a history that begins after the message, tell nothing about it, so the edit stays open and the conversation offers the way back to it. A reply follows the same rule (`unchanged` in `channel-machine.ts`).
- A draft's `ReplyChoice` starts as `plain`. Choosing Reply pins a revision in `replying`. Once a page shows that the original changed or disappeared, the draft keeps `unavailable` through searches, navigation and restoring a reply after canceling an upload. A cached history waits for its refresh before retiring a reply or an edit. Only **Cancel reply** or choosing another reply restores sending, even for a file alone. The voice recorder warns that sending will post the recording on its own, so the microphone can finish its usual cleanup.

**Reactions to a message: `ReactionState`** (`features/groups/session/reaction-machine.ts`)

- States: `still | sending { ticket, sent, waiting, refused? } | failed { wishes, outcome }`, one for each message on screen. A press counts at once, dimmed. What is pressed meanwhile waits in order, each emoji once, so quick presses end where the last one says. Taking back one that still waits sends nothing.
- A refusal that is only about one emoji, because the message has too many or the server doesn't know it, does not stop the ones behind it. `refused` keeps it until they are through, and then it is the failure. Any other failure takes back all that was not confirmed. The message says why, and offers another try where that can help. The control goes on when its message leaves the screen. The shell then shows a failure.
- Only a message that came with `emojiReactions` gets the command `react`, because an older server closes the socket on it. Any other one gets `setReaction`, with five emoji and one reaction for each person.
- For a second after each press every emoji keeps its place, also one that nobody has anymore (`steady` in `reactions.ts`). Some people press everything twice, and the second press must not hit another emoji.

**Recording a voice message: `Recording`** (`features/groups/components/conversation/recording-machine.ts`)

- States: `opening → recording { levels } → ending { levels, cut, send } → over`. Every 100 ms add a level, so their number is the time. Each recording has a machine of its own.
- The microphone is open only while the red dot is on the screen, in `recording` and `ending`. Stop and Send leave it open for 200 ms, so the last words are in the file. Cancel, an error, a lost microphone, something else that plays and a red dot that nobody sees anymore close it at once. That last one is another page or conversation, another tab, a page that goes away, and anything else that is where the dot was. `VoiceRecording` looks there ten times a second, so nobody has to list what can cover it.
- A question of the browser about the microphone may hide the page, so `opening` waits. If nobody sees the recorder once there is an answer, the microphone closes and nothing is kept.
- `cut` says why a recording ended by itself: ten minutes or the size limit of the server, a lost microphone, a red dot out of sight, or something that began to play. What was said until then waits in the [draft](../web/src/features/groups/session/file-machine.ts).
- `VoiceRecording` beside it owns the microphone, the file and the levels. A closed microphone never opens again for the same recording.

**Listening to voice messages: `Player`** (`features/groups/session/player-machine.ts`)

- States: `idle | loading { clip, at, ticket } | playing | paused { clip, at, file } | foreign { clip, file } | failed { clip, error }`. The tab has one, so it holds one file and one message is heard at a time.
- A press or a seek on another message takes the place of the one before. A file counts only for the ticket that asked for it. At its end a message waits at its start, and a seek plays it from there, as if nobody had heard it yet. `foreign` is a file that this browser cannot play, so it can only be saved.
- The headset, the keyboard and the browser also pause it and go on. They tell of it late, so `VoicePlayer` passes it on only while it is still true.
- [`Playing`](../web/src/features/groups/session/playing.ts) makes room for one sound. Whatever begins pauses the one before, and gives up what only loads. A recording takes that place too, so nothing plays into it, and whatever begins then ends it.
- It belongs to the session, not to a page. A message plays on in the other channels and the settings of its group, with a line above the page that leads back. It ends when its group is not on screen, when access to its conversation changes, and when the message or its file goes. A recording that waits in the message box is only heard there.

**Watching a video: `VideoState`** (`features/groups/components/conversation/video-machine.ts`)

- States: `still ⇄ loading { ticket } → open { file } → foreign { file }`, or `failed { error }` until another press. Each video on the page has one. None is terminal.
- Only the still loads by itself. A press fetches the whole file, and only the answer for its ticket counts. `foreign` is a file that this browser cannot play, so it can only be saved.
- One video has its file at a time. The next press on another one takes it back through `watched`, a second [`Playing`](../web/src/features/groups/session/playing.ts) of the session. The one for sounds pauses a voice message when a video begins, and the other way round.
- While it is `open`, the video element knows whether it plays and where. `VideoPlayer` shows what the element says and keeps nothing beside it.

**Recording the screen: `ScreenRecording`** (`features/groups/session/screen-recording-machine.ts`)

- States: `none → asking { microphone } → choosing { nonce } → recording { since } → finishing → look { film } → none`. The tab has one. It belongs to the conversation where someone asked for it, and goes on over every page.
- The microphone is `off | opening { ticket } | on { ticket }`. It opens in the question, so the browser asks for it before the screen, and a refusal can be read there.
- A recording ends with Stop, when the browser ends the screen, after two minutes, before the size limit, and when the microphone is gone. Each of them closes the screen and the microphone at once and leads to the look. The recorder has ten seconds to hand out the rest. Nothing is sent before someone says so.
- Closing the look leaves the recording in the message box, and `show` brings it back from there. It goes out only from the look, and never along with a text. `show` also opens the look when its conversation goes away, so that it can be saved.
- If the message being answered changed or disappeared, the preview offers **Cancel reply** before the recording can be sent on its own.
- Recording again goes back to the question with the `last` film at hand. Until a new one has begun, every way back leads to the look at it.
- `holds` says what a state has open: the screen, the microphone and a place in the [draft](#group-file-transfers). `ScreenRecorder` closes everything else after each step. Discard, a page that goes away and another account end it with `forget`, and what comes later changes nothing.

**The panel of emoji: `EmojiPanelState`** (`features/groups/components/conversation/emoji-panel-machine.ts`)

- `picking { text } ⇄ editing { text, places }`. Editing chooses the quick reactions. Each of the five places holds one or is free, and nothing moves when one is taken out. A press on another emoji takes the first free place. Without one it changes nothing, and the panel says so.
- What is chosen counts at once, so closing the panel loses nothing and ends the editing.

**What a word offers while you write: `Suggestions`** (`features/groups/components/conversation/suggestion-machine.ts`)

- `closed | open { sign, start, search, choice } | dismissed { start }`. Typing @ offers people, and a colon with two letters offers emoji. What follows searches the list. The choice is a friend code or an emoji, so one that comes or goes never changes what Enter picks. Esc closes the list for this one word.
- A second colon after the exact name or keyword of an emoji puts it in the place of the word (`betweenColons`). Pasted text and the text of an input method stay as they are.
- The text field shows a name where the post has a friend code (`mention-names.ts`). A name that two people share, or one that reads like a friend code, stays a code there, so nobody is taken for somebody else.

**Looking for a GIF: `GifSearchState`** (`features/groups/components/gifs/gif-search-machine.ts`)

- States: `typing | loading { page, vain } | more { page, vain } | end | busy { page, vain } | failed { page, vain }`, each with the words and the GIFs found for them. The panel opens loading without words, which finds what is popular.
- A key that changes the words drops the GIFs at once, so what is on screen always belongs to them. The search begins 300 ms after the last key, or with Enter.
- An answer names the state that asked, and counts only while that is the current one. Leaving that state also ends its request.
- `more` asks for the next page before the end is on screen. Every page counts as a search, so the third one in a row that brings nothing new (`vain`) is the last.
- `busy`, after too many searches, asks again every five seconds and stays until there is a page. `failed` waits for a press or for the pass of a server that started again.
- Nothing here picks a GIF. Everyone gets what goes out, so Enter in the search only leads to the first one.

**The picture of a GIF: `GifState`** (`features/groups/components/gifs/gif-machine.ts`)

- States: `resting | loading | arriving | moving | standing | failed { asked }`. The conversation and the panel draw every GIF from it. An event comes with what the place wants at that moment: `nothing` far from the screen, the `picture` close to it, or `motion`.
- An image cannot be stopped. A GIF that stands is its first picture on a canvas, without an image. So one that is stopped, out of sight or in a window behind another takes no time.
- An image reports with its source, and one of another source changes nothing. What has loaded keeps the pass that it was loaded with when the server starts again. Only what fails goes on with the new one.
- `failed` asks whether the GIF is there now, without loading it: after 15 seconds, then after 30 and 60 more. So its sign stands still until there is a picture. It gives up on one that is gone, goes on while nobody answers, and starts anew when someone comes back to it.
- What leaves the screen ends its request, and in a list that flies nothing begins one (`whenSlow`). Otherwise the GIFs in view would wait for all that someone scrolled past.
- Which GIFs want motion is up to pure functions: `wantOf` in the conversation, and `movingTiles` in the panel, where at most four move.

## Shared names

People in your groups see the display name of your device. The desktop's
[Publisher](../crates/clarity-desktop/src/group_profile.rs) and the browser's
[ProfileSync](../web/src/features/groups/session/profile-machine.ts) are the same
machine. They tell the server about a new name with SetProfile.

- Quiet is a linked or recovered device before its first roster. It leaves
  the account's name alone. Only a rename made on that device moves it on, so
  two devices never keep replacing each other's name.
- Unconfirmed waits for the first roster with names. An older server closes
  the socket on a command it does not know, so nothing is sent before one. If
  that roster has another name, the account's own device sends its name.
- Due sends two seconds after the last change. Sending owns one request and
  ignores any other answer. A busy server or a lost connection returns to Due
  for 30 seconds, for three attempts at most.
- Only the third attempt differs. The desktop then returns to Unconfirmed,
  because it can ask while it is offline. The next roster shows that it is
  back, and the name goes out. The browser settles instead. It asks only on a
  ready socket, which it shares with all of Groups, so a server that fails on
  the request must not keep ending the session.
- Settled follows an accepted or a refused name. Neither is sent again until
  the display name changes. A roster with another name changes nothing here,
  because another device may have chosen it.
- A roster without names means that the account left its last group, where the
  server forgets its name. The next group gets it again.
- Another server, identity or account starts over. Nothing is saved, so the
  account's own device compares its name again each time Clarity starts.

The desktop sends over a short connection of its own, whatever is on screen.
[ProfilePublisher](../web/src/features/groups/session/profile-publisher.ts) uses the
browser's group socket, after voice, held commands and reads, and stops with
it. Transition tests are beside both machines.

## Conversation notification settings

- [GroupAlerts](../crates/clarity-identity/src/settings.rs) defaults to Off.
  Settings can opt in, pause, resume or turn alerts off. The Windows
  tray can only pause Enabled or resume Quiet, with one checked choice that
  sends a different command for each. Repeated or stale actions
  cannot opt in. The desktop processes the tray command before polling
  unread activity so a Pause applied in that frame silences the update.
  A save failure keeps the local choice and offers retry.
- [NotificationRules](../crates/clarity-identity/src/settings.rs) keeps local
  group and voice mutes scoped to server, account, group and optional voice
  channel. Muting a group overrides its individual choices without changing
  the server's notification modes or read markers. The channel bell and
  Settings use the same group preference. Direct messages keep their own
  conversation modes.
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
  conversation whose newest message is in view in the focused window and
  every channel of a locally muted group stay silent. Their counts still
  advance. Comparing revisions requires one in each snapshot. Snapshot
  replacement forgets removed or muted channels.
  An initial denial enters Denied. Other failures enter Backoff for 30
  seconds. Quiet, Off or a change of server, signer or primary account
  retires the worker, mailbox, pending reply and counts. The
  subscription has a connection of its own beside the roster's, because the
  server gives the alerts of an account to one connection at a time.

- The selected account's text channel projection includes an acknowledged
  mode and unread mention count. Changing a mode moves the browser's
  GroupsState to pending. The desktop sends it through `Requests` like any
  other command. The previous selection stays visible until the server
  confirms the new one. Neither client repeats a write after a disconnect. An older server with no mode hides the controls.
- [Browser](../web/src/features/groups/notifications.ts) and
  [desktop](../crates/clarity-desktop/src/channel_notifications.rs) derive
  what is new from the latest snapshot, with one entry per
  conversation and no event queue. All uses unread posts, Mentions uses
  unread mentions, and Muted suppresses the entry. The lists of the browser
  still count what is unread there, in grey beside the bell. The composer inserts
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
  though the IDs stay the same. Desktop drops the receiver, and a
  conversation on screen says that it has ended. The browser drops the read,
  so its reply matches nothing. Opening an archive requires a new explicit
  history request, which **Show messages** makes on that desktop page.

## Group file transfers

- [Desktop `Upload`](../crates/clarity-desktop/src/channel_files.rs) is the
  file that goes out with the next message: Idle, Picking, Reading, Pasting,
  Recording, Voice, Chosen, Sending, Failed or Refused. A file dropped on the window
  enters Reading like one from the picker, but only from Idle or Refused, and
  not while a dialog is open or in an archive. Reading finds out what the file
  is, and for a video its length and its still. Only Idle or Refused can enter
  Pasting in the focused message box. Pasting keeps the caption in place while
  its worker turns clipboard pixels into a PNG or reads a copied image file.
  A picture with its preview leads to Chosen, an empty clipboard to Idle and
  an error to Refused. Removing the file or losing access drops the receiver.
  Nothing goes out until Send.
  Recording keeps the place for a voice message or a recording of the screen
  under a nonce, and takes nothing with another one. Chosen and Failed name who
  can open the file. Sending
  binds the file, its text and a nonce in one parcel, and a failed one stays
  until the user tries again with exactly that parcel or removes it. Removing
  returns its text to the message box. A recording that is nowhere else goes back
  to Chosen with it, and only removing it from there drops it. Refused says why a file can't go. A pick
  can only be cancelled in its own dialog. The Linux chooser accepts exactly one
  local file URI. Cancel and Escape return to Idle. GTK can report Escape as the
  generic portal response Other, so that response also dismisses the picker.
  Transport errors and invalid selections enter Refused.
  Recording keeps the place for a file that something else records, under a nonce.
  A result with another nonce changes nothing.
- [Desktop `Keys`](../crates/clarity-desktop/src/channel_paste.rs) recognizes
  paste shortcuts in the message box. Ready waits for a shortcut, Modified
  remembers its key if Ctrl or Shift comes up first, and Handled ignores the
  release after a text paste or a press already handled. A release, loss of
  focus or leaving the conversation returns to Ready.
- Voice, a state of the same `Upload`, records a [voice
  message](../crates/clarity-desktop/src/voice_message.rs) and owns its recorder,
  so leaving the state closes the microphone. Its `Tape` is Due until the next
  frame opens the microphone, and then Runs. The red dot shows once it hears
  something. Every frame that draws the recorder with no dialog over it leaves its
  number, and the microphone closes as soon as the last one is not the frame before. `Then` says what becomes of the file: Wait, Left, which adds why it
  ended, or Send. A file leads to Chosen, no sound to Idle and a failure to
  Refused. **Stop sending** takes a voice message back to Chosen, because nobody
  else has it. For the same reason quitting asks, and Esc closes an edit or a search
  first and does nothing to it while the keyboard is on something else. Voice drops
  what only loads to be played, and nothing plays while it lasts.
- [`Playing`](../crates/clarity-desktop/src/playing.rs) has every voice message
  and video that was started, each with its place. What each does is the state of
  its [player](#media-engine-clarity-media). Starting one pauses the others. One closes with
  its message, its draft or the access to it, and with **Stop listening** in the bar
  that the last one has on every page without its card. A page that begins after the
  message is no sign that it is gone.
- [`CanRecord`](../crates/clarity-desktop/src/can_record.rs) is Unknown, Checking
  on a thread of its own or Known. The menu offers only what is Known.
- Desktop `Read` (`channel_files.rs`) is what somebody wants of the file in one
  message: Play, Save or Open. Its `Fetch` is Going, Done or Failed. There is one
  of each per message at most, also in an archive, and they take turns with the
  server. Voice messages and videos have a line of their own, so that a small
  file never waits for a large one. Open saves the file first, unless it was
  saved for that before, and hands it to the app of the system only if its ending
  and its first bytes are those of a video (`downloads.rs`). A missing or expired
  attachment retires a Read when the page refreshes. So does having no page at
  all. Leaving the conversation drops what only loads to be played. Only one
  video is in memory at a time: playing another one drops it.
- Both start their `Work` on the next frame, which then owns a unique receiver.
  Removal, dismissal and denial drop it, so a late answer changes nothing.
  Looking at another conversation changes nothing either.
- [Desktop `Viewer`](../crates/clarity-desktop/src/picture_viewer.rs) shows the
  original of one picture over the window. A `Fetch` gets it, and the small
  picture stands in until then. Its `Zoom` is Fit or Actual, and Actual holds
  what part of the picture is in the middle. A press goes from one to the other,
  but only while the window has no room for all pixels. Actual never shows a gap
  that could be picture. Closing it, another conversation, or the end of the
  message or its file retires it and what still loads.

- Desktop [`Phase`](../crates/clarity-desktop/src/screen_recorder.rs) goes from the choice
  to the moment a recording is with its conversation: Off, Choosing, Starting,
  Running, Ending, Look, Failed and Over. It has one place in the app and runs on
  any page, also while the window is hidden.
  - Choosing has a `Picker`: Asked, Listed, or Opening with a ticket. What opens
    for an earlier ticket finds it gone, and its devices close.
  - Stop, 2 minutes, the largest file, a closed source and a lost microphone all
    lead to Look, which says why unless somebody stopped it.
  - Record again leads from Look to Choosing and holds the earlier recording until
    the next one runs. Cancelling, stopping before the first picture and a failure
    all lead back to the earlier one.
  - Over tells the conversation once: Sent goes out at once, Kept waits in its
    message box, and Nothing frees the place. Closing Look is Kept. **Review and
    send** in the message box leads back to Look, and a recording goes out only
    from there, never along with a text. If that
    conversation is gone, closing does nothing, and `Download` (None, Saving, Saved
    or Failed) puts a copy into the Downloads folder.
  - A conversation that goes away, or that the server refuses, hands back a recording
    that the server does not have. It waits until the recorder is Off, and then
    leads to Look.
  - Whatever leads to Choosing turns the microphone and the sound off again.
  - A recording that plays in Look pauses when the window is minimized or in the
    tray, like a video in a conversation.
  - The place that `Upload` keeps for it has the same nonce. Another account or another server ends all of it.
  - A recording that takes the microphone mutes the call once, when it starts. It
    changes nothing else of a call, a shared screen or a room, and none of them
    ends it.
  - Until the server has a recording, `has_recording` holds, also while it waits in
    a message box or could not be sent. Quitting asks as long as it does.

- [Browser Transfer, Selection and FileView](../web/src/features/groups/session/file-machine.ts).
  Selection is a part of the [draft](#browser-groups). Pasted pictures, including
  clipboard items without a filename, follow the same selection and size checks
  as picked files. Selection keeps a file local
  until submission, binds a send nonce and
  retries only on user action. Acknowledgement or cancellation releases
  it. Recording holds its place for a voice message or a screen in the making,
  or in the look at it, and a file with another nonce changes nothing. Reading does so for a chosen
  video until its length, its size and a still are known. A recording exists
  nowhere else, so no other file replaces it, and cancelling its upload makes it
  Chosen again. Sending an ordinary text message, a failed post, another page or
  an interrupted history refresh keeps the file selection and any upload. A fresh
  Transfer authenticates the selected account on its own socket. It
  requires matching upload receipts or exact download metadata and chunk
  lengths. Timeout, dismissal or disconnect retires the operation, and so do 25
  seconds in which nothing moves. Losing the conversation or the account aborts
  it. The server shares a file with its last byte, and a socket that closes still
  sends what it was given. So the last piece stays in the page until the rest has
  left, and a cancel before that leaves nothing behind.
  FileView accepts only the current ticket. It downloads a file or loads the
  original of a picture to show it large, both only when the reader asks. The
  pixels are drawn on a canvas. Closing the large view or leaving the message
  releases the bitmap and aborts pending reads. File controls remain active
  during background group requests, including a read marker triggered by
  focusing Download. Only an explicit download and a player create a
  local blob URL, and take it back when they are done.
- [Browser Gallery](../web/src/features/groups/session/pictures-machine.ts) and
  [desktop `Gallery`](../crates/clarity-desktop/src/channel_pictures.rs) have
  the small pictures of all messages in memory. The server makes them, so
  they stay small whatever a file holds, and only these load by themselves.
  Each is `waiting | loading | shown { image } | failed { error }`. One that
  comes near the screen gets in line. If it leaves before its turn, it gives
  the place up. One loads at a time and at most 12 start in a minute, which
  leaves half of the server's limit to people. After an error that passes, the
  line rests, and a picture gets three tries. One that someone asks for goes
  first, waits for nothing and fails with its reason. Results count only for
  the picture that is loading. At most 40 stay decoded, beside those on
  screen. A picture goes when its message leaves memory or its file expires.
  The still of a video on the desktop is one of these pictures. The place of a
  video has its final size before the still is there, from what the message says.
  When the browser is set to save data, each one waits to be asked for. The
  desktop also waits while two files of people are on their way.

- [Server Progress](../crates/clarity-server/src/groups/file_socket.rs)
  belongs to a single authenticated upload. After permission and size
  checks it accepts exact binary chunks through the last remainder.
  Wrong lengths enter Invalid. Complete allows decoding off the database
  thread. Both states are terminal. Disconnect or timeout drops partial
  data. A completed upload may commit even if the acknowledgement is lost.
  A video with a still has two of them, one after the other.
- The SQLite transaction rechecks the principal and write access before
  storing the file with its message. A repeated nonce must match both
  caption and file. Each fetch checks the current reader, signer, blocks,
  message and expiry. Deletion and retention remove the file. Expiry
  leaves only a marker until the parent message is removed.

- [A stored voice message or video](../crates/clarity-server/src/groups/media.sql)
  is arriving, posted, going or a marker. It arrives in parts and counts with
  its whole size from the start. Only the step that creates its message makes it
  posted, and it does so once, if all parts are there. A lost connection, a
  refusal, the end of its time or a start of the server make an arriving one
  go. So do the deletion of the message and the seven days for a posted one.
  Going is final: nobody can read it, and its parts are taken away in small
  steps. The last step leaves the marker if the message is still there, and
  otherwise nothing. Late work for one that is going finds nothing to change.
  Every step for a person checks their device, membership and blocks again.
- [Server Upload](../crates/clarity-server/src/groups/media_socket.rs) stands
  for an arriving one on its socket. However the socket ends, dropping it asks
  the database to let the row go, which does nothing to a posted one.
- [Server Pace](../crates/clarity-server/src/groups/media_socket.rs) is the
  clock of a transfer in either direction. It counts the bytes that have
  passed. They may have taken three minutes and one second for every 25,000 of
  them. Later than that is final and ends the transfer. It also says every 15
  seconds that the access of a slow sender is due for a check. Each part has a
  check of its own, also when a repeated send stores nothing.
- [Server Cleaner](../crates/clarity-server/src/groups/metadata.rs) follows the
  boxes of an MP4 or MOV file, or the elements of a WebM file, while it arrives.
  Head collects the size and kind of the next one. Body passes its content on,
  or zeros if no player needs it. A first header that a program left between
  the samples becomes zeros too. Whatever follows the film in an MP4 or MOV
  file and is no box becomes zeros up to the end. These are errors, and the
  upload fails: any other box that does not end inside the one around it, a
  file that ends in the middle of one, and a film without a readable header or
  without samples. A WebM file may end anywhere, because a recording that was
  cut off still plays.

## Text channel history

- In the browser every message has a [ReactionState](#browser-groups) of its
  own, and in the desktop conversation it has [Presses](#text-channel-history).
  Matching responses replace the same part of the history or search page. A
  successful reaction preserves the draft, reply target and cursor. No client
  automatically retries a reaction. Desktop retries a history read on transient
  failure.
  Archives show reactions and take none. The server transaction checks membership,
  both sides of blocks, the limit of 20 emoji and the cursor before committing
  the write. It ignores the revision, because a reaction outlasts an edit.

- [Browser ReplyChoice](../web/src/features/groups/session/channel-machine.ts)
  and [desktop ReplyChoice](../crates/clarity-desktop/src/channel_chat.rs)
  start plain. Selecting a message pins its ID and revision. Another
  selection replaces them. Missing or changed originals disable new
  sends until the selected revision is visible again or the user cancels
  or reselects. The browser keeps the whole original with the draft, because
  the history may let go of it while someone writes. It counts as missing only
  when the loaded history covers its time without it, and otherwise the server
  decides. Cancel preserves the draft. Pending sends and explicit
  retries bind the same target and nonce. Both clients empty the composer on
  Send. On the desktop the message then owns its target. In the browser,
  acknowledgement retires the target in place, keeping focus, text
  typed since and any open message editor. A refused post returns its text
  in front of anything newer, and an unconfirmed one keeps the newer text. Losing access retires the composer. In the browser, going elsewhere does not.

- Browser and desktop accept SearchMessages wherever history is readable.
  Search enters the same pending and reply transitions as history. A
  filtered page preserves the term for refresh and older requests, with
  explicit retry on desktop after a transient failure in a writable chat.
  Filtered pages never offer an automatic or manual read marker.
  In the browser, Close search and a successful post clear the filter. An edit
  or a deletion changes the result in place. Closing the search returns to the
  place in the history where it began.
- [Desktop `Search`](../crates/clarity-desktop/src/channel_search.rs) is
  Closed, Typing or Showing. Showing keeps the history behind the results, so
  closing the search returns to it exactly where the reader was. Esc, sending
  and leaving the conversation close it. An edit or a deletion made in the
  results changes both and keeps them. An answer that comes after the search was
  closed changes nothing, unless it is a refusal.

- [Browser ChannelState](../web/src/features/groups/session/channel-machine.ts)
  is `closed | loading { query } | failed { query, error } | page { page, query, read, next }`.
  Only one conversation is on screen. Its query object identifies the read,
  so whatever retires a read replaces the query, and a late reply matches
  nothing.
  A page is one run of messages without gaps up to the newest, and it grows
  while someone reads back. A reply has up to 30 messages and replaces its
  part of the run, so changed and deleted messages go with it. If the end
  moved on too far to meet the run, the run starts again from there.
  A page stays while `next` reads something else: older messages, a search,
  the latest ones, or the same ones again after a lost connection. A failure
  there leaves the page and offers a retry. A first read that fails keeps only
  the query. If the message that a read starts from is gone, it leaves the run
  too, and the part around it is read instead.
  An idle roster push or a successful non-channel reply checks for a rising
  unread count, unread messages missing from the page, or more visible
  unread posts than the account now has after a linked read. A channel reply
  never triggers another read.
  [Readings](../web/src/features/groups/session/readings.ts) knows which
  messages on screen are old, and they are read again one part at a time. Every
  part comes with the `activity` that the server had counted to by then. When a
  roster has another number, the part is old. The page counts nothing itself, so
  it does not matter whose change it was. A block by someone else has no number,
  so a part is also old after a minute. Older servers have no `activity`, and
  there it is old after five seconds. An archive has none either, but nothing
  changes there. Something else on screen begins without any reading. While
  someone changes things without a pause, three parts are read at once and then
  one every five seconds. In a hidden tab nothing is read again until someone
  looks at it. A read that finds the server busy changes nothing, and for five
  seconds nothing else is read again.
  Its emoji keep their places under a message that is read again, and new ones
  stand at the end.
  Older messages, polls, unread refreshes, reactions and changes in place keep
  the query and with it the reading position. Moving replaces it.
  A post from a search moves to the latest messages. A denied write, a new block, a changed DM or
  lost channel access closes the conversation at once, even during a read. The
  session opens it again from the new roster while it is on screen, except for
  an archive, which only the user opens.
  The session keeps the last page of each other conversation in memory, so
  returning shows it at once while the latest page loads.
- [Reading position](../web/src/features/groups/components/conversation/use-reading.ts)
  is the first visible message and its distance from the top. If that message
  is deleted, the next one on screen keeps its place. It is taken
  while scrolling, because a list that is about to go has no sizes. The session
  remembers it for the history of each conversation, and at the end there is
  nothing to remember, so new messages move the view along. New messages,
  pictures, a keyboard and a new window size keep the same message in place. An
  open message editor stays in view, with room for the button that leads to
  the end. So does a message to react to, while the emoji take half of a phone.
  A message with a menu, a panel or a card open beside it stays where it is, also
  at the end, and new messages move the view along again after that.
  Older messages load a screen before the top is reached.
- [Browser NewLine](../web/src/features/groups/components/conversation/new-line-machine.ts)
  is `none | unread { id, sight } | read { id, sight, through }`. The line
  stands above the first unread message. After this window read to the end by
  itself, the line stays where it was. Messages that arrive while someone
  watches the end get none. Writing something or **Mark as read** takes it
  away. If every message of others on the page is unread, the line belongs
  further up. The browser then reads older messages, up to 300, before the end
  counts as read, because afterwards nobody can tell where the new ones begin.
  `sight` is `unknown | above | seen`, and starts over where the line moves.
  While it is `above`, a button with the number of new messages leads there.
- [Browser Jump](../web/src/features/groups/components/conversation/jump-machine.ts)
  goes to one message: `resting → seeking { goal } → found { id } | missing`.
  Seeking reads older messages until the goal is among them, up to 1,500, and
  can be stopped. A reply names the author and the start of its original but
  not its ID, so the closest message before the reply that fits both is taken
  for it. Found stands out for two seconds and rests. A read that fails also
  ends seeking, because the history says so and offers another try. `deleted`
  says for five seconds that a message went away while someone had something open
  for it, such as the search for a reaction. It never ends seeking. The rest of
  the word that they type then goes nowhere, and not into the message box.
- [Browser OpenCard](../web/src/features/groups/components/conversation/card-machine.ts)
  is `none | open { code, anchor, origin, keyboard } | closed { code }`. A
  press on the name or picture beside a message opens the card of that person
  there, and the same press again closes it. There is never more than one.
  `closed` keeps the person, because an action of the card may still ask
  something, such as whether to remove them.
- [The keyboard](../web/src/features/groups/components/conversation/use-history-keys.ts)
  turns the history with Page Up and Page Down from anywhere, also while the
  cursor stays in the message box. Tab stops at one message only: the last one
  that had the focus, or one on screen when that one is out of view. From
  there Up, Down, Home and End go to other messages, and Esc goes back to
  writing. When a control goes away with its press, the focus goes to the
  message around it, or to the message box. One message at a time shows its
  tools: the one with something open, or else the one that the pointer or the
  keyboard went to last.
- Return sends where the main pointer is a mouse, and Shift+Return inserts a
  line. On a touch screen Return inserts a line and the button sends. The Return
  that ends a composition belongs to the input method everywhere.
- [Desktop Chats](../crates/clarity-desktop/src/channel_chat.rs) owns the
  open conversation and the ones left behind, per group and channel. They
  share one connection and one request at a time. Drafts, replies, open
  edits, chosen files and unsent messages live only here, in memory.
  Leaving a conversation closes its search, and it is not read again until
  the user comes back. Its messages on the way still go out. Coming back
  continues where it was and reads what is new. The last eight left
  conversations keep their page, and so does every one that holds something
  the user wrote. Losing the channel, archiving the conversation, or another
  server, identity or account drops it with its draft and the answer on its
  way. A newly blocked person's messages leave the page before it is drawn
  again, and the draft stays.
- `Cursor` is where typed words go: Away, Here, Composer, Search or Edit.
  Coming to a conversation, answering somebody, agreeing to delete a message,
  or closing an edit, a reply or the search asks for the message box. So does
  attaching, sending or taking something back, and any other button that goes
  away when it is used. One that goes away by itself moves nothing, because the
  key that is just being pressed was meant for it. Esc asks for the message box
  even when it closes nothing, because egui takes the focus from everything
  then. The find shortcut asks for the search, and an edit asks for its own
  field. The field takes the cursor when it is drawn, which leaves Here. While
  no text field has the cursor there, typed words go to the message box. In an
  archive the newest message takes the focus instead, and until it is here the
  place where it will be. When the messages of an archive don't load, or a
  conversation can't be shown, **Try again** takes it. The user comes to a
  conversation by opening it, or by waiting at its place for the first roster
  or for the answer to a message request. A conversation that opens because
  access to another one was lost stays Away, so words meant for one place never
  end up in the other.
- `Picking` (`mentions.rs`) is the list of people that an "@" opens, or of emoji
  after a colon and two letters: Closed, Open or Settled. Open owns Up, Down,
  Enter, Tab and Esc, so Enter sends only while it is not. Settled remembers the
  sign that was dealt with, or the list would come back at once. The message box
  and an open edit have one each. A second colon after the exact name or keyword
  of an emoji puts it in the place of the word without the list. Each list
  action targets the friend code or emoji, even when only the name is shown,
  so a delayed click cannot pick a replacement with the same name.
- `State` (`emoji_panel.rs`) is what the panel of emoji is for: Picking or
  Editing the quick reactions, both with the text of the search. Editing has
  five places. One that is taken out stays free, so nothing moves, and the next
  emoji takes the first free one. With none free it is refused. What is chosen
  is saved at once, so closing loses nothing. It opens as Picking.
- `Presses` (`message_reactions.rs`) is what the user pressed under one message:
  Waiting or Failed, and no entry when nothing is left. A press shows at once,
  dimmed. The first one is on its way while `State::Pending` names it. A later
  one for the same emoji takes the place of one that still waits, so quick
  presses end where the last one says. A refusal that is only about one emoji
  leaves the others alone. Any other failure takes all of them back. The message
  says why, until **Try again**, **OK**, the next press or a page that shows that
  only the answer got lost. What waits while the server is away goes out over the
  next connection, once its page is here, also from a conversation left behind.
  - An emoji keeps its place under the message while it is on screen. For a second
    after a press an emoji that nobody has any more stays there too, so a second
    press hits the same one.
  - Only a message that came with `emoji_reactions` gets the command `React`,
    because an older server closes the connection on it. Any other one gets
    `SetReaction`, with five emoji and one reaction for each account.
- `Ear` (`channel_chat.rs`) tells whether the connection of the conversations
  hears when one changes: Deaf, Off, Asked, On or Later. The numbers called
  `activity` belong to one connection, so the ones in the roster of the app say
  only that the server has them. This connection asks for its own list once,
  when a page is there and nothing else is to be done. A refused one is asked
  for again after a minute. The end of the connection leads back to Off.
- `Readings` (`channel_readings.rs`) knows which messages of a page were read
  since its number changed. A number is compared only when a roster or a page
  arrives. An answer to the user's own command makes nothing old.
- Its page is `State`: Initial, Ready, Pending, Retry or Denied. Pending owns
  one reply receiver. Only the matching group, channel and message ID enter
  Ready. The page stays on screen until an answer replaces it, so a failed
  read never blanks it.
  - What is in view is read again when `Readings` says that it is old, and once a
    minute. Without numbers it is read every five seconds. The read has the
    filter that is shown. A hidden or left one waits. An archive isn't read again,
    because nothing new comes there. So nothing says "Reconnecting…" over an
    archive that is here already. An unread count that
    disagrees with the latest page moves that read forward. During a request
    `RefreshHint` remembers the newest count, including zero after a linked
    device marked it read, and causes at most one more read. A refresh the
    user asked for wins over counts and survives later pushes. Searches and
    archives ignore both.
  - A timed read that fails keeps the page and any open edit, and the timer
    tries again. A lost connection keeps the page and reads it again once it
    is back. Any other failed read enters Retry with the same request and
    repeats it after five seconds, or as soon as the user asks. Retry never
    repeats a write. A failed older page asks for the same page again.
  - A reply, edit, deletion or page cursor refused because its message changed
    or is gone reads the latest page at once. The draft and the pinned reply
    stay. A refused reaction says so at its message.
  - A denial, a missing channel or a malformed answer clears the draft and
    unsent messages and enters Denied until the user opens it again.
- `Delivery` belongs to each message the user sent: Waiting or Failed. Send
  hands the draft over and empties the composer, so typing never waits.
  Messages go out in order, each with its ID, text and reply fixed. A failed
  one holds up the rest until the user tries again with the same ID, takes
  the text back into the composer or discards it. Nothing is sent again by
  itself. Enter sends and Shift+Enter inserts a line.
- `Scroll` (`channel_scroll.rs`) holds the reader's place: at the End, At a
  message, or on the way to Show one. The list moves so that this message stays
  where it is on screen, whatever loads, changes or goes away above it. Only
  the reader, a sent message, **Jump to latest** and a quote lead elsewhere. At
  its End the list stays there when more arrives. Near the top, Ready asks for
  the rows before the first one with the current filter. An empty or duplicate
  page ends that. A reload replaces the overlapping tail, falling back to the
  new page if nothing overlaps. A reaction to an older message requests the slice
  that ends there and updates it in place.
- `News` is where the line above the first unread message stands: Unknown,
  Looking, Nothing, Above or Seen. When all of a page is unread and there is
  more before it, Looking reads the page before, until there are 300 messages.
  If that isn't enough, the line stands above the oldest of them, and the
  button that leads there says "More than 300 new messages". Until it is
  done nothing marks itself read, because the server then forgets what was new.
  The line outlasts the marker. It goes when the user writes, marks everything
  read or leaves. Messages that come while the end is in view don't move it.
- [Desktop `Arrivals`](../crates/clarity-desktop/src/channel_arrivals.rs) is for
  people who listen: Nothing, or Shown with the messages of the last page. What
  others wrote below the last of those that is still there is read out, up to
  three messages whole and more of them as a number. Results of a search and
  another conversation leave it alone, so that afterwards a screen reader says
  what came in the meantime. The words go away after four seconds.
- `AutoMark` lets a focused view of the newest message mark itself read, once
  `News` knows its line. A refused or interrupted marker pauses it until the
  next page, so it cannot loop. A page covered by a dialog is not being read.
  **Mark as read** works in both states.
- The browser edits a message in place, in the [draft](#browser-groups) of its
  conversation. Up in an empty message box opens the editor of the last own
  message, unless one is still on its way. Delete asks first. A confirmed change also reaches a message
  further up and a search result.
- [Desktop Change](../crates/clarity-desktop/src/message_change.rs) starts
  Idle. Editing or Confirming binds an owned post ID and revision. A changed
  target shows the edited text to copy until dismissed, unless the message
  already reads as the edit intended. A deletion that was refused because the
  message changed says so in the same place. Only a matching target can submit.
  An edit waits in Saving with its text frozen. Success clears it. A failed
  save or a lost connection returns to Editing and reads the page again. Esc
  cancels everything but a save on its way. A submitted or interrupted deletion
  clears. Up in an empty message box edits the last own message, or goes on with
  the open edit. It does nothing while a message is still on its way.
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
  marker. After a failed mark the desktop waits for the next page.
- SQLite serializes membership checks and writes. Retained posts are
  unique by channel, selected account and client nonce. Replays require
  identical content. History uses the oldest visible ID as an exclusive
  cursor and sorts by insertion order independently of wall-clock changes.
  Each membership's per-channel read position only moves forward through
  authorized, visible IDs. Leaving removes it. Joining starts at the tail.

## Group voice

- [Peer admission, `Access`](../crates/clarity-server/src/groups/peer_socket.rs)
  starts Offered with the hash of a one-use ticket. The peer and screen
  fields carry the same ticket. The first valid Hello selects Attached
  for peers or Screens for the previous screen protocol. RTC admission
  consumes either choice, or an unclaimed offer, and enters terminal
  Entered. A client without a control socket uses LiveKit subscriptions.
  Removal, disconnection or a full signaling queue retires the session.
  A replacement receives its own identity and ticket.
- [Native grant and signaling](../crates/clarity-client/src/voice.rs)
  and the [browser grant](../web/src/features/voice/voice-machine.ts)
  prefer Peers when both tickets are offered. Screens and Legacy require
  permission to use server forwarding before opening RTC. The native
  Peers state activates a pending socket only for a matching RTC identity.
  Forwarded uses LiveKit audience reports and an optional screen catalog.
  Reconnection starts with a new grant and the current preference.
- [Media routes](../crates/clarity-server/src/groups/peer_routes.rs)
  are rebuilt on entry, departure, Publish, Watch, Stop, preference changes,
  retry and sustained sender pressure. A microphone goes to the other
  participants while open. A screen and its optional audio go only to its
  watchers while live. Pause keeps the selection and withdraws the links.
  Stop, replacement and departure forget the selection. Each listener can
  choose up to four screens.
  - Each direction of a source starts Peer with its own negotiation ID.
    Either endpoint choosing server forwarding enters Requested for that
    pair. A participant using an older client needs the updated participant
    to opt in before the two exchange media.
  - For an [older viewer](../crates/clarity-server/src/groups/screen_demand/legacy.rs)
    the authenticated voice socket sees each screen video as Available
    until that viewer subscribes to its LiveKit track ID. Watching ends on
    unsubscribe, unpublish, replacement or departure. A muted video retains
    its selection. A microphone or display-audio subscription cannot start
    the screen. The last viewer to stop removes the server route.
  - Only the publisher reports pressure for a current direct link. Three
    poor samples at least one second apart take Clear through Once and
    Twice to Limited. A healthy reading clears it. Count a browser's
    bandwidth limitation on fresh outgoing video or at least 5% packet
    loss on a fresh RTCP report. Reading the same report twice adds no
    evidence. A gap over 12 seconds expires it, allowing for sparse audio
    reports. Two or more such links for the same publication
    move together to Capacity and share a single server upload. Unaffected
    links stay direct. Fewer than two server recipients release Capacity.
    A failed negotiation retries with a new ID. Signals and feedback for a
    retired ID have no effect. The server accepts only the media lines
    assigned to the link, in order, and ICE candidates for those lines.
    A microphone has one audio line. A screen has a video line and, when
    announced, an audio line.
- [Browser routing and negotiation](../web/src/features/voice/peer-machine.ts)
  accepts one Welcome in Opening. Joined accepts only full layouts naming
  this participant and its own links. Invalid transitions and close enter
  terminal Closed. Each direct sender waits for an answer and each receiver
  for an offer. The matching description drains queued ICE once and enters
  Ready. Closing discards the queue. An outgoing screen is Off, Announced
  without packets for discovery by an older client, or Sending to the
  server while an authorized viewer needs it. The last Stop, pause or
  withdrawal closes the media path. A watch survives changes of path.
  The viewer detaches the old sound track before attaching the replacement
  to that selection. A late track after Stop never enters the mixer.
- [Native route plan](../crates/clarity-client/src/voice/peers/plan.rs)
  combines the latest authorized layout with current captures and watches.
  Each change selects the direct links, the server subscriptions and the
  [publisher outputs](../crates/clarity-media/src/voice_link.rs) that
  may send RTP. A delayed layout cannot reopen a muted microphone or a
  stopped screen. Each [direct link](../crates/clarity-client/src/voice/peers/link.rs)
  goes from Starting to Active on connection. Disconnected can return to
  Active during a grace period. Failure drops the transport. A timeout in
  Starting, Disconnected or Failed requests one replacement and enters
  terminal Replacing. Callbacks belong to the link that produced them.
  The call reports Idle, Peer, Server or Mixed from the plan, including the
  reason for automatic forwarding. OlderParticipant explains an incompatible
  participant and Legacy identifies an explicitly accepted older server.
- [Native peer credentials](../crates/clarity-client/src/voice/peers/renewal.rs)
  wait in Scheduled until the server-relative refresh time. Waiting owns
  one reply while existing calls continue. A fresh grant updates the
  credentials for later links and schedules the next check. A timeout or
  transient refusal schedules a retry. A first capture grant replaces any
  pending reply. Losing membership ends the call.
- [Direct picture requests](../crates/clarity-media/src/voice_link/picture.rs)
  start Ready. Connection or decoder feedback asks the shared encoder for
  one whole picture and enters Sent. The next request at least 300 ms later
  can ask again. Dropping the link or replacing the encoder invalidates
  its outstanding callbacks.
- The native publisher gets the local viewer list from the authorized
  [route plan](../crates/clarity-client/src/voice/peers/plan.rs). Only a
  live publication matching both the publisher and video ID reports a
  snapshot. Each direct or forwarded watcher counts once, regardless of
  route or picture quality. An old layout cannot clear a new audience.
- [Subscribers](../crates/clarity-desktop/src/audience.rs) starts `Unknown`.
  A snapshot makes it `Known` even if empty. Each snapshot replaces the last.
  A new watcher takes precedence over someone leaving. Pause and in-place
  changes keep the list. Starting again, stopping, failure, recovery and
  leaving clear it silently. A server without reports stays Unknown.
- [Call sounds](../crates/clarity-desktop/src/group_voice.rs) compare
  successive media rosters only while connected and listening. The initial
  and recovery rosters set silent baselines. A watched screen ending, a new
  screen, a new participant and a departure take precedence in that order.
  A viewer already subscribed during startup is announced once when the
  share becomes live. Local watch, pause, volume and statistics
  changes stay quiet.
- [Desktop audio setup](../crates/clarity-desktop/src/voice_setup.rs) shows
  the saved choices, which a running call takes over in every frame. A chosen
  device that isn't connected stays the choice and says so.
  - `Look` finds out what is connected while a picker shows. Due starts one as
    soon as a picker shows, Running owns the reply of its thread, so two never
    overlap, and Rested waits three seconds before the next. An answer, or a
    thread that ended without one, leads to Rested. A page that closes leaves
    the look running, and its answer still counts.
  - `Test` is Off, Running with the meter, or Over when it ended by itself.
    Closing the page, starting a call and a second press stop it. In a window that
    is minimized or hidden it runs until its ten seconds are over. Choosing another
    microphone or other processing starts it again with that.
  - The sound that tries the speakers is a `Test` too. One that was played leads to
    Off, and one that was not to Over, which the page tells until the next try or
    until other speakers are chosen. Closing the page or joining a call ends it early.
- [Microphone test](../crates/clarity-media/src/voice_test.rs) creates a
  private Measuring meter at zero. Each S16LE buffer replaces the peak.
  Stop, failure, end of stream or timeout after ten seconds enters
  terminal Stopped. Late buffers cannot revive the meter. The worker
  checks cancellation before starting capture and discards audio locally.
- [Speaker test](../crates/clarity-media/src/speaker_test.rs) is Playing until the
  chosen speakers have played two notes to the end, which is Played, or until they
  fail or five seconds have passed, which is Failed. Both are terminal. It has a
  pipeline of its own beside a running call.

- [Desktop calls, `Call`](../crates/clarity-desktop/src/group_voice.rs) are
  Idle, In(phase, session), AudioUnavailable or Ended. Joins come through
  [`Starting`](#desktop-app-clarity-desktop) and need an enabled voice channel in the current
  roster. They leave every conversation as it is.
  Joining the channel you are in only shows the call. Another
  channel detaches the old session from any phase, releases its
  shortcut and starts Joining with a fresh receiver. Joining becomes
  Muted on connection, or Deafened if a switch retained deafen.
  Explicit unmute enters Opening, then Live on publication or
  MicFailed for listen-only retry. Muting waits for the worker to
  confirm mute. Mute also cancels an Opening microphone. The worker answers each request to open the
  microphone once and confirms once per open period, so a release
  and a mute request that cross cannot leave a second answer to cancel a
  later Opening. Mute in MicFailed is the user who has read why. Choosing another microphone there
  leads to Muted too, because nobody has tried that one. A microphone that opens
  while the phase is Muted, Returned or MicFailed is closed again, so whoever reads
  that they are muted is muted.
  Losing the connection enters Reconnecting, or Interrupted for somebody who was
  talking. Both keep Leave and channel switching, release any held or global
  shortcut and disable the audio controls. Fresh ICE restores only Muted or Deafened.
  From Interrupted it enters Returned instead of Muted, which the page tells
  with **Unmute** until the user unmutes, mutes, deafens or dismisses it. A key
  that was held is let go of before that, so push to talk never leads there.
  The sidebar names Returned and MicFailed on every page, and after them a share
  that failed, ended or did not change. Otherwise it says Connected.
  A lost worker or failed command submission ends the call. Ended keeps
  the worker's reason, and the page says what happened and what to do. A roster
  that lacks the group, enabled voice or the original voice
  channel also ends it, including while joining or reconnecting. Dropping
  the session retires capture and discards late worker events.
  AudioUnavailable drops the session, including any shortcut, when what plays
  and sends the sound failed. A lost device does not end a call: without the
  microphone the phase is MicFailed and listening goes on, and `Speakers` in
  the session turns from Fine to Gone until they play again or others were
  chosen. Known is Gone after the user has read it, and choosing others that are silent too
  says it again. The page, a watched screen that hides it and the sidebar say so.
  Ended and AudioUnavailable explain themselves on every screen until the
  user closes the message or joins again. The page of a call closes with it.
  The call runs on every screen and while the window is hidden. Leaving,
  lost access or another server, identity or account drops the session and
  its private event receiver. A new join always starts muted.
  Deafen waits in Deafening for Deafened. Undeafen waits in Restoring
  for Listening and returns to Muted. Each remote participant has a
  separate Volume. Dragging previews the value until release. Muted
  retains the previous percentage and restores it on local unmute.
  The mix applies only to the current participant session.
- [`CallModel`](../crates/clarity-desktop/src/call_model.rs) is all that
  drawing reads about a call. It is derived from `Call` every frame, like the
  status in the tray, so the call page, the call bar, the sidebar and the tray
  cannot disagree. Under the voice channel the sidebar joins it with the
  roster, in the order of the group: the roster lists people up to two seconds
  before the call meets them, and they stay dimmed until it has. `Port` is the worker behind a session. In debug builds a
  demo can take its place and goes through the same transitions.
- [CaptureGate](../crates/clarity-media/src/voice_tx.rs) starts Silent.
  Explicit permission opens gain, mute or a lost microphone returns to
  Silent. Any other error or explicit retirement moves either state to terminal Failed
  and closes microphone gain and every screen and application audio valve
  before worker cleanup. Pending first packets stay blocked until unlink.
  Only an error notifies the worker. Late permissions, answers, new tracks
  and resume requests cannot reopen this publisher. Ordinary microphone
  mute leaves sharing intact.
- [Native speech detection](../crates/clarity-media/src/voice_speech.rs)
  runs separately on each post-volume microphone and on your own microphone
  behind its mute. A remote report follows the same timing and discarded
  buffers as playback. The meter has a bounded queue and waits for the
  playback clock. Quiet enters Confirming on a voiced 16 ms frame. A second
  consecutive frame enters Reported. After 80 ms a fresh pair is required.
  A miss clears confirmation. A gap or discontinuity resets the detector.
  A reused [audio pad](../crates/clarity-media/src/voice_rx/audio.rs) goes
  from Current to Waiting for a marker behind the old audio. Only the latest
  marker can restore Current. Detaching retires the route.
- [RemoteMic](../crates/clarity-client/src/voice.rs) derives Silent or Open
  from the current media announcement or an older participant's server
  publication. Only an unmuted microphone audio track counts as Open.
  Silent clears recent speech. The local mute follows
  the participant SID and account through microphone changes. Leaving retires
  the row. Saved microphone levels follow the friend code across calls
  and switches between direct and server playback.
  Both clients display media activity only inside the connected
  group and channel. Other channels keep the consent-filtered group view.
- Desktop participant activity starts Quiet. A confirmed report enters
  Speaking for 200 ms from the sample, extended only by newer reports.
  Expiry renders as silence. The ring requires an open microphone, a live
  call and audible playback for this listener. Your own ring follows the
  open microphone. Mute, deafen, device and connection transitions enter
  Reset with a timestamp. Samples older than the reset cannot revive the
  ring. Departure retires the row.

- [Desktop push-to-talk](../crates/clarity-desktop/src/talk.rs) follows the saved
  choice, when a call is joined and while it goes on. Off is Manual, in the window is
  Window and in every app is Global. Leaving Manual mutes. F8 enters Holding until
  release. Hidden or unfocused frames cancel a hold and require an
  observed release before a new press. A down during a dialog or
  unfocused frame also enters AwaitRelease, even from Idle. A release
  followed by a press in one frame retires the old guard and waits for
  another release. The last F8 event preserves evidence of a held key
  when focus loss clears the framework's key state.
  Each key-down yields one press. If it arrives while an earlier press
  or mute settles, the call keeps the latest one until it can open the
  microphone. A share that is starting holds neither a press nor the
  button back. A key that goes down while the call joins, reconnects or is
  deafened, or during a dialog, does nothing and has to come up first.
  Windows and Linux can request Global. A dialog, deafening and a lost connection cancel
  a global hold and refuse new presses without giving up the shortcut. If it is disabled
  or lost with the key down, the window requires a focused F8 release first.
  If registration fails, Unavailable keeps the window binding and the call says so. The
  [Windows worker](../crates/clarity-desktop/src/talk_windows.rs)
  waits for key-up to arm Ready. A new press enters Held for the current
  foreground window. Release returns to Ready. Foreground changes or
  ambiguous repeated presses cancel the guard and wait for another up.
  The [Linux portal](../crates/clarity-desktop/src/talk_linux.rs)
  moves from Waiting to Bound only after a grant, even one that does not
  describe its key. Each activation can
  transfer one press. Duplicate activation, a dialog, loss of Clarity focus or
  a 60-second timeout enters AwaitRelease until deactivation. Session
  closure, reconfiguration, failure or cancellation enters Closed, which remembers
  whether the key was down, and releases the microphone even if the UI has yet to poll.
- [Press permission](../crates/clarity-client/src/voice/press.rs)
  moves from Pending to Bound at most once. Releasing either half
  permanently retires it. The key listener cuts gain on release without
  waiting for the UI or signaling. A release during setup cancels an
  unannounced publisher or finishes the announced negotiation silently.
  A deferred release cannot mute a later transmission. Unmute or a press
  during a silent negotiation, such as a share stopped while starting, is
  Queued. It opens once the sender settles silent, unless released first.
  Held turns to Failed when the microphone is lost before its first negotiation
  is done. That is told once, at the end of it, like a cancelled one.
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
- [Native share](../crates/clarity-client/src/voice/share.rs) goes from Idle to
  Waiting until publisher ICE connects. Preparing opens the source and its encoder and
  revalidates any selected audio source while the call keeps handling signals and
  controls. A failed capture returns to Idle. A stop meanwhile enters Abandoned until the
  job settles. Auto prefers a working hardware AV1 encoder and falls back to VP8.
  Explicit VP8 stays on software. Live and Paused carry the actual codec. Before
  announcement, a failed hardware start retries the same source once with software. The
  first encoded RTP packet confirms startup. An application that sends no sound for a
  second starts with silence. Later errors retire only the affected share.
  Announcing sends Pending Video and waits for a matching acknowledgement. With sound,
  Pending Sound retains the video ID while registering a second track. Both use the same
  deadline. The final acknowledgement sends a single offer and enters Offered.
  For peer signaling, the route plan gates the picture and sound together.
  On older servers the publisher's
  [Audience](../crates/clarity-client/src/voice/audience.rs) starts Unwatched.
  An enabled quality for this video SID enters Watching, including during
  negotiation. If it precedes the first viewer's batched roster update,
  it stays Waiting until a peer appears. Updates about the publisher
  alone leave it Waiting. A sender goes out only while both Live and Watching. The
  negotiation barrier precedes the output gate so an idle start discards
  even the first held packets. Pause closes picture and sound together and
  keeps the Watch. All qualities off, the last departure, withdrawal or a new
  SID clear either state. A cancelled offer unlinks capture before releasing the barrier.
  The local preview stays available without a viewer.
- [Native screen catalog](../crates/clarity-client/src/voice/screen_channel.rs)
  uses Tracks for plain LiveKit IDs or logical IDs from the peer plan.
  Peer playback stats keep the logical watch ID across a handoff. A
  screen-only grant selects Offers, which joins browser announcements
  and LiveKit publications in either arrival order.
  Watch reserves a slot against publisher and share ID. A matching track
  supplies the actual SID used for subscriptions, stats and quality. A
  withdrawal or departure discards the choice. Ending the call discards
  both snapshots.
  - Sharing something else enters Changing. The running source goes on until the next one
    delivers, and then hands its tracks over, so people who watch go on watching. A source
    that does not open leaves everything as it was, and the desktop is told NotChanged.
    What opens is shown, also when the share was paused.
  - A track keeps its codec. Another codec therefore enters Removing with the next request,
    and that one starts as a new share once the removal is answered.
  - The first sound of a running share adds a second track in Announcing. Without sound a
    share that had some keeps the track, muted, for a later source with sound. A muted
    sound beside a picture that is not muted therefore means that there is none.
  - Pause closes both gates, the picture's first. Resume opens the sound's first. The
    viewer never sees a muted sound beside a picture in between.
  - Stop from Live, Paused or Changing removes the tracks and waits in Removing for the
    answer. During an offer it closes the gates, finishes the exchange and then removes
    them. The call keeps one reusable transceiver per video codec and one for app audio.
  - Losing the source ends the share, and the desktop is told SourceGone.
  - Negotiation timeout retires the transport. Recovery never reopens the source.
- [Desktop share](../crates/clarity-desktop/src/group_share.rs) says in every state what the
  call sees now: Nothing, Live or Paused. Settled opens Picking, a sheet above any screen with
  the [list of what to share](#shared-screens-in-rooms-and-calls), the sound and what the
  picture is good for. Choosing in the list changes nothing here. **Start sharing** opens the
  source with a receiver of its own, then Sent and Opening wait for the
  worker. Nothing changes for the call until it reports Live, so Cancel, a source that is
  not there anymore and one that fails all leave the share as it was. After a failed change
  the page says so and offers **Change source** again. Only the current call can report
  anything. Stopping ignores
  late successful starts. Gone says why a share ended that nobody stopped: its source was
  closed, or the connection was lost, which also closes the picker and forgets every choice in
  it. That is told until it was read, however often the connection is lost, and nothing is
  shared again by itself.
  The picker inside Picking starts Asked. A look at the computer enters Listed with what
  there is. Sharing something of it enters Opening with a ticket and keeps the list, and a
  later look cannot replace it. Before the first picture the list loads the
  parts of GStreamer that sharing needs. Missing replaces the picker when one is not installed
  or does not load, or when the desktop shows its screens to no app. It leaves the share as it
  was and ends when it was read.
  A source that opened also goes to its owner: `SourceConfig::Previewed` keeps the newest small
  picture in the sink that belongs to this source. The page shows the picture of what the
  others see, else of what is about to be shared. It stands still during a pause.
  Encoding is Auto, and **Compatible video** selects VP8. Pause gates both tracks.
  `Sound` is which app's sound goes along. A look finds what plays something: Unknown,
  Loading with a dedicated receiver, then Found or Unavailable. Beside that it holds the app
  that is wanted. For a first share there is none until somebody chooses one. Another source
  starts with the app that is heard now, and the picker has it chosen. Only an app that plays
  something can go along, so the picker says when the wanted one has ended its sound. A source
  that is submitted takes its app along, and your own tile names it while it plays: `Along`
  looks every two seconds until the source is gone. Cancel, failure and the end of a share
  forget the choice and retire outstanding discovery.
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
  reference to the subscriber lease across Leave.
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
  both monotonic and wall time. Expiry, denial, a failure of the sound engine
  or initial join failure enters Ended. Ended keeps the first reason: full, another
  device, too many tries, calls unavailable, refused, never connected,
  lost or removed. Dropping the call cancels the worker.
  Successful subscriber ICE returns to Online with a fresh command
  channel. The receiver starts deafened and restores the mix before enabling
  sound. A matching session ID and friend code keep the effective level including
  mute. Other participants start at their saved level, or 100%. The same rule
  applies when a participant joins later.
  A prior deafen stays in effect. Capture requires a new user action.
- [Devices of a call](../crates/clarity-client/src/voice/audio.rs) can change
  while it goes on, and outlive a reconnection. A device chosen by name is never
  swapped for another one.
  - `Route` says where the sound goes. Playing and Trying go to the chosen
    speakers, Looking and Gone go nowhere. Losing them leads to Gone and is told
    once. A look that finds them opens them again as Trying, which becomes
    Playing after a second and only then says that they are back. Choosing others
    from Gone also tries them first.
  - `Look` runs one search at a time and drops it when something else is
    chosen. Windows reports a lost device, so it only searches while the
    speakers are gone. Elsewhere the sound server moves the sound to another
    device without a word, so a device chosen by name is searched all through
    the call, every two seconds, and opens only after a search found it. Someone
    who unmutes earlier waits for a search of their own, or lets go. A third
    failed search in a row counts as gone. A new connection forgets what was
    found before it.
  - Before anybody is heard, a choice that waits is followed and the microphone
    found. That goes for the first unmute, for every one after a mute, and again
    when the first negotiation is done, because it can take a while.
  - A lost microphone mutes and never opens another one. Unmuting tries again.
- [Native mix](../crates/clarity-media/src/voice_rx.rs) starts Listening
  at unity gain. Deafened silences present and incoming tracks while
  retaining changes to individual volumes. All post-volume signals feed one
  48 kHz stereo mixer. Its sum goes through a queue to the speakers, and beside
  them to a uniquely named playback probe, which is what echo cancellation takes
  out of the microphone. In the way of the speakers that probe would expect the
  sum too early. The mixer waits for everyone who ever spoke, so it is late as
  soon as one of them falls silent. WebRTC takes pads away only with the call, so
  the decoder of someone who left waits there without work.
  [`Sinks`](../crates/clarity-media/src/voice_rx/output.rs) keeps the
  speakers that play and, after another choice, the next ones, which take
  over between two buffers. Each choice has a number, so what earlier speakers
  still report is ignored, and an earlier choice cannot take the place of a later
  one.
- [Waiting for a voice](../crates/clarity-media/src/voice_rx/hold.rs)
  is decided for each voice, by when its sender says that something was spoken.
  GStreamer's network queue gives packets times of its own. It starts over with
  them after a late one, which would hide the delay and leave the voice behind.
  - `Way` is Unknown until the first packet, then Known: how long the fastest one of
    the last five to ten seconds took. The others are late by comparison. A packet
    too late for any hold starts over, and so does the first one after ten seconds
    of nothing.
  - `Hold` is as long as the second worst half second of the last 15 seconds of
    speech needs, in steps of 20 ms from 80 to 340 ms. A single hiccup does not count.
  - `Place` puts a frame right behind the one before it. A changed hold waits for a
    pause, where quiet frames are added or left out. Sound that the decoder made up
    for a lost packet plays in time or not at all. A voice without pauses, such as
    music, leaves out one frame in ten while it is three or more behind. Nothing
    plays later than the longest hold allows.
  - All voices promise the mixer the shortest hold. A longer one moves only its own
    voice, so nobody else waits for it.
- [Native microphone](../crates/clarity-media/src/voice_tx.rs). A screen-first
  publisher negotiates with a Dormant silent source, and a microphone chosen
  during the call starts there too. Explicit unmute configures
  the microphone. If that microphone cannot start, the silent source goes
  back in place. If it cannot restart after a mute, it stays stopped. Either
  way only the unmute fails, so the call and the screen share continue and
  unmute can be tried again. `Watch` says what an error of the microphone means.
  While Opening it refuses this attempt, while Running the microphone is lost,
  which is reported once, and what it says after Refused or Stopped means nothing.
  The capture gate starts Silent, opens on consent and
  returns to Silent on mute or when the microphone is lost. Failed permanently rejects further opens. A weak reference
  routes capture errors to that sender and excludes another publisher
  until teardown removes its bin. When the microphone stops, what the encoder still
  keeps of it is sent at once. It would otherwise arrive with the next words and make
  all of them seem late. The next capture waits up to five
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
  When the voice server gives a line to someone else, their packets have a source
  number of their own and get a new pad. If a source number goes on for another
  publication, the pad stays and its first packet after the new offer moves the
  binding.
  Before a mix change can restore a silent microphone, discard its
  packet counts and sequence history. Local mute, deafen and loss of
  routing therefore require a fresh loss baseline on resumption.
  Positive gain changes preserve the interval for audible microphones.
  On departure, remove both microphone and screen audio routes in the
  same mix update that forgets the gain for that session ID. The saved
  friend-code level remains available in later calls. Pads still
  waiting for teardown stay silent.
  Screen audio uses its own gain and never feeds the speech indicator.
  A leaky queue before each decoder and before the mixer sheds sound
  during a stall instead of delaying it.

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
- [Screen-only control](../crates/clarity-server/src/groups/screen_socket.rs)
  uses the same admission state as peer signaling. The previous protocol
  treats peer clients as LiveKit subscribers. [Screen demand](../crates/clarity-server/src/groups/screen_demand.rs)
  belongs to a single call. Each current member can offer one screen and
  select up to four others by publisher and share ID. A fifth choice
  cannot change the current selection. A live offer with any
  selection is Sending. Without a viewer it is Off. An older viewer needs
  Announced, a discoverable video sender with its track detached. Only an
  explicit subscription to that video SID counts as Watch. A paused share
  keeps its selections and sends nothing. Stop, replacement or departure
  removes stale selections. Losing the last viewer closes both media paths.
- [Browser session](../web/src/features/groups/session/voice-session-machine.ts)
  moves from idle through requesting and connecting to connected. A matching
  group request ID ties the grant to one media instance. Cancellation or
  failure stops media immediately. A roster that loses the group, voice
  capability or selected channel cancels both the session and recovery,
  even while another request is pending. Releasing ignores a late grant
  even if access returns. Only the leave command waits for the group
  command slot. A queued release still drains if the response freeing
  the slot cancels recovery. Socket loss resets a connected call to idle,
  where recovery takes over, and fails any other. Failed keeps the reason.
  Lost access replaces an earlier one, because the media often stops just
  before the roster tells why. A page that was open while the server was
  updated may no longer find its voice code. That failure is `outdated`: it
  starts no recovery, and the button reloads the page.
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
- [Browser media](../web/src/features/groups/session/media-machine.ts) starts Idle.
  A grant enters Loading with a ticket while the voice code downloads. The
  matching ticket mounts one engine and enters Active. Updates apply only
  to that engine. Stop returns to Idle, so a late load cannot start audio.
- [Voice recovery](../web/src/features/groups/session/voice-recovery-machine.ts)
  retains only the channel target and timing when an established call
  drops. Waiting advances to attempting on a matching timer. Authentication,
  membership refresh and a new single-use ticket precede media. Transport
  loss, a busy first roster or transient admission failure retries with
  backoff. Success,
  cancellation, denial and expiry clear the target. The deadline is one
  minute from first interruption, checked against wall and monotonic time.
  Expiry releases any grant and reports the lost call. The groups around it
  go on.
  A retired socket, timer or engine cannot authorize a replacement.
  Account-scoped controls stay in memory across attempts. Deafen and
  push-to-talk mode are restored, but capture always starts off.
- [Native roster](../crates/clarity-client/src/voice.rs) starts each
  connection empty with automatic subscriptions disabled. Join and
  participant updates request each new microphone audio SID once,
  including muted microphones. Unpublish and departure retire those SIDs.
- [Native screen selection](../crates/clarity-client/src/voice/screens.rs)
  moves from None to Available on publication. Watch selects up to four
  current publications. Watching retains its frame slot across pause and
  resume. Pause clears the frame, keeps the slot counted against the limit
  and resets the quality recovery streak while retaining the quality mode.
  The receiver unsubscribes the paused video only. Resume requests a
  fresh video subscription and reapplies any low layer request.
  Stop requires the same slot and returns to Available. Replacement
  or removal retires the slot. Recovery never replays Watch.
  A display audio publication follows its participant's selected video
  even if it arrives later. A muted sound beside a picture that is not muted
  counts as none. Its level starts at 100% and survives audio
  replacement. Pause silences playback without changing the stored level.
  The desktop slider previews while dragging and sends on release.
  Mute preserves the previous level. Audio replacement cancels a drag.
  [Media routing](../crates/clarity-media/src/voice_rx/screens.rs) keeps
  up to four routes using the same `SCREEN_WATCH_LIMIT` as Watch.
  It checks both the latest subscriber offer and the selected participant and
  publication before delivering a decoded frame. On a retained pad,
  a replacement publication must match an SSRC in the latest offer.
  The decoder is isolated from the voice bus. It belongs to the delivery
  route and is replaced when the pad or the encoding changes. It is let go while [nobody looks](#media-engine-clarity-media).
  Up to a second of packets waits until it runs, because the jitter buffer
  hands on the first 200 ms of a stream at once.
  Pause, Stop and a replaced publication retire the route and end its decoder.
  WebRTC keeps the pad of an ended stream until the call ends, where a
  queue and a jitter buffer sleep.
  Resume creates a new route even for the same publication and frame
  slot, so late decoder callbacks cannot deliver pre-pause frames.
  Each decoder has a [`Gate`](#media-engine-clarity-media). The receiver
  advertises PLI feedback, and a request names the SSRC and payload type
  of the current packet, also after a source change.
  The server answers PLI requests and ignores FIR.
  [FirstFrame](../crates/clarity-client/src/voice/screens.rs) belongs to
  the selected screen. It starts Waiting and enters
  Missing on a two-second sample with incoming video but no decoded frame.
  No traffic, or a screen that nobody looks at, resets the streak. A second consecutive missing sample
  enters Refreshing. The desktop says that it reconnects the picture and
  unsubscribes only that video, retiring its decoder route. After 500 ms the call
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
  A packet that was sent again in time isn't lost.
  A still picture sends fewer than ten packets, so an interval that lost
  none of them counts, and one without packets changes nothing.
  Missing samples or zero decoded frames break recovery, unless nobody
  looks and so none was wanted. Use actual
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
- [Desktop screens of others](../crates/clarity-desktop/src/group_screens.rs)
  give each subscription a [`Placement` and a `Volume`](#shared-screens-in-rooms-and-calls).
  Pause clears the texture but preserves both, and the shape of the last picture. The
  subscription owns all of it and discards it on retirement. A four-screen
  call can use a two-by-two layout. Each distinct viewport is keyed to the
  subscription, so late close events cannot return a replacement screen.
- [Browser screen control](../web/src/features/voice/screen-channel-machine.ts)
  applies to a screen-only grant. It starts Opening. One Welcome binds
  the voice identity and enters Ready.
  Updates replace the catalog and permission for this share. Close or an
  invalid sequence is terminal. A local pause, withdrawal or replacement
  takes priority over earlier permission. The capture feeds the preview.
  Only a matching Sending decision puts picture and sound on LiveKit.
  Stopping an upload stops its copies even during a pending publication.
  Without either ticket the browser's [Audience](../web/src/features/voice/share-publisher-machine.ts)
  starts Unwatched. LiveKit can send an enabled quality for a video SID
  before its batched roster. That Watch stays Waiting with picture and
  sound detached until someone appears. Only Watching for the current SID
  can start an upload. All layers off, the last departure or withdrawal
  clears pending and active watches.
- [Browser share](../web/src/features/voice/share-publisher-machine.ts)
  starts idle. A press opens the browser's picker, which has no time limit.
  Cancelling it goes back to what was there before, without a word. A chosen
  source is starting until it is announced, and then live. Pause and resume
  keep the source. A running share stays as it is while its owner chooses
  another source. That one takes over the published tracks, so viewers go on
  watching, and it is live even if the share was paused. If it cannot take
  over, or not within 60 seconds, the old source goes on. Refused says so
  until the next change, pause, resume or dismissal. If the old source ends
  meanwhile, the open picker becomes that of a new share, and a source that
  was taking over starts a new share. A source that ends by itself, because its
  window closed or the browser stopped it, enters closed, which says so until
  the next start, stop or dismissal. A first source that cannot be published
  within 60 seconds enters failed. Only matching tickets can complete.
  A lost connection to the call ends the share, and coming back never starts
  it again. The next session of that call starts in lost, which says so until
  the next start, stop or dismissal, however often the connection is lost
  meanwhile. Closed and failed that nobody dismissed go along the same way.
  Leaving, or joining another channel, drops all three.
  Disposal is terminal and stops capture even if publication is still pending.
  Viewers take a screen whose sound alone is muted for one without sound. So
  a pause mutes the picture first, and resuming it is the last step.
  Each source also has a sound: on, off, or missing when it was asked for and
  the source has none or lost it. Dismissing the notice about that makes it off.
  **Share sound** holds back what is captured or lets it out, at once and also
  while a source is on its way. It stays as it is for the next source.
- [Preview of your own screen](../web/src/features/groups/components/call/mirror-machine.ts)
  is looking until it knows whether the shared picture shows this page. The
  browser does not tell, so the place of the preview blinks in a fixed code,
  too dark to notice, and the picture is searched for that. In a mirror the
  stage says what is shared and shows no picture inside a picture. Clear shows
  the preview, muted. An answer counts only for the display that the window
  stood on. Moving to another display looks again, unless the answer for it is
  known. Another source has a machine of its own.
- [Viewing](../web/src/features/voice/share-view-machine.ts) starts empty.
  Watch selects up to four current screen IDs and their display
  audio. They stay in the order they were chosen, so one more moves none, and
  one that is watched instead of another takes its place. Stop, departure and
  withdrawal remove selections. A browser offer keeps its ID while its
  media starts, pauses or changes source. A native screen uses its video SID.
  A new share requires a fresh choice. Leaving closes the viewer permanently.
  Zero screen volume mutes the local sink and requests a forwarding pause
  for only its display audio. A video pause immediately detaches its
  audio sink even if the separate audio mute arrives later. Forwarding
  resumes when video is active and volume is positive. Display audio that is
  muted while its video is active belongs to a source without sound, so the
  screen has no volume then.
  The selected video ID owns the volume across audio track replacement.
  Microphones and video stay subscribed throughout.
- [Browser screen windows](../web/src/features/groups/components/call/screen-window-machine.ts)
  start inline. Each watched publication can be in the browser's native
  picture-in-picture player, a separate popup, or inline with a temporary
  blocked-popup notice. There is only one native player. Additional pictures
  use separate windows. Each popup has a free corner and one muted video.
  The call keeps its original audio sink. Pause and a new track on the
  same publication keep its place. Close and Bring back restore just the
  matching owner. An old close or blocked timer cannot act on a new window.
  Stop, publication loss and exit close the affected windows.
  Returning to a visible page retries paused video and previously active
  audio. A rejected play exposes a gesture control. A late failure
  cannot change the controls of a replacement stream.
- [Screen quality](../web/src/features/voice/share-quality-machine.ts)
  starts automatic for each subscription. Five percent packet loss in a
  video interval limits that screen. The same loss on any audible microphone
  limits all automatic screens. Packets that were sent again in time don't
  count, unless more than one in eight got lost.
  Before reading stats, the browser records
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
  requires a new join. Session identities reject late callbacks. If the lost
  connection cut off an open manual microphone, the next session starts
  Reconnected. That is muted and says so, until the user unmutes, mutes,
  deafens or changes the mode.
  The browser maps focus entering an editing field and talk-key release
  to the same up event before controls can stop propagation. Only a fresh,
  unmodified key outside composition can request capture. Overlapping
  holds share one request. Releasing or cancelling either closes it.
  Another input or other processing keeps an open microphone open, because
  its owner opened it. Replacing stops the old capture and requests the new
  one, whose grant opens it again. The others do not see a mute in between. A
  request that is still out starts over, and a muted microphone stays muted.
  Only a microphone that fails or is gone closes by itself. It is Unavailable
  and muted, with its reason: the selected input is missing, the browser
  blocked it, it failed, or the open input ended. That lasts until the device
  returns, or the user mutes, chooses another input or starts a new request.
  Choosing an input invalidates outstanding device scans.
  Only the latest scan can report a missing input. An output with the
  same ID cannot stand in for it.
  With the system default, any newly connected input counts as returned.
  A list without device IDs, as before permission, proves nothing returned,
  and nothing missing.
  Deafening drops the reason, and undeafening scans the devices again.
  Testing lends the microphone to the local test from any state, so nobody in
  the call hears it. The end of the test puts back what was there: deafened,
  muted, or a manual microphone that was open. Mute, deafen and another mode
  meanwhile change what comes back. The talk key and news about devices wait.
  Each mute stops capture synchronously. A later open attaches a fresh
  input to the selected paths. On older servers the first successful
  publication stays with the session. The open state must still own the
  request after replacement before unmuting. Rejoining discards the paths.
  While joined, [voice path diagnostics](../web/src/features/voice/voice-path.ts)
  report an interruption if either transport is disconnected or failed.
  This supersedes stale selected pairs until the next healthy sample.
  Temporary loss alone leaves the existing capture controls available.
  A transport that the browser closed, as Chrome does when the computer goes
  to sleep, is a session failure at the next measurement.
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
  [Remote speech](../web/src/features/voice/voice-level-machine.ts) requires a
  playing microphone sink with audible gain. A receiver starts quiet and uses
  the most recent playout level, holding speech for 200 ms from the packet
  timestamp. A missing level falls back to the speaker signal while playing.
  Pausing, muting and changing outputs reset playback. Late reports from the
  previous period and retired sinks cannot light the new one.
  A failed route or play requires an explicit retry. Wake resumes only
  previously playing elements that paused. Retry leaves healthy streams
  alone. Switching outputs detaches the old elements permanently. Tickets
  prevent stale completions from affecting a newer attempt.
  When a scan loses the named output, both mixers detach their streams.
  Existing and newly subscribed tracks wait without a media source.
  The same output ID returning or a new selection creates fresh elements
  with current mute and volume settings. Identical scans do nothing.
  An empty selection follows the system default throughout.
- [Local microphone test](../web/src/features/voice/mic-test-machine.ts)
  starts from idle or failed on an explicit request. The first sample
  changes requesting to measuring. Another microphone or other processing
  starts a running test over with a ticket of its own. Stop, expiry or hiding
  the page returns to idle. Denial, timeout or device loss fails the attempt.
  Only matching tickets publish levels. Closing the panel releases the local
  track.
- [Test of the speakers](../web/src/features/voice/sound-test-machine.ts)
  plays one short sound from idle or failed. Only the ticket of that sound
  ends it. Other speakers take back a failure and let a sound that plays end.
- [Devices to choose without a call](../web/src/features/voice/device-list-machine.ts)
  move from unknown to listed, or to concealed while the browser only tells
  that there is a microphone. A press asks for permission, and asking waits
  for that answer by its ticket. Refused allows another press. A list with
  names ends every state, because permission can come from the microphone
  test. The settings and the audio settings of a call show one component, and
  [`VoicePreferences`](../web/src/features/voice/voice-preferences.ts) holds
  the choices for both. The browser keeps the devices, push to talk and the
  processing. Each listener account saves microphone volume by friend code on
  this origin. A fresh grant uses that level before playback starts. A grant
  ID alone cannot save a level. Local mute and deafen stay in the tab.

### Desktop window restoration and zoom

In main_window.rs, Restore starts in Ready unless a maximized window
opens hidden in the tray. MaximizeOnShow waits for the first visible frame
outside fullscreen or minimization, requests maximization once and becomes
Ready. The normal bounds survive maximization. At launch the window fits
the available display, falling back to the primary display if its old one
is gone. Resizing limits the displayed zoom without overwriting the chosen
percentage. Enlarging the window restores that choice.
