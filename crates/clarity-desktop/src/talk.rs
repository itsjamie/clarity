//! A shortcut belongs to the call which enabled it.
use clarity_client::voice::{VoicePress, VoiceRelease, voice_press};

/// Idle accepts only a fresh F8 down while the app has focus. Holding
/// owns the release guard until key-up, focus loss, a modal or shutdown.
/// Losing focus while held enters AwaitRelease. Only an observed key-up
/// rearms Idle because the first repeat after focus gain can look fresh.
#[derive(Default)]
pub(super) enum Key<T> {
    #[default]
    Idle,
    Holding(T),
    AwaitRelease,
}

enum Stroke<T> {
    Press(T),
    Release,
    Cancel,
}

impl<T> Key<T> {
    fn transition(&mut self, stroke: Stroke<T>) -> bool {
        match (&*self, stroke) {
            (Self::Idle, Stroke::Press(guard)) => {
                *self = Self::Holding(guard);
                true
            }
            (_, Stroke::Release) => {
                *self = Self::Idle;
                false
            }
            (Self::Holding(_), Stroke::Cancel) => {
                *self = Self::AwaitRelease;
                false
            }
            (_, Stroke::Cancel | Stroke::Press(_)) => false,
        }
    }
}

/// Manual is the default for each session. Enabling selects Window.
/// Windows Global is opt-in and reserves F8 only on successful registration.
/// Failure or cancellation falls back to Window with a visible warning.
/// Leaving or turning off drops all guards and registrations.
#[derive(Default)]
pub(super) enum Talk {
    #[default]
    Manual,
    Window(Key<VoiceRelease>),
    #[cfg(windows)]
    Global(crate::talk_windows::GlobalTalk),
    #[cfg(windows)]
    Unavailable(Key<VoiceRelease>),
}

impl Talk {
    pub(super) fn enabled(&self) -> bool {
        !matches!(self, Self::Manual)
    }

    pub(super) fn poll(&mut self, ctx: &egui::Context, allowed: bool) -> Option<VoicePress> {
        let key = match self {
            Self::Manual => return None,
            Self::Window(key) => key,
            #[cfg(windows)]
            Self::Unavailable(key) => key,
            #[cfg(windows)]
            Self::Global(listener) => {
                if allowed && let Ok(press) = listener.poll() {
                    return press;
                }
                *self = Self::Unavailable(Key::Idle);
                return None;
            }
        };
        // eframe can run logic with the previous key batch while hidden.
        // Viewport information and raw focus still update in those frames.
        let (focused, down, up, fresh) = ctx.input(|i| {
            (
                i.raw.focused
                    && i.viewport().focused != Some(false)
                    && i.viewport().visible() != Some(false)
                    && !i.events.contains(&egui::Event::WindowFocused(false)),
                i.key_down(egui::Key::F8),
                i.key_released(egui::Key::F8),
                i.events.iter().any(|e| {
                    matches!(
                        e,
                        egui::Event::Key {
                            key: egui::Key::F8,
                            pressed: true,
                            repeat: false,
                            ..
                        }
                    )
                }),
            )
        });
        if !allowed || !focused {
            key.transition(Stroke::Cancel);
        } else if up {
            key.transition(Stroke::Release);
        } else if !down {
            key.transition(Stroke::Cancel);
        } else if fresh {
            let (guard, press) = voice_press();
            if key.transition(Stroke::Press(guard)) {
                return Some(press);
            }
        }
        None
    }

