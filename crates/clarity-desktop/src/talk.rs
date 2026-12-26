//! Push to talk. The choice is a setting, and every call listens for its key itself.
use clarity_client::voice::{VoicePress, VoiceRelease, voice_press};
use clarity_identity::TalkKey;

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

    fn cancelled(mut self) -> Self {
        self.transition(Stroke::Cancel);
        self
    }
}

#[cfg(any(test, target_os = "linux"))]
#[path = "talk_linux.rs"]
mod portal;
#[cfg(windows)]
use crate::talk_windows::GlobalTalk;
#[cfg(target_os = "linux")]
use portal::GlobalTalk;

/// How the microphone of this call opens. It follows the setting, also while
/// the call goes on.
///
/// - Manual: with a click.
/// - Window: while F8 is held and Clarity has the focus.
/// - Global: while the key is held, whatever has the focus. It has a Windows
///   registration or a Linux portal grant.
/// - Unavailable: like Window, for somebody who chose Global. The system
///   refused the shortcut or took it back.
///
/// A dialog, a lost connection and deafening cancel a hold and keep the
/// shortcut, so every press after that is a new one. Whoever leaves Global
/// with the key down has to let go of it first: its repeats would look like a
/// new press. Leaving the call or turning it off drops all guards and
/// registrations. No terminal state.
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

/// What happens to [`Talk`]. `down` says that a shortcut may still hold the key
/// down.
enum Change {
    Off,
    Window {
        down: bool,
    },
    #[cfg(any(windows, target_os = "linux"))]
    Started(GlobalTalk),
    /// There is no shortcut, or not any more.
    #[cfg(any(windows, target_os = "linux"))]
    Refused {
        down: bool,
    },
    /// The connection is lost, and with it what was being said.
    Interrupt,
}

impl Talk {
    fn transition(&mut self, change: Change) {
        *self = match (std::mem::take(self), change) {
            (_, Change::Off) => Self::Manual,
            (now, Change::Window { down }) => Self::Window(now.key(down)),
            #[cfg(any(windows, target_os = "linux"))]
            (_, Change::Started(listener)) => Self::Global(listener),
            #[cfg(any(windows, target_os = "linux"))]
            (now, Change::Refused { down }) => Self::Unavailable(now.key(down)),
            (Self::Window(key), Change::Interrupt) => Self::Window(key.cancelled()),
            #[cfg(any(windows, target_os = "linux"))]
            (Self::Unavailable(key), Change::Interrupt) => Self::Unavailable(key.cancelled()),
            // The next poll ends the hold of a shortcut, because nothing is
            // allowed while the connection is lost.
            (now, Change::Interrupt) => now,
        };
    }

    /// The key of the window as it goes on from here.
    fn key(self, down: bool) -> Key<VoiceRelease> {
        match self {
            Self::Window(key) => key,
            #[cfg(any(windows, target_os = "linux"))]
            Self::Unavailable(key) => key,
            _ if down => Key::AwaitRelease,
            _ => Key::Idle,
        }
    }

    /// Whether a shortcut may hold the key down.
    fn down(&self) -> bool {
        match self {
            #[cfg(any(windows, target_os = "linux"))]
            Self::Global(listener) => listener.is_down(),
            _ => false,
        }
    }

    /// Lets go of the key. The shortcut stays.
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
                let down = listener.is_down();
                self.transition(Change::Refused { down });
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

    /// Does what the setting says. Without `helper` there is nobody to ask for
    /// a shortcut.
    pub(super) fn choose(
        &mut self,
        choice: TalkKey,
        helper: Option<(&tokio::runtime::Handle, &egui::Context)>,
    ) {
        let down = self.down();
        self.transition(match choice {
            TalkKey::Off => Change::Off,
            #[cfg(any(windows, target_os = "linux"))]
            TalkKey::Anywhere => helper
                .and_then(|(rt, ctx)| GlobalTalk::start(ctx.clone(), rt).ok())
                .map_or(Change::Refused { down }, Change::Started),
            _ => Change::Window { down },
        });
    }

