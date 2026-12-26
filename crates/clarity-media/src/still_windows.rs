//! What a display or a window looks like at the moment, small, for a list to
//! choose from. Each picture is made once, with GDI, and nothing stays open.
use super::{CaptureTarget, from_bits, monitor_info};
use crate::{VideoFrame, broadcast::fit_within_capture_ceiling};
use std::ptr::null_mut;
use windows_sys::Win32::{
    Foundation::{HWND, RECT},
    Graphics::Gdi::{
        BI_RGB, BITMAPINFO, BITMAPINFOHEADER, CreateCompatibleDC, CreateDIBSection, DIB_RGB_COLORS,
        DeleteDC, DeleteObject, GdiFlush, GetDC, HALFTONE, HBITMAP, HDC, HGDIOBJ,
        MONITOR_DEFAULTTONEAREST, MonitorFromWindow, ReleaseDC, SRCCOPY, SelectObject,
        SetBrushOrgEx, SetStretchBltMode, StretchBlt,
    },
    Storage::Xps::{PW_CLIENTONLY, PrintWindow},
    UI::{
        HiDpi::{GetDpiForMonitor, GetDpiForWindow, MDT_EFFECTIVE_DPI},
        WindowsAndMessaging::{GetClientRect, IsHungAppWindow, IsIconic, PW_RENDERFULLCONTENT},
    },
};

type Size = (i32, i32);

impl CaptureTarget {
    /// How it looks now, in at most this size and in its own shape. None when
    /// there is nothing to see: it is gone or minimized, its app does not
    /// answer, or it keeps others from copying it, which leaves one color.
    ///
    /// The app of a window draws it and can take its time, so ask where
    /// nobody waits.
    pub fn still(self, width: u32, height: u32) -> Option<VideoFrame> {
        let most = (i64::from(width), i64::from(height));
        let small = |(width, height)| Canvas::new(fit_within_capture_ceiling(width, height, most));
        match self {
            Self::Display(monitor) => {
                let bounds = monitor_info(from_bits(monitor))?.monitorInfo.rcMonitor;
                let canvas = small(size_of_rect(&bounds)?)?;
                // SAFETY: the context of the whole desktop, released below.
                unsafe {
                    let desktop = GetDC(null_mut());
                    let drawn = canvas.draw(desktop, &bounds);
                    ReleaseDC(null_mut(), desktop);
                    drawn.then(|| canvas.frame())?
                }
            }
            Self::Window(window) => {
                let window = from_bits(window);
                let whole = print(window)?;
                let bounds = RECT {
                    right: whole.size.0,
                    bottom: whole.size.1,
                    ..Default::default()
                };
                let canvas = small(whole.size)?;
                canvas
                    .draw(whole.context, &bounds)
                    .then(|| canvas.frame())?
            }
        }
    }
}

/// The content of a window without its frame, also when others cover it.
fn print(window: HWND) -> Option<Canvas> {
    let mut client = RECT::default();
    // SAFETY: queries on a handle that may be stale, which makes them fail,
    // and a call that draws into a bitmap of ours.
    unsafe {
        if IsIconic(window) != 0 || IsHungAppWindow(window) != 0 {
            return None;
        }
        if GetClientRect(window, &mut client) == 0 {
            return None;
        }
        let canvas = Canvas::new(drawn_size(window, size_of_rect(&client)?))?;
        let how = PW_CLIENTONLY | PW_RENDERFULLCONTENT;
        (PrintWindow(window, canvas.context, how) != 0).then_some(canvas)
    }
}

/// An app that does not know about large displays draws less than it shows,
/// and Windows enlarges that.
fn drawn_size(window: HWND, (width, height): Size) -> Size {
    // SAFETY: queries on handles, writing two numbers of ours.
    let (drawn, shown) = unsafe {
        let (mut x, mut y) = (0, 0);
        let monitor = MonitorFromWindow(window, MONITOR_DEFAULTTONEAREST);
        GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut x, &mut y);
        (GetDpiForWindow(window), x)
    };
    if drawn == 0 || drawn >= shown {
        return (width, height);
    }
    let scaled = |side: i32| (i64::from(side) * i64::from(drawn) / i64::from(shown)) as i32;
    (scaled(width).max(1), scaled(height).max(1))
}

/// None for what nobody could see, and for what would need absurd memory.
fn size_of_rect(rect: &RECT) -> Option<Size> {
    let size = (rect.right - rect.left, rect.bottom - rect.top);
    let sane = 1..=16_384;
    (sane.contains(&size.0) && sane.contains(&size.1)).then_some(size)
}

