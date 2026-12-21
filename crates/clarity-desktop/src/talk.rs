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

#[cfg(any(test, target_os = "linux"))]
#[path = "talk_linux.rs"]
mod portal;
#[cfg(windows)]
use crate::talk_windows::GlobalTalk;
#[cfg(target_os = "linux")]
use portal::GlobalTalk;

/// Manual is the default for each session. Enabling selects Window.
/// Global requires opt-in and a Windows registration or Linux portal grant.
/// Failure or cancellation falls back to Window with a visible warning.
/// Leaving or turning off drops all guards and registrations.
#[derive(Default)]
pub(super) enum Talk {
    #[default]
    Manual,
    Window(Key<VoiceRelease>),
    #[cfg(any(windows, target_os = "linux"))]
    Global(GlobalTalk),
    #[cfg(any(windows, target_os = "linux"))]
    Unavailable(Key<VoiceRelease>),
}

impl Talk {
    /// Release any live key, including queued global presses. Re-arming
    /// after transport loss requires a focused release or explicit opt-in.
    pub(super) fn interrupt(&mut self) {
        if self.enabled() {
            *self = Self::Window(Key::AwaitRelease);
        }
    }

    pub(super) fn enabled(&self) -> bool {
        !matches!(self, Self::Manual)
    }

    pub(super) fn poll(&mut self, ctx: &egui::Context, allowed: bool) -> Option<VoicePress> {
        let key = match self {
            Self::Manual => return None,
            Self::Window(key) => key,
            #[cfg(any(windows, target_os = "linux"))]
            Self::Unavailable(key) => key,
            #[cfg(any(windows, target_os = "linux"))]
            Self::Global(listener) => {
                if allowed
                    && let Ok(press) = listener.poll(
                        #[cfg(target_os = "linux")]
                        ctx,
                    )
                {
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

    pub(super) fn controls(
        &mut self,
        ui: &mut egui::Ui,
        #[cfg(target_os = "linux")] rt: &tokio::runtime::Handle,
    ) {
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
            #[cfg(any(windows, target_os = "linux"))]
            {
                let mut global = matches!(self, Self::Global(_));
                #[cfg(windows)]
                let label = "Reserve F8 across apps";
                #[cfg(target_os = "linux")]
                let label = "Use a global shortcut";
                if ui.checkbox(&mut global, label).changed() {
                    *self = if global {
                        #[cfg(target_os = "linux")]
                        { Self::Global(GlobalTalk::start(ui.ctx().clone(), rt)) }
                        #[cfg(windows)]
                        match GlobalTalk::start(ui.ctx().clone()) {
                            Ok(listener) => Self::Global(listener),
                            Err(_) => Self::Unavailable(Key::Idle),
                        }
                    } else {
                        Self::Window(Key::Idle)
                    };
                }
                #[cfg(target_os = "linux")]
                if let Self::Global(listener) = self {
                    ui.small(listener.hint());
                    return;
                }
                #[cfg(windows)]
                if matches!(self, Self::Global(_)) {
                    ui.small("Hold F8 to talk. Switching windows releases it.");
                    return;
                }
                if matches!(self, Self::Unavailable(_)) {
                    ui.small("Global shortcut unavailable. Check permissions or conflicts and try again.");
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
    fn transport_loss_retires_a_held_key_until_release() {
        let mut manual = Talk::Manual;
        manual.interrupt();
        assert!(!manual.enabled());
        let (release, press) = voice_press();
        let mut talk = Talk::Window(Key::Holding(release));
        talk.interrupt();
        assert!(!press.is_held());
        assert!(matches!(talk, Talk::Window(Key::AwaitRelease)));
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
