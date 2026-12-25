# Troubleshooting

Record the UTC window, client version, operating system, browser, room
policy, approximate viewer count and whether the route was direct or
relayed. Reproduce with disposable rooms and non-sensitive media. Keep
invitation links, friend codes, names, chat, SDP, candidates, IP addresses,
raw traces, credentials and identity files out of tickets.

| Symptom | First check | Recovery |
| --- | --- | --- |
| Liveness fails | Container state, bind error, startup validation, host disk and memory | Correct the first startup error. Verify the previous image and environment before rollback. |
| Ready returns 503 while live | Lifecycle phase and recent SIGTERM | Let the drain finish. Check the replacement rather than restarting the draining process repeatedly. |
| Creation or upgrade returns 503 | Active rooms, pending authentication, socket and presence counts | Wait for abandoned rooms or idle connections to expire. Review [capacity](CAPACITY.md) before increasing limits. |
| Repeated 429 | Shared NAT, forwarded addresses and proxy hops | Allow the rate window to recover. Correct trusted hops before changing limits. |
| Invitation rejected | Room lifetime, presenter claim, approval, local identity and membership | Use a fresh invitation. Confirm the presenter recognizes the current identity for a friends-only room. |
| Presence stale | Same server, identity rotation, other open clients and reconnect state | Reopen with the current profile and check the [identity store](IDENTITY.md). Never delete a key to clear an error. |
| Admitted with no video | Live, unpaused source, decoded frames, ICE state and selected path | Compare a direct session with [forced relay](RELAY.md). Check UDP reachability, relay range, allocation quota, clocks and credential agreement. |
| Only TCP or TLS fails | Listener, certificate chain, hostname, key permissions and port forwarding | Verify both TLS paths and client trust. Keep UDP enabled and retest each transport separately. |
| One viewer stalls | Per-viewer loss, bitrate, route and recovery attempts | Retry that viewer first. If all stall, inspect presenter upload, encoder load and relay saturation. |
| Stops after wake | Remaining room time, duration of lost signaling and local clock | Rejoin if still authorized. Expired rooms need new invitations. |
| Native capture turns blank or audio changes | Source still exists, portal permission, output selection, plugin availability | Pause or stop first. Reselect intentionally, verify exclusions with test audio and confirm the remote result. |
| Group voice fails after an app restart | Voice probe, `clarity_voice_control_up`, shared network namespace | [Recreate voice](DEPLOYMENT.md#optional-group-voice) so it rejoins the app's namespace. |
| Only GIFs fail | `clarity_group_gif_errors_total`, DNS and outgoing HTTPS from the app container | Let the server reach [GifSnap](GROUPS.md#gifs) or set `GROUPS_GIFS=off`. |
| Dashboard empty | Loopback scrape, shared network namespace and report switches | Recreate sidecars with the app. Browser playback requires both opt-ins and actual viewer traffic. |

For recovery deadlines see [Native](NATIVE.md). For suspected credential
exposure or a failed upgrade follow [Operations](OPERATIONS.md).
