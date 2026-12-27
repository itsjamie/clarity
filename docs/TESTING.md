# Verification guide

## Private groups

Run `cargo test --locked -p clarity-server` for permission, restart, ban,
expiry, migration and simultaneous redemption coverage. In `web/`, run
the browser tests in batches with the test ports free. The shared creator
can belong to 16 groups. Split the tests within each file and use one
worker so only one test uses the ports at a time. Run direct messages
separately because repeated reloads can exhaust the per-IP connection
allowance.

```sh
(
  set -e
  export CLARITY_TEST_GROUPS=1
  for shard in 1 2 3 4 5 6 7 8; do
    pnpm exec playwright test groups.spec.ts links.spec.ts \
      --fully-parallel --workers=1 --shard="$shard/8" --grep-invert "direct chat needs consent"
  done
  pnpm exec playwright test groups.spec.ts --grep "direct chat needs consent"
)
```

Each batch uses a fresh SQLite file in `target/`,
a disposable owner and a second Chromium profile. No real user keys or
invitations are needed. The group tests create a channel, redeem a code,
reload and verify that a removed member loses the group. They also cover
the search, the addresses of the settings, notification choices, drafts, files,
reading back, a throttled server, a linked device, a recovered account and
writing on a touch screen above its keyboard. `links.spec.ts` follows a new friend
from an invitation into the group, and a phone from the code on a computer to its
groups. The last batch asks for a direct
message, which needs an answer before anyone can write. It checks in a narrow
window with large text that Home shows the whole request.

`voice-messages.spec.ts` runs the same way, with a microphone that beeps. It
proves that every way out of a recording closes the microphone, and that a
friend can hear any place of a voice message. `videos.spec.ts` does the same for
videos and recordings of the screen, with a colored picture in place of a screen.

Keep tests away from GifSnap. Start their server with `GROUPS_GIFS=off` or
with the address of a stand-in, such as `http://127.0.0.1:5240`. The
stand-in serves `/api/v1/gifs/search`, `/api/v1/gifs/trending`,
`/media/gifs/<name>` and `/media/thumbnails/<name>`. The one in
`crates/clarity-server/tests/presence/gifs.rs` shows the shape of its answers.
The one in `web/tests/gif-service.ts` also draws GIFs and animated WebP images
in usual and odd sizes. The browser tests start it two ports above their
server, or where `CLARITY_TEST_GIFS` says.

To check offline delivery and linked read positions, run the following from
the repository root with Chromium installed and loopback port 3196 free.

```sh
pnpm --dir web build
cargo build --locked --release -p clarity-server
pnpm --dir web exec cross-env CLARITY_TEST_GROUPS=1 CLARITY_GROUPS_RESTART=1 CLARITY_TEST_SERVER_PORT=3196 playwright test groups.spec.ts --grep "linked readers"
```

The test launches a disposable server with a temporary SQLite database.
It first loads the welcome page with external requests blocked, checks
the font faces and rejects off-origin links in the document head.
It compares the HTML at every direct address and every file under
`dist/assets` byte for byte against the release server. Build the web
assets before the server and leave them unchanged until this test ends.
One Chromium profile sends messages while two linked profiles are offline.
The test kills and restarts its own server twice, once after sending and
once after marking the messages read. It disables reader focus and periodic
polling so a stale divider cannot disappear through an incidental refresh.

## General setup

Use an isolated profile, local test content and disposable credentials. Do
not run load tests against a public instance. Install the [native prerequisites](../README.md)
and use the Rust, Node and pnpm versions in [CI](../.github/workflows/ci.yml).
Commands are relative to the repository root. Windows needs the MSVC GStreamer
bin directory on PATH and its lib/pkgconfig directory on PKG_CONFIG_PATH.

### Repeated Windows Firewall prompts

