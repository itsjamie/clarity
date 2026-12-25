# What became of the workflow review

On 24 December 2026 the [workflow review](DISCORD-WORKFLOW-AUDIT.md) compared Clarity with Discord, screen by screen. Both apps were rebuilt after it. This page says for every recommendation what they do now, what came in addition, and which tests notice when that breaks. How the apps work is in [GROUPS.md](GROUPS.md) for the browser, [NATIVE-GROUPS.md](NATIVE-GROUPS.md) for the desktop and [STATE-MACHINES.md](STATE-MACHINES.md) for everything with a state.

Names in quotes are end-to-end tests in `web/tests` or unit tests beside the browser code. Names with underscores are Rust tests of the desktop app, its setup or the server.

## Desktop window and text size

In Settings, open Appearance and choose Zoom to enlarge the entire app.
Use `Ctrl +` and `Ctrl -` to change sizes. `Ctrl 0` resets zoom to 100%. If the
window is too small, the app temporarily uses a smaller size and restores
your choice when you make the window larger. On Windows the app reopens
on the previous display if it is still connected.

The tests `the_zoom_says_when_the_window_has_no_room_for_it` and
`a_window_comes_back_where_it_was` cover these settings.

## Keyboard and touch

On the desktop, Tab enters a group of choices once. Arrow keys change the
choice and Home and End go to the first and last available options. In a
browser, **Skip to content** moves past the sidebar. Search stays available
above the desktop browser's list of channels or settings.

On a phone, the welcome page waits for a tap before opening the keyboard.
The friend code and its Copy button can use separate lines. When larger text
would crowd the bottom tabs, they use two rows. In a conversation, Return
adds a line on touch screens. On a computer, Shift+Return adds a line and
Return sends. If a message being answered changes, the composer explains how
to keep the draft and cancel the reply.

When a browser shows a shared screen, focus the picture and press Enter to
zoom, use the arrow keys to move around, and press Enter again to return.
Shift+Enter points at the center of the view. The **Move panel** menu puts
floating chat in any corner without dragging it over the room controls.

## Fix first

| The review asked for | What the apps do now | Tests |
| --- | --- | --- |
| A share that can always be stopped | One bar under the picture holds the controls of a share, with Stop sharing at its end, also in theatre. When space runs out, words leave the bar and buttons stay. Closing the room is in the menu of the room and asks first. Chat goes on after a stop. | `stop_is_in_reach_with_any_tab_and_in_theatre_at_every_scale`, `the_bar_drops_words_before_it_gets_too_narrow`, "keeps the word for stopping when the others are only icons" |
| A true promise about privacy, before the first message | The line under every message box says who can read a message and whether it stays. A file says who can open it, and for how long, before it goes. The browser says the same at the first start, the desktop in Settings under Privacy. | "says who can open a file before it goes, and lets the message with it say that it arrived", `file_review_names_the_audience_and_expiry_before_send_and_retry` |
| A channel as a page of its own | The conversation fills the page beside the list of channels, with the message box in view. Search, notifications and members are in its header. Devices, recovery and blocks are in Settings. A phone shows the list first and then the conversation, with Back between them. A draft and the place where somebody was reading are kept. | "channel workspace keeps the composer in view and restores drafts across switches", "touch search opens the right general and keeps Send above a visual keyboard", `every_way_to_a_conversation_shows_its_composer_with_the_cursor_in_it` |

## Screen by screen

