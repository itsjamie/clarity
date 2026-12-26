//! The same compact viewer list for a room and a call. Only the presenter
//! sees names. The list is rebuilt from the current connections every draw.
use crate::{
    icons::Icon,
    theme::Palette,
    ui::{Button, Size, describe, keyed, plain, popover, strong, text},
};
use clarity_client::voice::{ShareStatus, VoiceEvent};
use clarity_protocol::ScreenAudience;
use egui::{ScrollArea, Ui, accesskit};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum AudienceChange {
    Started,
    Stopped,
}

/// Unknown until the voice worker confirms subscriptions for our video.
/// A snapshot replaces the entire list. A new viewer wins over simultaneous
/// departures, even with an unchanged headcount. Pause and an in-place source
/// change keep the list. Starting over, stopping, failure and recovery forget
/// it silently. The session dropping is terminal. No roster implies a watch.
#[derive(Default)]
pub(crate) enum Subscribers {
    #[default]
    Unknown,
    Known(ScreenAudience),
}

impl Subscribers {
    pub(crate) fn ids(&self) -> Option<&[String]> {
        match self {
            Self::Known(screen) => Some(&screen.viewers),
            Self::Unknown => None,
        }
    }

    pub(crate) fn observe(&mut self, event: &VoiceEvent) -> Option<AudienceChange> {
        match event {
            VoiceEvent::Audience(next) => {
                let prior = match self {
                    Self::Known(screen) if screen.video == next.video => screen.viewers.as_slice(),
                    _ => &[],
                };
                let change = if next.viewers.iter().any(|id| !prior.contains(id)) {
                    Some(AudienceChange::Started)
                } else if next.viewers.len() < prior.len() {
                    Some(AudienceChange::Stopped)
                } else {
                    None
                };
                *self = Self::Known(next.clone());
                change
            }
            VoiceEvent::Sharing(
                ShareStatus::Starting
                | ShareStatus::Stopping
                | ShareStatus::Failed
                | ShareStatus::Idle,
            )
            | VoiceEvent::ShareNotice(clarity_client::voice::ShareNotice::SourceGone)
            | VoiceEvent::Recovering
            | VoiceEvent::AudioUnavailable
            | VoiceEvent::Ended(_) => {
                *self = Self::Unknown;
                None
            }
            _ => None,
        }
    }
}

/// None means that this server cannot report subscribers. It must never
/// be presented as proof that a screen is unwatched.
pub(crate) fn show(ui: &mut Ui, pal: &Palette, viewers: Option<&[&str]>, budget: f32) {
    let count = viewers.map_or_else(
        || "Viewers".into(),
        |names| format!("{} watching", names.len()),
    );
    let names = viewers.unwrap_or_default();
    let caption = match viewers {
        None => "Viewer list unavailable on this server.".to_owned(),
        Some([]) => "Nobody is watching your screen.".to_owned(),
        Some(_) => format!("Watching your screen · {}", names.join(", ")),
    };
    // Never let a long guest name push sharing controls out of reach.
    let button = |label| {
        Button::ghost(label)
            .size(Size::Compact)
            .icon(Icon::Eye)
            .hint(&caption)
    };
    let with_names = format!("{count} · {}", names.join(", "));
    let short = viewers.map_or_else(|| "Viewers".to_owned(), |v| v.len().to_string());
    let label = if (1..=2).contains(&names.len()) && button(&with_names).natural(ui) <= budget {
        &with_names
    } else if button(&count).natural(ui) <= budget {
        &count
    } else {
        &short
    };
    let trigger = keyed(ui, "audience", |ui| button(label).show(ui, pal));
    describe(&trigger, |node| {
        node.set_label(count.as_str());
        node.set_description(caption.as_str());
        node.set_live(accesskit::Live::Polite);
    });
    popover(ui, pal, &trigger, 252.0, |ui| {
        ui.add(plain(strong("Watching your screen", 14.0, pal.text_bright)));
        ui.add_space(6.0);
        if names.is_empty() {
            ui.add(plain(text(&caption, 13.0, pal.text_muted)).wrap());
        } else {
            ScrollArea::vertical().max_height(260.0).show(ui, |ui| {
                for name in names {
                    ui.add(plain(text(*name, 13.0, pal.text)).wrap());
                }
            });
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use clarity_client::{
        VideoCodecId,
        voice::{ShareNotice, VoiceEnd},
    };

    #[test]
    fn the_audience_tracks_the_video_through_pauses_and_forgets_retired_tracks() {
        use AudienceChange::*;
        let mut audience = Subscribers::default();
        assert!(audience.ids().is_none());
        let watch = |video: &str, names: &[&str]| {
            VoiceEvent::Audience(ScreenAudience {
                video: video.into(),
                viewers: names.iter().map(|s| s.to_string()).collect(),
            })
        };
        assert_eq!(audience.observe(&watch("v", &[])), None);
        assert_eq!(audience.ids().unwrap().len(), 0);
        assert_eq!(audience.observe(&watch("v", &["one"])), Some(Started));
        assert_eq!(audience.observe(&watch("v", &["one"])), None);
        assert_eq!(audience.observe(&watch("v", &["two"])), Some(Started));
        for status in [
            ShareStatus::Paused(VideoCodecId::Vp8),
            ShareStatus::Changing(VideoCodecId::Vp8),
            ShareStatus::Live(VideoCodecId::Vp8),
        ] {
            assert_eq!(audience.observe(&VoiceEvent::Sharing(status)), None);
            assert_eq!(audience.ids().unwrap(), ["two"]);
        }
        assert_eq!(audience.observe(&watch("v", &[])), Some(Stopped));
        assert_eq!(audience.observe(&watch("v", &["two"])), Some(Started));
        assert_eq!(audience.observe(&watch("new", &[])), None);
        for event in [
            VoiceEvent::Sharing(ShareStatus::Starting),
            VoiceEvent::Sharing(ShareStatus::Idle),
            VoiceEvent::Sharing(ShareStatus::Stopping),
            VoiceEvent::Sharing(ShareStatus::Failed),
            VoiceEvent::ShareNotice(ShareNotice::SourceGone),
            VoiceEvent::AudioUnavailable,
            VoiceEvent::Recovering,
            VoiceEvent::Ended(VoiceEnd::Lost),
        ] {
            assert_eq!(audience.observe(&watch("v", &["a"])), Some(Started));
            assert_eq!(audience.observe(&event), None);
            assert!(audience.ids().is_none());
        }
    }
}
