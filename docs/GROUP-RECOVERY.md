# Backing up and restoring private groups

The server binary includes four offline commands. They run without a web
server or service credentials. Use the binary from a verified release
that includes these commands and supports the database version.

- `clarity-server --groups-backup SOURCE NEW_FILE` takes one SQLite
  snapshot, including committed WAL frames. Uncommitted changes stay out.
  The source database opens read-only. SQLite may need to create WAL and
  shared-memory sidecars in its directory. Keep the live sidecars together.
- `clarity-server --groups-verify SNAPSHOT SHA256` checks a private,
  immutable snapshot read-only. It checks the digest before opening SQLite
  and rejects simultaneous membership and ban records for the same group
  and identity. From schema 15 it checks that files belong to undeleted
  text posts, validates retained uploads again and expects a small PNG as the
  preview of each picture. It does not compare the two. It accepts cleared
  expiry markers and checks expired bytes still awaiting cleanup. Budget CPU
  and memory for decoding one image at a time.
  From schema 21 it also reads each voice message and video once. All parts
  must be there and fit the name and size, and a still must be a small JPEG.
- `clarity-server --groups-restore SNAPSHOT NEW_FILE SHA256` copies a
  standalone snapshot and checks its SHA-256 against the trusted backup
  record. A copy of a live main file can omit committed transactions.
  Only use output from the backup command. This exact copy retains codes
  that might have been consumed or revoked after the snapshot. Keep it
  isolated for inspection.
- `clarity-server --groups-restore-retire-codes SNAPSHOT NEW_FILE SHA256`
  verifies a private copy including attachment checks, then removes all
  pending group invitations and account recovery codes in one transaction
  before publishing it. Use this mode for service recovery. Its printed
  digest identifies the new file and can differ from the backup digest.
  Keep both digests. The original backup remains unchanged.
- All four check the expected schema, SQLite integrity and foreign
  keys. They print the file's lowercase SHA-256 on success.
  Restore preserves the exact schema version. Normal app startup migrates it.

Run verification separately after backup and before restore. This lets
operators preserve a structurally sound copy even when content is damaged.
If verification fails, keep the copy private, investigate and try an earlier
verified backup before reopening access. Verification cannot detect every
valid-looking substitution or any revocations made after the snapshot.

A snapshot contains group membership, the names people share, grants, bans,
blocks, invitation digests, messages, reactions, reads, attachments,
thumbnails, voice messages and videos. It may include old bytes in free pages. Treat it as
sensitive even after retention cleanup. It can also have parts of a voice
message or video that was still arriving or already deleted. Nobody can read
them through the server, which removes them when it starts from the copy.
Guest rooms, uploads of other files that are under way, live calls, device
identity keys, service configuration and TLS state are separate. See
[deployment](DEPLOYMENT.md) for other files to protect.

## Storage and schedule

Use a private directory on an encrypted local filesystem with hard links.
Only the operator and server UID should have access. Never use a shared
writable directory. Backup and restore stage a sibling file and publish with a
non-overwriting hard link. Use a unique destination each time. No other
process may open the destination or create sidecars during publication.
On Linux the file mode is 0600. On Windows restrict the parent ACL.

