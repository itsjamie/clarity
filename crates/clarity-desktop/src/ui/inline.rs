//! Small things that stand among text: words to click, reactions, emoji.

use egui::{
    Color32, CornerRadius, FontId, Response, RichText, Stroke, StrokeKind, TextureHandle, Ui,
    UiBuilder, Vec2, WidgetInfo, WidgetType, accesskit::HasPopup, epaint::TextShape, vec2,
};

use super::{
    button::{Ink, Kind, paint_box},
    menu::tooltip,
    paint::{self, Look},
    place, plain,
};
use crate::{
    icons::{self, Icon},
    theme::{CONTROL_RADIUS, Palette},
};

/// Words that do something, such as a name that opens a card. They look like the text around them,
/// and get a line under them below the pointer. `name` says what they are for. Cut with an ellipsis
/// where they do not fit.
pub fn link(ui: &mut Ui, pal: &Palette, words: impl Into<RichText>, name: &str) -> Response {
    let label = plain(words.into()).sense(place::clicks(ui)).truncate();
    let (at, words, response) = label.layout_in_ui(ui);
    let enabled = ui.is_enabled();
    response.widget_info(|| WidgetInfo::labeled(WidgetType::Button, enabled, name));
    let whole = words.elided.then(|| words.text().to_owned());
    if ui.is_rect_visible(response.rect) {
        let color = words.job.sections[0].format.color;
        let line = color.gamma_multiply(Look::of(ui, &response).hover);
        let shape = TextShape::new(at, words, color).with_underline(Stroke::new(1.0, line));
        ui.painter().add(shape);
        let around = response.rect.expand2(vec2(3.0, 0.0));
        paint::focus_ring(ui, around, 4.0, &response);
    }
    let response = paint::finish(ui, response);
    match whole {
        Some(whole) => tooltip(response, pal, &whole, None),
        None => response,
    }
}

/// How a [`chip`] looks.
#[derive(Clone, Copy, Debug, Default)]
pub struct ChipLook {
    /// It is chosen.
    pub on: bool,
    /// The server does not have it like this yet.
    pub waits: bool,
    /// It only shows, and does nothing.
    pub still: bool,
    /// It does nothing now.
    pub off: bool,
}

/// A small pill that is on or off, such as a reaction and how many chose it. `name` is what a
/// screen reader says instead of `text`. In a wrapped row it goes to the next line where it does
/// not fit. By its `key` it stays the same one, whichever others come and go.
pub fn chip(
    ui: &mut Ui,
    pal: &Palette,
    key: &str,
    (text, name): (&str, &str),
    look: ChipLook,
) -> Response {
    const HEIGHT: f32 = 26.0;
    const PAD: f32 = 9.0;
    let font = FontId::proportional(13.0);
    let color = if look.on { pal.text_bright } else { pal.text };
    let line = paint::line(ui, text, font, color, f32::INFINITY);
    let size = vec2(line.size().x + 2.0 * PAD, HEIGHT);
    let sense = match look.still {
        true => egui::Sense::hover(),
        false => place::clicks(ui),
    };
    let id = ui.id().with(key);
    let (_, rect) = ui.allocate_space(size);
    let ui = &mut ui.new_child(UiBuilder::new().max_rect(rect));
    if look.off {
        ui.disable();
    }
    let response = ui.interact(rect, id, sense);
    let enabled = ui.is_enabled();
    response.widget_info(|| match look.still {
        true => WidgetInfo::labeled(WidgetType::Label, true, name),
        false => WidgetInfo::selected(WidgetType::Button, enabled, look.on, name),
    });
    if ui.is_rect_visible(rect) {
        let hover = Look::of(ui, &response).hover;
        let rest = paint::step_up(pal, paint::surface(ui, pal));
        let (fill, edge) = if look.on {
            let edge = pal.accent.gamma_multiply(0.7);
            (pal.accent_dim, edge.lerp_to_gamma(pal.accent, hover))
        } else {
            let fill = rest.lerp_to_gamma(paint::lighten(rest, 0.07), hover);
            (
                fill,
                pal.border_soft.lerp_to_gamma(pal.border_strong, hover),
            )
        };
        let round = CornerRadius::same((HEIGHT / 2.0) as u8);
        let edge = Stroke::new(1.0, edge);
        let mut painter = ui.painter().clone();
        if look.waits {
            painter.multiply_opacity(0.55);
        }
        painter.rect(rect, round, fill, edge, StrokeKind::Inside);
        let corner = rect.left_center() + vec2(PAD, -line.size().y / 2.0);
        painter.galley(corner, line, color);
        paint::focus_ring(ui, rect, HEIGHT / 2.0, &response);
    }
    match look.still {
        true => response,
        false => paint::finish(ui, response),
    }
}

