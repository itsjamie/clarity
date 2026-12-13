//! The hidden owner lives on its own message thread. Menu actions carry the room
//! that opened the menu so a late selection cannot stop a replacement room.
use crate::state::{AppState, Session};
use clarity_protocol::SharingState;
use std::{cell::RefCell, ptr::null_mut};
use windows_sys::Win32::{
    Foundation::*,
    UI::{Shell::*, WindowsAndMessaging::*},
};

const CALLBACK: u32 = WM_APP + 42;
type Snapshot = (String, SharingState);
thread_local! {
    static MENU:RefCell<Option<Snapshot>>=const { RefCell::new(None) };
    static ACTION:RefCell<Option<std::sync::mpsc::Sender<(Snapshot,i32)>>> = const { RefCell::new(None) };
    static REPAINT:RefCell<Option<egui::Context>>=const { RefCell::new(None) };
}

#[derive(Default)]
struct Owner {
    owner: HWND,
    icon: HICON,
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}
fn copy(dst: &mut [u16], s: &str) {
    for (slot, c) in dst.iter_mut().zip(s.encode_utf16()) {
        *slot = c;
    }
    *dst.last_mut().unwrap() = 0;
}

unsafe extern "system" fn procedure(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    // SAFETY: Win32 calls this on the owner thread. The menu lives through TrackPopupMenu.
    unsafe {
        if msg == CALLBACK && matches!(l as u32, WM_RBUTTONUP | WM_LBUTTONUP) {
            if let Some(snapshot) = MENU.with_borrow(Clone::clone) {
                let menu = CreatePopupMenu();
                if menu.is_null() {
                    return 0;
                }
                AppendMenuW(menu, MF_STRING, 1, wide("Copy invite").as_ptr());
                if snapshot.1 != SharingState::Idle {
                    let label = if snapshot.1 == SharingState::Paused {
                        "Resume"
                    } else {
                        "Pause"
                    };
                    AppendMenuW(menu, MF_STRING, 2, wide(label).as_ptr());
                    AppendMenuW(menu, MF_STRING, 3, wide("Stop sharing").as_ptr());
                }
                AppendMenuW(menu, MF_STRING, 4, wide("Open Clarity").as_ptr());
                let mut pos = POINT::default();
                GetCursorPos(&mut pos);
                SetForegroundWindow(hwnd);
                let id = TrackPopupMenu(
                    menu,
                    TPM_RETURNCMD | TPM_RIGHTBUTTON,
                    pos.x,
                    pos.y,
                    0,
                    hwnd,
                    null_mut(),
                );
                DestroyMenu(menu);
                PostMessageW(hwnd, WM_NULL, 0, 0);
                ACTION.with_borrow(|sender| {
                    if let Some(sender) = sender {
                        let _ = sender.send((snapshot, id));
                    }
                });
                REPAINT.with_borrow(|ctx| {
                    if let Some(ctx) = ctx {
                        ctx.request_repaint();
                    }
                });
            }
            return 0;
        }
        DefWindowProcW(hwnd, msg, w, l)
    }
}

fn clarity_icon() -> HICON {
    let Ok(image) = egui_extras::image::load_svg_bytes(
        include_bytes!("../assets/clarity-logo.svg"),
        &Default::default(),
    ) else {
        return null_mut();
    };
    let [w, h] = image.size;
    let pixels: Vec<u8> = image
        .pixels
        .iter()
        .flat_map(|c| [c.b(), c.g(), c.r(), c.a()])
        .collect();
    let mask = vec![0u8; w.div_ceil(16) * 2 * h];
    // SAFETY: one BGRA pixel per texel and one word-aligned mask row per image row.
    unsafe {
        CreateIcon(
            null_mut(),
            w as i32,
            h as i32,
            1,
            32,
            mask.as_ptr(),
            pixels.as_ptr(),
        )
    }
}

impl Owner {
    fn data(&self) -> NOTIFYICONDATAW {
        NOTIFYICONDATAW {
            cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
            hWnd: self.owner,
            uID: 1,
            ..Default::default()
        }
    }

    pub fn notify(&self, message: &str) {
        if self.owner.is_null() {
            return;
        }
        let mut data = self.data();
        data.uFlags = NIF_INFO;
        data.dwInfoFlags = NIIF_NOSOUND;
        copy(&mut data.szInfoTitle, "Clarity Share");
        copy(&mut data.szInfo, message);
        // SAFETY: notification data is initialized and valid for this call.
        unsafe {
            Shell_NotifyIconW(NIM_MODIFY, &data);
        }
    }