`CLARITY_LOCAL_MEDIA=1` keeps every media connection of a debug build on
127.0.0.1. Nothing listens on the network, so Windows has nothing to ask.
It also lets a debug desktop app join calls on a local call server. With
`CLARITY_TEST_DEVICES=1` that app sends a quiet tone instead of a
microphone, plays nothing and captures nothing of the computer. In a call it
offers a moving test pattern to share, and a temporary room shares one without
sound, whatever you pick. Release builds ignore both.

```powershell
$env:CLARITY_LOCAL_MEDIA = '1'
cargo test --locked -p clarity-media -p clarity-client
```

Without it the tests use the real network interfaces, as CI does. On
Windows x64 MSVC, use the following optional command for that from the repo
root with Node on PATH. It accepts the arguments after `cargo test --locked`.

```powershell
node scripts/test-windows.mjs -p clarity-media -p clarity-client
```

Windows Firewall remembers decisions by executable path. Cargo can change
the filename hash after a dependency or build configuration change.
The wrapper gives each known networked media test a predictable name in
`target/debug/deps` or `target/release/deps` and removes its copy after
the test. Other tests run directly. Use one invocation per profile at a
time. If interrupted, check that the test process has exited before
deleting a stale `clarity-test-*.exe` copy identified by the error.

A first prompt is still possible for each path. Decline inbound network
access for local-only tests. Any permission you grant for a path can apply
to later builds at that path. The script never edits firewall rules or UAC.
Use ordinary Cargo for custom runners and cross-target builds.

## Repeatable checks

```sh
pnpm --dir web install --frozen-lockfile
cargo run --locked -p clarity-xtask -- export-protocol
pnpm --dir web generate:theme
pnpm --dir web generate:validators
git diff --exit-code -- web/src/generated
pnpm --dir web lint
pnpm --dir web typecheck
pnpm --dir web test
pnpm --dir web build
cargo fmt --all -- --check
cargo clippy --workspace --all-features --all-targets --locked -- -D warnings
cargo test --workspace --all-features --locked
cargo build --release --locked -p clarity-server -p clarity-client -p clarity-desktop --bins
cargo audit
pnpm --dir web audit --audit-level high
```

Run [release checks](RELEASING.md) on the same source. A passing cross-build
does not establish runtime behavior. Record skipped tests alongside failures.
Use the Windows workflow's hosted exclusions only on non-interactive workers.

### Linux media crash diagnostics

On x86-64 Linux with GDB and a C compiler, repeat CI's debugger check and
run the media unit tests from the repository root with these commands.

```sh
bash scripts/test-linux-media-runner.sh
CARGO_TARGET_X86_64_UNKNOWN_LINUX_GNU_RUNNER="bash $PWD/scripts/test-linux-media.sh" \
  cargo test --locked --all-features -p clarity-media --lib
```

Only the hashed `clarity_media` unit binary runs under GDB. A five-minute
timeout interrupts GDB to collect stacks before the job expires. Override
`CLARITY_MEDIA_TEST_TIMEOUT` for slower local runs. On a fatal
signal, keep the first signal line and the crashing thread's stack from
the Rust tests log. The runner prints up to 24 frames per thread with
argument values suppressed and disables core files. Review ordinary test
output for private data before sharing. The debugger can change thread
timing, so also repeat a suspected race without the runner.

On pushes to main and manual CI runs, two additional passes use four
test threads each. The first runs directly. The second loads glibc's
debug allocator into the test process under GDB with `MALLOC_CHECK_=3`
and stops on GLib critical errors so their native stacks are visible.
The runner fixture checks the process memory map for the library. This
can catch some heap corruption without recompiling GStreamer. It cannot
establish that all native memory accesses are safe.

To reproduce both passes on x86-64 Debian or Ubuntu with `jq` installed,
use Bash from the repository root.

```bash
set -euo pipefail
ulimit -c 0
media=$(cargo test --locked --all-features -p clarity-media --lib --no-run --message-format=json |
  jq -r 'select(.reason == "compiler-artifact" and .profile.test and .executable != null) | .executable')
timeout --kill-after=20s 5m "$media" --test-threads=4
G_DEBUG=fatal-criticals bash scripts/test-linux-media.sh --check-heap "$media" --test-threads=4
```

