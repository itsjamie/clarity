//! What the app says back: loading, copied, banners and empty views.

use egui::{
    Align, Color32, CornerRadius, Id, Layout, Pos2, Rect, Response, Sense, Stroke, Ui, UiBuilder,
    Vec2, WidgetInfo, WidgetType, accesskit, pos2, vec2,
};

use super::{
    button::{Button, IconButton, Kind, Size},
    paint, place, text,
};
use crate::{
    color_emoji,
    icons::{self, Icon},
    theme::{CONTROL_RADIUS, NEUTRAL_TEXT, Palette, medium, mono},
};

/// A small turning arc. Say in words what is going on next to it.
pub fn spinner(ui: &mut Ui, pal: &Palette, size: f32) {
    let (rect, response) = ui.allocate_exact_size(Vec2::splat(size), Sense::hover());
    response.widget_info(|| WidgetInfo::labeled(WidgetType::ProgressIndicator, true, "Loading"));
    if ui.is_rect_visible(rect) {
        paint_spinner(ui, rect.center(), size, pal.text_muted);
    }
}

pub(crate) fn paint_spinner(ui: &Ui, center: Pos2, size: f32, color: Color32) {
    use std::f32::consts::TAU;
    let width = (size / 8.0).clamp(1.6, 2.5);
    let radius = size / 2.0 - width / 2.0 - 0.5;
    let painter = ui.painter();
    painter.circle_stroke(
        center,
        radius,
        Stroke::new(width, color.gamma_multiply(0.24)),
    );
    // Standing still, three quarters of a ring still read as "in progress".
    let (start, sweep) = if paint::moves(ui) {
        ui.ctx().request_repaint();
        let turn = ui.input(|input| (input.time * 1.1).fract()) as f32;
        (turn * TAU, 0.28 * TAU)
    } else {
        (-0.25 * TAU, 0.7 * TAU)
    };
    let points = (0..=20)
        .map(|step| start + sweep * step as f32 / 20.0)
        .map(|angle| center + radius * vec2(angle.cos(), angle.sin()))
        .collect();
    painter.add(egui::Shape::line(points, Stroke::new(width, color)));
}

/// Placeholder rows for a list whose content is not known yet.
pub fn skeleton(ui: &mut Ui, pal: &Palette, lines: usize) {
    const ROW: f32 = 32.0;
    let size = vec2(ui.available_width(), ROW * lines as f32);
    let (rect, response) = ui.allocate_exact_size(size, Sense::hover());
    response.widget_info(|| WidgetInfo::labeled(WidgetType::ProgressIndicator, true, "Loading"));
    if !ui.is_rect_visible(rect) {
        return;
    }
    let fill = skeleton_fill(ui, pal);
    // Uneven lengths read as text. Equal ones read as a table.
    const LENGTHS: [f32; 5] = [0.62, 0.44, 0.74, 0.52, 0.36];
    for line in 0..lines {
        let middle = rect.top() + ROW * (line as f32 + 0.5);
        let square = Rect::from_center_size(pos2(rect.left() + 20.0, middle), Vec2::splat(20.0));
        ui.painter().rect_filled(square, 6, fill);
        let start = rect.left() + 40.0;
        let length = (rect.right() - start - 8.0).max(0.0) * LENGTHS[line % LENGTHS.len()];
        let bar = Rect::from_center_size(pos2(start + length / 2.0, middle), vec2(length, 10.0));
        ui.painter().rect_filled(bar, 5, fill);
    }
}

/// The color of a placeholder, for a shape that [`skeleton`] does not have.
pub fn skeleton_fill(ui: &Ui, pal: &Palette) -> Color32 {
    let glow = if paint::moves(ui) {
        ui.ctx()
            .request_repaint_after(std::time::Duration::from_millis(50));
        let time = ui.input(|input| input.time);
        0.75 + 0.25 * (time * 2.6).sin() as f32
    } else {
        1.0
    };
    pal.text_dim.gamma_multiply(0.16 * glow)
}