/// A picture in memory that Windows can draw into.
struct Canvas {
    context: HDC,
    bitmap: HBITMAP,
    before: HGDIOBJ,
    pixels: *const u8,
    size: Size,
}

impl Canvas {
    fn new((width, height): Size) -> Option<Self> {
        let info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: width,
                // Negative for the first line on top.
                biHeight: -height,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut pixels = null_mut();
        // SAFETY: `info` describes the bitmap, whose memory lives as long as
        // the bitmap does. Whatever was made is freed when the next step fails.
        unsafe {
            let context = CreateCompatibleDC(null_mut());
            if context.is_null() {
                return None;
            }
            let bitmap =
                CreateDIBSection(context, &info, DIB_RGB_COLORS, &mut pixels, null_mut(), 0);
            if bitmap.is_null() || pixels.is_null() {
                DeleteDC(context);
                return None;
            }
            Some(Self {
                context,
                bitmap,
                before: SelectObject(context, bitmap),
                pixels: pixels.cast(),
                size: (width, height),
            })
        }
    }

    /// Fills it with this part of another picture.
    fn draw(&self, from: HDC, part: &RECT) -> bool {
        let (width, height) = self.size;
        // SAFETY: calls on two contexts, which fail when either is not one.
        unsafe {
            SetStretchBltMode(self.context, HALFTONE);
            SetBrushOrgEx(self.context, 0, 0, null_mut());
            StretchBlt(
                self.context,
                0,
                0,
                width,
                height,
                from,
                part.left,
                part.top,
                part.right - part.left,
                part.bottom - part.top,
                SRCCOPY,
            ) != 0
        }
    }

    /// None when all of it has the same color.
    fn frame(&self) -> Option<VideoFrame> {
        let (width, height) = (self.size.0 as u32, self.size.1 as u32);
        let length = width as usize * height as usize * 4;
        // SAFETY: a bitmap of this size with four bytes for each pixel, which
        // Windows is done with after the flush.
        let pixels = unsafe {
            GdiFlush();
            std::slice::from_raw_parts(self.pixels, length)
        };
        let (pixels, _) = pixels.as_chunks::<4>();
        let color = |&[blue, green, red, _]: &[u8; 4]| [red, green, blue, 255];
        let first = color(pixels.first()?);
        if pixels.iter().all(|pixel| color(pixel) == first) {
            return None;
        }
        Some(VideoFrame {
            width,
            height,
            data: pixels.iter().flat_map(color).collect::<Vec<_>>().into(),
        })
    }
}

