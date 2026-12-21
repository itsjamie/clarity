use super::{tests::peer, *};
use crate::groups::group_voice::roster;
use std::time::Instant;
#[cfg(windows)]
use windows_sys::Win32::{
    Foundation::{HWND, LPARAM},
    System::Threading::GetCurrentThreadId,
    UI::WindowsAndMessaging::{
        EnumThreadWindows, GetWindowTextW, IsWindowVisible, PostMessageW, WM_CLOSE,
    },
};
#[cfg(windows)]
use winit::platform::windows::EventLoopBuilderExtWindows;
#[cfg(target_os = "linux")]
use winit::platform::x11::EventLoopBuilderExtX11;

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
    pub(super) fn visible_screen() -> Option<Screen> {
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
            if title.value == b"Clarity | Shared screen"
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
use x11::{request_close, visible_screen};

// Only consider windows created by this test's UI thread.
#[cfg(windows)]
fn visible_screen() -> Option<HWND> {
    unsafe extern "system" fn visit(window: HWND, output: LPARAM) -> i32 {
        let mut title = [0; 64];
        // SAFETY: EnumThreadWindows supplies the handle. The buffer fits
        // the supplied length and output lives for this synchronous call.
        unsafe {
            let n = GetWindowTextW(window, title.as_mut_ptr(), title.len() as i32);
            if IsWindowVisible(window) != 0
                && String::from_utf16_lossy(&title[..n as usize]) == "Clarity | Shared screen"
            {
                *(output as *mut HWND) = window;
                return 0;
            }
        }
        1
    }
    let mut found: HWND = std::ptr::null_mut();
    // SAFETY: visit only borrows found until enumeration returns.
    unsafe {
        EnumThreadWindows(
            GetCurrentThreadId(),
            Some(visit),
            (&raw mut found) as LPARAM,
        );
    }
    (!found.is_null()).then_some(found)
}

#[cfg(windows)]
fn request_close(window: HWND) {
    // SAFETY: this thread owns the live test viewport. WM_CLOSE
    // carries no pointers and exercises the normal OS close path.
    assert_ne!(unsafe { PostMessageW(window, WM_CLOSE, 0, 0) }, 0);
}

struct Gallery {
    rows: Vec<Peer>,
    start: Instant,
    events: std::sync::mpsc::Sender<(Placement, [egui::TextureId; 2])>,
    close_at: Option<Instant>,
}

impl eframe::App for Gallery {
    fn ui(&mut self, ui: &mut egui::Ui, _: &mut eframe::Frame) {
        if self.start.elapsed() > Duration::from_secs(10) {
            ui.ctx().send_viewport_cmd(egui::ViewportCommand::Close);
            return;
        }
        let inline = self.rows[0].display.placement == Placement::Inline;
        for (i, row) in self.rows.iter().enumerate() {
            let RemoteScreen::Watching { frames, .. } = &row.member.screen else {
                unreachable!()
            };
            let color = if i == 0 {
                [255, 64, 32, 255]
            } else {
                [32, 128, 255, 255]
            };
            *frames.lock().unwrap() = Some(clarity_client::VideoFrame {
                width: 16,
                height: 9,
                data: color.repeat(16 * 9),
            });
        }
        assert_eq!(
            gallery(ui, &mut self.rows, |_| panic!("unexpected command")),
            Some(2)
        );
        let textures = [0, 1].map(|index| {
            let row = &self.rows[index];
            let RemoteScreen::Watching { frames, .. } = &row.member.screen else {
                unreachable!()
            };
            assert!(
                frames.lock().unwrap().is_none(),
                "new frame was not consumed"
            );
            row.display.texture.as_ref().unwrap().id()
        });
        assert_ne!(textures[0], textures[1]);
        let window = visible_screen();
        if inline && window.is_none() {
            self.events.send((Placement::Inline, textures)).unwrap();
            ui.ctx().send_viewport_cmd(egui::ViewportCommand::Close);
        } else if let Some(window) = window
            && self.close_at.is_some_and(|at| Instant::now() >= at)
        {
            self.close_at = None;
            self.events.send((Placement::Window, textures)).unwrap();
            request_close(window);
        }
    }
}

#[test]
#[ignore = "opens native windows on a Windows desktop or private Xvfb display"]
fn native_window_close_restores_inline_playback_with_two_screens() {
    let (events, result) = std::sync::mpsc::channel();
    let mut rows = roster(&[], vec![peer("orange"), peer("blue")]);
    rows[0].display.placement = Placement::Window;
    let options = eframe::NativeOptions {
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
        Box::new(move |_| {
            Ok(Box::new(Gallery {
                rows,
                start: Instant::now(),
                events,
                close_at: Some(Instant::now() + Duration::from_millis(600)),
            }))
        }),
    )
    .unwrap();
    let Ok((Placement::Window, before)) = result.try_recv() else {
        panic!("no visible pop-out");
    };
    let Ok((Placement::Inline, after)) = result.try_recv() else {
        panic!("the gallery did not return inline");
    };
    assert_eq!(before, after);
}