/// How much of something there is now, such as the level of a sound: a thin line, `share` of it
/// filled. `text` says the same in words.
pub fn meter(ui: &mut Ui, pal: &Palette, name: &str, share: f32, text: &str) -> Response {
    const HEIGHT: f32 = 6.0;
    let size = vec2(ui.available_width(), HEIGHT);
    let (rect, response) = ui.allocate_exact_size(size, Sense::hover());
    response.widget_info(|| WidgetInfo::labeled(WidgetType::ProgressIndicator, true, name));
    paint::describe(&response, |node| {
        node.set_role(accesskit::Role::Meter);
        node.set_label(name);
        node.set_value(text);
    });
    let radius = HEIGHT / 2.0;
    ui.painter().rect_filled(rect, radius, pal.input);
    if share > 0.0 {
        // Never shorter than a dot, or its ends would not be round.
        let width = (rect.width() * share.min(1.0)).max(HEIGHT);
        let filled = Rect::from_min_size(rect.min, vec2(width, HEIGHT));
        ui.painter().rect_filled(filled, radius, pal.green);
    }
    response
}

/// What a copy button says once it has done its work, and for how long.
const DONE: &str = "Copied";
const COPIED_FOR: f64 = 2.0;

/// Whether a copy button has just been used.
///
/// - `Ready` becomes `Copied` when the button is used.
/// - `Copied` becomes `Ready` again when its time is over. Using the button again starts over.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
enum Copying {
    #[default]
    Ready,
    Copied {
        until: f64,
    },
}

impl Copying {
    fn next(self, used: bool, now: f64) -> Self {
        match self {
            _ if used => Self::Copied {
                until: now + COPIED_FOR,
            },
            Self::Copied { until } if now < until => self,
            _ => Self::Ready,
        }
    }
}

/// Copies `text` when `used`. Returns whether the control with this id did so a moment ago.
fn copied(ui: &Ui, id: Id, used: bool, text: &str) -> bool {
    let id = id.with("copied");
    let now = ui.input(|input| input.time);
    let state = ui
        .data(|data| data.get_temp::<Copying>(id))
        .unwrap_or_default()
        .next(used, now);
    ui.data_mut(|data| data.insert_temp(id, state));
    if used {
        ui.ctx().copy_text(text.to_owned());
    }
    match state {
        Copying::Ready => false,
        Copying::Copied { until } => {
            ui.ctx()
                .request_repaint_after(std::time::Duration::from_secs_f64(until - now));
            true
        }
    }
}

/// A button that copies `text`. It says "Copied" for two seconds and keeps its width.
#[must_use = "call show"]
pub struct CopyButton<'a> {
    label: &'a str,
    text: &'a str,
    kind: Kind,
    size: Size,
    icon_only: bool,
    about: &'a str,
}

impl<'a> CopyButton<'a> {
    pub fn new(label: &'a str, text: &'a str) -> Self {
        Self {
            label,
            text,
            kind: Kind::Neutral,
            size: Size::Regular,
            icon_only: false,
            about: "",
        }
    }

    pub fn kind(mut self, kind: Kind) -> Self {
        self.kind = kind;
        self
    }

    pub fn size(mut self, size: Size) -> Self {
        self.size = size;
        self
    }

    /// How wide it is with its words, whichever they are.
    pub fn natural(&self, ui: &Ui) -> f32 {
        let button = |label| Button::new(label).icon(Icon::Copy).size(self.size);
        button(self.label).natural(ui).max(button(DONE).natural(ui))
    }

    /// Only the copy icon, with the label as its tooltip.
    pub fn icon_only(mut self) -> Self {
        self.icon_only = true;
        self
    }

    /// What it copies, when the label does not say it, see [`Button::about`].
    pub fn about(mut self, what: &'a str) -> Self {
        self.about = what;
        self
    }

    pub fn show(self, ui: &mut Ui, pal: &Palette) -> Response {
        let id = ui.next_auto_id();
        // Before drawing, so the answer shows in the pass that copies.
        let used = ui
            .ctx()
            .read_response(id)
            .is_some_and(|response| response.clicked());
        let done = copied(ui, id, used, self.text);
        let (icon, label) = if done {
            (Icon::Check, DONE)
        } else {
            (Icon::Copy, self.label)
        };
        let response = if self.icon_only {
            IconButton::new(icon, label)
                .size(self.size.height())
                .kind(self.kind)
                .show(ui, pal)
        } else {
            let widest = self.natural(ui);
            Button::new(label)
                .icon(icon)
                .kind(self.kind)
                .size(self.size)
                .min_width(widest)
                .about(self.about)
                .show(ui, pal)
        };
        debug_assert_eq!(response.id, id, "the button takes the next id");
        if done {
            heard(&response);
        }
        response
    }
}