    pub(super) fn controls(&mut self, ui: &mut egui::Ui) {
        let mut enabled = self.enabled();
        ui.horizontal_wrapped(|ui| {
            if ui.checkbox(&mut enabled, "Push to talk").changed() {
                *self = if enabled {
                    Self::Window(Key::Idle)
                } else {
                    Self::Manual
                };
            }
            if !enabled {
                return;
            }
            if matches!(self, Self::Window(Key::AwaitRelease)) {
                ui.small("Release F8 here before talking again.");
            }
            #[cfg(windows)]
            {
                let mut global = matches!(self, Self::Global(_));
                if ui.checkbox(&mut global, "Reserve F8 across apps").changed() {
                    *self = if global {
                        match crate::talk_windows::GlobalTalk::start(ui.ctx().clone()) {
                            Ok(listener) => Self::Global(listener),
                            Err(_) => Self::Unavailable(Key::Idle),
                        }
                    } else {
                        Self::Window(Key::Idle)
                    };
                }
                if matches!(self, Self::Global(_)) {
                    ui.small("Hold F8 to talk. Switching windows releases it.");
                    return;
                }
                if matches!(self, Self::Unavailable(_)) {
                    ui.small("Global F8 unavailable. Check for conflicts and enable it again.");
                }
            }
            ui.small("Hold F8 while Clarity has focus.");
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frame(ctx: &egui::Context, talk: &mut Talk, down: bool) -> Option<VoicePress> {
        let mut input = egui::RawInput::default();
        input.events.push(egui::Event::Key {
            key: egui::Key::F8,
            physical_key: None,
            pressed: down,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        });
        let mut press = None;
        let mut output = ctx.run_ui(input, |ui| {
            if let Some(p) = talk.poll(ui.ctx(), true) {
                press = Some(p)
            }
        });
        output.textures_delta.clear();
        press
    }

    #[test]
    fn losing_and_regaining_focus_in_one_frame_still_cancels() {
        let ctx = egui::Context::default();
        let mut talk = Talk::Window(Key::Idle);
        let press = frame(&ctx, &mut talk, true).unwrap();
        let mut input = egui::RawInput::default();
        input.events.extend([
            egui::Event::WindowFocused(false),
            egui::Event::WindowFocused(true),
        ]);
        let mut output = ctx.run_ui(input, |ui| assert!(talk.poll(ui.ctx(), true).is_none()));
        output.textures_delta.clear();
        assert!(!press.is_held());
        assert!(frame(&ctx, &mut talk, true).is_none());
        assert!(frame(&ctx, &mut talk, false).is_none());
        assert!(frame(&ctx, &mut talk, true).is_some());
    }

    #[test]
    fn hidden_logic_releases_even_with_stale_keys_and_refocus_cannot_resume() {
        let ctx = egui::Context::default();
        let mut talk = Talk::Window(Key::Idle);
        let press = frame(&ctx, &mut talk, true).unwrap();
        assert!(press.is_held());
        let mut hidden = egui::RawInput::default();
        hidden
            .viewports
            .get_mut(&hidden.viewport_id)
            .unwrap()
            .minimized = Some(true);
        let _ = ctx.run_logic(&hidden, |ctx| assert!(talk.poll(ctx, true).is_none()));
        assert!(!press.is_held());
        assert!(matches!(talk, Talk::Window(Key::AwaitRelease)));
        assert!(frame(&ctx, &mut talk, true).is_none());
        assert!(frame(&ctx, &mut talk, false).is_none());
        let next = frame(&ctx, &mut talk, true).unwrap();
        assert!(next.is_held());
        assert!(frame(&ctx, &mut talk, false).is_none());
        assert!(!next.is_held());
    }

    #[test]
    fn a_second_down_cannot_replace_the_guard_and_release_is_idempotent() {
        let mut key = Key::Idle;
        assert!(key.transition(Stroke::Press(1)));
        assert!(!key.transition(Stroke::Press(2)));
        assert!(matches!(key, Key::Holding(1)));
        assert!(!key.transition(Stroke::Release));
        assert!(!key.transition(Stroke::Release));
        assert!(key.transition(Stroke::Press(3)));
    }

    #[test]
    fn cancelling_or_disabling_the_shortcut_retires_the_permission() {
        let (release, press) = voice_press();
        let mut talk = Talk::Window(Key::Holding(release));
        assert!(press.is_held());
        assert!(talk.poll(&egui::Context::default(), false).is_none());
        assert!(!press.is_held());
        let (release, press) = voice_press();
        drop(Talk::Window(Key::Holding(release)));
        assert!(!press.is_held());
        assert!(!Talk::default().enabled());
    }
}