    pub(super) fn state(&self) -> PushToTalk {
        let stuck = |key: &Key<VoiceRelease>| matches!(key, Key::AwaitRelease);
        match self {
            Self::Manual => PushToTalk::Off,
            Self::Window(key) => PushToTalk::InApp { stuck: stuck(key) },
            #[cfg(any(windows, target_os = "linux"))]
            Self::Global(listener) => PushToTalk::Anywhere(listener.hint()),
            #[cfg(any(windows, target_os = "linux"))]
            Self::Unavailable(key) => PushToTalk::Refused { stuck: stuck(key) },
        }
    }
}

/// Push to talk in a call, as pages show it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum PushToTalk {
    #[default]
    Off,
    /// F8 works while Clarity is in front. Stuck until a key that went down
    /// too early comes up again.
    InApp { stuck: bool },
    /// It works in every app. The system says with which key.
    Anywhere(String),
    /// The system said no, so it works like `InApp`.
    Refused { stuck: bool },
}

impl PushToTalk {
    /// What to do now, in a few words.
    pub fn hint(&self) -> String {
        match self {
            Self::Off => "Hold a key to talk".into(),
            Self::InApp { stuck: true } | Self::Refused { stuck: true } => {
                "Let go of F8 first".into()
            }
            Self::InApp { .. } => "Hold F8 to talk".into(),
            // They count on it in every app, and that is not so.
            Self::Refused { .. } => "Hold F8 in Clarity Share to talk".into(),
            Self::Anywhere(hint) => hint.clone(),
        }
    }