/// How one of many emoji looks in a panel.
#[derive(Clone, Copy, Debug, Default)]
pub struct EmojiLook {
    /// It is chosen.
    pub on: bool,
    /// It does nothing now.
    pub off: bool,
    /// Enter takes it, although the focus is somewhere else.
    pub marked: bool,
}

/// Paints an emoji as the button that `response` is.
pub fn emoji_face(ui: &Ui, pal: &Palette, response: &Response, emoji: &str, look: EmojiLook) {
    let rect = response.rect;
    if !ui.is_rect_visible(rect) {
        return;
    }
    let moment = match look.off {
        true => Look::default(),
        false => Look::of(ui, response),
    };
    let mut ink: Ink = Kind::Ghost.ink(ui, pal, moment);
    if look.on {
        ink.fill = pal.accent_dim;
        ink.edge = pal.accent.gamma_multiply(0.7);
    } else if look.marked {
        ink.fill = Color32::from_white_alpha(18);
        ink.edge = pal.border_strong;
    }
    paint_box(ui, rect, ink);
    let side = rect.width();
    let font = FontId::proportional((side * 0.55).round());
    let line = paint::line(ui, emoji, font, ink.text, side);
    let left = rect.center() - vec2(line.size().x / 2.0, 0.0);
    let mut painter = ui.painter().clone();
    if look.off {
        painter.multiply_opacity(0.4);
    }
    let corner = left - vec2(0.0, line.size().y / 2.0);
    painter.galley(corner, line, ink.text);
    paint::focus_ring(ui, rect, f32::from(CONTROL_RADIUS), response);
}

/// A square button with an emoji, for pickers. `on` marks the ones already chosen.
pub fn emoji_button(
    ui: &mut Ui,
    pal: &Palette,
    side: f32,
    emoji: &str,
    name: &str,
    on: bool,
) -> Response {
    let (_, response) = ui.allocate_exact_size(Vec2::splat(side), place::clicks(ui));
    let enabled = ui.is_enabled();
    response.widget_info(|| WidgetInfo::selected(WidgetType::Button, enabled, on, name));
    let look = EmojiLook {
        on,
        ..EmojiLook::default()
    };
    emoji_face(ui, pal, &response, emoji, look);
    let response = paint::finish(ui, response);
    // An emoji explains itself.
    if emoji == name {
        return response;
    }
    tooltip(response, pal, name, None)
}

/// A picture among other things, which opens large. A box with an icon stands in its place until it
/// is there. `own` is how large it is, once that is known.
pub fn thumbnail(
    ui: &mut Ui,
    pal: &Palette,
    picture: Option<&TextureHandle>,
    own: Option<Vec2>,
    name: &str,
) -> Response {
    /// Most are about like this.
    const UNKNOWN: Vec2 = vec2(320.0, 213.0);
    const LARGEST: Vec2 = vec2(400.0, 300.0);
    /// Easy to press, however narrow the picture is.
    const LEAST: Vec2 = Vec2::splat(44.0);
    let own = picture.map(TextureHandle::size_vec2).or(own);
    let own = own.unwrap_or(UNKNOWN).max(Vec2::splat(1.0));
    let room = vec2(LARGEST.x.min(ui.available_width()), LARGEST.y);
    let size = own * (room / own).min_elem().min(1.0);
    let (rect, response) = ui.allocate_exact_size(size.max(LEAST), place::clicks(ui));
    let enabled = ui.is_enabled();
    response
        .widget_info(|| WidgetInfo::labeled(WidgetType::Button, enabled, format!("Open {name}")));
    paint::describe(&response, |node| node.set_has_popup(HasPopup::Dialog));
    if ui.is_rect_visible(rect) {
        let round = CornerRadius::same(CONTROL_RADIUS);
        ui.painter().rect_filled(rect, round, pal.card);
        match picture {
            Some(picture) => {
                let place = egui::Rect::from_center_size(rect.center(), size);
                egui::Image::new(picture)
                    .fit_to_exact_size(size)
                    .corner_radius(round)
                    .paint_at(ui, place);
            }
            None => {
                let middle = egui::Rect::from_center_size(rect.center(), Vec2::splat(24.0));
                icons::paint(ui, Icon::Image, middle, pal.text_dim);
            }
        }
        paint::focus_ring(ui, rect, f32::from(CONTROL_RADIUS), &response);
    }
    paint::finish(ui, response).on_hover_cursor(egui::CursorIcon::ZoomIn)
}

