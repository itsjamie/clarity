# Notification sounds

The nine cues share a D major scale. Viewer changes use a quick kalimba
phrase with a focus click. Call changes use a slower electric piano phrase
in a lower register. In both pairs the notes rise on arrival and fall on
departure.

| File | Length | Melody | Heard for |
| --- | --- | --- | --- |
| `message.webm` | 291 ms | F♯5–B5, a soft two-note pop | New messages in groups, direct conversations and temporary rooms |
| `request.webm` | 452 ms | B4–B4–F♯5, two knocks and a chime | Somebody asks to enter a room |
| `arrival.webm` | 468 ms | A4–D5–F♯5 on piano | A call member joins, or somebody enters a room without a live share |
| `departure.webm` | 468 ms | F♯5–D5–A4 on piano | A call member leaves, or somebody leaves a room without a live share |
| `watch.webm` | 407 ms | D5–E5–A5 with an opening click | A live room gains a viewer, a first frame arrives or a call member watches your screen |
| `unwatch.webm` | 414 ms | A5–E5–D5 with a click before the last note | A viewer leaves, a call member stops watching or a screen you watch ends |
| `live.webm` | 480 ms | B4–F♯5–D5–A5, four rolling bell notes | A pinned friend goes live or a call member shares a screen |
| `ready.webm` | 265 ms | A5–D5 with a latch snap | Quick Share copied a link or a recording finished |
| `attention.webm` | 477 ms | D5–C♯5–F♯4, a pulsing descent | A share ended unexpectedly, or recording or Quick Share failed |

The instrumental phrases and effects came from OpenAI Sound. Individual
notes were isolated, tuned and arranged with short decays to keep each
attack clear. The table lists the main pitches, omitting quiet harmonies.
The desktop embeds mono 48 kHz Opus in WebM. Use 128 kbps and 20 ms
Opus frames. Check the decoded audio for a quiet start and end, a peak
below −15 dBFS and a length of 200 to 499 ms.
**Normal** uses the recorded level and **Soft** halves the amplitude.

The silent playback test checks each clip's format, duration and playback.
For a listening check, preview the cues in a different order at **Soft**
on laptop speakers. Check that you can tell a viewer from a call member
and a room request from a message without looking at the labels.
