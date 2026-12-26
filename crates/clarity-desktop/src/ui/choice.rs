//! Controls that hold a value: switch, segmented control, select and slider.

use std::sync::Arc;

use egui::{
    Color32, CornerRadius, FontFamily, FontId, Galley, Key, Pos2, Rect, Response, Sense, Stroke,
    StrokeKind, Ui, Vec2, WidgetInfo, WidgetType, accesskit, pos2, text::LayoutJob, vec2,
};

use super::{
    layer,
    menu::{self, MenuItem, Shape, tooltip},
    paint::{self, Look},
};
use crate::{
    color_emoji,
    icons::{self, Icon},
    theme::{BUTTON_PADDING, BUTTON_TEXT, CONTROL_RADIUS, NEUTRAL_TEXT, Palette, medium},
};

const TRACK: egui::Vec2 = vec2(36.0, 20.0);
/// On the left of the text of a select, and on its right, where the chevron is.
const SELECT_PAD: [f32; 2] = [BUTTON_PADDING, 34.0];

pub(super) fn describe_switch(ui: &Ui, response: &Response, on: bool, name: &str) {
    let enabled = ui.is_enabled();
    response.widget_info(|| WidgetInfo::selected(WidgetType::Checkbox, enabled, on, name));
    paint::describe(response, |node| node.set_role(accesskit::Role::Switch));
}

/// Paints a switch against the right edge of `row`, with the focus ring of the row.
pub(super) fn paint_switch_at_end(ui: &Ui, pal: &Palette, row: Rect, on: bool, used: &Response) {
    let track = Rect::from_center_size(row.right_center() - vec2(TRACK.x / 2.0, 0.0), TRACK);
    paint_switch(ui, pal, track, on, used);
    paint::focus_ring(ui, track, TRACK.y / 2.0, used);
}

fn paint_switch(ui: &Ui, pal: &Palette, rect: Rect, on: bool, response: &Response) {
    let look = Look::of(ui, response);
    let slide = paint::ease(ui, response.id.with("on"), on);
    let off = pal.text_dim.gamma_multiply(0.42);
    let track = off.lerp_to_gamma(pal.accent, slide);
    let track = paint::lighten(track, 0.12 * look.hover);
    let painter = ui.painter();
    painter.rect_filled(rect, CornerRadius::same(10), track);
    let knob = 7.0 + if look.pressed { 0.6 } else { 0.0 };
    let travel = rect.width() - rect.height();
    let center = pos2(
        rect.left() + rect.height() / 2.0 + travel * slide,
        rect.center().y,
    );
    let color = pal.text_bright.lerp_to_gamma(pal.on_accent, slide);
    painter.circle_filled(center, knob, color);
}

/// A switch with its words, outside a settings group. The whole row is one target. Returns whether
/// it was used. In a group, use [`super::settings_switch`].
pub fn switch_row(ui: &mut Ui, pal: &Palette, checked: bool, title: &str, sub: &str) -> bool {
    let width = ui.available_width();
    let words = Words::lay(ui, pal, title, sub, width - TRACK.x - 16.0);
    let size = vec2(width, words.height().max(TRACK.y) + 12.0);
    let (rect, response) = ui.allocate_exact_size(size, Sense::click());
    describe_switch(ui, &response, checked, title);
    if !sub.is_empty() {
        paint::describe(&response, |node| node.set_description(sub));
    }
    words.paint(ui, rect.left_center());
    paint_switch_at_end(ui, pal, rect, checked, &response);
    paint::finish(ui, response).clicked()
}

/// What a setting is, and a quieter line about it or about what is wrong with it.
pub(super) struct Words {
    title: Arc<Galley>,
    sub: Option<Arc<Galley>>,
    /// The second line says what is wrong, after a sign in its color.
    wrong: bool,
}

impl Words {
    const GAP: f32 = 2.0;
    /// The sign and the space after it, as in a note.
    const SIGN: f32 = 20.0;

