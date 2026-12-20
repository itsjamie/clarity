# Preparing release artifacts

The [Release checks workflow](../.github/workflows/release.yml) builds candidates. It cannot publish a release, push an image, deploy, or access a publisher's signing key. The manual packaging job runs only on main and checks successful main push runs of **CI**, **Windows** and **Browser admission and TURN** for the selected commit. Pull requests, main pushes and a weekly schedule run the advisory and image checks.

## Candidate checklist

1. Set the workspace version in Cargo.toml and update Cargo.lock and the frontend version as appropriate. Merge reviewed changes through the normal checks.
2. Confirm green **CI**, **Windows** and **Browser admission and TURN** runs on that main commit. Review the actual relay, endurance and hardware results separately. A successful artifact build alone does not verify media quality.
3. Dispatch **Release checks** on main. RustSec checks Cargo.lock. The frontend audit rejects high and critical advisories. Trivy checks the exact smoke-tested image for high and critical vulnerabilities. Fix failures and revalidate the new commit. Treat a missing advisory database or registry outage as an incomplete check.
4. Download the **clarity-candidate** artifact with the expected full commit suffix. Ignore the intermediate **scanned-image** artifact. The candidate expires after 14 days. Keep the approved bundle and its manifest with the release record.
5. Compare COMMIT with the approved source and inspect the archive names, IMAGE and IMAGE_ID. Verify the bundle before signing. On the publisher's trusted workstation use a locally available GnuPG signing key and its full fingerprint.

```bash
bundle=/path/to/extracted-candidate
test "$(cat "$bundle/COMMIT")" = "$(git rev-parse HEAD)"
bash scripts/release.sh verify "$bundle"
bash scripts/release.sh sign "$bundle" "$SIGNING_FINGERPRINT"
```

Signing produces a detached SHA256SUMS.asc over the manifest. Keep it beside SHA256SUMS and the exact files listed there. For a signed distribution require that file and verify the signer's fingerprint against the independently established publisher identity. Unsigned candidates only have integrity checks. Use the [Windows release procedure](WINDOWS-RELEASE.md) on the same commit to create and verify a publisher-signed MSIX. Record its SHA-256 using `Get-FileHash -Algorithm SHA256` separately. The Windows CI installer uses the development identity and is for testing only.

## Running the reviewed server image

After release approval, on a Linux amd64 host with the deployment files and environment configured per [deployment](DEPLOYMENT.md), verify the signed bundle, load the image and check its immutable local Docker image ID. The local ID is distinct from a registry manifest digest. Preserve the previous bundle and matching deployment configuration before upgrading.

```bash
test -s "$bundle/SHA256SUMS.asc"
bash scripts/release.sh verify "$bundle"
docker load -i "$(printf '%s' "$bundle"/clarity-server-*.tar.gz)"
export CLARITY_IMAGE="$(cat "$bundle/IMAGE")"
test "$(docker image inspect "$CLARITY_IMAGE" --format '{{.Id}}')" = "$(cat "$bundle/IMAGE_ID")"
```

Create a local Compose override named `deploy/release.local.yaml` with the following content.

```yaml
services:
  app:
    image: ${CLARITY_IMAGE:?Set CLARITY_IMAGE from the verified bundle}
    pull_policy: never
```

On a provisioned host, drain activity first, then use the override to run the verified image.

```bash
docker compose --env-file .env -f deploy/compose.yaml -f deploy/release.local.yaml up -d --no-build --no-deps app
curl --fail "https://$APP_DOMAIN/readyz"
```

For a monitored host, replace the command above with the following command for both upgrades and rollback. The monitoring containers share the app network namespace and must be recreated with it.

```bash
docker compose --env-file .env -f deploy/compose.yaml -f deploy/monitoring.yaml -f deploy/release.local.yaml up -d --no-build --force-recreate app prometheus grafana
```

Check a real join and video delivery. To roll back, repeat the verification, load and deployment with the previous bundle and compatible configuration. Restarting discards in-memory rooms. Rebuilding a tag can change bytes because upstream base images and OS packages move. Rollback should reuse the archived bytes.

## Rehearsal on Linux amd64

Build the desktop with Cargo's standard release profile and keep debug assertions off. The GUI ignores screenshot, scene, demo identity, automatic viewer join and synthetic presenter environment variables in this profile. Use the debug build and a disposable `CLARITY_CONFIG_DIR` for screenshot fixtures. The CLI's explicit synthetic media options remain available for interoperability testing. Review [desktop identity migration](IDENTITY.md) before testing an upgrade or downgrade.

Start on a clean checkout with an empty target/candidate directory. Use Ubuntu 24.04, the native packages listed in the workflow, Rust 1.96.0, Docker with BuildKit, OpenSSL, Bash and GNU tar, gzip and coreutils. Run `bash scripts/release.sh image`, `bash scripts/release.sh save`, then `bash scripts/release.sh package`. The server container runs with temporary credentials and no published ports during smoke tests. The Linux archive includes the CLI and GUI and requires system GStreamer and desktop libraries. Rehearsal does not run hosted validation or advisory checks.

Dependency maintenance uses weekly [Dependabot updates](../.github/dependabot.yml) for Cargo, pnpm, Dockerfile base images and GitHub Actions. Review Compose service versions and external native installers during release preparation.