/// Somebody who listens hears this message when it comes, and at once if something went wrong.
pub(super) fn announce(words: &Response, tone: Tone, message: &str) {
    let (role, live) = match tone {
        Tone::Error => (accesskit::Role::Alert, accesskit::Live::Assertive),
        Tone::Info | Tone::Warning => (accesskit::Role::Status, accesskit::Live::Polite),
    };
    paint::describe(words, |node| {
        node.set_role(role);
        node.set_label(message);
        node.set_live(live);
    });
}

/// Says something to somebody who listens, when there is nothing to see for it. New words under the
/// same `key` are heard, too.
pub fn hear(ui: &Ui, key: impl egui::AsIdSalt, words: &str) {
    let corner = egui::Rect::from_min_size(ui.max_rect().min, Vec2::splat(1.0));
    let node = ui.interact(corner, ui.id().with(key), Sense::hover());
    node.widget_info(|| WidgetInfo::labeled(WidgetType::Label, true, words));
    heard(&node);
}

/// Somebody who listens hears these words when they appear, without looking for them. That can also
/// be a part of the ui with several lines in it.
pub fn heard(words: &Response) {
    paint::describe(words, |node| node.set_live(accesskit::Live::Polite));
}

/// A code or a link that copies itself when it is used, for places too small for a button. `label`
/// says what that does: "Copy friend code". It says "Copied" for two seconds and keeps its width.
/// A copy icon shows whenever there is room for it beside the whole text. In a centered
/// layout the text is in the middle, not the text with its icon.
pub fn copy_text(ui: &mut Ui, pal: &Palette, label: &str, text: &str) -> Response {
    const HEIGHT: f32 = 18.0;
    const ICON: f32 = 12.0;
    const GAP: f32 = 5.0;
    let font = egui::FontId::new(11.5, mono());
    let whole = paint::line(ui, text, font.clone(), pal.text_dim, f32::INFINITY);
    let before = match ui.layout().horizontal_placement() {
        Align::Center => GAP + ICON,
        Align::Min | Align::Max => 0.0,
    };
    let natural = before + whole.size().x + GAP + ICON;
    let width = natural.min(ui.available_width());
    // Keep the two lines of the profile together. The space above and below this line is
    // part of the target too, so a click anywhere in its 24-point height copies the code.
    let size = vec2(width, HEIGHT);
    let (id, outer) = ui.allocate_space(size);
    let rect = ui.layout().align_size_within_rect(size, outer);
    let target = rect.expand2(vec2(0.0, (24.0 - HEIGHT) / 2.0));
    let response = ui.interact(target, id, Sense::click());
    let done = copied(ui, response.id, response.clicked(), text);
    let name = if done { DONE } else { label };
    let enabled = ui.is_enabled();
    response.widget_info(|| WidgetInfo::labeled(WidgetType::Button, enabled, name));
    paint::describe(&response, |node| {
        node.set_description(text);
        if done {
            node.set_live(accesskit::Live::Polite);
        }
    });
    let look = paint::Look::of(ui, &response);
    let marked = paint::keyboard_focus(ui, &response);
    let color = pal.text_dim.lerp_to_gamma(pal.text, look.hover);
    let (shown, icon, font) = if done {
        (DONE, Icon::Check, egui::FontId::proportional(NEUTRAL_TEXT))
    } else {
        (text, Icon::Copy, font)
    };
    // The space for the icon is always there or never, so nothing moves under the pointer.
    let marks = done || width >= natural;
    let (before, after) = match marks {
        true => (before, GAP + ICON),
        false => (0.0, 0.0),
    };
    let line = paint::line(ui, shown, font, color, width - before - after + 0.5);
    let start = rect.left() + before;
    let end = start + line.size().x + GAP;
    paint::put(ui, pos2(start, rect.center().y), line);
    if marks {
        let ink = if done || marked {
            color
        } else {
            pal.text_faint.lerp_to_gamma(color, look.hover)
        };
        let middle = pos2(end + ICON / 2.0, rect.center().y);
        let square = Rect::from_center_size(middle, Vec2::splat(ICON));
        icons::paint(ui, icon, square, ink);
    }
    paint::focus_ring(ui, rect, 4.0, &response);
    let response = paint::finish(ui, response);
    super::menu::tooltip(response, pal, name, None)
}

