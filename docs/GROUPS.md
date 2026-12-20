# Private groups

Groups are optional. They currently organize people and named channels.
Text and voice are channel types only. For a live share and its temporary
chat, use the existing guest room flow. A guest link grants no group access.

## First group

1. Create an identity and open **Groups → Server setup** in the browser,
   or [copy the desktop public key](NATIVE-GROUPS.md). Keep this profile.
   Losing the key can strand a group. Transfer ownership before replacing it.
2. Set `GROUPS_CREATOR_KEY` in the host's private environment file to the
   standard Base64 encoding of that 32-byte Ed25519 **public** key.
   Leave it empty to disable the endpoint. This setting controls creation
   only. Changing it never transfers ownership of existing groups.
3. Compose mounts `groups_data` at `/data` and sets `GROUPS_DB_PATH` to
   `/data/groups.sqlite3`. For a standalone server, set this variable to a
   file on a local disk in a private writable directory. Keep WAL and the
   database together. Run a single application instance. A startup error
   opening the configured store or a newer schema prevents readiness.
4. Recreate the app, reconnect, create a group, then create an invitation.
   Send its code privately to one friend. Anyone with that code can claim it
   once before expiry. The short invitation ID identifies the row to revoke.
   A new group starts with **general** (text) and **Lounge** (voice).
5. The friend opens Groups, pastes the invitation code and selects Join.
   Refresh to see the updated membership. Browser views refresh every 30
   seconds. Desktop refresh is manual. After a timeout refresh before retrying
   a change. A lost response can follow a committed write.

## Permissions

| Action | Member | Moderator | Owner |
| --- | --- | --- | --- |
| See own groups, channels, members and roles | Yes | Yes | Yes |
| Leave | Yes | Yes | Transfer or delete first |
| Manage channels and invitations, see bans, unban | No | Yes | Yes |
| Kick or ban ordinary members | No | Yes | Yes |
| Kick or ban moderators, change roles | No | No | Yes |
| Rename or delete a group, transfer ownership | No | No | Yes |

A kick allows a new invitation. A ban excludes that identity until unbanned.
A new key is a new identity and still requires an invitation. Unbanning
does not restore membership. Transferring ownership makes the former owner
a member. Existing invitations from someone leaving or losing management
rights are invalidated. Revoking an invitation does not remove its redeemer.

Group requests use a separate WebSocket at `/api/v1/groups`. The server
issues a random challenge and verifies a host-bound Ed25519 signature with
the `groups` context. It pins full public keys while memberships or bans
exist. Each transaction checks the current permissions before returning a
snapshot. A removed user may retain an old view but gets no further access.
There is no background stream of group events. Socket budgets are shared
with presence, so a browser on Groups can occupy two presence slots.

The operator can read names, membership, public keys, roles, channels,
invitation IDs, expiry times, invitation digests and bans. SQLite is not
encrypted by the app. Protect the disk and backups. The service does not
store signing keys or raw invitation codes. Browser and desktop identities
are independent until device linking is available.

## Limits and recovery

The database worker has 64 queue slots and a two-second busy timeout.
Requests are limited to 4 KiB and share the configured per-IP group command
budget (`SIGNAL_RATE_LIMIT` per minute). The store allows 128 groups, 16
memberships per identity, and per group 32 members, 32 channels, 32 active
invitations and 128 bans. Names allow 1–48 trimmed characters. Invitations
last 60 seconds to seven days.

Before upgrades, drain and stop the app. Back up the entire named volume
including any SQLite sidecars, preserving ownership (UID/GID 10001 in
Compose). Encrypt the backup and keep it separate from the host. Never
copy only the main database while the service is writing. Never remove
the volume during routine deployment. To roll back, stop the app, retain
the current volume for recovery and restore a compatible snapshot into a
fresh volume with the previous app version. Test privately before reopening
access. A restore may undo bans and re-enable spent invitations. Reconcile
membership and revoke outstanding invitations before allowing traffic.
A tested operator restore drill remains a release gate.
