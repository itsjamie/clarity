//! The window of the app: how large it opens, that it comes back where it was, and how large
//! everything in it is drawn.

use std::time::Duration;

use clarity_identity::WindowPlace;
use eframe::egui::{
    self, Align2, Area, Context, CornerRadius, Frame, Key, Margin, Modifiers, Order, Rect, Stroke,
    Vec2, pos2, vec2,
};

use crate::{
    theme::Palette,
    ui::{hear, plain, text},
};

/// What the pages need at least, or their parts would lie over each other.
const ROOM: Vec2 = vec2(940.0, 480.0);
/// The window gets no smaller, unless the display is.
pub const LEAST: Vec2 = vec2(940.0, 600.0);
const FIRST: Vec2 = vec2(1360.0, 872.0);
/// In percent, for the user to choose from.
pub const ZOOMS: [u16; 8] = [80, 90, 100, 110, 125, 150, 175, 200];

fn has_room(zoom: u16, window: Vec2) -> bool {
    let shown = window * 100.0 / f32::from(zoom);
    // What a display has is seldom a whole number.
    shown.x + 0.5 >= ROOM.x && shown.y + 0.5 >= ROOM.y
}

/// The largest of [`ZOOMS`] up to `chosen` that leaves the pages their room in a window of this
/// size.
fn fits(chosen: u16, window: Vec2) -> u16 {
    let fits = |zoom: &&u16| **zoom <= chosen && has_room(**zoom, window);
    *ZOOMS.iter().rev().find(fits).unwrap_or(&ZOOMS[0])
}

/// One step from what is shown now. None where it ends, or where the window has no room for it.
fn step(now: u16, up: bool, window: Vec2) -> Option<u16> {
    match up {
        true => ZOOMS.into_iter().find(|zoom| *zoom > now),
        false => ZOOMS.into_iter().rev().find(|zoom| *zoom < now),
    }
    .filter(|zoom| !up || has_room(*zoom, window))
}

/// What one display has for windows, in pixels: all of it but the taskbar.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Display {
    free: Rect,
    scale: f32,
}

/// In pixels of the display that it is on.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Opening {
    window: Rect,
    least: Vec2,
}

/// The window opens where it was. The first time, or when that display is gone, it opens in the
/// middle of the first one. All of it is on the display and above the taskbar.
fn opening(last: Option<WindowPlace>, displays: &[Display]) -> Option<Opening> {
    let corner = last.map(|last| pos2(last.left as f32, last.top as f32));
    // Where somebody would take hold of it.
    let held = |display: &&Display| {
        let middle = last.map_or(0, |last| last.width / 2) as f32;
        let at = corner.map(|corner| corner + vec2(middle, 16.0) * display.scale);
        at.is_some_and(|at| display.free.contains(at))
    };
    let known = displays.iter().find(held);
    let Display { free, scale } = *known.or(displays.first())?;
    let room = free.size() / scale;
    let least = LEAST.min(room);
    let size = match last {
        Some(last) => vec2(last.width as f32, last.height as f32),
        None => FIRST.min(room - vec2(64.0, 32.0)),
    };
    let size = (size.min(room).max(least) * scale).round();
    let corner = match corner.filter(|_| known.is_some()) {
        Some(corner) => corner.clamp(free.min, free.max - size),
        None => free.center() - size / 2.0,
    };
    Some(Opening {
        window: Rect::from_min_size(corner.round(), size),
        least: (least * scale).floor(),
    })
}

/// Without the taskbar.
#[cfg(windows)]
fn free(display: Rect) -> Rect {
    use windows_sys::Win32::{
        Foundation::POINT,
        Graphics::Gdi::{GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromPoint},
    };
    let middle = POINT {
        x: display.center().x as i32,
        y: display.center().y as i32,
    };
    // SAFETY: plain numbers.
    let mut info: MONITORINFO = unsafe { std::mem::zeroed() };
    info.cbSize = size_of::<MONITORINFO>() as u32;
    // SAFETY: asks for the nearest display, which there always is, and `info` says how large it is.
    let known = unsafe {
        GetMonitorInfoW(
            MonitorFromPoint(middle, MONITOR_DEFAULTTONEAREST),
            &mut info,
        )
    };
    let work = info.rcWork;
    match known {
        0 => display,
        _ => Rect::from_min_max(
            pos2(work.left as f32, work.top as f32),
            pos2(work.right as f32, work.bottom as f32),
        ),
    }
}

