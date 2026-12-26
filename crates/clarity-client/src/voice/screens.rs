use super::{Duration, Instant, Roster, ScreenQuality, ScreenStats, VoicePeer, lk};
use clarity_media::FrameSink;
pub use clarity_protocol::SCREEN_WATCH_LIMIT as WATCH_LIMIT;
use std::sync::Arc;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum RefreshAttempt {
    First,
    Last,
}

/// Waiting starts on watch or pause. Two consecutive feedback samples
/// with packets but no decoded frames move through Missing to Refreshing.
/// Refreshing removes video for 500 ms and then enters RetryWaiting.
/// Two more such samples move through RetryMissing to a last refresh,
/// which restores video after two seconds and enters Done. Empty samples,
/// and those of a screen that nobody looks at, reset only the current
/// streak. A decoded frame ends monitoring in
/// Done. Only a new selection or pause can rearm the two attempts.
#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
pub enum FirstFrame {
    #[default]
    Waiting,
    Missing,
    Refreshing {
        until: Instant,
        attempt: RefreshAttempt,
    },
    RetryWaiting,
    RetryMissing,
    Done,
}

impl FirstFrame {
    pub(super) fn sample(self, reading: Option<ScreenStats>, now: Instant) -> Self {
        match (self, reading) {
            (Self::Refreshing { .. } | Self::Done, _) => self,
            (_, Some(s)) if s.decoded_frames > 0 => Self::Done,
            (_, sample) if sample.is_none_or(|s| s.kbps == 0 || s.unseen) => match self {
                Self::RetryWaiting | Self::RetryMissing => Self::RetryWaiting,
                _ => Self::Waiting,
            },
            (Self::Waiting, _) => Self::Missing,
            // Separate the SFU unsubscribe and subscribe without waiting
            // for another full quality sample or blocking the call loop.
            (Self::Missing, _) => Self::Refreshing {
                until: now + Duration::from_millis(500),
                attempt: RefreshAttempt::First,
            },
            (Self::RetryWaiting, _) => Self::RetryMissing,
            (Self::RetryMissing, _) => Self::Refreshing {
                until: now + Duration::from_secs(2),
                attempt: RefreshAttempt::Last,
            },
        }
    }

    fn deadline(self) -> Option<Instant> {
        match self {
            Self::Refreshing { until, .. } => Some(until),
            _ => None,
        }
    }

    pub fn refreshing(self) -> bool {
        self.deadline().is_some()
    }

    fn restore(&mut self, now: Instant) -> bool {
        *self = match *self {
            Self::Refreshing { until, attempt } if now >= until => match attempt {
                RefreshAttempt::First => Self::RetryWaiting,
                RefreshAttempt::Last => Self::Done,
            },
            _ => return false,
        };
        true
    }
}

/// A participant starts with None. An offer or a native publication becomes Available.
/// The SID of a browser offer is its stable publisher/share ID. Its media
/// can come and go without losing the selection or the latest-frame slot.
/// A matching Watch allocates one latest-frame slot. Participant updates
/// retain it across SFU mute changes only for the same account and track.
/// Pause still occupies a watch slot but suspends frame delivery and
/// resets the quality recovery streak. Resume starts fresh measurements.
/// Late display audio follows only a watched video. Its independent
/// volume survives audio changes and pause, and resets on a new Watch.
/// Muted sound beside a picture that is not is no sound: the source changed
/// to one that has none.
/// Stop returns to Available. Replacement, removal and reconnect discard
/// the selection. Old controls cannot affect a new publication or slot.
#[derive(Clone, Default)]
pub enum RemoteScreen {
    #[default]
    None,
    Available {
        sid: String,
        paused: bool,
        audio: Option<String>,
    },
    Watching {
        startup: FirstFrame,
        sid: String,
        paused: bool,
        audio: Option<String>,
        frames: FrameSink,
        volume: u16,
        quality: ScreenQuality,
        stats: Option<ScreenStats>,
    },
}

