use super::{Roster, ScreenQuality, ScreenStats, VoicePeer, lk};
use clarity_media::FrameSink;
use std::sync::Arc;

pub const WATCH_LIMIT: usize = 2;

/// Waiting starts on watch or pause. Two consecutive feedback samples
/// with packets but no decoded frames move through Missing to Refreshing.
/// Empty samples reset the streak. Refreshing removes video for one tick,
/// then Done restores it. A decoded frame also enters Done. Only a new
/// selection or pause can rearm this one-shot recovery.
#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
pub enum FirstFrame {
    #[default]
    Waiting,
    Missing,
    Refreshing,
    Done,
}

impl FirstFrame {
    pub(super) fn sample(self, reading: Option<ScreenStats>) -> Self {
        match (self, reading) {
            (Self::Refreshing | Self::Done, _) => Self::Done,
            (_, Some(s)) if s.decoded_frames > 0 => Self::Done,
            (_, None | Some(ScreenStats { kbps: 0, .. })) => Self::Waiting,
            (Self::Waiting, _) => Self::Missing,
            (Self::Missing, _) => Self::Refreshing,
        }
    }
}

/// A participant starts with None. A screen publication becomes Available.
/// A matching Watch allocates one latest-frame slot. Participant updates
/// retain it across SFU mute changes only for the same account and track.
/// Pause still occupies a watch slot but suspends frame delivery and
/// resets the quality recovery streak. Resume starts fresh measurements.
/// Late display audio follows only a watched video. Its independent
/// volume survives audio changes and pause, and resets on a new Watch.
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
            })
            .map(|t| t.sid.clone());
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
            && sid == &track.sid
        {
            return Self::Watching {
                startup: if track.muted {
                    FirstFrame::Waiting
                } else {
                    *startup
                },
                sid: sid.clone(),
                paused: track.muted,
                frames: frames.clone(),
                audio,
                volume: *volume,
                quality: if track.muted {
                    quality.paused()
                } else {
                    *quality
                },
                stats: if track.muted { None } else { *stats },
            };
        }
        Self::Available {
            sid: track.sid.clone(),
            audio,
            paused: track.muted,
        }
    }
}

impl Roster {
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
                if !paused && *startup != FirstFrame::Refreshing {
                    tracks.push(sid.clone());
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
                frames.lock().expect("screen frames").take();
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
                } if *startup != FirstFrame::Refreshing => {
                    Some((peer.sid.clone(), sid.clone(), frames.clone()))
                }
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
    fn only_consecutive_traffic_without_a_first_frame_refreshes_once() {
        use FirstFrame::*;
        let stalled = Some(ScreenStats {
            kbps: 60,
            ..Default::default()
        });
        let playing = Some(ScreenStats {
            decoded_frames: 1,
            ..Default::default()
        });
        for state in [Waiting, Missing] {
            assert_eq!(state.sample(None), Waiting);
            assert_eq!(state.sample(Some(ScreenStats::default())), Waiting);
            assert_eq!(state.sample(playing), Done);
        }
        assert_eq!(Waiting.sample(stalled), Missing);
        assert_eq!(Missing.sample(stalled), Refreshing);
        assert_eq!(Refreshing.sample(None), Done);
        assert_eq!(Done.sample(stalled), Done);
    }

    #[test]
    fn stalled_start_refreshes_only_video_and_pause_cancels_the_pending_return() {
        let mut roster = Roster {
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
            roster.sample_screens(false, &stalled);
        }
        let prior = roster.screen_tracks();
        assert_eq!(roster.screens().len(), 1);
        assert!(prior.contains(&"b".to_string()) && prior.contains(&"sound".to_string()));
        assert!(!prior.contains(&"a".to_string()));
        roster.update(vec![alice.clone()]);
        assert_eq!(roster.screen_tracks(), prior);
        roster.sample_screens(false, &[]);
        assert_eq!(roster.screens().len(), 2);
        assert_eq!(roster.restored_layers(&prior).len(), 1);
        for _ in 0..3 {
            roster.sample_screens(false, &stalled);
            assert_eq!(roster.screens().len(), 2);
        }
        alice.tracks[0].muted = true;
        roster.update(vec![alice.clone()]);
        alice.tracks[0].muted = false;
        roster.update(vec![alice.clone()]);
        for _ in 0..2 {
            roster.sample_screens(false, &stalled);
        }
        assert_eq!(roster.screens().len(), 1);
        alice.tracks[0].muted = true;
        roster.update(vec![alice]);
        roster.sample_screens(false, &[]);
        assert!(!roster.screen_tracks().contains(&"a".to_string()));
    }

