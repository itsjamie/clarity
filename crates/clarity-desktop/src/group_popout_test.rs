use super::{tests::peer, *};
use crate::groups::group_voice::roster;
use std::time::Instant;
use windows_sys::Win32::{
    Foundation::{HWND, LPARAM},
    System::Threading::GetCurrentThreadId,
    UI::WindowsAndMessaging::{
        EnumThreadWindows, GetWindowTextW, IsWindowVisible, PostMessageW, WM_CLOSE,
    },
};
use winit::platform::windows::EventLoopBuilderExtWindows;

// Only consider windows created by this test's UI thread.
fn visible_screen() -> HWND {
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
    found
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
        if inline && window.is_null() {
            self.events.send((Placement::Inline, textures)).unwrap();
            ui.ctx().send_viewport_cmd(egui::ViewportCommand::Close);
        } else if !window.is_null() && self.close_at.is_some_and(|at| Instant::now() >= at) {
            self.close_at = None;
            self.events.send((Placement::Window, textures)).unwrap();
            // SAFETY: this thread owns the live test viewport. WM_CLOSE
            // carries no pointers and exercises the normal OS close path.
            assert_ne!(unsafe { PostMessageW(window, WM_CLOSE, 0, 0) }, 0);
        }
    }
}

#[test]
#[ignore = "opens real windows on an interactive Windows desktop"]
fn native_window_close_restores_inline_playback_with_two_screens() {
    let (events, result) = std::sync::mpsc::channel();
    let mut rows = roster(&[], vec![peer("orange"), peer("blue")]);
    rows[0].display.placement = Placement::Window;
    let options = eframe::NativeOptions {
        persist_window: false,
        event_loop_builder: Some(Box::new(|builder| {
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