impl PartialEq for RemoteScreen {
    fn eq(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::None, Self::None) => true,
            (
                Self::Available { sid, paused, audio },
                Self::Available {
                    sid: other,
                    paused: mute,
                    audio: sound,
                },
            ) => sid == other && paused == mute && audio == sound,
            (
                Self::Watching {
                    startup,
                    sid,
                    paused,
                    frames,
                    audio,
                    volume,
                    quality,
                    stats,
                },
                Self::Watching {
                    startup: other_startup,
                    sid: other,
                    paused: mute,
                    audio: sound,
                    frames: slot,
                    volume: level,
                    quality: mode,
                    stats: reading,
                },
            ) => {
                sid == other
                    && startup == other_startup
                    && paused == mute
                    && audio == sound
                    && quality == mode
                    && stats == reading
                    && volume == level
                    && Arc::ptr_eq(frames, slot)
            }
            _ => false,
        }
    }
}
impl Eq for RemoteScreen {}

impl RemoteScreen {
    pub(super) fn update(
        previous: Option<&VoicePeer>,
        code: &str,
        tracks: &[lk::TrackInfo],
    ) -> Self {
        let Some(track) = tracks.iter().find(|t| {
            t.source() == lk::TrackSource::ScreenShare
                && t.r#type == i32::from(lk::TrackType::Video)
                && !t.sid.is_empty()
                && t.sid.len() <= 128
        }) else {
            return Self::None;
        };
        let audio = tracks
            .iter()
            .find(|t| {
                t.source() == lk::TrackSource::ScreenShareAudio
                    && t.r#type == i32::from(lk::TrackType::Audio)
                    && !t.sid.is_empty()
                    && t.sid.len() <= 128
                    && (track.muted || !t.muted)
            })
            .map(|t| t.sid.clone());
        Self::advertised(previous, code, &track.sid, track.muted, audio)
    }

    pub(super) fn advertised(
        previous: Option<&VoicePeer>,
        code: &str,
        id: &str,
        paused: bool,
        audio: Option<String>,
    ) -> Self {
        if let Some(peer) = previous
            && peer.code == code
            && let Self::Watching {
                startup,
                sid,
                frames,
                volume,
                quality,
                stats,
                ..
            } = &peer.screen
            && sid == id
        {
            return Self::Watching {
                startup: if paused {
                    FirstFrame::Waiting
                } else {
                    *startup
                },
                sid: sid.clone(),
                paused,
                frames: frames.clone(),
                audio,
                volume: *volume,
                quality: if paused { quality.paused() } else { *quality },
                stats: if paused { None } else { *stats },
            };
        }
        Self::Available {
            sid: id.into(),
            audio,
            paused,
        }
    }
}

impl Roster {
    pub(super) fn next_screen_refresh(&self) -> Option<Instant> {
        self.peers
            .values()
            .filter_map(|(peer, _)| match peer.screen {
                RemoteScreen::Watching {
                    paused: false,
                    startup,
                    ..
                } => startup.deadline(),
                _ => None,
            })
            .min()
    }

    pub(super) fn restore_due_screens(&mut self, now: Instant) -> bool {
        let mut changed = false;
        for (peer, _) in self.peers.values_mut() {
            if let RemoteScreen::Watching {
                paused: false,
                startup,
                ..
            } = &mut peer.screen
                && startup.restore(now)
            {
                changed = true;
            }
        }
        changed
    }

    pub(super) fn screen_tracks(&self) -> Vec<String> {
        let mut tracks = Vec::new();
        for (peer, _) in self.peers.values() {
            if let RemoteScreen::Watching {
                sid,
                audio,
                paused,
                startup,
                ..
            } = &peer.screen
            {
                // A fresh SFU subscription supplies a keyframe when the
                // decoder rejoins a screen already in progress.
                if !paused
                    && !startup.refreshing()
                    && let Some(video) = self.catalog.video(sid)
                {
                    tracks.push(video.to_owned());
                }
                tracks.extend(audio.iter().cloned());
            }
        }
        tracks
    }

    pub(super) fn routes(&self, receiver: &clarity_media::VoiceReceiver) {
        let mut mics = Vec::new();
        let mut sounds = Vec::new();
        for (peer, tracks) in self.peers.values() {
            mics.extend(tracks.iter().map(|id| (peer.sid.clone(), id.clone())));
            if let RemoteScreen::Watching {
                audio: Some(id),
                volume,
                paused,
                ..
            } = &peer.screen
            {
                sounds.push((
                    peer.sid.clone(),
                    id.clone(),
                    if *paused { 0 } else { *volume },
                ));
            }
        }
        receiver.set_audio_routes(mics, sounds);
        receiver.set_screens(self.screens());
        // Remove the delivery route first so a decoder callback cannot
        // refill a paused slot after we discard its last frame.
        for (peer, _) in self.peers.values() {
            if let RemoteScreen::Watching {
                paused: true,
                frames,
                ..
            } = &peer.screen
            {
                frames.clear();
            }
        }
    }