    fn sync(&mut self, ctx: &egui::Context, room: Option<Snapshot>) {
        MENU.set(room.clone());
        // SAFETY: this private hidden window and its icon are created and destroyed on this thread.
        unsafe {
            let Some((_, sharing)) = room else {
                Shell_NotifyIconW(NIM_DELETE, &self.data());
                return;
            };
            if self.owner.is_null() {
                self.owner = CreateWindowExW(
                    0,
                    wide("STATIC").as_ptr(),
                    wide("Clarity tray").as_ptr(),
                    WS_POPUP,
                    0,
                    0,
                    0,
                    0,
                    null_mut(),
                    null_mut(),
                    null_mut(),
                    null_mut(),
                );
                if self.owner.is_null() {
                    return;
                }
                SetWindowLongPtrW(self.owner, GWLP_WNDPROC, procedure as *const () as isize);
                self.icon = clarity_icon();
                REPAINT.set(Some(ctx.clone()));
            }
            let mut data = self.data();
            data.uFlags = NIF_MESSAGE | NIF_TIP | NIF_ICON;
            data.uCallbackMessage = CALLBACK;
            data.hIcon = if self.icon.is_null() {
                LoadIconW(null_mut(), IDI_APPLICATION)
            } else {
                self.icon
            };
            copy(
                &mut data.szTip,
                match sharing {
                    SharingState::Live => "Clarity · Sharing",
                    SharingState::Paused => "Clarity · Paused",
                    SharingState::Idle => "Clarity · Room open",
                },
            );
            if Shell_NotifyIconW(NIM_MODIFY, &data) == 0 {
                Shell_NotifyIconW(NIM_ADD, &data);
            }
        }
    }
}

impl Drop for Owner {
    fn drop(&mut self) {
        if !self.owner.is_null() {
            // SAFETY: only this object owns the hidden window.
            unsafe {
                Shell_NotifyIconW(NIM_DELETE, &self.data());
                DestroyWindow(self.owner);
                if !self.icon.is_null() {
                    DestroyIcon(self.icon);
                }
            }
            REPAINT.set(None);
        }
    }
}

enum Update {
    Room(Option<Snapshot>),
    Notify(String),
}

#[derive(Default)]
pub struct Tray {
    last: Option<Snapshot>,
    worker: Option<Worker>,
}

struct Worker {
    window: isize,
    updates: std::sync::mpsc::Sender<Update>,
    actions: std::sync::mpsc::Receiver<(Snapshot, i32)>,
}

const UPDATE: u32 = WM_APP + 43;
impl Worker {
    fn start(ctx: egui::Context, room: Snapshot) -> Option<Self> {
        let (ready, started) = std::sync::mpsc::channel();
        let (updates, rx) = std::sync::mpsc::channel();
        let (sender, actions) = std::sync::mpsc::channel();
        std::thread::Builder::new()
            .name("clarity-tray".into())
            .spawn(move || {
                ACTION.set(Some(sender));
                let mut owner = Owner::default();
                owner.sync(&ctx, Some(room));
                if owner.owner.is_null() || ready.send(owner.owner as isize).is_err() {
                    return;
                }
                // SAFETY: this queue belongs to the current thread and owner stays alive until quit.
                unsafe {
                    let mut msg = MSG::default();
                    while GetMessageW(&mut msg, null_mut(), 0, 0) > 0 {
                        if msg.message == UPDATE {
                            while let Ok(update) = rx.try_recv() {
                                match update {
                                    Update::Room(snapshot) => owner.sync(&ctx, snapshot),
                                    Update::Notify(message) => owner.notify(&message),
                                }
                            }
                        } else {
                            DispatchMessageW(&msg);
                        }
                    }
                }
            })
            .ok()?;
        Some(Self {
            window: started.recv().ok()?,
            updates,
            actions,
        })
    }

    fn send(&self, update: Update) {
        if self.updates.send(update).is_ok() {
            // SAFETY: the window belongs to the worker and the message carries no pointers.
            unsafe {
                PostMessageW(self.window as HWND, UPDATE, 0, 0);
            }
        }
    }
}
impl Drop for Worker {
    fn drop(&mut self) {
        // SAFETY: no pointers are passed. Closing the menu allows the owner thread to exit.
        unsafe {
            PostMessageW(self.window as HWND, WM_CANCELMODE, 0, 0);
            PostMessageW(self.window as HWND, WM_QUIT, 0, 0);
        }
    }
}

pub fn pump(state: &mut AppState, ctx: &egui::Context) {
    let room = state.session.hosting().and_then(|view| {
        let open = view.open()?;
        (!open.closing).then(|| (open.room_id.clone(), open.share.sharing()))
    });
    let tray = &mut state.tray;
    if tray.last != room {
        if let Some(worker) = &tray.worker {
            worker.send(Update::Room(room.clone()));
        } else if let Some(snapshot) = room.clone() {
            tray.worker = Worker::start(ctx.clone(), snapshot);
        }
        tray.last = room.clone();
    }
    let Some(worker) = &tray.worker else { return };
    let Session::Hosting { view, link } = &mut state.session else {
        return;
    };
    if let Some(msg) = link.feedback.take() {
        worker.send(Update::Notify(msg))
    }
    let Ok((snapshot, id)) = worker.actions.try_recv() else {
        return;
    };
    if room.as_ref() != Some(&snapshot) {
        return;
    }
    match id {
        1 => {
            if let Some(open) = view.open() {
                link.copy(&open.viewer_url, view.sharing());
                ctx.request_repaint();
            }
        }
        2 if snapshot.1 == SharingState::Paused => state.resume_share(),
        2 => state.pause_share(),
        3 => state.stop_share(),
        4 => {
            ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(false));
            ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
        }
        _ => {}
    }
}
