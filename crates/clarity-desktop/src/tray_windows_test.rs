//! Observe Windows callbacks on a disposable tray worker. No global input,
//! personal identity or existing profile is needed.
use super::*;
use crate::groups::alert_fixture::run_in_disposable_profile;
use std::sync::mpsc::{self, Receiver, Sender};
use std::time::Duration;
use windows::{
    Win32::{
        System::{
            Com::{COINIT_APARTMENTTHREADED, CoInitializeEx, CoUninitialize},
            Variant::VARIANT,
        },
        UI::Accessibility::{AccessibleObjectFromWindow, IAccessible},
    },
    core::Interface,
};

#[derive(Debug, PartialEq)]
pub(super) enum Event {
    Menu(Vec<(u32, String)>),
    Popup(isize),
    Shown,
}

thread_local! {
    static NAVIGATE: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    static EVENTS: RefCell<Option<Sender<Event>>> = const { RefCell::new(None) };
}

pub(super) fn observe(hwnd: HWND, events: Sender<Event>) {
    EVENTS.set(Some(events));
    // SAFETY: this runs on the worker owning the test window. The observer
    // delegates all messages to the installed Clarity window procedure.
    unsafe { SetWindowLongPtrW(hwnd, GWLP_WNDPROC, observer as *const () as isize) };
}

fn record(event: Event) {
    EVENTS.with_borrow(|sender| {
        if let Some(sender) = sender {
            let _ = sender.send(event);
        }
    });
}

unsafe extern "system" fn observer(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    // SAFETY: Windows supplies the live popup for WM_INITMENUPOPUP. Read it
    // synchronously and report the popup handle when it becomes idle.
    unsafe {
        if msg == WM_INITMENUPOPUP {
            let menu = w as HMENU;
            let mut items = Vec::new();
            for index in 0..GetMenuItemCount(menu) {
                let mut label = [0u16; 64];
                let n = GetMenuStringW(menu, index as u32, label.as_mut_ptr(), 64, MF_BYPOSITION);
                items.push((
                    GetMenuItemID(menu, index),
                    String::from_utf16_lossy(&label[..n as usize]),
                ));
            }
            record(Event::Menu(items));
            NAVIGATE.set(true);
        }
        if msg == WM_ENTERIDLE && l != 0 && NAVIGATE.replace(false) {
            record(Event::Popup(l));
        }
        if msg == CALLBACK && l as u32 == NIN_BALLOONSHOW {
            record(Event::Shown);
        }
        procedure(hwnd, msg, w, l)
    }
}

fn invoke(worker: &Worker, popup: isize, label: &str) {
    struct Apartment;
    impl Drop for Apartment {
        fn drop(&mut self) {
            // SAFETY: paired with the successful initialization below.
            unsafe { CoUninitialize() };
        }
    }
    // SAFETY: both windows must belong to the same live worker. COM
    // returns an owned interface for the requested IID, released before
    // the apartment. Check the menu label before invoking its first item.
    unsafe {
        let thread = GetWindowThreadProcessId(worker.window as HWND, null_mut());
        assert_ne!(thread, 0);
        assert_eq!(GetWindowThreadProcessId(popup as HWND, null_mut()), thread);
        CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok().unwrap();
        let _apartment = Apartment;
        let mut raw = null_mut();
        AccessibleObjectFromWindow(
            windows::Win32::Foundation::HWND(popup as HWND),
            OBJID_CLIENT as u32,
            &IAccessible::IID,
            &mut raw,
        )
        .unwrap();
        assert!(!raw.is_null());
        let menu = IAccessible::from_raw(raw);
        let first = VARIANT::from(1i32);
        assert_eq!(menu.get_accName(&first).unwrap().to_string(), label);
        // Send keys only to the verified menu owner. No global input.
        const DOWN: usize = 0x28;
        const ENTER: usize = 0x0d;
        for key in [DOWN, ENTER] {
            assert_eq!(GetWindowThreadProcessId(popup as HWND, null_mut()), thread);
            assert_ne!(PostMessageW(worker.window as HWND, WM_KEYDOWN, key, 1), 0);
            std::thread::sleep(Duration::from_millis(40));
        }
    }
}

