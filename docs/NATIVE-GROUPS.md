# Private groups on desktop

Enter your display name and check that your friends use the same Clarity
server. You can change the address under **Settings → Network**.

- **Join a group** on Home opens Groups. Paste the invite from a group
  owner or moderator and choose **Join group**. If you already have groups,
  expand **Join or create a group** first.
- **Add a friend** opens the friend code exchange. Copy your code or enter
  theirs and choose **Send friend request**. Check Home for incoming requests.
  Accepting a friend request doesn't grant access to groups.
- **Create a group** is available to the device chosen by the server owner.
  For a new server, expand **Create a group → Server setup**, click **Copy
  public key** and follow [server setup](GROUPS.md#first-group).
- Owners and moderators select **Invite a friend** beside the group name.
  Open **Manage channels and invites** to create text or voice channels
  or revoke an invitation.
  **Copy invite** copies a bearer token that expires after one hour.
  Send it privately. The short ID lets you identify the invitation to
  revoke. Copy the token before leaving this screen or making a request.
- **Refresh groups** fetches changes made by others. The desktop keeps one
  authenticated connection open while you use Groups. Leaving the screen
  or switching accounts closes it and clears the view. Socket loss clears
  the snapshot and any displayed codes. After a timeout, refresh before
  trying again because a write may have succeeded.

## Finding channels

Choose a group's initials in the left rail to open its first text channel.
The next column shows only that group's text and voice channels. The Clarity
icon returns to friends and rooms. Use **+** on the rail for groups and DMs.
Leaving Groups ends voice. Switching channels discards the old draft.
Press **Enter** to send or **Shift+Enter** for a new line. Choose **Group
details** to find members and invites without closing chat. Selecting the
same channel returns to the draft. Closing chat or changing conversations
discards the draft.

## Online status

Select **Show me online in this group from this device** to share your
status with that group's members. The default is off. Choose separately
for each group, account and device. Closing Groups still leaves you visible
while the app's presence connection is active. Turn off the setting on each
device you want to hide. Other opted-in devices can keep your account online.

On a voice-enabled server, **Also show my voice channel to group members**
lets others see you beside that channel before they join. It starts off.
Turning off online status clears this choice. Other callers in the same
channel can always see you. The list may omit people who chose privacy.

Ordinary group lists follow live updates with a 30-second fallback. **Refresh** requests the
latest channel lists, online count and **Online** labels immediately.
If you have the latest chat page open, a successful refresh also loads
edits and deletions while keeping your draft and scroll position.
Losing access closes the conversation and clears the draft.
An absent label can mean offline, private or blocked. A personal block hides
online status in both directions.

## Direct messages

Select **Request DM** beside another group member. Under **Direct messages**,
check the sender's code and select **Accept DM** or **Decline**. Open
**# messages** under the person's code to chat. The same account on
another authorized device can see and change your messages. **Block**
hides the conversation for both participants. Leaving the group does
not end an accepted conversation. See [DM privacy](GROUPS.md#direct-messages).

Confirm **End DM** to give up your account's access. The other person
keeps a read-only archive labeled with its UTC end time. Open the archive
to page through retained history. Confirm **Erase archive** to remove it
from the live server. A new DM requires fresh consent and starts empty.

## Reading and sending messages

Select a text channel marked **#**. Select it again to close. Open one
channel at a time. The displayed page refreshes every five seconds while
you are in Groups. Times are UTC. Send returns to the latest page.
Badges show unread posts from others. Scroll to the bottom of the latest
page with the window focused to mark visible new posts and everything
before them read. **Mark read** also works if all unread posts are on
earlier pages. This updates all linked devices on the selected account.
**Retry send** uses the original ID after an interrupted request. Leaving
Groups, closing the chat or losing access to it discards an unsent draft.
Hover over a message to react or reply. Open the smiley menu to see all
five reactions and choose which ones appear on hover on this device.
Select your reaction again to clear it. Linked devices share a choice. After a connection
loss, reload the history to check whether the change reached the server.

Choose **Reply** beside a message to focus the composer. The selection
pins the visible revision. **Cancel reply** keeps the draft. A reply
retry after connection loss uses the same target and send ID. An
unavailable original has no preview. Archived DMs allow reading replies
only.

Enter a phrase in **Search messages** and press Enter or **Search**.
**Older** keeps the filter. **Latest** returns to the unfiltered chat.
Search results never mark the conversation read. See
[search rules](GROUPS.md) for limits and matching behavior.

Use **Edit** to change one of your own messages or **Delete** to start
a confirmed deletion. Reload history after a conflicting change on
another device. A successful change returns to the latest page and leaves
your separate outgoing draft intact.
Review [who can read stored messages](GROUPS.md#text-channels) before posting.

## Files in chat

Use the smiley in the composer to insert emoji. **GIF** searches GifSnap.
The service receives your query and preview requests. Pick a preview to
insert a link into your draft. Recipients can open it in their browser.

Choose **+ → Attach image or text file** on Windows or Linux, review the name and size,
then choose **Send file**. Linux requires a desktop file chooser portal.
The app keeps a copy in memory until you send or cancel. Retrying sends
the same bytes even if the file on disk changed. Closing the chat drops
your selection. Cancellation cannot retract a completed upload.

Use **Preview image** to view a thumbnail. **Download** saves the
original under a new name such as `clarity-<uuid>.png` in Downloads.
Attachments and diagnostic exports use the Windows Downloads known folder
or the Linux XDG download location from `user-dirs.dirs`. Without a system
location, Clarity looks for an existing `Downloads` folder under your home
directory. Set `XDG_DOWNLOAD_DIR` to override the destination on either
platform. The override must be an existing absolute directory. An invalid
override fails the save. Clarity never replaces an existing file.
The app shows the saved path and never opens the file automatically.
See [file limits and retention](GROUPS.md#text-channels).

## Conversation notifications

In **Groups**, expand **Conversation notifications** to select
**All messages**, **Mentions only** or **Muted** for each text channel
and DM. The activity count includes each matching conversation once.
Unread counts remain visible in all modes. Use **@ Mention** in the
composer to append a member's friend code. See [how mentions and
notifications work](GROUPS.md#mentions-and-notifications).

In **Settings** under **Group alerts**, choose **Notify me** to receive
a generic activity notice while Clarity is running. This device setting
starts off. It opens one extra authenticated connection for the selected
account, even outside Groups. It does not change your presence settings.
The notice contains no names, channel titles or message text. Windows uses
the tray and Linux uses the desktop notification portal. The OS may hide
or combine notices. A new post does not raise one while that conversation's
latest messages are in view in the focused window. Check the connection status in
**Groups**.

Choose **Quiet until resumed** to disconnect the alert subscription.
Windows also offers **Pause group alerts** and **Resume group alerts** in
the tray menu. Room-sharing alerts have separate controls.
Use **Off** to disable background group alerts and hide those menu items.

Opening, resuming, reconnecting and changing modes establish a silent
baseline. Clarity groups matching updates into one notice. A new unread
post can trigger an alert even if the badge already shows 100 or another
device read older posts at the same time. Mentions only uses new unread
mentions. Older versions of the desktop or server rely on count increases
alone and can miss these updates.

The first connected desktop with alerts enabled handles notices for your
account. Other enabled desktops on the same server wait on standby and
still show unread counts in chat. Pausing alerts or quitting lets another
desktop take over. It starts quietly, so check unread badges for activity
before the server confirms the switch. A new unread post after that
confirmation can trigger a notice even if the app has yet to repaint.
If you want notices on a specific desktop, enable them
only there. Older clients or servers can still send duplicate notices.

## Managing a group

Under **Members**, use the controls for your role to manage membership,
transfer ownership or leave. Under **Manage channels and invites**, type
a new name and select Rename beside a channel or Rename group. See
[group permissions](GROUPS.md) for the effects of removal and transfer.

## Voice

In **Groups**, use **Join** beside a voice channel to join muted while
keeping your chat open. Use **Switch** to move to another call.
Under **Group settings → Microphone and speakers**, choose **Find devices** to list local microphones and
speakers. The default choice follows the system settings. Select an
input and output before joining. Choices last until you leave Groups
or switch accounts. **Test microphone locally** opens the selected
input and shows a level meter for up to ten seconds. You can stop
early. The test discards samples locally without playback or upload.
Device discovery and the microphone test must finish before joining.

**Find devices** also checks for GStreamer's `webrtcdsp` plugin. Where
available, **Noise suppression** reduces steady background sounds and
**Automatic microphone gain** adjusts the level. Both start off. Try
each with the local meter before joining. These settings apply to the
microphone, including push-to-talk. They leave incoming audio and screen
sharing alone. Leave the call to change them. If the plugin is missing,
voice and the meter still work without these effects.

If **Find devices** detects the WebRTC echo probe and live mixer,
**Echo cancellation during calls** can reduce the sound of other
participants coming back through your microphone. It starts off.
Enable it before joining if you use speakers. Clarity uses the combined
voice output after your volume and mute settings as the reference.
The local microphone test has no playback, so it skips this effect.
Use headphones if other people still hear themselves.

When the server [enables voice](VOICE-LAB.md#opt-in-clarity-integration),
select **Join voice** beside a channel. You start muted.
Use **Unmute microphone** to speak through the chosen microphone.
**Mute microphone** stops sending your voice. If capture cannot start,
you can keep listening or retry. The voice server can access call audio.

While muted, select **Push to talk**. Hold **F8** to speak and release
it to mute. The first press connects the publisher, so wait for
**Microphone on** before speaking. Losing Clarity focus cancels a focused hold.
If you held F8 during a dialog or focus change, release F8 in Clarity
and press again. The same release prompt appears when you turn off a
global shortcut or its listener stops. If you already released the key
elsewhere, tap F8 once in Clarity to clear the prompt before holding
it to speak. Turning off push-to-talk also releases the microphone.

On Windows, hiding Clarity in the system tray keeps the call running.
The icon's tooltip shows whether your microphone is on and whether you
are sharing your screen. Its menu offers **Mute microphone**, **Stop
sharing** and **Leave voice**. Open Clarity to unmute.

On Windows, **Reserve F8 across apps** lets you press F8 while a game
has focus. Enabling this reserves the key system-wide until you disable
it or leave the call. Switch to the game before pressing the key. If
registration fails, the focused-window control remains available. A
Clarity dialog releases the key. The shortcut works again once it closes.

On Linux, select **Use a global shortcut** on desktops with the
GlobalShortcuts portal. Approve the system prompt if shown. Clarity
requests F8 and shows the actual binding chosen by the desktop. A
cancelled request or changed binding returns to focused F8. A global
press ends on release, when Clarity loses focus, or after 60 seconds.
The portal cannot report switches between other applications. Release
the key before switching games. Leaving ends the shortcut session,
though the desktop can remember the binding for a future opt-in.

**Deafen** silences incoming voice and mutes your microphone. **Undeafen**
restores incoming voice and keeps your microphone muted. Adjust each
participant's slider between 0% and 200% or choose **Mute for me**.
Release the slider to apply the level. **Unmute for me** restores the
previous level. These controls affect only your playback and reset
when you or the participant leave. The joined channel shows the other
callers using your saved contact names when available. **Muted** includes
listen-only participants. **Mic on** means the caller has an unmuted
microphone track. Your own row reports microphone state. **Speaking**
marks recent speech
detected locally after your volume adjustment. The label fades after
600 ms. Quiet voices can go undetected and background voices can
trigger the label. Detection never controls microphone access or
suppresses playback.

The controls stay above the group list, including during refresh.
Choose **Switch voice** beside a different channel to leave the old call
and join the destination muted. Deafen stays on if you enabled it.
Participant volumes and shortcuts reset for the new call. Re-enable
push-to-talk if needed. If access is denied or the channel is full, you
stay disconnected. **Leave voice**, leaving Groups or switching accounts
ends the call. Leave any active guest screen-sharing
room before joining voice. Avoid capturing system audio from another app
while in voice because it can include the call.

#### Share a screen

Sharing starts with **Video only**. To include sound, play audio in
the application and choose **Find app audio** before sharing. Select
one entry. The sound selection is independent of the window you pick.
On supported Windows systems the selected process and its children
are audible, potentially including other tabs. Linux shares one PipeWire
playback stream. Clarity and Discord are filtered from the list. If the
selection disappears before capture starts, choose a source again.

Leave **Encoder** on **Auto** to use hardware AV1 where available.
Clarity probes NVENC. If the probe fails or the encoder cannot send packets,
Auto retries with software VP8. If someone cannot decode AV1,
stop the share, select **VP8** and share again. The call shows the
active codec during sharing and pause.

Choose **Text** or **Motion** and select **Share screen**. Pick a
display or window on Windows or use the system picker on Linux.
Everyone in the call can watch and hear included sound.
You can share without opening a microphone. Muting or deafening
leaves both screen and application audio running.

**Pause share** stops sending frames and sound while retaining capture.
**Resume share** continues with the same source. **Switch source**
stops the old share and clears audio before opening the picker. To
choose new audio, stop sharing and start again. Cancelling leaves
sharing off. **Stop sharing** releases capture. After reconnecting,
choose a source again.

#### Watch a screen

Choose **Watch** beside a participant sharing their screen. You can
watch two screens at once. The desktop client receives VP8 or AV1 video and
optional shared sound alongside the call's microphone audio.

When the presenter includes sound, adjust **Screen audio** between 0%
and 100% or select **Mute screen**. Release the slider to apply changes.
**Unmute screen** restores the previous setting. These controls affect
only that screen. **Deafen** silences both screens and incoming voice.
The screen level survives a pause or replacement of the audio track.
Starting a new viewing session resets it to 100%.

Choose **Save bandwidth** on either screen to request the lowest-rate
available video layer. Browser HD text may keep the same dimensions
and reduce the frame rate. **Auto** lets the relay choose up to full size.
The desktop client can temporarily lower that ceiling for an individual
screen after video loss, or for both automatic screens when an audible
microphone loses packets. The controls show the reason. A source with
only one layer may stay at the same size.

The readout shows decoded dimensions, decoded frames per second and
incoming video bitrate including RTP headers. Loss estimates use gaps
after the jitter buffer. Short samples omit the percentage. These
measurements stay on your device.

**Pop out** moves a screen to its own window. Close that window or
choose **Return** to bring it back into the call. **Stop watching**
releases the video subscription. A pause keeps your selection.
After a source change or call reconnect, choose **Watch** again.
Leaving a channel clears both selections.

#### Device availability

The picker lists WASAPI endpoints on Windows and PulseAudio endpoints
on Linux. Select a named microphone and speakers to pin your choices.
Clarity checks those endpoints before dialing and again two seconds
after each successful scan, including during network recovery. If either
disappears or the check fails, the call ends and the shortcut is released.
Select **Find devices**, reconnect or replace the missing device and rejoin
muted. A failed microphone open can still let you listen and retry.

**System default** follows the operating system. Its physical endpoint
may change without warning. Mute and leave before switching headsets.
Use headphones to avoid feeding speaker output into the microphone.
A brief disconnect between scans may go undetected if the audio driver
does not report an error.

If an established call loses its connection, Clarity tries to rejoin
for up to one minute. **Leave voice** cancels retries. Each attempt
requests fresh access. Successful recovery keeps the microphone muted,
restores deafen and preserves local volume for the same participants
who stayed connected. Press **Unmute microphone** to speak again.
Push-to-talk stays enabled but returns to focused F8. Release F8 in
Clarity before pressing it again, or re-enable your global shortcut.
An initial join failure or denied access ends the attempt.

While you speak, the desktop app checks packet loss reported by the
voice server every two seconds. The Opus target can fall from 32 to
24 or 16 kbps and recovers in steps. Missing reports leave the target
unchanged. This measures the link to the voice server. A listener's
separate network problems may still interrupt what they hear.

## Personal blocks

In a group, expand the member list and choose **Block** beside a member.
You can also open **Personal blocks**, enter a friend code and choose
**Block by code**. Confirm the target code. Use **Review blocks** to
see your list or unblock someone. **Refresh** returns to the group list.

Each group account can block up to 64 codes. A block hides presence,
friend requests and hosted room updates in both directions. Shared group
membership stays visible and guest links still work. Check the selected
group identity first, especially on a linked device. Adding a block requires
membership in at least one group. Existing blocks remain after leaving the
last group. You can still review and remove them.

## Linked devices

1. Open **Groups → Privacy, devices and recovery → Linked devices**.
   Use **Copy device code** on each device. The device code is its public
   key. Exchange codes directly between your devices. Never exchange a private key.
2. On the primary device with existing memberships, open **Linked devices**
   and paste the other device’s public key. Verify every character before
   granting access. The other device will have your membership privileges,
   including the ability to transfer ownership and delete groups you own.
3. On the other device, enter the primary public key under **Linked devices**
   and choose **Use groups from the other device**. The group identity changes
   while your local key continues to sign requests. Friends and presence
   keep using your local identity.
4. Choose **Return to this device’s groups** to switch back. The desktop
   remembers the selection until the app closes, the server changes or your
   signer changes. Re-enter the primary public key after a restart.
5. Only the primary can review or revoke grants. Use **Review linked devices**
   and verify the full public key before revocation. A revoked device loses
   access on the next request. An old view may remain until refreshed.

## Recover a group account

1. While the primary is available and belongs to a group, open **Account
   recovery → Issue recovery code**. Confirm replacement of any older code.
2. Save **both** the original account public key and the recovery code in
   secure offline storage. Anyone with the code can take control of your
   groups. Clear clipboard history and choose **Clear code and return**.
   Clarity cannot show that code again.
3. On a replacement device, select your own local groups and enter the
   saved code under **Account recovery**. Confirm **Recover group account**.
   Recovery retires the old controller, removes linked devices and cancels
   outstanding invitations issued by that account. It preserves group roles.
   It does not restore your local signing key, friends or presence identity.
4. After restart or if the recovery reply is lost, enter the saved **original**
   public key in **Linked devices → Use groups from the other device** on the
   replacement device. Check your groups before retrying a timed-out action.
   The controller can now authorize devices and issue a fresh recovery code.
   Save the new code offline. Ordinary linked devices cannot perform these
   administrative actions.