/// A code or a link to read, in a box like a form field with a button in it that copies the whole.
/// `label` is on the button: "Copy code". Returns the button.
pub fn copy_field(ui: &mut Ui, pal: &Palette, label: &str, text: &str, kind: Kind) -> Response {
    const PAD: f32 = 12.0;
    let size = vec2(ui.available_width(), Size::Large.height());
    let (rect, response) = ui.allocate_exact_size(size, Sense::hover());
    ui.painter().add(paint::well(pal, rect, pal.border));
    response.widget_info(|| WidgetInfo::labeled(WidgetType::Label, true, text));
    let bounds = rect.shrink2(vec2(6.0, 0.0));
    let (button, used) = place::row(ui, bounds, Align::Max, |ui| {
        CopyButton::new(label, text)
            .kind(kind)
            .size(Size::Compact)
            .show(ui, pal)
    });
    let left = rect.left() + PAD;
    let font = egui::FontId::new(14.0, mono());
    let line = paint::line(ui, text, font, pal.text_bright, used.left() - PAD - left);
    let elided = line.elided;
    paint::put(ui, pos2(left, rect.center().y), line);
    if elided {
        super::menu::tooltip(response, pal, text, None);
    }
    button
}

/// Like [`copy_field`], for a code that people compare or write down: all of it shows, on more
/// lines when it has to.
pub fn copy_code(ui: &mut Ui, pal: &Palette, label: &str, code: &str, kind: Kind) -> Response {
    let button = CopyButton::new(label, code).kind(kind).size(Size::Compact);
    let rect = whole_code(ui, pal, code, button.natural(ui) + 6.0);
    let bounds = rect.shrink2(vec2(6.0, 0.0));
    place::row(ui, bounds, Align::Max, |ui| button.show(ui, pal)).0
}

/// All of a code in a box. `beside` stays free at its end.
fn whole_code(ui: &mut Ui, pal: &Palette, code: &str, beside: f32) -> Rect {
    const PAD: f32 = 12.0;
    let width = ui.available_width();
    let room = width - 2.0 * PAD - beside;
    let font = egui::FontId::new(14.0, mono());
    let mut job =
        egui::text::LayoutJob::simple(code.to_owned(), font, pal.text_bright, room.max(80.0));
    // It has no words to break between.
    job.wrap.break_anywhere = true;
    let lines = ui.painter().layout_job(job);
    let more = lines.size().y - lines.rows[0].rect().height();
    let size = vec2(width, Size::Large.height() + more);
    let (rect, response) = ui.allocate_exact_size(size, Sense::hover());
    ui.painter().add(paint::well(pal, rect, pal.border));
    response.widget_info(|| WidgetInfo::labeled(WidgetType::Label, true, code));
    let top = rect.center().y - lines.size().y / 2.0;
    paint::text_at(ui, pos2(rect.left() + PAD, top), lines);
    rect
}

/// How serious a banner is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tone {
    Info,
    Warning,
    Error,
}

impl Tone {
    fn icon(self) -> Icon {
        match self {
            Self::Info => Icon::Info,
            Self::Warning | Self::Error => Icon::Warning,
        }
    }

    fn color(self, pal: &Palette) -> Color32 {
        match self {
            Self::Info => pal.text_muted,
            Self::Warning => pal.amber,
            Self::Error => super::button::danger_text(pal),
        }
    }

    fn fill(self, pal: &Palette) -> Color32 {
        match self {
            Self::Info => Color32::from_white_alpha(10),
            Self::Warning => pal.amber.gamma_multiply(0.12),
            Self::Error => pal.red.gamma_multiply(0.14),
        }
    }
}

/// One sentence about the region it is in, with at most one action. Returns that action's button.
/// A sentence that does not fit takes a second line, because a cut error helps nobody.
pub fn banner(
    ui: &mut Ui,
    pal: &Palette,
    tone: Tone,
    message: &str,
    action: Option<&str>,
) -> Option<Response> {
    let button = action.map(|label| Button::new(label).size(Size::Compact));
    let width = button.as_ref().map_or(0.0, |button| button.natural(ui));
    banner_with(ui, pal, tone, message, width, |ui| {
        button.map(|button| button.show(ui, pal))
    })
}

