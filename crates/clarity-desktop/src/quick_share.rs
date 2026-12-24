//! Windows delivers WM_HOTKEY to the registering thread even while another app has focus.
use std::sync::mpsc::{self, Receiver};
use windows_sys::Win32::{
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

/// Off registers on enable, becoming Listening or Unavailable on conflict.
/// Disabling either state releases the registration and permits a new attempt.
pub enum Hotkey {
    Off,
    Listening(String, Listener),
    Unavailable(String, String),
}

pub struct Listener {
    thread: u32,
    presses: Receiver<u64>,
    worker: Option<std::thread::JoinHandle<()>>,
}

impl Hotkey {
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
        let registered = match self {
            Self::Listening(key, _) | Self::Unavailable(key, _) => *key == binding,
            Self::Off => false,
        };
        if !registered {
            *self = Self::Off;
            *self = match Listener::start(ctx.clone(), modifiers, key) {
                Ok(listener) => Self::Listening(binding, listener),
                Err(err) => Self::Unavailable(
                    binding,
                    format!("Shortcut unavailable ({err}). Turn Quick Share off and on to retry."),
                ),
            };
        }
        match self {
            Self::Listening(_, listener) => listener.presses.try_recv().ok(),
            _ => None,
        }
    }
}

impl Listener {
    fn start(ctx: egui::Context, modifiers: u32, key: u32) -> Result<Self, String> {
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
                        let _ = registered.send(Err(std::io::Error::last_os_error().to_string()));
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
            .map_err(|e| e.to_string())?;
        let thread = result.recv().map_err(|e| e.to_string())??;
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

pub fn copy_invite(url: &str) -> Result<(), String> {
    let result = arboard::Clipboard::new().and_then(|mut clipboard| clipboard.set_text(url));
    // Notify even when Clarity is behind the conversation receiving the paste.
    unsafe {
        MessageBeep(if result.is_ok() {
            MB_OK
        } else {
            MB_ICONEXCLAMATION
        });
    }
    result.map_err(|_| "Could not copy the invite. Use Copy link in the room to retry.".to_owned())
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
                    "active window".into()
                } else {
                    s.name
                },
            )
        })
}

pub fn settings(
    ui: &mut egui::Ui,
    pal: &crate::theme::Palette,
    state: &mut crate::state::AppState,
) {
    use crate::ui::settings_select;
    let prefs = &mut state.store.settings;
    let mut changed = false;
    ui.columns(2, |cols| {
        settings_select(
            &mut cols[0],
            pal,
            "modifiers",
            "Shortcut modifiers",
            &prefs.quick_modifiers.clone(),
            |ui| {
                for label in ["Ctrl+Alt+Shift", "Ctrl+Alt", "Ctrl+Shift"] {
                    changed |= ui
                        .selectable_value(&mut prefs.quick_modifiers, label.to_owned(), label)
                        .changed();
                }
            },
        );
        settings_select(
            &mut cols[1],
            pal,
            "letter",
            "Shortcut key",
            &prefs.quick_key.to_string(),
            |ui| {
                for key in 'A'..='Z' {
                    changed |= ui
                        .selectable_value(&mut prefs.quick_key, key, key.to_string())
                        .changed();
                }
            },
        );
    });
    let label = match prefs.quick_source.as_str() {
        "primary" => "Primary display",
        "window" => "Active window",
        _ => "Saved display",
    };
    settings_select(ui, pal, "quick-source", "Share by default", label, |ui| {
        for (id, name) in [("primary", "Primary display"), ("window", "Active window")] {
            changed |= ui
                .selectable_value(&mut prefs.quick_source, id.to_string(), name)
                .changed();
        }
        for source in clarity_client::capture_sources() {
            if let Some(id) = source.target.display_id() {
                changed |= ui
                    .selectable_value(
                        &mut prefs.quick_source,
                        id,
                        format!("{} \u{b7} {}", source.name, source.detail),
                    )
                    .changed();
            }
        }
    });
    if crate::ui::switch_row(
        ui,
        pal,
        prefs.notify_first_frame,
        "Notify me when the first viewer receives video",
        "",
    ) {
        prefs.notify_first_frame = !prefs.notify_first_frame;
        changed = true;
    }
    if changed {
        state.quick_error = None;
        let _ = state.store.persist_settings();
    }
    if let Some(error) = &state.quick_error {
        ui.label(error);
    }
}
