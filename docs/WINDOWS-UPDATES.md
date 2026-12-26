# Windows self-updates

## Updating Clarity Share

Install a signed per-user x64 Inno Setup release that includes the updater.
An older MSIX, a source build and the unsigned test installer do not have
this update path. If you are moving from MSIX, quit Clarity from the tray
and run a signed `Setup.exe` manually the first time. Keep the existing
profile in place during the move.

1. In **Settings → About**, check the installed version and choose **Check for updates**.
2. Choose **Download update**. You can continue a call or share while the file downloads and Clarity verifies it.
3. Choose **Restart and update** when you're ready. Clarity asks before it closes your room, ends a call or discards an unsent recording. Cancelling keeps the download ready. A normal quit discards the download.

**Download updates automatically** starts off disabled. Turning it on lets
Clarity check GitHub when the main app starts and 12 hours after a check
finds no update or fails. Clarity downloads a matching update and shows a
notice on Home when it's ready. Only **Restart and update** starts Setup.
Closing the window can keep Clarity running in the tray.

Checks use the public [GitHub Releases API](https://docs.github.com/en/rest/releases/releases#list-releases)
over HTTPS. GitHub sees the connection and any requested asset. Clarity
sends no profile, room information, signaling address or access token.

## Publishing an update

Attach the signed installer and its `.exe.sha256` sidecar to a
[GitHub Release](https://github.com/itsjamie/clarity/releases). A Git tag
alone has no installer. Clarity looks for the highest newer version in the
100 most recent releases. It skips drafts, unrelated assets and legacy
MSIX files. Each channel stays separate.

| Per-user app ID | Release | Tag | Installer |
| --- | --- | --- | --- |
| `ClarityShare.Desktop` | Stable | `v1.2.3.4` | `ClarityShare-1.2.3.4-x64-Setup.exe` |
| `ClarityShare.Desktop.Development` | Prerelease | `v0.1.0.39-dev` | `ClarityShare-0.1.0.39-x64-development-Setup.exe` |

Use four decimal components in the tag, Setup file version and installed
`DisplayVersion`. A zero revision drops out of the filename only. For example,
`v1.2.3.0` uses `ClarityShare-1.2.3-x64-Setup.exe`. Each component must fit
in a Windows version field (0 through 65535). To ship a rollback, package
the known-good source with a higher version.

Clarity matches its running directory to `Bin` under
`HKCU\Software\ClarityShare\Installations\<id>` and reads `DisplayVersion`
from `HKCU\Software\Microsoft\Windows\CurrentVersion\Uninstall\<id>_is1`.
It requires the launcher, GUI, CLI and Setup to carry the same Authenticode
signing certificate. Stable builds require a trusted signature. A development
build also accepts its own pinned self-signed certificate when the only
trust error is the untrusted root. The updater never imports a certificate.
Changing the signing certificate requires a manually verified install.

The updater requires the uploaded EXE's size and SHA-256 digest from GitHub.
The checksum sidecar is useful for manual verification. It cannot replace
missing GitHub metadata. Setup must have company `Clarity Share`, product
`Clarity Share` or `Clarity Share (Development)` for the corresponding
channel, and description `<product> x64 Setup`.

## If an update fails

Before exit, **Try again** checks GitHub from scratch. For a signature or
publisher error, confirm the correct channel and certificate with the
publisher. Never add a certificate to the Windows trust store to fix an
update error.

After a confirmed restart, a helper runs in Windows PowerShell from the
system directory. It waits for the GUI to exit, checks the registration
again and rechecks the downloaded file under a read lock. It runs the EXE
outside the installation with
`/VERYSILENT /SUPPRESSMSGBOXES /NORESTART /NOCLOSEAPPLICATIONS`.
Setup must exit with code zero and the original installation must report
the expected version before the helper opens `bin\clarity-launcher.exe`.
On failure, check for a running Clarity CLI or a blocked installer. Reopen
Clarity from Start or run the verified installer manually.

## Testing

Run the Rust tests and the helper's simulated registry and process tests
without installing anything.

```sh
cargo test --locked -p clarity-desktop --bin clarity-gui -- updates:: confirmed_restart
pwsh -NoProfile -File deploy/windows/test-self-update.ps1
```

To run the signed package check before the build deletes its staging folder,
use `./deploy/windows/package.ps1 -SelfSign -Revision 1 -VerifyUpdate`
with a development certificate. This does not install the EXE.

On Windows, verify a real signed installer with its checksum sidecar and
the corresponding signed payload directory. The test copies the EXE to a
temporary file, verifies it, then checks rejection of a wrong signer, an
equal version and a changed file. It never executes Setup.

```powershell
$env:CLARITY_TEST_SETUP = 'C:\path\to\ClarityShare-0.1.0.39-x64-development-Setup.exe'
$env:CLARITY_TEST_BIN = 'C:\path\to\signed-payload\bin'
cargo test --locked -p clarity-desktop signed_setup_matches_the_packaged_binaries -- --ignored --nocapture
```

To check the public preview feed, run
`cargo test --locked -p clarity-desktop published_preview_matches_the_release_digest -- --ignored --nocapture`.
This downloads and checks the latest eligible preview EXE if one is available.
It reports when none has been published.

For a complete upgrade test, use a disposable Windows account with a
signed older EXE build and a newer release on its channel. Check that
cancelling a leave prompt keeps the app open. Retry, confirm, and verify
the new four-part version in About, the original profile, a single running
GUI and an unchanged installation directory.
