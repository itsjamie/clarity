//! The LiveKit video subscription authorizes screen video and its sound together.
use super::{Share, lk};

/// Start Unwatched. An enabled quality for this video enters Watching, or
/// Waiting if LiveKit has yet to announce the first viewer. The first peer
/// releases a waiting Watch. Neither state needs the SDP answer yet, but
/// only Watching permits a live sender. No enabled layers, last departure,
/// withdrawal or replacement clears both states. A pause keeps the Watch
/// but closes both media paths. Disposal is terminal.
#[derive(Default)]
pub(super) enum Audience {
    #[default]
    Unwatched,
    Waiting(String),
    Watching(String),
}

impl Audience {
    pub(super) fn feedback(
        &mut self,
        video: Option<&str>,
        update: &lk::SubscribedQualityUpdate,
        occupied: bool,
    ) {
        if video != Some(update.track_sid.as_str()) {
            return;
        }
        // Older LiveKit servers send the first codec's qualities directly.
        #[allow(deprecated)]
        let enabled = if update.subscribed_codecs.is_empty() {
            update.subscribed_qualities.iter().any(|q| q.enabled)
        } else {
            update
                .subscribed_codecs
                .iter()
                .flat_map(|c| &c.qualities)
                .any(|q| q.enabled)
        };
        *self = if !enabled {
            Self::Unwatched
        } else if occupied {
            Self::Watching(update.track_sid.clone())
        } else {
            Self::Waiting(update.track_sid.clone())
        };
    }

    pub(super) fn retain_video(&mut self, video: Option<&str>) {
        if matches!(self, Self::Waiting(id) | Self::Watching(id) if Some(id.as_str()) != video) {
            *self = Self::Unwatched;
        }
    }

    /// Apply a remote participant update. Return whether the sender gate changed.
    pub(super) fn roster(&mut self, occupied: bool) -> bool {
        match self {
            Self::Waiting(id) if occupied => {
                *self = Self::Watching(std::mem::take(id));
                true
            }
            Self::Waiting(_) | Self::Watching(_) if !occupied => {
                let sending = matches!(self, Self::Watching(_));
                *self = Self::Unwatched;
                sending
            }
            _ => false,
        }
    }

    pub(super) fn watching(&self, video: Option<&str>) -> bool {
        matches!(self, Self::Watching(id) if Some(id.as_str()) == video)
    }

    pub(super) fn apply(&self, share: &Share) {
        if let Some(sender) = share.live_sender() {
            sender.pause(!self.watching(share.video_sid()));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn update(id: &str, enabled: bool) -> lk::SubscribedQualityUpdate {
        lk::SubscribedQualityUpdate {
            track_sid: id.into(),
            subscribed_codecs: vec![lk::SubscribedCodec {
                qualities: vec![lk::SubscribedQuality {
                    enabled,
                    ..Default::default()
                }],
                ..Default::default()
            }],
            ..Default::default()
        }
    }

    #[test]
    fn only_a_subscription_for_the_current_video_allows_screen_output() {
        let mut viewers = Audience::default();
        let id = Some("video");
        assert!(!viewers.roster(true));
        viewers.feedback(id, &update("sound", true), true);
        assert!(!viewers.watching(id));
        viewers.feedback(id, &update("video", true), true);
        assert!(!viewers.watching(None));
        assert!(!viewers.watching(Some("replacement")));
        viewers.feedback(id, &update("old", false), true);
        assert!(viewers.watching(id));
        viewers.feedback(id, &update("video", false), true);
        assert!(!viewers.watching(id));
    }

    #[test]
    fn watch_before_the_first_roster_update_waits_for_a_viewer() {
        let mut viewers = Audience::default();
        let id = Some("video");
        viewers.feedback(id, &update("video", true), false);
        viewers.retain_video(id);
        viewers.feedback(id, &update("sound", false), false);
        assert!(!viewers.watching(id));
        assert!(viewers.roster(true));
        assert!(viewers.watching(id));
        assert!(!viewers.roster(true));
        assert!(viewers.roster(false));
        assert!(!viewers.watching(id));
    }

    #[test]
    fn stop_departure_and_retirement_cancel_a_watch_before_the_roster_arrives() {
        let mut viewers = Audience::default();
        let id = Some("video");
        for cancel in [
            |v: &mut Audience| v.feedback(Some("video"), &update("video", false), false),
            |v: &mut Audience| assert!(!v.roster(false)),
            |v: &mut Audience| v.retain_video(None),
            |v: &mut Audience| v.retain_video(Some("next")),
        ] {
            viewers.feedback(id, &update("video", true), false);
            cancel(&mut viewers);
            assert!(!viewers.roster(true));
            assert!(!viewers.watching(id));
        }
    }

    #[test]
    #[allow(deprecated)]
    fn an_empty_room_or_retired_share_needs_a_fresh_watch() {
        let mut viewers = Audience::default();
        let mut old = update("video", false);
        old.subscribed_codecs.clear();
        old.subscribed_qualities.push(lk::SubscribedQuality {
            enabled: true,
            ..Default::default()
        });
        for (id, occupied) in [(Some("video"), false), (None, true), (Some("next"), true)] {
            viewers.feedback(Some("video"), &old, true);
            assert!(viewers.watching(Some("video")));
            viewers.retain_video(id);
            viewers.roster(occupied);
            viewers.roster(true);
            assert!(!viewers.watching(Some("video")));
        }
        viewers.feedback(Some("next"), &old, true);
        assert!(!viewers.watching(Some("video")));
    }
}
