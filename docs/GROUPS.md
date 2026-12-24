# Private groups

Groups are optional. They support retained text channels and experimental
group voice. For a live share and its temporary
chat, use the existing guest room flow. A guest link grants no group access.

## First group

1. Create an identity and open **Groups → Server setup** in the browser,
   or [copy the desktop public key](NATIVE-GROUPS.md). Keep this profile.
   Set up recovery after joining. Without it, losing a key can strand a group.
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
   Refresh to see the updated membership. Browser and desktop views also
   refresh every 30 seconds while open. After a timeout refresh before retrying
   a change. A lost response can follow a committed write.

## Link or revoke a device

Use **Groups → Linked devices** on each device. First verify the entire
second device public key on the device itself, then authorize that key
from the primary account. On the second device, enter the primary public
key and select **Use linked identity**. The browser remembers this choice
for this local signer and site. [Desktop instructions](NATIVE-GROUPS.md)
cover desktop selection and review.

Each account with a membership may authorize up to eight keys. They can
read and send direct messages and exercise **all group roles**, including deleting a group and transferring
ownership. Only the primary can administer devices. Group creation requires
the configured creator acting directly. Signing keys stay local. Contacts,
presence and guest room identity remain separate.

Review devices on the primary and revoke a lost key. The server checks each
request, including on an existing connection. Revocation cancels unclaimed
invitations issued through that grant. It cannot undo previous role changes,
ownership transfers or independent memberships. Audit those separately.
A group ban covers both the acting account and the signing key in that
group. Losing the final membership clears all device grants. Active DMs and your
read-only archives count as memberships, even when hidden by a block. Keep the
primary secure. A linked device cannot recover its signing key.

## Recover a group identity

On the primary, open **Account recovery → Create recovery code**. Save
the original group account public key and the one-time code offline.
Keep the code out of chats and screenshots. Clear clipboard history and
hide the code. Anyone holding it can take over the account. Issuing a
new code invalidates the previous one. The store keeps only a digest.