    pub fn lay(ui: &Ui, pal: &Palette, title: &str, sub: &str, width: f32) -> Self {
        let simple = |text: &str, size, color| {
            color_emoji::simple(text, FontId::proportional(size), color, width)
        };
        let title = simple(title, BUTTON_TEXT, pal.text_bright);
        let sub = simple(sub, NEUTRAL_TEXT, pal.text_muted);
        Self::styled(ui, title, sub, false, width)
    }

    /// With fonts and colors of their own. An empty second line is left out.
    pub fn styled(ui: &Ui, title: LayoutJob, sub: LayoutJob, wrong: bool, width: f32) -> Self {
        let lay = |mut job: LayoutJob, width: f32| {
            job.wrap.max_width = width.max(1.0);
            paint::paragraph(ui, job)
        };
        let before = if wrong { Self::SIGN } else { 0.0 };
        Self {
            title: lay(title, width),
            sub: (!sub.text.is_empty()).then(|| lay(sub, width - before)),
            wrong,
        }
    }

    pub fn height(&self) -> f32 {
        let below = self.sub.as_ref().map(|sub| Self::GAP + sub.size().y);
        self.title.size().y + below.unwrap_or(0.0)
    }

    /// `left` is the middle of the left edge.
    pub fn paint(self, ui: &Ui, left: Pos2) {
        let top = left - vec2(0.0, self.height() / 2.0);
        let below = top + vec2(0.0, self.title.size().y + Self::GAP);
        paint::text_at(ui, top, self.title);
        let Some(sub) = self.sub else { return };
        let mut indent = 0.0;
        if self.wrong {
            indent = Self::SIGN;
            let middle = below + vec2(7.0, sub.rows[0].height() / 2.0);
            let square = Rect::from_center_size(middle, Vec2::splat(14.0));
            icons::paint(ui, Icon::Warning, square, sub.job.sections[0].format.color);
        }
        paint::text_at(ui, below + vec2(indent, 0.0), sub);
    }
}

/// Two to four exclusive options where seeing all of them helps. Returns a new choice. `name` says
/// what is being chosen, for assistive technology. In a justified layout it fills the width.
pub fn segmented<T: PartialEq + Copy>(
    ui: &mut Ui,
    pal: &Palette,
    name: &str,
    options: &[(T, &str)],
    current: T,
) -> Option<T> {
    const HEIGHT: f32 = 32.0;
    const INSET: f32 = 3.0;
    let font = FontId::new(BUTTON_TEXT, medium());
    let widest = options
        .iter()
        .map(|(_, label)| paint::line(ui, label, font.clone(), pal.text, f32::INFINITY))
        .map(|line| line.size().x)
        .fold(0.0, f32::max);
    let count = options.len().max(1) as f32;
    // Equal parts, so the thumb never changes size.
    let most = (ui.available_width() - 2.0 * INSET) / count;
    let part = if ui.layout().horizontal_justify() {
        most
    } else {
        (widest + 2.0 * BUTTON_PADDING).min(most)
    };
    let size = vec2(part * count + 2.0 * INSET, HEIGHT);
    let (rect, group) = ui.allocate_exact_size(size, Sense::hover());
    let enabled = ui.is_enabled();
    group.widget_info(|| WidgetInfo::labeled(WidgetType::RadioGroup, enabled, name));
    ui.painter().add(paint::well(pal, rect, pal.border));

    let selected = options.iter().position(|(option, _)| *option == current);
    if let Some(index) = selected {
        let slide = ui.ctx().animate_value_with_time(
            group.id.with("thumb"),
            index as f32,
            ui.style().animation_time,
        );
        let thumb = segment(rect.shrink(INSET), part, slide);
        ui.painter().rect(
            thumb,
            CornerRadius::same(CONTROL_RADIUS - 2),
            paint::lighten(pal.raised, 0.06),
            Stroke::new(1.0, pal.border),
            StrokeKind::Inside,
        );
    }
    let mut picked = None;
    for (index, (option, label)) in options.iter().enumerate() {
        let on = selected == Some(index);
        let place = segment(rect.shrink(INSET), part, index as f32);
        let response = ui.interact(place, group.id.with(index), Sense::click());
        response.widget_info(|| WidgetInfo::selected(WidgetType::RadioButton, enabled, on, *label));
        let look = Look::of(ui, &response);
        let color = if on {
            pal.text_bright
        } else {
            pal.text_muted.lerp_to_gamma(pal.text_bright, look.hover)
        };
        let line = paint::line(ui, label, font.clone(), color, part - 12.0);
        let elided = line.elided;
        let left = place.center().x - line.size().x / 2.0;
        paint::put(ui, pos2(left, place.center().y), line);
        paint::focus_ring(ui, place, f32::from(CONTROL_RADIUS) - 2.0, &response);
        let mut response = paint::finish(ui, response);
        if elided {
            response = tooltip(response, pal, label, None);
        }
        if response.clicked() && !on {
            picked = Some(*option);
        }
    }
    picked
}

