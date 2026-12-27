# Desktop identity storage

Clarity keeps a local identity in `identity.json`. The friend code is derived from the public key. The application proves ownership by signing server challenges. It never uploads the private key.

The store uses `CLARITY_CONFIG_DIR` when defined, then `$XDG_CONFIG_HOME/clarity`, then `%LOCALAPPDATA%\Clarity` on Windows, otherwise `$HOME/.config/clarity`. Choose a private local directory with access limited to the device user. Keep it out of shared folders and support bundles.

## Display name

The display name in this file leaves the device. A room receives it while you
are in it. Friends see it, and so does anyone you send a friend request to.
The server passes it on and keeps it in memory only. Their devices save it
with your contact, so that you have a name while you are away. If you use
groups, the server also stores it in its database and shows it to the people
in your groups and direct messages, and to whoever has an invitation from you.
They have to see who is talking or inviting them. The server operator can read
it there and in backups.

To clear it, empty **Display name** in Settings while you are in a group.
Backups can keep an old name until they expire. See
[names in groups](GROUPS.md#names) for linked devices, limits and what other
people see.

The names you give your contacts stay here. The name of this device, which is
"Windows computer" or "Linux computer" until you choose one, leaves it
only when you [link it with a code](GROUPS.md#link-or-revoke-a-device). The
server keeps it as long as the device has access, and shows it only to the
device that manages your account. The operator can read it. A browser that you
gave no name says what it is instead, such as "Pixel 9, Chrome".

The browser keeps the same two names in its local storage and shares the
display name in the same way, with one exception: a room that you open with a
link learns it only when you enter it there, unless a friend hosts that room.
Your friends and the requests that you ignored are there too. All tabs of a
browser share them, so a change in one tab shows in the others. A browser that
blocks site data keeps nothing. It has no identity, so only rooms work there.

Each groups account has its own channel choices and voice levels on this
device. The desktop settings file and the browser's local storage keep group
and channel IDs, the channel kind, and the friend codes and percentages of
people whose volume you adjusted. These choices stay local. Leaving a group
keeps its choice for a later visit. Setting someone's volume back to 100%
removes their saved level.

## Multiple processes

Several processes can open the same desktop profile. Each store remembers
the public key it last read or saved. Before creating, replacing or deleting
an identity, Clarity takes an exclusive operation lock and compares the
current key with that saved value. A stale process cannot undo another
process's rotation by renaming the old identity. A busy lock means retry
after the other operation finishes. A changed key means reopen Clarity to
load the new identity. Edits to names with the same public key still use
the last successful write.

Linux takes a shared directory lock for reads and an exclusive one for
updates, including migration. Windows uses an empty `identity.lock` file
for updates and legacy migration. Leave this file in place. The lock is
released when the operation ends, including on process exit. Normal
Windows reads of protected profiles require no write access. Only clients
using this locking convention coordinate their updates. Keep older versions
closed during upgrades.

## Windows

The desktop app uses [Windows Data Protection API](https://learn.microsoft.com/en-us/windows/win32/api/dpapi/nf-dpapi-cryptprotectdata) in current-user mode. The JSON field `dpapi_current_user_v1` contains the protected identity, including both names and the private key. Account and profile access are normally required on the original computer. Processes running as that user may also access the identity. Contacts and settings remain separate JSON files. The CLI does not open this desktop profile.

Opening a legacy profile reads and validates the original identity, protects it and atomically replaces the original file. The friend code stays the same. Use one Clarity process during upgrade. Keep older versions closed afterward because they cannot read the protected file. Any old backups or copies of the original plaintext file remain sensitive. Retain only approved, encrypted backups.

If Windows [cannot unlock the data](https://learn.microsoft.com/en-us/windows/win32/api/dpapi/nf-dpapi-cryptunprotectdata), the profile cannot be opened. Check the signed-in account, profile availability, directory permissions and disk space. Preserve the file while investigating. Replacing or deleting it and creating a new identity changes the friend code and requires contacts to add the new code. There is no server copy for recovery.

## Unix

Clarity creates temporary files in the destination directory with owner-only permissions, flushes their contents and atomically replaces the destination. For headless systems and compatibility the default file format contains the base64-encoded private key. Protect the account and use disk encryption.

### Optional Linux Secret Service

To store the private key in the desktop login keyring, install [secret-tool](https://manpages.debian.org/testing/libsecret-tools/secret-tool.1.en.html) from libsecret-tools and GNU coreutils at their standard /usr/bin paths. Use a private local config directory supporting advisory locks, a running session D-Bus and an unlocked default Secret Service collection. Close other clients and start Clarity with `CLARITY_IDENTITY_STORAGE=secret-service`. Keep the original login profile available. New identities and migration require the service to store and read back a fresh entry before the identity file is replaced. The secret goes through a pipe. The file retains the random entry reference, public key, profile names and creation time.

Once migrated, Clarity always requires the referenced keyring entry, including when the variable is unset or set to `file`. A missing helper, locked keyring, timeout or mismatched public key causes an error. Restore the original account, keyring and file together. A file backup alone cannot restore a protected identity, and older versions cannot read it. Keep backups of earlier plaintext files private. Key rotation commits a new reference before trying to remove the old entry. Interrupted operations or cleanup errors may leave an unused item labelled Clarity Share identity. Do not remove items without matching them to the relevant profile. Keyring protection cannot exclude software running with access to the same unlocked collection.

The Linux release check runs a dedicated test on an ephemeral runner with a disposable home, D-Bus session and login keyring. Normal tests use a simulated service and never contact the desktop keyring.

## Verification

Run `cargo test --locked -p clarity-identity -p clarity-dpapi`. The tests create disposable identities and temporary directories. On Windows they exercise legacy migration, protected reopen and malformed ciphertext. On Unix they check file permissions. Both platforms test failed replacement and preservation of the previous identity. To validate cross-account behavior on Windows, use two disposable local accounts and a test profile, copy only the protected test file to the second account's isolated profile, and confirm that opening fails without changing the file.
