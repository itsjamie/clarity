use super::{Out, RemoteScreen, Roster, ScreenStats, VoicePeer, lk};
use std::sync::Arc;

/// Each subscription starts Auto. Saving requests the lowest layer until
/// the user chooses Auto. Five percent loss limits one video, or both for
/// microphone loss. Three consecutive samples at <=1% video loss lift the
/// automatic cap. Missing samples or intervals without a decoded frame
/// break the streak. Pause preserves the selected layer, which is
/// reapplied when forwarding resumes. Unwatch discards it.
#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
pub enum ScreenQuality {
    #[default]
    Auto,
    Saving,
    Limited {
        speech: bool,
        healthy: u8,
    },
}

impl ScreenQuality {
    pub(super) fn paused(self) -> Self {
        self.sample(false, None)
    }

    fn sample(self, speech: bool, reading: Option<ScreenStats>) -> Self {
        let loss = reading
            .and_then(|sample| sample.loss)
            .map(super::PacketLoss::fraction);
        match self {
            Self::Saving => self,
            _ if speech || loss.is_some_and(|n| n >= 0.05) => Self::Limited { speech, healthy: 0 },
            Self::Auto => self,
            Self::Limited { speech, healthy } => {
                if loss.is_none_or(|n| n > 0.01) || reading.is_none_or(|s| s.decoded_frames == 0) {
                    Self::Limited { speech, healthy: 0 }
                } else if healthy >= 2 {
                    Self::Auto
                } else {
                    Self::Limited {
                        speech,
                        healthy: healthy + 1,
                    }
                }
            }
        }
    }

    fn layer(self) -> lk::VideoQuality {
        match self {
            Self::Auto => lk::VideoQuality::High,
            Self::Saving | Self::Limited { .. } => lk::VideoQuality::Low,
        }
    }

    pub(super) fn request(self, sid: String) -> Out {
        Out::TrackSetting(lk::UpdateTrackSettings {
            track_sids: vec![sid],
            quality: self.layer().into(),
            ..Default::default()
        })
    }
}

impl Roster {
    pub(super) fn restored_layers(&self, prior: &[String]) -> Vec<Out> {
        self.peers
            .values()
            .filter_map(|(peer, _)| match &peer.screen {
                RemoteScreen::Watching {
                    sid,
                    quality,
                    startup,
                    paused: false,
                    ..
                } if !startup.refreshing()
                    && *quality != ScreenQuality::Auto
                    && !prior.contains(sid) =>
                {
                    Some(quality.request(sid.clone()))
                }
                _ => None,
            })
            .collect()
    }

    pub(super) fn quality(&mut self, target: &VoicePeer, save: bool) -> Option<Out> {
        let (peer, _) = self.peers.get_mut(&target.sid)?;
        if peer.same_participant(target)
            && let RemoteScreen::Watching {
                sid,
                frames,
                quality,
                ..
            } = &mut peer.screen
            && let RemoteScreen::Watching { frames: slot, .. } = &target.screen
            && Arc::ptr_eq(frames, slot)
            && save != (*quality == ScreenQuality::Saving)
        {
            *quality = if save {
                ScreenQuality::Saving
            } else {
                ScreenQuality::Auto
            };
            return Some(quality.request(sid.clone()));
        }
        None
    }

    pub(super) fn sample_screens(
        &mut self,
        speech: bool,
        readings: &[(String, ScreenStats)],
        now: super::Instant,
    ) -> (bool, Vec<Out>) {
        let mut changed = false;
        let mut requests = Vec::new();
        for (peer, _) in self.peers.values_mut() {
            let RemoteScreen::Watching {
                sid,
                startup,
                quality,
                stats,
                paused,
                ..
            } = &mut peer.screen
            else {
                continue;
            };
            let next = readings
                .iter()
                .find_map(|(id, sample)| (!*paused && id == sid).then_some(*sample));
            let decision = quality.sample(speech, next);
            let progress = startup.sample(next, now);
            changed |= progress != *startup;
            *startup = progress;
            if decision.layer() != quality.layer() {
                requests.push(decision.request(sid.clone()));
            }
            changed |= next != *stats || decision != *quality;
            *stats = next;
            *quality = decision;
        }
        (changed, requests)
    }
}

#[cfg(test)]
mod tests {
    use super::{ScreenQuality::*, ScreenStats};

    fn reading(lost: u64, expected: u64) -> Option<ScreenStats> {
        Some(ScreenStats {
            loss: clarity_media::PacketLoss::new(lost, expected),
            decoded_frames: 1,
            ..Default::default()
        })
    }

    #[test]
    fn speech_overrides_video_and_recovery_requires_three_consecutive_healthy_samples() {
        let video = Auto.sample(false, reading(5, 100));
        assert_eq!(
            video,
            Limited {
                speech: false,
                healthy: 0
            }
        );
        let limited = video.sample(true, None);
        assert_eq!(
            limited,
            Limited {
                speech: true,
                healthy: 0
            }
        );
        assert_eq!(Auto.sample(true, reading(0, 100)), limited);
        let almost = limited
            .sample(false, reading(1, 100))
            .sample(false, reading(0, 100));
        assert_eq!(
            almost,
            Limited {
                speech: true,
                healthy: 2
            }
        );
        assert_eq!(almost.sample(false, None), limited);
        assert_eq!(almost.sample(false, reading(1, 99)), limited);
        assert_eq!(almost.sample(false, reading(1, 100)), Auto);
        assert_eq!(Auto.sample(false, reading(49, 1000)), Auto);
        assert_eq!(Saving.sample(true, reading(9, 100)), Saving);
        assert_eq!(Saving.sample(false, reading(0, 100)), Saving);
    }
}