### Screens on a network that loses packets

The tests in `crates/clarity-media/tests/loss.rs` put a network between two
peers that delays packets and loses some. They compare every picture that
arrives with the one that was sent. To see what a viewer gets on a worse
network, run a measurement on a quiet computer.

```sh
LOSS_PERCENT=5 LOSS_CODEC=vp9 cargo test --locked -p clarity-media --test loss \
  measure_a_room -- --ignored --exact --nocapture
```

`measure_a_call` does the same with a shared screen in a call, without a
media server in between.

## Browser and transport checks

```sh
cargo build --locked -p clarity-client --bin clarity --example browser_viewer
pnpm --dir web exec playwright install chromium firefox webkit
CLARITY_NATIVE_TESTS=1 pnpm --dir web playwright
pnpm --dir web playwright:admission
pnpm --dir web playwright:rotation
```

These examples use POSIX environment assignments. In PowerShell set the
corresponding process environment variables before the command. Stop other
development servers on the test ports. The Chromium tests cover contact
confirmation, friends-only entry, public and approved viewers, removal,
source changes, chat, a small screen, a blocked clipboard, Esc closing one layer
at a time and native interoperability. Firefox and WebKit run
admission tests. If WebRTC is unavailable, the WebKit test checks the
unsupported message. Record that result separately from media delivery.

Follow [relay verification](RELAY.md) for isolated UDP, TCP and TLS,
credential rotation, signaling loss at expiry, and the ten-viewer test.
Run the [native relay fixture](NATIVE.md) and [signaling load](CAPACITY.md).
Use a separate host or time window for capacity measurements, since other
builds and decoders compete for resources. Run the full eight-hour
[native endurance test](NATIVE.md) without a duration override. Record
memory, handles or file descriptors, CPU and decoding progress once a minute.
Inspect growth after warm-up and require clean expiry at both endpoints.

## Look at the web app

Tests find a control that is missing, not one that is cut off. After a change to a
screen or to `web/src/styles`, look at it in a window of 1280 by 800 and in one of
390 by 844 with touch. Use disposable profiles and a local server.

1. The first run, `/welcome`, and Home with a request that waits for you.
   A link into a group and one for a device, each also after it was used.
2. A channel with unread messages, a picture, the member list and a search.
   Give one person and one channel a long name.
3. A call without a screen, with your own share, and with two and four watched screens.
4. The settings of the app and of a group, down to their last row.
5. A room as its host and as a guest, with the chat open, paused and closed.

Repeat with the keyboard alone, with the browser's text size at 24 pixels, and with
the server stopped. Every word has to be readable and every control within reach.
One fact has one sign, so a label must never contradict another one. Nobody else
is shown as online or offline while the server does not answer.

## Desktop acceptance

For release timings of the desktop UI, the placement helpers and equivalent
egui and GPUI workloads, see [Desktop UI benchmarks](UI-BENCHMARK.md).

On Linux, install the native and test dependencies from the CI workflow.
Run the following from the repository root. The first test opens four
picture-in-picture windows on a private Xvfb display and sends
`WM_DELETE_WINDOW` to one of them. Only that screen returns to the
gallery. All four textures must keep consuming new frames.

```bash
bash scripts/test-linux-popout.sh
set -euo pipefail
binary=$(cargo test --locked --all-features -p clarity-desktop --bin clarity-gui --no-run --message-format=json |
  jq -r 'select(.reason == "compiler-artifact" and .target.name == "clarity-gui" and .profile.test) | .executable')
test -x "$binary"
/usr/bin/python3 scripts/test-shortcut-portal.py "$binary"
```

