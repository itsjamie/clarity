//! The stage: where a picture goes, how it is painted, and the message that takes its place.

use eframe::egui::{
    self, Align, Color32, FontId, Layout, Rect, Response, Sense, Stroke, Ui, UiBuilder, WidgetInfo,
    WidgetType, pos2, vec2,
};

use super::screen_id;
use crate::color_emoji;
use crate::host::Pointer;
use crate::icons::Icon;
use crate::state::StageFit;
use crate::theme::{Palette, medium};
use crate::ui::{empty_state, waiting};

/// All of the stage, for what lies over it. A picture has a name, and may take clicks and the
/// keyboard.
pub(super) fn stage(ui: &mut Ui, picture: Option<(&str, Sense)>) -> Response {
    let id = screen_id(ui.ctx(), ui.layer_id(), picture.is_some());
    let sense = picture.map_or(Sense::hover(), |(_, sense)| sense);
    let stage = ui.interact(ui.max_rect(), id, sense);
    if let Some((name, _)) = picture {
        stage.widget_info(|| WidgetInfo::labeled(WidgetType::Image, true, name));
    }
    stage
}

/// What the stage says while there is no picture, in the middle of `clear`. Without an icon it is on
/// its way, and turns a spinner. Each message has ids of its own, so that a second press of Enter
/// never reaches the button of the next one.
pub(super) fn message<R>(
    ui: &mut Ui,
    pal: &Palette,
    clear: Rect,
    icon: Option<Icon>,
    title: &str,
    body: &str,
    actions: impl FnOnce(&mut Ui) -> R,
) -> R {
    let mut ui = ui.new_child(
        UiBuilder::new()
            .id(ui.id().with(title))
            .max_rect(clear.shrink(24.0))
            .layout(Layout::top_down(Align::Min)),
    );
    match icon {
        Some(icon) => empty_state(&mut ui, pal, icon, title, body, actions),
        None => waiting(&mut ui, pal, title, body, actions),
    }
}

/// The largest rect of the given aspect ratio that fits inside `bounds`,
/// centered (letterbox/pillarbox).
pub(super) fn fit(bounds: Rect, aspect: f32) -> Rect {
    let bounds_aspect = bounds.width() / bounds.height().max(1.0);
    let size = if aspect > bounds_aspect {
        vec2(bounds.width(), bounds.width() / aspect)
    } else {
        vec2(bounds.height() * aspect, bounds.height())
    };
    Rect::from_center_size(bounds.center(), size)
}

/// Paints the whole picture into `bounds` and cuts it to the stage.
pub(super) fn paint_video(
    painter: &egui::Painter,
    stage: Rect,
    bounds: Rect,
    texture: &egui::TextureHandle,
) {
    let full = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
    painter
        .with_clip_rect(stage)
        .image(texture.id(), bounds, full, Color32::WHITE);
}

/// Where a picture of these `pixels` goes: whole and centered, covering the stage, or with one pixel
/// of it on one pixel of the display, which has `scale` pixels in a point.
pub(super) fn video_bounds(stage: Rect, pixels: (u32, u32), mode: StageFit, scale: f32) -> Rect {
    let size = vec2(pixels.0 as f32, pixels.1 as f32) / scale;
    match mode {
        StageFit::Fit => fit(stage, size.x / size.y),
        StageFit::Fill => Rect::from_center_size(
            stage.center(),
            size * (stage.width() / size.x).max(stage.height() / size.y),
        ),
        StageFit::Native(x, y) => {
            let offset = |extent: f32, available: f32, point: u16| {
                if extent <= available {
                    (available - extent) / 2.
                } else {
                    (available / 2. - extent * f32::from(point) / 65535.)
                        .clamp(available - extent, 0.)
                }
            };
            Rect::from_min_size(
                stage.min
                    + vec2(
                        offset(size.x, stage.width(), x),
                        offset(size.y, stage.height(), y),
                    ),
                size,
            )
        }
    }
}

/// Where someone points, with their name, for two seconds after the last move.
pub(super) fn paint_pointer(painter: &egui::Painter, stage: Rect, bounds: Rect, pointer: &Pointer) {
    const RED: Color32 = Color32::from_rgb(255, 77, 96);
    let Pointer::Visible {
        at,
        name,
        x,
        y,
        trail,
    } = pointer
    else {
        return;
    };
    if at.elapsed().as_secs_f32() >= 2.0 {
        return;
    }
    let painter = painter.with_clip_rect(stage);
    let place = |x: u16, y: u16| {
        bounds.min + bounds.size() * vec2(f32::from(x), f32::from(y)) / f32::from(u16::MAX)
    };
    let tip = place(*x, *y);
    if !trail.is_empty() {
        let points = trail.iter().map(|&(x, y)| place(x, y)).chain([tip]);
        painter.add(egui::Shape::line(points.collect(), Stroke::new(3., RED)));
    }
    painter.circle(tip, 8., RED, Stroke::new(2., Color32::WHITE));
    // On a surface of its own, because the picture can have any color. Beside the tip, on the side
    // that has room for it.
    let font = FontId::new(13.5, medium());
    let name = color_emoji::simple(name, font, Color32::WHITE, f32::INFINITY);
    let name = painter.layout_job(name);
    let size = name.size() + vec2(16., 8.);
    let right = tip.x + 14. + size.x <= stage.right();
    let left = tip.x + if right { 14. } else { -14. - size.x };
    let label = Rect::from_min_size(pos2(left, tip.y - size.y / 2.), size);
    painter.rect_filled(label, 8, Color32::from_black_alpha(200));
    painter.galley(label.min + vec2(8., 4.), name, Color32::WHITE);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::testing::Bench;

    #[test]
    fn an_emoji_has_its_room_in_the_name_of_who_points() {
        let pointer = Pointer::Visible {
            at: std::time::Instant::now(),
            trail: Default::default(),
            name: "↕️".into(),
            x: 0,
            y: 0,
        };
        let bench = Bench::new(pointer, |ui, pointer| {
            let stage = ui.max_rect();
            paint_pointer(ui.painter(), stage, stage, pointer);
        });
        assert!(bench.text("↕️").width() > 12.0);
    }

    #[test]
    fn native_inspection_centers_the_selected_pixel_and_clamps_edges() {
        let stage = Rect::from_min_size(pos2(0., 0.), vec2(800., 600.));
        let at = |x, y| video_bounds(stage, (1600, 1200), StageFit::Native(x, y), 1.0);
        assert!((at(32768, 32768).center() - stage.center()).length() < 0.1);
        assert_eq!(at(0, 0).min, stage.min);
        assert_eq!(at(65535, 65535).max, stage.max);
    }

    #[test]
    fn actual_size_is_one_pixel_of_the_display_for_each_pixel() {
        let stage = Rect::from_min_size(pos2(0., 0.), vec2(800., 600.));
        let bounds = video_bounds(stage, (900, 600), StageFit::Native(0, 0), 1.5);
        assert_eq!(bounds.size(), vec2(600., 400.));
        assert_eq!(bounds.center(), stage.center());
    }

    #[test]
    fn a_picture_fits_whole_or_covers_the_stage() {
        let stage = Rect::from_min_size(pos2(10., 20.), vec2(800., 600.));
        for pixels in [(1920, 1080), (1080, 1920), (800, 600)] {
            let whole = video_bounds(stage, pixels, StageFit::Fit, 1.25);
            assert!(stage.expand(0.01).contains_rect(whole), "{pixels:?}");
            let cover = video_bounds(stage, pixels, StageFit::Fill, 1.25);
            assert!(cover.expand(0.01).contains_rect(stage), "{pixels:?}");
        }
    }
}