/// Nobody says how much a panel takes.
#[cfg(not(windows))]
fn free(display: Rect) -> Rect {
    display.shrink2(vec2(0.0, 40.0))
}

/// What is said for a moment after a key.
struct Told {
    words: String,
    until: f64,
}

/// Ready is terminal. MaximizeOnShow waits through hidden, minimized and
/// fullscreen frames until a visible ordinary frame consumes the request once.
#[derive(Default, Debug, PartialEq)]
enum Restore {
    #[default]
    Ready,
    MaximizeOnShow,
}

impl Restore {
    fn visible(&mut self) -> bool {
        std::mem::take(self) == Self::MaximizeOnShow
    }
}

#[derive(Default)]
pub struct MainWindow {
    /// It filled the display, and does so again once it can be seen.
    restore: Restore,
    /// What is saved.
    saved: Option<WindowPlace>,
    told: Option<Told>,
}

impl MainWindow {
    /// Before anybody sees the window. It stays `hidden` when it waits in the tray.
    pub fn open(cc: &eframe::CreationContext<'_>, last: Option<WindowPlace>, hidden: bool) -> Self {
        let mut main = Self {
            saved: last,
            ..Self::default()
        };
        let Some(window) = cc.winit_window() else {
            return main;
        };
        let first = window.primary_monitor();
        let rest = window.available_monitors();
        let displays = first.into_iter().chain(rest).map(|display| {
            let (at, size) = (display.position(), display.size());
            let size = vec2(size.width as f32, size.height as f32);
            Display {
                free: free(Rect::from_min_size(pos2(at.x as f32, at.y as f32), size)),
                scale: display.scale_factor() as f32,
            }
        });
        let Some(opening) = opening(last, &displays.collect::<Vec<_>>()) else {
            return main;
        };
        // Elsewhere it is up to the system where a window opens.
        let place = || {
            if cfg!(windows)
                && let Ok(mut corner) = window.outer_position()
            {
                (corner.x, corner.y) = (opening.window.left() as i32, opening.window.top() as i32);
                window.set_outer_position(corner);
            }
        };
        // On its display first, whose scale may be another one.
        place();
        let mut size = window.inner_size();
        (size.width, size.height) = (opening.least.x as u32, opening.least.y as u32);
        window.set_min_inner_size(Some(size));
        let wanted = opening.window.size();
        (size.width, size.height) = (wanted.x as u32, wanted.y as u32);
        // What it gets is in the next frame.
        let _ = window.request_inner_size(size);
        place();
        let fills = last.is_some_and(|last| last.maximized);
        if fills && !hidden {
            window.set_maximized(true);
        }
        if fills && hidden {
            main.restore = Restore::MaximizeOnShow;
        }
        main
    }

    /// Notes where the window is, for the next start.
    pub fn follow(&mut self, frame: &eframe::Frame, place: &mut Option<WindowPlace>) {
        let Some(window) = frame.winit_window() else {
            return;
        };
        if window.is_visible() == Some(false)
            || window.is_minimized() == Some(true)
            || window.fullscreen().is_some()
        {
            return;
        }
        if self.restore.visible() {
            window.set_maximized(true);
            return;
        }
        if window.is_maximized() {
            // Where it goes back to stays the same.
            if let Some(place) = place {
                place.maximized = true;
            }
            return;
        }
        let corner = window.outer_position().ok();
        let size = window.inner_size().to_logical::<f64>(window.scale_factor());
        *place = Some(WindowPlace {
            left: corner.map_or(0, |corner| corner.x),
            top: corner.map_or(0, |corner| corner.y),
            width: size.width.round() as u32,
            height: size.height.round() as u32,
            maximized: false,
        });
    }

