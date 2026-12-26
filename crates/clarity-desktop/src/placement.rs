//! Where a shared screen is shown, the same in a call and in a room.

use std::{fmt::Debug, hash::Hash};

#[cfg(any(windows, test))]
use egui::ViewportCommand;
use egui::{Align2, Context, Key, Ui, Vec2, ViewportBuilder, ViewportId, WindowLevel, vec2};

/// Where a shared screen is shown.
///
/// ```text
/// Stage            --theatre-->                Theatre, in a room only
/// Stage | Theatre  --full screen-->            Full
/// Theatre | Full   --theatre | back-->         Stage
/// Full             --full screen again-->      Stage
/// any but Window   --pop out-->                Window, in the shape of the picture
/// any but Window   --picture in picture-->     Window, compact and initially on top
/// Window           --full screen | on top-->   Window, changed
/// Window           --back | its window closed--> Stage
/// ```
///
/// - Every screen starts on the stage. A pause keeps the place. The end of the screen and a
///   replacement drop it, so a late close cannot move the next screen. So does a lost connection in
///   a call, where every screen is announced again. A room only waits for its presenter.
/// - At most one has the app's window to itself. The next one takes its place, and leaving the page
///   ends it.
/// - No terminal state.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Placement {
    /// On its page, with everything around it.
    #[default]
    Stage,
    /// Alone in the app's window.
    Theatre,
    /// The same, and that window fills the display.
    Full,
    /// In a window of its own.
    Window(Window),
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Move {
    Theatre,
    FullScreen,
    PopOut {
        /// Of the picture, width by height.
        ratio: f32,
    },
    PictureInPicture {
        ratio: f32,
        corner: Align2,
    },
    Back,
    KeepOnTop,
}

impl Placement {
    pub fn after(self, step: Move) -> Self {
        match (self, step) {
            (Self::Stage, Move::Theatre) => Self::Theatre,
            (Self::Stage | Self::Theatre, Move::FullScreen) => Self::Full,
            (Self::Theatre | Self::Full, Move::Theatre)
            | (Self::Full, Move::FullScreen)
            | (Self::Theatre | Self::Full | Self::Window(_), Move::Back) => Self::Stage,
            (Self::Stage | Self::Theatre | Self::Full, Move::PopOut { ratio }) => {
                Self::Window(Window::new(ratio))
            }
            (
                Self::Stage | Self::Theatre | Self::Full,
                Move::PictureInPicture { ratio, corner },
            ) => Self::Window(Window::compact(ratio, corner)),
            (Self::Window(window), Move::FullScreen) => Self::Window(Window {
                full: !window.full,
                ..window
            }),
            (Self::Window(window), Move::KeepOnTop) => Self::Window(Window {
                on_top: !window.on_top,
                ..window
            }),
            (
                place,
                Move::Theatre
                | Move::PopOut { .. }
                | Move::PictureInPicture { .. }
                | Move::Back
                | Move::KeepOnTop,
            ) => place,
        }
    }

    /// It has the app's window to itself.
    pub fn alone(self) -> bool {
        matches!(self, Self::Theatre | Self::Full)
    }

    /// It fills the display, in whichever window.
    pub fn full(self) -> bool {
        match self {
            Self::Stage | Self::Theatre => false,
            Self::Full => true,
            Self::Window(window) => window.full,
        }
    }

    /// A window that somebody has just opened.
    #[cfg(any(test, debug_assertions))]
    pub fn own_window() -> Self {
        Self::Window(Window::new(16.0 / 9.0))
    }
}

/// The window of one shared screen.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Window {
    /// How large it opened. Later the user decides.
    size: Vec2,
    /// A compact window starts in this corner, then follows the user.
    pub corner: Option<Align2>,
    /// It fills the display.
    pub full: bool,
    /// It stays above all other windows.
    pub on_top: bool,
}

impl Window {
    /// Room for the controls.
    const LEAST: Vec2 = vec2(400.0, 225.0);

    /// The area of 960 by 540 in the shape of the picture, so nothing around it is black. Very
    /// flat or tall ones have to fit on a small display.
    fn new(ratio: f32) -> Self {
        let height = (960.0 * 540.0 / ratio).sqrt();
        let height = height.min(800.0).min(1200.0 / ratio);
        Self {
            size: vec2(height * ratio, height).round().max(Self::LEAST),
            corner: None,
            full: false,
            on_top: false,
        }
    }

