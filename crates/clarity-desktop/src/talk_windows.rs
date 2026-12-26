//! A call-scoped F8 registration. The listener owns the release guard so
//! letting go silences the microphone even if the next UI frame is delayed.
use clarity_client::voice::{VoicePress, voice_press};
use std::{
    ptr::null_mut,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc::{self, Receiver, RecvTimeoutError, SyncSender, TryRecvError},
    },
    thread::{Builder, JoinHandle},
    time::Duration,
};
use windows_sys::Win32::UI::{
    Input::KeyboardAndMouse::{
        GetAsyncKeyState, MOD_NOREPEAT, RegisterHotKey, UnregisterHotKey, VK_F8,
    },
    WindowsAndMessaging::{GetForegroundWindow, MSG, PM_REMOVE, PeekMessageW, WM_HOTKEY, WM_QUIT},
};

pub struct GlobalTalk {
    presses: Receiver<VoicePress>,
    stop: SyncSender<()>,
    /// Clear while a Clarity dialog is open. The worker then sees no
    /// foreground window, which ends a hold and refuses new presses.
    allowed: Arc<AtomicBool>,
    worker: Option<JoinHandle<()>>,
}

/// Registration starts in AwaitUp. Only an observed key-up arms Ready.
/// A fresh shortcut with F8 still down enters Held for the foreground
/// window. Release returns to Ready. A focus change or another hotkey
/// during Held cancels to AwaitUp, so returning to the window cannot
/// resume capture. Worker termination drops the current guard permanently.
#[derive(Debug, PartialEq)]
enum Key<T> {
    AwaitUp,
    Ready,
    Held { window: usize, guard: T },
}

#[derive(Debug, PartialEq)]
enum Effect<T, U> {
    None,
    Press(U),
    Release(T),
}

impl<T> Key<T> {
    fn sample<U>(
        self,
        hotkey: bool,
        down: bool,
        foreground: usize,
        pair: impl FnOnce() -> (T, U),
    ) -> (Self, Effect<T, U>) {
        match self {
            Self::Held { guard, .. } if !down => (Self::Ready, Effect::Release(guard)),
            Self::Held { window, guard } if window != foreground || hotkey => {
                (Self::AwaitUp, Effect::Release(guard))
            }
            Self::AwaitUp if !down => (Self::Ready, Effect::None),
            Self::Ready if hotkey && down && foreground != 0 => {
                let (guard, press) = pair();
                (
                    Self::Held {
                        window: foreground,
                        guard,
                    },
                    Effect::Press(press),
                )
            }
            Self::Ready if hotkey && down => (Self::AwaitUp, Effect::None),
            other => (other, Effect::None),
        }
    }
}

impl GlobalTalk {
    pub const LABEL: &str = "Use F8 in every app";
    pub const ABOUT: &str = "Such as in a game. Switching to another window lets go of the key.";
    pub const REFUSED: &str =
        "Another app uses F8, so it works only while Clarity Share is in front.";

    /// The listener needs its own thread for the Windows message queue, so
    /// only the Linux portal uses the runtime.
    pub fn start(ctx: egui::Context, _rt: &tokio::runtime::Handle) -> Result<Self, String> {
        let (registered, result) = mpsc::sync_channel(1);
        let (tx, presses) = mpsc::sync_channel(1);
        let (stop, shutdown) = mpsc::sync_channel(1);
        let allowed = Arc::new(AtomicBool::new(true));
        let permission = allowed.clone();
        let worker = Builder::new()
            .name("clarity-talk".into())
            .spawn(move || {
                // SAFETY: null HWND binds this registration to this worker's
                // own message queue. The same thread unregisters it on exit.
                if unsafe { RegisterHotKey(null_mut(), 1, MOD_NOREPEAT, VK_F8.into()) } == 0 {
                    let _ = registered.send(Err(std::io::Error::last_os_error().to_string()));
                    return;
                }
                if registered.send(Ok(())).is_ok() {
                    listen(&ctx, tx, shutdown, &permission);
                }
                // SAFETY: this thread owns registration 1.
                unsafe { UnregisterHotKey(null_mut(), 1) };
                ctx.request_repaint();
            })
            .map_err(|e| e.to_string())?;
        result.recv().map_err(|e| e.to_string())??;
        Ok(Self {
            presses,
            stop,
            allowed,
            worker: Some(worker),
        })
    }

    pub fn poll(&self, _ctx: &egui::Context, allowed: bool) -> Result<Option<VoicePress>, ()> {
        self.allowed.store(allowed, Ordering::Relaxed);
        match self.presses.try_recv() {
            Ok(press) if allowed && press.is_held() => Ok(Some(press)),
            Ok(_) => Ok(None),
            Err(TryRecvError::Empty) => Ok(None),
            Err(TryRecvError::Disconnected) => Err(()),
        }
    }

    pub fn hint(&self) -> String {
        "Hold F8 to talk".into()
    }

    pub fn is_down(&self) -> bool {
        // SAFETY: this only queries the down bit of the registered key.
        unsafe { GetAsyncKeyState(VK_F8.into()) < 0 }
    }