fn segment(track: Rect, part: f32, index: f32) -> Rect {
    Rect::from_min_size(
        track.min + vec2(part * index, 0.0),
        vec2(part, track.height()),
    )
}

/// One of many options, in a menu. Its name says what is being chosen, and is not drawn. `show`
/// returns a new choice, which may be an index when the options are only known at run time.
#[must_use = "call show"]
pub struct Select<'a> {
    name: &'a str,
    width: Option<f32>,
    height: f32,
    empty: &'a str,
    hint: &'a str,
}

impl<'a> Select<'a> {
    /// As wide as its longest option, within reason, so it does not jump when the choice changes.
    pub fn new(name: &'a str) -> Self {
        Self {
            name,
            width: None,
            height: 32.0,
            empty: "Choose",
            hint: "",
        }
    }

    pub fn width(mut self, width: f32) -> Self {
        self.width = Some(width);
        self
    }

    /// 40, to stand beside form fields.
    pub fn large(mut self) -> Self {
        self.height = 40.0;
        self
    }

    /// A tooltip that says more than the choice does. Assistive technology reads it as well.
    pub fn hint(mut self, hint: &'a str) -> Self {
        self.hint = hint;
        self
    }

    /// Shown while `current` is not one of the options.
    pub fn empty(mut self, text: &'a str) -> Self {
        self.empty = text;
        self
    }

    pub fn show<T: PartialEq + Copy>(
        self,
        ui: &mut Ui,
        pal: &Palette,
        options: &[(T, &str)],
        current: T,
    ) -> Option<T> {
        let value = options
            .iter()
            .find(|(option, _)| *option == current)
            .map(|(_, label)| *label);
        let labels = options.iter().map(|(_, label)| *label);
        let trigger = self.trigger(ui, pal, value.ok_or(self.empty), labels);
        choose(ui, pal, &trigger, &current, || options.to_vec())
    }

    /// For options that take a moment to find, such as the displays of this computer. `find` runs
    /// each time the menu opens. `value` says what is chosen now, and is None when it is not there.
    #[cfg_attr(not(windows), allow(dead_code))]
    pub fn show_found<T>(
        self,
        ui: &mut Ui,
        pal: &Palette,
        value: Option<&str>,
        current: &T,
        find: impl FnOnce() -> Vec<(T, String)>,
    ) -> Option<T>
    where
        T: PartialEq + Clone + Send + Sync + 'static,
    {
        type Found<T> = Arc<Vec<(T, String)>>;
        let shown = value.unwrap_or(self.empty);
        let trigger = self.trigger(ui, pal, value.ok_or(self.empty), [shown].into_iter());
        let (ctx, key) = (ui.ctx().clone(), trigger.id.with("found"));
        let picked = choose(ui, pal, &trigger, current, || {
            let known = ctx.data(|data| data.get_temp::<Found<T>>(key));
            let found = known.unwrap_or_else(|| {
                let found = Arc::new(find());
                ctx.data_mut(|data| data.insert_temp(key, found.clone()));
                found
            });
            found.to_vec()
        });
        if !menu::is_open(&trigger) {
            ctx.data_mut(|data| data.remove_temp::<Found<T>>(key));
        }
        picked
    }

