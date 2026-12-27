# Private groups on desktop

Friends and people in your groups and rooms see
[your display name](GROUPS.md#names).
Change it under **Settings → Profile**. Check that your friends use the same
Clarity server. The address is under **Settings → Server and network**.
**Change** and then **Connect** moves Clarity to another one. That ends your
call, because groups belong to the server they are on.

- **Join a group.** A friend sends you a link. Paste it where Clarity asks for
  one: in its first window, under **+** in the rail on the left, under **Join
  with a link or code** on Home, or in the search. You can paste the whole
  message that it came in. In a browser, the page of the link can
  [hand it to the app](#links-from-a-browser). Clarity shows who invited you,
  the group and how many people are in it. You join with **Join group** and not
  before. The code at the end of the link works as well, once Clarity knows the
  server.
  A link for another server says so. **Open in browser** follows it there.
  **Use** with the name of that server moves Clarity to it. The invitation
  shows once you have chosen **Connect**.
- **Add a friend** on the **Friends** page. Enter their code and choose
  **Send request**, or send them yours, which is on the same page. A request
  without an answer expires after ten minutes. Requests to you are at the top
  of Home and on the Friends page. Accepting a friend request doesn't grant
  access to groups.
- **Create a group** on the same page as joining one. Only the device chosen by
  whoever runs the server can. For a new server, choose **Copy public key**
  under **Settings → Server and network** and follow
  [server setup](GROUPS.md#first-group).
- **Invite somebody.** Owners and moderators choose the group's name, then
  **Invite people**. While you are alone in a group, the start of its channels
  has the same button. **Create and copy** makes a link that works for 1 day,
  or for 1 hour or 7 days if you choose that first, and lets one person in,
  once. It is copied at once, so send it privately. Clarity shows it until you
  leave the page. A server from before these links can't open one. There Clarity
  copies only the code and says where your friend enters it. The list below says
  until when each open invitation works. **Revoke** ends one early.

## Finding your way

The rail on the left holds Home and your groups. Each group reopens the text or
voice channel you last selected on this device. If it's gone, the first text
channel opens, or the first voice channel when there are no text channels.
Returning to a voice channel shows your current call there or offers **Join call**.
The column beside it lists the group's text
and voice channels, and who is in a call. On Home it lists your direct messages
and friends.

Home starts with the requests that wait for your answer, also from people who
want to join the room you have open. Below them are the
open rooms of friends and the calls in your groups, then **Unread** with direct
messages and mentions first, and last what you can start yourself.

The **Friends** page lists who is in a room first, then who is online. Choose
**Join** or **Message** beside a friend, or the menu to pin, rename or remove
them. A friend who is in no group with you shows as a code until you choose
**Add a name**. Only you see that name.

Clarity stays connected on every screen. Going to Home, Friends, Settings or a
room keeps the open conversation, what you were typing and your call. A room
and a call can't run at the same time, so Clarity asks before one ends the
other. Drafts are kept in memory for each conversation. They go when you quit,
change the server or account, or lose access. Quitting asks first if one of them
is a [voice message](#voice-messages).

Changes by others arrive live, with a check every 30 seconds in case one got
lost. When the server can't be reached, a line at the top says so. The last
list stays on screen without anybody online or in a call, because nobody can
tell. Clarity tries again by itself. **Try now** doesn't wait. After a
connection loss, look before you repeat a change, because the server may have
made it. Losing access to a group or conversation closes it, clears its draft
and says why.

A red number stands for what calls you: mentions, direct messages, message
requests, friend requests and people who ask to join your room. A white number
counts other unread messages, and
a bar beside a group in the rail says that it has some. A muted conversation
counts in grey beside its bell, and that number adds to no other. The number on
Home is the sum of the red ones in its sidebar. While you are elsewhere, Home
gets a green mark when a friend has a room open that you could join, or when a
room that you left is still open. A red number takes its place.

Choose the name of a group, or right-click its tile in the rail, to invite
people, open its settings or leave. Owners and moderators add channels with
**+** beside **Text channels** and **Voice channels**. A new text channel opens
right away. The button at the top right shows the members beside the
conversation, or hides them.

**Search** at the top starts with the places you came from and those with
something new. Type to find a group, channel, person, open room, settings
section or command. You can also paste any link of Clarity there, the code of an
invitation or of another device, or a friend code. The arrow keys choose and
Enter opens.

| Keys | What they do |
| --- | --- |
| Ctrl+K | Search everything, or paste a link or code |
| Alt+Up, Alt+Down | The conversation above or below |
| Ctrl+F | Search this conversation |
| Page Up, Page Down | Turn the pages of a conversation |
| Up, Down, Home, End | Go from message to message, once one has the focus |
| Shift+F10 | What you can do with that message |
| Esc | Close the topmost thing, or go back |
| Ctrl+Shift+M, Ctrl+Shift+D | Mute, deafen |
| F11 | Fill the display with a shared screen, or go back |
| Ctrl+N | Create a room |
| Ctrl+Shift+A | Add a friend |
| Ctrl+, | Settings |

## Links from a browser

The page that an invitation opens in a browser offers to **Open it there**, in
the desktop app. On Windows the installed app takes the link. The window that
runs already comes to the front, or Clarity starts. On Linux, start the program
with the link as its argument:

```bash
clarity-gui 'clarity-share:https://<your server>/join#<code>'
```

Clarity shows the same as for a pasted link, and waits for your answer. A link
that you didn't ask for changes nothing. The app never joins a group, links a
device or moves to another server because of one.

Whoever has a link can use it, so Clarity forgets it once you have answered. The
search and the first window hide it like a password. The settings keep a digest
of the last 20 invitations that you used, so their links open the group again.

## Online status

**Show when I'm online or in a call** is part of joining and creating a
group. It starts on. Change it later in the menu of the group or on your own
card in the member list. Choose separately for each group, account and
device. You stay visible while Clarity runs, whatever is on screen. Turn the
switch off on each device you want to hide. Other devices that show you keep
your account online.

A device you link later, and a group you joined before this question
existed, start hidden. Your own row in the member list then says that others
see you as offline.

On a server with calls, **Group settings → Overview** splits the choice in
two, **Show me as online** and **Show which call I'm in**. The second lets
others see you under that voice channel before they join. Turning off the first
clears it. People in the same call can always see you. The list may omit people
who chose privacy.

A person without an online status can be offline, private or blocked. A personal
block hides online status in both directions.

## Direct messages

Choose somebody in the member list or their name in a conversation, then
**Message** on their card. Friends who are in a group with you have the same
button on Friends. You can write once both of you agree. Requests to you are at the
top of Home, with the group you share and the code of the person. Check that
code before you choose **Accept** or **Decline**, because anyone can choose any
name. To block them instead, open the request under **Direct messages**. The
same account on another authorized device can see and change your messages.
**Block** hides the conversation for both of you. Leaving the group does not end
an accepted conversation. See [DM privacy](GROUPS.md#direct-messages).

**End conversation** in the menu of a direct message gives up your account's
access. The other person keeps an archive they can only read, labeled with the
time it ended. If they had the conversation open, **Show messages** opens the
archive. **Erase messages** removes it from the live server. A new conversation
needs both of you to agree again and starts empty.

## Reading and sending messages

Choose a text channel or a direct message. The cursor is in the message box at
once. **Enter** sends and **Shift+Enter** adds a line. Your message shows right
away, and you can keep typing while it is on its way. If it was not sent, it
stays below the others with its text. **Try again** uses its original ID,
**Edit** takes the text back into the message box and **Discard** drops it.
Messages after it wait until you decide. Text that is too long stays in the box,
and the line below says by how much.

**Send** appears as soon as there is something to send. **Up** in an empty box
edits your last message.

The open conversation follows changes within about a second while it is on
screen. With an older server it refreshes every five seconds. Times
are in your time zone. It opens at the latest messages. **New** marks where your
unread messages begin. When that is further up, a button counts them and leads
there. **Jump to latest** leads back.

Badges count unread messages from others. Scroll to the bottom with the window
focused to mark what you see and everything before it read. **Mark as read** in
the menu of the bell also covers unread messages on earlier pages. This updates
all linked devices of the selected account.

Point at a message to react, reply or see **More actions**. A right click offers
the same. The quick reactions take one press, and **Add reaction** opens a panel
with every emoji. Choose a reaction again to take it back. Point at one to see
who chose it. **Edit** beside **Quick reactions** in the panel chooses up to five
that stand beside a message. This device remembers them. An older server takes
five emoji, and one from each account.
Without a mouse, **Shift+Tab** leads from the message box past **+** to the
messages, and the arrow keys go from one to the next. In a message, **Tab** goes
to its links and reactions and **Enter** opens what you can do with it. **Esc**
leads back to the message box.

Web addresses in a message are links that open in your browser. Point at one to
see where it really goes, and right-click it to copy it. A link to a room of the
same server becomes **Join room**, and one into a group **Open invitation**,
which shows the group before you join it. Text between backticks shows as code, and so
do the lines between two rows of three. A few emoji alone show large. Nothing
else in a message is formatted. The chat of a room reads the same way, but there
the link to that very room becomes **Copy invite link**.

**Reply** pins the revision you see. **Cancel reply** keeps the draft. A
message you try again keeps the same reply. Choose the line above an answer to
see the original. One that is gone has no preview. Archives allow reading
replies only.

Search with **Ctrl+F** or the button at the top. The results take the place of
the messages and never mark them read. Older ones load when you scroll up.
**Back to messages** or **Esc** returns to where you were reading. See
[search rules](GROUPS.md) for limits and matching behavior.

Use **Edit** to change one of your own messages or **Delete** to start
a confirmed deletion. If another device changed it first, Clarity loads the
latest messages and keeps your text to copy. A change leaves your draft alone.
Review [who can read stored messages](GROUPS.md#text-channels) before posting.

## Files in chat

Use the smiley in the message box to search all emoji and insert one. Hold Shift
to pick several. You can also type a colon and the start of a word, such as
`:roc`, and choose from the list. A whole word between two colons, such as
`:rocket:`, becomes its emoji at once. The whole app shows emoji in
color with the emoji font of your system. On Linux this needs Noto Color Emoji,
the package `fonts-noto-color-emoji` on Debian and Ubuntu. Without it emoji have
one color.

**GIF** left of the smiley shows what is trending and searches for more. A press
on one sends it at once, with the reply you chose, and leaves your text alone.
Enter in the search leads to the first result, and Enter there sends it. The app
asks only the server of the group, which [passes GIFs on](GROUPS.md#gifs). A
server that doesn't do that has no button, and **Open GIF** in a message opens
the link in your browser. This also goes for older servers.

A GIF plays while it is on screen and the window is in front. Press it to stop
it, and again to go on. Turn off **Play GIFs by themselves** under
**Appearance** in **Settings** to let each one wait for a press. They also wait
when your system asks for less motion. **Copy link** in the menu of the message
copies the address of the GIF.

Choose **+**, then **Attach a file**, for a PNG, JPEG or text file of up to 4 MB
or a [video](#videos). On a server that takes no recordings, **+** opens the file
window at once. You can also drop one file on the window, for the conversation that is
open. Linux desktops with Wayland do not support dropping files yet.

To share a screenshot or copied picture, put the cursor in the message box
of a direct message or group channel and press **Ctrl+V**. Clarity shows a
preview. Screenshots become PNGs. If your file manager supplies a PNG or JPEG
file, Clarity keeps its format.

The message box shows the file size and who can open it. A message takes
one attachment. **Remove file** discards it and keeps your text. When the
file is ready, press **Enter** or choose **Send**, with or without text.
When you answer somebody, the text and the file go as two messages. Linux
requires a desktop file chooser portal. The app keeps a copy in memory until the
file is sent or removed, also while you look at another conversation. **Try
again** sends the same bytes even if the file on disk changed. **Stop sending**
cannot retract a completed upload. It puts a recording of your screen back into
the message box.

The server takes [place and camera data](GROUPS.md#place-and-camera-data) out
of pictures. They show by themselves near the screen, in the
[small version](GROUPS.md#text-channels) that the server makes. Click one to see
the original in the whole window. If the window is too small for all of its
pixels, **Actual size** or a click on the picture shows them one to one. Drag
it, turn the wheel or use the arrow keys to move it. Esc closes it.
**Download** saves a file at its full size under a new name such as
`clarity-<uuid>.png` in Downloads.
Attachments and diagnostic exports use the Windows Downloads known folder
or the Linux XDG download location from `user-dirs.dirs`. Without a system
location, Clarity looks for an existing `Downloads` folder under your home
directory. Set `XDG_DOWNLOAD_DIR` to override the destination on either
platform. The override must be an existing absolute directory. An invalid
override fails the save. Clarity never replaces an existing file.
The app says where it saved a file and never opens it by itself. Point at a
path that is cut to see all of it.
See [file limits and retention](GROUPS.md#text-channels).

### Voice messages

Choose **+**, then **Record a voice message**. A recorder takes the place of the
message box, and the text you wrote there waits. **Send** or Enter sends the
message at once, also while it records. **Stop** ends the recording, so that you
can listen to it first. **Cancel** or Esc throws it away, but Esc closes an open edit
or search first. A recording is over after 10 minutes and then waits for you.

Start to talk when the red dot shows. Until then the recorder waits for your
microphone. The microphone is open only while you see the recorder. Another
channel, another page, a dialog over the conversation, a minimized window and
closing the window end the recording, and what you said until then waits in its
conversation, ready to send. The app does not write it to disk. Quitting asks as
long as the server does not have it.

During a call the recorder mutes your microphone there, and holding F8 does not
open it. You stay muted in the call afterwards. The recorder uses the microphone
and the cleanup from **Settings**.

In a conversation, press play to load a voice message and hear it. Choose a place
on its bars to begin there. The button beside the time switches between 1×, 1.5×
and 2×. One plays at a time, and it plays on while you look at another page. A bar
at the top then says where it is from. Choose that to go back to it, or pause it
there, or stop listening. Closing the window pauses it, and so does recording one of
your own. Nothing plays while you record.
Voice messages have the same [limits and retention](GROUPS.md#text-channels) as
other files. On a computer that lacks a part of GStreamer that recording needs, the
entry is missing from the menu.

### Videos

You can send MP4, MOV and WebM videos of up to 50 MB. Clarity reads how long a
video is and makes a still of it before it waits in the message box. In the
conversation only the still loads by itself. Choose it to load the video and
play it there. Point at the video for its controls, which Tab reaches too. Only
one plays at a time. A video starts from the beginning again after another one
had its turn. It pauses when you minimize the window or close it into the tray.

Clarity plays WebM videos. Those with H.264 or H.265, like most MP4 and MOV
files, need another app: **Open in another app** saves the video in Downloads
under a new name and shows it in the app that your system has for it. Clarity
does that only if the ending and the first bytes of the file are those of a
video, and never with any other file. **Download** only saves it.

### Record your screen

Choose **+**, then **Record your screen**. Pick a screen or a window and, under
**Sound**, an app that plays something. **Include my microphone** is off at
first each time. A bar on every page shows how long it runs and has **Stop**. So
does the menu of the tray icon on Windows. Closing the window into the tray goes
on recording.

A recording ends when you stop it, after 2 minutes, before the file gets too
large for the server, or when what you record is closed. Then you see it,
wherever you are in the app. Nobody else has it before you choose
**Send to #general**. **Record again** replaces it only once the next recording
runs. If you close this look, the recording waits in the message box of its
conversation. No text takes it along. It goes out only after you choose
**Review and send** there and see it once more. If nobody can write in that
conversation any more, **Download** saves it. If the conversation goes away
while a recording waits there, Clarity shows it to you again. Quitting asks as long as the
server does not have it.

You can record during a call, while you share your screen and while a room is
open. Nothing of that stops or changes, and leaving the call does not end the
recording. The voices of the others are never in it. The microphone is an
exception: when you include it, Clarity mutes you in the call, because you speak
to somebody else then. You stay muted afterwards. If you unmute while it
records, the call and the recording both hear you.

If a part of GStreamer that records is missing, **Record your screen** is not in
the menu.

## Conversation notifications

The bell at the top of a conversation selects **All messages**, **Mentions
only** or **Muted**. **Settings → Notifications** lists every conversation with
the same choice. Home lists each conversation with matching activity once
under **Unread**. Type **@** in the message box and choose a name to mention
somebody. See
[how mentions and notifications work](GROUPS.md#mentions-and-notifications).

Under **Settings → Notifications**, turn on **New messages** to receive a
generic activity notice while Clarity is running. This device setting starts
off. It opens one extra authenticated connection for the selected account. It
does not change your presence settings.
The notice says only that you have new messages. It contains no names, channel
titles or message text. Windows uses the tray and Linux uses the desktop
notification portal. The OS may hide or combine notices. A new post does not
raise one while that conversation's latest messages are in view in the focused
window. Settings says when the alert connection has a problem.

Choose **Pause** there to disconnect the alert subscription until you choose
**Resume**, also after a restart. On Windows the menu of the tray icon does the
same with **Notify me of new messages**. Turning **New messages** off hides that
menu item.

In a group, the bell also offers **Mute group on this device**. This silences
the group's text and call alerts. Your unread counts and individual channel
choices stay intact. You can unmute the group from that same menu. In
**Settings → Notifications**, you can also silence a single voice channel
without turning down the voices in it.

**New messages** also covers temporary rooms. Clear **Include room chat** to
exclude them. A room's bell silences just that room until you leave or
turn its alerts back on. Unmuting never announces the backlog.

On Windows, **Notification sounds** sets the level on this device. Choose
**Soft** (the default), **Normal** or **Off**. Choose a cue and use **Preview**
to hear it on your call speakers. **Off** keeps visual notices. To keep
sounds for calls and sharing while silencing messages, turn off **Play
message sounds**. Clarity limits bursts of sounds.

While sharing, open the eye button to see who's watching. A live room lists
connected guests. A call lists people who chose your screen, even if it's in
a separate window. On older servers, the list may be unavailable. Under
**Call and sharing sounds**, choose whether to hear a viewer arrive or
leave, a call member join or leave, or a screen start or end. Windows
banners for viewers have separate switches.

Clarity stays silent while you are deafened, a call connects, a room you
watch is muted or turned down to zero, you record a message or you share
all computer sound. Muting just your microphone still lets you listen.
Automatic sounds also check whether Windows is accepting notifications.

The notices about rooms have switches of their own on the same page. **Somebody
asks to join my room** starts on, because people wait for your answer. It says
so once while you are not looking at Clarity, and not more than once a minute.
It names nobody.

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

Choose the group's name, then **Group settings**. Owners and moderators find
channels, members, invitations and bans there. Everybody can leave under
**Danger zone**. Owners also give the group to somebody else or delete it
there.

Names change in their place. Owners choose **Rename** beside the group. The
pencil beside a channel does the same for its name. Type, then press **Enter**,
or **Esc** to keep the old name. To add channels, type a name in the last row of
the text or the voice channels and press **Enter**. The cursor stays there for
the next one.

Anything that can't be undone, or that gives power away, asks first and says
what will be lost. See [group permissions](GROUPS.md) for the effects of
removal and transfer.

## Voice

Choose a voice channel to join its call. You start muted. The call keeps
running on every screen, with its controls at the foot of the sidebar. Choose
another voice channel to move there. Deafen stays on if you enabled it.
Clarity asks first if moving stops a screen you share, and
before a room ends your call or a call ends your room.
If access is denied or the channel is full, you stay disconnected. Your server
has to [enable voice](VOICE-LAB.md#opt-in-clarity-integration).

Microphones and watched screens start peer to peer. The first viewer starts
the screen upload, including its sound. The last viewer leaving stops it.
When several copies strain your upload, Clarity can send one copy through
the server to those listeners or viewers. Other connections can stay direct.

Open the call's audio settings to see how media travels. **Use the server
for this call** selects forwarding in both directions, including for people
with older apps. **Always relay through my server** in Settings sets the
default for future calls. The server operator can access forwarded media.
Avoid capturing system audio from another app during a call because it can
include the call.

**Leave call**, changing the server or switching accounts ends the call. So does
leaving or deleting its group, and the question before that says so. If a
call ends by itself, the sidebar says so. Open it to see why or to choose
**Join again**.

The buttons mute, deafen, share your screen, open the audio settings and leave.
**Unmute** speaks through the chosen microphone. **Mute** stops sending your
voice. If the microphone cannot start, or is unplugged while it is open, you can
keep listening and try again. **Deafen** silences incoming voice and mutes your microphone.
**Undeafen** restores incoming voice and keeps your microphone muted.

The buttons at the top right show the group's chat or its members beside the
call. In a wide window the chat is there until you watch a screen.

Choose a person in the call, or right-click them, to adjust their volume
between 0% and 200% or to select **Mute for me**. Release the slider to apply
the level. Clarity remembers it on this device for your account by the person's
friend code, including in other calls and after restarting. Choose 100% to
restore the default. **Unmute for me** restores the previous level. Muting
someone ends when either of you leaves. Names come from your
contacts when available. A muted microphone includes listen-only participants.
A highlighted person is speaking. You are highlighted too, as soon as the others
can hear you speak. Speech is detected locally after your volume
adjustment and follows the audio playback clock. The highlight fades after
200 ms without speech. Muting someone, setting their volume to zero or
deafening clears it. Quiet voices can go
undetected and background voices can trigger it. Detection never controls
microphone access or suppresses playback.

#### Microphone and speakers

**Settings → Voice and audio** and the audio settings of a call list your
microphones and speakers. **System default** follows the system. A device you
plug in shows up within a few seconds. A choice takes effect right away, also
during a call, and is kept on this computer.

If the chosen speakers or microphone are disconnected, the call goes on. Clarity
never picks another device for you, so nobody in the room hears what was meant
for a headset. You hear the call again once the speakers are back or you chose
others. A lost microphone mutes you. Connect it or choose another, then unmute.
The call says so on its page, over a shared screen that fills the display or has
its own window, and beside **Leave call** in the sidebar.

**Test** opens the chosen microphone and shows how loud you are for up to ten
seconds. The test discards samples locally without playback or upload. It stops
when you leave the page or join a call. **Play sound** plays two soft notes
through the chosen speakers and says so if they don't play.

Where GStreamer's `webrtcdsp` plugin is available, three things clean up your
microphone. **Noise suppression** reduces steady background sounds,
**Automatic volume** evens out your level, and **Echo cancellation** takes out
what your speakers play of the others. All three start on. They leave incoming
audio and screen sharing alone. The test has no playback, so it skips echo
cancellation. Use headphones if other people still hear themselves.

#### Push to talk

Turn on **Push to talk** under **Settings → Voice and audio** or in the audio
settings of a call. Clarity remembers it on this computer. In a call it mutes you.
Hold **F8** to speak and release it to mute. The first press connects the
publisher, so wait for the microphone to open before speaking. Losing Clarity
focus cancels a focused hold. If you held F8 during a dialog, a focus change or
before the call was connected, release F8 in Clarity and press again. The call
says so. Turning off push to talk also releases the microphone.

On Windows, closing the window keeps Clarity and your call running in the
system tray. The icon's tooltip shows whether your microphone is on and
whether you are sharing or recording your screen. Its menu offers **Mute**,
**Stop sharing**, **Stop recording**, **Leave call** and **Quit Clarity Share**. Choose **Open Clarity
Share** to unmute. To quit with the window instead, turn off **Keep running
when I close the window** under **Settings → Startup and window**. Clarity
asks before quitting ends a call or loses a voice message.

On Windows, **Use F8 in every app** lets you press F8 while a game
has focus. During a call this reserves the key system-wide. Switch to the
game before pressing the key. If another app has it, F8 works only while Clarity
is in front, and the call says **Hold F8 in Clarity Share to talk**. A
Clarity dialog releases the key. The shortcut works again once it closes.

On Linux, select **Use a shortcut in every app** on desktops with the
GlobalShortcuts portal. Approve the system prompt if shown. Clarity
requests F8 when you join a call and shows the actual binding chosen by the
desktop. A cancelled request or changed binding returns to focused F8. A global
press ends on release, when Clarity loses focus, or after 60 seconds.
The portal cannot report switches between other applications. Release
the key before switching games. Leaving ends the shortcut session. The
desktop can remember the binding, or ask again in your next call.

#### Share a screen

Choose **Share screen** in the call. Everyone in it can watch and hear included
sound. You can share without opening a microphone. Muting or deafening
leaves both screen and application audio running.

Click a screen or a window to choose it, then **Start sharing**. A double click
does both. On Linux the system's own picker opens
for that. On Windows the pictures show what each one looked like when the picker
opened. They stay on your computer and are gone when it closes. A minimized window
has to be open before you can share it. What you shared last comes first.

Choose what goes with it below. **Text** keeps letters sharp and **Motion** keeps
films and games smooth. The choice starts with the one in **Settings → Screen
sharing**. Sharing starts without sound. To include some, play it in
the application and select that app under **Sound**.
The sound is independent of the window you pick.
On supported Windows systems the selected process and its children
are audible, potentially including other tabs. Linux shares one PipeWire
playback stream. Clarity and Discord are filtered from the list. If the
selection disappears before capture starts, choose a source again.

While you share, the call shows you the same picture as the others, or the last
one while you pause. It says what you share and whether a sound goes along, and from
which app. When you watch somebody else, it stands in for your
avatar. Choose it to pause, change or stop.

If GStreamer lacks the part that captures screens or every encoder, or a Linux
desktop has no portal for screen sharing, **Share screen** says so and what to install.
On Windows, Smart App Control can block these parts while calls work. **Share
screen** then says that, and you can still share from Clarity in the browser.

Clarity uses hardware AV1 where available. It probes NVENC. If the probe fails
or the encoder cannot send packets, it retries with software VP8. If someone
cannot see your screen, choose **Change source**, turn on **Compatible video** under
**More options** and pick what to share again.

**Pause** stops sending frames and sound while retaining capture.
**Resume** continues with the same source. **Change source** picks something else to
share. Everyone keeps seeing the old source until the new one is ready, and
people who watch need to do nothing. During a pause the new one is shown right
away. Cancelling changes nothing. The sound stays chosen until you choose another one
or **No sound**. If its app has ended it, the picker says so. **Compatible video**
starts a new share instead, and everyone has to press **Watch** again.
**Stop sharing** releases capture. Closing the window you share ends the share, and
so does a lost connection. The call tells you, and nothing is shared again until you
choose it.

#### Watch a screen

Choose **Watch** on a participant who shares their screen. You can
watch up to four screens at once. Watching a fifth asks which one to replace. The desktop client receives VP8 or AV1 video and
optional shared sound alongside the call's microphone audio.

Chrome and Edge show VP8 from a call in slightly different colors, whoever sent it.
A pure red looks a little darker. The call server leaves out the note that says which
colors a picture has. AV1 is exact, and so is everything in a room.

The screen takes all the room there is, and the people in the call stand where it
leaves some. Move the pointer over it for its controls. They go away
after a moment. A right click or Shift+F10 opens the same commands as a menu.

Double-click the screen or press **F11** to fill the display with it. **Esc**, F11 or
another double click goes back. Only the picture is there then. The pointer and the
controls come back with any movement or key.

When the presenter includes sound, its volume goes from 0% to 100%, and
**Mute this screen** silences it. Release the slider to apply changes. **Unmute this
screen** restores the previous level. These controls affect only that screen.
**Deafen** silences all watched screens and incoming voice.
The level survives a pause or replacement of the audio track.
Starting a new viewing session resets it to 100%.

**Save bandwidth** under **Picture quality** requests the lowest-rate
available video layer. Browser HD text may keep the same dimensions
and reduce the frame rate. Without it the relay chooses up to full size.
The desktop client can temporarily lower that ceiling for an individual
screen after video loss that it couldn't repair, or for all automatic
screens when an audible microphone loses packets. The controls show the
reason. A source with only one layer may stay at the same size.

The readout shows decoded dimensions, decoded frames per second and
incoming video bitrate including RTP headers. Loss estimates use gaps
after the jitter buffer, so a packet that was sent again in time doesn't
count. Short samples omit the percentage. These measurements stay on
your device.

**Picture in picture** opens a small resizable window that starts on top.
Choose it on each person's screen to float up to four pictures at once. They
start in separate corners. Move them wherever you like. Each has its own
**Keep on top**, **Bring back to the call** and **Stop watching** controls.
Choose **More** or use the screen's menu if space is tight.

**Open in a window** moves a screen to a larger window, which stays open on
every screen of the app. It can fill the display too, and **Keep on top** holds it
above other windows. Close that window or choose **Bring back to the call** to return
it. The person in the call has **Bring back** and **Stop watching** too. **Stop watching** releases the video subscription. A pause
and another source of the same share keep your selection. After a call reconnect, or
when somebody stopped and shares anew, choose **Watch** again. Leaving a channel clears
all selections.

#### Device availability

The lists show WASAPI endpoints on Windows and PulseAudio endpoints
on Linux. A microphone or speakers chosen by name are never swapped for
others.

**System default** follows the operating system, which may change the
device behind it without warning. Mute and deafen before switching headsets.
Use headphones to avoid feeding speaker output into the microphone.

Windows reports a device that is gone. On Linux the sound server moves the
sound to another one without a word, so Clarity looks for devices chosen by name
before it opens them and every two seconds of the call. The first **Unmute** after
joining or after another choice can wait a moment for that. A loss can take two
seconds to show, and a brief one can go unnoticed. If the sound server itself stops,
the call ends.

If an established call loses its connection, Clarity tries to rejoin
for up to one minute. **Leave call** cancels retries. Each attempt
requests fresh access. Successful recovery keeps the microphone muted,
restores deafen and preserves local mutes for participants who stayed
connected. Returning participants use their saved volume. If you were
speaking, the call and the sidebar say that you are
back and muted. Choose **Unmute** to speak again.
Push to talk goes on too, also in other apps. If you held the key when the
connection was lost, release it and press it again.
An initial join failure or denied access ends the attempt.

While you speak, the desktop app checks packet loss reported by the
voice server every two seconds. The Opus target can fall from 32 to
24 or 16 kbps and recovers in steps. Missing reports leave the target
unchanged. This measures the link to the voice server. A listener's
separate network problems may still interrupt what they hear.

## Blocked people

**Settings → Privacy** lists the people you blocked. Enter a friend code there,
or choose **Block** in the menu of a group member or a direct message. Clarity
shows whom you are about to block and asks first.

Each group account can block up to 64 codes. A block hides direct messages,
presence, friend requests and hosted room updates in both directions, and ends
a call you are in together. Shared group
membership stays visible and guest links still work. On a linked device, the
list belongs to the account whose groups you use. Adding a block requires
a group or an accepted direct message. Existing blocks remain after leaving the
last group. You can still review and remove them.

## Linked devices

1. On the device that has your groups, the primary, open **Settings → Linked
   devices** and choose **Link a device**. It shows one code in three forms: a
   QR code, ten characters such as `K7QM4-RTX9P`, and a link. The code lets in
   one device and lasts ten minutes. Show it to nobody else. The other device
   will have your membership privileges, including the ability to transfer
   ownership and delete groups you own, and can read your direct messages.
2. On a phone, scan the QR code with the camera. On another computer, enter the
   code under **Settings → Linked devices → Use the groups of another device**
   and choose **Link this device**. The search and **Join with a link or code**
   take the code and the link too, and ask first. Where Clarity is new, paste
   the link in its first window. You need no name then, because the device takes
   the one you use already. Without the link, enter the address of your server
   there and the code afterwards. A device that is linked can take the code of
   another one. Then it uses the groups of that one instead.
3. The primary says by itself when the other device is linked. The other device
   shows the groups of the primary while its own key continues to sign requests.
   Friends and presence keep using its own identity.
4. Choose **Use this device's own groups** to switch back. Clarity keeps
   the choice in this device's settings, together with the server address and
   the device's own public key, and uses it again after a restart. It
   holds no secret. Clarity forgets it when the server address or this
   device's identity changes, when you switch back, and when the
   server says that the device has no access any more. A device that uses a
   recovered account asks before it switches back, because only a recovery code
   brings that account to it again.
5. Only the primary can review or remove devices, under **Devices with
   access**. The list shows what each device calls itself, such as "Windows
   computer", and the friend code that you see on that device. **Remove** asks
   first and repeats that code. A removed device loses access on the next
   request, and its own page says so. It comes back only with a new code.

A server from before these codes can't link another device from the desktop. The
page says so in place of the button. Devices that were linked before keep their
access.

## Recover a group account

1. While the primary is available and belongs to a group, open **Settings →
   Account recovery** and choose **Make a new code**. It replaces any older
   code at once.
2. Save **both** the recovery code and the account code in secure offline
   storage. Anyone with the recovery code can take control of your groups. The
   account code is a public key and no secret. Clear clipboard history and
   choose **I saved them**. Clarity cannot show the recovery code again.
3. On a replacement device that uses its own groups, enter the
   saved recovery code under **Recover an account here**, choose **Recover**
   and confirm. A code works once.
   Recovery retires the old controller, removes linked devices and cancels
   outstanding invitations issued by that account. It preserves group roles.
   It does not restore your local signing key, friends or presence identity.
4. The replacement device keeps using the account after a restart. If the
   recovery reply was lost, or after you changed the server address and
   changed it back, enter the saved account code there in place of the recovery
   code. Check your groups before you repeat an
   action that timed out. The controller can now authorize devices and make a fresh
   recovery code. Save the new code offline. Ordinary linked devices cannot
   perform these administrative actions.
