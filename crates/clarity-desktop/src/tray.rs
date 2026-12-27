//! The hidden owner lives on its own message thread. Menu actions carry the room
//! or group call that opened the menu so a late selection cannot stop a
//! replacement.
use crate::audience::AudienceChange;
use crate::groups::{CallAction, CallStatus, Groups, Microphone};
use crate::notification_sound::{self, Alert, Request, Sounds};
use crate::state::{AppState, Session};
use clarity_identity::GroupAlerts;
use clarity_protocol::SharingState;
use std::{cell::RefCell, ptr::null_mut};
use windows_sys::Win32::{
    Foundation::*,
    UI::{Shell::*, WindowsAndMessaging::*},
};

#[cfg(test)]
#[path = "tray_windows_test.rs"]
mod interactive;

const CALLBACK: u32 = WM_APP + 42;
/// What goes on in the app. A room and a group call never
/// run together. Room commands need the exact snapshot. Call commands only
/// need the same call, so an unrelated microphone or share change cannot
/// swallow a request to stop.
#[derive(Clone, PartialEq, Eq)]
enum Snapshot {
    Ready,
    /// The user's own room.
    Room(String, SharingState),
    /// Somebody else's, by its code.
    Watching(String),
    Call(CallStatus),
}

impl Snapshot {
    /// One line for each thing that goes on, in the words of the window.
    fn tip(&self) -> String {
        const SHARING: &str = "Sharing your screen";
        let about = match self {
            Self::Ready => vec![],
            Self::Room(_, SharingState::Live) => vec![SHARING],
            Self::Room(_, SharingState::Paused) => vec!["Share paused"],
            Self::Room(_, SharingState::Idle) => vec!["Your room is open"],
            Self::Watching(_) => vec!["In a room"],
            Self::Call(call) => {
                let mut about = vec![match call.microphone {
                    Microphone::Closed => "In a call, muted",
                    Microphone::Opening => "In a call, microphone starting",
                    Microphone::Live => "In a call, microphone on",
                }];
                about.extend(call.sharing.then_some(SHARING));
                about
            }
        };
        [&[crate::APP], &about[..]].concat().join("\n")
    }

    /// Closing the window ends nothing, so say what goes on and where its controls went.
    fn goes_on(&self) -> Option<&'static str> {
        match self {
            Self::Ready => None,
            Self::Room(_, SharingState::Live) => {
                Some("You're still sharing your screen. Use the tray icon to pause or stop.")
            }
            Self::Room(..) => Some("Your room stays open. Use the tray icon to come back to it."),
            Self::Watching(_) => Some("You're still in the room. Use the tray icon to leave it."),
            Self::Call(_) => {
                Some("You're still in the call. Use the tray icon to mute, stop sharing or leave.")
            }
        }
    }
}

/// What the icon, tooltip and menu describe.
#[derive(Clone, PartialEq, Eq)]
struct Shown {
    about: Snapshot,
    /// Names the recording of the screen that goes on beside it, so that a menu that stayed open
    /// cannot stop the next one.
    recording: Option<String>,
}

const RECORDING: &str = "Recording your screen";

impl Shown {
    fn tip(&self) -> String {
        let mut tip = self.about.tip();
        if self.recording.is_some() {
            tip += &format!("\n{RECORDING}");
        }
        tip
    }

    fn goes_on(&self) -> Option<String> {
        let about = self.about.goes_on();
        match self.recording {
            Some(_) => Some(format!(
                "You're still recording your screen. {}",
                about.unwrap_or("Use the tray icon to stop.")
            )),
            None => about.map(str::to_owned),
        }
    }

    /// The menu, in parts with a line between them: what goes on now, whether
    /// new messages are announced, and the app. `toolbar` tells whether the
    /// floating controls show. The words are those of the window.
    fn menu(&self, alerts: GroupAlerts, toolbar: bool) -> [Vec<Item>; 3] {
        let recording = self.recording.iter();
        let mut now: Vec<_> = recording
            .map(|_| item(STOP_RECORDING, "Stop recording"))
            .collect();
        now.extend(match &self.about {
            Snapshot::Ready => vec![],
            Snapshot::Room(_, sharing) => room_menu(*sharing, toolbar),
            Snapshot::Watching(_) => vec![item(LEAVE_ROOM, "Leave room")],
            Snapshot::Call(call) => call_menu(*call),
        });
        // One choice with two ids, so that a menu that stayed open cannot turn
        // around what was chosen in the meantime.
        let messages = "Notify me of new messages";
        let alerts = match alerts {
            GroupAlerts::Off => vec![],
            GroupAlerts::Enabled => vec![Item {
                checked: true,
                ..item(QUIET, messages)
            }],
            GroupAlerts::Quiet => vec![item(NOTIFY, messages)],
        };
        let open = item(OPEN, format!("Open {}", crate::APP));
        [now, alerts, vec![open, item(QUIT, crate::closing::QUIT)]]
    }
}

const COPY_LINK: i32 = 1;
/// Or go on, when it is paused.
const PAUSE: i32 = 2;
const STOP_SHARING: i32 = 3;
const OPEN: i32 = 4;
const QUIT: i32 = 5;
const TOOLBAR: i32 = 6;
/// Not in the menu: Windows would show the toolbar to the viewers.
const TOOLBAR_REFUSED: i32 = 7;
const QUIET: i32 = 8;
const NOTIFY: i32 = 9;
const MUTE_CALL: i32 = 10;
const LEAVE_CALL: i32 = 11;
const LEAVE_ROOM: i32 = 12;
const STOP_RECORDING: i32 = 13;

