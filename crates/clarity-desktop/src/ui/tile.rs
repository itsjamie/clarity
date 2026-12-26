//! Something to choose by how it looks.

use egui::{
    Color32, CornerRadius, FontId, Rect, Response, Sense, Stroke, StrokeKind, TextureHandle, Ui,
    UiBuilder, WidgetInfo, WidgetType, vec2,
};

use super::{
    feedback::{paint_spinner, tag},
    layer, paint, tooltip,
};
use crate::{
    icons::{self, Icon},
    theme::{CONTROL_RADIUS, Palette, medium},
};

/// Below the picture.
const GAP: f32 = 6.0;
/// The name, and the caption below it.
const LINES: [f32; 2] = [20.0, 16.0];

/// A picture in 16 to 9 with a name and one more line below it: a display, a window. One of several
/// to choose from, and all of it can be clicked. In a sheet the first of them gets the first focus.
#[must_use = "call show"]
pub struct PictureTile<'a> {
    icon: Icon,
    name: &'a str,
    caption: &'a str,
    picture: Option<&'a TextureHandle>,
    tag: Option<&'a str>,
    selected: bool,
    busy: bool,
    enabled: bool,
}

impl<'a> PictureTile<'a> {
    /// `icon` stands for the picture while there is none.
    pub fn new(icon: Icon, name: &'a str) -> Self {
        Self {
            icon,
            name,
            caption: "",
            picture: None,
            tag: None,
            selected: false,
            busy: false,
            enabled: true,
        }
    }

    pub fn caption(mut self, caption: &'a str) -> Self {
        self.caption = caption;
        self
    }

    /// In any shape. It is shown whole.
    pub fn picture(mut self, picture: Option<&'a TextureHandle>) -> Self {
        self.picture = picture;
        self
    }

    /// A word in the corner of the picture, such as "Recent".
    pub fn tag(mut self, tag: Option<&'a str>) -> Self {
        self.tag = tag;
        self
    }

    pub fn selected(mut self, selected: bool) -> Self {
        self.selected = selected;
        self
    }

    /// It was chosen, and that takes a moment. It can't be used meanwhile.
    pub fn busy(mut self, busy: bool) -> Self {
        self.busy = busy;
        self
    }

    /// When it can't be used, let the caption say why.
    pub fn enabled(mut self, enabled: bool) -> Self {
        self.enabled = enabled;
        self
    }

    /// What a tile of this `width` takes with its two lines.
    pub fn height(width: f32) -> f32 {
        (width * 9.0 / 16.0).round() + GAP + LINES[0] + LINES[1]
    }

