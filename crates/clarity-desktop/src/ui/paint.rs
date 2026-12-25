//! Painting shared by every control, so hover, press and focus look the same everywhere.

use std::{
    borrow::Cow,
    sync::{Arc, LazyLock},
};

use egui::{
    Color32, Context, CornerRadius, FontId, Galley, Key, Pos2, Rect, Response, Stroke, StrokeKind,
    Ui, accesskit,
    epaint::RectShape,
    text::{LayoutJob, TextWrapping},
    vec2,
};

use super::layer::{self, Via};
use crate::{
    color_emoji,
    theme::{CONTROL_RADIUS, Palette, medium},
};

/// How a control is being used right now, read once from its response.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct Look {
    /// 0 at rest, 1 under the pointer. Eases between the two.
    pub hover: f32,
    pub pressed: bool,
}

impl Look {
    /// A control stays lit while the menu it opened is open.
    pub fn of(ui: &Ui, response: &Response) -> Self {
        #[cfg(debug_assertions)]
        if let Some(posed) = super::gallery::posed(ui.ctx()) {
            return posed.look;
        }
        let lit = response.hovered() || super::menu::is_open(response);
        Self {
            hover: ease(ui, response.id.with("hover"), lit),
            pressed: response.is_pointer_button_down_on() && response.hovered(),
        }
    }
}

/// Moves between 0 and 1 in the time the app style allows, which is none with reduced motion.
pub(crate) fn ease(ui: &Ui, id: egui::Id, on: bool) -> f32 {
    ui.ctx()
        .animate_bool_with_time(id, on, ui.style().animation_time)
}

/// Whether things may move by themselves. The app sets `animation_time` to zero when the system
/// asks for less motion.
pub(crate) fn moves(ui: &Ui) -> bool {
    ui.style().animation_time > 0.0
}

/// Moves a color toward white. It stays as opaque as it is.
pub(crate) fn lighten(c: Color32, amount: f32) -> Color32 {
    // The channels are stored multiplied with alpha, so there white is as high as alpha.
    let white = f32::from(c.a());
    let f = |v: u8| (f32::from(v) + (white - f32::from(v)) * amount).round() as u8;
    Color32::from_rgba_premultiplied(f(c.r()), f(c.g()), f(c.b()), c.a())
}

/// The opaque color below the next widget.
pub(crate) fn surface(ui: &Ui, pal: &Palette) -> Color32 {
    pal.window.blend(ui.stack().bg_color())
}

/// A fill that stands out from its surface by one step. `raised` everywhere except on itself.
pub(crate) fn step_up(pal: &Palette, surface: Color32) -> Color32 {
    if surface == pal.raised {
        lighten(pal.raised, 0.08)
    } else {
        pal.raised
    }
}

/// Text and icons on a red fill. White does not reach 4.5 to 1 on it.
pub(crate) fn on_red(pal: &Palette) -> Color32 {
    pal.page
}

/// The font of labels on controls.
pub(crate) fn control_font(size: f32) -> FontId {
    FontId::new(size, medium())
}

/// One line of text, cut with an ellipsis where it would be wider than `width`.
pub(crate) fn line(ui: &Ui, text: &str, font: FontId, color: Color32, width: f32) -> Arc<Galley> {
    let mut job = color_emoji::simple(text, font, color, f32::INFINITY);
    job.break_on_newline = false;
    let whole = ui.painter().layout_job(job.clone());
    if whole.size().x <= width {
        return whole;
    }
    ui.painter().layout_job(LayoutJob {
        wrap: TextWrapping::truncate_at_width(width.max(0.0)),
        ..job
    })
}

/// `text` with "…" in place of as much of its middle as has to go before it `fits`.
pub(crate) fn shortened(text: &str, fits: impl Fn(&str) -> bool) -> Cow<'_, str> {
    if fits(text) {
        return text.into();
    }
    let letters: Vec<_> = text.chars().collect();
    let keep = |count: usize| {
        let (start, end) = letters.split_at(count / 2);
        let end = &end[end.len() - (count - start.len())..];
        String::from_iter(start.iter().chain(&['…']).chain(end))
    };
    let (mut fitting, mut wide) = (0, letters.len());
    while wide - fitting > 1 {
        let count = (fitting + wide) / 2;
        match fits(&keep(count)) {
            true => fitting = count,
            false => wide = count,
        }
    }
    keep(fitting).into()
}

