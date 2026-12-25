//! What a room shares on Windows, which has no dialog for that itself. "Share screen" and "Change
//! source" open the picker that calls use too. The sound belongs to the room, so here it only says
//! which one goes along.

use clarity_protocol::{RoomAccessPolicy, SharingState};
use eframe::egui::{Context, Ui};

use crate::host::RoomSound;
use crate::presenter::{AudioScope, Source, audience};
use crate::share_picker::{self, Ask, ENDS_A_PAUSE, Helper, List, Recent, What, Words};
use crate::state::{AppState, Overlay, Session};
use crate::theme::Palette;
use crate::ui::{Tone, note};

#[derive(Debug, Default, PartialEq)]
pub struct SourcePicker {
    /// None until somebody has looked what there is.
    list: Option<List>,
    /// Which sound goes along, in words.
    sound: String,
    policy: RoomAccessPolicy,
}

impl SourcePicker {
    pub fn new(policy: RoomAccessPolicy) -> Self {
        Self {
            policy,
            ..Default::default()
        }
    }

    #[cfg(any(test, debug_assertions))]
    pub fn made_up(list: List, policy: RoomAccessPolicy) -> Self {
        Self {
            list: Some(list),
            sound: AudioScope::Off.picker_description(),
            policy,
        }
    }

    fn look(&mut self, helper: Helper, scope: AudioScope, recent: &Recent) {
        self.sound = scope.picker_description();
        self.list = Some(match &self.list {
            Some(before) => before.again(helper, recent),
            // The room has asked this computer before it offers any of this.
            None => List::find(helper, recent, || None),
        });
    }
}

/// Which sound goes along with what is shared next. One that was switched off stays off.
fn along(sound: &RoomSound, scope: &AudioScope) -> AudioScope {
    match sound {
        RoomSound::Off => AudioScope::Off,
        RoomSound::On { .. } => scope.clone(),
    }
}

/// Without a `helper` nothing of this computer is looked at.
pub fn source_picker_modal(
    ctx: &Context,
    pal: &Palette,
    state: &mut AppState,
    helper: Option<Helper>,
) {
    let Session::Hosting { link, view } = &state.session else {
        return;
    };
    let scope = along(&view.sound, &link.audio_scope);
    let Overlay::SourcePicker(picker) = &mut state.overlay else {
        return;
    };
    if let Some(helper) = helper
        && (picker.list.is_none() || share_picker::came_back(ctx))
    {
        picker.look(helper, scope.clone(), &state.recent);
    }
    let who = format!("{}.", audience(picker.policy));
    let words = match view.sharing() {
        Some(SharingState::Live) => Words::instead(who),
        Some(SharingState::Paused) => Words::instead(format!("{ENDS_A_PAUSE} {who}")),
        Some(SharingState::Idle) | None => Words::first(who),
    };
    let mut list = picker.list.as_mut();
    if let Some(list) = &mut list {
        list.take_news(ctx);
    }
    let sound = |ui: &mut Ui| {
        note(ui, pal, Tone::Info, &picker.sound);
    };
    match share_picker::show(ctx, pal, &words, list, false, sound) {
        Some(Ask::Close) => state.close_overlay(),
        Some(Ask::Again) => {
            if let Some(helper) = helper {
                picker.look(helper, scope.clone(), &state.recent);
            }
        }
        Some(Ask::Share) => {
            let list = picker.list.as_mut();
            match (
                list.and_then(|list| list.confirm(&mut state.recent)),
                helper,
            ) {
                (Some(What::Captured(source)), _) => {
                    let share = Source::Target {
                        target: source.target,
                        tone_map: state.store.settings.hdr_tone_mapping,
                    };
                    state.share(share, source.name);
                }
                (Some(What::Pattern(name, pattern)), _) => {
                    state.share(Source::Pattern(pattern), name.to_owned());
                }
                // It is gone, and the list has to show what there is now.
                (None, Some(helper)) => picker.look(helper, scope, &state.recent),
                (None, None) => {}
            }
        }
        None => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_picker_says_no_sound_while_it_is_switched_off_in_the_room() {
        let mut sound = RoomSound::default();
        let says = |sound: &RoomSound| along(sound, &AudioScope::All);
        assert_eq!(says(&sound), AudioScope::All);
        sound.switch();
        assert_eq!(says(&sound), AudioScope::Off);
        let words = says(&sound).picker_description();
        assert!(words.starts_with("No sound."), "{words}");
        sound.switch();
        assert_eq!(says(&sound), AudioScope::All);
    }
}
