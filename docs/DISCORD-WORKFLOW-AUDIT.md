# Clarity workflow review against Discord

24 December 2026 · Clarity main at 8568142 · Windows desktop and Chromium

## Recommendation

Give returning members a conversation to come back to. Keep the guest link as a short, independent path. A person arriving to watch a demo should never have to learn what a group, friend code or device identity is.

Clarity's desktop group view is the best starting point. Weekend crew stays selected, #general has a title and a composer, and Mara is visible under Lounge. Web users doing the same job get a long account and group management form. Use the desktop interaction model on both clients. Keep the lighthouse, restrained palette, text and motion presets, guest admission and viewer diagnostics.

## Fix first

### 1. Make stopping a share reliable

In the normal desktop presenter capture at 2040 × 1308, Chat draws directly over Stop sharing. Diagnostics touches the same label. In the header, Copy link covers part of the sharing status. Theatre mode has enough space. The problem occurs with ordinary demo content and the right panel open. The captures establish a visual collision. I did not test which action receives the overlapping click.

Reserve space for Stop sharing, Pause and the active source first. Keep Chat and Diagnostics in the panel tabs when it is open. Collapse secondary actions into More before controls intersect. Show Close room for everyone separately from stopping video. Explain what Leave does for a host before committing the action.

**Verify** with Chat and Diagnostics open, theatre on and off, at minimum window width and 100%, 125% and 150% scaling. Check keyboard focus and click targets independently. Stopping video must leave chat available. See [presenter controls](https://github.com/itsjamie/clarity/blob/8568142768780e8296989c495ed94f731c8353ad/crates/clarity-desktop/src/room.rs#L1707) and [header](https://github.com/itsjamie/clarity/blob/8568142768780e8296989c495ed94f731c8353ad/crates/clarity-desktop/src/room.rs#L1495).

### 2. Correct the privacy promise before anyone sends a message

[Web onboarding](https://github.com/itsjamie/clarity/blob/8568142768780e8296989c495ed94f731c8353ad/web/src/app/routes/onboarding-route.tsx#L85) says “Screens and chat go peer to peer and are never stored.” The [group and DM composer](https://github.com/itsjamie/clarity/blob/8568142768780e8296989c495ed94f731c8353ad/web/src/app/routes/groups-route.tsx#L574) says the server retains messages and the operator can read them. The desktop group chat warns about retention too. A new user has no reason to assume “chat” means only temporary rooms.

Suggested onboarding copy — **“Room chat disappears when the room ends. Group messages and DMs are saved on this server.”** Keep the audience disclosure by the composer, including future members and the operator. Give each conversation a short, consistent label such as “Temporary room chat” or “Saved on this server.”

**Verify** that a first-time user can tell who can read a message and whether it survives the session before sending in each context. Check attachments separately because their retention differs.

### 3. Open a channel as its own workspace

At 1280 × 720 the new Studio group's page was 1,898 px tall. The sidebar had a useful #general shortcut. The main area began with server setup, recovery, linked devices, join/create forms and personal blocks. Opening general expanded a form in place, with the message field roughly 1,650 px from the document top. This is a document measurement, not a count of manual scrolls. At 390 px wide the same setup sections still precede chat.

Make selecting a channel replace the main pane with its title, history and anchored composer. Put notifications and channel management in the header menu, recovery and devices in Settings, and blocks in Privacy. Leave a visible route to report or block from the member menu. Keep Join and Create prominent for people without groups. On mobile, use a channel list followed by a full conversation with Back.

**Verify** by creating a group, opening general, sending, switching channels and returning. The selected channel and composer should be visible without scrolling through settings. Restore the draft and reading position. Test with the mobile keyboard open. See [groups route](https://github.com/itsjamie/clarity/blob/8568142768780e8296989c495ed94f731c8353ad/web/src/app/routes/groups-route.tsx#L210) and [inline chat](https://github.com/itsjamie/clarity/blob/8568142768780e8296989c495ed94f731c8353ad/web/src/app/routes/groups-route.tsx#L700).

## Screen-by-screen notes

| Surface | What I found | Recommended change |
| --- | --- | --- |
| Windows setup, code review | The first choice explains a 541 MB runtime, MSVC architecture and a DLL filename. | Keep size, provider and consent visible. Lead with what setup enables. Put the DLL instructions behind “Use an existing installation”. Show a retry path for failed verification. |
| First run | Desktop asks for a server beside the name. Web explains a key pair and offers “Create my identity”. | Use “What should we call you?” and “Continue” across clients. Show the destination server by name with Change. Use “Ask your host for the server address” when unconfigured. Keep guest access visible. |
| Home and navigation | Desktop repeats Mara's live room in the rail and body while the largest card invites setup. Web Home says “Nothing live yet” even when there is a group to return to. | Lead with active shares, unread conversations and the last channel. Retire the setup card once it stops helping. Keep the rail for switching. |
| Command palette | Desktop includes Open groups. The web palette showed four actions without Groups even after creating Studio. | Index group names, channels and accepted DMs. Show the parent group for duplicate channel names. Hide Ctrl+K hints on touch-only devices. |
| Friends and requests | Desktop navigation says “Add a friend” even when managing requests. Web puts “Rotate” next to Copy code despite consequences for identity and group access. | Use Friends with a pending count, then Add friend and Requests. Keep Copy prominent. Move identity replacement into Settings with an impact summary. Distinguish replacing an identity from changing a public code. |
| Group discovery | Desktop's empty Groups view explains selecting channels that do not yet exist. The web creation form mentions a creator key. | Lead with “Paste a group invitation”. Show creation according to permission and tell people who can invite them. Explain text and voice after joining. |
| Group chat and DMs | Desktop has a familiar channel rail. Each demo message repeats the sender and a full UTC timestamp. Web DM instructions refer to Request DM on another member. | Group consecutive posts, use local times and day dividers, preserve exact time on demand. Put requests and recent DMs together, with accept and block available before opening a conversation. Preserve consent. |
| Voice and group sharing, partial review | Desktop shows “Join · Lounge” with participants. The [share control](https://github.com/itsjamie/clarity/blob/8568142768780e8296989c495ed94f731c8353ad/crates/clarity-desktop/src/group_share.rs#L263) expands into encoder choices and a second Share screen button. The test web server had voice disabled. | Keep participant names and muted entry. Make one Share screen action open source selection. Default to Auto, with VP8 under compatibility. Verify that mute, deafen, sharing status and disconnect remain reachable while reading another channel. |
| Create, join and busy dialogs | Desktop separates Join by link from the group invitation field. Already hosting offers a useful return action. Web /welcome leads with “Share the pixels that matter.” The primary action falls below the initial viewport at both tested widths. | Label inputs “Room link” and “Group invitation code”. Recognize a misplaced invite and offer the right destination. Preserve the return action. Lead the web setup with audience, profile and Open room. Move marketing below it. |
| Source picker and Quick Share | Windows lists displays and windows by title. The Quick Share settings explain that anyone with the link can watch. | Show the selected source, audio scope and audience together before starting. Separate whole-display choices visually. Repeat the audience in the Quick Share activation feedback and provide an immediate stop action. |
| Empty, ready and picking room | The empty desktop room is a dead end with Home and Create. The ready stage is a large striped placeholder. | Restore the current session when possible. Otherwise offer Join by link too. Put Choose a screen in the stage with “No one can see your screen yet”. Keep Cancel while picking. |
| Guest join, approval and idle | Guest entry works without onboarding. “No SDP or media is exchanged” asks a waiting guest to understand signaling. The host gets a compact approval prompt. | Say “Your request was sent. You’ll see the screen once the presenter approves and starts sharing.” Offer Cancel. After approval say “You’re in. Waiting for the presenter to share.” Keep the approval prompt identifiable in theatre. |
| Live presenter and theatre | Web confirms “Guest received your video” and warns separately about missing audio. The narrow presenter shows eight header actions plus capture tuning. Theatre restores space on desktop. | Preserve delivery feedback. Show audience, source, audio and Stop at a glance. Move resolution, codec and adaptive controls behind Quality. Give missing audio a concrete recovery action where supported. |
| Viewer and chat | Web shows Chat in the header, stage controls and tab strip on narrow screens. Fit, Fill and 1:1 are valuable for small text. | Give chat one toggle with unread count. Preserve zoom and fullscreen. Make the stream the default mobile focus and reveal chat on demand. |
| Diagnostics and Room tabs | Web shows upload and connection information in both tabs. Native diagnostics give per-viewer figures. | Put audience, invitations and access in Room. Keep detailed measurements in Diagnostics. Summarize problems in plain language and name the affected viewer. Keep redacted export. |
| Connection loss and return | Desktop recovery can show “Watching”, “Reconnecting…” and “Waiting for video…” together. Presenter absence, signaling loss and failed media have different recovery paths. | When playback stalls, prioritize “Reconnecting video” with Retry. If video continues, say “Video playing · reconnecting to room”. Say explicitly when only the presenter is away. Avoid competing status labels. |
| Denied, failed, closing and ended | Desktop distinguishes denial, failure, normal end and an unconfirmed close. Most paths offer only Back to home. | Keep denial final. Offer Retry for a recoverable open failure. For an unconfirmed close, explain whether capture has stopped and what remains uncertain. Return group members to their previous channel. |
| Settings | Desktop uses one long page for profile, notifications, sharing, shortcuts, Windows and network. Web uses different naming and places technical capture defaults near identity. | Add jump links for Profile, Privacy & devices, Notifications, Voice & sharing and Advanced. Put platform-specific options only where supported. Show the active server and connection in familiar language. |

## Discord reference and boundaries

Discord's [beginner guide](https://support.discord.com/hc/en-us/articles/360045138571-Beginner-s-Guide-to-Discord) describes choosing a community, seeing its channels and joining people already in voice. Its [voice-channel chat guide](https://support.discord.com/hc/en-us/articles/4412085582359-Text-Channels-Text-Chat-In-Voice-Channels) keeps conversation attached to the call. Its [Go Live guide](https://support.discord.com/hc/en-us/articles/360040816151-Go-Live-and-Screen-Share) connects source selection, audience, stream controls and watching. Borrow that continuity. Keep Clarity's independent browser link, explicit approval, high-detail viewing and privacy controls.

This is an expert walkthrough against documented Discord workflows. No live Discord session or user study was conducted. The review covered the eight web routes, selected 390 × 844 layouts, native demo scenes and a local two-browser approval and synthetic video session. Native scenes exercise real layouts with seeded data. The native live preview had no real video frames. The local browser run used a test creator identity and voice was disabled. Windows setup, active group voice, DM consent, device recovery, moderation and OS tray behavior need a separate interactive pass. Individual error variants, keyboard navigation, contrast and screen-reader behavior were not exhaustively tested.
