# Production readiness

**Private group use — NO-GO** · **Public release — NO-GO**

[Completed work, measurements and investigations](PRODUCTION-EVIDENCE.md)

## Reliability

- [ ] Confirm the [Windows channel-switch fix](PRODUCTION-EVIDENCE.md#windows-release-peer) in nightly CI and with installed clients. Check for access violations during rapid switches, reconnects and immediate leave/rejoin.
- [ ] Confirm [screen resume](PRODUCTION-EVIDENCE.md#screen-resume) in nightly CI and on installed Windows and Linux viewers. Check for fresh Text and Motion frames, display audio and uninterrupted speech after repeated pauses.
- [ ] Resolve the [Linux media test allocator abort](PRODUCTION-EVIDENCE.md#linux-allocator-investigation) and verify parallel runs on Linux CI.
- [ ] Reduce [screen freezes under sustained congestion](VOICE-LAB.md#constrained-viewer). Verify Auto restores quality within 15 seconds on real displays without sacrificing voice, text clarity or full-rate motion.

## Devices and networks

- [ ] Verify chat refresh, edits, deletion and revocation across two installed desktops with linked accounts.
- [ ] Complete the [Windows and Linux hardware checks](TESTING.md) with installed clients. Cover denied permissions, device discovery and loss, audio routing and exclusion, echo, speech detection, monitor changes, GPU drivers and suspend through expiry.
- [ ] Test F8 during gaming and Linux global shortcuts in the background, including reassignment, denial and portal shutdown. Verify PipeWire app audio, pop-outs, browser window controls and Wayland file picker focus and access.
- [ ] Verify notifications on two installed desktops before and after handoff. Check for duplicates, suppression and lock-screen privacy.
- [ ] Test chat, voice and screen viewing on physical iOS and Android devices. Cover WebKit media, permissions, keyboard overlap, audio routing, backgrounding, lock, sleep and network changes.
- [ ] Run ten voice participants with two simultaneous shares under gaming load across independent networks. Measure speech quality, stream quality, audio isolation and recovery across Wi-Fi changes on browser and desktop.
- [ ] Verify ten high-bitrate guest viewers and forced TURN on independent networks. Check relay headroom, trusted TLS, credential rotation and Caddy certificate renewal through coturn.

## Operations and release

- [ ] [Restore the operator’s encrypted backup](GROUP-RECOVERY.md) on a clean host. Rehearse upgrade and rollback with the actual Compose images and production volume configuration. Verify history, attachments, schema compatibility and access changes since backup.
- [ ] Verify scheduled backups and [external alert delivery](MONITORING.md). Confirm [capacity limits](CAPACITY.md), storage latency, playback indicators and billed cost under sustained mixed traffic on staging.
- [ ] Run hosted CI and [candidate verification](RELEASING.md) on the final commit, including relay tests, container scanning, reproducible Windows and Linux builds and independent review.
- [ ] Sign release artifacts with authorized publisher credentials. Verify clean installation and [upgrades with existing profiles](WINDOWS-RELEASE.md#check-an-upgrade) in disposable environments before distribution.
