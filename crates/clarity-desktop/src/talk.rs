//! A shortcut belongs to the call which enabled it.
use clarity_client::voice::{VoicePress, VoiceRelease, voice_press};

/// Idle accepts only a fresh F8 down while the app has focus. Holding
/// owns the release guard until key-up, focus loss, a modal or shutdown.
/// Losing focus while held or seeing a suppressed down enters AwaitRelease,
/// even if no capture started. Only an observed key-up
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
    Suppressed,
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
            (Self::Holding(_), Stroke::Cancel) | (_, Stroke::Suppressed) => {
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
/// A dialog cancels a global hold but keeps the shortcut.
/// A lost global listener falls back to a focused binding with a warning
/// and requires key-up because a global press may still be held.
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

/// Turning on starts Window. Turning off, from any state, returns to
/// Manual. An interruption or giving up the global shortcut leaves Window
/// waiting for a release. The rest applies only while enabled.
enum Change {
    On,
    Off,
    Interrupt,
    #[cfg(any(windows, target_os = "linux"))]
    Started(GlobalTalk),
    /// Registration failed, so no global press can be held.
    #[cfg(any(windows, target_os = "linux"))]
    Refused,
    /// The listener ended. A global press may still be held.
    #[cfg(any(windows, target_os = "linux"))]
    Lost,
}

impl Talk {
    fn transition(&mut self, change: Change) {
        *self = match (&*self, change) {
            (Self::Manual, Change::On) => Self::Window(Key::Idle),
            (_, Change::Off) => Self::Manual,
            (Self::Manual, _) | (_, Change::On) => return,
            (_, Change::Interrupt) => Self::Window(Key::AwaitRelease),
            #[cfg(any(windows, target_os = "linux"))]
            (_, Change::Started(listener)) => Self::Global(listener),
            #[cfg(any(windows, target_os = "linux"))]
            (_, Change::Refused) => Self::Unavailable(Key::Idle),
            #[cfg(any(windows, target_os = "linux"))]
            (_, Change::Lost) => Self::Unavailable(Key::AwaitRelease),
        };
    }

    /// Release any live key, including queued global presses. Re-arming
    /// after transport loss requires a focused release or explicit opt-in.
    pub(super) fn interrupt(&mut self) {
        self.transition(Change::Interrupt);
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
                if let Ok(press) = listener.poll(ctx, allowed) {
                    return press;
                }
                self.transition(Change::Lost);
                return None;
            }
        };
        // eframe can run logic with the previous key batch while hidden.
        // Viewport information and raw focus still update in those frames.
        let (focused, down, up, last_down, fresh) = ctx.input(|i| {
            let mut keys = i.events.iter().filter_map(|event| match event {
                egui::Event::Key {
                    key: egui::Key::F8,
                    pressed,
                    repeat,
                    ..
                } => Some((*pressed, *repeat)),
                _ => None,
            });
            (
                i.raw.focused
                    && i.viewport().focused != Some(false)
                    && i.viewport().visible() != Some(false)
                    && !i.events.contains(&egui::Event::WindowFocused(false)),
                i.key_down(egui::Key::F8),
                i.key_released(egui::Key::F8),
                matches!(keys.clone().next_back(), Some((true, _))),
                keys.any(|key| key == (true, false)),
            )
        });
        // Focus loss clears egui's down set, even when this batch also
        // contains the start of a press. A repeat may then look fresh.
        if !allowed || !focused {
            key.transition(if down || last_down {
                Stroke::Suppressed
            } else {
                Stroke::Cancel
            });
        } else if up {
            // A second press after release in this batch is still held.
            key.transition(if down {
                Stroke::Suppressed
            } else {
                Stroke::Release
            });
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

    pub(super) fn controls(&mut self, ui: &mut egui::Ui, rt: &tokio::runtime::Handle) {
        #[cfg(not(any(windows, target_os = "linux")))]
        let _ = rt;
        let mut enabled = self.enabled();
        ui.horizontal_wrapped(|ui| {
            if ui.checkbox(&mut enabled, "Push to talk").changed() {
                self.transition(if enabled { Change::On } else { Change::Off });
            }
            if !enabled {
                return;
            }
            #[cfg(any(windows, target_os = "linux"))]
            {
                let mut global = matches!(self, Self::Global(_));
                if ui.checkbox(&mut global, GlobalTalk::LABEL).changed() {
                    self.transition(if global {
                        GlobalTalk::start(ui.ctx().clone(), rt)
                            .map_or(Change::Refused, Change::Started)
                    } else {
                        Change::Interrupt
                    });
                }
                if let Self::Global(listener) = self {
                    ui.small(listener.hint());
                    return;
                }
                if matches!(self, Self::Unavailable(_)) {
                    ui.small("Global shortcut unavailable. Check permissions or conflicts and try again.");
                }
            }
            let key = match self {
                Self::Window(key) => key,
                #[cfg(any(windows, target_os = "linux"))]
                Self::Unavailable(key) => key,
                _ => return,
            };
            if matches!(key, Key::AwaitRelease) {
                ui.small("Release F8 here before talking again.");
            }
            ui.small("Hold F8 while Clarity has focus.");
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frame(ctx: &egui::Context, talk: &mut Talk, down: bool) -> Option<VoicePress> {
        key_frame(ctx, talk, down, true)
    }

    fn key_frame(
        ctx: &egui::Context,
        talk: &mut Talk,
        down: bool,
        allowed: bool,
    ) -> Option<VoicePress> {
        let mut input = egui::RawInput::default();
        input.events.push(f8(down));
        let mut press = None;
        let mut output = ctx.run_ui(input, |ui| {
            if let Some(p) = talk.poll(ui.ctx(), allowed) {
                press = Some(p)
            }
        });
        output.textures_delta.clear();
        press
    }

    fn f8(down: bool) -> egui::Event {
        egui::Event::Key {
            key: egui::Key::F8,
            physical_key: None,
            pressed: down,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        }
    }

    #[test]
    fn release_then_repress_in_one_frame_cannot_rearm_a_held_key() {
        for blur in [true, false] {
            let ctx = egui::Context::default();
            let mut talk = Talk::Window(Key::Idle);
            let press = frame(&ctx, &mut talk, true).unwrap();
            let mut input = egui::RawInput::default();
            input.events.extend([f8(false), f8(true)]);
            if blur {
                input.events.push(egui::Event::WindowFocused(false));
            }
            let _ = ctx.run_ui(input, |ui| assert!(talk.poll(ui.ctx(), true).is_none()));
            assert!(!press.is_held());
            assert!(matches!(talk, Talk::Window(Key::AwaitRelease)));
            assert!(frame(&ctx, &mut talk, false).is_none());
            assert!(frame(&ctx, &mut talk, true).unwrap().is_held());
        }
    }

    #[test]
    fn a_press_during_a_dialog_cannot_start_talking_after_focus_returns() {
        let ctx = egui::Context::default();
        let mut talk = Talk::Window(Key::Idle);
        assert!(key_frame(&ctx, &mut talk, true, false).is_none());
        let lost = egui::RawInput {
            focused: false,
            events: vec![egui::Event::WindowFocused(false)],
            ..Default::default()
        };
        let _ = ctx.run_ui(lost, |ui| assert!(talk.poll(ui.ctx(), false).is_none()));
        assert!(frame(&ctx, &mut talk, true).is_none());
        assert!(frame(&ctx, &mut talk, false).is_none());
        assert!(frame(&ctx, &mut talk, true).unwrap().is_held());
    }

    #[cfg(windows)]
    #[test]
    fn a_dialog_discards_a_global_press_but_keeps_the_shortcut() {
        let ctx = egui::Context::default();
        let (tx, presses) = std::sync::mpsc::sync_channel(1);
        let mut talk = Talk::Global(GlobalTalk::with_presses(presses));
        let (_held, press) = voice_press();
        tx.send(press).unwrap();
        assert!(talk.poll(&ctx, false).is_none());
        assert!(matches!(talk, Talk::Global(_)));
        let (_next, press) = voice_press();
        tx.send(press).unwrap();
        assert!(talk.poll(&ctx, true).unwrap().is_held());
        drop(tx);
        assert!(talk.poll(&ctx, true).is_none());
        assert!(matches!(talk, Talk::Unavailable(Key::AwaitRelease)));
    }

    #[test]
    fn suppressed_down_retires_any_guard_and_waits_for_release() {
        for mut key in [Key::Idle, Key::Holding(1), Key::AwaitRelease] {
            assert!(!key.transition(Stroke::Suppressed));
            assert!(matches!(key, Key::AwaitRelease));
            assert!(!key.transition(Stroke::Press(2)));
            assert!(!key.transition(Stroke::Release));
            assert!(key.transition(Stroke::Press(3)));
        }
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
    fn turning_on_and_off_or_interrupting_picks_the_key_state() {
        let mut talk = Talk::Manual;
        talk.transition(Change::Interrupt);
        assert!(matches!(talk, Talk::Manual));
        talk.transition(Change::On);
        assert!(matches!(talk, Talk::Window(Key::Idle)));
        talk.transition(Change::Interrupt);
        talk.transition(Change::On);
        assert!(matches!(talk, Talk::Window(Key::AwaitRelease)));
        talk.transition(Change::Off);
        assert!(matches!(talk, Talk::Manual));
    }

    #[cfg(any(windows, target_os = "linux"))]
    #[test]
    fn a_refused_global_shortcut_needs_no_release_but_a_lost_one_does() {
        let mut talk = Talk::Manual;
        for change in [Change::Refused, Change::Lost] {
            talk.transition(change);
            assert!(matches!(talk, Talk::Manual));
        }
        talk.transition(Change::On);
        talk.transition(Change::Refused);
        assert!(matches!(talk, Talk::Unavailable(Key::Idle)));
        talk.transition(Change::Lost);
        assert!(matches!(talk, Talk::Unavailable(Key::AwaitRelease)));
        talk.transition(Change::Off);
        assert!(matches!(talk, Talk::Manual));
    }

    #[cfg(windows)]
    #[test]
    fn a_started_global_shortcut_replaces_the_window_key_until_given_up() {
        let listener = || GlobalTalk::with_presses(std::sync::mpsc::sync_channel(1).1);
        let mut talk = Talk::Manual;
        talk.transition(Change::Started(listener()));
        assert!(matches!(talk, Talk::Manual));
        talk.transition(Change::On);
        talk.transition(Change::Started(listener()));
        assert!(matches!(talk, Talk::Global(_)));
        talk.transition(Change::Interrupt);
        assert!(matches!(talk, Talk::Window(Key::AwaitRelease)));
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
