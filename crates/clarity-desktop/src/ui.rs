//! Reusable pieces of the Clarity visual language — avatars, pills, status
//! dots, section labels, and the button styles — so screens read as
//! composition rather than raw painting.

use egui::{
    Align, Color32, CornerRadius, FontFamily, FontId, Frame, Margin, Pos2, Rect, Response,
    RichText, Sense, Shape, Stroke, Ui, Vec2, pos2, vec2,
};

use crate::theme::{
    BUTTON_PADDING, BUTTON_TEXT, CARD_RADIUS, CONTROL_RADIUS, NEUTRAL_TEXT, Palette, bold, medium,
    mono,
};

/// Proportional text (Space Grotesk regular) at a size and color.
pub fn text(s: impl Into<String>, size: f32, color: Color32) -> RichText {
    RichText::new(s)
        .font(FontId::new(size, FontFamily::Proportional))
        .color(color)
}

/// Medium-weight text — names, labels, emphasis (Space Grotesk 500).
pub fn strong(s: impl Into<String>, size: f32, color: Color32) -> RichText {
    RichText::new(s)
        .font(FontId::new(size, medium()))
        .color(color)
}

/// Bold text — headings (Space Grotesk 700).
pub fn heading(s: impl Into<String>, size: f32, color: Color32) -> RichText {
    RichText::new(s)
        .font(FontId::new(size, bold()))
        .color(color)
}

/// Monospace text — the design's IBM Plex Mono for codes, metrics, labels.
pub fn mono_text(s: impl Into<String>, size: f32, color: Color32) -> RichText {
    RichText::new(s)
        .font(FontId::new(size, mono()))
        .color(color)
}

/// An uppercase, letter-spaced mono section label like "LIVE NOW".
pub fn section_label(ui: &mut Ui, pal: &Palette, label: &str, trailing: Option<&str>) {
    ui.horizontal(|ui| {
        ui.label(strong(label, 14.0, pal.text_bright));
        if let Some(t) = trailing {
            ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                ui.label(strong(t, 12.0, pal.text_muted));
            });
        }
    });
}

/// A rounded square avatar with initials.
pub fn avatar(ui: &mut Ui, size: f32, initials: &str, bg: Color32, fg: Color32) -> Response {
    let (rect, resp) = ui.allocate_exact_size(Vec2::splat(size), Sense::hover());
    let p = ui.painter();
    p.rect_filled(rect, CornerRadius::same((size * 0.28) as u8), bg);
    p.text(
        rect.center(),
        egui::Align2::CENTER_CENTER,
        initials,
        FontId::new(size * 0.42, FontFamily::Proportional),
        fg,
    );
    resp
}

/// A small filled circle — the design's presence/quality dots.
pub fn status_dot(ui: &mut Ui, diameter: f32, color: Color32) {
    let (rect, _) = ui.allocate_exact_size(Vec2::splat(diameter), Sense::hover());
    ui.painter()
        .circle_filled(rect.center(), diameter / 2.0, color);
}

/// A card container: rounded panel with a subtle border, the design's base
/// surface for grouped content.
pub fn card<R>(
    ui: &mut Ui,
    fill: Color32,
    border: Color32,
    inner: Margin,
    add: impl FnOnce(&mut Ui) -> R,
) -> R {
    Frame::NONE
        .fill(fill)
        .stroke(Stroke::new(1.0_f32, border))
        .corner_radius(CornerRadius::same(CARD_RADIUS))
        .inner_margin(inner)
        .show(ui, add)
        .inner
}

/// The primary violet action button.
pub fn accent_button(ui: &mut Ui, pal: &Palette, label: &str, min_height: f32) -> Response {
    filled_button(
        ui,
        label,
        pal.on_accent,
        pal.accent,
        pal.accent,
        min_height,
        BUTTON_TEXT,
    )
}

/// A neutral raised button ("Join by link", "Join").
pub fn neutral_button(ui: &mut Ui, pal: &Palette, label: &str, min_height: f32) -> Response {
    filled_button(
        ui,
        label,
        pal.text,
        pal.raised,
        pal.border_strong,
        min_height,
        NEUTRAL_TEXT,
    )
}

#[allow(dead_code)]
/// A transparent, bordered button ("Theatre", "Diagnostics").
pub fn outline_button(ui: &mut Ui, pal: &Palette, label: &str, min_height: f32) -> Response {
    filled_button(
        ui,
        label,
        pal.text_muted,
        Color32::TRANSPARENT,
        pal.border,
        min_height,
        12.0,
    )
}

fn filled_button(
    ui: &mut Ui,
    label: &str,
    fg: Color32,
    fill: Color32,
    border: Color32,
    min_height: f32,
    size: f32,
) -> Response {
    let padding = vec2(BUTTON_PADDING, 0.0);
    let galley = ui
        .painter()
        .layout_no_wrap(label.to_owned(), FontId::new(size, medium()), fg);
    let desired = vec2(galley.size().x + padding.x * 2.0, min_height);
    let (rect, resp) = ui.allocate_exact_size(desired, Sense::click());
    let hovered = resp.hovered();
    let bg = if hovered && fill != Color32::TRANSPARENT {
        lighten(fill, 0.06)
    } else if hovered {
        Color32::from_rgba_unmultiplied(255, 255, 255, 16)
    } else {
        fill
    };
    let p = ui.painter();
    p.rect(
        rect,
        CornerRadius::same(CONTROL_RADIUS),
        bg,
        Stroke::new(1.0_f32, border),
        egui::StrokeKind::Inside,
    );
    p.galley(rect.center() - galley.size() / 2.0, galley, fg);
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
}

