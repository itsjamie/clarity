//! Windows delivers WM_HOTKEY to the registering thread even while another app has focus.
use std::sync::mpsc::{self, Receiver};
use std::time::{Duration, Instant};

use clarity_protocol::SharingState;
use windows_sys::Win32::{
    Foundation::ERROR_HOTKEY_ALREADY_REGISTERED,
    System::{Diagnostics::Debug::MessageBeep, Threading::GetCurrentThreadId},
    UI::{
        Input::KeyboardAndMouse::{
            MOD_ALT, MOD_CONTROL, MOD_NOREPEAT, MOD_SHIFT, RegisterHotKey, UnregisterHotKey,
        },
        WindowsAndMessaging::{
            GetForegroundWindow, GetMessageW, MB_ICONEXCLAMATION, MB_OK, MSG, PM_NOREMOVE,
            PeekMessageW, PostThreadMessageW, WM_HOTKEY, WM_QUIT,
        },
    },
};

use crate::{
    host::HostStage,
    presenter::AudioScope,
    settings::toggle,
    state::{AppState, Session, UNREACHABLE},
    theme::Palette,
    ui::{Select, SettingsGroup, SettingsRow},
};

/// A shortcut that works while other apps have the focus.
///
/// ```text
/// Off         --wanted-->                    Listening, or Unavailable
/// Unavailable --ten seconds later-->         Listening, or Unavailable
/// any         --another binding is wanted--> Listening, or Unavailable
/// any         --no longer wanted-->          Off
/// ```
///
/// The first is the binding. Only one app can have a shortcut, so this one
/// takes over by itself once the other app is gone. Dropping a listener
/// releases its shortcut. No terminal state.
pub enum Hotkey {
    Off,
    Listening(String, Listener),
    Unavailable(String, Refusal, Instant),
}

/// Why Windows did not take a shortcut.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refusal {
    /// Another app has it.
    Taken,
    Other,
}

/// How long a refused shortcut stays refused.
const AGAIN: Duration = Duration::from_secs(10);

pub struct Listener {
    thread: u32,
    presses: Receiver<u64>,
    worker: Option<std::thread::JoinHandle<()>>,
}

impl Hotkey {
    /// Nothing is to be done for this binding.
    fn settled(&self, binding: &str, now: Instant) -> bool {
        match self {
            Self::Off => false,
            Self::Listening(key, _) => key == binding,
            Self::Unavailable(key, _, since) => key == binding && now < *since + AGAIN,
        }
    }

    pub fn poll(
        &mut self,
        enabled: bool,
        settings: &clarity_identity::Settings,
        ctx: &egui::Context,
    ) -> Option<u64> {
        if !enabled {
            *self = Self::Off;
            return None;
        }
        let binding = format!("{}+{}", settings.quick_modifiers, settings.quick_key);
        let modifiers = match settings.quick_modifiers.as_str() {
            "Ctrl+Shift" => MOD_CONTROL | MOD_SHIFT,
            "Ctrl+Alt" => MOD_CONTROL | MOD_ALT,
            _ => MOD_CONTROL | MOD_ALT | MOD_SHIFT,
        };
        self.listen(binding, modifiers, settings.quick_key.into(), ctx)
    }

    pub fn stop_requested(&mut self, room: Option<&str>, ctx: &egui::Context) -> bool {
        let Some(room) = room else {
            *self = Self::Off;
            return false;
        };
        // Scope the receiver to one active room. A queued keypress from a
        // previous room must never stop its replacement.
        self.listen(
            room.to_owned(),
            MOD_CONTROL | MOD_ALT | MOD_SHIFT,
            0x79,
            ctx,
        )
        .is_some()
    }

    fn listen(
        &mut self,
        binding: String,
        modifiers: u32,
        key: u32,
        ctx: &egui::Context,
    ) -> Option<u64> {
        let now = Instant::now();
        if !self.settled(&binding, now) {
            *self = Self::Off;
            *self = match Listener::start(ctx.clone(), modifiers, key) {
                Ok(listener) => Self::Listening(binding, listener),
                Err(why) => Self::Unavailable(binding, why, now),
            };
        }
        match self {
            Self::Off => None,
            Self::Listening(_, listener) => listener.presses.try_recv().ok(),
            Self::Unavailable(_, _, since) => {
                ctx.request_repaint_after((*since + AGAIN).saturating_duration_since(now));
                None
            }
        }
    }
}