    /// The two switches of the setting, each drawn by `row` with its title, a
    /// sentence and whether it is on. `row` returns the new value of one that was
    /// used. What the key does in a running call decides what the second one says.
    pub fn switches(
        &self,
        choice: &mut TalkKey,
        mut row: impl FnMut(&'static str, &'static str, bool) -> Option<bool>,
    ) {
        let on = *choice != TalkKey::Off;
        let about = match *choice {
            // The system says which one.
            TalkKey::Anywhere if cfg!(target_os = "linux") => {
                "Your microphone is open only while you hold the shortcut."
            }
            _ => "Your microphone is open only while you hold F8.",
        };
        if let Some(on) = row("Push to talk", about, on) {
            *choice = if on { TalkKey::InApp } else { TalkKey::Off };
        }
        #[cfg(any(windows, target_os = "linux"))]
        if on {
            let about = match self {
                Self::Refused { .. } => GlobalTalk::REFUSED,
                _ => GlobalTalk::ABOUT,
            };
            if let Some(on) = row(GlobalTalk::LABEL, about, *choice == TalkKey::Anywhere) {
                *choice = match on {
                    true => TalkKey::Anywhere,
                    false => TalkKey::InApp,
                };
            }
        }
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
        // Nor does it outlive a connection that is lost.
        let (_third, press) = voice_press();
        tx.send(press).unwrap();
        talk.interrupt();
        assert!(talk.poll(&ctx, false).is_none());
        assert!(talk.poll(&ctx, true).is_none());
        assert!(matches!(talk, Talk::Global(_)));
        drop(tx);
        assert!(talk.poll(&ctx, true).is_none());
        assert!(matches!(talk, Talk::Unavailable(_)));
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
    fn after_a_lost_connection_the_next_press_counts_unless_the_key_was_down() {
        let mut talk = Talk::Manual;
        talk.transition(Change::Interrupt);
        assert!(matches!(talk, Talk::Manual));
        talk.transition(Change::Window { down: false });
        talk.transition(Change::Interrupt);
        assert!(matches!(talk, Talk::Window(Key::Idle)));
        assert_eq!(talk.state().hint(), "Hold F8 to talk");
        talk = Talk::Window(Key::Holding(voice_press().0));
        talk.transition(Change::Interrupt);
        assert!(matches!(talk, Talk::Window(Key::AwaitRelease)));
        assert_eq!(talk.state().hint(), "Let go of F8 first");
        // The same choice once more forgets nothing.
        talk.transition(Change::Window { down: false });
        assert!(matches!(talk, Talk::Window(Key::AwaitRelease)));
        talk.transition(Change::Off);
        assert!(matches!(talk, Talk::Manual));
    }

    #[cfg(any(windows, target_os = "linux"))]
    #[test]
    fn without_a_shortcut_the_key_goes_on_in_the_window() {
        let mut talk = Talk::Manual;
        talk.transition(Change::Refused { down: false });
        assert!(matches!(talk, Talk::Unavailable(Key::Idle)));
        assert_eq!(talk.state().hint(), "Hold F8 in Clarity Share to talk");
        talk = Talk::Window(Key::Holding(voice_press().0));
        talk.transition(Change::Refused { down: false });
        assert!(matches!(talk, Talk::Unavailable(Key::Holding(_))));
        talk.transition(Change::Interrupt);
        assert!(matches!(talk, Talk::Unavailable(Key::AwaitRelease)));
        talk.transition(Change::Window { down: false });
        assert!(matches!(talk, Talk::Window(Key::AwaitRelease)));
    }

    #[cfg(windows)]
    #[test]
    fn a_shortcut_stays_until_another_choice_and_its_key_has_to_come_up() {
        let listener = || GlobalTalk::with_presses(std::sync::mpsc::sync_channel(1).1);
        for before in [Talk::Manual, Talk::Window(Key::AwaitRelease)] {
            let mut talk = before;
            talk.transition(Change::Started(listener()));
            talk.transition(Change::Interrupt);
            assert!(matches!(talk, Talk::Global(_)));
        }
        for (down, idle) in [(true, false), (false, true)] {
            for change in [Change::Window { down }, Change::Refused { down }] {
                let mut talk = Talk::Global(listener());
                talk.transition(change);
                let (Talk::Window(key) | Talk::Unavailable(key)) = talk else {
                    panic!("the window listens now");
                };
                assert_eq!(matches!(key, Key::Idle), idle);
                assert_eq!(matches!(key, Key::AwaitRelease), down);
            }
        }
    }

    #[test]
    fn a_call_listens_as_the_setting_says() {
        let mut talk = Talk::Manual;
        // Nobody can ask for a shortcut here, so none is registered.
        for (choice, enabled) in [
            (TalkKey::InApp, true),
            (TalkKey::Anywhere, true),
            (TalkKey::Off, false),
        ] {
            talk.choose(choice, None);
            assert_eq!(talk.enabled(), enabled);
        }
        talk.choose(TalkKey::InApp, None);
        assert!(talk.state() == PushToTalk::InApp { stuck: false });
        #[cfg(any(windows, target_os = "linux"))]
        {
            talk.choose(TalkKey::Anywhere, None);
            assert!(talk.state() == PushToTalk::Refused { stuck: false });
        }
    }

    #[test]
    fn the_second_switch_needs_the_first_and_says_when_the_system_refuses() {
        let press = |now: PushToTalk, mut choice, title: &str| {
            let mut rows = Vec::new();
            now.switches(&mut choice, |row, about, on| {
                rows.push((row, about, on));
                (row == title).then_some(!on)
            });
            (rows, choice)
        };
        let (rows, choice) = press(PushToTalk::Off, TalkKey::Off, "Push to talk");
        assert_eq!((rows.len(), rows[0].2, choice), (1, false, TalkKey::InApp));
        let (rows, choice) = press(PushToTalk::Off, TalkKey::Anywhere, "Push to talk");
        assert_eq!((rows[0].2, choice), (true, TalkKey::Off));
        #[cfg(any(windows, target_os = "linux"))]
        {
            let every = GlobalTalk::LABEL;
            let (rows, choice) = press(PushToTalk::Off, TalkKey::InApp, every);
            assert_eq!(rows[1], (every, GlobalTalk::ABOUT, false));
            assert_eq!(choice, TalkKey::Anywhere);
            let refused = PushToTalk::Refused { stuck: false };
            let (rows, choice) = press(refused, TalkKey::Anywhere, every);
            assert_eq!(rows[1], (every, GlobalTalk::REFUSED, true));
            assert_eq!(choice, TalkKey::InApp);
        }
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