    #[cfg(test)]
    pub fn with_presses(presses: Receiver<VoicePress>) -> Self {
        Self {
            presses,
            stop: mpsc::sync_channel(1).0,
            allowed: Arc::default(),
            worker: None,
        }
    }
}

impl Drop for GlobalTalk {
    fn drop(&mut self) {
        let _ = self.stop.try_send(());
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

fn listen(
    ctx: &egui::Context,
    tx: SyncSender<VoicePress>,
    shutdown: Receiver<()>,
    allowed: &AtomicBool,
) {
    let mut key = Key::AwaitUp;
    loop {
        let mut msg = MSG::default();
        // SAFETY: msg is writable and the filter selects this thread's
        // hotkey messages. PeekMessageW also delivers WM_QUIT.
        let pending =
            unsafe { PeekMessageW(&mut msg, null_mut(), WM_HOTKEY, WM_HOTKEY, PM_REMOVE) } != 0;
        if pending && msg.message == WM_QUIT {
            break;
        }
        let hotkey = pending && msg.message == WM_HOTKEY && msg.wParam == 1;
        if hotkey || !matches!(key, Key::Ready) {
            // SAFETY: only query the registered key's down bit. The
            // foreground handle is an opaque identity and never dereferenced.
            let down = unsafe { GetAsyncKeyState(VK_F8.into()) } < 0;
            let foreground = if allowed.load(Ordering::Relaxed) {
                unsafe { GetForegroundWindow() as usize }
            } else {
                0
            };
            let (next, effect) = key.sample(hotkey, down, foreground, voice_press);
            key = next;
            match effect {
                Effect::None => {}
                Effect::Press(press) => {
                    // Never queue a second press behind a stalled consumer.
                    if tx.try_send(press).is_err() {
                        key = Key::AwaitUp;
                    }
                    ctx.request_repaint();
                }
                Effect::Release(guard) => {
                    drop(guard);
                    ctx.request_repaint();
                }
            }
        }
        if !matches!(
            shutdown.recv_timeout(Duration::from_millis(8)),
            Err(RecvTimeoutError::Timeout)
        ) {
            break;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Effect::*, Key::*};

    #[test]
    #[ignore = "requires a Windows desktop with F8 available"]
    fn global_f8_detects_a_conflict_and_unregisters_on_drop() {
        let runtime = tokio::runtime::Runtime::new().unwrap();
        let start = || super::GlobalTalk::start(egui::Context::default(), runtime.handle());
        let listener = start().expect("reserve F8");
        assert!(start().is_err());
        drop(listener);
        drop(start().expect("reserve F8 again"));
    }

    fn pair() -> (u8, u8) {
        (1, 2)
    }

    #[test]
    fn registration_and_late_notifications_cannot_open_the_mic() {
        assert_eq!(AwaitUp.sample(true, true, 5, pair), (AwaitUp, None));
        assert_eq!(AwaitUp.sample(false, false, 5, pair), (Ready, None));
        assert_eq!(Ready.sample(true, false, 5, pair), (Ready, None));
        assert_eq!(Ready.sample(false, true, 5, pair), (Ready, None));
        assert_eq!(Ready.sample(true, true, 0, pair), (AwaitUp, None));
    }

    #[test]
    fn release_returns_the_guard_even_if_the_foreground_has_changed() {
        let held = Held {
            window: 5,
            guard: 1,
        };
        assert_eq!(Ready.sample(true, true, 5, pair), (held, Press(2)));
        let (held, effect) = Held {
            window: 5,
            guard: 1,
        }
        .sample(false, true, 5, pair);
        assert_eq!(effect, None);
        assert_eq!(held.sample(false, false, 6, pair), (Ready, Release(1)));
    }

    #[test]
    fn switching_windows_or_missing_a_release_requires_a_new_press() {
        for (hotkey, window) in [(false, 6), (false, 0), (true, 5)] {
            let held = Held {
                window: 5,
                guard: 1,
            };
            let (cancelled, effect) = held.sample(hotkey, true, window, pair);
            assert_eq!(effect, Release(1));
            assert_eq!(cancelled.sample(false, true, 5, pair), (AwaitUp, None));
        }
    }

    #[test]
    fn delayed_frames_never_deliver_a_released_press() {
        let (tx, presses) = super::mpsc::sync_channel(1);
        let ctx = egui::Context::default();
        let listener = super::GlobalTalk::with_presses(presses);
        let poll = || listener.poll(&ctx, true);
        assert!(poll().unwrap().is_none());
        let (guard, press) = super::voice_press();
        assert!(tx.try_send(press).is_ok());
        drop(guard);
        assert!(poll().unwrap().is_none());
        let (guard, press) = super::voice_press();
        assert!(tx.try_send(press).is_ok());
        let live = poll().unwrap().unwrap();
        assert!(live.is_held());
        drop(guard);
        assert!(!live.is_held());
        drop(tx);
        assert!(poll().is_err());
    }
}
