//! Stills of videos that Clarity does not play, made by Windows.
#![allow(unsafe_code)]

use crate::VideoFrame;
use std::{
    path::{self, Path},
    sync::mpsc,
    thread,
    time::Duration,
};
use windows::{
    Win32::{
        Foundation::SIZE,
        Graphics::Gdi::{
            BI_RGB, BITMAP, BITMAPINFO, BITMAPINFOHEADER, DIB_RGB_COLORS, DeleteObject, GetDC,
            GetDIBits, GetObjectW, HBITMAP, ReleaseDC,
        },
        System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx, CoUninitialize},
        UI::Shell::{IShellItemImageFactory, SHCreateItemFromParsingName, SIIGBF_THUMBNAILONLY},
    },
    core::HSTRING,
};

/// Nobody wants to wait longer for a still.
const LIMIT: Duration = Duration::from_secs(5);

/// The picture that Explorer shows for a file, with no side longer than this. None if Windows
/// cannot decode it either.
///
/// Whatever program takes care of such files makes it, and that one can hang. So it is asked
/// from a thread of its own, which is left behind then.
pub(super) fn still(path: &Path, longest: u32) -> Option<VideoFrame> {
    let path = HSTRING::from(path::absolute(path).ok()?.as_os_str());
    let (tell, told) = mpsc::channel();
    let ask = move || drop(tell.send(ask(&path, longest as i32)));
    let thread = thread::Builder::new().name("clip-thumbnail".into());
    thread.spawn(ask).ok()?;
    told.recv_timeout(LIMIT).ok()?
}

fn ask(path: &HSTRING, longest: i32) -> Option<VideoFrame> {
    // SAFETY: COM stays there until everything that came from it is released.
    unsafe {
        CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok().ok()?;
        let still = thumbnail(path, longest);
        CoUninitialize();
        still
    }
}

/// # Safety
///
/// COM must be there for this thread.
unsafe fn thumbnail(path: &HSTRING, longest: i32) -> Option<VideoFrame> {
    let size = SIZE {
        cx: longest,
        cy: longest,
    };
    // SAFETY: a null-terminated path, and a bitmap that belongs to us from then on.
    unsafe {
        let item: IShellItemImageFactory = SHCreateItemFromParsingName(path, None).ok()?;
        let bitmap = item.GetImage(size, SIIGBF_THUMBNAILONLY).ok()?;
        let still = pixels(bitmap);
        let _ = DeleteObject(bitmap.into());
        still
    }
}

fn pixels(bitmap: HBITMAP) -> Option<VideoFrame> {
    let mut about = BITMAP::default();
    let length = size_of::<BITMAP>() as i32;
    // SAFETY: it writes no more than this length.
    if unsafe { GetObjectW(bitmap.into(), length, Some((&raw mut about).cast())) } != length {
        return None;
    }
    let (width, height) = (about.bmWidth, about.bmHeight);
    let sane = 1..=4_096;
    if !sane.contains(&width) || !sane.contains(&height) {
        return None;
    }
    let mut info = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: width,
            // Negative for the first line on top.
            biHeight: -height,
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB.0,
            ..Default::default()
        },
        ..Default::default()
    };
    let mut data = vec![0; width as usize * height as usize * 4];
    // SAFETY: `data` has room for what `info` describes, and the context is released.
    let lines = unsafe {
        let screen = GetDC(None);
        let into = Some(data.as_mut_ptr().cast());
        let lines = GetDIBits(
            screen,
            bitmap,
            0,
            height as u32,
            into,
            &mut info,
            DIB_RGB_COLORS,
        );
        ReleaseDC(None, screen);
        lines
    };
    for pixel in data.as_chunks_mut::<4>().0 {
        let [blue, green, red, _] = *pixel;
        *pixel = [red, green, blue, 255];
    }
    (lines == height).then(|| VideoFrame {
        width: width as u32,
        height: height as u32,
        data: data.into(),
    })
}
