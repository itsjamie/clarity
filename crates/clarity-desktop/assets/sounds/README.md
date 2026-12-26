# Notification sounds

Each event has a distinct rhythm or texture. A viewer and a call member
can join within seconds of each other, so listen for the focus click
to tell them apart. It comes first when a viewer starts watching and
last when they stop.

| File | Length | Sound | Heard for |
| --- | --- | --- | --- |
| `message.webm` | 220 ms | Single bubble pop | New messages in groups, direct conversations and temporary rooms |
| `request.webm` | 390 ms | Two hollow knocks | Somebody asks to enter a room |
| `arrival.webm` | 390 ms | Two warm notes rising | A call member joins, or somebody enters a room without a live share |
| `departure.webm` | 390 ms | Two warm notes falling | A call member leaves, or somebody leaves a room without a live share |
| `watch.webm` | 350 ms | Focus click and a bright lift | A live room gains a viewer, a first frame arrives or a call member watches your screen |
| `unwatch.webm` | 350 ms | Falling tone ending in a click | A viewer leaves, a call member stops watching or a screen you watch ends |
| `live.webm` | 470 ms | Three rising glass tones with a soft shimmer | A pinned friend goes live or a call member shares a screen |
| `ready.webm` | 215 ms | Short latch snap | Quick Share copied a link or a recording finished |
| `attention.webm` | 350 ms | Low, pulsing buzz | A share ended unexpectedly, or recording or Quick Share failed |

The original effects were generated with OpenAI Sound, then trimmed,
retuned, layered, equalized and faded. The desktop embeds mono 48 kHz
Opus in WebM. Use 20 ms Opus frames and check the decoded audio for a
quiet start and end, a peak below −15 dBFS and a length of 200 to 499 ms.
**Normal** uses the recorded level and **Soft** halves the amplitude.

The silent playback test checks each clip's format, duration and playback.
For a listening check, preview the cues in a different order at **Soft**
on laptop speakers. Check that you can tell a viewer from a call member
and a room request from a message without looking at the labels.
