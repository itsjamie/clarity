//! Windows picker tests. The interactive smoke test addresses only the
//! common dialog of this process. Never use global input, focus or the clipboard.
use super::{Contents, detached, pick, read};
use crate::downloads::{Export, save};
use clarity_protocol::FileKind;
use std::{
    os::windows::ffi::OsStrExt,
    path::{Path, PathBuf},
    time::Duration,
};
use windows_sys::Win32::{
    Foundation::{HWND, LPARAM},
    System::Threading::GetCurrentProcessId,
    UI::{Controls::CBEM_GETEDITCONTROL, WindowsAndMessaging::*},
};

struct Fixture(PathBuf);

impl Drop for Fixture {
    fn drop(&mut self) {
        std::fs::remove_file(&self.0).expect("remove synthetic download");
    }
}

fn picker_window() -> Option<HWND> {
    unsafe extern "system" fn visit(hwnd: HWND, output: LPARAM) -> i32 {
        let mut class = [0; 32];
        // SAFETY: EnumWindows supplies the handle and the caller's
        // output pointer remains valid for the synchronous enumeration.
        unsafe {
            let mut owner = 0;
            GetWindowThreadProcessId(hwnd, &mut owner);
            let n = GetClassNameW(hwnd, class.as_mut_ptr(), class.len() as i32);
            if owner == GetCurrentProcessId()
                && class[..n as usize]
                    .iter()
                    .copied()
                    .eq("#32770".encode_utf16())
                && IsWindowVisible(hwnd) != 0
                && !GetDlgItem(hwnd, IDOK).is_null()
                && !GetDlgItem(hwnd, IDCANCEL).is_null()
            {
                *(output as *mut HWND) = hwnd;
                return 0;
            }
        }
        1
    }
    let mut found: HWND = std::ptr::null_mut();
    // SAFETY: visit only borrows found during enumeration.
    unsafe { EnumWindows(Some(visit), (&raw mut found) as LPARAM) };
    (!found.is_null()).then_some(found)
}

async fn choose(path: Option<&Path>) {
    let dialog = loop {
        if let Some(dialog) = picker_window() {
            break dialog;
        }
        tokio::time::sleep(Duration::from_millis(40)).await;
    };
    // SAFETY: the dialog belongs to our picker worker. SendMessageW consumes
    // the NUL-terminated path synchronously. WM_COMMAND carries no pointers.
    unsafe {
        let action = if let Some(path) = path {
            let text: Vec<u16> = path.as_os_str().encode_wide().chain([0]).collect();
            // Explorer uses the cmb13 filename combo, older dialogs use edt1.
            let combo = GetDlgItem(dialog, 0x047c);
            let edit = if combo.is_null() {
                GetDlgItem(dialog, 0x0480)
            } else {
                SendMessageW(combo, CBEM_GETEDITCONTROL, 0, 0) as HWND
            };
            if edit.is_null() {
                PostMessageW(dialog, WM_COMMAND, IDCANCEL as usize, 0);
                return;
            }
            SendMessageW(edit, WM_SETTEXT, 0, text.as_ptr() as LPARAM);
            let mut current = vec![0; text.len() + 1];
            GetWindowTextW(edit, current.as_mut_ptr(), current.len() as i32);
            if current[..text.len()] == text {
                IDOK
            } else {
                IDCANCEL
            }
        } else {
            IDCANCEL
        };
        assert_ne!(PostMessageW(dialog, WM_COMMAND, action as usize, 0), 0);
    }
}

#[test]
fn quitting_does_not_wait_for_an_open_dialog() {
    let (close, open) = std::sync::mpsc::channel::<()>();
    let (started, opened) = std::sync::mpsc::channel();
    let runtime = tokio::runtime::Builder::new_multi_thread().build().unwrap();
    runtime.spawn(detached(move || {
        started.send(()).unwrap();
        let _ = open.recv();
    }));
    opened.recv().unwrap();
    let (done, quit) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        drop(runtime);
        done.send(()).unwrap();
    });
    let result = quit.recv_timeout(Duration::from_secs(10));
    drop(close);
    result.expect("the runtime waited for the dialog");
}

#[test]
#[ignore = "opens real Windows dialogs and creates a temporary file in Downloads"]
fn windows_attachment_picker_selects_and_cancels() {
    let downloads = dirs::download_dir().expect("Windows Downloads folder");
    assert!(
        std::env::var_os("XDG_DOWNLOAD_DIR").is_none(),
        "run without a Downloads override"
    );
    let bytes = "Clarity test · attachment".as_bytes();
    let file = Fixture(save(Export::Attachment(FileKind::Text), bytes).unwrap());
    assert_eq!(file.0.parent(), Some(downloads.as_path()));
    let cwd = std::env::current_dir().unwrap();
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_time()
        .build()
        .unwrap();
    let result = runtime.block_on(async {
        tokio::time::timeout(Duration::from_secs(20), async {
            let (selected, ()) = tokio::join!(pick(false), choose(Some(&file.0)));
            let (cancelled, ()) = tokio::join!(pick(false), choose(None));
            (selected, cancelled)
        })
        .await
    });
    runtime.shutdown_background();
    let (selected, cancelled) = result.expect("picker did not respond");
    let path = selected.unwrap().expect("selection");
    assert_eq!(path, file.0);
    let Contents::File { bytes: read, .. } = read(&path).unwrap().contents else {
        panic!("a picture or a text")
    };
    assert_eq!(&*read, bytes);
    assert_eq!(cancelled, Ok(None));
    assert_eq!(std::env::current_dir().unwrap(), cwd);
}