    /// Whether the window is somewhere else than what is saved says. It is asked before saving.
    pub fn moved(&mut self, place: Option<WindowPlace>) -> bool {
        std::mem::replace(&mut self.saved, place) != place
    }

    /// Ctrl and +, − or 0, as in a browser. Returns whether the choice changed.
    pub fn keys(&mut self, ctx: &Context, chosen: &mut u16) -> bool {
        let pressed = |keys: &[Key]| {
            let pressed = |key: &Key| ctx.input_mut(|i| i.consume_key(Modifiers::COMMAND, *key));
            keys.iter().any(pressed)
        };
        let (window, now) = (size(ctx), shown(ctx));
        let next = if pressed(&[Key::Num0]) {
            Some(100)
        } else if pressed(&[Key::Plus, Key::Equals]) {
            step(now, true, window)
        } else if pressed(&[Key::Minus]) {
            step(now, false, window)
        } else {
            return false;
        };
        let words = match next.map(|choice| fits(choice, window)) {
            Some(zoom) => format!("{zoom}%"),
            None if now == ZOOMS[0] => format!("{now}% is the smallest"),
            None if now == ZOOMS[ZOOMS.len() - 1] => format!("{now}% is the largest"),
            None => format!("{now}% is the most for this window"),
        };
        let until = ctx.input(|input| input.time) + 1.5;
        self.told = Some(Told { words, until });
        let next = next.unwrap_or(*chosen);
        std::mem::replace(chosen, next) != next
    }

    /// Says how large everything is now, after a key changed it.
    pub fn show(&mut self, ctx: &Context, pal: &Palette) {
        let now = ctx.input(|input| input.time);
        self.told = self.told.take().filter(|told| told.until > now);
        let Some(told) = &self.told else {
            return;
        };
        let frame = Frame::NONE
            .fill(pal.raised)
            .stroke(Stroke::new(1.0, pal.border_strong))
            .corner_radius(CornerRadius::same(8))
            .inner_margin(Margin::symmetric(14, 8));
        Area::new(egui::Id::new("zoom"))
            .order(Order::Tooltip)
            .anchor(Align2::CENTER_TOP, vec2(0.0, 56.0))
            .interactable(false)
            .show(ctx, |ui| {
                frame.show(ui, |ui| {
                    ui.add(plain(text(&told.words, 13.5, pal.text_bright)));
                });
                hear(ui, &told.words, &told.words);
            });
        ctx.request_repaint_after(Duration::from_secs_f64(told.until - now));
    }
}

/// Draws everything as large as the user wants it, as far as the window has room for that.
pub fn zoom(ctx: &Context, chosen: u16) {
    let window = size(ctx);
    // A minimized one has no size.
    if window.min_elem() >= 1.0 {
        let zoom = f32::from(fits(chosen, window)) / 100.0;
        if (zoom - ctx.zoom_factor()).abs() > 0.001 {
            ctx.set_zoom_factor(zoom);
        }
    }
}

/// Without the zoom.
fn size(ctx: &Context) -> Vec2 {
    ctx.viewport_rect().size() * ctx.zoom_factor()
}

/// In percent.
pub fn shown(ctx: &Context) -> u16 {
    (ctx.zoom_factor() * 100.0).round() as u16
}

#[cfg(test)]
mod tests {
    use super::*;
    use eframe::egui::Pos2;

    /// With a taskbar of 48 points at the bottom.
    #[test]
    fn showing_a_restored_tray_window_maximizes_only_once() {
        let mut restore = Restore::MaximizeOnShow;
        assert!(restore.visible());
        assert!(!restore.visible());
        assert!(!Restore::default().visible());
    }

    fn display(left: f32, width: f32, height: f32, scale: f32) -> Display {
        let size = vec2(width, height - 48.0 * scale);
        Display {
            free: Rect::from_min_size(pos2(left, 0.0), size),
            scale,
        }
    }

    fn place(left: i32, top: i32, width: u32, height: u32) -> WindowPlace {
        WindowPlace {
            left,
            top,
            width,
            height,
            maximized: false,
        }
    }

