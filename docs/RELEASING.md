# Preparing release artifacts

The [Release checks workflow](../.github/workflows/release.yml) builds candidates. It cannot publish a release, push an image, deploy, or access a publisher's signing key. The manual packaging job runs only on main and checks successful main push runs of **CI**, **Windows** and **Browser admission and TURN** for the selected commit. Pull requests, main pushes and a weekly schedule run the advisory and image checks.

The image job sends Docker a Git archive of the selected commit's build
inputs. Untracked files in the source tree cannot enter the image.
It runs readiness, health and home page probes against the
local image ID with networking disabled. It saves that image and checks
the saved ID against the smoke-tested ID. Trivy scans the decompressed
archive. The runner removes the tag and reloads the archive. The
verifier checks the OCI identity chain, layer IDs and revision label.
With `--trivy-report` it also compares the scan's configuration digest
and ordered layer IDs to the archive and requires the server binary's
axum, rusqlite and libsqlite3-sys versions to match Cargo.lock.
This CI comparison uses Python 3.11 or newer. The verified ID then
drives the Compose migration and encrypted recovery drill. Only manual runs on
main retain the archive for packaging. The drill uses synthetic records
and disposable volumes. Operators still need to rehearse the actual
upgrade and rollback with their previous release and backup.

## Linux client archive