impl Listener {
    fn start(ctx: egui::Context, modifiers: u32, key: u32) -> Result<Self, Refusal> {
        let (registered, result) = mpsc::sync_channel(1);
        let (press, presses) = mpsc::sync_channel(1);
        let worker = std::thread::Builder::new()
            .name("clarity-hotkey".into())
            .spawn(move || {
                // SAFETY: MSG is an output buffer. A null HWND selects the calling thread's queue.
                unsafe {
                    let mut msg: MSG = std::mem::zeroed();
                    PeekMessageW(&mut msg, std::ptr::null_mut(), 0, 0, PM_NOREMOVE);
                    if RegisterHotKey(std::ptr::null_mut(), 1, modifiers | MOD_NOREPEAT, key) == 0 {
                        let error = std::io::Error::last_os_error().raw_os_error();
                        let _ = registered.send(Err(match error.map(i32::cast_unsigned) {
                            Some(ERROR_HOTKEY_ALREADY_REGISTERED) => Refusal::Taken,
                            _ => Refusal::Other,
                        }));
                        return;
                    }
                    if registered.send(Ok(GetCurrentThreadId())).is_ok() {
                        while GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0) > 0 {
                            if msg.message == WM_HOTKEY && msg.wParam == 1 {
                                let window = GetForegroundWindow();
                                let _ = press.try_send(window as usize as u64);
                                ctx.request_repaint();
                            }
                        }
                    }
                    UnregisterHotKey(std::ptr::null_mut(), 1);
                }
            })
            .map_err(|_| Refusal::Other)?;
        let thread = result.recv().map_err(|_| Refusal::Other)??;
        Ok(Self {
            thread,
            presses,
            worker: Some(worker),
        })
    }
}

