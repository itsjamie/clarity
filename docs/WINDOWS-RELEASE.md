# Windows desktop release

## Build and sign the per-user x64 installer

Use the Rust MSVC toolchain, Visual Studio C++ build tools with their x64
redistributable, the Windows SDK and GStreamer 1.28.9 MSVC x64 development
installation. Set `GSTREAMER_1_0_ROOT_MSVC_X86_64` to its root directory.
The first build caches the pinned, SHA-256-checked Inno Setup compiler under
`target\installer-tools`. Use `-Compiler <path to ISCC.exe>` for an existing
installation. Run these commands at the repository root in PowerShell.

```powershell
.\deploy\windows\package.ps1 -SelfSign -Revision 39
```

The EXE includes the launcher, GUI, CLI, notices and Visual C++ runtime.
Setup runs as the current user. It installs under
`%LOCALAPPDATA%\Programs\Clarity Share`, adds a Start shortcut, registers
the app for notifications and handles `clarity-share:` links unless another
installation already owns them. Starting at sign-in remains opt-in.
Development and unsigned builds have separate directories and Start entries.
Only run one copy at a time because they share the same account data.

- `-SelfSign` creates or reuses a non-exportable development key in the current
  user's Personal store. Setup needs no certificate import and does not change
  any trust store. A self-signed build can still show an unknown publisher
  warning or be blocked by Windows. Verify the signer independently.
- `-SigningThumbprint <thumbprint>` selects a publisher certificate and private
  key in the same store. The release path timestamps and verifies the signatures.
- Both signing modes sign the three Clarity executables, Setup and the
  uninstaller. Other vendors' DLLs keep their original signatures.
  `-Unsigned` is for isolated build tests only.

### Moving from MSIX

Quit the old app from the tray before installing. Keep it installed until you
have verified the new app's identity, contacts, server and settings. On first
install, Setup looks for one Clarity MSIX profile in
`%LOCALAPPDATA%\Packages\<family>\LocalCache\Local\Clarity`. It copies
`identity.json`, `contacts.json` and `settings.json` when present, verifies the
bytes and keeps the original. It skips caches, lock files and media runtimes.
Any existing native profile wins as a unit. If multiple packages have identities,
choose one profile manually before retrying. A custom `CLARITY_CONFIG_DIR`
or `XDG_CONFIG_HOME` disables this import. The old copy and the new copy
do not synchronize subsequent changes. Removing the EXE leaves user data in
`%LOCALAPPDATA%\Clarity`.

