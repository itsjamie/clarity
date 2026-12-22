# Windows desktop release

## Build and sign the x64 MSIX

Run from the repository root with the Rust MSVC toolchain, Visual Studio C++ build tools, the Windows SDK and GStreamer 1.28.9 MSVC x64 development installation. Set `GSTREAMER_1_0_ROOT_MSVC_X86_64` to its root directory. The script builds the GUI and CLI and packages the GStreamer runtime, plugin scanner, runtime data, license notices and Visual C++ runtime alongside them.

```powershell
.\deploy\windows\package.ps1 -SelfSign
```

The development package and public certificate are in `target\windows-package`. The script creates or reuses a non-exportable code-signing key in the current user's Personal store. It gives development packages a separate application identity. For a release signed by your publisher, use `-SigningThumbprint <thumbprint>` with a code-signing certificate in that same store. The release path timestamps and verifies the signature. CI signs with an ephemeral runner's development certificate and tests installation on a second, fresh VM.

Use `-Revision 1` (or a higher fourth version component) when packaging an upgrade to an installed development build with the same workspace version and signer.

Every successful build writes a SHA-256 file beside the final MSIX,
including the signature when present. The script stages packing and
signing in a temporary directory. A previous build can still be present
after a failed run. Stop on any error and use only the exact filenames
from successful runs. Keep each `.msix.sha256` with its package.

## Check an upgrade

Run this offline check on a pair of packages before testing installation.
Use the actual filenames and keep their checksum files in the same folder.

```powershell
.\deploy\windows\check-upgrade.ps1 -BasePackage .\ClarityShare-0.1.0-x64-development.msix -UpdatePackage .\ClarityShare-0.1.0.1-x64-development.msix
```

The check compares the checksum and filename with each package, then
requires matching x64 identity, publisher, package type and an increasing
manifest version. It also accepts pairs of unsigned test builds. Matching
checksums alone cannot establish publisher trust. Verify each signature
and the intended publisher independently before installation.

The Windows workflow builds revisions zero and one from one checkout.
On a fresh VM it checks the development certificate against the build
job's SHA-256, verifies each package signer, installs both in sequence
and checks the registered version and Start entry after each step. This
exercises an in-place development update. Still test the real previous
release with a persisted profile and the publisher's update feed before
distribution.

## Clean installation

After unpacking a candidate with the SDK, check the voice runtime from a
fresh PowerShell session. Set `$unpacked` to the absolute unpacked path.
These settings restrict the process to bundled plugins and a fresh
registry. Close this shell when finished to restore the usual search paths.

```powershell
$env:PATH = "$unpacked\bin;$env:SystemRoot\System32;$env:SystemRoot"
$env:GST_REGISTRY_1_0 = Join-Path $env:TEMP "voice-$([guid]::NewGuid()).bin"
$env:GST_PLUGIN_SYSTEM_PATH_1_0 = Join-Path $unpacked 'lib\gstreamer-1.0'
$env:GST_PLUGIN_PATH_1_0 = $env:GST_PLUGIN_SYSTEM_PATH_1_0
& "$unpacked\bin\clarity.exe" check-voice
if ($LASTEXITCODE) { throw 'Packaged voice runtime failed' }
```

The Windows install job runs this [offline check](NATIVE.md#offline-voice-diagnostic)
on the unpacked signed payload. Continue with installed GUI and physical
device tests on the target operating system.

On a fresh Windows x64 test machine, copy the MSIX and, for a self-signed build, the corresponding CER. Compare the certificate thumbprint to the builder's record. To trust that specific development signer, run the following in an elevated PowerShell on the test machine, using the actual output filenames.

```powershell
Import-Certificate -FilePath .\ClarityShare-0.1.0-x64-development.cer -CertStoreLocation Cert:\LocalMachine\TrustedPeople
```

Open the MSIX, install it and launch **Clarity Share** from Start as the ordinary test user. Select the test signaling server, open an **Anyone with the link** room, click **Share my screen**, and select a window with identifiable moving content. Join from Edge on a second machine. Verify the selected window, its movement and the chosen audio scope. Repeat with the per-room full-mix choice and a non-sensitive call test tone. Use a recent Windows build and an older supported build to check the filtered-audio and video-only picker messages.

For an automated package smoke test on a hardware H.264 machine, unpack the MSIX with the Windows SDK's `makeappx unpack /p <package> /d <directory>`. Build the web frontend and `clarity-server`, then run the following from `web` with its locked dependencies installed and Edge available. It starts a loopback-only server and a synthetic presenter from the unpacked package, opens independent Edge viewer contexts, checks H.264 and decoded dimensions, and records samples under `web/test-results/windows-viewers`.

```powershell
node scripts/windows-package-smoke.mjs <unpacked-directory> ..\target\release\clarity-server.exe
```

Append `--media-foundation` to repeat the test using a temporary plugin directory that omits NVENC. A passing run confirms that real Edge viewers decoded hardware Media Foundation H.264. The smoke test removes the temporary directory on exit.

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

## Intel and AMD performance runs

Use an Intel-only and an AMD-only laptop in turn. Record the GPU, driver, Windows build, power mode and display scaling. Select H.264 first in Clarity settings, use a 2560×1440 source with the scrolling-text fixture at 100% browser zoom, allow at least four viewers, and keep the workload moving throughout both samples.

Run `node scripts/windows-viewers.mjs` from `web` on the viewer machine with `CLARITY_TEST_INVITE` set. The report records per-viewer codec, decoded dimensions and changes in decoded and dropped frame counts over ten seconds. It saves the viewer picture for both one and four viewers. Read the small type and distinguish I/1/l and O/0 in both images. Record presenter CPU from Task Manager over each interval. For a same-machine run, set `CLARITY_TEST_PRESENTER_PID` to the local presenter PID to record its process CPU percentage automatically. Use separate `CLARITY_TEST_OUTPUT` directories for each hardware configuration.

Compare the same scene and viewer count with a software codec baseline before deciding whether to invest in GPU-resident scaling and capture. The automated H.264 check intentionally fails if a run negotiates a different codec.

## GitHub Releases and automatic updates

After production signing and signature verification, package.ps1 generates ClarityShare.appinstaller beside the MSIX. Publish just those two assets together as a stable GitHub Release tagged v followed by the full package version (for example v1.2.3.4). Keep prior releases available. Install via the [latest descriptor](https://github.com/itsjamie/clarity/releases/latest/download/ClarityShare.appinstaller) to subscribe. A direct MSIX installation does not subscribe. Development and unsigned builds do not generate a feed.

The descriptor checks at launch at most every 12 hours and requests background updates. Each package URL is pinned to a release tag. Before announcing a release, verify anonymous downloads and an upgrade on a clean VM subscribed to an older release. Check redirects, range requests and content types if App Installer cannot read an asset. Keep the same trusted publisher identity. To roll back, build the known-good source with a higher version and publish its signed MSIX and descriptor together.