pub(crate) fn lighten(c: Color32, amount: f32) -> Color32 {
    let f = |v: u8| {
        ((v as f32) + (255.0 - v as f32) * amount)
            .round()
            .min(255.0) as u8
    };
    Color32::from_rgba_unmultiplied(f(c.r()), f(c.g()), f(c.b()), c.a())
}

#[allow(dead_code)]
/// A full-width vertical separator line at the given color.
pub fn v_divider(ui: &mut Ui, height: f32, color: Color32) {
    let (rect, _) = ui.allocate_exact_size(vec2(1.0, height), Sense::hover());
    ui.painter().rect_filled(rect, CornerRadius::ZERO, color);
}

/// A form field's label — the medium-weight caption sitting above an input.
pub fn field_label(ui: &mut Ui, pal: &Palette, label: &str) {
    ui.label(strong(label, 13.0, pal.text_muted));
}

/// Up to two uppercase initials from a display name, for avatars. Falls back to
/// `?` for a nameless contact.
pub fn initials(name: &str) -> String {
    let letters: String = name
        .split_whitespace()
        .filter_map(|word| word.chars().next())
        .take(2)
        .map(|c| c.to_ascii_uppercase())
        .collect();
    if letters.is_empty() {
        "?".to_owned()
    } else {
        letters
    }
}

/// An editable single-line text field with the app's field styling (page-filled
/// rounded box, accent focus). Returns the `TextEdit` response so callers can
/// react to `changed()`/`lost_focus()`. `mono_face` selects IBM Plex Mono for
/// codes and URLs.
pub fn text_field(
    ui: &mut Ui,
    pal: &Palette,
    buffer: &mut String,
    hint: &str,
    height: f32,
    font_size: f32,
    mono_face: bool,
) -> Response {
    let family = if mono_face {
        mono()
    } else {
        FontFamily::Proportional
    };
    let mut response = None;
    ui.scope(|ui| {
        let v = ui.visuals_mut();
        v.extreme_bg_color = pal.input;
        v.widgets.inactive.bg_stroke = Stroke::new(1.0, pal.border);
        v.widgets.hovered.bg_stroke = Stroke::new(1.0, pal.border_strong);
        v.widgets.active.bg_stroke = Stroke::new(1.0, pal.accent.gamma_multiply(0.7));
        v.widgets.inactive.corner_radius = CornerRadius::same(CONTROL_RADIUS);
        v.widgets.hovered.corner_radius = CornerRadius::same(CONTROL_RADIUS);
        v.widgets.active.corner_radius = CornerRadius::same(CONTROL_RADIUS);
        let vertical = ((height - font_size) / 2.0).round().clamp(4.0, 24.0) as i8;
        let edit = egui::TextEdit::singleline(buffer)
            .hint_text(hint)
            .desired_width(f32::INFINITY)
            .min_size(vec2(0.0, height))
            .vertical_align(Align::Center)
            .margin(Margin::symmetric(13, vertical))
            .font(FontId::new(font_size, family))
            .text_color(pal.text_bright)
            .background_color(pal.input);
        response = Some(ui.add(edit));
    });
    response.expect("text field always produces a response")
}

/// Settings switches share a single click and keyboard target with their label.
pub fn switch_row(ui: &mut Ui, pal: &Palette, checked: bool, title: &str, sub: &str) -> bool {
    let width = ui.available_width();
    let wrap = (width - 58.0).max(1.0);
    let label = ui.painter().layout(
        title.into(),
        egui::FontId::proportional(14.0),
        pal.text_bright,
        wrap,
    );
    let hint = ui.painter().layout(
        sub.into(),
        egui::FontId::proportional(12.5),
        pal.text_dim,
        wrap,
    );
    let height = label.size().y
        + if sub.is_empty() {
            0.0
        } else {
            4.0 + hint.size().y
        };
    let (rect, response) =
        ui.allocate_exact_size(vec2(width, height.max(24.0) + 8.0), Sense::click());
    let response = response.on_hover_cursor(egui::CursorIcon::PointingHand);
    response.widget_info(|| {
        egui::WidgetInfo::selected(egui::WidgetType::Checkbox, ui.is_enabled(), checked, title)
    });
    let top = egui::pos2(rect.left(), rect.center().y - height / 2.0);
    let painter = ui.painter();
    let below = top + vec2(0.0, label.size().y + 4.0);
    painter.galley(top, label, pal.text);
    if !sub.is_empty() {
        painter.galley(below, hint, pal.text_dim);
    }
    let center = rect.right_center() - vec2(20.0, 0.0);
    let track = egui::Rect::from_center_size(center, vec2(40.0, 22.0));
    painter.rect_filled(
        track,
        11,
        if checked {
            pal.accent
        } else {
            pal.border_strong
        },
    );
    if response.hovered() || response.has_focus() {
        painter.rect_stroke(
            track.expand(2.0),
            13,
            Stroke::new(1.0, pal.accent),
            egui::StrokeKind::Outside,
        );
    }
    painter.circle_filled(
        center + vec2(if checked { 9.0 } else { -9.0 }, 0.0),
        8.0,
        if checked {
            pal.on_accent
        } else {
            pal.text_bright
        },
    );
    response.clicked()
}