/// A line of the menu.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Item {
    id: i32,
    label: String,
    checked: bool,
}

fn item(id: i32, label: impl Into<String>) -> Item {
    Item {
        id,
        label: label.into(),
        checked: false,
    }
}

fn room_menu(sharing: SharingState, toolbar: bool) -> Vec<Item> {
    let copy = item(COPY_LINK, "Copy invite link");
    let pause = match sharing {
        SharingState::Idle => return vec![copy],
        SharingState::Live => "Pause",
        SharingState::Paused => "Resume",
    };
    let controls = match toolbar {
        true => "Hide floating controls",
        false => "Show floating controls",
    };
    vec![
        item(STOP_SHARING, "Stop sharing"),
        item(PAUSE, pause),
        item(TOOLBAR, controls),
        copy,
    ]
}

/// It never offers to unmute: nobody opens a microphone from here by mistake.
fn call_menu(call: CallStatus) -> Vec<Item> {
    let mut items = Vec::new();
    if call.microphone != Microphone::Closed {
        items.push(item(MUTE_CALL, "Mute"));
    }
    if call.sharing {
        items.push(item(STOP_SHARING, "Stop sharing"));
    }
    items.push(item(LEAVE_CALL, "Leave call"));
    items
}

fn call_action(current: Option<CallStatus>, shown: CallStatus, id: i32) -> Option<CallAction> {
    let current = current.filter(|call| call.id == shown.id)?;
    match id {
        MUTE_CALL if current.microphone != Microphone::Closed => Some(CallAction::Mute),
        STOP_SHARING if current.sharing => Some(CallAction::StopShare),
        LEAVE_CALL => Some(CallAction::Leave),
        _ => None,
    }
}
enum Action {
    Unavailable,
    Menu(Shown, i32),
    Join { code: String, room: String },
}