/// Text on as many lines as it needs within the width that `job` wraps at. When there would be next
/// to nothing on the last line, the lines above let go of a word or two.
pub(crate) fn paragraph(ui: &Ui, job: LayoutJob) -> Arc<Galley> {
    let widest = job.wrap.max_width;
    let mut galley = ui.painter().layout_job(job);
    let lines = galley.rows.len();
    let mut width = widest;
    while let [.., above, last] = &*galley.rows
        && !above.ends_with_newline
        && last.size.x < widest / 4.0
    {
        let longest = galley.rows.iter().map(|row| row.size.x).fold(0.0, f32::max);
        width = longest.min(width) - 1.0;
        let mut job = LayoutJob::clone(&galley.job);
        job.wrap.max_width = width;
        let tried = ui.painter().layout_job(job);
        if width < widest * 0.7 || tried.rows.len() > lines {
            break;
        }
        galley = tried;
    }
    galley
}

/// Paints one line with its middle on `left`. The cap height of Space Grotesk is centered in its
/// line box, so this is the optical middle too.
pub(crate) fn put(ui: &Ui, left: Pos2, line: Arc<Galley>) {
    text_at(ui, left - vec2(0.0, line.size().y / 2.0), line);
}

/// Paints text in the color it was laid out with.
pub(crate) fn text_at(ui: &Ui, left_top: Pos2, text: Arc<Galley>) {
    let color = text.job.sections[0].format.color;
    ui.painter().galley(left_top, text, color);
}

/// The outline of something editable. It must still be visible against the lightest menu,
/// unlike a divider or the line around a read-only code.
pub(super) fn input_edge(pal: &Palette) -> Color32 {
    pal.text_faint.gamma_multiply(0.9)
}

/// The box of a text field, a segmented control or a code to copy, darker than what is around it.
/// Fill and line are one shape, because then the line lies on what is around the box. On the dark
/// fill it would come out in the color of a card, where nobody could see it.
pub(crate) fn well(pal: &Palette, rect: Rect, line: Color32) -> RectShape {
    RectShape::new(
        rect,
        CornerRadius::same(CONTROL_RADIUS),
        pal.input,
        Stroke::new(1.0, line),
        StrokeKind::Inside,
    )
}

static RING: LazyLock<Color32> = LazyLock::new(|| Palette::clarity().accent);

/// The keyboard focus ring: 2 thick, 2 outside `rect`. Shows only while the response has focus and
/// the keyboard was used last, so a mouse click never leaves a ring behind. For something that
/// touches its neighbors, pass its rect shrunk by 4 to get the ring inside.
pub fn focus_ring(ui: &Ui, rect: Rect, radius: f32, response: &Response) {
    if keyboard_focus(ui, response) {
        ring(ui, rect.expand(2.0), radius + 2.0);
    }
}

/// The ring for full-width rows, which touch their neighbors: just inside the edge.
pub(crate) fn inner_ring(ui: &Ui, rect: Rect, radius: f32, response: &Response) {
    if keyboard_focus(ui, response) {
        ring(ui, rect.shrink(2.0), radius - 2.0);
    }
}

pub(crate) fn ring(ui: &Ui, rect: Rect, radius: f32) {
    // Scroll areas clip close to their content, which would cut the ring.
    let mut painter = ui.painter().clone();
    painter.set_clip_rect(ui.clip_rect().expand(4.0));
    painter.rect_stroke(
        rect,
        CornerRadius::same(radius.max(0.0).round() as u8),
        Stroke::new(2.0, *RING),
        StrokeKind::Outside,
    );
}

pub(crate) fn keyboard_focus(ui: &Ui, response: &Response) -> bool {
    #[cfg(debug_assertions)]
    if let Some(posed) = super::gallery::posed(ui.ctx()) {
        return posed.focus;
    }
    response.has_focus() && layer::by_keyboard(ui.ctx())
}

/// Whether Tab is moving focus in this pass, on or back.
pub(crate) fn tabbing(ui: &Ui) -> bool {
    ui.input(|input| input.key_pressed(Key::Tab))
}

/// Whether a key moves the focus in this pass. It can only go to what this pass draws.
pub(crate) fn moves_focus(ui: &Ui) -> bool {
    let arrows = [
        Key::ArrowUp,
        Key::ArrowDown,
        Key::ArrowLeft,
        Key::ArrowRight,
    ];
    // While somebody writes, the arrows move the cursor.
    let travels = !ui.ctx().text_edit_focused();
    let pressed = |input: &egui::InputState| arrows.iter().any(|key| input.key_pressed(*key));
    tabbing(ui) || (travels && ui.input(pressed))
}