    #[test]
    fn brief_pause_keeps_the_watch_slot_but_restarts_quality_recovery() {
        let mut roster = Roster {
            local: "local".into(),
            peers: Default::default(),
        };
        let mut member = participant("alice", "a");
        roster.update(vec![member.clone()]);
        let alice = roster.peer("alice").unwrap().clone();
        roster.watch(&alice, true).unwrap();
        let slot = roster.screens().pop().unwrap().2;
        roster.sample_screens(true, &[]);
        let healthy = [(
            "a".into(),
            ScreenStats {
                loss: clarity_media::PacketLoss::new(0, 66),
                decoded_frames: 1,
                ..Default::default()
            },
        )];
        for _ in 0..2 {
            assert!(roster.sample_screens(false, &healthy).1.is_empty());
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
            assert!(roster.sample_screens(false, &healthy).1.is_empty());
        }
        assert_eq!(roster.sample_screens(false, &healthy).1.len(), 1);
    }

    #[test]
    fn a_stalled_decoder_cannot_upgrade_on_lossless_packets_alone() {
        let mut roster = Roster {
            local: "local".into(),
            peers: Default::default(),
        };
        roster.update(vec![participant("alice", "a")]);
        let alice = roster.peer("alice").unwrap().clone();
        roster.watch(&alice, true).unwrap();
        assert_eq!(roster.sample_screens(true, &[]).1.len(), 1);
        let readings = [(
            "a".into(),
            ScreenStats {
                loss: clarity_media::PacketLoss::new(0, 66),
                ..Default::default()
            },
        )];
        for _ in 0..3 {
            assert!(roster.sample_screens(false, &readings).1.is_empty());
        }
    }

    #[test]
    fn automatic_layer_requests_are_scoped_to_each_current_publication() {
        use super::super::Out;
        let mut roster = Roster {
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
        let (changed, mut requests) = roster.sample_screens(false, &readings);
        assert!(changed);
        assert_eq!(requests.len(), 1);
        check(requests.pop().unwrap(), "a", lk::VideoQuality::Low);
        assert!(roster.sample_screens(false, &readings).1.is_empty());
        let (_, mut requests) = roster.sample_screens(true, &readings);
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
    fn two_view_limit_and_late_stop_cannot_retire_a_reopened_screen() {
        let mut roster = Roster {
            local: "local".into(),
            peers: Default::default(),
        };
        let mut a = participant("alice", "one");
        assert!(
            roster
                .update(vec![
                    a.clone(),
                    participant("bob", "two"),
                    participant("cara", "three")
                ])
                .is_empty()
        );
        let first = roster.peer("alice").unwrap().clone();
        let second = roster.peer("bob").unwrap().clone();
        let third = roster.peer("cara").unwrap().clone();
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
        assert!(roster.watch(&third, true).is_none());
        assert_eq!(roster.watch(&active, false).as_deref(), Some("one"));
        assert!(roster.watch(&first, true).is_some());
        assert!(roster.watch(&active, false).is_none());
        a.tracks[0].sid = "new".into();
        roster.update(vec![a.clone()]);
        assert!(roster.watch(&first, true).is_none());
        assert_eq!(roster.screens().len(), 1);
        assert!(roster.watch(&third, true).is_some());
        a.tracks.clear();
        roster.update(vec![a]);
        assert!(matches!(
            roster.peer("alice").unwrap().screen,
            RemoteScreen::None
        ));
        let mut left = participant("bob", "two");
        left.state = lk::participant_info::State::Disconnected.into();
        roster.update(vec![left]);
        assert_eq!(roster.screens().len(), 1);
        assert!(roster.watch(&second, true).is_none());
    }
}
