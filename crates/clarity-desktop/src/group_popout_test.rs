use super::{tests::peer, *};
use crate::groups::group_voice::roster;
use clarity_identity::Contacts;
use std::time::{Duration, Instant};
#[cfg(windows)]
use windows_sys::Win32::{
    Foundation::{HWND, LPARAM, RECT},
    System::Threading::GetCurrentThreadId,
    UI::WindowsAndMessaging::{
        EnumThreadWindows, GWL_EXSTYLE, GWL_STYLE, GetWindowLongW, GetWindowRect, GetWindowTextW,
        IsWindowVisible, PostMessageW, WM_CLOSE, WS_EX_TOPMOST, WS_THICKFRAME,
    },
};
#[cfg(windows)]
use winit::platform::windows::EventLoopBuilderExtWindows;
#[cfg(target_os = "linux")]
use winit::platform::x11::EventLoopBuilderExtX11;

const NAMES: [&str; 4] = ["orange", "blue", "plum", "green"];

#[cfg(target_os = "linux")]
mod x11 {
    use x11rb::{
        connection::Connection,
        protocol::xproto::{
            AtomEnum, ClientMessageEvent, ConnectionExt, EventMask, MapState, Window,
        },
        rust_connection::RustConnection,
    };

    pub(super) struct Screen(RustConnection, Window);

    // Run under a private Xvfb without a reparenting window manager.
    pub(super) fn visible_screen(expected: &str) -> Option<Screen> {
        let (conn, index) = x11rb::connect(None).unwrap();
        let root = conn.setup().roots[index].root;
        let pid = conn
            .intern_atom(false, b"_NET_WM_PID")
            .unwrap()
            .reply()
            .unwrap()
            .atom;
        let name = conn
            .intern_atom(false, b"_NET_WM_NAME")
            .unwrap()
            .reply()
            .unwrap()
            .atom;
        for window in conn.query_tree(root).unwrap().reply().unwrap().children {
            let owner = conn
                .get_property(false, window, pid, AtomEnum::CARDINAL, 0, 1)
                .unwrap()
                .reply()
                .unwrap();
            if owner.value32().and_then(|mut ids| ids.next()) != Some(std::process::id()) {
                continue;
            }
            let title = conn
                .get_property(false, window, name, AtomEnum::ANY, 0, 64)
                .unwrap()
                .reply()
                .unwrap();
            if title.value == expected.as_bytes()
                && conn
                    .get_window_attributes(window)
                    .unwrap()
                    .reply()
                    .unwrap()
                    .map_state
                    == MapState::VIEWABLE
            {
                return Some(Screen(conn, window));
            }
        }
        None
    }

    pub(super) fn check_windows(windows: &[Option<Screen>; 4]) {
        let mut positions = std::collections::HashSet::new();
        for Screen(conn, window) in windows.iter().flatten() {
            let rect = conn.get_geometry(*window).unwrap().reply().unwrap();
            positions.insert((rect.x, rect.y));
        }
        assert_eq!(
            positions.len(),
            4,
            "windows opened on top of each other: {positions:?}"
        );
    }

    pub(super) fn request_close(Screen(conn, window): Screen) {
        let protocols = conn
            .intern_atom(false, b"WM_PROTOCOLS")
            .unwrap()
            .reply()
            .unwrap()
            .atom;
        let delete = conn
            .intern_atom(false, b"WM_DELETE_WINDOW")
            .unwrap()
            .reply()
            .unwrap()
            .atom;
        let event = ClientMessageEvent::new(
            32,
            window,
            protocols,
            [delete, x11rb::CURRENT_TIME, 0, 0, 0],
        );
        conn.send_event(false, window, EventMask::NO_EVENT, event)
            .unwrap()
            .check()
            .unwrap();
    }
}

#[cfg(target_os = "linux")]
use x11::{check_windows, request_close, visible_screen};

// Only consider windows created by this test's UI thread.
#[cfg(windows)]
fn visible_screen(expected: &str) -> Option<HWND> {
    struct Search<'a> {
        expected: &'a str,
        found: HWND,
    }
    unsafe extern "system" fn visit(window: HWND, output: LPARAM) -> i32 {
        let mut title = [0; 64];
        // SAFETY: EnumThreadWindows supplies the handle. The buffer fits
        // the supplied length and output lives for this synchronous call.
        unsafe {
            let search = &mut *(output as *mut Search<'_>);
            let n = GetWindowTextW(window, title.as_mut_ptr(), title.len() as i32);
            if IsWindowVisible(window) != 0
                && String::from_utf16_lossy(&title[..n as usize]) == search.expected
            {
                search.found = window;
                return 0;
            }
        }
        1
    }
    let mut search = Search {
        expected,
        found: std::ptr::null_mut(),
    };
    // SAFETY: visit only borrows search until enumeration returns.
    unsafe {
        EnumThreadWindows(
            GetCurrentThreadId(),
            Some(visit),
            (&raw mut search) as LPARAM,
        );
    }
    (!search.found.is_null()).then_some(search.found)
}