    pub fn show(self, ui: &mut Ui, pal: &Palette, width: f32) -> Response {
        let size = vec2(width, Self::height(width));
        let frame = size - vec2(0.0, GAP + LINES[0] + LINES[1]);
        let usable = self.enabled && !self.busy && ui.is_enabled();
        let sense = match usable {
            true => Sense::click(),
            false => Sense::hover(),
        };
        let (rect, response) = ui.allocate_exact_size(size, sense);
        let spoken = match self.caption {
            "" => self.name.to_owned(),
            caption => format!("{}, {caption}", self.name),
        };
        response.widget_info(|| {
            let kind = WidgetType::RadioButton;
            WidgetInfo::selected(kind, usable, self.selected, spoken.as_str())
        });
        if self.busy {
            paint::describe(&response, |node| node.set_busy());
        }
        // Also in the first pass of a sheet, in which nothing can be used yet.
        if self.enabled && !self.busy {
            let area = ui.layer_id();
            layer::with(ui.ctx(), |stack, _| stack.offer_focus(area, response.id));
        }
        let look = match usable {
            true => paint::Look::of(ui, &response),
            false => paint::Look::default(),
        };
        let frame = Rect::from_min_size(rect.min, frame);
        let faded = if self.enabled { 1.0 } else { 0.45 };
        let radius = CornerRadius::same(CONTROL_RADIUS);
        let below = pal.input.lerp_to_gamma(pal.card, look.hover);
        ui.painter().rect_filled(frame, radius, below);
        match self.picture {
            Some(picture) => {
                let whole = picture.size_vec2();
                let scale = (frame.width() / whole.x).min(frame.height() / whole.y);
                let place = Rect::from_center_size(frame.center(), whole * scale);
                let tint = match look.pressed {
                    true => Color32::from_gray(210),
                    false => Color32::WHITE,
                };
                egui::Image::new(picture)
                    .corner_radius(radius)
                    .tint(tint.gamma_multiply(faded))
                    .paint_at(ui, place);
            }
            None if !self.busy => {
                let side = (frame.height() * 0.3).clamp(20.0, 40.0);
                let place = Rect::from_center_size(frame.center(), vec2(side, side));
                let color = pal.text_muted.gamma_multiply(faded);
                icons::paint(ui, self.icon, place, color);
            }
            None => {}
        }
        if self.busy {
            let dim = Color32::from_black_alpha(150);
            ui.painter().rect_filled(frame, radius, dim);
            paint_spinner(ui, frame.center(), 24.0, pal.text);
        }
        let edge = match self.selected {
            true => Stroke::new(2.0, pal.accent),
            false => Stroke::new(1.0, pal.border.lerp_to_gamma(pal.text_muted, look.hover)),
        };
        ui.painter()
            .rect_stroke(frame, radius, edge, StrokeKind::Inside);
        if self.selected {
            let corner = frame.right_top() + vec2(-18.0, 18.0);
            ui.painter().circle_filled(corner, 10.0, pal.accent);
            let mark = Rect::from_center_size(corner, vec2(14.0, 14.0));
            icons::paint(ui, Icon::Check, mark, pal.on_accent);
        }
        if let Some(word) = self.tag {
            // On any picture.
            let place = Rect::from_min_size(frame.min + vec2(8.0, 8.0), vec2(frame.width(), 18.0));
            let mut corner = ui.new_child(UiBuilder::new().max_rect(place));
            let behind = corner.painter().add(egui::Shape::Noop);
            let word = tag(&mut corner, pal, word);
            let dark = egui::Shape::rect_filled(word.rect, 9, Color32::from_black_alpha(190));
            corner.painter().set(behind, dark);
        }

        let mut elided = false;
        let mut line = |text: &str, font: FontId, color: Color32, top: f32, height: f32| {
            let line = paint::line(ui, text, font, color, width);
            elided |= line.elided;
            let middle = frame.bottom() + GAP + top + height / 2.0;
            paint::put(ui, egui::pos2(rect.left(), middle), line);
        };
        let bright = pal.text.lerp_to_gamma(pal.text_bright, look.hover);
        let name = bright.gamma_multiply(faded.max(0.6));
        line(self.name, FontId::new(13.5, medium()), name, 0.0, LINES[0]);
        let small = FontId::proportional(12.0);
        line(self.caption, small, pal.text_muted, LINES[0], LINES[1]);

        paint::focus_ring(ui, frame, f32::from(CONTROL_RADIUS), &response);
        let response = match usable {
            true => paint::finish(ui, response),
            false => response,
        };
        match elided {
            true => tooltip(response, pal, &spoken, None),
            false => response,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::testing::Bench;
    use egui::Key;

    const FAR: &str = "A window with a title that nobody could show in so little room";

    fn tiles() -> Bench<Vec<&'static str>> {
        Bench::new(vec![], |ui, chosen: &mut Vec<&'static str>| {
            let pal = Palette::clarity();
            ui.horizontal(|ui| {
                for (name, caption, enabled, busy) in [
                    ("Display 1", "2560 × 1440", true, false),
                    ("Notes", "Minimized", false, false),
                    ("Display 2", "", true, true),
                    (FAR, "Browser", true, false),
                ] {
                    let tile = PictureTile::new(Icon::Monitor, name)
                        .caption(caption)
                        .tag((name == "Notes").then_some("Recent"))
                        .selected(chosen.last() == Some(&name))
                        .enabled(enabled)
                        .busy(busy);
                    if tile.show(ui, &pal, 160.0).clicked() {
                        chosen.push(name);
                    }
                }
            });
        })
    }

    #[test]
    fn a_picture_tile_is_one_control_with_all_of_its_words() {
        let mut bench = tiles();
        assert_eq!(bench.get("Display 1, 2560 × 1440").on, Some(false));
        bench.click("Display 1, 2560 × 1440");
        bench.click("Notes, Minimized");
        bench.click("Display 2");
        assert_eq!(bench.state, ["Display 1"]);
        bench.step(vec![]);
        assert_eq!(bench.get("Display 1, 2560 × 1440").on, Some(true));
        assert!(bench.has("Recent"));
        // Only the ones that can be used take the focus.
        bench.key(Key::Tab);
        assert_eq!(bench.focused(), "Display 1, 2560 × 1440");
        bench.key(Key::Tab);
        assert_eq!(bench.focused(), format!("{FAR}, Browser"));
        bench.key(Key::Enter);
        assert_eq!(bench.state, ["Display 1", FAR]);
        bench.assert_no_id_clash();
    }

    #[test]
    fn a_picture_tile_keeps_long_names_inside() {
        let bench = tiles();
        let tile = bench.get(&format!("{FAR}, Browser")).rect;
        assert_eq!(tile.width(), 160.0);
        let texts = bench.texts();
        let of_it = |(text, ..): &&(String, Rect, Rect)| text.starts_with("A window");
        let (_, words, _) = texts.iter().find(of_it).expect("its name");
        assert!(
            tile.expand(1.0).contains_rect(*words),
            "{words:?} in {tile:?}"
        );
    }
}