    fn compact(ratio: f32, corner: Align2) -> Self {
        let height = (Self::LEAST.x / ratio).clamp(Self::LEAST.y, 260.0);
        Self {
            size: vec2(Self::LEAST.x, height.round()),
            corner: Some(corner),
            full: false,
            on_top: true,
        }
    }

    /// Draws it, and returns whether somebody closed it, too. `id` belongs to the screen, so that
    /// the next one opens a window of its own.
    pub fn show<R>(
        self,
        ctx: &Context,
        id: impl Hash + Debug,
        title: String,
        mut add: impl FnMut(&mut Ui) -> R,
    ) -> (R, bool) {
        let mut builder = ViewportBuilder::default()
            .with_title(title)
            .with_resizable(true)
            .with_inner_size(self.size)
            .with_min_inner_size(if self.corner.is_some() {
                vec2(300.0, 169.0)
            } else {
                Self::LEAST
            })
            .with_fullscreen(self.full)
            .with_window_level(match self.on_top {
                true => WindowLevel::AlwaysOnTop,
                false => WindowLevel::Normal,
            });
        let id = ViewportId::from_hash_of(id);
        if let Some(corner) = self.corner
            && let Some(parent) = ctx.input(|input| {
                (!input.raw.viewports.contains_key(&id))
                    .then_some(input.viewport().inner_rect)
                    .flatten()
            })
        {
            // Only set the opening position. Moving the call or closing a
            // sibling must never pull a window back from another monitor.
            let outer = self.size + vec2(16.0, 40.0);
            let start = corner.align_size_within_rect(outer, parent.shrink(8.0));
            builder = builder.with_position(start.min);
        }
        ctx.show_viewport_immediate(id, builder, |ui, _| {
            let shown = add(ui);
            let closed = ui.input(|input| input.viewport().close_requested());
            (shown, closed)
        })
    }

    /// Whether a key fills the display or gives it back: F11, or Esc while it does. Ask after the
    /// menus in the window, which take Esc first.
    pub fn full_screen_key(self, ui: &Ui) -> bool {
        ui.input(|input| {
            input.key_pressed(Key::F11) || (self.full && input.key_pressed(Key::Escape))
        })
    }
}

/// Draws a window of a screen again that came back while the app itself stays minimized. `eframe`
/// looks at such a window only while it draws the app, and it draws a minimized app only for a
/// window that it takes for open. So nobody else would notice.
#[cfg(any(windows, test))]
pub fn wake_restored(ctx: &Context, is_open: impl Fn(&str) -> bool) {
    let windows = ctx.input(|input| {
        let title = |window: &egui::ViewportInfo| window.title.clone().unwrap_or_default();
        let titles: Vec<_> = input.raw.viewports.values().map(title).collect();
        let away = input.raw.viewports.iter().filter(|(id, window)| {
            // The title tells which one it is, unless two people have the same name.
            let twins = titles.iter().filter(|other| **other == title(window));
            **id != ViewportId::ROOT && window.minimized == Some(true) && twins.count() == 1
        });
        away.map(|(id, window)| (*id, title(window)))
            .collect::<Vec<_>>()
    });
    for (id, title) in windows {
        if is_open(&title) {
            ctx.send_viewport_cmd_to(id, ViewportCommand::Minimized(false));
            ctx.request_repaint();
        }
    }
}