#[test]
#[ignore = "opens a temporary Windows tray menu on the interactive desktop"]
fn windows_tray_group_alerts_pause_resume_and_hide_when_disabled() {
    use GroupAlerts::*;
    use clarity_identity::Store;
    if run_in_disposable_profile() {
        return;
    }
    let ctx = egui::Context::default();
    let mut state = AppState::new(Store::open().unwrap());
    let mut groups = Groups::default();
    assert_eq!(state.store.settings.group_alerts, Off);
    state.set_group_alerts(Enabled);
    pump(&mut state, &mut groups, &ctx);
    let (tx, events) = mpsc::channel();
    state
        .tray
        .worker
        .as_ref()
        .unwrap()
        .send(Update::Observe(tx));
    let timeout = Duration::from_secs(5);
    for (mode, first, label, next) in [
        (Enabled, QUIET, "Notify me of new messages", Some(Quiet)),
        (Quiet, NOTIFY, "Notify me of new messages", Some(Enabled)),
        (Off, OPEN, "Open Clarity Share", None),
    ] {
        if mode == Off {
            state.set_group_alerts(Off);
        }
        assert_eq!(state.store.settings.group_alerts, mode);
        pump(&mut state, &mut groups, &ctx);
        let worker = state.tray.worker.as_ref().unwrap();
        // SAFETY: the worker owns this window. The icon callback carries
        // the icon ID and a mouse message number, no pointer or global click.
        assert_ne!(
            unsafe { PostMessageW(worker.window as HWND, CALLBACK, 1, WM_RBUTTONUP as LPARAM) },
            0
        );
        let Event::Menu(items) = events.recv_timeout(timeout).unwrap() else {
            panic!("expected menu")
        };
        assert_eq!(items[0], (first as u32, label.to_owned()));
        let alerts = [QUIET, NOTIFY].map(|id| id as u32);
        assert_eq!(
            items.iter().filter(|(id, _)| alerts.contains(id)).count(),
            usize::from(next.is_some())
        );
        let Event::Popup(popup) = events.recv_timeout(timeout).unwrap() else {
            panic!("expected popup")
        };
        invoke(worker, popup, label);
        if let Some(next) = next {
            let deadline = std::time::Instant::now() + timeout;
            while state.store.settings.group_alerts != next {
                assert!(
                    std::time::Instant::now() < deadline,
                    "tray command did not apply"
                );
                pump(&mut state, &mut groups, &ctx);
                std::thread::sleep(Duration::from_millis(10));
            }
            assert!(state.settings_save.is_ok());
            assert_eq!(Store::open().unwrap().settings.group_alerts, next);
        } else {
            assert!(matches!(
                worker.actions.recv_timeout(timeout),
                Ok(Action::Menu(shown, OPEN)) if shown == beside(&Snapshot::Ready, None)
            ));
        }
    }
}

