# Private groups

Groups are optional. They support retained text channels and experimental
group voice. For a live share and its temporary
chat, use the existing guest room flow. A guest link grants no group access.

## First group

1. Create an identity and copy **Your public key** under
   **Settings → Server and network**. Keep this profile.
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
   It is a link, `https://<your server>/join#<code>`. Send it privately to
   one friend. A desktop app from before these links takes only the code,
   which is what follows the `#`. Anyone who has the link can join once before
   it expires. Until then it shows the name of the group, how many people are in
   it and your [name](#names). Clarity copies the link when it makes one and
   shows it until you leave that page. **Group settings → Invitations** lists
   the open ones by the time they stop working, each with **Revoke**.
   A new group starts with **general** (text) and **Lounge** (voice).
5. The friend opens the link on a phone or a computer, says what to call them,
   and chooses **Join group**. That makes their profile and opens the group. At
   a computer, the page can also hand the link to the desktop app. Someone who
   already uses Clarity is not asked for a name. They can also paste the link or
   its code into **Add a group**, the search, or **Join with a link or code** on
   Home, and see the same invitation there before they join. Everyone sees the
   change within seconds. If a client says that the server never confirmed a
   change, check whether it worked before you repeat it. A lost response can
   follow a committed write.

## Link or revoke a device

On the primary, the device that has your groups, open **Settings → Linked
devices** and choose **Link a device**. It shows one code in three forms: a QR
code, ten characters such as `K7QM4-RTX9P`, and a link,
`https://<your server>/link#<code>`. Scan the QR code with the camera of a
phone and choose **Link this browser**. On another computer, enter the code
under **Settings → Linked devices**, or choose **Link this browser** on the page
that asks for your name when Clarity is new there. A new browser takes
your name from the other device, which says by itself when it is linked.
[Desktop instructions](NATIVE-GROUPS.md) cover desktop selection and review.

A browser remembers whose groups it uses. **Use this device's own groups**, on
the same page, returns to its own. Going back to the others takes a new code.
Going back to an account that this device recovered takes a new recovery code,
so make one before you leave it.

The code lets in one device and lasts ten minutes. Whoever uses it first can
do everything described below, so show it to nobody else. A new code ends the
last one. Recovering the account or restarting the server ends it too. Apps
from before these codes link two devices by their public keys, which still
works.

Each account with a membership may authorize up to eight keys. They can
read and send direct messages and exercise **all group roles**, including deleting a group and transferring
ownership. Only the primary can administer devices. Group creation requires
the configured creator acting directly. Signing keys stay local. Contacts,
presence and guest room identity remain separate.

Review devices on the primary and remove a lost one. The list shows the
friend code of each device and what it calls itself, such as "Pixel 9,
Chrome". The server cuts this to what a [name](#names) may be. A device that
was linked without a code has no name there. The server checks each request,
including on an existing connection. Revocation cancels unclaimed invitations
issued through that grant. It cannot undo previous role changes, ownership
transfers or independent memberships. Audit those separately.
A group ban covers both the acting account and the signing key in that
group. Losing the final membership clears all device grants. Active DMs and your
read-only archives count as memberships, even when hidden by a block. Keep the
primary secure. A linked device cannot recover its signing key.

## Recover a group identity

On the primary, open **Settings → Account recovery** and choose **Make a new
code**. Save the **recovery code**, which works once, and the **account code**,
the public key of the group account, offline. Keep them out of chats and
screenshots. Clear clipboard history and choose **I saved them**, or leave the
page. Both hide the recovery code for good. Anyone holding it can take over
the account. Issuing a new code invalidates the previous one. The store keeps
only a digest.

On the replacement device, enter the code under **Settings → Account
recovery → Recover an account here** and confirm **Recover account**. The server
atomically consumes the code, retires the old controller, removes all
linked devices and cancels this account's unclaimed invitations and its code
for another device.
Memberships, roles, bans and the group account identifier stay intact.
Verify the group list, generate another code and reauthorize devices.
If the reply is lost, enter the account code on the replacement device in place
of the recovery code. The browser asks the server whether this device manages
that account, and shows its devices and recovery code again if it does. See
[desktop recovery](NATIVE-GROUPS.md#recover-a-group-account).

If the old device turns up again, the server refuses its identity for groups.
Choose **Settings → Profile → Replace your identity** there first. That gives it
a new friend code. Then link it like any other device.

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

Joining or creating a group asks **Show when I'm online or in a call**. The
switch starts on, because a group where everybody seems to be away is of no
use, and it stands where the decision is made. The choice belongs to one
group and one signing device. A device linked later starts hidden, and so
does every membership from before this question was asked. While you are
hidden, your own row in the member list says that others see you as offline.

Members can then see the selected group identity online whenever this device
has a live Clarity presence connection, whatever is on screen.
Switching the displayed account does not withdraw earlier consent. Turn
off the setting before switching if needed.

Online means at least one authorized, opted-in device is connected. A hidden
member and an offline member look the same. There are no last-seen
timestamps. Blocking hides status both ways. Revoking a
device, recovering an account or removing a membership clears the affected
consents. The server stores consent and discards live status on restart.

The settings of a group split this in two. **Show which call I'm in** needs
online status and can be turned off alone. It lets members see
your account under the voice channel while this device has claimed a
voice seat. The seat counts as a live connection even if the separate
presence socket is down. It can include a caller still connecting audio.
The list can omit other callers. Joining a channel reveals participants
to each other regardless of this setting. No voice location is stored
in SQLite. Turning off online status also clears voice visibility.

While connected, your channel lists everyone in the call, including
people who keep their activity private outside it. **Muted** includes
listen-only participants. A green ring marks detected speech. On the desktop
**Mic on** indicates an open microphone. These labels describe the sender.
Your personal playback volume and mute controls remain separate. Leaving
returns you to the group-wide list. No speech updates go over Groups.

In the browser, the bar at the left holds **Home** and your groups. Choosing a
group reopens the text or voice channel you last selected in this browser.
If it's gone, the group opens its first text channel or, when there are none,
its first voice channel. Returning to a voice channel shows the call you're
already in or offers **Join call**.
Your direct messages are on Home. While you are elsewhere, Home gets a green
mark when a friend has a room open that you could join. A number for messages and
requests takes its place. **Members** beside a channel shows who is
in a call and who is online. While the server can't be reached, it is one list of
everyone. **Search** (Ctrl+K) finds every channel, group, person, open room and
setting, and before you type it lists where you were last and what is new.
On a phone, Home, Groups, Friends and Settings are tabs. Your groups stand
beside their channels on the Groups tab. Whatever you choose there fills the
screen, and Back returns to the list.
The desktop has [its own layout](NATIVE-GROUPS.md#finding-your-way).
Choosing a voice channel joins its call muted. Only the joined call shows
speech, mute and screen sharing or pause status.
Change whether members see you in the menu of a group or on your own card under
**Members**. **Settings → Privacy** lists it for every group, with one switch
for both.

What you type stays with its conversation while you look elsewhere, and so
does the message you reply to, a chosen file, an unsaved edit and the place
where you were reading. All of it stays in memory, so closing the tab
discards it. The call goes on too, on every page. A room uses your sound and
screen for itself, so Clarity asks before a room ends the call.

While Groups is open, current clients request live updates on the authenticated
socket with `?watch=roster&archives=1`. The server passes a change on at once,
and a rush of changes at most four times a second. It checks membership and
visibility again before sending a changed list.
An update uses a snapshot with request ID zero. Ordinary requests start at
one. Clients that omit the watch option receive only solicited replies.

Both clients also refresh every 30 seconds to cover older servers and missed
updates. The browser also does when you return to its tab. On the desktop a
live update never dismisses a new invitation or recovery code, unless that
invitation is gone.

## Names

Everyone in your groups and direct messages sees the display name from your
device. So do your friends, and anyone you send a friend request or an
invitation to. Clarity shares it the first time your groups load, and again
when you change it. To change it, edit **Display name** in Settings. To clear
it, empty that field. People then see your friend code.

Earlier versions kept the name on the device. If you had one before the update,
Home tells you once that others see it now.

Earlier versions kept the name on the device. If you had one before the update,
Home tells you once that others see it now.

The name you give a contact always wins over the name they chose. Only you
see it, and it stays on your device. Shared names are not verified. Two
people can use the same one, so compare friend codes before you trust a
request.

- An account has one name for all its devices. Any of them can change it. The
  device where you created the account compares names each time Clarity starts
  and shares its own if they differ, so change it there too if you want a name
  from another device to stay. A linked or recovered device shares its display
  name only after you change it on that device.
- A shared name has up to 40 characters. Clarity joins repeated spaces and
  leaves out invisible characters and ones that change the reading order. A
  friend code cannot be a name.
- The server sends a name only to people who can already see that account's
  code, in a member list, a direct message or a DM request. Only owners and
  moderators see the names in a ban list. A block does not hide a name in a
  shared group, because that would reveal the block.
- An invitation that still works shows the name of whoever made it to everyone
  who has the link. It does not show their friend code.
- The server forgets your name once you have no group, DM or archive left.
  Bans, blocks and ended DMs keep the name from the time they were made, so
  people can still tell who it was. Clearing your name removes those copies
  too. Do it before you leave your last group.
- An account keeps its name when you recover it.
- Someone who left a group appears in its messages as **Former member**. A
  friend keeps their name there.
- Your friends' devices save your name, so that you have one while you are
  away. The server keeps this copy in memory only.

A new client on an older server sends no name, and shows contact names or
friend codes. An older client on a new server ignores names.

## Direct messages

Choose a friend with whom you share a group, or **Message** on the card of a
member. On the desktop **Message** also stands beside a friend. Check their
friend code first, because anyone can choose any name. The other person sees the
requesting account's code and [name](#names) and can accept or decline. In the
browser, requests come first on Home, and open as a card with **Decline** and
**Accept**. The sender can cancel. Requests carry no message text and grant no
access to history. Leaving the source group or revoking the issuing
device cancels a pending request. So does blocking the person you asked.
Recovery cancels requests sent by the old controller. A request to someone
who blocks you, before or after you send it, stays pending without an answer.
They do not see it unless they remove the block while it is still pending.

After acceptance the conversation is on Home, where the one with the newest
message comes first. Opening one does not move it. Both accounts and their authorized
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

**End conversation** requires confirmation. It removes the conversation from your
account and all its devices. You lose access to the retained messages,
including your own. The other account keeps a read-only archive, even
if you leave your last shared group. Either account can request a new DM
from a shared group. It requires fresh acceptance and starts empty.
A block hides both active conversations and archives. Ending a DM is
separate from blocking someone.

Choose **Read messages** to read older messages. On the desktop you choose the
conversation in the list for that, or **Show messages** if it was open when it
ended. A note in place of the message box says when the conversation ended.
Archives have no unread counts or notification settings.
Only the remaining account and its
authorized devices can open or erase the archive. Erasing it asks
for confirmation before deleting its remaining live history. Backups and
copies on other devices may still exist. The per-channel retention limit
continues to apply. An archive receives no new posts, so it can remain
indefinitely unless erased or the retention limit is lowered. Ending or
erasing your last membership revokes linked devices and recovery codes.

## Text channels

Choose a text channel to open it. Each message can contain up to 3,072 UTF-8
bytes, including line breaks and tabs. Content is plain text. The server
assigns the author from the authenticated account and timestamps each
message in UTC. Current members can read retained messages, including
ones posted before they joined. Leaving, removal, a ban or device revocation
ends access on the next request. Previously delivered copies may remain
on other devices. Removing a member does not erase their messages.

You can start typing anywhere in a conversation, and the
text goes to the message box. **Add an emoji** opens a panel with every emoji,
to search and to pick from. Hold Shift to pick several. You can also type a
colon and the start of a word, such as `:roc`, and choose from the list. A
whole word between two colons, such as `:rocket:`, becomes its emoji at once.
**Send** appears as soon as there is something to send. If a message is too
long, the line below the box says by how much.
Web addresses become links, and text between backticks shows as code. A link
to a room of the same server becomes **Join room**, and one into a group
**Open invitation**, which shows the group before anybody joins it. Nothing else in a message
is formatted. Choose the name or picture beside a message to see that
person's card.

Either person's block hides messages in both directions. Reads check
the selected accounts and the signing identities on both sides. A shared
channel stays writable for everyone with membership. Other members can
still see those posts. Unblocking can make retained messages visible
again. On the latest page, browser and desktop clients use unread
changes in the roster to fetch new messages without clearing drafts.
In the browser, an update that reveals a new block in the open group closes
the view and discards the draft. It also ignores replies already in flight
for that conversation, and fetches its current history by itself. The desktop
drops the messages it shows, keeps the draft and fetches the history again.
What is on screen also refreshes by itself about once a minute. Another member's
block may take that long to affect your view. A hidden browser tab waits with
that until you look at it, and a busy connection can delay a refresh.

If the browser cannot load messages because the service is temporarily
unavailable or rate limiting requests, it keeps the messages on screen, says
why and offers another try. After a lost connection it reconnects by itself.
Your unsent text stays. A message that did not go out stays in the
conversation with the reason, **Try again** and **Discard**. Losing access
clears the unsent text.

The list of channels carries a number for each text channel. It goes up with
every post, edit, deletion and reaction there that this reader can see, and when
somebody leaves and their reactions go. A page of messages carries the number it
was read at. When a list comes with another one, a client reads the page on
screen again. Live updates bring the number within about a second. If nothing
but the numbers changes, only the first five updates come that fast, and then
one every three seconds. Otherwise one busy person could use up the
[command budget](CAPACITY.md#shared-address-workload) of everybody behind an
address.

The numbers start anywhere, belong to one connection and are never stored.
People hidden by a block do not change them, and neither do reactions to their
messages. Your own block changes only your own numbers. The other person is not
told, and their view follows with the next refresh.

In the browser, choose **+**, then **Attach a file**, check the selected name and
send it. On a server that takes no voice messages, **+** opens the file dialog at
once. You can also paste a screenshot or a file into the message box or drop
a file on the conversation. For a picture, check the preview, then choose
**Send** or **Remove file**. The attachment gets its own message. Your text
draft is separate. On the desktop the file
[goes out with your text](NATIVE-GROUPS.md#files-in-chat). In both apps it can
also be a [video](#videos), a [recording of your screen](#screen-recordings) or a
[voice message](#voice-messages). PNG, JPEG and plain text are supported up to
4 MiB. The server takes
[place and camera data](#place-and-camera-data) out of pictures. **Download**
saves the file at its full size. Each account can run two transfers at a time.
A transfer that stalls for 15 seconds ends. A saved copy remains on your
device. Archives permit reads only.

Pictures show by themselves in both apps, at most 400 by 300 pixels large.
The apps load only the small version that the server makes of each one, and
only near the screen. They load one at a time and at most 12 in a minute, so
there is room for transfers of your own. If your browser is set to save data,
choose **Show image** for each one instead. The same button is there when a
picture did not load. Choose a picture to load the original and see it large.
**Actual size** shows all of its pixels, and Esc closes it. Pictures on screen
are in memory only, and they go when the attachment is deleted or expires.

In the browser, an upload that you cancel before its end leaves nothing in the
conversation. In the last moment a cancel can come too late, and on the desktop
it cannot undo bytes already sent. If delivery is uncertain, check history.
Trying the upload again reuses the same send ID while the file is selected.
Choosing the file again creates a new ID. As with text messages, a retry after
pruning or restoring an old backup may create a new post.

Point at a message to react to it. The quick reactions beside
it take one press, and **Add reaction** opens a panel with every emoji. In a
narrow browser window the quick ones are in the menu of the message. On a
touch screen, press and hold the message to get the same. You can put several
different emoji under one message, and the devices linked to your account share
them. Each emoji shows how many people chose it, and yours stand out. Press one
to add yours or to take it back. Point at one, or press and hold it, to see who
chose it. A press shows at once, and is taken back with the reason if it could
not be saved.

**Edit** beside **Quick reactions** in the panel chooses up to five emoji to
stand beside a message. That browser or desktop app remembers them, and the last
16 emoji that you used.

Reactions stay visible in a search. Those of others show within about a
second. Reactions do not create mentions or unread posts.

The server takes any emoji of [one list](../crates/clarity-protocol/data/emoji.tsv),
and several different ones per person. Flags of countries are not in it, because
Windows cannot draw them. Up to 20 different emoji fit under a message. Joining
one that is there always works. Everybody who can read the message can see who
chose what, but not on which device. The emoji with the oldest reaction comes
first. When that reaction is taken back, the emoji can move behind others.
Clients that only know the five choices receive their counts and which of them
are yours.

Counts and people are personal to each reader. The server excludes reactions
hidden by blocks between accounts or signing devices in either direction. Those
do not count toward the 20 emoji you can use either. If two people who hide from
each other use more than 20 together, everybody else sees the first 20 and their
own. The server stores the reacting account, the signing device and the emoji,
and nothing about a reaction that was taken back. Editing a post keeps its
reactions. Deleting it removes them, as do retention limits. Leaving a group
removes your reactions. Ending a DM removes the departing person's reactions
from the other person's archive.

Choose **Reply** on a visible message in a writable conversation. Type
your response and send it. **Cancel reply** keeps your draft, and in the
browser so does Esc. There the reply also stays with the draft when you look
at another conversation. If the original is changed or deleted before you
send, cancel or select it again. Replying alone does not send a mention.

Readers see who wrote the original and up to 120 characters of
it with whitespace collapsed. This preview is computed
from current history. Editing, deleting or pruning the original, or a
block that hides it, replaces the preview with **The original message is
gone** on refresh. In the browser, choose the preview to go to the original.
If it is not loaded yet, the browser reads back towards it through up to
1,500 messages, and says so if it is not there. Replies remain independent
messages. Search matches their own text. Anything a person manually quotes in
the reply body remains until they edit or delete it or retention removes it.

**Search messages** finds a literal word or phrase in the open text channel,
DM or read-only archive. Search uses the server's retained history and the
same membership, device and two-way block checks as ordinary reads.
Older matches load as you scroll. In the browser, **Show in conversation** in
the menu of a result goes to its place in the history. Closing the search
returns to where you were. Browsing results leaves unread counts alone.
Sending a post returns to the latest messages. An edit or a deletion changes
the result in place.

Use up to 128 characters. ASCII letters ignore case. Other characters
match exactly, including percent signs and underscores. The signed-in
session sends the phrase to the server without putting it in the URL.
SQLite scans at most the channel retention limit (10,000 posts maximum)
without keeping a second copy of message text. A refresh checks current
visibility and content again. It cannot recall copies a reader already saw.

Scroll up to read further back, or press Page Up while you write. Older
messages load in batches of up to 30. **Jump to latest** returns to the end
and says how many messages are new there. The draft stays. After the SQLite transaction commits, the sender gets
an acknowledgement with its random send ID. A retry with the same ID,
account, channel, content and reply target returns the latest page without
inserting a second copy while the original is retained. Changed content with that ID
is rejected. Retry is manual. Pruning removes the send ID with the body.
A new reply always requires the exact visible target revision. If the
send ID is gone, retry can create a new post with a new message ID
and timestamp, and readers can see it as unread again. The same applies
if a restore lost the original. Check history before resending if the
channel has turned over or a backup was restored. Drafts and unconfirmed
sends are in memory only. Closing the app or changing account can discard
them.

**Edit** changes the text of your own post. In the browser, Up in an empty
message box edits your last one. An edit that you leave open waits for you
there, also during a search, and **Continue editing** leads back to it. **Delete**
asks for confirmation and removes the post from channel history for
everyone. Group owners cannot rewrite or delete someone else's post.
An authorized linked device can change posts by its selected account.
A message changes in its place. Edits preserve the
original ID, author, time and order, and do not reset anyone's read
position. Block checks cover both the original and most recent signing
devices. Everybody else sees the change within about a second.

If another device has already changed a message, you can still copy your
text. Review the new version before trying again. After a connection loss,
check history before repeating a change. The server rejects attempts to reuse the
original send ID after a change while it still retains the record.

Unread badges count visible, retained posts by other accounts, up to **99+**.
In the browser, a message that you see arrive gets none.
A red line with **New** stands above the first unread message, and a button
with the number of new messages leads up to it. To find the first one, the
browser reads back through up to 300 messages before it marks anything as
read. Reading further back leaves the count alone. A focused chat at the
bottom of the latest page with unread posts automatically marks through its
last displayed message. Bring the bottom of the final post into view,
including any file controls, open preview and reactions. You can leave
attachments unopened. **Mark as read** also covers
earlier messages. A post arriving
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

### Voice messages

In the browser, choose **+** in the message box, then **Record a voice message**. A
recorder takes the place of the box, and what you have typed there waits.
**Send** or Enter sends the message at once, also while it records. **Stop**
ends the recording, so that you can listen to it first. **Cancel** or Esc throws
it away. After 10 minutes a recording ends by itself and waits for you. A
browser that can't record WebM files, such as an older Safari, leaves the entry
out of the menu.

The microphone is open only while you see the red dot. Another channel, another
page, another tab, a locked phone, and anything that covers the recorder, such as
a dialog or the list of members, end the recording. What you said until then
waits in its conversation, ready to send. Only the memory of this tab has it, and
closing or reloading the tab loses it. Most browsers ask you first. For the same
reason a recording comes back to the message box when you cancel its upload, and
so does the reply you chose.

During a call the recorder mutes your microphone there, and holding V does not
open it. You stay muted afterwards. What you listen to stops when a recording
starts, and playing something ends the recording. The recorder uses the
microphone and the processing that you chose under **Settings → Voice and audio**.

In a conversation, press play to load a voice message and hear it. Choose a place
on its bars to begin there, or move by five seconds with the arrow keys. The
button beside the time switches between 1×, 1.5× and 2×. One plays at a time. It
plays on while you look at another channel of its group, and a line above the
page leads back to it. It ends when you go to another group or page. Voice
messages go after seven days, like other files, and have
[limits](#limits-and-recovery) of their own.

### Videos

In the browser, attach, paste or drop an MP4, MOV or WebM video of up to 50 MB,
also one from the camera roll of a phone. A larger one is refused before anything
leaves your device. The message box shows a still, the length and the size. The
browser takes the still from the start of the video. If it can't play the video
there is no still, and the video goes out all the same.

In a conversation a video has its final size from the start, and only its still
loads by itself. Press play to load the video and watch it there. Space or a
click pauses it, the arrow keys move by five seconds, and a double click fills
the screen. One video or voice message plays at a time. Its sound comes from the
speakers that you chose under **Settings → Voice and audio**, and there is none
while they are not connected. Only the memory of the tab has the file, until you
play another video or leave the conversation.

Clarity does not convert videos. One that your browser can't play, such as
H.265 in many of them, keeps its place and its name and has **Download**. Videos
go after seven days, like other files, and share the
[limits](#limits-and-recovery) of voice messages.

### Screen recordings

In the browser on a computer, choose **+**, then **Record your screen**. Your
microphone is off unless you turn on **Include my microphone**. Your browser then
asks which screen, window or tab, and whether its sound comes along. Firefox and
Safari can't record that sound. The sound of the whole computer needs a browser
that can keep Clarity's own sound out of it, such as a current Chrome.

While it records, a bar above every page shows the time, and says when your
microphone is on. **Stop** ends the recording. So do the browser's own button,
two minutes, the size limit of the server and a microphone that is gone. Then
you see the recording, and nobody else does. **Send to #general** sends it.
**Record again** asks once more, and keeps this one until the next has begun.
**Discard** drops it. Esc puts it into the message box, where it waits for you.
It does not go out with what you write there. Choose **Review and send** to look
at it again and to send it. If the conversation goes away before that, you can
still download it.

You can record while you share your screen in a call or watch another one. With
your microphone in the recording you are muted in the call, and stay muted
afterwards. The voices of the others stay out of it. Only the memory of this tab
has the recording, and closing or reloading the tab loses it. The entry is not
there on phones, nor where the server takes only files of up to 12 MB.

## GIFs

The **GIF** button in the message box shows what is trending and searches for
more. A press on a GIF sends it at once as a message of its own, with the reply
you chose. What you have typed stays. Enter in the search only goes to the first
GIF found. Enter there sends it.

A GIF plays while it is on screen and the window is in front. Press it to stop
it, and again to go on. GIFs wait for a press when your system asks for less
motion, when your browser saves data, or when you turn off **Play GIFs by
themselves** under **Appearance** in **Settings**. One that did not load tries
again by itself for a while. **Copy link** in the menu of the message copies
the address of the GIF.

The server can search [GifSnap](https://gifsnap.com) and pass its GIFs on
to members. An app that uses this asks only its own server. GifSnap sees
the address of the server and what it asks for, but cannot tell who asked
or who looks. The server sends no cookies and nothing about a person.

It asks only when a member's app does:

| A member | GifSnap receives |
| --- | --- |
| Opens the search | A request for the GIFs that are popular now |
| Searches | The words and the page number |
| Sees a result, or a GIF in a conversation | The name of the GIF |

The server answers from memory when it can: a search for five minutes, a
picture for up to a day. It writes nothing to disk, and a restart forgets
everything. Its log and that of the supplied proxy hold neither words nor
names, and the [metrics](MONITORING.md#private-group-workload) only count.

A GIF in a conversation is a link in the message, for example
`https://media.gifsnap.com/gifs/klipy_1.gif#498x281-Happy-cat-waves`. The
part after `#` holds the size and a description. GifSnap never receives it.
The database keeps the link but not the picture, so a GIF that GifSnap
removes is gone from old messages too. GIFs do not count toward the file
limits. GifSnap gives no guarantee and does not filter adult content.

An older desktop app shows these links as text or as a button that opens them.
A reply quotes the first 120 characters of a message, so the link there can end
inside the description.

Only people with a group, DM or archive can use this. The server sends them
a pass, the same for everybody, and makes a new one when it restarts.
Until then somebody who left can still load GIFs, but nothing of the group.

One address can search 60 times and load 900 pictures a minute, with 1 GB
of GIFs among them. A GIF counts in whole megabytes, and as 8 MB until it
is there. The server refuses GIFs above 8 MB and has at most 16 requests to
GifSnap under way. It keeps up to 64 MB of pictures in memory. Together with
those on their way it never holds more than 192 MB.

Set `GROUPS_GIFS=off` and restart to turn this off. The server then never
contacts GifSnap, and a GIF in a message is a plain link. Whoever opens it goes
to GifSnap directly. Unset, empty or `on` turns it on.
`http://127.0.0.1:<port>` names a [stand-in for tests](TESTING.md#private-groups).
With any other value the server does not start.

## Place and camera data

Phones write into a photo or a video where and with what it was made. The
server takes that out while the file arrives, so no reader, no backup and
nobody who runs the server finds it in the group database. It does not
matter which app sends the file.

- A JPEG or PNG keeps its pixels, its color profile and which way up it is.
  Place, time, camera, comments and thumbnails go. So does everything after
  the end of the picture, such as the short film of a motion photo or the
  second picture that some phones add for HDR screens.
- In a film everything that no player needs becomes zeros: notes about the film
  and its tracks, private data of cameras and programs, empty space, and in a
  WebM file its tags and attached files. Picture, sound and the length of the
  file stay the same.

A few cameras can save a photo in Adobe RGB and note that only beside place
and time, not as a color profile. This note goes too. Browsers ignore it, but
some other programs then show the photo a little paler.

Some things stay in a film: the times in its headers, the title of a WebM
file and the program that wrote it, the names that a camera gives its tracks,
and positions that a dash cam, an action camera or a drone records along with
the picture. Export such a film without them before you send it. The name of a
file stays too, and so does whatever the picture itself shows. The server
refuses an MP4 or MOV file whose structure it cannot follow. That includes the
compressed headers of some old QuickTime films.

Pictures that reached the server before this was added keep their data until
they expire, seven days after they were sent. So do older backups and the
copies that people have saved.

## Mentions and notifications

Type **@** in a channel or direct message and choose a person. The message box
shows their name, and the message that goes out has their friend code. If two
people have the same name, the box shows the code instead, so that you can
tell them apart. You can also type the code, for example `@clr-ABCD-EFGH`.
Use a space before and after the code. Case does not matter. The list shows
[names](#names) to help you select a person. The code in the message is
visible to everyone who can read it. There is no mass mention. Mentioning
someone never grants access to a conversation.

Each conversation has a **Notifications** setting shared across the
selected account's devices. **All messages** lists the conversation on
Home whenever it has visible unread posts. **Mentions only** lists it
when at least one of those posts mentions you. **Muted** leaves it out.
Every mode highlights posts that mention you. A muted conversation shows
its number of unread posts in grey beside its bell. That number adds to no
other: not to its group, not to Home. The in-app summary has one entry per conversation, without
message previews. On the desktop it is **Unread** on Home. A refresh replaces
the summary. Reading on another device clears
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

## Blocked people

Select **Block** beside another member, in a message request or a direct
message, or enter a friend code under **Settings → Privacy**. That page lists
everyone you blocked, with **Unblock**.
Either person's block hides friend requests, online status, last seen and
hosted room announcements in both directions. This applies to the selected
account code. Other device identities remain separate. It does not hide
membership, kick anyone or invalidate guest invitations. Existing contacts
and subscriptions stay in place. Removing the last block between two people
allows ordinary presence updates to resume.

Adding a block requires membership in a group, DM or archive. Blocks persist after leaving
the last group and retain the account pin. Review and remove them in the
same place even after leaving. Up to 64 per account and 8,192 per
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

What an invitation shows comes from `POST /api/v1/groups/invitation`. The answer
also has the ID of the group, to find it among one's own groups. The request
needs no identity. The code travels in the body, so it is in no address. A
code that does not work gets the same answer whether it is wrong, used,
expired or revoked. A browser that joined remembers the last 20 codes it used by
their digests, so the same link opens the group again there. For everyone else
it no longer works.

The operator can read group names, the [names](#names) people share,
membership, public keys, roles, channels, invitation IDs, expiry times,
invitation digests, bans and the names of linked devices. SQLite is not
encrypted by the app. Protect the disk and backups. The service does not store
signing keys or raw invitation codes. It stores linked public keys and
associates invitations with the issuing device until removed. A code for
another device never reaches the disk. The server keeps its digest in memory.

## Limits and recovery

The database worker has 64 queue slots and a two-second busy timeout. Live
updates use at most eight of them, so they leave room for what people do.
Group command frames are limited to 8 KiB. Each socket is capped at
`SIGNAL_RATE_LIMIT` commands per minute. The combined limit for all group
sockets on one IPv4 address or IPv6 /64 is `GROUP_COMMAND_RATE_LIMIT`.
Unset or empty inherits `SIGNAL_RATE_LIMIT` (default 240). See the
[shared-address workload](CAPACITY.md#shared-address-workload) before
changing it. The store allows 128 groups, 16
memberships per identity, and per group 32 members, 32 channels, 32 active
invitations and 128 bans. Group and channel names allow 1–48 trimmed
characters, and the name of a person or a linked device 1–40. Invitations
last 60 seconds to seven days.

An account has one code for another device at a time. One address may try
`AUTH_RATE_LIMIT` codes per minute (default 30), counting those for devices and
for recovery together. The same number of invitations may be looked at, on a
count of their own.

Schema 20 adds the names of linked devices. Devices from before have none.
Upgrade the server before the apps, because newer apps link devices only with
codes. Back up first. To roll back, restore that backup, because an older
server refuses the new schema.

Schema 19 stores reactions with any emoji, several per person. Existing ones
keep their person, device and order. **Everybody who can read a message can then
see who reacted, also from before the upgrade.** Until now clients received only
counts, so tell the members of your groups. An edit no longer clears reactions.
Installed clients keep their five choices. Back up before upgrading, and deploy
the server before clients. To roll back, restore that backup. Older servers
reject the new schema.

Schema 21 stores voice messages and videos in the same database, in parts of
256 KiB. Existing messages and files stay as they are. Upgrade the server
first after taking a consistent backup. Restore that backup for rollback.
Operators can play what is stored. A client that does not know them shows
only the text of the message, such as "Video (1:05)".

A voice message or a video can have 50 MB and last six hours. Here a MB has
1,048,576 bytes. Voice messages are .webm files, videos .webm, .mp4, .m4v or
.mov. The first bytes have to fit the name, which follows the rules for
other files below. A video can bring a still, a JPEG or PNG of up to 256 KB
and 4 million pixels. The server draws its own JPEG of at most 640 pixels per
side from it. It never decodes the sound or the video. The length, the size
of the picture and the waveform are what the sender says. If the message that
one answers is edited or deleted during the upload, it still goes out. The
reply then says that the original is gone.

Each account can have 250 MB and 512 of them. `GROUPS_MEDIA_MB` is the space
for all accounts together, from 0 to 16384, by default 1024. An upload takes
its space before the first byte arrives and gives it back if it fails. A
sender hears whether their own space or that of the server is full. From 1 to
50 the largest file is 256 KB smaller than the space, so that a still fits
beside it. With 0 the server takes no new ones. Neither 0 nor a lower number
removes any. Every other value stops the server when it starts.

They expire after seven days, like other files. Nobody can read one that has
expired or was deleted. Its bytes then go in small steps between other
requests, so that messages do not wait for them. The database can grow by the
whole space and does not shrink again. Every
[backup](GROUP-RECOVERY.md#storage-and-schedule) is as large as the database.

Schema 18 stores one [name](#names) per account, and the last known name in
bans, blocks and DM archives. Existing accounts start without a name until
their devices connect. Back up before upgrading. To roll back, restore that
backup. Restoring an older copy can bring back a name that someone cleared.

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
with 24 requests per IP per minute. Voice messages and videos have four
slots of their own, also two per account. Their three minutes grow by one
second for every 25,000 bytes that have passed, so a connection that only
trickles loses its slot after about three minutes. The server checks the
access of the sender or reader again for each part of them, and that of a
slow sender every 15 seconds. Keep WS_MAX_MESSAGE_BYTES at least 4,096. Binary
chunks are 4,096 bytes, except a shorter final remainder. There is no public
file URL. A copied message ID does not grant access. Treat downloaded files as
untrusted.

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
before joining a call. Choosing a voice channel joins it in listen-only mode. Other
participants see your name and account code even with online status hidden.
Choose your microphone and speakers, try both, and set **Push to talk** and the
microphone processing under **Settings → Voice and audio**, with or without a
call. **Audio settings** in a call has the same choices. This browser keeps them
for later calls. A browser names its devices only after you allow the microphone.
Supported processing options depend on the browser and hardware.
The **Test** of the microphone works during a call too. Nobody else hears you until it ends,
and then everything is as it was before.
If a selected microphone or speaker becomes unavailable, reconnect it
or choose another device under **Audio settings**. Choose **System default**
to follow the operating system again. An open microphone stays open when you
choose another one or change its processing, and a muted one stays muted. If the
browser blocks it, or it fails or goes away, you are muted. The call says why and
offers what helps.
When the browser reports a missing selected speaker, Clarity disconnects
both incoming voice and screen audio until that output returns or you
choose another. Losing only the speaker leaves your microphone unchanged.
Mute it if you need privacy. With **System default**, the operating
system decides where audio goes when you unplug a headset.

- Choose **Unmute** to speak or enable **Push to talk** and hold
  V outside text fields while the tab has focus. You can also hold the
  talk button by touch, or focus it and hold Space or Enter. Moving
  into a text field releases push-to-talk. If you hold two talk controls,
  releasing either mutes you until a fresh press. A denied microphone
  request still lets you listen. **Deafen** mutes your input and output.
- Choose a person in the call, or below the voice channel in the list, for their
  card. Both show people in the order of the group, with you first. **Voice
  volume** and **Mute for me** on the card change only what you hear. A changed
  volume shows beside their name. This browser remembers the level for their
  friend code across calls and reloads, separately for each of your accounts.
  Choose 100% to restore the default. A block prevents joining the same channel.
- Switching channels starts muted. If an established connection drops,
  Clarity retries for up to one minute. You can keep reading and writing
  messages while Groups itself stays connected. Each retry checks access and
  obtains a new ticket. Rejoining never starts your microphone. Deafen and
  individual mute stay in memory until you change accounts or close the tab. Press the
  talk key again or unmute explicitly after recovery. If your microphone was
  open before, the call says that you are back and muted, with **Unmute**.
- **Leave call** cancels recovery. The call goes on while you use Home,
  Friends and Settings. Opening a room ends it after a question. Leaving or
  deleting the group of the call leaves the call, too.
  When a roster update removes the group or voice channel or disables
  voice, the browser stops media even if another request is pending.
  If access returns, join again to start a new call.
  A server policy eviction ends automatic retries. Other members can
  continue talking. If a group change was interrupted, check the refreshed
  snapshot before retrying it. Clarity never replays that change.
- Microphones and watched screens start peer to peer. Sharing a screen
  announces it to the group. The first viewer starts the upload, and the
  last viewer leaving stops it. A TURN relay can carry an encrypted peer
  connection if the devices cannot reach each other directly.
- **Audio settings** shows which media uses the server. **Use the server for
  this call** switches your incoming and outgoing media. **Always relay
  through my server** sets the default for future calls. An older app
  that only speaks to the server needs your explicit forwarding choice.
- When several sends of the same microphone or screen have sustained
  trouble, the server can forward one upload to those recipients. Other
  sends can stay direct. A change of route keeps the selected screen
  and its sound controls.

### Using a phone or tablet

On iPhone or iPad and on Android, open a group in the browser and
choose a voice channel to listen. Choose **Watch** beside a presenter, turn
the phone sideways and tap **Full screen**. A tap on the picture shows or hides
its controls. Your microphone is among them in full screen, and **Leave full
screen** returns to the call. Where only the system's own player can fill the
display, as on an iPhone, the microphone stays in the call. The view uses the
same subscription.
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
look for **Turn on sound** or the video's play control if the
browser requires another tap. A recovered connection starts muted.
Select **Watch** again to resume video. If the OS discarded the page
or recovery timed out, reopen Groups and rejoin.

### Share a screen inside a call

Choose **Share screen**, then **Text** for detail or **Motion** for movement. Any participant in the call can watch. The voice server
can access the media. No guest link is created. **Share sound**
requests tab or window sound where available. The browser may omit audio, and
then a notice says so once for that source. Closing the browser's picker changes
nothing.

The stage shows what you share as the others see it, without playing its sound, and
says what it is and whether its sound goes along. If Clarity itself is in it, there is no picture inside a
picture, only the words. While you watch someone else, your own tile says it in its
hint and the same stands on your own card. Microphone mute and deafen leave your outgoing share running. Use
**Pause** to hold both screen and shared sound, or **Stop sharing** to end
capture. **Change source** keeps the current share live while the picker is open, and
whoever watches goes on watching with the new source. **Share sound** in there also
ends the sound of the current one at once, and brings it back without another
question from the browser. If that cannot be shared,
the old one stays. When the window you share closes, sharing ends and the call
says so.

Use **Watch** beside a presenter to select up to four screens. A fifth asks
which one to replace. Screens in their own windows still count.
The controls of a screen lie over its picture while the pointer or the keyboard is
there, or after a tap. They stay while there is no picture, for example because the
screen is paused. Its **Volume** is separate from the voice of the person. Deafen
silences both incoming mixes. **Picture in picture** uses the browser's
floating player when available. **Open in a window** gives each picture its
own resizable window. Allow pop-ups for Clarity to open up to four windows.
If the browser's floating player is occupied, another picture opens in a
separate window too. A pause keeps the window open. Closing it or choosing
**Bring back** returns only that picture to the call.
**Stop watching** releases that subscription. Choose **Watch** again after the
presenter stopped and shares anew. Leaving or losing the call stops sharing and
clears selections. Recovery never resumes them. If a lost connection ended what you
shared, a notice says so once you are back, with **Share screen** to choose again.

Each watched screen adapts by itself. Turn on **Save bandwidth** under **Picture
quality** to request a lower data rate where the publisher supports one. A browser
sharing HD text can keep the same dimensions and update less often.
Motion and smaller captures use a lower resolution. Without it, the browser still
reduces the requested quality when more packets are lost than it can repair, and
says so over the picture. Microphone loss
affects all automatic screens. Video loss affects only that screen. The relay can
lower the delivered quality further. **Picture quality** also shows received
dimensions, decoded frames per second, incoming video payload rate and packet
loss when available. These measurements stay on your device.

The [desktop client](NATIVE-GROUPS.md#share-a-screen) can share video
with one selected application audio source and receive screens with sound. **Change source**
there keeps the current share live while you choose as well. Upgrade older clients
before enabling shares to avoid automatic screen downloads.
- The SFU operator can access media forwarded by the SFU. Avoid sharing system audio in
  another tab or application during calls. It may capture other speakers.
