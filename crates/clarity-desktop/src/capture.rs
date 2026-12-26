//! Offscreen self-capture, used to verify the rendered UI without depending on
//! the compositor's window focus.
//!
//! When `CLARITY_SHOT=<path>` is set, the app renders a few frames to let fonts
//! and layout settle, asks egui for its own framebuffer, writes it to a PNG,
//! and closes. This is the honest picture of what the app actually paints —
//! the same pixels the GPU shows — so it sidesteps focus-stealing prevention
//! and the "which window is active" guesswork of external screenshot tools.

use std::path::PathBuf;

use eframe::egui;

use crate::color_emoji;

/// Drives the capture lifecycle if requested; otherwise does nothing.
pub struct Capture {
    path: Option<PathBuf>,
    frame: u32,
    at_frame: u32,
    scale: Option<f32>,
    pointer: Option<egui::Pos2>,
    clicks: Vec<egui::Pos2>,
    typed: Option<String>,
    /// A file hangs over the window.
    dragged: bool,
}

/// Until layout, fonts, and the first paint have settled.
const SETTLE: u32 = 4;
/// From one click to the next, so that what the first one opens is there for the second.
const CLICK_FRAMES: u32 = 4;

/// `CLARITY_SHOT_SIZE=940x600` sizes the window, to check small and large layouts.
pub fn window_size() -> [f32; 2] {
    let size = text("CLARITY_SHOT_SIZE").and_then(|size| pair(&size, 'x'));
    size.unwrap_or([1360.0, 872.0])
}

fn text(variable: &str) -> Option<String> {
    crate::development_env(variable)?.into_string().ok()
}

fn pair(both: &str, between: char) -> Option<[f32; 2]> {
    let (first, second) = both.split_once(between)?;
    Some([first.parse().ok()?, second.parse().ok()?])
}

impl Capture {
    /// Reads `CLARITY_SHOT`. Absent env var → a no-op capture. `CLARITY_SHOT_FRAME`
    /// delays the shot to let animated content (like live video) settle.
    /// `CLARITY_SHOT_POINTER=600,300` shows what the pointer brings up there. It rests
    /// in the second half, so 200 frames are enough for a hint.
    /// `CLARITY_SHOT_CLICK=600,300;640,360` clicks there first, one after the other, and
    /// `CLARITY_SHOT_TYPE=words` types what follows.
    /// `CLARITY_SHOT_SCALE=1.25` draws as many pixels as a display with that scale.
    pub fn from_env() -> Self {
        let places = text("CLARITY_SHOT_CLICK").unwrap_or_default();
        let clicks = places.split(';').filter_map(|at| pair(at, ','));
        let clicks: Vec<_> = clicks.map(egui::Pos2::from).collect();
        let settled = SETTLE + CLICK_FRAMES * clicks.len() as u32;
        let at_frame = text("CLARITY_SHOT_FRAME").and_then(|v| v.parse().ok());
        Self {
            path: crate::development_env("CLARITY_SHOT").map(PathBuf::from),
            frame: 0,
            // What the last click opens needs its time too.
            at_frame: at_frame.unwrap_or(settled + SETTLE * clicks.len().min(1) as u32),
            scale: text("CLARITY_SHOT_SCALE").and_then(|scale| scale.parse().ok()),
            pointer: text("CLARITY_SHOT_POINTER")
                .and_then(|at| pair(&at, ','))
                .map(egui::Pos2::from),
            clicks,
            typed: text("CLARITY_SHOT_TYPE"),
            dragged: text("CLARITY_SHOT_DRAG").is_some(),
        }
    }

    /// `CLARITY_LOSE_GRAPHICS=5` takes the graphics device away after so many seconds, like a
    /// driver that is replaced. The copy that opens then loses its own, too.
    #[cfg(debug_assertions)]
    pub fn lose_graphics(&self, ctx: &egui::Context, frame: &eframe::Frame) {
        let after = text("CLARITY_LOSE_GRAPHICS").and_then(|seconds| seconds.parse::<f64>().ok());
        let Some(left) = after.map(|after| after - ctx.input(|input| input.time)) else {
            return;
        };
        match frame.wgpu_render_state() {
            Some(drawing) if left <= 0.0 => drawing.device.destroy(),
            _ => ctx.request_repaint_after(std::time::Duration::from_secs_f64(left.max(0.1))),
        }
    }

