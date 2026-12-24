//! The hidden owner lives on its own message thread. Menu actions carry the room
//! or group call that opened the menu so a late selection cannot stop a
//! replacement.
use crate::groups::{CallAction, CallStatus, Groups, Microphone};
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
/// What the icon, tooltip and menu describe. A room and a group call never
/// run together. Room commands need the exact snapshot. Call commands only
/// need the same call, so an unrelated microphone or share change cannot
/// swallow a request to stop.
#[derive(Clone, PartialEq, Eq)]
enum Snapshot {
    Ready,
    Room(String, SharingState),
    Call(CallStatus),
}

impl Snapshot {
    fn tip(&self) -> String {
        match self {
            Self::Ready => "Clarity".into(),
            Self::Room(_, SharingState::Live) => "Clarity · Sharing".into(),
            Self::Room(_, SharingState::Paused) => "Clarity · Paused".into(),
            Self::Room(_, SharingState::Idle) => "Clarity · Room open".into(),
            Self::Call(call) => {
                let microphone = match call.microphone {
                    Microphone::Closed => "Microphone off",
                    Microphone::Opening => "Starting microphone",
                    Microphone::Live => "Microphone on",
                };
                let sharing = if call.sharing {
                    " · Sharing screen"
                } else {
                    ""
                };
                format!("Clarity · In voice · {microphone}{sharing}")
            }
        }
    }
}

const STOP_SHARING: i32 = 3;
const MUTE_CALL: i32 = 10;
const LEAVE_CALL: i32 = 11;

fn call_menu(call: CallStatus) -> Vec<(i32, &'static str)> {
    let mut items = Vec::new();
    if call.microphone != Microphone::Closed {
        items.push((MUTE_CALL, "Mute microphone"));
    }
    if call.sharing {
        items.push((STOP_SHARING, "Stop sharing"));
    }
    items.push((LEAVE_CALL, "Leave voice"));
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
    Menu(Snapshot, i32),
    Join { code: String, room: String },
}

