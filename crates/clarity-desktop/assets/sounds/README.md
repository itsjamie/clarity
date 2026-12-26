# Notification sounds

Nine original cues for Clarity, made from two soft electronic taps and a
rounded wood pop generated with OpenAI Sound. The taps were trimmed,
retuned, layered and faded before encoding as mono 48 kHz Opus in WebM.
The desktop embeds them in the binary and uses its existing clip player.

| File | Length | Heard for |
| --- | --- | --- |
| `message.webm` | 280 ms | New messages in groups, direct conversations and temporary rooms |
| `request.webm` | 440 ms | Somebody asks to enter a room |
| `arrival.webm` | 340 ms | A call member joins, or somebody enters a room without a live share |
| `departure.webm` | 340 ms | A call member leaves, or somebody leaves a room without a live share |
| `watch.webm` | 330 ms | A live room gains a viewer, a first frame arrives or a call member watches your screen |
| `unwatch.webm` | 310 ms | A viewer leaves, a call member stops watching or a screen you watch ends |
| `live.webm` | 420 ms | A pinned friend goes live or a call member shares a screen |
| `ready.webm` | 230 ms | Quick Share copied a link or a recording finished |
| `attention.webm` | 390 ms | A share ended unexpectedly, or recording or Quick Share failed |

All nine peak below −15 dBFS. **Normal** uses the recorded level and
**Soft** halves the amplitude. Keep the quiet starts and ends when editing.
The silent playback test checks the format and the sub-second durations.
