//! Interactive Windows smoke test. Address only the common dialog on our
//! dedicated picker thread. Never use global input, focus or the clipboard.
use super::{pick, read};
use crate::downloads::{Export, save};
use clarity_protocol::FileKind;
use std::{
    os::windows::ffi::OsStrExt,
    path::{Path, PathBuf},
    time::Duration,
};
use windows_sys::Win32::{
    Foundation::{HWND, LPARAM},
    System::Threading::GetCurrentThreadId,
    UI::{Controls::CBEM_GETEDITCONTROL, WindowsAndMessaging::*},
};

struct Fixture(PathBuf);

impl Drop for Fixture {
    fn drop(&mut self) {
        std::fs::remove_file(&self.0).expect("remove synthetic download");
    }
}

fn picker_window(thread: u32) -> Option<HWND> {
    unsafe extern "system" fn visit(hwnd: HWND, output: LPARAM) -> i32 {
        let mut class = [0; 32];
        // SAFETY: EnumThreadWindows supplies the handle and the caller's
        // output pointer remains valid for the synchronous enumeration.
        unsafe {
            let n = GetClassNameW(hwnd, class.as_mut_ptr(), class.len() as i32);
            if class[..n as usize]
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
    unsafe { EnumThreadWindows(thread, Some(visit), (&raw mut found) as LPARAM) };
    (!found.is_null()).then_some(found)
}

async fn choose(thread: u32, path: Option<&Path>) {
    let dialog = loop {
        if let Some(dialog) = picker_window(thread) {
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
    // Only one blocking worker can run pick(). Keep it alive for both dialogs.
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_time()
        .max_blocking_threads(1)
        .thread_keep_alive(Duration::from_secs(60))
        .build()
        .unwrap();
    let result = runtime.block_on(async {
        // SAFETY: GetCurrentThreadId has no preconditions.
        let worker = tokio::task::spawn_blocking(|| unsafe { GetCurrentThreadId() })
            .await
            .unwrap();
        tokio::time::timeout(Duration::from_secs(20), async {
            let (selected, ()) = tokio::join!(pick(), choose(worker, Some(&file.0)));
            let (cancelled, ()) = tokio::join!(pick(), choose(worker, None));
            (selected, cancelled)
        })
        .await
    });
    runtime.shutdown_background();
    let (selected, cancelled) = result.expect("picker did not respond");
    let path = selected.unwrap().expect("selection");
    assert_eq!(path, file.0);
    assert_eq!(&*read(&path).unwrap().bytes, bytes);
    assert_eq!(cancelled, Ok(None));
    assert_eq!(std::env::current_dir().unwrap(), cwd);
}