    /// The closed half, wide enough for each of these labels.
    fn trigger<'l>(
        &self,
        ui: &mut Ui,
        pal: &Palette,
        value: Result<&str, &str>,
        labels: impl Iterator<Item = &'l str>,
    ) -> Response {
        let font = FontId::new(BUTTON_TEXT, FontFamily::Proportional);
        let width = self.width.unwrap_or_else(|| {
            labels
                .map(|label| paint::line(ui, label, font.clone(), pal.text, f32::INFINITY))
                .map(|line| line.size().x)
                .fold(0.0, f32::max)
                .clamp(80.0, 220.0)
                + SELECT_PAD[0]
                + SELECT_PAD[1]
        });
        let size = vec2(width.min(ui.available_width()).max(64.0), self.height);
        let trigger = select_trigger(ui, pal, self.name, value, size);
        if self.hint.is_empty() {
            return trigger;
        }
        paint::describe(&trigger, |node| node.set_description(self.hint));
        tooltip(trigger, pal, self.hint, None)
    }
}

/// The open half of a select. Returns a new choice.
fn choose<T: PartialEq, L: AsRef<str>>(
    ui: &mut Ui,
    pal: &Palette,
    trigger: &Response,
    current: &T,
    options: impl FnOnce() -> Vec<(T, L)>,
) -> Option<T> {
    menu::toggle(trigger, layer::Kind::Menu);
    let shape = Shape {
        width: [trigger.rect.width() - 10.0, trigger.rect.width().max(320.0)],
        role: accesskit::Role::ListBox,
        ..Shape::menu(trigger.rect)
    };
    let mut picked = None;
    menu::show(ui, pal, trigger, &shape, |ui| {
        for (option, label) in options() {
            let on = option == *current;
            let item = MenuItem::new(label.as_ref())
                .checked(on)
                .role(accesskit::Role::ListBoxOption)
                .show(ui, pal);
            if on {
                layer::with(ui.ctx(), |stack, _| {
                    stack.offer_focus(item.layer_id, item.id);
                });
            }
            if item.clicked() && !on {
                picked = Some(option);
            }
        }
    });
    picked
}

/// The closed half of a select. `value` is what is chosen, or what to say when nothing is.
pub(crate) fn select_trigger(
    ui: &mut Ui,
    pal: &Palette,
    name: &str,
    value: Result<&str, &str>,
    size: egui::Vec2,
) -> Response {
    let [before, after] = SELECT_PAD;
    let (rect, response) = ui.allocate_exact_size(size, Sense::click());
    let enabled = ui.is_enabled();
    response.widget_info(|| WidgetInfo::labeled(WidgetType::ComboBox, enabled, name));
    let (text, color) = match value {
        Ok(chosen) => (chosen, pal.text_bright),
        Err(empty) => (empty, pal.text_muted),
    };
    let open = menu::is_open(&response);
    super::button::describe_trigger(&response, open, accesskit::HasPopup::Listbox);
    paint::describe(&response, |node| node.set_value(text));
    let look = Look::of(ui, &response);
    let ink = super::button::Kind::Neutral.ink(ui, pal, look);
    super::button::paint_box(ui, rect, ink);
    let font = FontId::new(BUTTON_TEXT, FontFamily::Proportional);
    let line = paint::line(ui, text, font, color, rect.width() - before - after + 0.5);
    let elided = line.elided;
    paint::put(ui, pos2(rect.left() + before, rect.center().y), line);
    let chevron = Rect::from_center_size(
        pos2(rect.right() - after / 2.0, rect.center().y),
        egui::Vec2::splat(16.0),
    );
    icons::paint(ui, Icon::ChevronDown, chevron, pal.text_muted);
    paint::focus_ring(ui, rect, f32::from(CONTROL_RADIUS), &response);
    let response = paint::finish(ui, response);
    if elided {
        tooltip(response, pal, text, None)
    } else {
        response
    }
}

