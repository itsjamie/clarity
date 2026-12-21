use super::{Roster, VoicePeer, lk};
use clarity_media::FrameSink;
use std::sync::Arc;

pub const WATCH_LIMIT: usize = 2;

/// A participant starts with None. A screen publication becomes Available.
/// A matching Watch allocates one latest-frame slot. Participant updates
/// retain it across SFU mute changes only for the same account and track.
/// Stop returns to Available. Replacement, removal and reconnect discard
/// the selection. Old controls cannot affect a new publication or slot.
#[derive(Clone, Default)]
pub enum RemoteScreen {
    #[default]
    None,
    Available {
        sid: String,
        paused: bool,
    },
    Watching {
        sid: String,
        paused: bool,
        frames: FrameSink,
    },
}

impl PartialEq for RemoteScreen {
    fn eq(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::None, Self::None) => true,
            (
                Self::Available { sid, paused },
                Self::Available {
                    sid: other,
                    paused: mute,
                },
            ) => sid == other && paused == mute,
            (
                Self::Watching {
                    sid,
                    paused,
                    frames,
                },
                Self::Watching {
                    sid: other,
                    paused: mute,
                    frames: slot,
                },
            ) => sid == other && paused == mute && Arc::ptr_eq(frames, slot),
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
        if let Some(peer) = previous
            && peer.code == code
            && let Self::Watching { sid, frames, .. } = &peer.screen
            && sid == &track.sid
        {
            return Self::Watching {
                sid: sid.clone(),
                paused: track.muted,
                frames: frames.clone(),
            };
        }
        Self::Available {
            sid: track.sid.clone(),
            paused: track.muted,
        }
    }
}

impl Roster {
    pub(super) fn screens(&self) -> Vec<(String, String, FrameSink)> {
        self.peers
            .values()
            .filter_map(|(peer, _)| match &peer.screen {
                RemoteScreen::Watching { sid, frames, .. } => {
                    Some((peer.sid.clone(), sid.clone(), frames.clone()))
                }
                _ => None,
            })
            .collect()
    }

    pub(super) fn watch(&mut self, target: &VoicePeer, enable: bool) -> Option<String> {
        use RemoteScreen::{Available, Watching};
        if enable && self.screens().len() >= WATCH_LIMIT {
            return None;
        }
        let (peer, _) = self.peers.get_mut(&target.sid)?;
        if !peer.same_participant(target) {
            return None;
        }
        let (next, track) = match (&peer.screen, &target.screen, enable) {
            (Available { sid, paused }, Available { sid: selected, .. }, true)
                if sid == selected =>
            {
                (
                    Watching {
                        sid: sid.clone(),
                        paused: *paused,
                        frames: FrameSink::default(),
                    },
                    sid.clone(),
                )
            }
            (
                Watching {
                    sid,
                    paused,
                    frames,
                },
                Watching { frames: slot, .. },
                false,
            ) if Arc::ptr_eq(frames, slot) => (
                Available {
                    sid: sid.clone(),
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