    pub(super) fn screen_volume(&mut self, target: &VoicePeer, percent: u16) -> bool {
        let Some((peer, _)) = self.peers.get_mut(&target.sid) else {
            return false;
        };
        if peer.same_participant(target)
            && let RemoteScreen::Watching { frames, volume, .. } = &mut peer.screen
            && let RemoteScreen::Watching { frames: slot, .. } = &target.screen
            && Arc::ptr_eq(frames, slot)
        {
            *volume = percent.min(100);
            return true;
        }
        false
    }
    pub(super) fn screens(&self) -> Vec<(String, String, FrameSink)> {
        self.peers
            .values()
            .filter_map(|(peer, _)| match &peer.screen {
                RemoteScreen::Watching {
                    sid,
                    frames,
                    startup,
                    paused: false,
                    ..
                } if !startup.refreshing() => self
                    .catalog
                    .video(sid)
                    .map(|video| (peer.sid.clone(), video.to_owned(), frames.clone())),
                _ => None,
            })
            .collect()
    }

    pub(super) fn watch(&mut self, target: &VoicePeer, enable: bool) -> Option<String> {
        use RemoteScreen::{Available, Watching};
        if enable
            && self
                .peers
                .values()
                .filter(|(peer, _)| matches!(peer.screen, RemoteScreen::Watching { .. }))
                .count()
                >= WATCH_LIMIT
        {
            return None;
        }
        let (peer, _) = self.peers.get_mut(&target.sid)?;
        if !peer.same_participant(target) {
            return None;
        }
        let (next, track) = match (&peer.screen, &target.screen, enable) {
            (Available { sid, paused, audio }, Available { sid: selected, .. }, true)
                if sid == selected =>
            {
                (
                    Watching {
                        startup: FirstFrame::Waiting,
                        sid: sid.clone(),
                        paused: *paused,
                        frames: FrameSink::default(),
                        audio: audio.clone(),
                        volume: 100,
                        quality: ScreenQuality::default(),
                        stats: None,
                    },
                    sid.clone(),
                )
            }
            (
                Watching {
                    sid,
                    paused,
                    frames,
                    audio,
                    ..
                },
                Watching { frames: slot, .. },
                false,
            ) if Arc::ptr_eq(frames, slot) => (
                Available {
                    sid: sid.clone(),
                    audio: audio.clone(),
                    paused: *paused,
                },
                sid.clone(),
            ),
            _ => return None,
        };
        peer.screen = next;
        Some(track)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn participant(name: &str, video: &str) -> lk::ParticipantInfo {
        lk::ParticipantInfo {
            sid: name.into(),
            name: "clr-ABCD-EFGH".into(),
            tracks: vec![lk::TrackInfo {
                sid: video.into(),
                source: lk::TrackSource::ScreenShare.into(),
                r#type: lk::TrackType::Video.into(),
                ..Default::default()
            }],
            ..Default::default()
        }
    }

    #[test]
    fn first_frame_refresh_is_bounded_and_requires_new_evidence_for_the_final_attempt() {
        use FirstFrame::*;
        let stalled = Some(ScreenStats {
            kbps: 60,
            ..Default::default()
        });
        let playing = Some(ScreenStats {
            decoded_frames: 1,
            ..Default::default()
        });
        let now = Instant::now();
        for state in [Waiting, Missing] {
            assert_eq!(state.sample(None, now), Waiting);
            assert_eq!(state.sample(Some(ScreenStats::default()), now), Waiting);
            assert_eq!(state.sample(playing, now), Done);
        }
        let pending = Refreshing {
            until: now + Duration::from_millis(500),
            attempt: RefreshAttempt::First,
        };
        assert_eq!(Waiting.sample(stalled, now), Missing);
        assert_eq!(Missing.sample(stalled, now), pending);
        assert_eq!(pending.sample(None, now), pending);
        for state in [RetryWaiting, RetryMissing] {
            assert_eq!(state.sample(None, now), RetryWaiting);
            assert_eq!(
                state.sample(Some(ScreenStats::default()), now),
                RetryWaiting
            );
            assert_eq!(state.sample(playing, now), Done);
        }
        assert_eq!(RetryWaiting.sample(stalled, now), RetryMissing);
        let mut last = RetryMissing.sample(stalled, now);
        let deadline = now + Duration::from_secs(2);
        assert_eq!(
            last,
            Refreshing {
                until: deadline,
                attempt: RefreshAttempt::Last
            }
        );
        assert_eq!(last.sample(None, now), last);
        assert!(!last.restore(deadline - Duration::from_millis(1)));
        assert!(last.restore(deadline));
        assert_eq!(last, Done);
        assert!(!last.restore(deadline));
        assert_eq!(Done.sample(stalled, now), Done);
    }

    /// A share that pauses and goes on while the window is hidden isn't
    /// decoded, and must not be subscribed to again for that.
    #[test]
    fn a_screen_that_nobody_looks_at_is_not_taken_for_a_broken_one() {
        use FirstFrame::*;
        let unseen = Some(ScreenStats {
            kbps: 60,
            unseen: true,
            ..Default::default()
        });
        let now = Instant::now();
        for (state, next) in [
            (Waiting, Waiting),
            (Missing, Waiting),
            (RetryWaiting, RetryWaiting),
            (RetryMissing, RetryWaiting),
            (Done, Done),
        ] {
            assert_eq!(state.sample(unseen, now), next);
        }
    }

    #[test]
    fn replacing_a_watch_cancels_its_timer_without_advancing_the_other_screen() {
        let mut roster = Roster {
            catalog: Default::default(),
            local: "local".into(),
            peers: Default::default(),
        };
        roster.update(vec![participant("alice", "a"), participant("bob", "b")]);
        for name in ["alice", "bob"] {
            let peer = roster.peer(name).unwrap().clone();
            roster.watch(&peer, true).unwrap();
        }
        let now = Instant::now();
        let stalled = ScreenStats {
            kbps: 80,
            ..Default::default()
        };
        let a = ("a".to_string(), stalled);
        let b = ("b".to_string(), stalled);
        roster.sample_screens(false, std::slice::from_ref(&a), now);
        roster.sample_screens(false, &[a, b.clone()], now);
        let first = roster.next_screen_refresh().unwrap();
        roster.sample_screens(false, &[b], now + Duration::from_millis(100));
        assert_eq!(roster.next_screen_refresh(), Some(first));
        assert!(roster.screens().is_empty());
        let old = roster.peer("alice").unwrap().clone();
        roster.watch(&old, false).unwrap();
        let available = roster.peer("alice").unwrap().clone();
        roster.watch(&available, true).unwrap();
        let second = first + Duration::from_millis(100);
        assert_eq!(roster.next_screen_refresh(), Some(second));
        assert!(!roster.restore_due_screens(first));
        assert_eq!(roster.screen_tracks(), ["a"]);
        assert!(roster.restore_due_screens(second));
        assert!(roster.next_screen_refresh().is_none());
        assert_eq!(roster.screens().len(), 2);
    }

    #[test]
    fn stalled_start_refreshes_only_video_and_pause_cancels_the_pending_return() {
        let mut roster = Roster {
            catalog: Default::default(),
            local: "local".into(),
            peers: Default::default(),
        };
        let mut alice = participant("alice", "a");
        alice.tracks.push(lk::TrackInfo {
            sid: "sound".into(),
            source: lk::TrackSource::ScreenShareAudio.into(),
            r#type: lk::TrackType::Audio.into(),
            ..Default::default()
        });
        roster.update(vec![alice.clone(), participant("bob", "b")]);
        for name in ["alice", "bob"] {
            let peer = roster.peer(name).unwrap().clone();
            roster.watch(&peer, true).unwrap();
        }
        let active = roster.peer("alice").unwrap().clone();
        roster.quality(&active, true).unwrap();
        let stalled = [(
            "a".into(),
            ScreenStats {
                kbps: 80,
                ..Default::default()
            },
        )];
        for _ in 0..2 {
            roster.sample_screens(false, &stalled, Instant::now());
        }
        let prior = roster.screen_tracks();
        assert_eq!(roster.screens().len(), 1);
        assert!(prior.contains(&"b".to_string()) && prior.contains(&"sound".to_string()));
        assert!(!prior.contains(&"a".to_string()));
        roster.update(vec![alice.clone()]);
        assert_eq!(roster.screen_tracks(), prior);
        roster.sample_screens(false, &[], Instant::now());
        let until = roster.next_screen_refresh().unwrap();
        assert!(!roster.restore_due_screens(until - Duration::from_millis(1)));
        assert!(roster.restore_due_screens(until));
        assert!(!roster.restore_due_screens(until));
        assert_eq!(roster.next_screen_refresh(), None);
        assert_eq!(roster.screens().len(), 2);
        assert_eq!(roster.restored_layers(&prior).len(), 1);
        for _ in 0..2 {
            roster.sample_screens(false, &stalled, until);
        }
        assert_eq!(roster.screens().len(), 1);
        let last = until + Duration::from_secs(2);
        assert_eq!(roster.next_screen_refresh(), Some(last));
        assert!(roster.restore_due_screens(last));
        assert_eq!(roster.restored_layers(&prior).len(), 1);
        for _ in 0..3 {
            roster.sample_screens(false, &stalled, Instant::now());
            assert_eq!(roster.screens().len(), 2);
        }
        alice.tracks[0].muted = true;
        roster.update(vec![alice.clone()]);
        alice.tracks[0].muted = false;
        roster.update(vec![alice.clone()]);
        for _ in 0..2 {
            roster.sample_screens(false, &stalled, Instant::now());
        }
        assert_eq!(roster.screens().len(), 1);
        let pending = roster.next_screen_refresh().unwrap();
        alice.tracks[0].muted = true;
        roster.update(vec![alice]);
        assert_eq!(roster.next_screen_refresh(), None);
        assert!(!roster.restore_due_screens(pending));
        roster.sample_screens(false, &[], Instant::now());
        assert!(!roster.screen_tracks().contains(&"a".to_string()));
    }

    #[test]
    fn brief_pause_keeps_the_watch_slot_but_restarts_quality_recovery() {
        let mut roster = Roster {
            catalog: Default::default(),
            local: "local".into(),
            peers: Default::default(),
        };
        let mut member = participant("alice", "a");
        roster.update(vec![member.clone()]);
        let alice = roster.peer("alice").unwrap().clone();
        roster.watch(&alice, true).unwrap();
        let slot = roster.screens().pop().unwrap().2;
        roster.sample_screens(true, &[], Instant::now());
        let healthy = [(
            "a".into(),
            ScreenStats {
                loss: clarity_media::PacketLoss::new(0, 66),
                decoded_frames: 1,
                ..Default::default()
            },
        )];
        for _ in 0..2 {
            assert!(
                roster
                    .sample_screens(false, &healthy, Instant::now())
                    .1
                    .is_empty()
            );
        }
        member.tracks[0].muted = true;
        roster.update(vec![member.clone()]);
        assert!(roster.screens().is_empty());
        let prior = roster.screen_tracks();
        assert!(prior.is_empty());
        assert!(roster.restored_layers(&prior).is_empty());
        member.tracks[0].muted = false;
        roster.update(vec![member]);
        assert_eq!(roster.screen_tracks(), ["a"]);
        assert_eq!(roster.restored_layers(&prior).len(), 1);
        assert!(roster.restored_layers(&roster.screen_tracks()).is_empty());
        assert!(Arc::ptr_eq(&roster.screens()[0].2, &slot));
        for _ in 0..2 {
            assert!(
                roster
                    .sample_screens(false, &healthy, Instant::now())
                    .1
                    .is_empty()
            );
        }
        assert_eq!(
            roster
                .sample_screens(false, &healthy, Instant::now())
                .1
                .len(),
            1
        );
    }

    #[test]
    fn a_stalled_decoder_cannot_upgrade_on_lossless_packets_alone() {
        let mut roster = Roster {
            catalog: Default::default(),
            local: "local".into(),
            peers: Default::default(),
        };
        roster.update(vec![participant("alice", "a")]);
        let alice = roster.peer("alice").unwrap().clone();
        roster.watch(&alice, true).unwrap();
        assert_eq!(roster.sample_screens(true, &[], Instant::now()).1.len(), 1);
        let readings = [(
            "a".into(),
            ScreenStats {
                loss: clarity_media::PacketLoss::new(0, 66),
                ..Default::default()
            },
        )];
        for _ in 0..3 {
            assert!(
                roster
                    .sample_screens(false, &readings, Instant::now())
                    .1
                    .is_empty()
            );
        }
    }

    #[test]
    fn automatic_layer_requests_are_scoped_to_each_current_publication() {
        use super::super::Out;
        let mut roster = Roster {
            catalog: Default::default(),
            local: "local".into(),
            peers: Default::default(),
        };
        roster.update(vec![participant("alice", "a"), participant("bob", "b")]);
        let alice = roster.peer("alice").unwrap().clone();
        let bob = roster.peer("bob").unwrap().clone();
        assert!(roster.quality(&alice, true).is_none());
        roster.watch(&alice, true).unwrap();
        roster.watch(&bob, true).unwrap();
        let active = roster.peer("alice").unwrap().clone();
        let check = |message: Out, id: &str, layer: lk::VideoQuality| {
            let Out::TrackSetting(setting) = message else {
                panic!("expected layer request")
            };
            assert_eq!(setting.track_sids, [id]);
            assert_eq!(setting.quality(), layer);
            assert!(!setting.disabled);
        };
        let readings = [(
            "a".into(),
            ScreenStats {
                loss: clarity_media::PacketLoss::new(55, 1000),
                ..Default::default()
            },
        )];
        let (changed, mut requests) = roster.sample_screens(false, &readings, Instant::now());
        assert!(changed);
        assert_eq!(requests.len(), 1);
        check(requests.pop().unwrap(), "a", lk::VideoQuality::Low);
        assert!(
            roster
                .sample_screens(false, &readings, Instant::now())
                .1
                .is_empty()
        );
        let (_, mut requests) = roster.sample_screens(true, &readings, Instant::now());
        assert_eq!(requests.len(), 1);
        check(requests.pop().unwrap(), "b", lk::VideoQuality::Low);
        check(
            roster.quality(&active, true).unwrap(),
            "a",
            lk::VideoQuality::Low,
        );
        assert!(roster.quality(&active, true).is_none());
        check(
            roster.quality(&active, false).unwrap(),
            "a",
            lk::VideoQuality::High,
        );
        roster.watch(&active, false).unwrap();
        roster.watch(&alice, true).unwrap();
        assert!(roster.quality(&active, true).is_none());
        assert!(matches!(
            roster.peer("alice").unwrap().screen,
            RemoteScreen::Watching {
                quality: ScreenQuality::Auto,
                stats: None,
                ..
            }
        ));
    }

    #[test]
    fn late_display_audio_follows_only_the_watched_video_and_keeps_its_level() {
        let mut roster = Roster {
            catalog: Default::default(),
            local: "local".into(),
            peers: Default::default(),
        };
        let mut member = participant("alice", "video");
        roster.update(vec![member.clone()]);
        let available = roster.peer("alice").unwrap().clone();
        assert!(roster.screen_tracks().is_empty());
        assert!(!roster.screen_volume(&available, 40));
        roster.watch(&available, true).unwrap();
        assert_eq!(roster.screen_tracks(), ["video"]);
        let watching = roster.peer("alice").unwrap().clone();
        assert!(roster.screen_volume(&watching, 40));
        let audio = lk::TrackInfo {
            sid: "sound".into(),
            source: lk::TrackSource::ScreenShareAudio.into(),
            r#type: lk::TrackType::Audio.into(),
            ..Default::default()
        };
        member.tracks.push(audio);
        assert!(roster.update(vec![member.clone()]).is_empty());
        assert_eq!(roster.screen_tracks(), ["video", "sound"]);
        member.tracks[1].sid = "replacement".into();
        roster.update(vec![member.clone()]);
        assert_eq!(roster.screen_tracks(), ["video", "replacement"]);
        assert!(matches!(
            roster.peer("alice").unwrap().screen,
            RemoteScreen::Watching { volume: 40, .. }
        ));
        member.tracks[1].r#type = lk::TrackType::Video.into();
        roster.update(vec![member.clone()]);
        assert_eq!(roster.screen_tracks(), ["video"]);
        member.tracks[1].r#type = lk::TrackType::Audio.into();
        member.tracks[0].sid = "fresh".into();
        roster.update(vec![member]);
        assert!(roster.screen_tracks().is_empty());
        let fresh = roster.peer("alice").unwrap().clone();
        roster.watch(&fresh, true).unwrap();
        assert!(!roster.screen_volume(&watching, 0));
        assert!(matches!(
            roster.peer("alice").unwrap().screen,
            RemoteScreen::Watching { volume: 100, .. }
        ));
        assert_eq!(roster.screen_tracks(), ["fresh", "replacement"]);
        let latest = roster.peer("alice").unwrap().clone();
        roster.watch(&latest, false).unwrap();
        assert!(roster.screen_tracks().is_empty());
    }

    #[test]
    fn a_source_without_sound_leaves_a_muted_track_that_viewers_take_for_none() {
        let mut roster = Roster {
            catalog: Default::default(),
            local: "local".into(),
            peers: Default::default(),
        };
        let mut member = participant("alice", "video");
        member.tracks.push(lk::TrackInfo {
            sid: "sound".into(),
            source: lk::TrackSource::ScreenShareAudio.into(),
            r#type: lk::TrackType::Audio.into(),
            ..Default::default()
        });
        roster.update(vec![member.clone()]);
        let available = roster.peer("alice").unwrap().clone();
        roster.watch(&available, true).unwrap();
        let mut heard = |picture: bool, sound: bool| {
            member.tracks[0].muted = !picture;
            member.tracks[1].muted = !sound;
            roster.update(vec![member.clone()]);
            let screen = &roster.peer("alice").unwrap().screen;
            matches!(screen, RemoteScreen::Watching { audio: Some(_), .. })
        };
        assert!(heard(true, true));
        assert!(!heard(true, false), "a source without sound");
        assert!(heard(true, true), "the next one has sound again");
        // A pause mutes both and must not take the volume away.
        assert!(heard(false, true));
        assert!(heard(false, false));
    }

    #[test]
    fn four_view_limit_includes_pauses_and_late_stop_cannot_retire_a_reopened_screen() {
        let mut roster = Roster {
            catalog: Default::default(),
            local: "local".into(),
            peers: Default::default(),
        };
        let mut a = participant("alice", "one");
        assert!(
            roster
                .update(vec![
                    a.clone(),
                    participant("bob", "two"),
                    participant("cara", "three"),
                    participant("dan", "four"),
                    participant("eve", "five"),
                ])
                .is_empty()
        );
        let first = roster.peer("alice").unwrap().clone();
        let second = roster.peer("bob").unwrap().clone();
        let third = roster.peer("cara").unwrap().clone();
        let fourth = roster.peer("dan").unwrap().clone();
        let fifth = roster.peer("eve").unwrap().clone();
        assert_eq!(roster.watch(&first, true).as_deref(), Some("one"));
        assert!(roster.watch(&first, true).is_none());
        let active = roster.peer("alice").unwrap().clone();
        a.tracks[0].muted = true;
        roster.update(vec![a.clone()]);
        assert!(roster.screens().is_empty(), "paused frames still routed");
        assert!(roster.screen_tracks().is_empty());
        assert!(matches!(
            roster.peer("alice").unwrap().screen,
            RemoteScreen::Watching { paused: true, .. }
        ));
        assert_eq!(roster.watch(&second, true).as_deref(), Some("two"));
        assert_eq!(roster.watch(&third, true).as_deref(), Some("three"));
        assert_eq!(roster.watch(&fourth, true).as_deref(), Some("four"));
        assert!(roster.watch(&fifth, true).is_none());
        a.tracks[0].muted = false;
        roster.update(vec![a.clone()]);
        assert_eq!(roster.screens().len(), 4);
        assert!(roster.watch(&fifth, true).is_none());
        assert_eq!(roster.watch(&active, false).as_deref(), Some("one"));
        assert!(roster.watch(&first, true).is_some());
        assert!(roster.watch(&active, false).is_none());
        a.tracks[0].sid = "new".into();
        roster.update(vec![a.clone()]);
        assert!(roster.watch(&first, true).is_none());
        assert_eq!(roster.screens().len(), 3);
        assert!(roster.watch(&fifth, true).is_some());
        a.tracks.clear();
        roster.update(vec![a]);
        assert!(matches!(
            roster.peer("alice").unwrap().screen,
            RemoteScreen::None
        ));
        let mut left = participant("bob", "two");
        left.state = lk::participant_info::State::Disconnected.into();
        roster.update(vec![left]);
        assert_eq!(roster.screens().len(), 3);
        assert!(roster.watch(&second, true).is_none());
    }
}
