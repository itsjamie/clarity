# Notification sounds

The nine cues share a B major scale. Viewer changes use a light kalimba
phrase. Call changes use slower, lower piano notes. In both pairs the notes
rise on arrival and fall on departure. The melody stays near the center.
Quieter harmonies and room reflections fill out the stereo sound and let
the last note fade gradually.

| File | Length | Melody | Heard for |
| --- | --- | --- | --- |
| `message.webm` | 830 ms | D♯5–G♯5, a soft two-note lift | New messages in groups, direct conversations and temporary rooms |
| `request.webm` | 1110 ms | G♯4–G♯4–D♯5, two knocks and a chime | Somebody asks to enter a room |
| `arrival.webm` | 1210 ms | F♯4–B4–D♯5 on felt piano | A call member joins, or somebody enters a room without a live share |
| `departure.webm` | 1230 ms | D♯5–B4–F♯4 on felt piano | A call member leaves, or somebody leaves a room without a live share |
| `watch.webm` | 1030 ms | B4–C♯5–F♯5, rising plucks | A live room gains a viewer, a first frame arrives or a call member watches your screen |
| `unwatch.webm` | 1040 ms | F♯5–C♯5–B4, falling plucks | A viewer leaves, a call member stops watching or a screen you watch ends |
| `live.webm` | 1250 ms | G♯4–D♯5–B4–F♯5, four rolling bell notes | A pinned friend goes live or a call member shares a screen |
| `ready.webm` | 810 ms | F♯5–B4, two notes settling into a chord | Quick Share copied a link or a recording finished |
| `attention.webm` | 1210 ms | B4–A♯4–D♯4, a low pulsing descent | A share ended unexpectedly, or recording or Quick Share failed |

The source recordings came from OpenAI Sound. Individual notes were
isolated, tuned and layered with soft attacks and overlapping releases.
The table lists the melody and the full decoded length, including the fade.
The desktop embeds stereo 48 kHz Opus in WebM. Use 192 kbps and 20 ms
Opus frames. Check the decoded audio for a quiet start and end, a peak
below −15 dBFS and a length of 700 to 1400 ms. This leaves time to open
the speakers within the player's two-second limit.
**Normal** uses the recorded level and **Soft** halves the amplitude.

The silent playback test checks each clip's format, duration and playback.
Preview the cues in a different order at **Soft**. Listen on headphones
and in mono. Both should preserve the melody and its final chord. Check
that you can tell a viewer from a call member and a room request from a
message without looking at the labels.