/// A [`banner`] with two actions. Returns whether each of them was used.
pub fn banner_actions(
    ui: &mut Ui,
    pal: &Palette,
    tone: Tone,
    message: &str,
    actions: [&str; 2],
) -> [bool; 2] {
    const GAP: f32 = 6.0;
    let buttons = actions.map(|label| Button::new(label).size(Size::Compact));
    let [first, second] = buttons.each_ref().map(|button| button.natural(ui));
    banner_with(ui, pal, tone, message, first + GAP + second, |ui| {
        ui.spacing_mut().item_spacing.x = GAP;
        buttons.map(|button| button.show(ui, pal).clicked())
    })
}

/// A [`banner`] that can also be closed, about something that is over. Returns its action's button
/// and whether it was closed.
pub fn notice(
    ui: &mut Ui,
    pal: &Palette,
    tone: Tone,
    message: &str,
    action: &str,
) -> (Response, bool) {
    let button = Button::new(action).size(Size::Compact);
    let width = button.natural(ui) + 4.0 + Size::Compact.height();
    banner_with(ui, pal, tone, message, width, |ui| {
        ui.spacing_mut().item_spacing.x = 4.0;
        let button = button.show(ui, pal);
        let close = IconButton::new(Icon::Close, "Dismiss").size(Size::Compact.height());
        (button, close.show(ui, pal).clicked())
    })
}

/// `controls` are as wide as `reserved`, or nothing.
fn banner_with<R>(
    ui: &mut Ui,
    pal: &Palette,
    tone: Tone,
    message: &str,
    reserved: f32,
    controls: impl FnOnce(&mut Ui) -> R,
) -> R {
    const ONE_LINE: f32 = 40.0;
    const PAD: f32 = 12.0;
    const ICON: f32 = 16.0;
    let width = ui.available_width();
    let button = if reserved > 0.0 { reserved + 8.0 } else { 0.0 };
    let start = PAD + ICON + 8.0;
    let job = color_emoji::simple(
        message,
        egui::FontId::proportional(13.5),
        pal.text_bright,
        (width - start - button - PAD).max(80.0),
    );
    let galley = paint::paragraph(ui, job);
    let first = galley.rows[0].rect().height();
    let height = ONE_LINE + galley.size().y - first;
    let (rect, response) = ui.allocate_exact_size(vec2(width, height), Sense::hover());
    response.widget_info(|| WidgetInfo::labeled(WidgetType::Label, true, message));
    announce(&response, tone, message);
    if ui.is_rect_visible(rect) {
        ui.painter()
            .rect_filled(rect, CornerRadius::same(CONTROL_RADIUS), tone.fill(pal));
        // Beside the first line when there are more.
        let middle = rect.top() + ONE_LINE / 2.0;
        let icon = Rect::from_center_size(
            pos2(rect.left() + PAD + ICON / 2.0, middle),
            Vec2::splat(ICON),
        );
        icons::paint(ui, tone.icon(), icon, tone.color(pal));
        ui.painter().galley(
            pos2(rect.left() + start, middle - first / 2.0),
            galley,
            pal.text_bright,
        );
    }
    place::row(ui, rect.shrink2(vec2(6.0, 0.0)), Align::Max, controls).0
}

/// A view with nothing in it: what this is, one sentence, and the action that changes it. Centered
/// in the space that is left. Actions are laid out left to right.
pub fn empty_state<R>(
    ui: &mut Ui,
    pal: &Palette,
    icon: Icon,
    title: &str,
    body: &str,
    actions: impl FnOnce(&mut Ui) -> R,
) -> R {
    let picture = |ui: &mut Ui| {
        icons::show(ui, icon, PICTURE, pal.text_dim);
    };
    message(ui, pal, picture, title, body, actions).1
}

/// A view that is on its way: [`empty_state`] with a spinner. The title says what is going on, and
/// is read out.
pub fn waiting<R>(
    ui: &mut Ui,
    pal: &Palette,
    title: &str,
    body: &str,
    actions: impl FnOnce(&mut Ui) -> R,
) -> R {
    let picture = |ui: &mut Ui| {
        let (rect, _) = ui.allocate_exact_size(Vec2::splat(PICTURE), Sense::hover());
        paint_spinner(ui, rect.center(), 28.0, pal.text_muted);
    };
    let (said, inner) = message(ui, pal, picture, title, body, actions);
    heard(&said);
    inner
}