/// Whether Shift+Tab is moving focus in this pass. Controls that only show on hover must exist now,
/// or going back would skip them.
pub(crate) fn tabbing_back(ui: &Ui) -> bool {
    tabbing(ui) && ui.input(|input| input.modifiers.shift_only())
}

pub(crate) fn via(ctx: &Context) -> Via {
    layer::with(ctx, |_, via| via)
}

/// Things every control does with its response: scroll to keyboard focus and show the hand.
pub(crate) fn finish(ui: &Ui, response: Response) -> Response {
    if response.gained_focus() && layer::by_keyboard(ui.ctx()) {
        response.scroll_to_me(None);
    }
    response.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// Adds what `WidgetInfo` cannot say to the accessibility node of a widget. `write` runs while egui
/// is locked, like the closure of `widget_info`, so reading anything from egui in it hangs the app
/// for everyone who uses a screen reader.
pub(crate) fn describe(response: &Response, write: impl FnOnce(&mut accesskit::Node)) {
    response.ctx.accesskit_node_builder(response.id, write);
}

/// egui marks every choice as toggled. Assistive technology recognizes a list option by its
/// selection state, including the options that aren't selected.
pub(super) fn list_option(response: &Response, selected: bool) {
    describe(response, |node| {
        node.set_role(accesskit::Role::ListBoxOption);
        node.clear_toggled();
        node.set_selected(selected);
    });
}

/// The same for everything in `ui` together: a dialog, a menu. Call it when `ui` has its content.
pub(crate) fn describe_layer(ui: &Ui, write: impl FnOnce(&mut accesskit::Node)) {
    let rect = bounds(ui.min_rect());
    ui.ctx().accesskit_node_builder(ui.unique_id(), |node| {
        node.set_bounds(rect);
        write(node);
    });
}

pub(crate) fn bounds(rect: Rect) -> accesskit::Rect {
    accesskit::Rect {
        x0: rect.left().into(),
        y0: rect.top().into(),
        x1: rect.right().into(),
        y1: rect.bottom().into(),
    }
}

/// Lets a screen reader jump to a title.
pub(crate) fn describe_heading(response: &Response, title: &str) {
    describe(response, |node| {
        node.set_role(accesskit::Role::Heading);
        node.set_label(title);
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::testing::contrast;

    #[test]
    fn a_lighter_wash_lets_as_much_through_as_before() {
        let wash = Color32::from_rgb(200, 40, 40).gamma_multiply(0.5);
        let lighter = lighten(wash, 0.5);
        assert_eq!(lighter.a(), wash.a());
        assert!(lighter.r() > wash.r() && lighter.g() > wash.g());
        assert_eq!(lighten(wash, 1.0), Color32::from_white_alpha(wash.a()));
        assert_eq!(lighten(Color32::TRANSPARENT, 1.0), Color32::TRANSPARENT);
    }

    #[test]
    fn a_long_text_keeps_as_much_of_its_start_and_its_end_as_fits() {
        let within = |room: usize| move |text: &str| text.chars().count() <= room;
        let path = "C:/Users/Zoë/Downloads/map.png";
        assert_eq!(shortened(path, within(30)), path);
        assert_eq!(shortened(path, within(29)), "C:/Users/Zoë/D…nloads/map.png");
        assert_eq!(shortened(path, within(10)), "C:/U…p.png");
        assert_eq!(shortened(path, within(2)), "…g");
        assert_eq!(shortened(path, within(0)), "…");
        assert_eq!(shortened("", within(0)), "");
    }

    #[test]
    fn every_text_color_can_be_read_on_every_surface() {
        let pal = Palette::clarity();
        let surfaces = [
            pal.page,
            pal.panel,
            pal.window,
            pal.card,
            pal.card_alt,
            pal.raised,
            pal.input,
            pal.stage,
        ];
        let colors = [
            pal.text_bright,
            pal.text,
            pal.text_muted,
            pal.text_dim,
            pal.accent_text,
            pal.green,
            pal.amber,
        ];
        for surface in surfaces {
            for color in colors {
                let read = contrast(color, surface);
                assert!(read >= 4.5, "{color:?} on {surface:?} is {read}");
            }
        }
        assert!(contrast(on_red(&pal), pal.red) >= 4.5);
        assert!(contrast(pal.on_accent, pal.accent) >= 4.5);
    }
}