#[cfg(test)]
mod tests {
    use std::sync::LazyLock;

    use egui::{Key, Pos2, Rect, ScrollArea, accesskit::Role};

    use super::*;
    use crate::ui::testing::Bench;

    static PAL: LazyLock<Palette> = LazyLock::new(Palette::clarity);
    const LONG: &str = "The Saturday night screen sharing and board game society";

    const ON: ChipLook = ChipLook {
        on: true,
        waits: false,
        still: false,
        off: false,
    };

    type Small = fn(&mut Ui) -> Response;
    const SMALL: [(&str, Small); 3] = [
        ("Profile of Mara", |ui| {
            link(ui, &PAL, "Mara", "Profile of Mara")
        }),
        ("Like, 3", |ui| {
            chip(ui, &PAL, "👍", ("👍 3", "Like, 3"), ON)
        }),
        ("Love", |ui| {
            emoji_button(ui, &PAL, 36.0, "❤️", "Love", false)
        }),
    ];

    #[test]
    fn each_is_a_button_with_a_name_for_the_pointer_and_the_keyboard() {
        for (name, small) in SMALL {
            let mut bench = Bench::new(0, move |ui, used| {
                *used += u32::from(small(ui).clicked());
            });
            let seen = bench.get(name);
            assert_eq!(seen.role, Role::Button, "{name}");
            assert!(seen.control && seen.enabled, "{name}");
            bench.click(name);
            assert_eq!(bench.state, 1, "a click on {name}");
            while bench.focused() != name {
                bench.key(Key::Tab);
            }
            for (used, key) in [(2, Key::Enter), (3, Key::Space)] {
                bench.key(key);
                assert_eq!(bench.state, used, "{key:?} on {name}");
            }
            bench.assert_no_id_clash();
        }
    }

    #[test]
    fn one_that_is_off_does_nothing() {
        for (name, small) in SMALL {
            let mut bench = Bench::new(0, move |ui, used| {
                ui.add_enabled_ui(false, |ui| *used += u32::from(small(ui).clicked()));
            });
            assert!(!bench.get(name).enabled, "{name}");
            bench.click(name);
            bench.key(Key::Tab);
            assert_ne!(bench.focused(), name);
            assert_eq!(bench.state, 0, "{name}");
        }
    }

    #[test]
    fn a_chip_says_whether_it_is_on() {
        for on in [true, false] {
            let bench = Bench::new((), move |ui, ()| {
                let look = ChipLook {
                    on,
                    ..ChipLook::default()
                };
                chip(ui, &PAL, "👍", ("👍 3", "Like, 3"), look);
            });
            assert_eq!(bench.get("Like, 3").on, Some(on));
        }
    }

    #[test]
    fn a_long_link_is_cut_inside_its_space_and_named_in_full() {
        let bench = Bench::new((), |ui, ()| {
            ui.set_max_width(120.0);
            link(ui, &PAL, LONG, LONG);
        });
        let room = Rect::from_min_size(Pos2::ZERO, vec2(120.5, 40.0));
        assert!(room.contains_rect(bench.get(LONG).rect));
        assert!(room.contains_rect(bench.text(LONG)));
    }

    /// A scroll area cuts its content right at its edge.
    #[test]
    fn the_ring_is_whole_at_the_edge_of_a_list() {
        let mut bench = Bench::new((), |ui, ()| {
            egui::Frame::NONE.inner_margin(20).show(ui, |ui| {
                ScrollArea::vertical().show(ui, |ui| {
                    chip(ui, &PAL, "👍", ("👍 3", "Like, 3"), ON);
                });
            });
        });
        bench.key(Key::Tab);
        let place = bench.get("Like, 3").rect;
        assert_eq!(place.min, Pos2::new(20.0, 20.0), "it stands in the corner");
        assert_eq!(bench.ring(), Some(place.expand(2.0)));
    }
}