| Surface | What the apps do now | Tests |
| --- | --- | --- |
| Windows setup | One window says what Clarity needs, who makes it and how large it is, and asks before it downloads anything. An existing copy can be chosen instead. A download goes on where it stopped, and only the expected file is run. Every problem has a way on. | `a_failure_in_any_step_asks_what_to_do`, `a_dropped_download_continues_where_it_stopped`, `only_the_expected_file_may_run`, `every_problem_offers_a_way_on_and_never_downloads_what_is_here` |
| First run | "What should we call you?" and Continue in both apps. The desktop also asks for the link that a friend sent, and goes where it leads. It asks for no server that it knows, and tells guests that a room link opens in the browser. | `the_first_run_goes_on_without_a_link_where_the_server_is_known`, `the_first_run_points_at_what_is_missing_until_it_changes`, "says who sees the name before asking for it" |
| Home and navigation | Requests come first, followed by current activity, unread conversations and ways to start something. **Show more** reveals conversations after the first eight. Mentions and direct messages come first. | `home_starts_with_who_waits_for_an_answer_and_takes_it_there`, `home_puts_mentions_and_direct_messages_first_and_can_open_the_rest`, "a keyboard can skip the sidebar and return from search without losing its place" |
| Command palette | Search finds places, people and commands. Clear returns focus to the field. Cancel closes the search. A pasted link or code waits for review. On phones, searching for **Create a room** explains that sharing requires a computer. | `it_finds_places_people_settings_and_commands_by_name`, `a_pasted_group_code_is_shown_for_review_and_joins_nothing_by_itself`, "touch search opens the right general and keeps Send above a visual keyboard" |
| Friends and requests | Friends counts the requests and has the field for a code, the requests and the friends on one page. Replacing an identity is in Settings, says what is lost and starts at Cancel. | `a_friend_is_added_by_code_with_a_name_and_the_cursor_waits_for_the_next`, "admits a selected friend after mutual contact confirmation", "identity replacement is isolated in Settings and defaults to Cancel" |
| Group discovery | "Add a group" starts with the field for an invitation. A page of its own says who invited you and to which group before you join. Creating a group stands beside the field for people who may. Whoever may not reads that a link from a friend gets them in, and nothing about keys. | `an_invitation_is_pasted_reviewed_and_used_without_the_mouse`, `whoever_may_not_create_a_group_reads_how_they_get_into_one`, "create a group, join from another profile and revoke live access" |
| Group chat and direct messages | Messages of one person within five minutes stand together, days are divided, and times are local. A request for a conversation says who asks and from where, and can be accepted, declined or blocked before anything opens. | "groups messages of one person within five minutes", `messages_restart_sender_at_local_midnight_unread_or_five_minutes`, `direct_request_offers_block_before_consent_and_chat_opens_only_after_accepting`, "direct chat needs consent, survives offline delivery and closes on either block" |
| Voice and group sharing | People join muted. Share screen opens the choice of a source at once. Mute, deafen, share and leave stay in the sidebar on every page. | `switching_text_keeps_the_same_call_and_clickable_capture_controls`, `the_call_stands_above_your_name_on_every_screen_and_its_words_lead_back`, "touch viewer searches chat, joins voice and recovers playback after backgrounding" |
| Create, join and busy | Whatever would end a call or a room asks first, and a no leads back to where somebody was. | `every_way_into_a_room_asks_before_the_call_ends`, `every_way_into_a_call_asks_before_a_watched_room_is_left`, "guest setup puts access, profile and Create room above the fold" |
| Source picker and Quick Share | Screens and windows are apart, sound is chosen in the same place, and the sentence under the title says who will see it. Nothing starts without a press on Start sharing. Quick Share says in its settings and in its notice that anybody with the link can watch, and the tray icon stops it. | `failed_replacement_preserves_the_active_name_until_an_applied_swap_or_stop`, `windows_tray_stops_sharing_without_copying_the_link_or_closing_the_room` (by hand) |
| Empty, ready and picking | A page without a room offers to open or to join one. An open room starts with Share screen and says who could watch. Cancelling the choice of a source leaves the room as it was. | `without_a_room_the_keyboard_can_open_or_join_one`, `the_keyboard_opens_it_and_leaves_without_a_capture`, "waits for the picker of the browser" |
| Guest join, approval and idle | Guests can cancel while waiting. Requests appear above the picture. More than three collapse into one line. Requests without a proven friend code say **Unverified**. Both answers describe who is asking, even when names match. Hosts can also answer from desktop Home. | `a_screen_reader_hears_who_is_at_the_door_before_the_answers`, `whoever_asks_to_come_in_is_seen_from_every_page_and_answered_on_home`, "a guest can cancel a pending request without creating an identity", "distinguishes people with the same name on both admission controls" |
| Live presenter and theatre | The header names what is shared and how many people are here. Quality has a button of its own. A source without sound says what helps. | "names what is shared without the internal id of the browser", "shows once per source, and only while sound is wanted", "tells who was the first to see the screen, for as long as it gets through" |
| Viewer and chat | Chat has one button with a count of what was not seen. Fit, Fill and actual size stay, and a click on the picture goes to actual size and back. | "counts what was said while the chat was out of sight, until it is shown", "goes to actual size with a press, and back to where it was with the next", `a_click_on_the_picture_zooms_and_with_the_pointer_shows_the_place` |
| Diagnostics and Room | People says in words how each connection is. Stats holds the measurements and the report, which leaves out names and secrets. | `technical_facts_are_in_stats_and_access_is_in_the_details`, `reports_keep_metrics_without_viewer_names_peer_ids_or_room_codes`, "is everything that is measured together", "keeps diagnostic codes while removing free-form errors and nested identities" |
| Connection loss and return | One message at a time, about the thing that explains the others: the picture, the server or the presenter. What still works goes on. A picture comes back by itself after the page of the presenter was loaded again and after a computer slept. | "gives one reason for a still stage, the one that explains the others", "keeps the picture and names the trouble when only the server is out of reach", "the picture comes back after the computer of the presenter or a viewer slept", "native viewer waits while the presenter loads the page again" |
| Denied, failed, closing and ended | Every end says why, and offers another try only where that can work. Members of a group return to the conversation they came from. | "says how it ended, and offers another try only where that can work", `every_state_of_your_room_says_one_thing_and_offers_what_applies`, `a_room_returns_to_the_conversation_even_after_a_look_at_another` |
| Settings | The same sections with the same names in both apps. A change counts at once, and one that could not be saved says so. | "settings open the requested account controls, also from their old addresses", `a_setting_that_was_not_saved_says_so_on_every_page_until_it_is` |