#[test]
#[ignore = "shows two silent local test notifications and requires Windows notifications enabled"]
fn windows_shell_reports_showing_a_notification_while_minimized() {
    if run_in_disposable_profile() {
        return;
    }
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    use winit::platform::windows::EventLoopBuilderExtWindows;

    struct TestApp {
        tray: Tray,
        activity: Receiver<()>,
        requested: Sender<()>,
        fixture: crate::groups::alert_fixture::Fixture,
    }
    impl eframe::App for TestApp {
        fn logic(&mut self, ctx: &egui::Context, _: &mut eframe::Frame) {
            if self.fixture.poll(ctx, self.activity.try_recv().is_ok()) {
                self.requested.send(()).unwrap();
                self.tray
                    .notify(crate::notice::Notice::Messages.words().into());
            }
        }
        fn ui(&mut self, ui: &mut egui::Ui, _: &mut eframe::Frame) {
            ui.label("Testing a silent notification while minimized");
        }
    }
    let fixture = crate::groups::alert_fixture::Fixture::new();
    let (result, checked) = mpsc::channel();
    let options = eframe::NativeOptions {
        persist_window: false,
        viewport: egui::ViewportBuilder::default().with_inner_size([360., 80.]),
        event_loop_builder: Some(Box::new(|builder| {
            builder.with_any_thread(true);
        })),
        ..Default::default()
    };
    eframe::run_native(
        "Clarity notification test",
        options,
        Box::new(move |cc| {
            let RawWindowHandle::Win32(window) = cc.window_handle()?.as_raw() else {
                unreachable!()
            };
            let ctx = cc.egui_ctx.clone();
            let worker =
                Worker::start(ctx.clone(), beside(&Snapshot::Ready, None)).expect("tray icon");
            let (tx, events) = mpsc::channel();
            worker.send(Update::Observe(tx));
            let (trigger, activity) = mpsc::channel();
            let (requested, notices) = mpsc::channel();
            std::thread::spawn(move || {
                let hwnd = window.hwnd.get() as HWND;
                // SAFETY: target only the test application's own window. The
                // messages carry no pointers and require no foreground input.
                unsafe {
                    let thread = GetWindowThreadProcessId(hwnd, null_mut());
                    let deadline = std::time::Instant::now() + Duration::from_secs(5);
                    while IsWindowVisible(hwnd) == 0 && std::time::Instant::now() < deadline {
                        std::thread::sleep(Duration::from_millis(50));
                    }
                    if thread == 0 || GetWindowThreadProcessId(hwnd, null_mut()) != thread {
                        return;
                    }
                    PostMessageW(hwnd, WM_SYSCOMMAND, SC_MINIMIZE as usize, 0);
                    while IsIconic(hwnd) == 0 && std::time::Instant::now() < deadline {
                        std::thread::sleep(Duration::from_millis(50));
                    }
                    let minimized = IsIconic(hwnd) != 0;
                    if minimized && trigger.send(()).is_ok() {
                        ctx.request_repaint();
                    }
                    let shown = minimized
                        && (0..2).all(|_| {
                            notices.recv_timeout(Duration::from_secs(12)).is_ok()
                                && events.recv_timeout(Duration::from_secs(12)) == Ok(Event::Shown)
                        });
                    let _ = result.send((minimized, shown, IsIconic(hwnd) != 0));
                    if GetWindowThreadProcessId(hwnd, null_mut()) == thread {
                        PostMessageW(hwnd, WM_CLOSE, 0, 0);
                    }
                }
            });
            Ok(Box::new(TestApp {
                tray: Tray {
                    worker: Some(worker),
                    ..Default::default()
                },
                activity,
                requested,
                fixture,
            }))
        }),
    )
    .unwrap();
    let (before, shown, after) = checked.try_recv().unwrap();
    assert!(before && after, "test window must remain minimized");
    assert!(shown, "Windows did not report a displayed notification");
}

#[test]
#[ignore = "opens a temporary Windows tray menu for a simulated share"]
fn windows_tray_stops_sharing_without_copying_the_link_or_closing_the_room() {
    if run_in_disposable_profile() {
        return;
    }
    let rt = tokio::runtime::Runtime::new().unwrap();
    let ctx = egui::Context::default();
    let mut state = AppState::new(clarity_identity::Store::open().unwrap());
    let mut groups = Groups::default();
    let (link, mut commands) = crate::presenter::PresenterLink::test_channels(
        rt.handle(),
        &ctx,
        state.store.settings.capture_profile,
    );
    state.set_session(Session::Hosting {
        link,
        view: crate::room::demo::presenter_view("live"),
    });
    pump(&mut state, &mut groups, &ctx);
    let worker = state.tray.worker.as_ref().unwrap();
    let (tx, events) = mpsc::channel();
    worker.send(Update::Observe(tx));
    let timeout = Duration::from_secs(5);
    // SAFETY: the message targets only the disposable worker's tray window.
    assert_ne!(
        unsafe { PostMessageW(worker.window as HWND, CALLBACK, 1, WM_RBUTTONUP as LPARAM) },
        0
    );
    let Event::Menu(items) = events.recv_timeout(timeout).unwrap() else {
        panic!()
    };
    assert_eq!(items[0], (3, "Stop sharing".into()));
    assert!(items.iter().any(|(id, _)| *id == 1));
    let Event::Popup(popup) = events.recv_timeout(timeout).unwrap() else {
        panic!()
    };
    invoke(worker, popup, "Stop sharing");
    let deadline = std::time::Instant::now() + timeout;
    loop {
        pump(&mut state, &mut groups, &ctx);
        if let Ok(command) = commands.try_recv() {
            assert!(matches!(
                command,
                clarity_client::presenter::PresenterCommand::StopShare
            ));
            assert!(commands.try_recv().is_err());
            assert!(
                state
                    .session
                    .hosting()
                    .unwrap()
                    .open()
                    .is_some_and(|room| !room.closing)
            );
            break;
        }
        assert!(std::time::Instant::now() < deadline, "missing StopShare");
        std::thread::sleep(Duration::from_millis(10));
    }
}