#[cfg(windows)]
fn check_windows(windows: &[Option<HWND>; 4]) {
    let mut positions = std::collections::HashSet::new();
    for &window in windows.iter().flatten() {
        let mut rect = RECT::default();
        // SAFETY: all handles belong to the test UI thread. The output
        // rectangle stays alive for the synchronous GetWindowRect.
        unsafe {
            assert_ne!(GetWindowRect(window, &mut rect), 0);
            assert_ne!(
                GetWindowLongW(window, GWL_EXSTYLE) as u32 & WS_EX_TOPMOST,
                0
            );
            assert_ne!(GetWindowLongW(window, GWL_STYLE) as u32 & WS_THICKFRAME, 0);
        }
        positions.insert((rect.left, rect.top));
    }
    assert_eq!(
        positions.len(),
        4,
        "windows opened on top of each other: {positions:?}"
    );
}

#[cfg(windows)]
fn request_close(window: HWND) {
    // SAFETY: this thread owns the live test viewport. WM_CLOSE
    // carries no pointers and exercises the normal OS close path.
    assert_ne!(unsafe { PostMessageW(window, WM_CLOSE, 0, 0) }, 0);
}

#[derive(Debug, PartialEq)]
enum Shown {
    InWindow,
    OnStage,
}

struct Gallery {
    rows: Vec<Peer>,
    start: Instant,
    events: std::sync::mpsc::Sender<(Shown, [egui::TextureId; 4])>,
    close_at: Option<Instant>,
}

impl eframe::App for Gallery {
    fn ui(&mut self, ui: &mut egui::Ui, _: &mut eframe::Frame) {
        if self.start.elapsed() > Duration::from_secs(10) {
            ui.ctx().send_viewport_cmd(egui::ViewportCommand::Close);
            return;
        }
        // eframe shows and raises the main window after its first paint. Without
        // a window manager on Xvfb that would cover every pop-out opened during
        // that paint, so Motion would correctly leave their next frames unread.
        let frame = ui.ctx().cumulative_frame_nr();
        if frame == 0 {
            ui.ctx().request_repaint();
            return;
        }
        let on_stage = self.rows[0].display.placement == Placement::Stage;
        for (i, row) in self.rows.iter().enumerate() {
            let RemoteScreen::Watching { frames, .. } = &row.member.screen else {
                unreachable!()
            };
            let color = [
                [255, 64, 32, 255],
                [32, 128, 255, 255],
                [142, 32, 123, 255],
                [32, 190, 50, 255],
            ][i];
            frames.put(clarity_client::VideoFrame {
                width: 16,
                height: 9,
                data: color.repeat(16 * 9).into(),
            });
        }
        take_pictures(ui.ctx(), &mut self.rows);
        let contacts = Contacts::default();
        let names = Names::new(&contacts, &[]);
        let act = show_windows(ui.ctx(), &Palette::clarity(), names, &mut self.rows, &[]);
        assert!(act.is_empty(), "nobody clicked anything");
        let textures = [0, 1, 2, 3].map(|index| {
            let row = &self.rows[index];
            let RemoteScreen::Watching { frames, .. } = &row.member.screen else {
                unreachable!()
            };
            assert!(
                !frames.is_unread(),
                "{} did not consume its picture on frame {frame} at {:?}",
                NAMES[index],
                row.display.placement
            );
            row.display.picture.texture().unwrap().id()
        });
        assert_eq!(std::collections::HashSet::from(textures).len(), 4);
        let mut windows = NAMES.map(|name| visible_screen(&format!("{name}'s screen")));
        if on_stage && windows[0].is_none() {
            assert!(windows[1..].iter().all(Option::is_some));
            self.events.send((Shown::OnStage, textures)).unwrap();
            ui.ctx().send_viewport_cmd(egui::ViewportCommand::Close);
        } else if frame >= 2
            && windows.iter().all(Option::is_some)
            && self.close_at.is_some_and(|at| Instant::now() >= at)
        {
            check_windows(&windows);
            self.close_at = None;
            self.events.send((Shown::InWindow, textures)).unwrap();
            request_close(windows[0].take().unwrap());
        }
        ui.ctx().request_repaint_after(Duration::from_millis(40));
    }
}

#[test]
#[ignore = "opens native windows on a Windows desktop or private Xvfb display"]
fn native_window_close_restores_only_one_of_four_picture_in_picture_streams() {
    let (events, result) = std::sync::mpsc::channel();
    let mut rows = roster(&[], NAMES.map(peer).into());
    for name in NAMES {
        picture_in_picture(&mut rows, name);
    }
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default().with_inner_size([960., 680.]),
        persist_window: false,
        event_loop_builder: Some(Box::new(|builder| {
            #[cfg(target_os = "linux")]
            builder.with_x11();
            builder.with_any_thread(true);
        })),
        ..Default::default()
    };
    eframe::run_native(
        "Clarity pop-out test",
        options,
        Box::new(move |cc| {
            crate::prepare(&cc.egui_ctx);
            Ok(Box::new(Gallery {
                rows,
                start: Instant::now(),
                events,
                close_at: Some(Instant::now() + Duration::from_millis(600)),
            }))
        }),
    )
    .unwrap();
    let Ok((Shown::InWindow, before)) = result.try_recv() else {
        panic!("no visible pop-out");
    };
    let Ok((Shown::OnStage, after)) = result.try_recv() else {
        panic!("the screen did not come back");
    };
    assert_eq!(before, after);
}
