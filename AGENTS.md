# Working in this repository

This guide is for anyone changing Clarity Share, coding agents included. Other sources:

- Product intent: [PRODUCT.md](PRODUCT.md)
- System design: [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md)
- Every stateful flow: [docs/STATE-MACHINES.md](docs/STATE-MACHINES.md)

Read the relevant entry in the state-machine catalog before changing session, connection, admission, capture or UI flow logic.

## Layout

| Path | What lives there |
| --- | --- |
| `crates/clarity-protocol` | Wire types shared by every client. Its TypeScript bindings are generated into `web/src/generated`; never edit those by hand. |
| `crates/clarity-core` | Room actor (admission, peers, resume, expiry) and presence registry. No transport code. |
| `crates/clarity-server` | axum HTTP and WebSocket server around the core. |
| `crates/clarity-media` | GStreamer engine: `Broadcast` (presenter: one source, one webrtcbin per viewer) and `Playback` (viewer). |
| `crates/clarity-client` | Native signaling, presenter, viewer and presence sessions, and the `clarity` CLI. |
| `crates/clarity-desktop` | The egui desktop app, `clarity-gui`. |
| `crates/clarity-identity` | Local identity keys and contacts store. |
| `web/` | React app in the Bulletproof React layout. ESLint enforces the import zones in docs/ARCHITECTURE.md. |

## Checks

These are the checks CI runs (`.github/workflows/ci.yml`):

```bash
cargo run -p clarity-xtask -- export-protocol
cargo fmt --all -- --check
cargo clippy --workspace --all-targets --all-features --locked -- -D warnings
cargo test --workspace --all-features --locked   # add --no-fail-fast locally to see every failing binary
cd web && pnpm generate:validators && pnpm lint && pnpm typecheck && pnpm test && pnpm build
cd web && pnpm playwright
```

- `cargo test` stops at the first failing test binary, so one failure can hide others.
- The media and client integration tests run real GStreamer and WebRTC in-process. They need the GStreamer base, good and bad plugin sets plus libnice.

## State machines

Session, connection, admission, capture and UI-flow state is modelled as explicit state machines. These rules keep it that way.

1. **One type per machine.**
   - Rust uses an `enum`; TypeScript uses a discriminated union on `kind`.
   - Each variant carries only the data that is valid in that state.
   - Don't encode a state as a combination of bools, `Option`s, nullable fields, sets or status strings, and don't keep a shadow flag beside the enum.
2. **Transitions in one place.**
   - Put them in a pure function or method with no I/O. In TypeScript, use a `*-machine.ts` module beside its user.
   - The async loop, GStreamer callback or React component around it carries out the effects the transition asks for.
3. **The doc comment on the type is the specification.**
   - List the states, the events, the terminal states and the invariants.
   - Update it in the same change as the code.
   - Add or update the machine's entry in [docs/STATE-MACHINES.md](docs/STATE-MACHINES.md).
4. **Every transition has a unit test.**
   - Test the pure transition function, without sockets, GStreamer or a browser.
   - A bug fix adds a regression test named for the behavior.
5. **Stale events must not act on new state.**
   - Timers, promises and callbacks that outlive the state they were created for carry its identity: an epoch, ticket, request id or incarnation.
   - The transition ignores them when that identity no longer matches.
6. **Render from the machine.**
   - UI derives labels, enabled controls and banners from the current state.
   - Two indicators must never be able to disagree, for example "live" next to "reconnecting".

## Protocol changes

The wire protocol is shared by the web app, the native clients already installed, and the server.

To change it:

1. Edit `crates/clarity-protocol`.
2. Run `cargo run -p clarity-xtask -- export-protocol`.
3. Run `pnpm generate:validators` in `web/`.
4. Commit the regenerated files. CI fails if `web/src/generated` drifts.

Prefer server-side fixes that keep existing clients working over new message types or fields.

## Platform notes

- **Linux CI (Ubuntu)**
  - The synthetic test source uses `timeoverlay`, which ships in `gstreamer1.0-x`, not in plugins-base.
  - Runners have no GPU, so the NVENC codecs (AV1, H265, H264) are unavailable.
  - Tests that need hardware must check `clarity_media::video_codec_inventory()` and skip.
- **Windows**
  - Install GStreamer for MSVC (see the README).
  - Set `PKG_CONFIG_PATH` to its `lib\pkgconfig` and put its `bin` on `PATH`.
  - Spawn GStreamer tools as `gst-inspect-1.0.exe`; Windows reads the `.0` in a bare `gst-inspect-1.0` as a file extension.
- **Platform modules**
  - Linux-only and Windows-only modules are swapped with `#[cfg(windows)]` and `#[path = "..._windows.rs"]`. Examples are capture, overlay and audio sessions in `clarity-media`.
  - Keep each platform's public surface identical, so callers stay platform-neutral.