/// How something ended that somebody waited for: [`empty_state`] with an icon in the color of the
/// news. The title is read out.
pub fn outcome<R>(
    ui: &mut Ui,
    pal: &Palette,
    (icon, color): (Icon, Color32),
    title: &str,
    actions: impl FnOnce(&mut Ui) -> R,
) -> R {
    let picture = |ui: &mut Ui| {
        icons::show(ui, icon, PICTURE, color);
    };
    let (said, inner) = message(ui, pal, picture, title, "", actions);
    heard(&said);
    inner
}

/// The side of the picture above a message.
const PICTURE: f32 = 36.0;

/// Returns its title, too.
fn message<R>(
    ui: &mut Ui,
    pal: &Palette,
    picture: impl FnOnce(&mut Ui),
    title: &str,
    body: &str,
    actions: impl FnOnce(&mut Ui) -> R,
) -> (Response, R) {
    const WIDTH: f32 = 380.0;
    let bounds = ui.available_rect_before_wrap();
    let width = bounds.width().min(WIDTH);
    place::centered(ui, bounds, width, |ui| {
        ui.spacing_mut().item_spacing.y = 0.0;
        let words = ui.vertical_centered(|ui| {
            picture(ui);
            ui.add_space(16.0);
            let title_font = egui::FontId::new(16.0, medium());
            let said = centered_text(ui, title, title_font, pal.text_bright);
            if !body.is_empty() {
                ui.add_space(4.0);
                let font = egui::FontId::proportional(13.5);
                centered_text(ui, body, font, pal.text_muted);
            }
            said
        });
        let below = ui.cursor().top() + 20.0;
        let row = Rect::from_min_size(
            pos2(ui.max_rect().left(), below),
            vec2(width, Size::Large.height()),
        );
        let (inner, used) = place::row(ui, row, Align::Center, |ui| {
            ui.spacing_mut().item_spacing.x = 8.0;
            actions(ui)
        });
        if used.width() > 1.0 {
            ui.allocate_rect(
                Rect::from_min_max(
                    pos2(row.left(), ui.cursor().top()),
                    pos2(row.right(), used.bottom()),
                ),
                Sense::hover(),
            );
        }
        (words.inner, inner)
    })
}

/// Centered text that breaks well: two short sentences get a line each, and otherwise the lines are
/// about equally long, so that no single word is left on the last one.
pub fn centered_text(ui: &mut Ui, words: &str, font: egui::FontId, color: Color32) -> Response {
    let break_at = |words: &str, width| {
        let mut job = color_emoji::simple(words, font.clone(), color, width);
        job.halign = Align::Center;
        ui.painter().layout_job(job)
    };
    let lay = |width| break_at(words, width);
    let widest = ui.available_width();
    let mut galley = lay(widest);
    let lines = galley.rows.len();
    let sentences = words
        .split_once(". ")
        .map(|(first, second)| break_at(&format!("{first}.\n{second}"), widest))
        .filter(|galley| lines == 2 && galley.rows.len() == 2);
    if let Some(sentences) = sentences {
        galley = sentences;
    } else if lines > 1 {
        let (mut least, mut most) = (widest / 2.0, widest);
        while most - least > 4.0 {
            let middle = (least + most) / 2.0;
            let tried = lay(middle);
            if tried.rows.len() == lines {
                (most, galley) = (middle, tried);
            } else {
                least = middle;
            }
        }
    }
    let size = vec2(widest, galley.size().y);
    let (rect, response) = ui.allocate_exact_size(size, Sense::hover());
    response.widget_info(|| WidgetInfo::labeled(WidgetType::Label, true, words));
    ui.painter().galley(rect.center_top(), galley, color);
    response
}

/// The pill that marks a live screen. The only place with capitals.
pub fn live_pill(ui: &mut Ui, pal: &Palette) -> Response {
    pill(ui, "LIVE", pal.green, pal.page)
}

/// The quiet pill of a screen that is shared but paused.
pub fn paused_pill(ui: &mut Ui, pal: &Palette) -> Response {
    pill(ui, "Paused", Color32::from_white_alpha(24), pal.amber)
}