const RESTORE_ICON: u32 = WM_APP + 44;
thread_local! {
    // SAFETY: RegisterWindowMessageW copies the terminated name during this call.
    static TASKBAR_CREATED: u32 = unsafe { RegisterWindowMessageW(wide("TaskbarCreated").as_ptr()) };
    static ALERTS: std::cell::Cell<GroupAlerts> = const { std::cell::Cell::new(GroupAlerts::Off) };
    static MENU:RefCell<Option<Snapshot>>=const { RefCell::new(None) };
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

fn dispatch(snapshot: Snapshot, id: i32) {
    ACTION.with_borrow(|sender| {
        if let Some(sender) = sender {
            let _ = sender.send(Action::Menu(snapshot, id));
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
fn toggle_toolbar(hwnd: HWND, snapshot: &Snapshot) {
    // SAFETY: the caller owns this window on the tray thread.
    unsafe {
        if IsWindowVisible(hwnd) != 0 {
            ShowWindow(hwnd, SW_HIDE);
            return;
        }
        if !matches!(
            snapshot,
            Snapshot::Room(_, SharingState::Live | SharingState::Paused)
        ) {
            return;
        }
        if SetWindowDisplayAffinity(hwnd, WDA_EXCLUDEFROMCAPTURE) == 0 {
            dispatch(snapshot.clone(), 7);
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
                && let Some(snapshot) = MENU.with_borrow(Clone::clone)
            {
                match id {
                    1..=3 => dispatch(snapshot, id),
                    6 => toggle_toolbar(hwnd, &snapshot),
                    _ => {}
                }
            }
            return 0;
        }
        if msg == CALLBACK && matches!(l as u32, WM_RBUTTONUP | WM_LBUTTONUP) {
            if let Some(snapshot) = MENU.with_borrow(Clone::clone) {
                let menu = CreatePopupMenu();
                if menu.is_null() {
                    return 0;
                }
                if let Snapshot::Room(_, sharing) = &snapshot {
                    AppendMenuW(menu, MF_STRING, 1, wide("Copy invite").as_ptr());
                    if *sharing != SharingState::Idle {
                        let label = if *sharing == SharingState::Paused {
                            "Resume"
                        } else {
                            "Pause"
                        };
                        AppendMenuW(menu, MF_STRING, 2, wide(label).as_ptr());
                        AppendMenuW(menu, MF_STRING, 3, wide("Stop sharing").as_ptr());
                        let label = if IsWindowVisible(hwnd) == 0 {
                            "Show floating controls"
                        } else {
                            "Hide floating controls"
                        };
                        AppendMenuW(menu, MF_STRING, 6, wide(label).as_ptr());
                    }
                }
                if let Snapshot::Call(call) = &snapshot {
                    for (id, label) in call_menu(*call) {
                        AppendMenuW(menu, MF_STRING, id as usize, wide(label).as_ptr());
                    }
                }
                match ALERTS.get() {
                    GroupAlerts::Enabled => {
                        AppendMenuW(menu, MF_STRING, 8, wide("Pause group alerts").as_ptr());
                    }
                    GroupAlerts::Quiet => {
                        AppendMenuW(menu, MF_STRING, 9, wide("Resume group alerts").as_ptr());
                    }
                    GroupAlerts::Off => {}
                }
                AppendMenuW(menu, MF_STRING, 4, wide("Open Clarity").as_ptr());
                if snapshot == Snapshot::Ready {
                    AppendMenuW(menu, MF_STRING, 5, wide("Quit Clarity").as_ptr());
                }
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
                if id == 6 {
                    toggle_toolbar(hwnd, &snapshot);
                } else if id != 0 {
                    dispatch(snapshot, id);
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

    fn sync(&mut self, ctx: &egui::Context, snapshot: Snapshot) {
        MENU.set(Some(snapshot.clone()));
        // SAFETY: the window and icon are owned by this thread.
        unsafe {
            if self.owner.is_null() {
                self.owner = CreateWindowExW(
                    WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_NOACTIVATE,
                    wide("STATIC").as_ptr(),
                    wide("Clarity Share").as_ptr(),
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
                    (1, "Copy link", 0, 112),
                    (2, "Pause", 112, 98),
                    (3, "Stop", 210, 88),
                    (6, "Hide", 298, 82),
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
            match &snapshot {
                Snapshot::Room(_, SharingState::Live) | Snapshot::Room(_, SharingState::Paused) => {
                    let paused = matches!(snapshot, Snapshot::Room(_, SharingState::Paused));
                    let label = if paused { "Resume" } else { "Pause" };
                    SetWindowTextW(GetDlgItem(self.owner, 2), wide(label).as_ptr());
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
            copy(&mut data.szTip, &snapshot.tip());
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
    Room(Snapshot),
    Notify(String),
    Live {
        name: String,
        code: String,
        room: String,
    },
}

#[derive(Default)]
pub struct Tray {
    alerts: GroupAlerts,
    attendance: Attendance,
    last: Option<Snapshot>,
    worker: Option<Worker>,
}

struct Worker {
    window: isize,
    updates: std::sync::mpsc::Sender<Update>,
    actions: std::sync::mpsc::Receiver<Action>,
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
                ACTION.set(Some(sender.clone()));
                let mut owner = Owner::default();
                owner.sync(&ctx, room);
                if owner.owner.is_null() || ready.send(owner.owner as isize).is_err() {
                    return;
                }
                // SAFETY: this queue belongs to the current thread and owner stays alive until quit.
                unsafe {
                    let mut msg = MSG::default();
                    while GetMessageW(&mut msg, null_mut(), 0, 0) > 0 {
                        if msg.message == RESTORE_ICON {
                            if let Some(snapshot) = MENU.with_borrow(Clone::clone) {
                                owner.sync(&ctx, snapshot);
                            }
                        } else if msg.message == UPDATE {
                            while let Ok(update) = rx.try_recv() {
                                match update {
                                    #[cfg(test)]
                                    Update::Observe(events) => {
                                        interactive::observe(owner.owner, events)
                                    }
                                    Update::Alerts(mode) => ALERTS.set(mode),
                                    Update::Room(snapshot) => owner.sync(&ctx, snapshot),
                                    Update::Notify(message) => owner.notify(&message),
                                    Update::Live { name, code, room } => {
                                        if live_toast(
                                            &name,
                                            code,
                                            room,
                                            sender.clone(),
                                            ctx.clone(),
                                        )
                                        .is_err()
                                        {
                                            owner.notify(&format!(
                                                "{name} started sharing. Open Clarity to join."
                                            ));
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

/// A room starts Waiting. The first viewer makes it Occupied. Losing
/// the last starts Grace only when automatic closing is enabled. A viewer
/// cancels Grace. A different room or loss of authority resets to Waiting.
/// Expiry requests close once and returns to Waiting. No terminal state.
#[derive(Default, Clone, PartialEq, Debug)]
enum Attendance {
    #[default]
    Waiting,
    Occupied(String, usize),
    Grace(String, std::time::Instant),
}

#[derive(PartialEq, Debug)]
enum Change {
    Joined,
    Left,
    Close,
    None,
}

impl Attendance {
    fn observe(&mut self, room: &str, count: usize, auto: bool, now: std::time::Instant) -> Change {
        let before = match self {
            Self::Occupied(id, n) if id == room => *n,
            Self::Grace(id, deadline) if id == room && count == 0 && auto => {
                if now < *deadline {
                    return Change::None;
                }
                *self = Self::Waiting;
                return Change::Close;
            }
            _ => 0,
        };
        if count == before && count != 0 {
            return Change::None;
        }
        *self = if count > 0 {
            Self::Occupied(room.to_owned(), count)
        } else if before > 0 && auto {
            Self::Grace(room.to_owned(), now + std::time::Duration::from_secs(300))
        } else {
            Self::Waiting
        };
        match count.cmp(&before) {
            std::cmp::Ordering::Greater => Change::Joined,
            std::cmp::Ordering::Less => Change::Left,
            _ => Change::None,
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
    xml.LoadXml(windows::core::h!(r#"<toast><visual><binding template="ToastGeneric"><text></text><text>Click to join in Clarity</text></binding></visual></toast>"#))?;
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
    ToastNotificationManager::CreateToastNotifier()?.Show(&toast)
}

impl Tray {
    pub fn friend_live(&self, name: &str, code: &str, room: &str) {
        if let Some(worker) = &self.worker {
            worker.send(Update::Live {
                name: name.into(),
                code: code.into(),
                room: room.into(),
            });
        }
    }

    pub fn notify(&self, message: String) {
        if let Some(worker) = &self.worker {
            worker.send(Update::Notify(message));
        }
    }

    pub fn available(&self) -> bool {
        self.worker.is_some()
    }

    /// Hiding never ends a call, so say where its controls went.
    pub fn hide(&self, ctx: &egui::Context) {
        if matches!(self.last, Some(Snapshot::Call(_))) {
            self.notify(
                "You are still in voice. Use the tray icon to mute, stop sharing or leave.".into(),
            );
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
    let room = state
        .session
        .hosting()
        .and_then(|view| {
            let open = view.open()?;
            (!open.closing).then(|| Snapshot::Room(open.room_id.clone(), open.share.sharing()))
        })
        .or_else(|| groups.call().map(Snapshot::Call))
        .unwrap_or(Snapshot::Ready);
    let tray = &mut state.tray;
    if tray.last.as_ref() != Some(&room) {
        if let Some(worker) = &tray.worker {
            worker.send(Update::Room(room.clone()));
        } else {
            tray.alerts = GroupAlerts::Off;
            tray.worker = Worker::start(ctx.clone(), room.clone());
        }
        tray.last = Some(room.clone());
    }
    let now = std::time::Instant::now();
    if let Some(view) = state.session.hosting()
        && let Some(open) = view.open()
        && !open.closing
        && !open.reconnecting
    {
        let auto = state.store.settings.close_when_empty && open.requests.is_empty();
        let change = tray
            .attendance
            .observe(&open.room_id, view.viewers.len(), auto, now);
        if let Attendance::Grace(_, deadline) = tray.attendance {
            ctx.request_repaint_after(deadline.saturating_duration_since(now));
        }
        if change == Change::Close {
            tray.notify("Room closed after five minutes without viewers.".into());
            state.close_room();
            return;
        }
        if state.store.settings.notify_viewers {
            match change {
                Change::Joined => tray.notify("A viewer joined your room.".into()),
                Change::Left => tray.notify("A viewer left your room.".into()),
                _ => {}
            }
        }
    } else {
        tray.attendance = Attendance::Waiting;
    }
    let Some(worker) = &tray.worker else { return };
    if tray.alerts != state.store.settings.group_alerts {
        tray.alerts = state.store.settings.group_alerts;
        worker.send(Update::Alerts(tray.alerts));
    }
    if let Session::Hosting { link, .. } = &mut state.session
        && let Some(msg) = link.feedback.take()
    {
        worker.send(Update::Notify(msg));
    }
    let (snapshot, id) = match worker.actions.try_recv() {
        Ok(Action::Unavailable) | Err(std::sync::mpsc::TryRecvError::Disconnected) => {
            tray.worker = None;
            show(ctx);
            return;
        }
        Ok(Action::Menu(snapshot, id)) => (snapshot, id),
        Ok(Action::Join { code, room }) => {
            if matches!(state.session, Session::None)
                && state.pending_start.is_none()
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
            }
            show(ctx);
            return;
        }
        Err(_) => return,
    };
    if let Some(next) = alert_action(state.store.settings.group_alerts, id) {
        state.set_group_alerts(next);
        if state.alert_save.is_err() {
            show(ctx);
        }
        ctx.request_repaint();
        return;
    }
    if id == 4 {
        show(ctx);
        return;
    }
    if let Snapshot::Call(shown) = snapshot {
        if let Some(action) = call_action(groups.call(), shown, id) {
            groups.control_call(action);
            ctx.request_repaint();
        }
        return;
    }
    if room != snapshot {
        return;
    }
    match (snapshot, id) {
        (Snapshot::Ready, 5) => ctx.send_viewport_cmd(egui::ViewportCommand::Close),
        (Snapshot::Room(..), 1) => {
            if let Session::Hosting { view, link } = &mut state.session
                && let Some(open) = view.open()
            {
                link.copy(&open.viewer_url, view.sharing());
                ctx.request_repaint();
            }
        }
        (Snapshot::Room(_, SharingState::Paused), 2) => state.resume_share(),
        (Snapshot::Room(_, SharingState::Live), 2) => state.pause_share(),
        (Snapshot::Room(..), 3) => state.stop_share(),
        (Snapshot::Room(..), 7) => worker.send(Update::Notify(
            "Windows could not exclude the toolbar from capture. Use tray controls.".into(),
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
    assert_eq!(state.observe("a", 0, true, now), Change::None);
    assert_eq!(state.observe("a", 2, true, now), Change::Joined);
    assert_eq!(state.observe("a", 1, true, now), Change::Left);
    assert_eq!(state.observe("a", 1, true, later), Change::None);
    assert_eq!(state.observe("a", 0, true, later), Change::Left);
    assert_eq!(state.observe("a", 0, true, later), Change::None);
    assert_eq!(state.observe("a", 1, true, later), Change::Joined);
    assert_eq!(state.observe("a", 0, false, later), Change::Left);
    assert_eq!(state, Attendance::Waiting);
    for (room, auto, expected) in [
        ("b", true, Change::None),
        ("a", false, Change::None),
        ("a", true, Change::Close),
    ] {
        state.observe("a", 1, true, now);
        state.observe("a", 0, true, now);
        assert_eq!(state.observe(room, 0, auto, later), expected);
        assert_eq!(state.observe(room, 0, true, later), Change::None);
    }
}

#[test]
fn call_menu_only_offers_ways_to_send_less() {
    let mut call = CallStatus {
        id: uuid::Uuid::new_v4(),
        microphone: Microphone::Closed,
        sharing: false,
    };
    assert_eq!(call_menu(call), [(LEAVE_CALL, "Leave voice")]);
    assert_eq!(
        Snapshot::Call(call).tip(),
        "Clarity · In voice · Microphone off"
    );
    call.microphone = Microphone::Opening;
    assert_eq!(
        call_menu(call),
        [(MUTE_CALL, "Mute microphone"), (LEAVE_CALL, "Leave voice")]
    );
    assert_eq!(
        call_action(Some(call), call, MUTE_CALL),
        Some(CallAction::Mute)
    );
    call.microphone = Microphone::Live;
    call.sharing = true;
    assert_eq!(
        call_menu(call),
        [
            (MUTE_CALL, "Mute microphone"),
            (STOP_SHARING, "Stop sharing"),
            (LEAVE_CALL, "Leave voice")
        ]
    );
    assert_eq!(
        Snapshot::Call(call).tip(),
        "Clarity · In voice · Microphone on · Sharing screen"
    );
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
    for id in [1, 2, 5, 6, 7] {
        assert_eq!(call_action(Some(shown), shown, id), None);
    }
}

fn alert_action(mode: GroupAlerts, id: i32) -> Option<GroupAlerts> {
    match (mode, id) {
        (GroupAlerts::Enabled, 8) => Some(GroupAlerts::Quiet),
        (GroupAlerts::Quiet, 9) => Some(GroupAlerts::Enabled),
        _ => None,
    }
}

#[test]
fn stale_tray_commands_cannot_enable_alerts_or_reverse_a_newer_choice() {
    use GroupAlerts::*;
    assert_eq!(alert_action(Enabled, 8), Some(Quiet));
    assert_eq!(alert_action(Quiet, 9), Some(Enabled));
    for (mode, id) in [(Off, 8), (Off, 9), (Quiet, 8), (Enabled, 9), (Enabled, 4)] {
        assert_eq!(alert_action(mode, id), None);
    }
}