/// Whether this app has a window with this title that is not minimized.
#[cfg(windows)]
pub fn is_open(title: &str) -> bool {
    use std::ptr::{null, null_mut};
    use windows_sys::Win32::{
        System::Threading::GetCurrentThreadId,
        UI::WindowsAndMessaging::{FindWindowExW, GetWindowThreadProcessId, IsIconic},
    };
    let title: Vec<u16> = title.encode_utf16().chain([0]).collect();
    let mut window = null_mut();
    loop {
        // SAFETY: the title ends with a zero, and a handle may be stale in all of these.
        unsafe {
            window = FindWindowExW(null_mut(), window, null(), title.as_ptr());
            if window.is_null() {
                return false;
            }
            let ours = GetWindowThreadProcessId(window, null_mut()) == GetCurrentThreadId();
            if ours && IsIconic(window) == 0 {
                return true;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_window_that_comes_back_before_the_app_is_drawn_again() {
        let own = ViewportId::from_hash_of("own");
        let woken = |title: &str, minimized: bool, other: &str, open: bool| {
            let ctx = Context::default();
            let mut input = egui::RawInput::default();
            for (id, title, minimized) in [
                (ViewportId::ROOT, crate::APP, true),
                (own, title, minimized),
                (ViewportId::from_hash_of("other"), other, false),
            ] {
                let window = input.viewports.entry(id).or_default();
                window.title = Some(title.into());
                window.minimized = Some(minimized);
            }
            // A new context asks for two frames by itself.
            for _ in 0..2 {
                let _ = ctx.run_logic(&input, |_| ());
            }
            assert!(!ctx.has_requested_repaint());
            let output = ctx.run_logic(&input, |ctx| wake_restored(ctx, |_| open));
            let commands: Vec<_> = output.viewport_commands.into_iter().collect();
            let woken = !commands.is_empty();
            if woken {
                assert_eq!(commands, [(own, vec![ViewportCommand::Minimized(false)])]);
            }
            assert_eq!(ctx.has_requested_repaint(), woken, "the app itself");
            woken
        };
        assert!(woken("Mara's screen", true, "Dan's screen", true));
        assert!(!woken("Mara's screen", true, "Dan's screen", false));
        assert!(!woken("Mara's screen", false, "Dan's screen", true));
        // Nobody knows which one it is, and one that is minimized must stay so.
        assert!(!woken("Mara's screen", true, "Mara's screen", true));
    }

    #[test]
    fn every_way_to_move_a_screen_leads_to_its_place() {
        use Placement::{Full, Stage, Theatre};
        let ratio = 16.0 / 9.0;
        let window = Window::new(ratio);
        let own = Placement::Window(window);
        let changed = |full, on_top| {
            Placement::Window(Window {
                full,
                on_top,
                ..window
            })
        };
        let both = changed(true, true);
        let corner = Align2::RIGHT_BOTTOM;
        let pip = Move::PictureInPicture { ratio, corner };
        let small = Placement::Window(Window::compact(ratio, corner));
        for (from, step, to) in [
            (Stage, Move::Theatre, Theatre),
            (Theatre, Move::Theatre, Stage),
            (Full, Move::Theatre, Stage),
            (own, Move::Theatre, own),
            (Stage, Move::FullScreen, Full),
            (Theatre, Move::FullScreen, Full),
            (Full, Move::FullScreen, Stage),
            (own, Move::FullScreen, changed(true, false)),
            (both, Move::FullScreen, changed(false, true)),
            (Stage, Move::PopOut { ratio }, own),
            (Theatre, Move::PopOut { ratio }, own),
            (Full, Move::PopOut { ratio }, own),
            (both, Move::PopOut { ratio }, both),
            (Stage, pip, small),
            (Theatre, pip, small),
            (Full, pip, small),
            (both, pip, both),
            (small, Move::Back, Stage),
            (Stage, Move::Back, Stage),
            (Theatre, Move::Back, Stage),
            (Full, Move::Back, Stage),
            (both, Move::Back, Stage),
            (own, Move::KeepOnTop, changed(false, true)),
            (both, Move::KeepOnTop, changed(true, false)),
            (Stage, Move::KeepOnTop, Stage),
            (Theatre, Move::KeepOnTop, Theatre),
            (Full, Move::KeepOnTop, Full),
        ] {
            assert_eq!(from.after(step), to, "{step:?} from {from:?}");
        }
    }

    #[test]
    fn a_window_opens_in_the_shape_of_its_picture_with_room_for_the_controls() {
        assert_eq!(Window::new(16.0 / 9.0).size, vec2(960.0, 540.0));
        assert_eq!(Window::new(1.0).size, vec2(720.0, 720.0));
        for ratio in [0.25, 0.5, 1.6, 2.4, 4.0] {
            let size = Window::new(ratio).size;
            assert!(size.x >= Window::LEAST.x && size.y >= Window::LEAST.y);
            assert!(size.max_elem() <= 1200.0, "{ratio} makes {size:?}");
        }
    }
}
