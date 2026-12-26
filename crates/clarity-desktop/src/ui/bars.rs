//! The bars of a voice message: how loud it is over its length.
use egui::{Color32, Rect, Response, Sense, Ui, pos2, vec2};

use super::{choice::slides, paint};
use crate::theme::Palette;

/// From one bar to the next, at least.
const STEP: f32 = 4.0;
/// The largest number of a level.
const LOUDEST: f32 = 31.0;

fn bar(ui: &Ui, place: Rect, left: f32, step: f32, level: u8, color: Color32) {
    let width = (step * 0.6).clamp(2.0, 3.0);
    let share = (f32::from(level) / LOUDEST).min(1.0);
    let height = width + share * (place.height() - width);
    let middle = pos2(left + step / 2.0, place.center().y);
    let shape = Rect::from_center_size(middle, vec2(width, height));
    ui.painter().rect_filled(shape, width / 2.0, color);
}

/// The last levels of a sound that goes on. The newest is at the end of the place.
pub fn live_bars(ui: &Ui, place: Rect, levels: &[u8], color: Color32) {
    let room = (place.width() / STEP) as usize;
    for (back, level) in levels.iter().rev().take(room).enumerate() {
        let left = place.right() - (back + 1) as f32 * STEP;
        bar(ui, place, left, STEP, *level, color);
    }
}

/// The place in a voice message, chosen on its bars. Each step of the keys is a second. `name` and
/// `text` are for assistive technology, as in [`slider`](super::slider). Fills the width it is given.
pub fn seek_bars(
    ui: &mut Ui,
    pal: &Palette,
    (name, text): (&str, &str),
    levels: &[u8],
    seconds: &mut f32,
    length: f32,
) -> Response {
    const HEIGHT: f32 = 26.0;
    let size = vec2(ui.available_width(), HEIGHT);
    let (rect, mut response) = ui.allocate_exact_size(size, Sense::click_and_drag());
    slides(
        ui,
        &mut response,
        rect,
        (name, text),
        seconds,
        0.0..=length,
        1.0,
    );
    whole_bars(ui, pal, rect, levels, *seconds / length.max(f32::EPSILON));
    paint::focus_ring(ui, rect.expand(2.0), 4.0, &response);
    paint::finish(ui, response)
}

/// All levels across the place, those up to `share` of it in the accent color. Where they have no
/// room, the loudest of its neighbors stands for each of them.
fn whole_bars(ui: &Ui, pal: &Palette, place: Rect, levels: &[u8], share: f32) {
    let levels = if levels.is_empty() { &[0; 64] } else { levels };
    let count = levels.len().min((place.width() / STEP) as usize).max(1);
    let step = place.width() / count as f32;
    let reached = place.left() + place.width() * share;
    for index in 0..count {
        let part = index * levels.len() / count..(index + 1) * levels.len() / count;
        let level = levels[part].iter().copied().max().unwrap_or(0);
        let left = place.left() + index as f32 * step;
        let color = match left + step / 2.0 <= reached {
            true => pal.accent,
            false => pal.text_dim,
        };
        bar(ui, place, left, step, level, color);
    }
}
