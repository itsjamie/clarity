//! People: initials on a rounded square, with a presence dot.

use egui::{
    Color32, CornerRadius, FontFamily, FontId, Painter, Pos2, Rect, Response, Sense, Stroke,
    StrokeKind, Ui, Vec2, WidgetInfo, WidgetType,
};
use unicode_segmentation::UnicodeSegmentation as _;

use super::paint::{lighten, surface};
use crate::color_emoji;
use crate::icons::{self, Icon};
use crate::theme::{Palette, medium};

/// What an avatar says about its person.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Presence {
    /// Nothing is known, or it is said elsewhere.
    #[default]
    None,
    Offline,
    Online,
    /// In a call and talking right now.
    Speaking,
}

impl Presence {
    /// In words, for tooltips and assistive technology.
    pub fn text(self) -> Option<&'static str> {
        match self {
            Self::None => None,
            Self::Offline => Some("Offline"),
            Self::Online => Some("Online"),
            Self::Speaking => Some("Speaking"),
        }
    }
}

/// Up to two uppercase initials from a display name, for avatars. Skips words that do not start
/// with a letter or digit, such as "(you)". Falls back to the first sign, which can be an emoji of
/// several chars, and to `?` for a nameless contact.
pub fn initials(name: &str) -> String {
    if let Some(code) = name.trim().strip_prefix("clr-") {
        return code.chars().take(2).collect();
    }
    let letters: String = name
        .split_whitespace()
        .filter_map(|word| word.chars().next())
        .filter(|c| c.is_alphanumeric())
        .take(2)
        .flat_map(char::to_uppercase)
        .collect();
    if letters.is_empty() {
        let mut signs = name.trim().graphemes(true);
        signs.next().unwrap_or("?").to_owned()
    } else {
        letters
    }
}

/// A person: initials, and a presence dot cut out of the lower right corner.
pub fn avatar_with(
    ui: &mut Ui,
    pal: &Palette,
    size: f32,
    name: &str,
    presence: Presence,
) -> Response {
    let (rect, response) = ui.allocate_exact_size(Vec2::splat(size), Sense::hover());
    let spoken = match presence.text() {
        Some(state) => format!("{name}, {}", state.to_lowercase()),
        None => name.to_owned(),
    };
    response.widget_info(|| WidgetInfo::labeled(WidgetType::Image, true, spoken.as_str()));
    if ui.is_rect_visible(rect) {
        let below = surface(ui, pal);
        paint_person(ui.painter(), pal, rect, name, presence, below);
    }
    response
}

/// Nobody knows what this person is called, so the friend code stands where the name would be. All
/// codes start alike, so an initial would say nothing.
fn nameless(name: &str) -> bool {
    clarity_protocol::code::normalize(name).as_deref() == Some(name)
}

/// Paints a person into `rect`, which lies on the opaque color `below`: initials, or a sign for
/// somebody without a name.
pub(crate) fn paint_person(
    painter: &Painter,
    pal: &Palette,
    rect: Rect,
    name: &str,
    presence: Presence,
    below: Color32,
) {
    // One step above what it lies on, also in a selected row on a sheet.
    let base = match below.g() > pal.raised.g() {
        true => below,
        false => pal.raised,
    };
    let fill = lighten(base, 0.09);
    let size = rect.width();
    if nameless(name) {
        paint_square(painter, rect, "", fill, pal.text_bright);
        let sign = Vec2::splat((size * 0.56).max(14.0));
        let sign = Rect::from_center_size(rect.center(), sign);
        icons::paint_on(painter, Icon::Person, sign, pal.text_muted);
    } else {
        paint_square(painter, rect, &initials(name), fill, pal.text_bright);
    }
    match presence {
        Presence::None => {}
        Presence::Speaking => {
            let gap = if size < 40.0 { 1.0 } else { 2.0 };
            painter.rect_stroke(
                rect.expand(gap),
                CornerRadius::same((radius(size) + gap).round() as u8),
                Stroke::new(2.0, pal.green),
                StrokeKind::Outside,
            );
        }
        Presence::Offline | Presence::Online => {
            let dot = (size * 0.31).clamp(7.0, 16.0);
            // Just inside the rounded corner, so that it holds on to the square at every size.
            let corner = radius(size) * (1.0 - std::f32::consts::FRAC_1_SQRT_2);
            let center = rect.right_bottom() - Vec2::splat(corner + dot * 0.08);
            let gap = if size < 24.0 { 1.5 } else { 2.0 };
            painter.circle_filled(center, dot / 2.0 + gap, below);
            if presence == Presence::Online {
                painter.circle_filled(center, dot / 2.0, pal.green);
            } else {
                // A ring and not just a gray dot, to tell the two apart without color.
                let width = (dot * 0.2).max(1.6);
                painter.circle_stroke(
                    center,
                    dot / 2.0 - width / 2.0,
                    Stroke::new(width, pal.text_dim),
                );
            }
        }
    }
}

fn radius(size: f32) -> f32 {
    size * 0.28
}

fn paint_square(painter: &Painter, rect: Rect, initials: &str, bg: Color32, fg: Color32) {
    let size = rect.width();
    painter.rect_filled(rect, CornerRadius::same(radius(size).round() as u8), bg);
    let small = size < 28.0;
    // Two capitals fill the same width as one large one.
    let two = initials.graphemes(true).count() > 1;
    let font = size * if two { 0.4 } else { 0.48 };
    let family = if small {
        medium()
    } else {
        FontFamily::Proportional
    };
    let font = FontId::new(font, family);
    paint_initials(painter, rect.center(), initials, font, fg);
}

/// Paints initials around their middle.
pub(crate) fn paint_initials(
    painter: &Painter,
    middle: Pos2,
    initials: &str,
    font: FontId,
    color: Color32,
) {
    let initials = color_emoji::simple(initials, font, color, f32::INFINITY);
    let initials = painter.layout_job(initials);
    painter.galley(middle - initials.size() / 2.0, initials, color);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn initials_are_letters_or_else_a_whole_sign() {
        for (name, shown) in [
            ("Mara Kovács", "MK"),
            ("Mara (you)", "M"),
            ("🏕️ Weekend crew 🥾", "WC"),
            (" 👩‍🚀👨‍🚀 🏕️", "👩‍🚀"),
            ("(…)", "("),
            (" ", "?"),
            ("clr-JOYG-7DSO", "JO"),
        ] {
            assert_eq!(initials(name), shown, "{name:?}");
        }
    }

    #[test]
    fn only_a_friend_code_is_no_name() {
        assert!(nameless("clr-MARA-MARA"));
        // Eight letters of a code without its beginning are somebody's name.
        for name in ["Jonathan", "Mara Kovács", "clr", ""] {
            assert!(!nameless(name), "{name:?}");
        }
    }
}