const RESTORE_ICON: u32 = WM_APP + 44;
thread_local! {
    // SAFETY: RegisterWindowMessageW copies the terminated name during this call.
    static TASKBAR_CREATED: u32 = unsafe { RegisterWindowMessageW(wide("TaskbarCreated").as_ptr()) };
    static ALERTS: std::cell::Cell<GroupAlerts> = const { std::cell::Cell::new(GroupAlerts::Off) };
    static MENU:RefCell<Option<Shown>>=const { RefCell::new(None) };
    static ACTION:RefCell<Option<std::sync::mpsc::Sender<Action>>> = const { RefCell::new(None) };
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

fn dispatch(shown: Shown, id: i32) {
    ACTION.with_borrow(|sender| {
        if let Some(sender) = sender {
            let _ = sender.send(Action::Menu(shown, id));
        }
    });
    REPAINT.with_borrow(|ctx| {
        if let Some(ctx) = ctx {
            ctx.request_repaint();
        }
    });
}

// The toolbar is the tray owner itself. It has no invite or user-supplied
// text and is shown only if Windows accepts capture exclusion.
fn toggle_toolbar(hwnd: HWND, shown: &Shown) {
    // SAFETY: the caller owns this window on the tray thread.
    unsafe {
        if IsWindowVisible(hwnd) != 0 {
            ShowWindow(hwnd, SW_HIDE);
            return;
        }
        if !matches!(
            shown.about,
            Snapshot::Room(_, SharingState::Live | SharingState::Paused)
        ) {
            return;
        }
        if SetWindowDisplayAffinity(hwnd, WDA_EXCLUDEFROMCAPTURE) == 0 {
            dispatch(shown.clone(), TOOLBAR_REFUSED);
            return;
        }
        ShowWindow(hwnd, SW_SHOWNOACTIVATE);
    }
}

unsafe extern "system" fn procedure(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    // SAFETY: Win32 calls this on the owner thread. The menu lives through TrackPopupMenu.
    unsafe {
        if msg != 0 && TASKBAR_CREATED.with(|id| *id == msg) {
            PostMessageW(hwnd, RESTORE_ICON, 0, 0);
            return 0;
        }
        if msg == WM_CLOSE {
            ShowWindow(hwnd, SW_HIDE);
            return 0;
        }
        if msg == WM_COMMAND && l != 0 {
            let id = (w & 0xffff) as i32;
            if GetDlgItem(hwnd, id) == l as HWND
                && let Some(shown) = MENU.with_borrow(Clone::clone)
            {
                match id {
                    COPY_LINK | PAUSE | STOP_SHARING => dispatch(shown, id),
                    TOOLBAR => toggle_toolbar(hwnd, &shown),
                    _ => {}
                }
            }
            return 0;
        }
        if msg == CALLBACK && matches!(l as u32, WM_RBUTTONUP | WM_LBUTTONUP) {
            if let Some(shown) = MENU.with_borrow(Clone::clone) {
                let popup = CreatePopupMenu();
                if popup.is_null() {
                    return 0;
                }
                let toolbar = IsWindowVisible(hwnd) != 0;
                let parts = shown.menu(ALERTS.get(), toolbar);
                for part in parts.iter().filter(|part| !part.is_empty()) {
                    if GetMenuItemCount(popup) > 0 {
                        AppendMenuW(popup, MF_SEPARATOR, 0, null_mut());
                    }
                    for item in part {
                        let check = if item.checked { MF_CHECKED } else { 0 };
                        let label = wide(&item.label);
                        AppendMenuW(popup, MF_STRING | check, item.id as usize, label.as_ptr());
                    }
                }
                let mut pos = POINT::default();
                GetCursorPos(&mut pos);
                SetForegroundWindow(hwnd);
                let id = TrackPopupMenu(
                    popup,
                    TPM_RETURNCMD | TPM_RIGHTBUTTON,
                    pos.x,
                    pos.y,
                    0,
                    hwnd,
                    null_mut(),
                );
                DestroyMenu(popup);
                PostMessageW(hwnd, WM_NULL, 0, 0);
                if id == TOOLBAR {
                    toggle_toolbar(hwnd, &shown);
                } else if id != 0 {
                    dispatch(shown, id);
                }
            }
            return 0;
        }
        DefWindowProcW(hwnd, msg, w, l)
    }
}

fn clarity_icon() -> HICON {
    let Ok(image) = egui_extras::image::load_svg_bytes_with_size(
        include_bytes!("../assets/clarity-logo.svg"),
        egui::load::SizeHint::Width(32),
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

    fn notify(&self, message: &str) -> bool {
        if self.owner.is_null() {
            return false;
        }
        let mut data = self.data();
        data.uFlags = NIF_INFO;
        data.dwInfoFlags = NIIF_NOSOUND;
        copy(&mut data.szInfoTitle, crate::APP);
        copy(&mut data.szInfo, message);
        // SAFETY: notification data is initialized and valid for this call.
        unsafe { Shell_NotifyIconW(NIM_MODIFY, &data) != 0 }
    }

    fn sync(&mut self, ctx: &egui::Context, shown: Shown) {
        MENU.set(Some(shown.clone()));
        // SAFETY: the window and icon are owned by this thread.
        unsafe {
            if self.owner.is_null() {
                self.owner = CreateWindowExW(
                    WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_NOACTIVATE,
                    wide("STATIC").as_ptr(),
                    wide(crate::APP).as_ptr(),
                    WS_POPUP | WS_CAPTION | WS_SYSMENU,
                    40,
                    40,
                    400,
                    90,
                    null_mut(),
                    null_mut(),
                    null_mut(),
                    null_mut(),
                );
                if self.owner.is_null() {
                    return;
                }
                SetWindowLongPtrW(self.owner, GWLP_WNDPROC, procedure as *const () as isize);
                for (id, label, left, width) in [
                    (COPY_LINK, "Copy invite link", 0, 134),
                    (PAUSE, "Pause", 134, 78),
                    (STOP_SHARING, "Stop sharing", 212, 108),
                    (TOOLBAR, "Hide", 320, 60),
                ] {
                    CreateWindowExW(
                        0,
                        wide("BUTTON").as_ptr(),
                        wide(label).as_ptr(),
                        WS_CHILD | WS_VISIBLE,
                        left,
                        0,
                        width,
                        36,
                        self.owner,
                        id as usize as HMENU,
                        null_mut(),
                        null_mut(),
                    );
                }
                self.icon = clarity_icon();
                REPAINT.set(Some(ctx.clone()));
            }
            match &shown.about {
                Snapshot::Room(_, sharing @ (SharingState::Live | SharingState::Paused)) => {
                    let paused = *sharing == SharingState::Paused;
                    let label = if paused { "Resume" } else { "Pause" };
                    SetWindowTextW(GetDlgItem(self.owner, PAUSE), wide(label).as_ptr());
                }
                _ => {
                    ShowWindow(self.owner, SW_HIDE);
                }
            }
            let mut data = self.data();
            data.uFlags = NIF_MESSAGE | NIF_TIP | NIF_ICON;
            data.uCallbackMessage = CALLBACK;
            data.hIcon = if self.icon.is_null() {
                LoadIconW(null_mut(), IDI_APPLICATION)
            } else {
                self.icon
            };
            copy(&mut data.szTip, &shown.tip());
            if Shell_NotifyIconW(NIM_MODIFY, &data) == 0 && Shell_NotifyIconW(NIM_ADD, &data) == 0 {
                // Never hide the application without a working way back.
                DestroyWindow(self.owner);
                self.owner = null_mut();
                if !self.icon.is_null() {
                    DestroyIcon(self.icon);
                    self.icon = null_mut();
                }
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
    #[cfg(test)]
    Observe(std::sync::mpsc::Sender<interactive::Event>),
    Alerts(GroupAlerts),
    Shown(Shown),
    Notify(String, Option<Request>),
    Live {
        name: String,
        code: String,
        room: String,
        sound: Option<Request>,
    },
}

#[derive(Default)]
pub struct Tray {
    pub(crate) sounds: Sounds,
    alerts: GroupAlerts,
    attendance: Attendance,
    last: Option<Shown>,
    worker: Option<Worker>,
}

struct Worker {
    window: isize,
    updates: std::sync::mpsc::Sender<Update>,
    actions: std::sync::mpsc::Receiver<Action>,
}

const UPDATE: u32 = WM_APP + 43;
impl Worker {
    fn start(ctx: egui::Context, shown: Shown) -> Option<Self> {
        let (ready, started) = std::sync::mpsc::channel();
        let (updates, rx) = std::sync::mpsc::channel();
        let (sender, actions) = std::sync::mpsc::channel();
        std::thread::Builder::new()
            .name("clarity-tray".into())
            .spawn(move || {
                ACTION.set(Some(sender.clone()));
                let mut owner = Owner::default();
                owner.sync(&ctx, shown);
                if owner.owner.is_null() || ready.send(owner.owner as isize).is_err() {
                    return;
                }
                // SAFETY: this queue belongs to the current thread and owner stays alive until quit.
                unsafe {
                    let mut msg = MSG::default();
                    while GetMessageW(&mut msg, null_mut(), 0, 0) > 0 {
                        if msg.message == RESTORE_ICON {
                            if let Some(shown) = MENU.with_borrow(Clone::clone) {
                                owner.sync(&ctx, shown);
                            }
                        } else if msg.message == UPDATE {
                            while let Ok(update) = rx.try_recv() {
                                match update {
                                    #[cfg(test)]
                                    Update::Observe(events) => {
                                        interactive::observe(owner.owner, events)
                                    }
                                    Update::Alerts(mode) => ALERTS.set(mode),
                                    Update::Shown(shown) => owner.sync(&ctx, shown),
                                    Update::Notify(message, sound) => {
                                        let accepted = owner.notify(&message);
                                        if let Some(sound) = sound {
                                            sound.delivered(accepted, &ctx);
                                        }
                                    }
                                    Update::Live {
                                        name,
                                        code,
                                        room,
                                        sound,
                                    } => {
                                        let accepted = live_toast(
                                            &name,
                                            code,
                                            room,
                                            sender.clone(),
                                            ctx.clone(),
                                        )
                                        .is_ok()
                                            || owner.notify(&format!(
                                                "{name} started sharing. Open {} to join.",
                                                crate::APP
                                            ));
                                        if let Some(sound) = sound {
                                            sound.delivered(accepted, &ctx);
                                        }
                                    }
                                }
                            }
                        } else {
                            DispatchMessageW(&msg);
                        }
                        if owner.owner.is_null() {
                            let _ = sender.send(Action::Unavailable);
                            ctx.request_repaint();
                            break;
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
        if self.updates.send(update).is_ok() && self.window != 0 {
            // SAFETY: the window belongs to the worker and the message carries no pointers.
            unsafe {
                PostMessageW(self.window as HWND, UPDATE, 0, 0);
            }
        }
    }
}
impl Drop for Worker {
    fn drop(&mut self) {
        if self.window == 0 {
            return;
        }
        // SAFETY: no pointers are passed. Closing the menu allows the owner thread to exit.
        unsafe {
            PostMessageW(self.window as HWND, WM_CANCELMODE, 0, 0);
            PostMessageW(self.window as HWND, WM_QUIT, 0, 0);
        }
    }
}

/// Waiting becomes Occupied on the first admission. Peer IDs distinguish
/// a replacement from a rename, even if the count stays the same. Grace
/// starts only on the last departure with auto-close enabled, and expires
/// once. A new viewer, pending request, reconnect or different room retires
/// the timer. Reconnecting takes a silent baseline on return. No terminal state.
#[derive(Default, Clone, PartialEq, Debug)]
enum Attendance {
    #[default]
    Waiting,
    Occupied(String, std::collections::HashSet<String>),
    Reconnecting(String),
    Grace(String, std::time::Instant),
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Change {
    Joined,
    Left,
    Close,
    None,
}

impl Attendance {
    fn disconnected(&mut self, room: Option<&str>) {
        *self = room.map_or(Self::Waiting, |id| Self::Reconnecting(id.to_owned()));
    }

    fn observe<'a>(
        &mut self,
        room: &str,
        viewers: impl ExactSizeIterator<Item = &'a str> + Clone,
        auto: bool,
        now: std::time::Instant,
    ) -> Change {
        let change = match self {
            Self::Occupied(id, prior) if id == room => {
                if viewers.clone().any(|id| !prior.contains(id)) {
                    Change::Joined
                } else if viewers.len() < prior.len() {
                    Change::Left
                } else {
                    return Change::None;
                }
            }
            Self::Reconnecting(id) if id == room => Change::None,
            Self::Grace(id, deadline) if id == room && viewers.len() == 0 && auto => {
                if now < *deadline {
                    return Change::None;
                }
                *self = Self::Waiting;
                return Change::Close;
            }
            _ if viewers.len() > 0 => Change::Joined,
            _ => Change::None,
        };
        *self = if viewers.len() > 0 {
            Self::Occupied(room.to_owned(), viewers.map(str::to_owned).collect())
        } else if change == Change::Left && auto {
            Self::Grace(room.to_owned(), now + std::time::Duration::from_secs(300))
        } else {
            Self::Waiting
        };
        change
    }
}

/// Group our native windows and toasts with the installed Start shortcut.
/// A standalone development executable keeps the system default.
pub fn identify_app() {
    if let Some((id, _)) = crate::startup::installed() {
        let app = wide(id);
        // SAFETY: the app ID is null-terminated and lives through the call.
        unsafe {
            windows_sys::Win32::UI::Shell::SetCurrentProcessExplicitAppUserModelID(app.as_ptr());
        }
    }
}

fn live_toast(
    name: &str,
    code: String,
    room: String,
    actions: std::sync::mpsc::Sender<Action>,
    ctx: egui::Context,
) -> windows::core::Result<()> {
    use windows::{
        Data::Xml::Dom::XmlDocument,
        Foundation::TypedEventHandler,
        UI::Notifications::{ToastNotification, ToastNotificationManager},
    };
    // Windows sees the local display label only. The activation handler keeps
    // the room identity in memory and never serializes an invitation link.
    let xml = XmlDocument::new()?;
    xml.LoadXml(windows::core::h!(r#"<toast><visual><binding template="ToastGeneric"><text></text><text>Click to join</text></binding></visual><audio silent="true"/></toast>"#))?;
    xml.GetElementsByTagName(windows::core::h!("text"))?
        .Item(0)?
        .SetInnerText(&format!("{name} started sharing").into())?;
    let toast = ToastNotification::CreateToastNotification(&xml)?;
    toast.Activated(&TypedEventHandler::new(move |_, _| {
        let _ = actions.send(Action::Join {
            code: code.clone(),
            room: room.clone(),
        });
        ctx.request_repaint();
        Ok(())
    }))?;
    let notifier = match crate::startup::installed() {
        Some((id, _)) => ToastNotificationManager::CreateToastNotifierWithId(&id.into())?,
        None => ToastNotificationManager::CreateToastNotifier()?,
    };
    notifier.Show(&toast)
}

impl Tray {
    /// Without an icon. Returns what it is told to say, too, one time each.
    #[cfg(test)]
    pub(crate) fn overheard() -> (Self, impl Fn() -> Vec<String>) {
        let (updates, told) = std::sync::mpsc::channel();
        let (owner, actions) = std::sync::mpsc::channel();
        let worker = Worker {
            window: 0,
            updates,
            actions,
        };
        let tray = Self {
            worker: Some(worker),
            ..Self::default()
        };
        let words = |update| match update {
            Update::Notify(words, _) => Some(words),
            _ => None,
        };
        (tray, move || {
            // Keep the stand-in connected across pumps. A lost icon would
            // otherwise show the real window and start another worker.
            let _ = &owner;
            told.try_iter().filter_map(words).collect()
        })
    }

    pub fn friend_live(&mut self, name: &str, code: &str, room: &str) {
        if let Some(worker) = &self.worker {
            worker.send(Update::Live {
                name: name.into(),
                code: code.into(),
                room: room.into(),
                sound: self
                    .sounds
                    .request(Alert::FriendLive, std::time::Instant::now()),
            });
        }
    }

    pub fn notify(&self, message: String) {
        if let Some(worker) = &self.worker {
            worker.send(Update::Notify(message, None));
        }
    }

    pub fn alert(&mut self, message: String, alert: Alert) {
        if let Some(worker) = &self.worker {
            let sound = self.sounds.request(alert, std::time::Instant::now());
            worker.send(Update::Notify(message, sound));
        }
    }

    pub fn available(&self) -> bool {
        self.worker.is_some()
    }

    /// `first`: nobody told this user yet that Clarity goes on in the tray.
    pub fn hide(&self, ctx: &egui::Context, first: bool) {
        const RUNNING: &str = "Clarity Share is still running, so messages and calls reach you. \
                               Use the tray icon to open it again or to quit.";
        let goes_on = self.last.as_ref().and_then(Shown::goes_on);
        if let Some(words) = goes_on.or(first.then(|| RUNNING.into())) {
            self.notify(words);
        }
        ctx.send_viewport_cmd(egui::ViewportCommand::Visible(false));
    }
}

pub fn show(ctx: &egui::Context) {
    ctx.send_viewport_cmd(egui::ViewportCommand::Visible(true));
    ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(false));
    ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
}

pub fn pump(state: &mut AppState, groups: &mut Groups, ctx: &egui::Context) {
    notification_sound::sync(state, groups);
    let about = state
        .session
        .hosting()
        .and_then(|view| {
            let open = view.open()?;
            (!open.closing).then(|| Snapshot::Room(open.room_id.clone(), open.share.sharing()))
        })
        .or_else(|| {
            let room = state.session.watching().filter(|view| !view.ended())?;
            let code = room.room_code.clone().unwrap_or_default();
            Some(Snapshot::Watching(code))
        })
        .or_else(|| groups.call_status().map(Snapshot::Call))
        .unwrap_or(Snapshot::Ready);
    let current = Shown {
        about,
        recording: groups.recording().map(str::to_owned),
    };
    let tray = &mut state.tray;
    if tray.last.as_ref() != Some(&current) {
        if let Some(worker) = &tray.worker {
            worker.send(Update::Shown(current.clone()));
        } else {
            tray.alerts = GroupAlerts::Off;
            tray.worker = Worker::start(ctx.clone(), current.clone());
        }
        tray.last = Some(current.clone());
    }
    let now = std::time::Instant::now();
    if let Some(view) = state.session.hosting()
        && let Some(open) = view.open()
        && !open.closing
        && open.reconnecting.is_none()
    {
        let auto = state.store.settings.close_when_empty && open.requests.is_empty();
        let change = tray.attendance.observe(
            &open.room_id,
            view.viewers.keys().map(String::as_str),
            auto,
            now,
        );
        if let Attendance::Grace(_, deadline) = tray.attendance {
            ctx.request_repaint_after(deadline.saturating_duration_since(now));
        }
        if change == Change::Close {
            if !state.room.alerts.muted() {
                tray.notify("Your room closed after five minutes without viewers.".into());
            }
            state.close_room();
            return;
        }
        let event = match change {
            Change::Joined => Some((
                "A viewer joined your room.",
                Alert::Joined,
                AudienceChange::Started,
            )),
            Change::Left => Some((
                "A viewer left your room.",
                Alert::Left,
                AudienceChange::Stopped,
            )),
            _ => None,
        };
        if let Some((words, alert, change)) = event
            && !state.room.alerts.muted()
        {
            let prefs = &state.store.settings;
            if open.share.sharing() == SharingState::Live {
                // The audience indicator is already in the window. Sound does
                // not require opt-in to extra Windows balloons.
                if prefs.notify_viewers {
                    tray.notify(words.into());
                }
                if prefs.notification_rules.audience
                    && let Some(request) = tray.sounds.request(Alert::RoomViewer(change), now)
                {
                    request.delivered(true, ctx);
                }
            } else if prefs.notify_viewers {
                tray.alert(words.into(), alert);
            }
        }
    } else if let Some(open) = state.session.hosting().and_then(|view| view.open())
        && !open.closing
    {
        tray.attendance.disconnected(Some(&open.room_id));
    } else {
        tray.attendance.disconnected(None);
    }
    let Some(worker) = &tray.worker else { return };
    if tray.alerts != state.store.settings.group_alerts {
        tray.alerts = state.store.settings.group_alerts;
        worker.send(Update::Alerts(tray.alerts));
    }
    if let Session::Hosting { link, .. } = &mut state.session
        && let Some((alert, msg)) = link.feedback.take()
    {
        let sound = if alert.wanted(&state.store.settings) {
            tray.sounds.request(alert, now)
        } else {
            None
        };
        worker.send(Update::Notify(msg, sound));
    }
    let (shown, id) = match worker.actions.try_recv() {
        Ok(Action::Unavailable) | Err(std::sync::mpsc::TryRecvError::Disconnected) => {
            tray.worker = None;
            show(ctx);
            return;
        }
        Ok(Action::Menu(shown, id)) => (shown, id),
        Ok(Action::Join { code, room }) => {
            // The toast may be old. Joining asks like any other Join when a
            // room or a call is in the way.
            if state.starting.is_none()
                && state.store.settings.notify_favorites
                && state.store.settings.favorites.contains(&code)
                && matches!(
                    state.presence_view.link,
                    crate::state::PresenceLinkState::Running(
                        clarity_client::presence::PresenceState::Connected
                    )
                )
                && state.store.contacts.active().any(|c| c.code == code)
                && let Some(hosted) = state
                    .presence_view
                    .friends
                    .get(&code)
                    .and_then(|f| f.hosting.as_ref())
                && hosted.room_id == room
                && hosted.sharing_state == SharingState::Live
            {
                state.join_room(hosted.viewer_url.clone());
                ctx.request_repaint();
            }
            show(ctx);
            return;
        }
        Err(_) => return,
    };
    if let Some(next) = alert_action(state.store.settings.group_alerts, id) {
        state.set_group_alerts(next);
        if state.settings_save.is_err() {
            show(ctx);
        }
        ctx.request_repaint();
        return;
    }
    if id == OPEN {
        show(ctx);
        return;
    }
    // It asks about whatever goes on by now.
    if id == QUIT {
        state.quit();
        ctx.request_repaint();
        return;
    }
    if id == STOP_RECORDING {
        if shown.recording.is_some() && shown.recording == current.recording {
            groups.stop_recording();
            // The look at it opens there.
            show(ctx);
        }
        return;
    }
    if let Snapshot::Call(shown) = shown.about {
        if let Some(action) = call_action(groups.call_status(), shown, id) {
            groups.control_call(action);
            ctx.request_repaint();
        }
        return;
    }
    if current.about != shown.about {
        return;
    }
    match (shown.about, id) {
        (Snapshot::Watching(_), LEAVE_ROOM) => {
            state.leave_session();
            ctx.request_repaint();
        }
        (Snapshot::Room(..), COPY_LINK) => {
            if let Session::Hosting { view, link } = &mut state.session {
                link.copy(view);
                ctx.request_repaint();
            }
        }
        (Snapshot::Room(_, SharingState::Paused), PAUSE) => state.resume_share(),
        (Snapshot::Room(_, SharingState::Live), PAUSE) => state.pause_share(),
        (Snapshot::Room(..), STOP_SHARING) => state.stop_share(),
        (Snapshot::Room(..), TOOLBAR_REFUSED) => worker.send(Update::Notify(
            "Windows would show the floating controls to your viewers. Use the tray icon instead."
                .into(),
            None,
        )),
        _ => {}
    }
}

#[test]
fn cleanup_only_fires_once_after_the_last_viewer_of_this_room_leaves() {
    use std::time::{Duration, Instant};
    let now = Instant::now();
    let later = now + Duration::from_secs(300);
    let mut state = Attendance::Waiting;
    let ids = |count| ["one", "two"].into_iter().take(count);
    assert_eq!(state.observe("a", ids(0), true, now), Change::None);
    assert_eq!(state.observe("a", ids(2), true, now), Change::Joined);
    assert_eq!(state.observe("a", ids(1), true, now), Change::Left);
    assert_eq!(state.observe("a", ids(1), true, later), Change::None);
    assert_eq!(state.observe("a", ids(0), true, later), Change::Left);
    assert_eq!(state.observe("a", ids(0), true, later), Change::None);
    assert_eq!(state.observe("a", ids(1), true, later), Change::Joined);
    assert_eq!(state.observe("a", ids(0), false, later), Change::Left);
    assert_eq!(state, Attendance::Waiting);
    for (room, auto, expected) in [
        ("b", true, Change::None),
        ("a", false, Change::None),
        ("a", true, Change::Close),
    ] {
        state.observe("a", ids(1), true, now);
        state.observe("a", ids(0), true, now);
        assert_eq!(state.observe(room, ids(0), auto, later), expected);
        assert_eq!(state.observe(room, ids(0), true, later), Change::None);
    }
}

#[test]
fn swapping_viewers_at_the_same_count_is_a_join_but_reconnecting_is_silent() {
    let mut state = Attendance::Waiting;
    let now = std::time::Instant::now();
    let one = |id| std::iter::once(id);
    assert_eq!(state.observe("room", one("a"), false, now), Change::Joined);
    assert_eq!(state.observe("room", one("b"), false, now), Change::Joined);
    assert_eq!(state.observe("room", one("b"), false, now), Change::None);
    state.disconnected(Some("room"));
    assert_eq!(state.observe("room", one("b"), false, now), Change::None);
    assert_eq!(state.observe("room", one("c"), false, now), Change::Joined);
    assert_eq!(state.observe("other", one("c"), false, now), Change::Joined);
    state.disconnected(None);
    assert_eq!(state, Attendance::Waiting);
}

#[test]
fn closing_the_window_says_what_goes_on() {
    let room = |sharing| Snapshot::Room("ROOM1234".into(), sharing);
    let live = room(SharingState::Live);
    assert!(
        live.goes_on()
            .is_some_and(|words| words.contains("still sharing your screen"))
    );
    assert_eq!(live.tip(), "Clarity Share\nSharing your screen");
    for sharing in [SharingState::Idle, SharingState::Paused] {
        let words = room(sharing).goes_on().expect("a hint");
        assert!(!words.contains("sharing"), "nobody sees the screen now");
    }
    // Its sound goes on too.
    let watching = Snapshot::Watching("ROOM1234".into()).goes_on();
    assert!(watching.is_some_and(|words| words.contains("leave")));
    assert_eq!(Snapshot::Ready.goes_on(), None);
}

#[test]
fn call_menu_only_offers_ways_to_send_less() {
    let mut call = CallStatus {
        id: uuid::Uuid::new_v4(),
        microphone: Microphone::Closed,
        sharing: false,
    };
    let leave = item(LEAVE_CALL, "Leave call");
    assert_eq!(call_menu(call), std::slice::from_ref(&leave));
    assert_eq!(
        Snapshot::Call(call).tip(),
        "Clarity Share\nIn a call, muted"
    );
    call.microphone = Microphone::Opening;
    assert_eq!(call_menu(call), [item(MUTE_CALL, "Mute"), leave.clone()]);
    assert_eq!(
        call_action(Some(call), call, MUTE_CALL),
        Some(CallAction::Mute)
    );
    call.microphone = Microphone::Live;
    call.sharing = true;
    assert_eq!(
        call_menu(call),
        [
            item(MUTE_CALL, "Mute"),
            item(STOP_SHARING, "Stop sharing"),
            leave
        ]
    );
    assert_eq!(
        Snapshot::Call(call).tip(),
        "Clarity Share\nIn a call, microphone on\nSharing your screen"
    );
}

#[cfg(test)]
fn beside(about: &Snapshot, recording: Option<&str>) -> Shown {
    Shown {
        about: about.clone(),
        recording: recording.map(str::to_owned),
    }
}

#[test]
fn a_recording_shows_beside_whatever_else_goes_on() {
    let call = Snapshot::Call(CallStatus {
        id: uuid::Uuid::new_v4(),
        microphone: Microphone::Closed,
        sharing: false,
    });
    for (about, tip, goes_on, offers) in [
        (
            Snapshot::Ready,
            "Clarity Share\nRecording your screen",
            "You're still recording your screen. Use the tray icon to stop.",
            &["Stop recording"][..],
        ),
        (
            call,
            "Clarity Share\nIn a call, muted\nRecording your screen",
            "You're still recording your screen. You're still in the call. Use the tray icon to \
             mute, stop sharing or leave.",
            &["Stop recording", "Leave call"],
        ),
        (
            Snapshot::Room("room".into(), SharingState::Live),
            "Clarity Share\nSharing your screen\nRecording your screen",
            "You're still recording your screen. You're still sharing your screen. Use the tray \
             icon to pause or stop.",
            &[
                "Stop recording",
                "Stop sharing",
                "Pause",
                "Show floating controls",
                "Copy invite link",
            ],
        ),
    ] {
        let shown = beside(&about, Some("one"));
        assert_eq!(shown.tip(), tip);
        assert_eq!(shown.goes_on().as_deref(), Some(goes_on));
        let [now, ..] = shown.menu(GroupAlerts::Off, false);
        let labels: Vec<_> = now.iter().map(|item| item.label.as_str()).collect();
        assert_eq!(labels, offers);
        // Without it nothing says so.
        let without = beside(&about, None);
        assert_eq!(without.tip(), about.tip());
        assert_eq!(without.goes_on().as_deref(), about.goes_on());
    }
}

#[test]
fn the_menu_speaks_of_what_goes_on_then_of_messages_then_of_the_app() {
    let shown = |snapshot: &Snapshot, alerts, toolbar| -> Vec<String> {
        let parts = beside(snapshot, None).menu(alerts, toolbar);
        let parts = parts.iter().filter(|part| !part.is_empty());
        let words = |part: &Vec<Item>| {
            let words = part.iter().map(|item| match item.checked {
                true => format!("✓ {}", item.label),
                false => item.label.clone(),
            });
            words.collect::<Vec<_>>().join(", ")
        };
        parts.map(words).collect()
    };
    const APP: &str = "Open Clarity Share, Quit Clarity Share";
    use GroupAlerts::*;
    let ready = Snapshot::Ready;
    assert_eq!(shown(&ready, Off, false), [APP]);
    assert_eq!(
        shown(&ready, Enabled, false),
        ["✓ Notify me of new messages", APP]
    );
    assert_eq!(
        shown(&ready, Quiet, false),
        ["Notify me of new messages", APP]
    );
    let room = |sharing| Snapshot::Room("room".into(), sharing);
    for (sharing, toolbar, now) in [
        (SharingState::Idle, false, "Copy invite link"),
        (
            SharingState::Live,
            false,
            "Stop sharing, Pause, Show floating controls, Copy invite link",
        ),
        (
            SharingState::Paused,
            true,
            "Stop sharing, Resume, Hide floating controls, Copy invite link",
        ),
    ] {
        assert_eq!(shown(&room(sharing), Off, toolbar), [now, APP]);
    }
    let watching = Snapshot::Watching("room".into());
    assert_eq!(shown(&watching, Off, false), ["Leave room", APP]);
}

#[test]
fn the_icon_says_the_same_as_the_title_bar() {
    let room = |sharing| Snapshot::Room("room".into(), sharing).tip();
    assert_eq!(Snapshot::Ready.tip(), "Clarity Share");
    assert_eq!(
        room(SharingState::Live),
        "Clarity Share\nSharing your screen"
    );
    assert_eq!(room(SharingState::Paused), "Clarity Share\nShare paused");
    assert_eq!(room(SharingState::Idle), "Clarity Share\nYour room is open");
    let watching = Snapshot::Watching("room".into());
    assert_eq!(watching.tip(), "Clarity Share\nIn a room");
}

#[test]
fn tray_commands_follow_their_own_call_through_changes_but_never_a_later_one() {
    let shown = CallStatus {
        id: uuid::Uuid::new_v4(),
        microphone: Microphone::Live,
        sharing: true,
    };
    let muted = CallStatus {
        microphone: Microphone::Closed,
        ..shown
    };
    let stopped = CallStatus {
        sharing: false,
        ..shown
    };
    let later = CallStatus {
        id: uuid::Uuid::new_v4(),
        ..shown
    };
    for (id, action) in [
        (MUTE_CALL, CallAction::Mute),
        (STOP_SHARING, CallAction::StopShare),
        (LEAVE_CALL, CallAction::Leave),
    ] {
        assert_eq!(call_action(Some(shown), shown, id), Some(action));
        assert_eq!(call_action(Some(later), shown, id), None);
        assert_eq!(call_action(None, shown, id), None);
    }
    assert_eq!(call_action(Some(muted), shown, MUTE_CALL), None);
    assert_eq!(
        call_action(Some(muted), shown, STOP_SHARING),
        Some(CallAction::StopShare)
    );
    assert_eq!(call_action(Some(stopped), shown, STOP_SHARING), None);
    assert_eq!(
        call_action(Some(stopped), shown, LEAVE_CALL),
        Some(CallAction::Leave)
    );
    for id in [COPY_LINK, PAUSE, QUIT, TOOLBAR, TOOLBAR_REFUSED] {
        assert_eq!(call_action(Some(shown), shown, id), None);
    }
}

fn alert_action(mode: GroupAlerts, id: i32) -> Option<GroupAlerts> {
    match (mode, id) {
        (GroupAlerts::Enabled, QUIET) => Some(GroupAlerts::Quiet),
        (GroupAlerts::Quiet, NOTIFY) => Some(GroupAlerts::Enabled),
        _ => None,
    }
}

#[test]
fn stale_tray_commands_cannot_enable_alerts_or_reverse_a_newer_choice() {
    use GroupAlerts::*;
    assert_eq!(alert_action(Enabled, QUIET), Some(Quiet));
    assert_eq!(alert_action(Quiet, NOTIFY), Some(Enabled));
    for (mode, id) in [
        (Off, QUIET),
        (Off, NOTIFY),
        (Quiet, QUIET),
        (Enabled, NOTIFY),
        (Enabled, OPEN),
    ] {
        assert_eq!(alert_action(mode, id), None);
    }
}
