<p align="center">
  <img src="docs/assets/clarity-share-logo.svg" width="104" alt="Clarity Share logo">
</p>

<h1 align="center">Clarity Share</h1>

<p align="center">
  <strong>Share the pixels that matter.</strong><br>
  High-fidelity, expiring screen sharing from a browser or desktop app.
</p>

<p align="center">
  <img alt="Rust 1.96+" src="https://img.shields.io/badge/Rust-1.96%2B-000000?logo=rust">
  <img alt="React 19" src="https://img.shields.io/badge/React-19-20232a?logo=react">
  <img alt="WebRTC" src="https://img.shields.io/badge/media-WebRTC-333333?logo=webrtc">
  <img alt="MIT license" src="https://img.shields.io/badge/license-MIT-7c3aed">
</p>

![The desktop app: the screen of a friend in a call, and behind it the chat of the group](docs/assets/clarity-share-hero.png)

Clarity Share is an open-source screen-sharing application for one presenter and up to ten viewers. It is designed for detailed text, design work, code, and motion that should remain legible after it leaves your screen.

There is nothing for viewers to install and no meeting UI to work around. Send an expiring link; the viewer opens a focused, full-window canvas containing your share and only the controls they need.

> Present from a supported browser, the native desktop app or the CLI. Viewers can join in a browser without installing software. Optional device identities enable contacts, presence and friends-only rooms. Guest chat travels over the peer data channel. Optional [private groups](#private-groups) keep their messages on the server.

## Why Clarity Share?

- **Detail-first capture.** Text and Motion modes target different frame-rate and bitrate profiles, with selectable 2560 x 1440 (default) or 3840 x 2160 capture targets and up to 60 FPS where the browser, source, and network allow it.
- **A viewer made for the content.** Picture size, full screen, volume and stats stay out of the way until needed.
- **Independent quality per viewer.** Every admitted viewer gets a dedicated peer connection, encoding profile, stats collector, adaptation controller, and recovery path.
- **Access that expires.** Rooms last from one to eight hours, accept one to ten viewers, and can admit anyone with the link, require presenter approval or restrict admission to selected friend codes.
- **Privacy you can reason about.** Media travels browser-to-browser when possible, falling back to your own TURN relay when direct connectivity fails. The application server never ingests media.
- **Useful live diagnostics.** See bitrate, resolution, frame rate, codec, packet loss, round-trip time, quality profile, and whether each connection is direct or relayed.
- **Accessible by design.** The interface targets WCAG 2.2 AA with semantic controls, complete keyboard access, visible focus, non-color status cues, and reduced-motion support.

## How it works

```text
                    HTTPS / WSS: rooms, auth, signaling
Presenter browser <-----------> clarity-server <-----------> Viewer browser
        |                                                        |
        +========== encrypted WebRTC audio/video ================+
                    direct when possible, TURN when needed
```

1. The presenter creates an expiring room and chooses public, approval-required or friends-only admission.
2. Clarity Share generates a viewer invitation whose secret lives in the URL fragment, never in an HTTP request.
3. An admitted viewer negotiates an independent WebRTC connection with the presenter.
4. The Rust server coordinates room policy and signaling. Media goes directly between browsers or through coturn as encrypted packets.
5. Connection metrics drive per-viewer quality adaptation without degrading every other viewer.

System audio is included only when the browser and selected source provide it. Guest sharing never requests microphone or camera access. Optional [group voice](docs/GROUPS.md#browser-voice) asks for microphone access when you choose to speak or test your input.

## What you get

| Presenter | Viewer | Self-hoster |
| --- | --- | --- |
| Text and Motion capture modes | Installation-free browser viewing | One deployable Rust application |
| Adaptive or fixed quality | Distraction-free, responsive canvas | Caddy HTTPS/WSS termination |
| Automatic or explicit codec choice | Fit, zoom, fullscreen, and audio controls | coturn STUN/TURN fallback |
| Live upload history and per-viewer stats | Direct/relay path and stream diagnostics | Health and readiness endpoints |
| Approve, reject, remove, or recover viewers | Optional display name | Structured, secret-redacted logs |
| Change source without rebuilding the room | Signaling and media reconnection | Docker Compose for one Linux VPS |

## Private groups

A server can also host private groups of up to 32 friends, in the browser and in the desktop app:

- **Text channels and direct messages** with replies, mentions, reactions, GIFs, pictures, voice messages, videos and recordings of your screen.
- **Voice channels** in which several people can share their screens at once. Everybody joins muted. Your screen and its sound stay on your device until someone selects **Watch**. When the last viewer stops watching, the upload stops and your preview stays open. Microphones and watched screens start peer to peer. Your [LiveKit server](docs/VOICE-LAB.md#opt-in-clarity-integration) manages presence and forwards media on request or under upload pressure.
- **Getting in with a link.** An invitation works once, for one person. A QR code links your other devices.

Groups are off until the operator [turns them on](docs/GROUPS.md#first-group). The operator can read what is written there and open the files.

## Quick start

### Prerequisites

- Rust 1.96 or newer with `rustfmt` and `clippy`
- GStreamer 1.22+ development libraries with the base, good, bad and libnice plugins for native clients. Linux group voice needs the PulseAudio plugin and a PulseAudio-compatible server. Linux screen sharing also uses the PipeWire GStreamer plugin and an xdg-desktop-portal. Run [`clarity check-voice`](docs/NATIVE.md#offline-voice-diagnostic) to test voice dependencies offline. For Windows, see [Native client on Windows](#native-client-on-windows).
- Node.js 24
- pnpm 11.9 through Corepack

Generate the shared protocol artifacts and install the frontend dependencies:

```bash
cargo run -p clarity-xtask -- export-protocol
cd web
corepack enable
pnpm install --frozen-lockfile
pnpm generate:validators
```

Start the Rust service from the repository root:

```bash
cargo run -p clarity-server
```

Then start Vite in a second terminal:

```bash
cd web
pnpm dev
```

Open [http://127.0.0.1:5173](http://127.0.0.1:5173). Vite proxies API and WebSocket traffic to the Rust service at `127.0.0.1:3000`. Browsers treat loopback addresses as secure contexts, so screen capture works without local TLS.

### Native client on Windows

Run the x64 `Setup.exe` as your usual Windows user and open **Clarity Share** from Start. For an upgrade from MSIX, quit the old app and leave it installed until you verify your identity, contacts and settings in the new copy. Setup imports a single old profile when no native profile exists. It does not require an administrator or a certificate import. Windows privacy controls and application security checks still apply.

The installer includes the Visual C++ runtime. Clarity looks for GStreamer 1.28 or newer (MSVC x64). If needed, choose **Download and install**. Clarity verifies the official download and keeps a private runtime for your account. See [Windows packaging and release tests](docs/WINDOWS-RELEASE.md).

In **Settings → About**, choose **Check for updates**, **Download update** and then **Restart and update**. Preview installs stay on the preview channel. **Download updates automatically** is optional. You decide when Clarity restarts. See [Windows self-updates](docs/WINDOWS-UPDATES.md) for the release format, verification steps and troubleshooting.

To build the native desktop client (`clarity-gui`) and CLI from source on Windows 10 1903 or newer, use the MSVC Rust toolchain.

1. Install GStreamer 1.28 or newer for MSVC x86_64, including the development files. `winget install gstreamerproject.gstreamer` installs to `C:\Program Files\gstreamer\1.0\msvc_x86_64` and ships `pkg-config.exe`.
2. Point the build at it and put its DLLs on `PATH` (in PowerShell):

   ```powershell
   $gst = $env:GSTREAMER_1_0_ROOT_MSVC_X86_64
   $env:PKG_CONFIG_PATH = "$gst\lib\pkgconfig"
   $env:PATH = "$gst\bin;$env:PATH"
   cargo run -p clarity-desktop --release
   ```

   The GStreamer `bin` folder must also be on `PATH` when `clarity-gui.exe` runs outside this shell.

In **Settings → Quick Share**, turn on **Use Quick Share** (the shortcut starts as **Ctrl+Alt+Shift+S**). Choose a key combination and the primary display, a specific display, or the active window. Press the shortcut with Clarity running, then paste the copied invite into your conversation. Anyone with the link can watch a new Quick Share room. In an open room the shortcut copies the invite again and keeps who can watch. Once nothing is shared there, it shares again. Use the Windows tray icon to copy, pause, resume or stop sharing. Stopping keeps the room open. Close the room in Clarity to end it for everyone. Closing the window leaves Clarity running in the tray. Quit it from there, or turn that off in **Settings → Startup and window**.

Other settings on Windows help to share without the window. **Startup and window** starts Clarity in the tray when you sign in. **Notifications** tells you when somebody asks to join your room, joins or leaves it, or starts watching. **Screen sharing** closes a room five minutes after the last person leaves and adjusts the colors of HDR displays. With Quick Share enabled, **Ctrl+Alt+Shift+F10** stops an active share and keeps the room open. The tray menu can show floating controls during a share. Before opening a room you can select one application's audio and run a two-second local sound check.

### Who is watching and what you hear

While sharing on the desktop, open the eye button in the header to see viewer names. A room counts connected viewers. In a group call, the list shows people subscribed to your screen, even if they have the video in another window. Joining a call alone doesn't count. A server without viewer reports shows **Viewers** with an explanation. This list can't tell you whether somebody is looking at their display.

On Windows, **Settings → Notifications → Notification sounds** starts at **Soft**. Pick a sound to preview on your call speakers, choose **Normal** for more volume or **Off** to silence every cue, including Quick Share. Under **Call and sharing sounds**, choose whether to hear viewers come and go, people join or leave a call, and screens start or end. You can hear a viewer join your live room without enabling extra Windows banners. Clarity stays quiet during Do Not Disturb, while deafened or recording, and when sharing all computer sound.

- **New messages** starts off. Turn it on for group messages, direct messages and temporary rooms. Turn off **Include room chat** to exclude temporary rooms or **Play message sounds** to keep visual alerts only. **Pause** silences message alerts until you resume.
- Use the bell in a conversation for **All messages**, **Mentions only** or **Muted**. In a group you can also **Mute group on this device**. Settings lists these choices and individual voice channels. Unmuting a group keeps each channel's choice.
- Use the bell in a temporary room to mute its alerts until you leave. You can still listen, chat and see the audience.
- Alerts skip the conversation you're reading at the latest message. You keep your unread counts. Resuming alerts doesn't replay old posts.

Right-click a friend in the sidebar of Home to pin them, or to copy a share request that you paste into your chat. You can opt in to notifications when pinned friends go live.

Click the shared video in the desktop or web viewer to inspect a detail at its actual size. Click again or press **F** with the viewport focused to fit. **Shift-click** to point for two seconds or **Shift-drag** to draw a temporary trail. In the desktop app **F11** fills the display and **Open in a window** gives the video a window of its own. In a call, use **Picture in picture** on each of up to four watched screens for independent windows that start on top. Drag the title bar to move the app and any edge or corner to resize it. Turn on **Save bandwidth** under **Picture quality** there, or in the Stats of the web viewer, to request lower video quality just for your connection. The presenter can switch pointers off. Updated viewers acknowledge their first decoded frame. Windows presenters can turn this notification off under **Settings → Notifications**. **Settings → Video** shows which formats this computer can send and lets you put the best one first. After you installed a graphics driver or a codec, **Check again** finds it without a restart.

How Windows differs from Linux:

- **Picking a source.** Windows has no system screen-share picker, so **Share screen** opens Clarity's own list of displays and windows. A click chooses, and **Start sharing** shares it. Capture uses Windows Graphics Capture (`d3d11screencapturesrc`). The CLI shares the primary display.
- **System audio** works as on Linux: each application that is playing is captured separately (Windows process loopback, which needs Windows 11 or build 20348+), voice chat stays out by default, and applications that start playing mid-share join within half a second. Process loopback captures a whole process tree, so an application that launched an excluded one (Discord started from Steam, say) is left out too rather than risk carrying the call. On older Windows 10 builds the share is silent instead of falling back to the full output mix; `clarity present --all-audio` shares everything.
- **Audio scope.** The picker of a room says which applications' sound goes along. **Look again** updates that. The room creation dialog offers an explicit full-output mix, including calls. This choice applies to that room.
- **AV1 encoding.** Clarity prefers NVENC AV1. Group sharing probes the hardware encoder and falls back to software VP8. Guest rooms support software VP9 and VP8 as fallbacks.
- **Video playback** renders through the egui texture path. The native video overlay (`CLARITY_NATIVE_VIDEO`) is Wayland-only.
- **Local state** lives in `%LOCALAPPDATA%\Clarity` unless `CLARITY_CONFIG_DIR` is set.

## Self-hosting

The included production stack runs on one public Linux VPS:

- `clarity-server` serves the API, WebSocket signaling, and embedded React build.
- Caddy manages HTTPS and proxies application traffic.
- coturn supplies STUN and TURN, including short-lived credentials issued by the application.

```bash
cp .env.example .env
# Replace every REPLACE_WITH value and configure your domains and public IP.
docker compose --env-file .env -f deploy/compose.yaml build --pull
docker compose --env-file .env -f deploy/compose.yaml up -d
curl --fail https://share.example.com/readyz
```

Read the [deployment guide](docs/DEPLOYMENT.md) before exposing the stack. A working deployment requires DNS, a public IPv4 address, UDP support, firewall rules for the configured TURN relay range, and three independently generated secrets.

## Architecture

Clarity Share is a Rust workspace with a strict React/TypeScript frontend:

| Path | Responsibility |
| --- | --- |
| `crates/clarity-protocol` | Authoritative Serde models, JSON Schema, and generated TypeScript protocol types |
| `crates/clarity-core` | Room actors, authorization, credential digests, lifecycle, and TURN credentials |
| `crates/clarity-server` | Axum HTTP/WebSocket transport, rate limits, security headers, and embedded assets |
| `crates/clarity-media` | WebRTC broadcast and playback engines for the native client, backed by GStreamer |
| `crates/clarity-client` | Native presenter/viewer/presence sessions and the `clarity` CLI |
| `crates/clarity-identity` | Device-local Ed25519 identity, friend codes, contacts, and settings |
| `crates/clarity-desktop` | Native desktop GUI (`clarity-gui`, egui) |
| `crates/clarity-xtask` | Deterministic export of protocol artifacts to the frontend |
| `web` | React 19 application, WebRTC sessions, quality adaptation, and diagnostics |
| `deploy` | Docker, Caddy, coturn, and single-VPS Compose configuration |

The room registry stores actor handles rather than shared mutable rooms. One Tokio task owns each room, while each frontend peer connection owns its own media lifecycle. See [Architecture](docs/ARCHITECTURE.md) for the detailed dependency and runtime model.

## Security and privacy

- Room identifiers contain 96 bits of randomness; presenter, invitation, and resume secrets contain 256 bits.
- Viewer secrets are carried in URL fragments, moved to `sessionStorage`, and immediately removed from the address bar.
- The server retains domain-separated HMAC digests rather than raw room secrets.
- WebSocket clients authenticate before admission or signaling, and approval-gated viewers cannot exchange SDP before approval.
- WebRTC uses DTLS-SRTP in transit, including through TURN.
- Diagnostic exports redact URLs, credentials, SDP, ICE candidates, and IP-shaped values.
- Production responses include CSP, HSTS, a restrictive Permissions Policy, and other security headers.

This design does not provide verified viewer identity or application-layer end-to-end identity verification. Direct peer-to-peer connections expose network endpoints to the connected peer. Read the complete [security model](docs/SECURITY.md) before using Clarity Share for sensitive material.

## Current limits

- Rooms live in memory and end when the application restarts.
- The topology is one presenter to at most ten viewers; presenter upload grows roughly linearly with viewer count.
- Relayed sessions consume VPS ingress and egress and add latency.
- Presentation requires a supported desktop browser or the native Linux or Windows client. Mobile browsers may view, but are not part of the tested support matrix.
- Resolution, frame rate, codecs, hardware encoding, and system audio depend on the browser, operating system, source, and network.
- Optional [private groups](docs/GROUPS.md) keep memberships, the names of members and their devices, channels, messages and moderation data in SQLite, and files for up to seven days. Guest rooms still expire. Experimental browser group voice requires a [private LiveKit server](docs/VOICE-LAB.md). The SFU can access the audio and screens it forwards. There is no recording of calls, no remote control and no server-side transcoding.

## Development

Run the same core checks used by CI:

```bash
cargo run -p clarity-xtask -- export-protocol
cargo fmt --all -- --check
cargo clippy --workspace --all-targets --all-features --locked -- -D warnings
cargo test --workspace --all-features --locked
cd web
pnpm generate:validators
pnpm lint
pnpm typecheck
pnpm test
pnpm build
```

The Playwright suite uses a test-only synthetic canvas and never opens the native capture picker:

```bash
cd web
pnpm exec playwright install chromium
pnpm playwright
```

To include both native-to-browser and browser-to-native calls, install the GStreamer dependencies above. From the repository root, run the following after installing Playwright Chromium.

```bash
cargo build --locked -p clarity-client --bin clarity --example browser_viewer
pnpm --dir web exec cross-env CLARITY_NATIVE_TESTS=1 playwright test tests/native.spec.ts
```

Both directions use loopback signaling, synthetic video and a test tone. The browser measures decoded audio through a silent Web Audio graph. The native viewer checks decoded audio buffers and changing frame pixels in memory. The tests use the default Cargo debug output directory.

The shared palette and control dimensions live in `crates/clarity-desktop/src/theme.rs`. After changing them, run `pnpm --dir web generate:theme` and include the updated `web/src/styles/theme-values.css`. CI checks for drift.

The forced-relay acceptance test requires a reachable coturn instance; follow the [WebRTC diagnostics guide](docs/WEBRTC-DIAGNOSTICS.md#forced-relay-acceptance-test).

Contributions and bug reports are welcome. Keep protocol changes in `clarity-protocol`, regenerate the checked-in frontend artifacts, and include tests for behavior changes.

## Documentation

- [Operations](docs/OPERATIONS.md), [monitoring](docs/MONITORING.md) and [capacity](docs/CAPACITY.md)
- [Native media](docs/NATIVE.md), [device identities](docs/IDENTITY.md) and [relay verification](docs/RELAY.md)
- [Testing](docs/TESTING.md), [troubleshooting](docs/TROUBLESHOOTING.md), [releasing](docs/RELEASING.md), [readiness checklist](docs/PRODUCTION-READINESS.md) and [verification history](docs/PRODUCTION-EVIDENCE.md)

- [Architecture](docs/ARCHITECTURE.md) - runtime topology, room actors, frontend boundaries, media lifecycle, and recovery
- [State machines](docs/STATE-MACHINES.md) - every session, link, admission, capture, recovery, and UI-flow machine, and how the layers' machines correspond
- [Contributing guide](AGENTS.md) - layout, checks, state-machine and protocol rules, and platform notes for people and coding agents
- [Security](docs/SECURITY.md) - credentials, signaling authorization, browser policy, TURN, and threat limits
- [Deployment](docs/DEPLOYMENT.md) - DNS, firewall, TLS, coturn, operations, upgrades, and rollback
- [WebRTC diagnostics](docs/WEBRTC-DIAGNOSTICS.md) - direct/relay verification and troubleshooting
- [Product principles](PRODUCT.md) - users, purpose, brand, accessibility, and interaction principles

## License

Clarity Share is available under the [MIT License](LICENSE).
