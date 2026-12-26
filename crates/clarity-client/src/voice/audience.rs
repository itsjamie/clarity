//! The LiveKit video subscription authorizes screen video and its sound together.
use super::{Share, lk};

/// Start Unwatched. Enabled quality for the announced video enters
/// Watching, including while its SDP answer is pending. No enabled layers,
/// an empty call, withdrawal or replacement clears that decision. A pause
/// keeps the subscription but closes both media paths. Disposal is terminal.
#[derive(Default)]
pub(super) enum Audience {
    #[default]
    Unwatched,
    Watching(String),
}

impl Audience {
    pub(super) fn feedback(&mut self, video: Option<&str>, update: &lk::SubscribedQualityUpdate) {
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
        *self = if enabled {
            Self::Watching(update.track_sid.clone())
        } else {
            Self::Unwatched
        };
    }

    pub(super) fn reconcile(&mut self, video: Option<&str>, occupied: bool) {
        if !occupied || matches!(self, Self::Watching(id) if Some(id.as_str()) != video) {
            *self = Self::Unwatched;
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
        viewers.reconcile(id, true);
        viewers.feedback(id, &update("sound", true));
        assert!(!viewers.watching(id));
        viewers.feedback(id, &update("video", true));
        assert!(!viewers.watching(None));
        assert!(!viewers.watching(Some("replacement")));
        viewers.feedback(id, &update("old", false));
        assert!(viewers.watching(id));
        viewers.feedback(id, &update("video", false));
        assert!(!viewers.watching(id));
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
            viewers.feedback(Some("video"), &old);
            assert!(viewers.watching(Some("video")));
            viewers.reconcile(id, occupied);
            viewers.reconcile(Some("video"), true);
            assert!(!viewers.watching(Some("video")));
        }
        viewers.feedback(Some("next"), &old);
        assert!(!viewers.watching(Some("video")));
    }
}
