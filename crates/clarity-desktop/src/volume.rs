//! How loud somebody or something is for this listener, the same in a call and in a room.

use egui::{Align, Color32, FontId, Layout, Sense, Ui, vec2};

use crate::{
    icons::Icon,
    theme::Palette,
    ui::{IconButton, Kind, line, put, slider},
};

/// Each microphone and each watched screen owns an independent volume.
///
/// - `Playing` starts at the saved percentage for a friend's microphone, otherwise 100.
/// - `Dragging` previews the slider until its release commits the level.
/// - `Muted` is silent and keeps the last percentage for when it is over.
///
/// No terminal states. A volume goes with whom it belongs to. A new sound of the same screen keeps
/// it, but drops an unfinished drag. Only committed microphone percentages follow
/// a friend into another call. Mutes and screen levels stay with this participant.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Volume {
    Playing(u16),
    Dragging(u16),
    Muted(u16),
}

impl Default for Volume {
    fn default() -> Self {
        Self::Playing(100)
    }
}

impl Volume {
    pub fn percent(self) -> u16 {
        match self {
            Self::Playing(n) | Self::Dragging(n) | Self::Muted(n) => n,
        }
    }

    pub fn muted(self) -> bool {
        matches!(self, Self::Muted(_))
    }

    /// Nothing comes through, because it is muted or all the way down.
    pub fn silent(self) -> bool {
        self.muted() || self.percent() == 0
    }

    /// What comes through now, as a factor.
    pub fn level(self) -> f64 {
        match self {
            Self::Muted(_) => 0.0,
            Self::Playing(n) | Self::Dragging(n) => f64::from(n) / 100.0,
        }
    }

    /// Returns the level that this commits, if it does.
    pub fn set(&mut self, value: u16, dragging: bool) -> Option<f64> {
        if self.muted() {
            return None;
        }
        let value = value.min(200);
        if dragging {
            *self = Self::Dragging(value);
            return None;
        }
        *self = Self::Playing(value);
        Some(self.level())
    }

    /// Takes over the level that plays.
    pub fn restore(&mut self, level: f64) {
        if level == 0.0 && self.muted() {
            return;
        }
        *self = Self::Playing((level * 100.0).round() as u16);
    }

    /// Mutes it, or undoes that. Returns the level from now on.
    pub fn toggle(&mut self) -> f64 {
        *self = match *self {
            Self::Muted(n) => Self::Playing(n),
            Self::Playing(n) | Self::Dragging(n) => Self::Muted(n),
        };
        self.level()
    }
}

/// What somebody did with a volume.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Sound {
    /// Mute it, or undo that.
    Mute,
    /// A new percentage, and whether the drag goes on.
    Level(u16, bool),
}

/// A button that mutes, a slider and the percentage in one line.
#[must_use = "call show"]
pub struct VolumeRow<'a> {
    label: &'a str,
    /// What the button does: mute, unmute.
    words: [&'a str; 2],
    volume: Volume,
    most: f32,
    kind: Kind,
}

impl<'a> VolumeRow<'a> {
    /// Of a person, who can be louder than they are. The `label` is the name of the slider.
    pub fn voice(label: &'a str, volume: Volume) -> Self {
        Self {
            label,
            words: ["Mute for me", "Unmute for me"],
            volume,
            most: 200.0,
            kind: Kind::Ghost,
        }
    }

    /// Of a shared screen.
    pub fn screen(label: &'a str, volume: Volume) -> Self {
        Self {
            words: ["Mute this screen", "Unmute this screen"],
            most: 100.0,
            ..Self::voice(label, volume)
        }
    }

    /// Of a video.
    pub fn video(volume: Volume) -> Self {
        Self {
            words: ["Mute", "Unmute"],
            ..Self::screen("Volume", volume)
        }
    }

    /// Over a picture, which can have any color.
    pub fn over_picture(mut self) -> Self {
        self.kind = Kind::Over;
        self
    }

    pub fn show(self, ui: &mut Ui, pal: &Palette, width: f32) -> Option<Sound> {
        const HEIGHT: f32 = 32.0;
        const NUMBER: f32 = 36.0;
        let Self {
            label,
            words: [mute, unmute],
            volume,
            most,
            kind,
        } = self;
        let layout = Layout::left_to_right(Align::Center);
        ui.allocate_ui_with_layout(vec2(width, HEIGHT), layout, |ui| {
            ui.spacing_mut().item_spacing.x = 4.0;
            let button = match volume {
                Volume::Muted(_) => IconButton::new(Icon::SpeakerOff, unmute).kind(Kind::Danger),
                _ if volume.silent() => IconButton::new(Icon::SpeakerOff, mute).kind(kind),
                _ => IconButton::new(Icon::Speaker, mute).kind(kind),
            };
            let muted = button.size(HEIGHT).show(ui, pal).clicked();
            let mut percent = f32::from(volume.percent());
            let shown = format!("{}%", volume.percent());
            let room = vec2(width - HEIGHT - NUMBER - 8.0, HEIGHT);
            let slider = ui
                .allocate_ui_with_layout(room, layout, |ui| {
                    ui.add_enabled_ui(!volume.muted(), |ui| {
                        slider(ui, pal, label, &mut percent, 0.0..=most, 5.0, &shown)
                    })
                    .inner
                })
                .inner;
            let ink = match kind {
                Kind::Over => Color32::WHITE,
                _ => pal.text_muted,
            };
            let number = line(ui, &shown, FontId::proportional(12.5), ink, NUMBER);
            let (rect, _) = ui.allocate_exact_size(vec2(NUMBER, HEIGHT), Sense::hover());
            put(ui, rect.right_center() - vec2(number.size().x, 0.0), number);
            let ended = matches!(volume, Volume::Dragging(_)) && !slider.dragged();
            if muted {
                return Some(Sound::Mute);
            }
            let changed = slider.changed() || ended;
            changed.then(|| Sound::Level(percent.round() as u16, slider.dragged()))
        })
        .inner
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn volume_sends_once_on_release_and_mute_preserves_the_selected_level() {
        let mut volume = Volume::Playing(100);
        assert_eq!(volume.set(120, true), None);
        assert_eq!(volume.set(150, true), None);
        assert_eq!(volume.percent(), 150);
        assert_eq!(volume.set(150, false), Some(1.5));
        assert_eq!(volume.toggle(), 0.0);
        assert_eq!(volume.set(15, false), None);
        assert_eq!(volume.toggle(), 1.5);
        assert_eq!(volume.set(300, false), Some(2.0));
        assert_eq!(volume.set(0, false), Some(0.0));
        assert_eq!(volume.set(85, true), None);
        assert_eq!(volume.toggle(), 0.0);
        assert_eq!(volume.toggle(), 0.85);
    }

    #[test]
    fn reconnect_discards_uncommitted_slider_changes_and_retains_mute() {
        let mut volume = Volume::Dragging(155);
        volume.restore(0.57);
        assert_eq!(volume, Volume::Playing(57));
        volume.toggle();
        volume.restore(0.0);
        assert_eq!(volume, Volume::Muted(57));
    }
}