## New since the review

The review did not ask for these. They are in both apps unless the row says otherwise.

| What is new | What the apps do now | Tests |
| --- | --- | --- |
| Invitations as links | An invitation is a link that works once, for one person. It opens in the browser, on a phone too, or in the desktop app, and says who invites and to which group. Nobody joins before they press Join group. | "a new friend joins from a link on a phone", `it_says_who_invites_and_to_what`, `whoever_is_in_the_group_goes_there_and_joins_nothing`, `an_invitation_shows_where_it_leads_until_it_ends_for_any_reason` |
| Linking a device | "Link a device" shows a QR code for a camera and the same code to type in. It works once, for ten minutes. The other device says what will change on it and asks before it is linked. | "a phone links itself with the code of another device", `a_code_shows_for_people_and_for_a_camera`, `a_link_is_used_only_after_a_yes` |
| Reactions | Pointing at a message shows its tools: five quick reactions, which everybody can choose for themselves, and a smile with every emoji. On a phone they are in the menu of the message. Everyone in the conversation can see who reacted. | "one message at a time shows its tools, with the reactions that this browser keeps for it", "any emoji goes into a message and under it, and others see it at once without asking for it twice", "a finger reacts from the menu of a message, and reads who did", `a_press_waits_until_the_server_has_it`, `everyone_who_chose_an_emoji_is_named` |
| Emoji | They are in color in both apps. The desktop draws the ones that the system has, so flags are letters on Windows. | `every_emoji_on_offer_has_a_picture` |
| GIFs | The GIF button searches GifSnap through the server of the group, so the service sees the server and not the members. A press sends. A GIF moves only while it is in view, a press stops it, and a setting keeps all of them still. | "a GIF goes out once with a press, has its place before it is there, and plays until someone stops it", `a_gif_goes_out_at_once_with_the_chosen_reply_and_the_text_stays`, `a_gif_moves_only_where_somebody_can_see_it` |
| Pictures | They show in the conversation by themselves and open large with a press. | `a_picture_shows_by_itself_and_opens_large`, `a_photo_loses_its_place_and_can_still_be_sent_again` |
| Voice messages | The + beside the message box records one. The microphone is open only while somebody records, and the message can be heard before it goes. An unsent one is never lost without a question. | "the microphone is open only while someone records", "a friend hears a voice message from any place in it", `whoever_stops_sending_a_voice_message_still_has_it`, `quitting_asks_before_a_voice_message_is_lost` |
| Videos | A video shows a still until somebody presses play, and can be watched from any place in it. The server removes the place where it was taken. | "a video keeps its place, and only its still comes before someone wants to see it", `a_press_loads_a_video_and_another_press_stops_it`, `a_video_comes_after_its_still_and_goes_out_again_without_its_place` |
| Recordings of the screen | The + also records a screen or a window. A recording is looked at first and goes out only from there, never along with a text. Closing the look keeps it. | "a recording of the screen is for nobody else before Send, and then a friend can go to any place in it", `a_recording_goes_out_only_from_the_look_at_it`, `closing_the_look_keeps_the_recording` |
| Rooms for some friends | A room for chosen friends is shown to those friends only. Before, every friend saw it, with its link. | `a_friends_only_room_is_shown_only_to_the_friends_it_lets_in`, `a_friends_only_room_is_told_only_to_the_friends_on_its_list` |
| Leaving your own room | Leaving without closing keeps a room open for as long as the server waits, a minute unless it is set otherwise. The question before leaving says how long. Home then shows the room, with a way back and Close room, and the guests see it on their page. In the browser a room is in one tab at a time: opened in a second one it moves there, and the first can take it back. | "leads back into a room that was left, from any tab, or closes it from there", "has a room in one tab at a time, and leads back to it once that one is gone" |

## What nobody has tried

The tests use drawn pictures, silent or synthetic sound and servers on the same computer. These things need a person and a device:

- a phone with its real keyboard and its camera on a QR code, Safari, and Firefox in a call
- a real screen reader
- the desktop app on a running Linux desktop, and its recording of a screen there
- a computer that really sleeps: the tests close the connections as Chrome does then
- switching between or unplugging real microphones and speakers during a call, and a voice message from a real microphone
- videos as OBS, HandBrake or an iPhone write them: the tests use files made by GStreamer and Chromium
- a signed package on a clean Windows computer