The Python harness creates a private session bus and simulates the
GlobalShortcuts portal. The native driver must tolerate a denied request,
display a reassigned trigger, and retire held presses on release, binding
change, session close and loss of the service. It needs no microphone,
physical keystrokes or existing desktop session. Also exercise the
real portal, window manager, background shortcut and microphone during
interactive acceptance.

For the GTK file chooser check, use the same unprivileged Linux test
binary with `xdg-desktop-portal`, `xdg-desktop-portal-gtk`, `dbus-run-session`,
`xdotool`, `xauth`, Xvfb and a desktop font installed. Run
`bash scripts/test-linux-picker.sh "$binary"`. The script starts a private
display and session bus with a temporary home and an XDG Downloads path
containing a space. It selects the generated text file, checks its bytes,
then dismisses separate dialogs with Cancel and Escape. It needs no
existing user session. Repeat on a real Wayland desktop to verify window
parenting, focus and access through a sandboxed document portal.

For Linux group notifications, run `bash scripts/test-linux-notice.sh "$binary"`
with the desktop test binary. Install Xvfb, xauth, dbus-run-session,
xdg-desktop-portal, xdg-desktop-portal-gtk, Dunst, python3-dbus and a
desktop font. The script runs on a private X11 display and session bus.
It pauses Dunst before sending the desktop notice through the portal,
requires one queued notice and zero displayed, then resumes delivery.
It checks the displayed notice in Dunst history for the exact title and
generic body. Separately check the installed app under your desktop's
notification policy and on the lock screen.

Run the following on an interactive Windows test machine. The process-mix
test uses muted fixture applications and inserts known signals before mixing.
Run without an `XDG_DOWNLOAD_DIR` override. The picker test creates one
synthetic text file in Windows Downloads, selects it in the common dialog,
cancels a second dialog and removes the file. Leave the dialogs alone
while the test drives their filename and action controls.

On Windows, exercise the Groups view and alert monitors in two headless
egui contexts with separate signing keys and a fresh loopback database.
The test runs in a temporary profile and sends no Windows notifications.

```sh
cargo build --locked -p clarity-server
cargo test --locked -p clarity-desktop --bin clarity-gui linked_desktops_ -- --ignored --test-threads=1
```

In the same way, follow an invitation and the code of a device from the button that
copies them to the group and to the list of devices:

```sh
cargo test --locked -p clarity-desktop --bin clarity-gui a_link_brings_in_a_friend -- --ignored
```

The mute test covers a device-local group mute and a server-acknowledged
text channel mute, including unread counts and the next post after unmuting.
In the handoff test, both readers must see the post, read marker, edit and deletion. The
linked reader keeps its draft until revocation. Alert requests must
move from the primary to the linked reader and back to the primary
without replaying old activity. The test withholds linked desktop frames
until the socket has received both the handoff and a subsequent post.
The first frame must request one alert. Check actual notification delivery,
suppression and lock-screen visibility separately on installed clients.

The Windows notification sound tests use a disposable profile and silent
speakers. They exercise the controls, late replies, suppression and playback
of all nine embedded clips. They never post a desktop notice.

```sh
cargo test --locked -p clarity-desktop --bin clarity-gui -- notification audience room_chat channel_bell muted_group group_alerts live_room_viewer departed_viewer swapping_viewers the_first_frame_notice
cargo test --locked -p clarity-identity notification
cargo test --locked -p clarity-client -- audience screen_sound_requires
cargo test --locked -p clarity-server -- peer_routes
```

