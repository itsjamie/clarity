# Notification sounds

Four original cues for Clarity, made from two soft electronic taps generated
with OpenAI Sound. The taps were trimmed, retuned, layered and faded before
encoding as mono 48 kHz Opus in WebM. The desktop embeds them in the binary
and plays them with its existing clip player.

| File | Length | Heard for |
| --- | --- | --- |
| `message.webm` | 280 ms | New messages and Preview |
| `request.webm` | 440 ms | Somebody asks to enter the room |
| `arrival.webm` | 340 ms | Joining, first picture, a pinned friend going live, a copied invite or a finished recording |
| `departure.webm` | 340 ms | Leaving, sharing interrupted, a failed recording or a failed Quick Share |

All four peak below −15 dBFS. **Normal** uses the recorded level and
**Soft** halves the amplitude. Keep the quiet starts and ends when editing.
The silent playback test checks the format and the sub-second durations.