/// An amount, such as a volume. Left and Right change it by one step while it has focus. `text` is
/// the value in words for assistive technology, for example "80%". Fills the width it is given.
pub fn slider(
    ui: &mut Ui,
    pal: &Palette,
    name: &str,
    value: &mut f32,
    range: std::ops::RangeInclusive<f32>,
    step: f32,
    text: &str,
) -> Response {
    const HEIGHT: f32 = 24.0;
    const KNOB: f32 = 7.0;
    let (rect, mut response) =
        ui.allocate_exact_size(vec2(ui.available_width(), HEIGHT), Sense::click_and_drag());
    let (least, most) = (*range.start(), *range.end());
    // Where the middle of the knob goes. The line itself is as wide as the controls around it.
    let track = Rect::from_center_size(rect.center(), vec2(rect.width() - 2.0 * KNOB, 4.0));
    slides(ui, &mut response, track, (name, text), value, range, step);
    let look = Look::of(ui, &response);
    let share = ((*value - least) / (most - least).max(f32::EPSILON)).clamp(0.0, 1.0);
    let knob = pos2(track.left() + track.width() * share, track.center().y);
    let painter = ui.painter();
    let whole = track.expand2(vec2(KNOB, 0.0));
    painter.rect_filled(whole, 2, pal.text_dim.gamma_multiply(0.42));
    if share > 0.0 {
        let filled = Rect::from_min_max(whole.min, pos2(knob.x, whole.bottom()));
        painter.rect_filled(filled, 2, pal.accent);
    }
    painter.circle(
        knob,
        KNOB + look.hover * 0.8,
        pal.text_bright,
        Stroke::new(1.0, Color32::from_black_alpha(60)),
    );
    let ring = Rect::from_center_size(knob, egui::Vec2::splat(2.0 * KNOB));
    paint::focus_ring(ui, ring, KNOB, &response);
    paint::finish(ui, response)
}

/// What a slider does, whatever it looks like. The pointer chooses along `track`. Marks the
/// response as changed.
pub(super) fn slides(
    ui: &Ui,
    response: &mut Response,
    track: Rect,
    (name, text): (&str, &str),
    value: &mut f32,
    range: std::ops::RangeInclusive<f32>,
    step: f32,
) {
    let (least, most) = (*range.start(), *range.end());
    let before = *value;
    if let Some(at) = response.interact_pointer_pos() {
        let share = (at.x - track.left()) / track.width().max(1.0);
        *value = least + share.clamp(0.0, 1.0) * (most - least);
    }
    if response.has_focus() {
        // Keeps the arrows for this control instead of moving focus with them.
        ui.memory_mut(|memory| {
            memory.set_focus_lock_filter(
                response.id,
                egui::EventFilter {
                    horizontal_arrows: true,
                    vertical_arrows: true,
                    ..Default::default()
                },
            );
        });
        layer::with(ui.ctx(), |stack, _| stack.keep_arrows());
        let steps = ui.input(|input| {
            let count = |key| input.num_presses(key) as f32;
            count(Key::ArrowRight) + count(Key::ArrowUp)
                - count(Key::ArrowLeft)
                - count(Key::ArrowDown)
        });
        *value += steps * step;
    }
    use accesskit::Action::{Decrement, Increment, SetValue};
    let id = response.id;
    let (up, down, set) = ui.input(|input| {
        let set = input
            .accesskit_action_requests(id, SetValue)
            .filter_map(|request| match request.data {
                Some(accesskit::ActionData::NumericValue(value)) => Some(value as f32),
                _ => None,
            })
            .last();
        (
            input.num_accesskit_action_requests(id, Increment) as f32,
            input.num_accesskit_action_requests(id, Decrement) as f32,
            set,
        )
    });
    *value = set.unwrap_or(*value) + (up - down) * step;
    // A value between two steps stays as it is until someone moves it.
    if *value != before {
        *value = ((*value / step).round() * step).clamp(least, most);
    }
    if *value != before {
        response.mark_changed();
    }

    let enabled = ui.is_enabled();
    response.widget_info(|| WidgetInfo::slider(enabled, f64::from(*value), name));
    paint::describe(response, |node| {
        node.set_min_numeric_value(f64::from(least));
        node.set_max_numeric_value(f64::from(most));
        node.set_numeric_value_step(f64::from(step));
        node.set_value(text);
        node.add_action(Increment);
        node.add_action(Decrement);
        node.add_action(SetValue);
    });
}