The native route tests check direct and forwarded viewers, changes of route,
and rejection of stale layouts. The server tests cover routing on Watch,
Stop and disconnect.
The [native voice lab](VOICE-LAB.md#native-interoperability) also checks
the publisher's reports against real browser subscriptions. Watching, stopping
and watching again must report one, zero and one viewer without leaving the call.

In a live call, share with two other people. Ask only one to watch. The eye
button should show that person's name and remove it when they stop. Check
that an older server reports the list as unavailable. In a guest room,
check that a pending guest is absent and a connected guest is listed. Mute
the room, let somebody leave and unmute. No late sound should play.

For an audible check on a disposable Windows desktop, select a known
output under **Voice and audio**. In **Notifications**, try each sound with
**Soft** and **Normal**. On first use, the plugin scan may take several seconds.
If **Loading preview…** is visible, select another sound. The earlier request
should stay silent and **Preview** should become available again.
**Off** should disable **Preview** and keep visual alerts,
including Quick Share results. With sound on, minimize Clarity, ask to
join its room and send a burst of matching messages a few seconds later.
Expect a distinct doorbell and one message sound. Check that **Pause**,
a muted group, a muted conversation and a focused conversation at the
latest message produce no message sound. With **Play message sounds**
off, alerts should still appear for eligible messages. Test **Include room
chat** with the chat panel open, closed and scrolled up. Try a pinned friend's live notification with
no extra Windows chime. Repeat with Do Not Disturb on, then while
deafened and while sharing the whole computer's sound. Automatic cues
should stay silent and there should be no catch-up sound afterwards.

Use an unlocked Windows desktop with Explorer running and notifications
allowed for the tray checks. The menu test invokes the real popup via
Windows accessibility and verifies that **Notify me of new messages** pauses
and resumes in a temporary profile. With alerts off, the choice should not be
there. The delivery
test starts the sibling debug server on loopback with a temporary database
and minimizes a small eframe window. A third identity posts to two linked
readers. The primary must request the first notice. After it goes quiet,
the linked reader must request the second notice on a new post. Windows
must report both notices displayed while the window remains minimized.
Separately check Do Not Disturb and delivery across two installed apps.

```sh
cargo test --locked -p clarity-desktop --bin clarity-gui native_window_close_restores -- --ignored --test-threads=1
cargo test --locked -p clarity-desktop --bin clarity-gui windows_attachment_picker_selects_and_cancels -- --ignored --test-threads=1
cargo build --locked -p clarity-server
cargo test --locked -p clarity-desktop --bin clarity-gui tray::interactive:: -- --ignored --test-threads=1
cargo test --locked -p clarity-desktop --bin clarity-gui global_f8_detects_a_conflict -- --ignored --test-threads=1
cargo test --locked -p clarity-media --test windows_capture -- --test-threads=1
cargo test --locked -p clarity-client --test presenter edge_viewer_stays_connected_when_a_shared_window_closes -- --ignored --exact
cargo test --locked -p clarity-media --lib broadcast::audio_quality -- --ignored --test-threads=1 --nocapture
```

On Linux use an unlocked disposable desktop session with the ScreenCast
portal, PipeWire and Wayland. Run the audio suite there too. For each
supported desktop, document OS, GPU, driver, GStreamer, compositor,
selected codec, resolution, frame rate and whether encoding used hardware.

1. Use a moving test pattern with a clock and audio pulses. Join from a
   browser and a native viewer. Confirm text detail, sound and lip sync.
   Test each available codec, then remove hardware encoding from the test
   setup and verify software fallback. Compare with a known-good build.
2. Switch between two distinct sources. Cancel the picker and repeat
   while pausing, leaving and expiring the room. Check the remote picture
   and sound for unintended sources. Close the selected window and unplug
   its display. Confirm capture stops safely and can be reselected.
3. Mix two identifiable fixture applications. Exclude each in turn,
   disconnect and restore the output device, change resolution and frame
   rate, and exercise pause, resume and stop. Verify exclusions remotely.
4. Change Wi-Fi, block signaling briefly and restore it. Repeat beyond
   the recovery budget. Suspend through expiry and wake. Confirm recovery
   or terminal cleanup on both ends and verify a removed viewer stays out.
5. Rotate a disposable identity, reopen the app and verify contacts and
   presence on the correct server. Exit during reconnect. Check the OS
   capture indicators, process list, handles and audio sessions after exit.

Keep a redacted record of failures and retest fixes. Never archive raw
screens, chat, credentials, WebRTC internals or browser state from users.