/// An icon that says something by itself, such as a muted microphone. `label` is its name and its
/// tooltip. An icon beside a word that says the same uses [`icons::show`].
pub fn status_icon(
    ui: &mut Ui,
    pal: &Palette,
    icon: Icon,
    label: &str,
    color: Color32,
) -> Response {
    let response = icons::show(ui, icon, 16.0, color);
    response.widget_info(|| WidgetInfo::labeled(WidgetType::Image, true, label));
    super::menu::tooltip(response, pal, label, None)
}

/// A short word about a row or a header, such as "Request" or "Owner".
pub fn tag(ui: &mut Ui, pal: &Palette, label: &str) -> Response {
    pill(ui, label, Color32::from_white_alpha(24), pal.text)
}

fn pill(ui: &mut Ui, label: &str, fill: Color32, color: Color32) -> Response {
    let font = egui::FontId::new(11.5, medium());
    let galley = paint::line(ui, label, font, color, f32::INFINITY);
    let size = vec2(galley.size().x + 12.0, 18.0);
    let (rect, response) = ui.allocate_exact_size(size, Sense::hover());
    response.widget_info(|| WidgetInfo::labeled(WidgetType::Label, true, label));
    ui.painter().rect_filled(rect, 9, fill);
    paint::put(ui, pos2(rect.left() + 6.0, rect.center().y), galley);
    response
}

/// Where a file went, on one line that is read out when it comes. A path that is too long for it
/// loses its middle, because the start says which folder it is and the end has the name of the
/// file. Its tooltip has all of it.
pub fn saved_to(ui: &mut Ui, pal: &Palette, path: &str) -> Response {
    let words = |path: &str| format!("Saved to {path}");
    let room = ui.available_width();
    let font = egui::FontId::proportional(NEUTRAL_TEXT);
    let fits = |path: &str| {
        let whole = paint::line(ui, &words(path), font.clone(), pal.text, f32::INFINITY);
        whole.size().x <= room
    };
    let shown = paint::shortened(path, fits);
    let cut = shown != path;
    let line = ui.add(super::plain(text(
        words(&shown),
        NEUTRAL_TEXT,
        pal.text_muted,
    )));
    heard(&line);
    if !cut {
        return line;
    }
    paint::describe(&line, |node| node.set_value(words(path)));
    super::menu::tooltip(line, pal, path, None)
}

/// The line of an error or a limit below a field or a list. In a centered layout it is in the
/// middle. An error is read out when it comes.
pub fn note(ui: &mut Ui, pal: &Palette, tone: Tone, message: &str) -> Response {
    const SIGN: f32 = 20.0;
    let before = if ui.layout().horizontal_placement() == Align::Center {
        let font = egui::FontId::proportional(NEUTRAL_TEXT);
        let line = paint::line(ui, message, font, pal.text, f32::INFINITY)
            .size()
            .x;
        let sign = if tone == Tone::Info { 0.0 } else { SIGN };
        ((ui.available_width() - line - sign) / 2.0).max(0.0)
    } else {
        0.0
    };
    let builder = UiBuilder::new().layout(Layout::left_to_right(Align::Min));
    ui.scope_builder(builder, |ui| {
        ui.spacing_mut().item_spacing.x = 6.0;
        ui.add_space(before);
        if tone != Tone::Info {
            let (rect, _) = ui.allocate_exact_size(vec2(14.0, 16.0), Sense::hover());
            let square = Rect::from_center_size(rect.center(), Vec2::splat(14.0));
            icons::paint(ui, tone.icon(), square, tone.color(pal));
        }
        let color = match tone {
            Tone::Info => pal.text_dim,
            Tone::Warning | Tone::Error => tone.color(pal),
        };
        let words = super::wrapped(ui, text(message, NEUTRAL_TEXT, color));
        if tone == Tone::Error {
            // The words themselves, or assistive technology would find them twice.
            announce(&words, tone, message);
        }
    })
    .response
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn copied_shows_for_two_seconds_after_the_last_use() {
        let ready = Copying::Ready;
        assert_eq!(ready.next(false, 1.0), Copying::Ready);
        let copied = ready.next(true, 1.0);
        assert_eq!(copied, Copying::Copied { until: 3.0 });
        assert_eq!(copied.next(false, 2.9), copied);
        assert_eq!(copied.next(true, 2.0), Copying::Copied { until: 4.0 });
        assert_eq!(copied.next(false, 3.0), Copying::Ready);
    }
}
