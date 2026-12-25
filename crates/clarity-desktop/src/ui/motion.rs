//! Pictures that move: the screens of others, and what you show them.

use std::{sync::Arc, time::Duration};

use clarity_client::FrameSink;
use egui::{Color32, ColorImage, Context, TextureHandle, TextureOptions};

/// The newest frame of a stream as a texture, fast enough for 4K at 60 frames per second.
#[derive(Clone, Default)]
pub struct Motion {
    texture: Option<TextureHandle>,
    /// Frames that the renderer may be done with by now. They take the next ones, because the
    /// system needs far longer to hand out new memory of that size than it takes to fill it.
    spare: Vec<Arc<ColorImage>>,
}

impl Motion {
    /// More are never in use at once, unless a window is not painted for a while.
    const SPARE: usize = 3;

    /// Takes the newest frame, and the next one draws this window again. Call it in the window that
    /// shows the picture, whenever it does and not otherwise: the system draws a hidden window only
    /// a few times per second, and with it everything that waits for it.
    ///
    /// A hidden window takes only the first frame, which tells that the stream has begun. The
    /// others are not decoded then.
    pub fn refresh(&mut self, ctx: &Context, frames: &FrameSink) {
        if self.texture.is_some() && ctx.input(|i| i.viewport().visible()) == Some(false) {
            return;
        }
        let (wake, window) = (ctx.clone(), ctx.viewport_id());
        // Egui draws twice for a request without a delay, so that a layout can settle.
        let once = Duration::from_nanos(1);
        frames.wake_with(move || wake.request_repaint_after_for(once, window));
        let Some(frame) = frames.take() else { return };
        let size = [frame.width as usize, frame.height as usize];
        let image = self.fill(size, &frame.data);
        let options = TextureOptions::LINEAR;
        match &mut self.texture {
            Some(texture) if texture.size() == size => texture.set(image, options),
            texture => {
                *texture = Some(ctx.load_texture("moving picture", image, options));
                ctx.request_repaint();
            }
        }
    }

    /// None until the first frame.
    pub fn texture(&self) -> Option<&TextureHandle> {
        self.texture.as_ref()
    }