As an initial operating policy, schedule daily backups and an extra one
before upgrades or retention changes. Keep seven daily copies and one
pre-upgrade copy for up to 14 days. Communicate that window to members.
Expire remote versions and temporary decrypted copies too. Adjust the
schedule if losing up to one day of messages is unacceptable.
Connect the scheduled job to [backup monitoring](MONITORING.md#scheduled-group-backups)
after verifying the off-host round trip.

Budget for the entire database including unused pages, WAL growth during
the read, one staged copy and any retained copies on that disk. A restore
also needs a fresh volume and space for migrations and indexes. Check
available space and quota on each filesystem. Alert on a failed backup,
a last verified off-host copy older than 26 hours, or less than twice the
current database size free plus the peak WAL and migration allowance.
Test the allowance with real usage. A long backup can hold WAL pages.
If space is tight, drain and stop writes first.

Voice messages and videos can take `GROUPS_MEDIA_MB` (1 GB by default) in the
database, and as much again in every copy of it. Eight copies then need 8 GB.
SQLite uses the space of expired files again but never makes the file
smaller, so a backup stays as large as the database has ever been. A lower
setting only keeps it from growing. With a database of 1 GB, backup,
verification and restore took two to six seconds each on a desktop computer
with an SSD. Expect more on a small host and for the way off it.

## Take a snapshot with Compose

Run as a host operator with Docker access. Use the running app's exact
image if it includes the commands. For the first migration from an older
release, use the verified candidate's image ID as the tool and keep the
previous image for rollback. Check the actual mount and image IDs.
A release from before groups has no `/data` mount, so `test -n "$volume"`
stops here. That host has no group data. Skip the snapshot and follow the
[first upgrade](RELEASING.md#first-upgrade-from-a-release-without-groups).

```sh
set -eu
umask 077
app=clarity-share-app-1
image=$(docker inspect --format '{{.Image}}' "$app")
volume=$(docker inspect --format '{{range .Mounts}}{{if eq .Destination "/data"}}{{.Name}}{{end}}{{end}}' "$app")
test -n "$volume"
docker volume inspect "$volume" >/dev/null
stamp=$(date -u +%Y%m%dT%H%M%SZ)
out="/srv/clarity-backups/$stamp"
install -d -m 0700 -o 10001 -g 10001 "$out"
digest=$(docker run --rm --network none --read-only --cap-drop ALL \
  --mount "type=volume,src=$volume,dst=/data" \
  --mount "type=bind,src=$out,dst=/backup" \
  "$image" --groups-backup /data/groups.sqlite3 /backup/groups.db)
test "${#digest}" -eq 64
printf '%s  groups.db\n' "$digest" > "$out/SHA256SUMS"
(cd "$out" && sha256sum -c SHA256SUMS)
checked=$(docker run --rm --network none --read-only --cap-drop ALL \
  --mount "type=bind,src=$out,dst=/backup,readonly" \
  "$image" --groups-verify /backup/groups.db "$digest")
test "$checked" = "$digest"
```

Keep the digest, UTC time, original image ID, tool image ID, schema
version and history limit in a protected operator record separate from
the snapshot. A checksum stored next to a file cannot authenticate it.
Use your encrypted backup repository to transfer the directory off-host
with authenticated encryption and a recovery key held outside the VPS.
The commands produce plaintext. Confirm retrieval and decryption on a
separate host before counting the backup as successful. Test restoration
monthly. Never print credentials or database rows into CI logs.

## Restore and rehearse an upgrade

1. Drain and stop the app for cutover. Keep the original volume intact.
   Rehearse on a separate host or isolated project with public traffic
   disabled. Recover the verified tool image, previous release image,
   settings and encrypted backup. Decrypt into a dedicated private
   directory readable by UID 10001. Set `out` to that directory,
   `image` to the tool image ID and `digest` to the separately recorded
   checksum. For a clean host, load and verify the matching release
   bundles using [the release guide](RELEASING.md).
2. Confirm account owners still have a trusted primary or replacement
   device. Retiring codes also invalidates unused recovery codes. Someone
   who lost their only controlling key may need a new account and a fresh
   invitation. Verify the retrieved snapshot and restore to a new named volume.
   The runtime image supplies the private
   /data directory owned by 10001. Verify ownership before proceeding
   if using another volume driver.

```sh
set -eu
checked=$(docker run --rm --network none --read-only --cap-drop ALL \
  --mount "type=bind,src=$out,dst=/backup,readonly" \
  "$image" --groups-verify /backup/groups.db "$digest")
test "$checked" = "$digest"
fresh="clarity-restore-$(date -u +%Y%m%dT%H%M%SZ)"
if docker volume inspect "$fresh" >/dev/null 2>&1; then exit 1; fi
docker volume create "$fresh"
restored=$(docker run --rm --network none --read-only --cap-drop ALL \
  --mount "type=volume,src=$fresh,dst=/data" \
  --mount "type=bind,src=$out,dst=/backup,readonly" \
  "$image" --groups-restore-retire-codes /backup/groups.db /data/groups.sqlite3 "$digest")
verified=$(docker run --rm --network none --read-only --cap-drop ALL \
  --mount "type=volume,src=$fresh,dst=/data,readonly" \
  "$image" --groups-verify /data/groups.sqlite3 "$restored")
test "$verified" = "$restored"
```

3. Use Bash in the repository root. Export `CLARITY_IMAGE` with the
   verified release image ID and set `recorded_limit` from the protected
   backup record. Set `GROUPS_HISTORY_LIMIT` in the recovered configuration
   to that value. A lower limit prunes messages on startup. Keep `fresh`
   from the verified restore above. The guard compares the resolved
   configuration to those records. It cannot verify snapshot contents.
   The [recovery override](../deploy/recovery.yaml) disables networking
   and automatic restarts. Use a fresh project and start only the app.

```bash
export CLARITY_GROUPS_VOLUME="$fresh"
offline=(--project-name "$fresh" --env-file .env -f deploy/compose.yaml
         -f deploy/release.yaml -f deploy/recovery.yaml)
bash scripts/check-release-volume.sh --restore "$fresh" "${recorded_limit:?}" "${offline[@]}" &&
  docker compose "${offline[@]}" up -d --no-build --no-deps --wait app &&
  docker compose "${offline[@]}" exec -T app /usr/local/bin/clarity-server --probe /readyz
```

4. After successful offline checks, run
   `docker compose "${offline[@]}" stop app`. Record the project and
   volume names for [future replacements](RELEASING.md). Keep the same
   project name and release override. Remove the recovery override for
   private testing on a network restricted to operators. Run the standard
   replacement guard against the stopped container before starting the
   private service. Confirm readiness, restart,
   then verify membership, moderator rights, DM visibility,
   message search, attachment download and a rejected unauthorized read
   with designated test identities. Check deletion and expiry. A snapshot
   predating a ban, block, revocation or recovery can restore old authority.
   Retiring codes does not change existing controllers, linked devices,
   memberships or bans. A key replaced after the snapshot can control the
   account again. Reconcile changes with the operator's incident record
   and reapply removals **before** opening access. Keep the service private
   if you cannot establish current access. Ask verified account owners to
   issue fresh recovery codes and replace any invitations still needed.
   A restored member can download an old file immediately with its message
   ID, even without a new invitation. For a designated test account removed
   after the backup, repeat the denial checks after reapplying the removal
   and after restarting. Check history, search and a direct file request.
   Use a permitted account to confirm the same file is still available.
5. If migration or validation fails, retain the failed volume for private
   diagnosis. Fix the cause, then retry on another fresh restoration.
   For rollback use the previous verified image and the untouched
   pre-upgrade volume or another restoration of its snapshot. Never edit
   the version number or point an older binary at the upgraded volume.
   Record and communicate any writes lost after the snapshot.

A failed command may leave an unpublished `.clarity-*.partial` after
a crash or a complete file after a directory sync failure. Quarantine
those files, check free space, permissions and sidecars, then retry with
a new name. Never delete live SQLite sidecars to clear an error.

## Reproducible checks

Run `cargo test --locked -p clarity-server` and
`cargo build --locked -p clarity-server`. Use Python 3 with SQLite 3.37
or newer for the CLI rehearsal. On Windows run
`python scripts/test-groups-recovery.py target/debug/clarity-server.exe`.
On Linux run `python3 scripts/test-groups-recovery.py target/debug/clarity-server`.
The drill snapshots synthetic data during an open write, compares an
exact restore byte for byte and checks that a service restore removes
invitation and recovery codes while preserving history and attachments.
Linux additionally checks file permissions and child process file size
limits. On Linux pass
`--docker-image clarity-share:ci` to also run each command with a 64 KiB
private tmpfs destination and retry with 8 MiB. Use a locally built Linux
image matching the tool. Docker must be local and allow bind mounts from
the temporary directory. The drill disables networking and uses the
caller's numeric UID. Only the synthetic source file is mounted read-only.
The Rust tests also
exercise SQLite's page limit, an open write transaction, schema conflict,
migration retry, rollback and access checks. These checks do not verify
the operator's off-host keys or replace an actual release rehearsal.

### Authenticated recovery drill

Run `cargo test --locked -p clarity-server --test presence attachments::recovery`.
The [test](../crates/clarity-server/tests/presence/recovery.rs) signs in
four disposable identities over loopback. It snapshots the live database
with the CLI, bans a second member, shuts down, verifies the snapshot and
restores it to a new file. A ban recorded before the backup still applies.
The later ban only takes effect on the restored server when a moderator
reapplies it. The test checks an existing connection, fresh sign-ins,
file access by message ID and a second restart. A second scenario spends
an invitation and recovery code after backup, rejects both after restore
and exercises newly issued replacements. No production data or
credentials are required.

### Disposable Compose recovery drill

On Linux with Bash, Docker Compose, Python 3, OpenSSL and GnuPG, run
the following from the repository root with a locally built app image.

```sh
bash scripts/test-recovery-compose.sh clarity-share:ci
```

CI runs this against the container build. It migrates synthetic schema 14
data, takes a live schema 21 snapshot with a text attachment, encrypts it
using a disposable passphrase and restores it into a fresh volume. Each
startup checks readiness and the selected mount. A second snapshot checks
history, owner, moderator, ban and file bytes. The isolated app runs with
networking disabled. The script removes its temporary project and volumes.

For a two-version rehearsal, supply a trusted local schema 14 app image
as a second argument. The drill also checks that the older binary rejects
the upgraded volume and starts from the pre-upgrade snapshot on a separate
volume. The current image supplies the snapshot tools throughout.
These checks exercise stored permissions. Repeat authorization checks
with signed-in test accounts before cutover. The temporary passphrase
and local copy do not exercise operator key custody or off-host storage.

### Two-host encrypted recovery drill

Use an authorized Linux test host with batch SSH access and executable
temporary storage under `/var/tmp`. Both systems need Python 3.10+ with
SQLite 3.37+, GnuPG 2.2+ and `gpgconf`. The source needs tar and gzip.
Build the Linux and destination servers from the same checkout. On
Windows with OpenSSH and GnuPG on PATH, substitute the SSH alias and
binary paths in this example.

```powershell
python scripts/test-offhost-recovery.py staging target/x86_64-unknown-linux-gnu/release/clarity-server target/debug/clarity-server.exe
```

The script sends the Linux binary, synthetic fixture, migrations and a
one-time public key to the host. The source snapshots a database with
an open WAL connection, verifies it and encrypts it for the destination.
The destination checks the decrypted bytes and restores to a fresh file,
then checks message and attachment contents, roles, a ban and code retirement.
Both temporary directories are removed on normal exit.

Use only synthetic data. The disposable private key has no passphrase and
the digest travels over the same SSH connection as the encrypted archive.
This tests transfer and portability. Operator recovery still requires
independent backup records, retained keys and actual off-host storage.

### Live writes when disk space runs out

On Linux with local Docker, run the following from the repository root.
The second argument is a local scratch-based image, such as the production
image built by the container job. The test replaces its entry point with
the trusted presence test binary. The runner binds the executable and
its shared libraries read-only and disables external networking.

```sh
set -euo pipefail
test_binary=$(cargo test --locked -p clarity-server --test presence --no-run --message-format=json |
  jq -r 'select(.reason == "compiler-artifact" and .target.name == "presence" and .profile.test) | .executable')
bash scripts/test-group-workload.sh "$test_binary" clarity-share:ci
```

The server and authenticated clients communicate over container loopback.
The fixture requires an empty 8 MiB tmpfs at /clarity-drill. It fills
that mount halfway through an upload, checks that both file and message
writes return Unavailable, releases the padding and verifies prior history.
The clients retry both writes with their original nonces. A fresh server
must see each message once and return the complete attachment. This
measures recovery on one filesystem with healthy storage after cleanup.
It cannot establish behavior after corruption or a failed physical disk.