During packaging, [the Linux runtime check](../scripts/check-linux-clients.sh)
streams the newly built client archive into an unprivileged Ubuntu 24.04
container with networking disabled. The runtime image build needs access
to Ubuntu package mirrors. Development libraries and the builder's plugin
cache are absent. The check resolves both executables' dynamic libraries,
runs the CLI help command and verifies the [offline voice round trip](NATIVE.md#offline-voice-diagnostic).
It also starts the GUI with an empty profile on a private Xvfb display
and checks for a visible Clarity window. A failure stops packaging before
the checksum manifest is written.

On a Linux amd64 Docker host, repeat the check for a trusted, verified
client archive with `bash scripts/check-linux-clients.sh "$archive"`.
Use the package list in that script for the tested Ubuntu dependencies.
Xvfb, xauth and xdotool support the automated check. A real desktop,
audio service, portal, display and devices are still needed for
interactive verification.

## Candidate checklist

1. Set the workspace version in Cargo.toml and update Cargo.lock and the frontend version as appropriate. Merge reviewed changes through the normal checks.
2. Confirm green **CI**, **Windows** and **Browser admission and TURN** runs on that main commit. Review the actual relay, endurance and hardware results separately. A successful artifact build alone does not verify media quality.
3. Dispatch **Release checks** on main. RustSec checks Cargo.lock. The frontend audit rejects high and critical advisories. Trivy checks the exact smoke-tested image for high and critical vulnerabilities. The scratch image embeds a cargo-auditable Rust inventory. CI requires the inventory to include axum. The scan does not cover statically linked musl, so review the builder toolchain and Alpine security updates separately. Fix failures and revalidate the new commit. Treat a missing advisory database or registry outage as an incomplete check.
4. Download the **clarity-candidate** artifact with the expected full commit suffix. Ignore the intermediate **scanned-image** artifact. The candidate expires after 14 days. Keep the approved bundle and its manifest with the release record.
5. Compare COMMIT with the approved source and inspect the archive names, IMAGE and IMAGE_ID. Use a trusted checkout of that commit and GnuPG with `--assert-signer` support on both the publishing and deployment hosts. Set `SIGNING_FINGERPRINT` to the publisher's full fingerprint without spaces. Obtain it independently of the bundle. The signing key stays on the publisher's trusted workstation.

```bash
(
  set -euo pipefail
  bundle=/path/to/extracted-candidate
  bash scripts/release.sh check-candidate "$bundle"
  test "$(cat "$bundle/COMMIT")" = "$(git rev-parse HEAD)"
  bash scripts/release.sh sign "$bundle" "$SIGNING_FINGERPRINT"
)
```

Signing produces a detached SHA256SUMS.asc over the manifest. Keep it beside SHA256SUMS and the exact files listed there. For a signed distribution require that file and verify the signer's fingerprint against the independently established publisher identity. Unsigned candidates only have integrity checks. Use the [Windows release procedure](WINDOWS-RELEASE.md) on the same commit to create and verify a publisher-signed per-user EXE. Retain its generated `.exe.sha256` separately and [check the upgrade pair](WINDOWS-RELEASE.md#check-an-upgrade). The Windows CI installer uses the development identity and is for testing only.

## Running the reviewed server image

After release approval, on a Linux amd64 host with the deployment files and environment configured per [deployment](DEPLOYMENT.md), import the trusted publisher public key into GnuPG. Set `SIGNING_FINGERPRINT` from the independently verified fingerprint. Check out the approved commit, then verify the signed bundle, load the image and check its immutable local Docker image ID. Docker stores can report a configuration or manifest digest. The check below requires Python 3. Preserve the previous bundle and matching deployment configuration before upgrading.

```bash
unset CLARITY_IMAGE
bundle=/path/to/extracted-candidate
bash scripts/release.sh verify "$bundle" "$SIGNING_FINGERPRINT" &&
  test "$(cat "$bundle/COMMIT")" = "$(git rev-parse HEAD)" &&
  tag=$(cat "$bundle/IMAGE") &&
  archive="$bundle/clarity-server-${tag#clarity-share:}-linux-amd64.tar.gz" &&
  docker load -i "$archive" &&
  verified_id=$(python3 scripts/check-loaded-image.py "$archive" "$tag" "$(cat "$bundle/IMAGE_ID")") &&
  export CLARITY_IMAGE="$verified_id"
```

Stop on any error. Only a successful chain exports `CLARITY_IMAGE`.
Docker can identify an image by its configuration, manifest or image
index. If the loaded ID differs from IMAGE_ID, the helper requires both
IDs on the same path through the signed archive's OCI index. It verifies
the digests along that path and checks the ordered filesystem layer IDs.
The archive must have one exported image. An inner index containing
attestations must identify exactly one Linux amd64 manifest. Older
archives without an OCI index require matching Docker IDs.
Never accept the tag alone or skip signature verification.

Use the checked-in [release override](../deploy/release.yaml) on every
subsequent Compose command for this deployment. It removes the build
configuration with `!reset` and disables pulling. Use Compose with
`!reset` support. Run `bash scripts/test-release-compose.sh` on a test host
to check compatibility before maintenance. It uses disposable local images.
Keep the host's verified ID in the deployment record. If starting a new
shell or reverting to an older bundle, repeat verification before use.
Do not substitute the builder's ID or a tag. Retagging a local image must
not change the selected bytes.

On a provisioned host, drain activity and stop the app without removing
its container. [Back up and verify](GROUP-RECOVERY.md#take-a-snapshot-with-compose)
the current database before replacement, even if group creation is now
disabled. The server can still open it to load blocks. Record the exact
volume name, image ID, history limit and snapshot digest together.
Lowering the history limit can prune messages at startup.
If the running release predates groups, there is no data volume or
database to back up. Follow the
[first upgrade](#first-upgrade-from-a-release-without-groups) instead.

Export `CLARITY_GROUPS_VOLUME` with the existing volume name from the
deployment record. After recovery use the **restored** volume. The release
override treats it as external and cannot create an empty replacement.
The guard below checks both the existing container and the next resolved
mount. Both must use `/data/groups.sqlite3`. Stop on a mismatch.
For an intentional change of volume or a host
without a prior app container follow [isolated recovery](GROUP-RECOVERY.md)
first. Keep the volume selection with the deployment configuration.

The guard also rejects a lower `GROUPS_HISTORY_LIMIT` during upgrade or
rollback. Restore the previous limit if the change was accidental. For
deliberate pruning, verify the snapshot first, then prefix only the
`bash scripts/check-release-volume.sh` command below with
`CLARITY_CONFIRM_HISTORY_REDUCTION=3000:1000`, substituting the exact
current and proposed limits. Keep this confirmation out of the saved
environment. Raising the limit later cannot recover pruned history.
It also stops at a `GROUPS_MEDIA_MB` that is not a number from 0 to 16384,
because the new server would not start with it. A lower one removes nothing.

```bash
stack=(--env-file .env -f deploy/compose.yaml -f deploy/release.yaml)
[[ ${CLARITY_IMAGE:-} =~ ^sha256:[0-9a-f]{64}$ ]] &&
  bash scripts/check-release-volume.sh "${stack[@]}" &&
  docker compose "${stack[@]}" up -d --no-build --no-deps app &&
  curl --fail --retry 8 --retry-delay 2 "https://$APP_DOMAIN/readyz"
```

For a monitored host, replace the command above with the following command for both upgrades and rollback. A [first upgrade](#first-upgrade-from-a-release-without-groups) adds the same `--adopt` arguments here. The monitoring containers share the app network namespace and must be recreated with it.

```bash
stack=(--env-file .env -f deploy/compose.yaml -f deploy/monitoring.yaml -f deploy/release.yaml)
[[ ${CLARITY_IMAGE:-} =~ ^sha256:[0-9a-f]{64}$ ]] &&
  bash scripts/check-release-volume.sh "${stack[@]}" &&
  docker compose "${stack[@]}" up -d --no-build --force-recreate app prometheus grafana &&
  curl --fail --retry 8 --retry-delay 2 "https://$APP_DOMAIN/readyz"
```

Check a real join and video delivery. Restarting discards in-memory rooms.
For rollback verify and load the archived bundle with compatible settings.
Reuse the current volume only if the previous server supports its schema
and retention. An older server rejects newer schemas. Otherwise keep
access closed, preserve the current volume and follow isolated recovery
with the pre-upgrade snapshot. Account for lost writes and reconcile
permissions, bans and revocations before reopening.

### First upgrade from a release without groups

A release from before groups has no `/data` mount and no
`GROUPS_DB_PATH`, so there is nothing to compare or back up. Create an
empty volume once and record its name in the deployment record. Add
`--adopt` to the guard for this upgrade only:

```bash
export CLARITY_GROUPS_VOLUME=clarity-groups
docker volume create "$CLARITY_GROUPS_VOLUME"
stack=(--env-file .env -f deploy/compose.yaml -f deploy/release.yaml)
[[ ${CLARITY_IMAGE:-} =~ ^sha256:[0-9a-f]{64}$ ]] &&
  bash scripts/check-release-volume.sh --adopt "$CLARITY_GROUPS_VOLUME" "${stack[@]}" &&
  docker compose "${stack[@]}" up -d --no-build --no-deps app &&
  curl --fail --retry 8 --retry-delay 2 "https://$APP_DOMAIN/readyz"
```

The guard refuses if the existing app already has a data mount or
database path, if this Compose project has another `groups_data` volume,
or if the chosen volume holds any files. Those hosts have group data to
preserve. Later upgrades take a backup and use the guard without
`--adopt`. Rolling back to a release from before groups leaves the volume
in place. To move forward again, snapshot that volume and follow
[isolated recovery](GROUP-RECOVERY.md).

### Preserving and restoring group voice

The signed Clarity bundle excludes LiveKit. On a trusted Linux amd64
builder, archive the [voice relay](DEPLOYMENT.md#optional-group-voice)
before maintenance. Choose a fresh path on a private filesystem with
hard links. To preserve a running relay for rollback, use the running
voice container's `docker inspect --format '{{.Image}}'` value as
`voice_id` in place of the build step.

```bash
voice_archive=/path/to/new/voice.tar.gz
voice_id=$(bash scripts/build-voice-image.sh) &&
  bash scripts/voice-archive.sh save "$voice_id" "$voice_archive"
```

Store the printed line (archive SHA-256, builder image ID and unique
archive tag) in the protected deployment record with the corresponding
Clarity commit and configuration. Preserve the archive off-host. The
record must come from a trusted source independent of the archive. Anyone
able to replace both can supply a different relay.

On deployment or rollback, set `voice_archive` to the retrieved file and
`voice_record` to the entire matching line. Allow room for a temporary
copy. Load verifies its checksum before Docker import, checks the image
and layers, and returns the local image ID. No upstream download is needed.

```bash
unset CLARITY_VOICE_IMAGE
relay_id=$(bash scripts/voice-archive.sh load "$voice_archive" "$voice_record") &&
  export CLARITY_VOICE_IMAGE="$relay_id"
```

Stop on any failure. With both verified IDs exported, include
`-f deploy/voice.yaml` before `-f deploy/release.yaml` and
`-f deploy/release-voice.yaml` after it on every release command.
After draining, stop voice before replacing the app. Use the monitored
command with `--force-recreate app voice prometheus grafana`, omitting
the monitoring file and last two services on an unmonitored host. This
rejoins the new app network namespace. Repeat on rollback with compatible
versions and credentials. Verify `--probe-voice` and media after startup.

### Operator webhook

For the [operator webhook](MONITORING.md#optional-operator-webhook),
include `-f deploy/alerting.yaml` after the monitoring file and add
`alertmanager` to the services recreated with the app. Preserve the
receiver secret and notification volume on rollback. If the previous
release predates the overlay, disable delivery as documented before
switching back.

## Rehearsal on Linux amd64

Build the desktop with Cargo's standard release profile and keep debug assertions off. The GUI ignores screenshot, scene, demo identity, automatic viewer join and synthetic presenter environment variables in this profile. Use the debug build and a disposable `CLARITY_CONFIG_DIR` for screenshot fixtures. The CLI's explicit synthetic media options remain available for interoperability testing. Review [desktop identity migration](IDENTITY.md) before testing an upgrade or downgrade.

Start on a clean checkout with an empty target/candidate directory. Use Ubuntu 24.04, the native packages listed in the workflow, Rust 1.96.0, Docker with BuildKit and OCI-compatible `docker save`, Python 3, OpenSSL, Bash and GNU tar, gzip and coreutils. Run `bash scripts/release.sh image`, `bash scripts/release.sh save`, then `bash scripts/release.sh package`. Stop on any failure. The save step validates the OCI archive against the builder's image ID and layers before handing it to packaging. The server container runs with temporary credentials and no published ports during smoke tests. The Linux archive includes the CLI and GUI and requires system GStreamer and desktop libraries. Rehearsal does not run hosted validation or advisory checks.

Dependency maintenance uses weekly [Dependabot updates](../.github/dependabot.yml) for Cargo, pnpm, Dockerfile base images and GitHub Actions. Review Compose service versions and external native installers during release preparation.