    /// Those that many people have.
    const DISPLAYS: [(f32, f32, f32); 9] = [
        (1366.0, 768.0, 1.0),
        (1366.0, 768.0, 1.25),
        (1366.0, 768.0, 1.5),
        (1920.0, 1080.0, 1.0),
        (1920.0, 1080.0, 1.25),
        (1920.0, 1080.0, 1.5),
        (2560.0, 1440.0, 1.0),
        (2880.0, 1800.0, 2.0),
        (3840.0, 2160.0, 1.5),
    ];

    #[test]
    fn the_first_window_is_all_on_the_display_and_above_the_taskbar() {
        for (width, height, scale) in DISPLAYS {
            let display = display(0.0, width, height, scale);
            let Opening { window, least } = opening(None, &[display]).unwrap();
            let what = format!("{width} x {height} at {scale}: {window:?}");
            assert!(display.free.contains_rect(window), "{what}");
            assert!(least.x <= window.width() && least.y <= window.height());
            let middle = (window.center() - display.free.center()).abs();
            assert!(middle.max_elem() <= 1.0, "{what}");
            // Everything in it has its room, and only where it must be is it drawn smaller.
            let points = window.size() / scale;
            let zoom = fits(100, points);
            assert!(has_room(zoom, points), "{what}");
            assert_eq!(zoom, if width / scale < 940.0 { 90 } else { 100 }, "{what}");
        }
        let large = opening(None, &[display(0.0, 3840.0, 2160.0, 1.5)]).unwrap();
        assert_eq!(large.window.size(), FIRST * 1.5);
        assert_eq!(opening(None, &[]), None);
    }

    #[test]
    fn a_window_comes_back_where_it_was() {
        let displays = [
            display(0.0, 1920.0, 1080.0, 1.0),
            display(1920.0, 3840.0, 2160.0, 1.5),
        ];
        for (last, corner, size) in [
            // On either display, in the pixels of that one.
            (place(100, 60, 1200, 700), (100.0, 60.0), (1200.0, 700.0)),
            (place(2400, 90, 1200, 700), (2400.0, 90.0), (1800.0, 1050.0)),
            // It hung over an edge, or had been larger than this display is now.
            (place(1200, 600, 1200, 700), (720.0, 332.0), (1200.0, 700.0)),
            (place(-900, 10, 2500, 1300), (0.0, 0.0), (1920.0, 1032.0)),
        ] {
            let Opening { window, .. } = opening(Some(last), &displays).unwrap();
            assert_eq!(window.min, Pos2::from(corner), "{last:?}");
            assert_eq!(window.size(), Vec2::from(size), "{last:?}");
        }
        // The second display is gone.
        let last = place(2400, 90, 1200, 700);
        let Opening { window, .. } = opening(Some(last), &displays[..1]).unwrap();
        assert_eq!(window.size(), vec2(1200.0, 700.0));
        assert_eq!(window.center(), displays[0].free.center());
    }

    #[test]
    fn whatever_is_chosen_the_pages_have_their_room() {
        for (width, height) in [
            (940, 600),
            (1280, 800),
            (1360, 872),
            (1920, 1032),
            (2560, 1392),
        ] {
            let window = vec2(width as f32, height as f32);
            for chosen in [1, 80, 100, 125, 150, 200, 900] {
                let zoom = fits(chosen, window);
                assert!(has_room(zoom, window), "{chosen} in {window:?}");
                assert!(zoom <= chosen.max(80));
            }
        }
        let shown = |width, height| fits(200, vec2(width, height));
        assert_eq!(shown(1920.0, 1032.0), 200);
        assert_eq!(shown(1280.0, 800.0), 125);
        assert_eq!(shown(940.0, 600.0), 100);
    }

    #[test]
    fn a_step_goes_to_the_next_size_that_fits() {
        let window = vec2(1440.0, 900.0);
        assert_eq!(step(100, true, window), Some(110));
        assert_eq!(step(125, true, window), Some(150));
        assert_eq!(step(150, true, window), None, "there is no room for it");
        assert_eq!(step(200, true, vec2(9000.0, 9000.0)), None);
        assert_eq!(step(110, false, window), Some(100));
        assert_eq!(step(80, false, window), None);
    }
}