This is a desktop application using native microphone capture. Windows
[desktop microphone privacy controls](https://support.microsoft.com/en-us/windows/privacy/windows-camera-microphone-and-privacy),
device permissions and application control still apply. Setup changes none of them.

## GStreamer runtime

`package.ps1` keeps GStreamer separate. Start and sign-in activation use
the independent launcher. It checks a copy that the person chose, Clarity's own
copies, the MSVC x64 environment and registry entries, then common install
paths. The packaged CLI probes the version and loads every plugin that calls
and watched screens need. Background launch exits quietly if setup is needed.

For a foreground launch with no usable runtime, choose **Download and install**.
The launcher:

1. fetches the official 1.28.9 installer over HTTPS from gstreamer.freedesktop.org.
   The launcher checks that the server supports byte ranges before requesting up
   to four 8 MiB parts at once. It writes them directly to one file. If the
   server is busy, the launcher retries one part at a time. If the server ignores
   or rejects ranges, the launcher uses a single download. After a dropped
   connection it retries the missing bytes for up to about half an hour
2. checks the pinned size and SHA-256, and keeps the file locked until it has run
3. runs it unmodified with `/CURRENTUSER /portable=1 /VERYSILENT /TYPE=runtime`,
   GStreamer's own portable mode, into an `unfinished` folder, then moves the
   complete copy to %LOCALAPPDATA%\Clarity\gstreamer\1.28.9
4. checks the installed media plugins and opens Clarity

Portable mode needs no administrator and adds no registry entries, environment
variables or uninstaller. The private runtime stays under
`%LOCALAPPDATA%\Clarity\gstreamer` across application upgrades.

The download and the installer's temporary files are in `unfinished` too, so a
stopped setup leaves nothing behind, and the next setup or start deletes what a
killed one left. Only one setup at a time may change the folder. A copy that a
running program uses is never replaced or deleted.

The launcher tells three failures apart by the exit code of the packaged
programs: 4551 means that a Windows policy such as Smart App Control refused one
of GStreamer's files, which another download cannot solve. Any other code means
a copy that doesn't work, or an app that stopped while starting.

Clarity loads GStreamer on first use
(`crates/clarity-media/windows-delay-load.rs`) and sets the selected DLL
directory before media initialization (`clarity_media::use_runtime`).
`package.ps1` checks the startup imports. Test from the installed directory
with the helper below. It defaults to the development installation.

```powershell
.\deploy\windows\start-app.ps1 '--install-runtime' -Seconds 480   # 0: installed and working
.\deploy\windows\start-app.ps1 '--check-runtime'                  # 0: found and working, 1: missing
```

The launcher gives GStreamer a plugin list of its own in the same folder. Another
program with a different GStreamer would otherwise replace the shared list, and
Clarity would start slowly after each time. It deletes the list after a failed
check, because GStreamer remembers plugins that it could not load, also once a
policy or a virus scanner allows them again.

**Use a copy I already installed** takes the bin\gstreamer-1.0-0.dll of another
installation. The choice is stored in %LOCALAPPDATA%\Clarity\gstreamer-root.txt
until Clarity installs its own copy.
For unpacked builds, run `clarity-launcher.exe --setup` to change it, and
`clarity-launcher.exe --install-runtime` to run steps 1 to 4 without a window
or the app. The CLI finds GStreamer through GSTREAMER_1_0_ROOT_MSVC_X86_64 or
PATH.

Two versions matter:

- The version in `crates/clarity-launcher/src/windows/install.rs` is what a new
  installation gets. An older copy of Clarity's own keeps working after an update,
  so nobody has to download 541 MB again before they can talk to their friends.
- The oldest version that Clarity accepts, from any source, is in
  `check_desktop_runtime` (`crates/clarity-media/src/runtime_windows.rs`). Raise it
  when a release needs something newer or an older one has a security problem.
  People with an older copy are then asked to install the new one, and the launcher
  deletes the old one afterwards.

When updating the first, check the official checksum, then update the version,
sizes and SHA-256 together with the Windows workflow. Run the test that uses the
real installer. It writes only to a temporary folder:

```powershell
cargo test --locked -p clarity-launcher the_official_installer -- --ignored --nocapture
```

The test reports download time separately from verification and unpacking.
Set `CLARITY_GSTREAMER_INSTALLER` to the path of the official installer to test
just verification and unpacking without downloading another copy.

Look at every state of the setup window with
`cargo test --locked -p clarity-launcher pictures -- --ignored` and
`CLARITY_SETUP_SHOTS` set to a folder for the pictures. A debug build of the
launcher installs below `CLARITY_SETUP_FOLDER` and downloads from
`CLARITY_SETUP_URL` when these are set, which is enough to try a slow, broken or
missing connection against a local server. Test Smart App Control
and the installed EXE on a clean VM. [Smart App Control](https://learn.microsoft.com/en-us/windows/apps/develop/smart-app-control/code-signing-for-smart-app-control)
can block external runtime files independently of Clarity's signature.
The external runtime may include additional codecs. Clarity uses AV1 and VPx.
Separate installation does not establish a patent or redistribution exemption.

Use `-Revision 1` (or a higher fourth version component) when packaging an upgrade to an installed development build with the same workspace version and signer.

Every successful build writes a SHA-256 file beside the final EXE,
including the signature when present. The script stages packing and
signing in a temporary directory. A previous build can still be present
after a failed run. Stop on any error and use only the exact filenames
from successful runs. Keep each `.exe.sha256` with its package.

For a private build, set `$env:CLARITY_ONBOARDING_SERVER` to the community's
HTTPS address before packaging. The first window then asks for a name only, and
a link from a friend or another address can still be entered.
An existing profile keeps its saved server. Leave this variable unset for
general distribution.

## Check an upgrade

Use two successful builds of the same channel and signer. The script
checks the SHA-256 sidecars, PE version resources, exact x64 filenames and
signing identities. It rejects a downgrade or a repeat version. Verify the
publisher independently before running any downloaded installer. A digest
downloaded alongside a file alone cannot establish its publisher.

```powershell
$dir = '.\target\windows-package'
.\deploy\windows\check-upgrade.ps1 "$dir\ClarityShare-0.1.0.38-x64-development-Setup.exe" "$dir\ClarityShare-0.1.0.39-x64-development-Setup.exe"
```

On a fresh VM, the Windows workflow tests the signed development EXEs
in order, checks installed files, shortcuts and link registration, rejects
a downgrade, verifies media setup and exercises uninstall. It compares
the hashes against the build job's outputs. Test the publisher-signed
build separately with an existing user profile before distribution.

## Clean installation

Run the verified EXE as the ordinary test user and launch **Clarity Share** from Start. Select the test signaling server, open an **Anyone with the link** room, click **Share screen**, choose a window with identifiable moving content, and click **Start sharing**. Join from Edge on a second machine. Verify the selected window, its movement and the chosen audio scope. Repeat with the per-room full-mix choice and a non-sensitive call test tone. Use a recent Windows build and an older supported build to check the filtered-audio and video-only picker messages.

The package tells Windows that it opens `clarity-share:` links. Check that once while Clarity runs and once while it doesn't, with an invitation that leads nowhere:

```powershell
Start-Process "clarity-share:https://friends.example/join#$('0' * 32)"
```

Clarity comes to the front and says that this invitation is for friends.example. Nothing else changes, and there is still one window.

For an automated package smoke test on a hardware AV1 machine, install the EXE. Build the web frontend and `clarity-server`, then run the following from `web` with its locked dependencies installed and Edge available. It starts a loopback-only server and a synthetic presenter from the installed app, opens independent Edge viewer contexts, checks AV1 and decoded dimensions, and records samples under `web/test-results/windows-viewers`.

```powershell
node scripts/windows-package-smoke.mjs "$env:LOCALAPPDATA\Programs\Clarity Share (Development)" ..\target\release\clarity-server.exe
```

Append `--audio` to sample the synthetic presenter's 440 Hz tone in muted, headless Edge viewers. The JSON report includes quiet and noisy windows, peak amplitude, packet loss, jitter and concealed samples.

For extended background audio tests, run the following from the workspace root with the GStreamer development environment configured.

```powershell
cargo test --locked -p clarity-media --lib broadcast::audio_quality -- --include-ignored --test-threads=1 --nocapture
```

The suite measures decoded PCM against a monotonic clock, stresses concurrent encoders and injects loss, delay, reordered packets and a bandwidth cap into audio RTP. The encoder load case requires NVENC. The Windows mix case uses two muted test processes and inserts tones into their normalized buffers immediately before mixing. It checks live buffer timing and mixer changes. Testing actual audible capture requires a separate playback fixture.

## Capture and display changes

The **Windows** workflow builds the native targets, runs desktop-independent tests and checks the signed test package on a fresh VM. Before a release, dispatch it from main with **interactive** enabled. The `clarity-interactive` x64 Windows runner needs a logged-in desktop, a display, a default audio output, Edge, Rust and the GStreamer development runtime. Real capture tests open their own window, receive frames and audio over WebRTC, close the window and verify that the presenter can park it and select a replacement.

Run the following physical scenarios with the installed GUI and an Edge viewer. On the presenter, open `deploy/windows/scrolling-text.html` in a separate window. Use an identifiable background on the other monitor so an unintended switch is visible. On the viewer machine, set `CLARITY_TEST_INVITE` to the invitation for each new public-access room and run `node scripts/windows-topology.mjs <scenario>` from `web`. The script confirms live video first, prompts for the hardware action and saves before/after images. Record the presenter status alongside the viewer result.

| Scenario | Presenter action | Acceptance |
| --- | --- | --- |
| `close-window` | Share only the test window, then close it. | Presenter reports the window closed and offers **Choose another source**. The same Edge viewer sees idle and receives the second window on its original connection. |
| `unplug-display` | Share the external monitor, disconnect its cable, then choose another source. | Presenter reports the loss. The viewer sees idle, then the chosen replacement on its original connection. The internal display never replaces the external one automatically. |
| `mixed-dpi-dock` | Keep the internal display active. Start sharing the test window at 100% scaling, connect a dock with a 150% display, then move the same window there. | Viewer receives fresh frames after the move. The same window, full client area, text and moving clock remain visible. Presenter still shows the intended source. |

The interactive release workflow also runs `edge_viewer_stays_connected_when_a_shared_window_closes`. It opens two animated, differently colored Windows fixtures, closes the first, waits for the Edge viewer's idle message, and checks replacement pixels on the original peer connection.

## NVENC AV1 performance runs

Use an NVIDIA GPU with AV1 encoding support. Record the GPU, driver, Windows build, power mode and display scaling. Select AV1 first in Clarity settings, use a 2560×1440 source with the scrolling-text fixture at 100% browser zoom, allow at least four viewers, and keep the workload moving throughout both samples.

Run `node scripts/windows-viewers.mjs` from `web` on the viewer machine with `CLARITY_TEST_INVITE` set. The report records per-viewer codec, decoded dimensions and changes in decoded and dropped frame counts over ten seconds. It saves the viewer picture for both one and four viewers. Read the small type and distinguish I/1/l and O/0 in both images. Record presenter CPU from Task Manager over each interval. For a same-machine run, set `CLARITY_TEST_PRESENTER_PID` to the local presenter PID to record its process CPU percentage automatically. Use separate `CLARITY_TEST_OUTPUT` directories for each hardware configuration.

Compare the same scene and viewer count with a software codec baseline before deciding whether to invest in GPU-resident scaling and capture. The automated AV1 check intentionally fails if a run negotiates a different codec.

## GitHub Releases and in-place updates

See [Windows self-updates](WINDOWS-UPDATES.md) for tag names, the release channel, verification and the user-confirmed restart. Add `-VerifyUpdate` to the signed packaging command to test the actual Setup file against the staged launcher, GUI and CLI. The Windows workflow runs this check before it publishes test artifacts.

The EXE replaces the old MSIX and `.appinstaller` distribution. Publish the
signed Setup executable and its exact `.exe.sha256` sidecar together. The
checksum covers the final signed bytes. Keep development releases separate
from stable releases. The Windows workflow's short-lived test signer is
unsuitable for distributing updates.

| Channel | Filename for version 1.2.3.4 | Installed application ID |
| --- | --- | --- |
| Publisher | `ClarityShare-1.2.3.4-x64-Setup.exe` | `ClarityShare.Desktop` |
| Development | `ClarityShare-1.2.3.4-x64-development-Setup.exe` | `ClarityShare.Desktop.Development` |
| Unsigned test | `ClarityShare-1.2.3.4-x64-unsigned-Setup.exe` | `ClarityShare.Desktop.Unsigned` |

For a zero revision the filename omits the fourth component. The installer's
file version and installed version always have four components. Check
`HKCU\Software\ClarityShare\Installations\<id>\Bin` against the running
program's directory before using the installation. Read the installed version
from `DisplayVersion` in
`HKCU\Software\Microsoft\Windows\CurrentVersion\Uninstall\<id>_is1`.
Compare the components as integers. A newer EXE for that same channel
upgrades in place. For a rollback, build a corrected release with a higher
version. Preserve a trusted copy of the previous release for comparison.

For a coordinated update, authenticate the expected signer and release
before running Setup. Wait for the user to finish the call and quit Clarity.
The unattended switches used by the local upgrade test are
`/VERYSILENT /SUPPRESSMSGBOXES /NORESTART /NOCLOSEAPPLICATIONS`.
Treat any nonzero exit as a failed update. Confirm the installed version before
reopening `bin\clarity-launcher.exe`. Silent Setup does not launch the GUI.