    /// The app only runs for a picture.
    pub fn is_on(&self) -> bool {
        self.path.is_some()
    }

    /// Clicks, and then keeps the pointer in its place. It moves a little, because
    /// some controls leave when it rests. What the person at the computer does with
    /// the real one, or types, does not belong in the picture.
    pub fn point(&self, input: &mut egui::RawInput) {
        if self.path.is_none() {
            return;
        }
        let ours = |event: &egui::Event| matches!(event, egui::Event::Screenshot { .. });
        input.events.retain(ours);
        // The window of a picture is seldom in front, and then nothing in it would show its focus.
        input.focused = true;
        if self.dragged {
            input.hovered_files.push(Default::default());
        }
        let clicking = self.frame.checked_sub(SETTLE);
        if clicking == Some(CLICK_FRAMES * self.clicks.len() as u32) {
            let typed = self.typed.clone().map(egui::Event::Text);
            input.events.extend(typed);
        }
        let click = clicking.and_then(|frame| self.clicks.get((frame / CLICK_FRAMES) as usize));
        let Some(at) = click.copied().or(self.pointer) else {
            return;
        };
        if click.is_none() && self.frame > SETTLE && self.frame > self.at_frame / 2 {
            // Hints wait until it rests.
            return;
        }
        let moved = at + egui::vec2((self.frame % 2) as f32, 0.0);
        input.events.push(egui::Event::PointerMoved(moved));
        let step = self.frame % CLICK_FRAMES;
        if click.is_some() && matches!(step, 1 | 2) {
            input.events.push(egui::Event::PointerButton {
                pos: moved,
                button: egui::PointerButton::Primary,
                pressed: step == 1,
                modifiers: egui::Modifiers::NONE,
            });
        }
    }

    /// Call once per frame. Advances the capture state machine: settle, request,
    /// then save-and-close when the screenshot event arrives. True once the window
    /// was told to close, which then ends the app whatever goes on in it.
    pub fn tick(&mut self, ctx: &egui::Context) -> bool {
        let Some(path) = self.path.clone() else {
            return false;
        };
        if ctx.current_pass_index() > 0 {
            // The same frame once more, with a layout that changed.
            return false;
        }
        // Keep the UI animating so frames advance without user input.
        ctx.request_repaint();
        if self.frame < self.at_frame && !color_emoji::settled(ctx) {
            // Emoji get their pictures over a few frames.
            return false;
        }
        self.frame += 1;
        if self.frame == 1
            && let Some(scale) = self.scale
        {
            ctx.set_zoom_factor(scale / ctx.native_pixels_per_point().unwrap_or(1.0));
            let size = egui::ViewportCommand::InnerSize(window_size().into());
            ctx.send_viewport_cmd(size);
        }

        if self.frame == self.at_frame {
            ctx.send_viewport_cmd(egui::ViewportCommand::Screenshot(egui::UserData::default()));
        }

        // The requested image comes back as an input event a frame or two later.
        let image = ctx.input(|i| {
            i.events.iter().find_map(|e| match e {
                egui::Event::Screenshot { image, .. } => Some(image.clone()),
                _ => None,
            })
        });
        if let Some(image) = &image {
            if let Err(err) = write_png(&path, image) {
                eprintln!("clarity: screenshot failed: {err}");
            }
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }
        image.is_some()
    }
}

/// Encodes an egui `ColorImage` (RGBA, sRGB) to a PNG file.
fn write_png(path: &std::path::Path, image: &egui::ColorImage) -> std::io::Result<()> {
    let [w, h] = [image.width() as u32, image.height() as u32];
    let file = std::fs::File::create(path)?;
    let mut encoder = png::Encoder::new(std::io::BufWriter::new(file), w, h);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    let mut writer = encoder
        .write_header()
        .map_err(|e| std::io::Error::other(e.to_string()))?;
    // `as_raw` is the pixels' RGBA bytes in row-major order — exactly PNG's layout.
    writer
        .write_image_data(image.as_raw())
        .map_err(|e| std::io::Error::other(e.to_string()))
}