On the replacement device, open its own Groups view, enter the code
under **Account recovery** and confirm **Recover groups**. The server
atomically consumes the code, retires the old controller, removes all
linked devices and cancels unclaimed invitations from this account.
Memberships, roles, bans and the group account identifier stay intact.
Verify the group list, generate another code and reauthorize devices.
If the reply is lost, use the original public key under **Linked devices**
on the replacement device and select the previously recovered account
option. See [desktop recovery](NATIVE-GROUPS.md#recover-a-group-account).

Recovery is scoped to this server's group account. It cannot restore a
signing key, guest identity, presence or local contacts. Audit any other
accounts the lost key could access. For a lost server creator key, immediately
rotate `GROUPS_CREATOR_KEY` and restart the app. Removing the last membership
and ban deletes the account pin and its replacement record once no outgoing
block or retained message still needs that pin. A lost key still
configured for creation could then create new groups. Leaving the last
group invalidates the recovery code. Without a valid code or the primary
key, access to the account cannot be recovered through this flow.

After a server restore, the [service recovery procedure](GROUP-RECOVERY.md)
invalidates pending invitations and recovery codes across all groups.
Confirm your linked devices and create a new recovery code from your
trusted primary. Ask a group manager for a fresh invitation if needed.

## Online roster

**Show me online from this device** is off by default. Enable it separately
for each group and signing device. Members can then see the selected group
identity online whenever this device has a live Clarity presence connection,
even after leaving the Groups screen. Each device makes its own choice.
Switching the displayed account does not withdraw earlier consent. Turn
off the setting before switching if needed.

Online means at least one authorized, opted-in device is connected. A hidden
member and an offline member look the same. There are no last-seen
timestamps. Blocking hides status both ways. Revoking a
device, recovering an account or removing a membership clears the affected
consents. The server stores consent and discards live status on restart.

**Also show my voice channel to group members** is a separate choice
available after enabling online status. It starts off, including on
devices that previously shared online status. It lets members see
your account under the voice channel while this device has claimed a
voice seat. The seat counts as a live connection even if the separate
presence socket is down. It can include a caller still connecting audio.
The list can omit other callers. Joining a channel reveals participants
to each other regardless of this setting. No voice location is stored
in SQLite. Turning off online status also clears voice visibility.

While connected, your channel lists everyone in the call, including
people who keep their activity private outside it. **Muted** includes
listen-only participants. **Mic on** indicates an open microphone and
**Speaking** marks detected speech. These labels describe the sender.
Your personal playback volume and mute controls remain separate. Leaving
returns you to the group-wide list. No speech updates go over Groups.

Open **Private groups** on desktop or **Groups** in a wide browser window
to see conversations, groups and channels in the sidebar. Narrow browsers
keep the controls on the Groups page. Expand **Online** to see visible members.
Selecting an active DM or text channel opens its history. Selecting it
again in the sidebar keeps your draft. Switching conversations clears it.
Requests and archives link to their controls. Selecting a voice channel
scrolls to its controls without joining. Only the joined roster shows
speech, mute and screen sharing or pause status.

While Groups is open, current clients request live updates on the authenticated
socket with `?watch=roster&archives=1`. The server batches activity once per second and
checks membership and visibility again before sending a changed list.
An update uses a snapshot with request ID zero. Ordinary requests start at
one. Clients that omit the watch option receive only solicited replies.

Both clients also refresh every 30 seconds to cover older servers and missed
updates. Select **Refresh** to check immediately. Desktop updates apply
only to ordinary lists, so they cannot dismiss invitations or recovery codes.

## Direct messages

Under **Groups**, choose **Request DM** by a member of a shared group.
Check their friend code first. The other person sees the requesting
account's code and can accept or decline. The sender can cancel. Requests
carry no message text and grant no access to history. Leaving the source
group or revoking the issuing device cancels a pending request. So does
blocking the person you asked. Recovery cancels requests sent by the old
controller. A request to someone who blocks you, before or after you send
it, stays pending without an answer. They do not see it unless they remove
the block while it is still pending.

After acceptance, choose **Open DM**. Both accounts and their authorized
devices can use the same history, unread counts, editing and deletion as
[text channels](#text-channels). This conversation has no group owner
controls, invites, voice channel or online status. It survives removal
from the original group, including a group ban or group deletion. Group
administrators and other members cannot see the request or conversation.
The server operator can read the pair, device and message data. Protect
the database and backups as you would for channel messages.

**Block** hides the conversation and denies reads and writes in both
directions. Blocking a specific signing device restricts that identity.
Unblocking may reveal retained history again. A block does not delete
history or revoke your device grants. You can still review and revoke
devices even if all your conversations are hidden.

**End DM** requires confirmation. It removes the conversation from your
account and all its devices. You lose access to the retained messages,
including your own. The other account keeps a read-only archive, even
if you leave your last shared group. Either account can request a new DM
from a shared group. It requires fresh acceptance and starts empty.
A block hides both active conversations and archives. Ending a DM is
separate from blocking someone.

Choose **Open archive** to read older messages. Archives have no unread
counts or notification settings. Only the remaining account and its
authorized devices can open or erase the archive. **Erase archive** asks
for confirmation before deleting its remaining live history. Backups and
copies on other devices may still exist. The per-channel retention limit
continues to apply. An archive receives no new posts, so it can remain
indefinitely unless erased or the retention limit is lowered. Ending or
erasing your last membership revokes linked devices and recovery codes.

## Text channels

Choose **Open chat** beside a text channel. Desktop users select **#**
followed by the channel name. Each message can contain up to 3,072 UTF-8
bytes, including line breaks and tabs. Content is plain text. The server
assigns the author from the authenticated account and timestamps each
message in UTC. Current members can read retained messages, including
ones posted before they joined. Leaving, removal, a ban or device revocation
ends access on the next request. Previously delivered copies may remain
on other devices. Removing a member does not erase their messages.

Either person's block hides messages in both directions. Reads check
the selected accounts and the signing identities on both sides. A shared
channel stays writable for everyone with membership. Other members can
still see those posts. Unblocking can make retained messages visible
again. On the latest page, browser and desktop clients use unread
changes in the roster to fetch new messages without clearing drafts.
An update that reveals a new block in the open group closes the view
and discards the draft. The browser also ignores replies already in
flight for that conversation. Open it again to fetch current history.
The currently displayed page also refreshes about every five seconds.
Another member's block may take that long to affect your view. A hidden
browser tab or a busy connection can delay a refresh.

If the browser cannot refresh the current page because the service is
temporarily unavailable or rate limiting requests, it hides the messages
and keeps your unsent text in memory. You can keep typing. **Retry history**
reloads that page and enables sending once access is confirmed. It never
sends the draft. Reselect any attachment. Closing the chat, disconnecting
or losing access clears the unsent text.

In browser or desktop chat, choose **Attach file**, check the selected name and
choose **Send file**. The attachment gets its own message. Your text
draft is separate. PNG, JPEG and plain text are supported up to 4 MiB.
Choose **Preview image** to fetch a thumbnail or **Download** to save
the original. Each account can run two transfers at a time. A transfer
that stalls for 15 seconds ends. Previews disappear when you hide them, leave the page or
refresh away a deleted or expired attachment. A saved copy remains on
your device. Archives permit reads only.

Closing chat discards a pending selection. Cancel stops waiting for an
upload but cannot undo bytes already sent. If delivery is uncertain,
check history. **Retry upload** reuses the same send ID while the file
is selected. Choosing the file again creates a new ID. As with text
messages, a retry after pruning or restoring an old backup may create
a new post.

Choose **React** on a message to like it, send love, laugh, celebrate or
express surprise. Each account gets one reaction per message, shared
across linked devices. Choosing a different reaction replaces the first.
Choose your current reaction again to remove it. Browsing another page
or searching keeps those counts visible. Other readers see changes on
the next history refresh. Reactions do not create mentions or unread posts.

Counts are personal to each reader. The server excludes reactions hidden
by blocks between accounts or signing devices in either direction. Clients
receive totals and an indication of your own choice. In a small group,
people may still infer who reacted. The server stores the reacting account
and signing device. Editing or deleting a post clears its reactions, as do
retention limits. Leaving a group removes your reactions. Ending a DM
removes the departing person's reactions from the other person's archive.

Choose **Reply** on a visible message in a writable conversation. Type
your response and send it. **Cancel reply** keeps your draft. If the
selected revision leaves the page, cancel or select a visible original
before sending. Replying alone does not send a mention.

Readers see the original author's code and up to 120 characters of the
original message with whitespace collapsed. This preview is computed
from current history. Editing, deleting or pruning the original, or a
block that hides it, replaces the preview with **Original message
unavailable** on refresh. Replies remain independent messages. Search
matches their own text. Anything a person manually quotes in the reply
body remains until they edit or delete it or retention removes it.

**Search messages** finds a literal word or phrase in the open text channel,
DM or read-only archive. Search uses the server's retained history and the
same membership, device and two-way block checks as ordinary reads.
Choose **Older messages** for more matches or **Latest messages** to clear
the filter. Browsing results leaves unread counts alone. Sending, editing
or deleting a post returns to the latest page.

Use up to 128 characters. ASCII letters ignore case. Other characters
match exactly, including percent signs and underscores. The signed-in
session sends the phrase to the server without putting it in the URL.
SQLite scans at most the channel retention limit (10,000 posts maximum)
without keeping a second copy of message text. A refresh checks current
visibility and content again. It cannot recall copies a reader already saw.

**Older messages** pages backwards in batches of up to 30 visible messages.
**Latest messages** returns to the newest page. If the message
a page starts from has been deleted or pruned, choose **Retry history** to
load the newest page. The draft stays. After the SQLite transaction commits, the sender gets
an acknowledgement with its random send ID. A retry with the same ID,
account, channel, content and reply target returns the latest page without inserting a
second copy while the original is retained. Changed content with that ID
is rejected. Retry is manual. Pruning removes the send ID with the body.
A new reply always requires the exact visible target revision. If the
send ID is gone, retry can create a new post with a new message ID
and timestamp, and readers can see it as unread again. The same applies
if a restore lost the original. Check history before resending if the
channel has turned over or a backup was restored. Drafts and unconfirmed
sends are in memory only. Closing the view or changing account can discard
them.

**Edit message** changes the text of your own post. **Delete message**
asks for confirmation and removes the post from channel history for
everyone. Group owners cannot rewrite or delete someone else's post.
An authorized linked device can change posts by its selected account.
Saving or deleting returns you to the latest page. Edits preserve the
original ID, author, time and order, and do not reset anyone's read
position. Block checks cover both the original and most recent signing
devices. Clients fetch changes on the next page refresh.

If another device has already changed a message, refresh and review the
new version before trying again. After a connection loss, check history
before repeating a change. The server rejects attempts to reuse the
original send ID after a change while it still retains the record.

Unread badges count visible, retained posts by other accounts, up to **99+**.
Opening an older page leaves the count alone. A focused chat at the bottom
of the latest page with unread posts automatically marks through its last
displayed message. Bring the bottom of the final post into view,
including any file controls, open preview and reactions. You can leave
attachments unopened. **Mark read** also covers
earlier pages. A post arriving
after that message stays unread. Linked devices share one position for
the selected account. Each device's blocks still affect which posts it
counts. Other members receive no read receipts. The server operator can
see stored positions. Leaving clears your position. Joining starts at the
current end of the channel, with earlier history available to browse.

The server operator can read message content, account and signing codes,
timestamps and send IDs. The application does not encrypt SQLite or provide
end-to-end encryption for these messages. Deleting a channel or group
deletes its history. Individual deletion overwrites the live body and
hides the row. Metadata including sender, signing codes, timestamp, revision
and send ID still counts toward retention until the row ages out. Edits
replace the previous body without keeping a version history. Neither
operation guarantees erasure from disk, WAL, devices or previous backups. Set an
encrypted backup expiry policy separately. Restoring an older copy can
resurrect deleted content. Guest room chat stays ephemeral and separate.

## Mentions and notifications

Choose **Mention** in a channel or direct message to insert someone's
full friend code. You can also type it, for example `@clr-ABCD-EFGH`.
Use a space before and after the code. Case does not matter. A local
contact name helps you select a person and stays on this device. The code
in the message is visible to everyone who can read it. There is no mass
mention. Mentioning someone never grants access to a conversation.

Each conversation has a **Notifications** setting shared across the
selected account's devices. **All messages** lists the conversation in
Groups whenever it has visible unread posts. **Mentions only** lists it
when at least one of those posts mentions you. **Muted** leaves it out.
All modes keep unread and mention badges and highlight posts mentioning
you. The in-app summary has one entry per conversation, without message
previews. A refresh replaces the summary. Reading on another device clears
matching activity after synchronization. Desktop users can opt into
[private OS alerts](NATIVE-GROUPS.md#conversation-notifications) on
each device. Browser notifications remain in the app.

Preserve the `X-Clarity-Alerts: 1` header on WebSocket upgrades for
`?watch=roster&archives=1`. It identifies the dedicated read-only desktop
subscription. One server process coordinates one active subscription per
primary account across linked devices. Ordinary chat connections receive
their own updates. Stripping the header restores independent delivery on
every subscribed desktop.

The server resolves mentions on send or edit for other current members.
Repeating a code in a post counts once. Blocked posts do not count.
Editing an already read message does not make it unread. Leaving a group
removes your settings and mention records for that membership. The server
operator can read preferences and mention metadata.

## Personal blocks

Select **Block** beside another member or enter a friend code in Groups.
Either person's block hides friend requests, online status, last seen and
hosted room announcements in both directions. This applies to the selected
account code. Other device identities remain separate. It does not hide
membership, kick anyone or invalidate guest invitations. Existing contacts
and subscriptions stay in place. Removing the last block between two people
allows ordinary presence updates to resume.

Adding a block requires membership in a group, DM or archive. Blocks persist after leaving
the last group and retain the account pin. Review and remove them under
**Review blocks** even after leaving. Up to 64 per account and 8,192 per
server are stored. Keep the same database path when disabling group
management so the server continues to apply existing blocks.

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
the `groups` context. It pins full public keys while memberships, bans, outgoing blocks or retained posts
exist. Each transaction checks the current permissions before returning a
snapshot. A removed user may retain an old view but gets no further access.
Live roster updates never contain message text. Socket budgets are shared
with presence. Desktop chat uses a separate authenticated Groups connection.

The operator can read names, membership, public keys, roles, channels,
invitation IDs, expiry times, invitation digests and bans. SQLite is not
encrypted by the app. Protect the disk and backups. The service does not
store signing keys or raw invitation codes. It stores linked public keys
and associates invitations with the issuing device until removed.

## Limits and recovery

The database worker has 64 queue slots and a two-second busy timeout.
Group command frames are limited to 8 KiB. Each socket is capped at
`SIGNAL_RATE_LIMIT` commands per minute. The combined limit for all group
sockets on one IPv4 address or IPv6 /64 is `GROUP_COMMAND_RATE_LIMIT`.
Unset or empty inherits `SIGNAL_RATE_LIMIT` (default 240). See the
[shared-address workload](CAPACITY.md#shared-address-workload) before
changing it. The store allows 128 groups, 16
memberships per identity, and per group 32 members, 32 channels, 32 active
invitations and 128 bans. Names allow 1–48 trimmed characters. Invitations
last 60 seconds to seven days.

Schema 17 raises the message limit to 3,072 UTF-8 bytes for channels and
DMs. Back up before upgrading and deploy the server before clients.
The migration temporarily copies messages and attachments. Allow extra
disk space for those copies and the SQLite write-ahead log.

Schema 16 keeps a pending DM request when its recipient blocks the sender.

Schema 15 stores attachments and previews in the same SQLite database
as messages. Upgrade the server first after taking a consistent backup.
Restore that backup for rollback. Operators can read files. Protect
backups as private data. Files expire after seven days. Cleanup runs at
startup and once a minute. SQLite can reuse the space without shrinking
the database. Free pages, WAL files, backups and downloaded copies may
retain data after deletion.

The server accepts JPEG, PNG and UTF-8 text files up to 4 MiB. Images
must fit 8,192 pixels per side and 12.5 million pixels total. Previews are
new PNGs up to 384 pixels per side. Use letters, numbers, spaces, hyphens,
parentheses and underscores with one .png, .jpg, .jpeg or .txt extension
and at most 120 UTF-8 bytes. Payloads and previews together are capped
at 32 MiB and 512 files per account, 256 MiB and 4,096 files per server.
Allow extra disk for messages, indexes, SQLite overhead, WAL and backups.

Each transfer uses a fresh authenticated group socket with ?transfer=1
and a three-minute deadline after login. A connection that stalls for 15
seconds ends sooner. Four transfers can run at once, two per account,
with 24 requests per IP per minute. Keep WS_MAX_MESSAGE_BYTES at least
4,096. Binary chunks are 4,096 bytes, except a shorter final remainder.
There is no public file URL. A copied message ID does not grant access.
Treat downloaded originals as untrusted files, including image metadata.

Schema 14 adds reactions. Existing messages start with no reactions.
Back up the database before the upgrade. To roll back, restore the
pre-upgrade backup and matching application version. Older servers do
not advertise reaction support, so the controls stay hidden.

Schema 13 adds the referenced message ID and revision to replies. It
stores no quoted text. Back up the store before upgrading. Upgrade the
server before clients. Older servers reject the new reply field. Restore
the pre-upgrade backup to roll back, losing subsequent changes.

Schema 12 adds DM archives. An account can have 128 active DMs and
archives combined, with at most 64 active. The server allows 2,048
combined, with at most 1,024 active. Ending a conversation releases
both active slots. Only the remaining account keeps a storage slot,
which it can release by erasing the archive. Older clients receive lists without
archives. Upgrade the server first. New clients connected to older servers
may fall back to a periodic refresh until the server supports both options.

Schema 11 adds per-channel notification modes and a mention index. The
default is **All messages**. Earlier posts are not scanned for mentions
on upgrade. Editing a retained post indexes the new body.

Schema 10 adds direct conversations. Each account may have 16 outgoing
and 32 incoming requests and 64 accepted conversations. The server
allows 1,024 requests and 1,024 accepted pairs, separate from ordinary
group limits. The channel retention limit applies to each pair.

Schema 9 enables edits and deletion. Existing messages start at revision
zero. Clients connected to older servers omit the change controls.

Schema 8 adds per-account read positions. Members upgrading from schema 7
start with visible retained posts from others marked unread, preserving
offline backlogs. Back up before upgrading.

Schema 7 adds text channel history. Set `GROUPS_HISTORY_LIMIT` to the
maximum retained messages **per channel** (1 to 10,000, default 1,000).
Lowering the limit permanently prunes older rows when Groups starts.
Each new message also enforces this cap. A count limit does not enforce
a maximum age or a disk quota. Monitor the database, WAL and backup sizes.

Schema 6 adds a per-device voice visibility option to roster consent.
Existing rows migrate with this option off. Older servers reject the newer
schema. For rollback, restore a pre-upgrade backup.

Use the [verified snapshot and restore procedure](GROUP-RECOVERY.md)
for scheduled backups, upgrades and rollback. The server includes
committed WAL data, messages and attachments in one snapshot.

For a cold volume backup, drain and stop the app. Back up the entire named volume
including any SQLite sidecars, preserving ownership (UID/GID 10001 in
Compose). Encrypt the backup and keep it separate from the host. Never
copy only the main database while the service is writing. Never remove
the volume during routine deployment. To roll back, stop the app, retain
the current volume for recovery and restore a compatible snapshot into a
fresh volume with the previous app version. Test privately before reopening
access. A restore may undo bans, device revocations and primary rotations.
It can re-enable spent recovery codes and invitations. Reconcile account
authority and membership, rotate codes and invalidate outstanding invites
before allowing traffic.
A tested operator restore drill remains a release gate.

## Browser voice

Enable the [local voice integration](VOICE-LAB.md#opt-in-clarity-integration)
before using **Join voice**. Joining starts in listen-only mode. Other
participants see your account code even with online status hidden.
Choose **Audio devices** to check the input level locally before speaking.
Supported processing options depend on the browser and hardware.
If a selected microphone or speaker becomes unavailable, reconnect it
or choose another device under **Audio devices**. Choose **System default**
to follow the operating system again. Changing microphones leaves you
muted until you unmute or press the talk key.
When the browser reports a missing selected speaker, Clarity disconnects
both incoming voice and screen audio until that output returns or you
choose another. Losing only the speaker leaves your microphone unchanged.
Mute it if you need privacy. With **System default**, the operating
system decides where audio goes when you unplug a headset.

- Use **Unmute microphone** to speak or enable **Push to talk** and hold
  V outside text fields while the tab has focus. You can also hold the
  talk button by touch, or focus it and hold Space or Enter. Moving
  into a text field releases push-to-talk. If you hold two talk controls,
  releasing either mutes you until a fresh press. A denied microphone
  request still lets you listen. **Deafen** mutes your input and output.
- Adjust each person's volume or use **Mute for me** to silence only
  that participant. A personal block prevents joining the same channel.
- Switching channels starts muted. If an established connection drops,
  Clarity retries for up to one minute. You can keep reading and writing
  messages while Groups itself stays connected. Each retry checks access and
  obtains a new ticket. Rejoining never starts your microphone. Deafen,
  push-to-talk mode, devices, processing options, individual mute and
  volumes stay in memory for this Groups view. Press the talk key again
  or unmute explicitly after recovery.
- **Leave voice** cancels recovery. Leaving Groups ends the call.
  When a roster update removes the group or voice channel or disables
  voice, the browser stops media even if another request is pending.
  If access returns, join again to start a new call.
  A server policy eviction ends automatic retries. Other members can
  continue talking. If a group change was interrupted, check the refreshed
  snapshot before retrying it. Clarity never replays that change.
- **Direct to voice server** means the browser reaches the SFU directly.
  **Voice server via TURN** means an extra relay carries media. Sending
  and receiving can take different paths. The indicator can take a few
  seconds to update.

### Using a phone or tablet

On iPhone or iPad and on Android, open Groups in the browser and
**Join voice** to listen. Choose **Watch** beside a presenter, turn
the phone sideways and tap **Expand screen**. **Back to call** returns
to chat and voice controls. The view uses the same subscription.
If the browser has no screen capture API, you can watch but must
present from a supported browser or desktop app. If **Speakers** is
absent, use the device's audio controls to choose an output.

Use **Hold to talk** or explicitly unmute. Hiding the page cancels a
pending microphone request and releases push to talk. **An already
open manual microphone can keep sending in the background.** Mute or
leave before switching apps if you want privacy. If you deny access,
you can keep listening. Allow microphone access for the site and try
unmuting again to speak.

Keep the call visible when possible. Background audio and capture
during screen lock are unverified on iOS and Android. After returning,
look for **Enable voice playback** or the video's play control if the
browser requires another tap. A recovered connection starts muted.
Select **Watch** again to resume video. If the OS discarded the page
or recovery timed out, reopen Groups and rejoin.

### Share a screen inside a call

Choose **Text** for detail or **Motion** for movement before selecting
**Share screen**. Any participant in the call can watch. The voice server
can access the media. No guest link is created. **Include computer audio**
requests tab or window sound where available. The browser may omit audio.
Microphone mute and deafen leave your outgoing share running. Use **Pause
share** to pause both screen and shared sound, or **Stop sharing** to end
capture. Resume before switching. **Switch source** keeps the current
share live while the picker is open.

Use **Watch** beside a presenter to select up to two screens. Set screen
volume separately from microphone volume. Deafen silences both incoming
mixes. **Pop out** uses browser picture-in-picture where available. Closing
it returns to inline playback. **Stop watching** releases that subscription.
Choose Watch again after the presenter changes sources. Leaving or losing
the call stops sharing and clears selections. Recovery never resumes them.

Each watched screen starts on **Auto**. Choose **Save bandwidth** to
request a lower data rate where the publisher supports one. A browser
sharing HD text can keep the same dimensions and update less often.
Motion and smaller captures use a lower resolution. Auto also
reduces the requested quality when packets are lost. Microphone loss
affects both screens. Video loss affects only that screen. The relay can
lower the delivered quality further. The readout shows received dimensions,
decoded frames per second, incoming video payload rate and packet loss
when available. These measurements stay on your device.

The [desktop client](NATIVE-GROUPS.md#share-a-screen) can share video
with one selected application audio source and receive screens with sound. Switching on desktop stops
the current share before opening the picker. Upgrade older clients before
enabling shares to avoid automatic screen downloads.
- The SFU operator can access the audio. Avoid sharing system audio in
  another tab or application during calls. It may capture other speakers.
