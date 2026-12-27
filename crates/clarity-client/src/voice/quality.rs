use super::{Out, RemoteScreen, Roster, ScreenStats, VoicePeer, lk};
use clarity_media::Quiet;
use std::sync::Arc;

/// Each subscription starts Auto. Saving requests the lowest layer until
/// the user chooses Auto. Five percent loss limits one video, or both for
/// microphone loss. Three consecutive samples at <=1% video loss lift the
/// automatic cap. A still picture sends too few packets for a loss rate,
/// so an interval that lost none of them counts too, and one that sent
/// nothing leaves the streak alone. Missing samples or intervals without a
/// decoded frame break it, unless nobody looks and so none was wanted. Pause
/// preserves the selected layer, which is reapplied when forwarding resumes.
/// Unwatch discards it.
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
            Self::Limited { .. } if reading.is_some_and(|s| s.quiet == Quiet::Idle) => self,
            Self::Limited { speech, healthy } => {
                let clean = loss.is_some_and(|n| n <= 0.01)
                    || reading.is_some_and(|s| s.quiet == Quiet::Clean);
                if !clean || reading.is_none_or(|s| s.decoded_frames == 0 && !s.unseen) {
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
                    && let Some(video) = self.catalog.video(sid)
                    && !prior.iter().any(|id| id == video) =>
                {
                    Some(quality.request(video.into()))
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
            return self
                .catalog
                .video(sid)
                .map(|video| quality.request(video.into()));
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
            let Some(video) = self.catalog.video(sid) else {
                continue;
            };
            let next = readings
                .iter()
                .find_map(|(id, sample)| (!*paused && id == video).then_some(*sample));
            let decision = quality.sample(speech, next);
            let progress = startup.sample(next, now);
            changed |= progress != *startup;
            *startup = progress;
            if decision.layer() != quality.layer() {
                requests.push(decision.request(video.into()));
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
    use super::{Quiet, ScreenQuality::*, ScreenStats};

    fn reading(lost: u64, expected: u64) -> Option<ScreenStats> {
        Some(ScreenStats {
            loss: clarity_media::PacketLoss::new(lost, expected),
            decoded_frames: 1,
            ..Default::default()
        })
    }

    #[test]
    fn a_still_picture_recovers_without_enough_packets_for_a_loss_rate() {
        let still = |quiet, decoded_frames| {
            Some(ScreenStats {
                quiet,
                decoded_frames,
                ..Default::default()
            })
        };
        let limited = Auto.sample(false, reading(5, 100));
        let once = limited.sample(false, still(Quiet::Clean, 1));
        assert_ne!(once, limited);
        // Nothing at all was sent, which proves neither health nor a stall.
        assert_eq!(once.sample(false, still(Quiet::Idle, 0)), once);
        assert_eq!(once.sample(false, still(Quiet::Clean, 0)), limited);
        let twice = once.sample(false, still(Quiet::Clean, 1));
        assert_eq!(twice.sample(false, still(Quiet::Clean, 1)), Auto);
    }

    #[test]
    fn a_screen_that_nobody_looks_at_recovers_by_its_packets_alone() {
        let unseen = |lost| {
            reading(lost, 100).map(|sample| ScreenStats {
                decoded_frames: 0,
                unseen: true,
                ..sample
            })
        };
        let limited = Auto.sample(false, unseen(5));
        let twice = limited.sample(false, unseen(0)).sample(false, unseen(0));
        assert_eq!(twice.sample(false, unseen(5)), limited);
        assert_eq!(twice.sample(false, unseen(0)), Auto);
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