impl Drop for Listener {
    fn drop(&mut self) {
        // SAFETY: this ID identifies our registered listener's message queue.
        unsafe {
            PostThreadMessageW(self.thread, WM_QUIT, 0, 0);
        }
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

/// What a press of the shortcut does. One that can do nothing says why.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Press {
    /// Shares what the settings say, in the room that is open or in a new one.
    Share,
    /// Copies the link once more.
    Copy,
    /// The press before is still at work, and says how it went.
    Wait,
    Refuse(&'static str),
}

impl Press {
    pub fn now(state: &AppState) -> Self {
        if !state.overlay.allows_shortcuts() {
            return Self::Refuse("Answer the question in Clarity Share first.");
        }
        let (link, room) = match &state.session {
            Session::Watching { view, .. } if !view.ended() => {
                return Self::Refuse("Leave the room you're watching first.");
            }
            Session::Hosting { link, view } => (link, view),
            Session::Watching { .. } | Session::None => return Self::Share,
        };
        match room.stage() {
            // Nobody could join, whatever this shares or copies.
            _ if room.offline() => Self::Refuse(UNREACHABLE),
            _ if link.awaits != Awaits::Nothing => Self::Wait,
            HostStage::Idle | HostStage::Ended { .. } => Self::Share,
            HostStage::Live { .. } | HostStage::Paused => Self::Copy,
            HostStage::Opening | HostStage::Choosing | HostStage::Starting | HostStage::Closing => {
                Self::Refuse("Clarity Share is still busy. Try again in a moment.")
            }
        }
    }
}

/// What a press that shares something still waits for, before a notice says how it went.
///
/// ```text
/// Nothing       --pressed-->           Share
/// Share         --shared or paused-->  Sound(now)
/// Sound         --shared or paused-->  Sound(now)   the server let this app in again
/// Sound         --not shared-->        Nothing      whoever ended it knows, or another notice says it
/// Sound         --told-->              Nothing      see `PresenterLink::answer_press`
/// Share | Sound --failed, or something else was decided in the window--> Nothing
/// ```
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Awaits {
    #[default]
    Nothing,
    Share,
    /// It's shared since then. How much of its sound goes along is measured within a moment.
    Sound(Instant),
}

impl Awaits {
    /// How long a notice waits for that measurement.
    pub const MOMENT: Duration = Duration::from_secs(2);

    pub fn sharing(self, sharing: SharingState, now: Instant) -> Self {
        match (self, sharing) {
            (Self::Nothing, _) | (Self::Sound(_), SharingState::Idle) => Self::Nothing,
            (Self::Share, SharingState::Idle) => Self::Share,
            (Self::Share | Self::Sound(_), SharingState::Live | SharingState::Paused) => {
                Self::Sound(now)
            }
        }
    }
}

/// Copies the link, with the sound for how that went. Returns whether it worked.
pub fn copy_invite(url: &str) -> bool {
    let copied = made_up()
        || arboard::Clipboard::new()
            .and_then(|mut clipboard| clipboard.set_text(url))
            .is_ok();
    sound(copied);
    copied
}

/// Says how a press went to whoever looks at another app.
pub fn sound(worked: bool) {
    let sound = if worked { MB_OK } else { MB_ICONEXCLAMATION };
    if !made_up() {
        // SAFETY: this only plays a sound of the system.
        unsafe { MessageBeep(sound) };
    }
}

/// Tests, and whoever tries a debug build this way, must leave the clipboard and the speakers of
/// this computer alone.
fn made_up() -> bool {
    cfg!(test) || crate::trial()
}

pub fn resolve(choice: &str, foreground: u64) -> Option<(clarity_client::CaptureTarget, String)> {
    use clarity_client::CaptureTarget;
    clarity_client::capture_sources()
        .into_iter()
        .find(|s| match choice {
            "primary" => matches!(s.target, CaptureTarget::Display(_)) && s.name == "Display 1",
            "window" => s.target == CaptureTarget::Window(foreground),
            id => s.target.display_id().as_deref() == Some(id),
        })
        .map(|s| {
            (
                s.target,
                if choice == "window" {
                    "the active window".into()
                } else {
                    s.name
                },
            )
        })
}

/// Why the shortcut shared nothing, when what it should share was not there.
pub fn not_found(choice: &str) -> &'static str {
    match choice {
        "primary" => "Clarity Share found no display to share.",
        "window" => "That window can't be shared. Switch to another one, then try again.",
        _ => NOT_CONNECTED,
    }
}

const NOT_CONNECTED: &str = "The display you chose isn't connected. Connect it or choose another.";
/// What can be shared besides one of the displays, and what it is called.
const ALWAYS: [(&str, &str); 2] = [("primary", "Primary display"), ("window", "Active window")];

/// The displays that are connected, by the id that settings remember.
fn displays() -> impl Iterator<Item = (String, String)> {
    let all = clarity_client::capture_sources().into_iter();
    all.filter_map(|s| Some((s.target.display_id()?, format!("{}, {}", s.name, s.detail))))
}

/// What the display with this id is called. None when it isn't connected, or
/// when this is no display.
pub fn display_name(id: &str) -> Option<String> {
    if ALWAYS.iter().any(|(always, _)| *always == id) {
        return None;
    }
    displays()
        .find(|(found, _)| found == id)
        .map(|(_, name)| name)
}

/// Settings > Quick Share.
pub fn settings(ui: &mut egui::Ui, pal: &Palette, state: &mut AppState) {
    let mut changed = false;
    let note = match &state.stop_hotkey {
        // The shortcut that stops it works only then.
        _ if !state.store.settings.quick_share => "",
        Hotkey::Unavailable(..) => "To stop sharing, use the tray icon. The room stays open.",
        _ => "To stop sharing, press Ctrl+Alt+Shift+F10 or use the tray icon. The room stays open.",
    };
    SettingsGroup::new().note(note).show(ui, pal, |ui| {
        let sub = "Copies a link that you can paste into any chat. Anyone with the link can \
                   watch.";
        let on = &mut state.store.settings.quick_share;
        changed |= toggle(ui, pal, "Use Quick Share", sub, on);
        ui.add_enabled_ui(*on, |ui| {
            changed |= shortcut(ui, pal, state);
            changed |= source(ui, pal, state);
        });
    });
    if changed {
        state.save_settings();
    }
}

fn shortcut(ui: &mut egui::Ui, pal: &Palette, state: &mut AppState) -> bool {
    const MODIFIERS: [&str; 3] = ["Ctrl+Alt+Shift", "Ctrl+Alt", "Ctrl+Shift"];
    let why = match &state.quick_hotkey {
        Hotkey::Unavailable(_, Refusal::Taken, _) => {
            Some("Another app uses this shortcut. Choose another, or close that app.")
        }
        Hotkey::Unavailable(..) => Some("Windows didn't take this shortcut. Choose another one."),
        _ => None,
    };
    let row = SettingsRow::new("Shortcut")
        .sub("Works in every app.")
        .wrong(why);
    let prefs = &mut state.store.settings;
    row.show(ui, pal, |ui| {
        let modifiers = MODIFIERS.map(|name| (name, name));
        let now = prefs.quick_modifiers.clone();
        let held = Select::new("Shortcut modifiers").show(ui, pal, &modifiers, &now);
        if let Some(held) = held {
            prefs.quick_modifiers = held.to_owned();
        }
        let keys: Vec<_> = ('A'..='Z').map(|key| (key, key.to_string())).collect();
        let keys: Vec<_> = keys
            .iter()
            .map(|(key, name)| (*key, name.as_str()))
            .collect();
        let pressed = Select::new("Shortcut key").width(64.0);
        let pressed = pressed.show(ui, pal, &keys, prefs.quick_key);
        if let Some(key) = pressed {
            prefs.quick_key = key;
        }
        held.is_some() || pressed.is_some()
    })
}

/// Which screen the shortcut shares. The displays are read when the menu
/// opens, so one that was just connected is there.
fn source(ui: &mut egui::Ui, pal: &Palette, state: &mut AppState) -> bool {
    let choice = state.store.settings.quick_source.clone();
    let always = ALWAYS.iter().find(|(id, _)| *id == choice);
    let name = always
        .map(|(_, name)| *name)
        .or(state.quick_display.as_deref());
    let sound = AudioScope::from_setting(state.store.settings.include_system_audio).along();
    let sub = match choice.as_str() {
        "window" => format!("The one you are in when you press the shortcut. {sound}"),
        _ => sound,
    };
    let why = state
        .quick_error
        .as_deref()
        .or(name.is_none().then_some(NOT_CONNECTED));
    let row = SettingsRow::new("What to share")
        .sub(sub.trim_end())
        .wrong(why);
    let picked = row.show(ui, pal, |ui| {
        Select::new("What to share").show_found(ui, pal, name, &choice, || {
            let always = ALWAYS.map(|(id, name)| (id.to_owned(), name.to_owned()));
            always.into_iter().chain(displays()).collect()
        })
    });
    let Some(id) = picked else {
        return false;
    };
    state.quick_error = None;
    state.quick_display = display_name(&id);
    state.store.settings.quick_source = id;
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_press_waits_for_its_share_and_not_for_one_that_was_stopped() {
        use SharingState::{Idle, Live, Paused};
        let now = Instant::now();
        let before = Awaits::Sound(now);
        let now = now + Awaits::MOMENT;
        for (awaits, sharing, then) in [
            (Awaits::Nothing, Live, Awaits::Nothing),
            (Awaits::Share, Idle, Awaits::Share),
            (Awaits::Share, Live, Awaits::Sound(now)),
            (Awaits::Share, Paused, Awaits::Sound(now)),
            (before, Live, Awaits::Sound(now)),
            (before, Paused, Awaits::Sound(now)),
            (before, Idle, Awaits::Nothing),
        ] {
            assert_eq!(
                awaits.sharing(sharing, now),
                then,
                "{awaits:?}, {sharing:?}"
            );
        }
    }

    #[test]
    fn a_refused_shortcut_is_tried_again_after_a_while_and_at_once_when_it_changes() {
        let now = Instant::now();
        let refused = Hotkey::Unavailable("Ctrl+Alt+S".into(), Refusal::Taken, now);
        assert!(refused.settled("Ctrl+Alt+S", now));
        assert!(refused.settled("Ctrl+Alt+S", now + AGAIN - Duration::from_millis(1)));
        assert!(!refused.settled("Ctrl+Alt+S", now + AGAIN));
        assert!(
            !refused.settled("Ctrl+Alt+D", now),
            "another one was chosen"
        );
        assert!(!Hotkey::Off.settled("Ctrl+Alt+S", now));
    }
}