/// Shared labeled selector with a bounded, scrollable menu for long device lists.
pub fn settings_select(
    ui: &mut Ui,
    pal: &Palette,
    id: &str,
    label: &str,
    value: &str,
    menu: impl FnOnce(&mut Ui),
) {
    ui.vertical(|ui| {
        ui.spacing_mut().item_spacing.y = 7.0;
        field_label(ui, pal, label);
        ui.spacing_mut().interact_size.y = 40.0;
        ui.spacing_mut().button_padding.x = 12.0;
        ui.visuals_mut().widgets.inactive.weak_bg_fill = pal.window;
        egui::ComboBox::from_id_salt(id)
            .width(ui.available_width())
            .truncate()
            .selected_text(text(value, 13.0, pal.text_bright))
            .show_ui(ui, |ui| {
                ui.spacing_mut().interact_size.y = 30.0;
                ui.spacing_mut().item_spacing.y = 3.0;
                menu(ui);
            });
    });
}

/// A small downward chevron, painted because the ▾ glyph is absent from the
/// bundled fonts. `center` is the triangle's centroid.
pub fn chevron_down(painter: &egui::Painter, center: Pos2, color: Color32) {
    let (w, h) = (9.0, 5.0);
    painter.add(Shape::convex_polygon(
        vec![
            center + vec2(-w / 2.0, -h / 2.0),
            center + vec2(w / 2.0, -h / 2.0),
            center + vec2(0.0, h / 2.0),
        ],
        color,
        Stroke::NONE,
    ));
}

/// Fills `outer` except for `hole`, which stays unpainted, using up to four
/// axis-aligned rectangles (above, below, left of, and right of the hole).
/// The native video path uses this to keep a region of the window transparent
/// so the subsurface below shows through.
pub fn fill_around(painter: &egui::Painter, outer: Rect, hole: Rect, color: Color32) {
    let hole = hole.intersect(outer);
    if !hole.is_positive() {
        painter.rect_filled(outer, CornerRadius::ZERO, color);
        return;
    }
    let band = |min: Pos2, max: Pos2| {
        let rect = Rect::from_min_max(min, max);
        if rect.is_positive() {
            painter.rect_filled(rect, CornerRadius::ZERO, color);
        }
    };
    band(outer.left_top(), pos2(outer.right(), hole.top()));
    band(pos2(outer.left(), hole.bottom()), outer.right_bottom());
    band(
        pos2(outer.left(), hole.top()),
        pos2(hole.left(), hole.bottom()),
    );
    band(
        pos2(hole.right(), hole.top()),
        pos2(outer.right(), hole.bottom()),
    );
}

/// Fills `rect` with the design's diagonal two-tone hatch, approximating its
/// `repeating-linear-gradient` screen-share placeholder. `band` is the stripe
/// width; the second tone `b` is painted over the base `a`.
pub fn paint_hatch(painter: &egui::Painter, rect: Rect, a: Color32, b: Color32, band: f32) {
    painter.rect_filled(rect, CornerRadius::ZERO, a);
    let mut clip = painter.clone();
    clip.set_clip_rect(rect);
    let step = band * 2.0;
    let slant = rect.height();
    let mut x = rect.left() - slant;
    while x < rect.right() + slant {
        clip.add(Shape::convex_polygon(
            vec![
                pos2(x, rect.bottom()),
                pos2(x + band, rect.bottom()),
                pos2(x + band + slant, rect.top()),
                pos2(x + slant, rect.top()),
            ],
            b,
            Stroke::NONE,
        ));
        x += step;
    }
}

/// Upload only the latest frame. The view owns the texture, whose actual
/// dimensions determine when it can be updated in place.
pub fn upload_frame(
    ctx: &egui::Context,
    label: &'static str,
    frames: &clarity_client::FrameSink,
    texture: &mut Option<egui::TextureHandle>,
    frame_size: &mut Option<(u32, u32)>,
) {
    let frame = frames.lock().expect("frame lock").take();
    let Some(frame) = frame else { return };
    let size = [frame.width as usize, frame.height as usize];
    let image = egui::ColorImage::from_rgba_unmultiplied(size, &frame.data);
    let options = egui::TextureOptions::LINEAR;
    match texture {
        Some(handle) if handle.size() == size => handle.set(image, options),
        _ => *texture = Some(ctx.load_texture(label, image, options)),
    }
    *frame_size = Some((frame.width, frame.height));
}