    fn fill(&mut self, size: [usize; 2], rgba: &[u8]) -> Arc<ColorImage> {
        assert_eq!(rgba.len(), size[0] * size[1] * 4, "the frame is packed");
        self.spare.retain(|image| image.size == size);
        let free = self
            .spare
            .iter_mut()
            .position(|image| Arc::get_mut(image).is_some());
        let mut image = match free {
            Some(index) => self.spare.swap_remove(index),
            None => Arc::new(ColorImage::filled(size, Color32::BLACK)),
        };
        let pixels = &mut Arc::get_mut(&mut image).expect("nobody else has it").pixels;
        for (to, &[r, g, b, a]) in pixels.iter_mut().zip(rgba.as_chunks().0) {
            // Decoded video has no transparent parts, so there is nothing to multiply.
            *to = Color32::from_rgba_premultiplied(r, g, b, a);
        }
        if self.spare.len() < Self::SPARE {
            self.spare.push(image.clone());
        }
        image
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use clarity_client::VideoFrame;
    use egui::{ViewportBuilder, ViewportId};
    use std::sync::Mutex;

    type Wakes = Arc<Mutex<Vec<(ViewportId, Duration)>>>;

    /// Which window has to be drawn, and when.
    fn wakes(ctx: &Context) -> Wakes {
        let wakes = Wakes::default();
        let seen = wakes.clone();
        ctx.set_request_repaint_callback(move |info| {
            seen.lock().unwrap().push((info.viewport_id, info.delay));
        });
        wakes
    }

    fn put(frames: &FrameSink, width: u32, height: u32, value: u8) {
        frames.put(VideoFrame {
            width,
            height,
            data: [value, value, value, 255]
                .repeat((width * height) as usize)
                .into(),
        });
    }

    /// Draws once. Says whether the app wants to be drawn again right away.
    fn draw(ctx: &Context, motion: &mut Motion, frames: &FrameSink) -> bool {
        let mut output = ctx.run_ui(Default::default(), |ui| motion.refresh(ui.ctx(), frames));
        // The renderer is done with them.
        output.textures_delta.clear();
        ctx.has_requested_repaint()
    }

    #[test]
    fn a_running_picture_keeps_its_texture_and_uses_the_same_memory_again() {
        let (ctx, frames) = (Context::default(), FrameSink::default());
        let mut motion = Motion::default();
        assert!(motion.texture().is_none());
        put(&frames, 4, 2, 10);
        draw(&ctx, &mut motion, &frames);
        let first = motion.texture().unwrap().id();
        let mut places = std::collections::HashSet::new();
        for value in 0..20 {
            put(&frames, 4, 2, value);
            draw(&ctx, &mut motion, &frames);
            places.extend(motion.spare.iter().map(Arc::as_ptr));
            let newest = motion.spare.last().unwrap();
            assert_eq!(newest.pixels, [Color32::from_gray(value); 8]);
        }
        assert_eq!(motion.texture().unwrap().id(), first);
        assert!(places.len() <= Motion::SPARE, "{}", places.len());
        // Another size starts over, and lets go of the old memory.
        put(&frames, 2, 2, 9);
        draw(&ctx, &mut motion, &frames);
        assert_eq!(motion.texture().unwrap().size(), [2, 2]);
        assert!(motion.spare.iter().all(|image| image.size == [2, 2]));
    }

    #[test]
    fn a_picture_that_someone_still_paints_is_never_written_to() {
        let mut motion = Motion::default();
        let held: Vec<_> = (0..5_u8)
            .map(|value| motion.fill([1, 1], &[value, value, value, 255]))
            .collect();
        for (value, image) in (0..5).zip(&held) {
            assert_eq!(image.pixels, [Color32::from_gray(value)]);
        }
        assert_eq!(motion.spare.len(), Motion::SPARE);
    }

    #[test]
    fn a_new_frame_draws_the_app_once_even_when_nobody_looks() {
        let (ctx, frames) = (Context::default(), FrameSink::default());
        let mut motion = Motion::default();
        put(&frames, 1, 1, 0);
        for _ in 0..4 {
            draw(&ctx, &mut motion, &frames);
        }
        assert!(!draw(&ctx, &mut motion, &frames), "nothing moves");
        let wakes = wakes(&ctx);
        let once = (ViewportId::ROOT, Duration::ZERO);
        for value in 1..4 {
            put(&frames, 1, 1, value);
        }
        assert_eq!(*wakes.lock().unwrap(), [once], "nobody took the first two");
        assert!(!draw(&ctx, &mut motion, &frames), "that was all");
        put(&frames, 1, 1, 4);
        assert_eq!(*wakes.lock().unwrap(), [once, once]);
        put(&frames, 2, 1, 5);
        assert!(draw(&ctx, &mut motion, &frames), "it can move the page");
    }

    #[test]
    fn a_window_that_nobody_sees_leaves_the_frames_where_they_are() {
        let (ctx, frames) = (Context::default(), FrameSink::default());
        let mut motion = Motion::default();
        let mut show = |minimized: bool, value: u8| {
            put(&frames, 1, 1, value);
            let mut input = egui::RawInput::default();
            let window = input.viewports.get_mut(&input.viewport_id).unwrap();
            window.minimized = Some(minimized);
            let mut output = ctx.run_ui(input, |ui| motion.refresh(ui.ctx(), &frames));
            output.textures_delta.clear();
            let shown = motion.spare.last().map(|image| image.pixels[0].r());
            (shown, frames.is_unread())
        };
        // The first one tells that the stream has begun.
        assert_eq!(show(true, 1), (Some(1), false));
        assert_eq!(show(true, 2), (Some(1), true));
        assert_eq!(show(false, 3), (Some(3), false));
        assert_eq!(show(true, 4), (Some(3), true));
    }

    /// The main window may be minimized, and is drawn ten times per second then.
    #[test]
    fn a_new_frame_draws_the_window_that_shows_the_picture() {
        let (ctx, frames) = (Context::default(), FrameSink::default());
        ctx.set_embed_viewports(false);
        // Like the real app: it draws the other window at once and comes back.
        Context::set_immediate_viewport_renderer(|ctx, mut viewport| {
            let input = egui::RawInput {
                viewport_id: viewport.ids.this,
                viewports: std::iter::once((viewport.ids.this, Default::default())).collect(),
                ..Default::default()
            };
            let mut output = ctx.run_ui(input, |ui| (viewport.viewport_ui_cb)(ui));
            output.textures_delta.clear();
        });
        let own = ViewportId::from_hash_of("own window");
        let mut motion = Motion::default();
        let mut show = |out: bool| {
            let mut input = egui::RawInput::default();
            let main = input.viewports.get_mut(&input.viewport_id).unwrap();
            main.minimized = Some(out);
            let mut output = ctx.run_ui(input, |ui| match out {
                false => motion.refresh(ui.ctx(), &frames),
                true => {
                    let window = ViewportBuilder::default();
                    ui.ctx().show_viewport_immediate(own, window, |ui, _| {
                        motion.refresh(ui.ctx(), &frames);
                    });
                }
            });
            output.textures_delta.clear();
        };
        for (out, window) in [
            (false, ViewportId::ROOT),
            (true, own),
            (false, ViewportId::ROOT),
        ] {
            // A new window draws itself more than once.
            (0..4).for_each(|_| show(out));
            let wakes = wakes(&ctx);
            put(&frames, 1, 1, 7);
            assert_eq!(*wakes.lock().unwrap(), [(window, Duration::ZERO)], "{out}");
        }
    }
}