impl Drop for Canvas {
    fn drop(&mut self) {
        // SAFETY: made in `new`, and nobody else has them.
        unsafe {
            SelectObject(self.context, self.before);
            DeleteObject(self.bitmap);
            DeleteDC(self.context);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::capture::to_bits;
    use windows_sys::Win32::{
        Foundation::{LPARAM, LRESULT, WPARAM},
        Graphics::{
            Dwm::DwmFlush,
            Gdi::{BeginPaint, CreateSolidBrush, EndPaint, FillRect, PAINTSTRUCT, UpdateWindow},
        },
        UI::{
            HiDpi::{
                DPI_AWARENESS_CONTEXT, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
                DPI_AWARENESS_CONTEXT_UNAWARE, SetThreadDpiAwarenessContext,
            },
            WindowsAndMessaging::{
                CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, MSG, PM_REMOVE,
                PeekMessageW, RegisterClassW, SW_SHOWMINNOACTIVE, SW_SHOWNOACTIVATE, ShowWindow,
                WM_PAINT, WNDCLASSW, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_POPUP,
            },
        },
    };
    use windows_sys::core::w;

    const RED: [u8; 4] = [255, 0, 0, 255];
    const BLUE: [u8; 4] = [0, 0, 255, 255];

    /// The left half red and the right half blue.
    fn fill(context: HDC, client: &RECT) {
        let middle = client.right / 2;
        // SAFETY: draws with brushes of its own.
        unsafe {
            for (color, left, right) in [(0x00_00FF, 0, middle), (0xFF_0000, middle, client.right)]
            {
                let brush = CreateSolidBrush(color);
                let part = RECT {
                    left,
                    right,
                    ..*client
                };
                FillRect(context, &part, brush);
                DeleteObject(brush);
            }
        }
    }

    unsafe extern "system" fn paints(
        window: HWND,
        message: u32,
        word: WPARAM,
        long: LPARAM,
    ) -> LRESULT {
        // SAFETY: the messages of a window of ours, on its own thread.
        unsafe {
            if message != WM_PAINT {
                return DefWindowProcW(window, message, word, long);
            }
            let mut paint = PAINTSTRUCT::default();
            let mut client = RECT::default();
            let context = BeginPaint(window, &mut paint);
            GetClientRect(window, &mut client);
            fill(context, &client);
            EndPaint(window, &paint);
            0
        }
    }

    /// Lets the window draw, and Windows show it.
    fn settle() {
        // SAFETY: only the messages of this thread.
        unsafe {
            let mut message = MSG::default();
            while PeekMessageW(&mut message, null_mut(), 0, 0, PM_REMOVE) != 0 {
                DispatchMessageW(&message);
            }
            DwmFlush();
        }
    }

    /// A window of ours for a moment, beside every display and without the
    /// focus. `made_for` is what it knows about large displays.
    fn with_window(made_for: DPI_AWARENESS_CONTEXT, show: i32, look: impl FnOnce(CaptureTarget)) {
        // SAFETY: a class and a window of this thread, destroyed below.
        unsafe {
            let class = WNDCLASSW {
                lpfnWndProc: Some(paints),
                lpszClassName: w!("ClarityStillTest"),
                ..Default::default()
            };
            RegisterClassW(&class);
            let before = SetThreadDpiAwarenessContext(made_for);
            let window = CreateWindowExW(
                WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW,
                class.lpszClassName,
                w!("Still"),
                WS_POPUP,
                -20_000,
                -20_000,
                400,
                200,
                null_mut(),
                null_mut(),
                null_mut(),
                std::ptr::null(),
            );
            assert!(!window.is_null());
            ShowWindow(window, show);
            UpdateWindow(window);
            settle();
            SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
            look(CaptureTarget::Window(to_bits(window)));
            SetThreadDpiAwarenessContext(before);
            DestroyWindow(window);
        }
    }

    fn pixel(frame: &VideoFrame, x: u32, y: u32) -> [u8; 4] {
        let at = ((y * frame.width + x) * 4) as usize;
        frame.data[at..at + 4].try_into().unwrap()
    }

    /// Also from the last column to the last row, so nothing was cut off.
    fn is_red_and_blue(frame: &VideoFrame) {
        let (width, height) = (frame.width, frame.height);
        for y in [1, height / 2, height - 2] {
            assert_eq!(pixel(frame, 1, y), RED);
            assert_eq!(pixel(frame, width / 2 - 3, y), RED);
            assert_eq!(pixel(frame, width / 2 + 3, y), BLUE);
            assert_eq!(pixel(frame, width - 2, y), BLUE);
        }
    }

    #[test]
    fn a_window_is_seen_small_in_its_own_shape_and_without_being_in_front() {
        for made_for in [
            DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
            DPI_AWARENESS_CONTEXT_UNAWARE,
        ] {
            with_window(made_for, SW_SHOWNOACTIVATE, |window| {
                // A new window is empty until Windows has shown it once.
                let looks = std::iter::repeat_with(|| {
                    settle();
                    window.still(200, 200)
                });
                let frame = looks.take(100).flatten().next().expect("a picture");
                assert_eq!((frame.width, frame.height), (200, 100));
                is_red_and_blue(&frame);
            });
        }
    }

    #[test]
    fn nothing_is_shown_for_a_window_that_is_minimized_or_gone() {
        let mut gone = None;
        with_window(
            DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
            SW_SHOWMINNOACTIVE,
            |window| {
                assert!(window.still(200, 200).is_none());
                gone = Some(window);
            },
        );
        assert!(gone.unwrap().still(200, 200).is_none());
        assert!(CaptureTarget::Display(0).still(200, 200).is_none());
    }

    #[test]
    fn a_part_of_a_larger_picture_is_drawn_small_and_one_color_is_no_picture() {
        let whole = Canvas::new((800, 400)).unwrap();
        fill(
            whole.context,
            &RECT {
                right: 800,
                bottom: 400,
                ..Default::default()
            },
        );
        let small = Canvas::new((100, 50)).unwrap();
        let part = |left, right| RECT {
            left,
            right,
            top: 0,
            bottom: 400,
        };
        assert!(small.draw(whole.context, &part(0, 800)));
        is_red_and_blue(&small.frame().unwrap());
        assert!(small.draw(whole.context, &part(400, 800)));
        assert!(small.frame().is_none());
    }
}
