//! The parts of a page: its header, cards and settings.

use std::borrow::Cow;

use egui::{
    Align, Color32, CornerRadius, FontId, Frame, Layout, Margin, Pos2, Rect, Response, Sense,
    Stroke, StrokeKind, Ui, UiBuilder, pos2,
    text::{LayoutJob, TextFormat},
    vec2,
};

use super::{
    avatar::{Presence, paint_person},
    button::danger_text,
    choice::{self, Words},
    feedback::{Tone, announce, note, spinner},
    field::Field,
    paint, place, plain,
    row::{NavRow, YOU},
    strong, text, wrapped,
};
use crate::{
    color_emoji,
    icons::{self, Icon},
    theme::{BUTTON_TEXT, CARD_RADIUS, CONTROL_RADIUS, NEUTRAL_TEXT, Palette, mono},
};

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

/// Two cards of one height side by side, or one below the other where the column is narrow. `add`
/// draws what is in each of them, by its number.
pub fn card_pair(ui: &mut Ui, pal: &Palette, mut add: impl FnMut(&mut Ui, usize)) {
    const BOTH: f32 = 520.0;
    const GAP: f32 = 16.0;
    const PAD: i8 = 16;
    let line = pal.border_soft;
    if ui.available_width() < BOTH {
        for at in 0..2 {
            card(ui, pal.card, line, Margin::same(PAD), |ui| {
                ui.set_width(ui.available_width());
                add(ui, at);
            });
        }
        return;
    }
    let frame = Frame::NONE.inner_margin(PAD);
    // Their height is known only after both were drawn.
    let behind = [0, 1].map(|_| ui.painter().add(egui::Shape::Noop));
    let row = ui.scope(|ui| {
        ui.spacing_mut().item_spacing.x = GAP;
        ui.columns(2, |columns| {
            [0, 1].map(|at| {
                let ui = &mut columns[at];
                // Columns are justified, which would stretch the words.
                let left = Layout::top_down(Align::Min);
                let content = |ui: &mut Ui| ui.with_layout(left, |ui| add(ui, at));
                frame.show(ui, content).response.rect.x_range()
            })
        })
    });
    for (shape, wide) in behind.into_iter().zip(row.inner) {
        let rect = Rect::from_x_y_ranges(wide, row.response.rect.y_range());
        let line = Stroke::new(1.0_f32, line);
        let radius = CornerRadius::same(CARD_RADIUS);
        let card = egui::epaint::RectShape::new(rect, radius, pal.card, line, StrokeKind::Inside);
        ui.painter().set(shape, card);
    }
}

/// A column of this width in the middle of the space that is left, for one question or one short
/// form. It scrolls where the window is too low for it.
pub fn centered_column<R>(ui: &mut Ui, width: f32, add: impl FnOnce(&mut Ui) -> R) -> R {
    const EDGE: f32 = 20.0;
    egui::ScrollArea::vertical()
        .auto_shrink([false, false])
        .show(ui, |ui| {
            let bounds = ui.available_rect_before_wrap();
            let width = width.min(bounds.width() - 2.0 * EDGE);
            place::centered(ui, bounds, width, |ui| {
                ui.add_space(EDGE);
                let inner = add(ui);
                ui.add_space(EDGE);
                inner
            })
        })
        .inner
}

/// The top of a pane: 48 tall with a hairline below. What it is on the left, its controls on the
/// right. Both are laid out left to right, and text on the left is cut before it meets a control.
pub fn pane_header<L, T>(
    ui: &mut Ui,
    pal: &Palette,
    leading: impl FnOnce(&mut Ui) -> L,
    trailing: impl FnOnce(&mut Ui) -> T,
) -> (L, T) {
    const HEIGHT: f32 = 48.0;
    let (_, rect) = ui.allocate_space(vec2(ui.available_width(), HEIGHT));
    let line = Stroke::new(1.0, pal.border_soft);
    ui.painter()
        .hline(rect.x_range(), rect.bottom() - 0.5, line);
    let bounds = Rect::from_min_max(rect.min + vec2(16.0, 0.0), rect.max - vec2(8.0, 1.0));
    place::ends(ui, bounds, leading, trailing)
}

/// Marks the part of the ui tree that holds the rows of one group. Its value is the opacity there.
const GROUP: &str = "clarity settings group";
const ROW_PAD: f32 = 16.0;

/// Rows that belong together, in an inset card with hairlines between them.
#[must_use = "call show"]
#[derive(Clone, Copy, Default)]
pub struct SettingsGroup<'a> {
    title: &'a str,
    key: &'a str,
    note: &'a str,
    busy: bool,
}

impl<'a> SettingsGroup<'a> {
    pub fn new() -> Self {
        Self::default()
    }

    /// Above the card. Only one group on a page may have this title, and its controls then stay the
    /// same ones when something appears above.
    pub fn title(mut self, title: &'a str) -> Self {
        (self.title, self.key) = (title, title);
        self
    }

    /// What tells it from the others when its title is a name that people chose. After the title.
    pub fn key(mut self, key: &'a str) -> Self {
        self.key = key;
        self
    }

    /// A quiet line below the card, for what is true of all its rows. Empty for none.
    pub fn note(mut self, note: &'a str) -> Self {
        self.note = note;
        self
    }

    /// A change in it is on its way. Says so beside the title, where it moves nothing.
    pub fn busy(mut self, busy: bool) -> Self {
        self.busy = busy;
        self
    }

    pub fn show<R>(self, ui: &mut Ui, pal: &Palette, add: impl FnOnce(&mut Ui) -> R) -> R {
        let frame = Frame::NONE
            .fill(pal.card)
            .stroke(Stroke::new(1.0, pal.border_soft))
            .corner_radius(CornerRadius::same(CARD_RADIUS));
        let rows = |ui: &mut Ui| {
            let info = egui::UiStackInfo::default()
                .with_frame(Frame::NONE.fill(pal.card))
                .with_tag_value(GROUP, ui.opacity());
            ui.scope_builder(UiBuilder::new().ui_stack_info(info), |ui| {
                ui.set_width(ui.available_width());
                ui.spacing_mut().item_spacing.y = 0.0;
                add(ui)
            })
            .inner
        };
        // Closer to the card than to what is around the group.
        let group = |ui: &mut Ui| {
            ui.spacing_mut().item_spacing.y = 8.0;
            if !self.title.is_empty() {
                let label = ui.add(plain(strong(self.title, BUTTON_TEXT, pal.text_bright)));
                paint::describe_heading(&label, self.title);
                let beside = Rect::from_center_size(
                    label.rect.right_center() + vec2(16.0, 0.0),
                    egui::Vec2::splat(14.0),
                );
                // Always there, so that the controls below stay the same ones.
                let mut beside = ui.new_child(UiBuilder::new().max_rect(beside));
                if self.busy {
                    spinner(&mut beside, pal, 14.0);
                }
            }
            let inner = frame.show(ui, rows).inner;
            if !self.note.is_empty() {
                note(ui, pal, Tone::Info, self.note);
            }
            inner
        };
        if self.title.is_empty() {
            return ui.scope(group).inner;
        }
        if ui.next_widget_position().y - ui.max_rect().top() >= 1.0 {
            ui.add_space(8.0);
        }
        place::keyed(ui, ("settings group", self.key), group)
    }
}

/// [`SettingsGroup`] in short, with a title or without.
pub fn settings_group<R>(
    ui: &mut Ui,
    pal: &Palette,
    title: Option<&str>,
    add: impl FnOnce(&mut Ui) -> R,
) -> R {
    let title = title.unwrap_or_default();
    SettingsGroup::new().title(title).show(ui, pal, add)
}

/// What a setting starts with.
#[derive(Clone, Copy)]
enum Lead<'a> {
    None,
    Icon(Icon, Option<Color32>),
    /// On a wash of its color, as large as an avatar.
    Washed(Icon, Color32),
    Avatar(&'a str, Presence),
}

/// One setting: what it is, one line about it, and its control at the end.
#[must_use = "call show"]
#[derive(Clone, Copy)]
pub struct SettingsRow<'a> {
    title: &'a str,
    you: bool,
    sub: &'a str,
    code: &'a str,
    /// The last line says what is wrong.
    wrong: bool,
    /// The last line changes while the user waits for it.
    news: bool,
    lead: Lead<'a>,
    below_people: bool,
}

impl<'a> SettingsRow<'a> {
    pub fn new(title: &'a str) -> Self {
        Self {
            title,
            you: false,
            sub: "",
            code: "",
            wrong: false,
            news: false,
            lead: Lead::None,
            below_people: false,
        }
    }

    /// Why something in this group didn't work. It is read out at once. The control is for what
    /// can be done about it.
    pub fn error(sentence: &'a str) -> Self {
        Self {
            wrong: true,
            ..Self::new(sentence)
        }
    }

    /// Whether this is you. Adds a quiet "(you)" after the title.
    pub fn you(mut self, you: bool) -> Self {
        self.you = you;
        self
    }

    /// What is wrong with it and what to do about it. Takes the place of the line about it.
    pub fn wrong(mut self, sentence: Option<&'a str>) -> Self {
        if let Some(sentence) = sentence {
            (self.sub, self.wrong) = (sentence, true);
        }
        self
    }

    pub fn title(&self) -> &'a str {
        self.title
    }

    /// One line about it. Empty for none.
    pub fn sub(mut self, sub: &'a str) -> Self {
        self.sub = sub;
        self
    }

    /// Like [`Self::sub`], for a line that tells how something goes. It is read out when it
    /// changes.
    pub fn news(mut self, sub: &'a str) -> Self {
        self.news = true;
        self.sub(sub)
    }

    /// A code below the title, after the line about it. Somebody without a name has the code as
    /// their title, and then it shows once.
    pub fn code(mut self, code: &'a str) -> Self {
        self.code = code;
        self
    }

    pub fn icon(mut self, icon: Icon) -> Self {
        self.lead = Lead::Icon(icon, None);
        self
    }

    /// An icon that states a fact with its color. The title says it in words.
    pub fn icon_colored(mut self, icon: Icon, color: Color32) -> Self {
        self.lead = Lead::Icon(icon, Some(color));
        self
    }

    /// An icon on a wash of its color, for a row that stands among people.
    pub fn washed(mut self, icon: Icon, color: Color32) -> Self {
        self.lead = Lead::Washed(icon, color);
        self
    }

    /// Say the presence in words too, in `sub`.
    pub fn avatar(mut self, name: &'a str, presence: Presence) -> Self {
        self.lead = Lead::Avatar(name, presence);
        self
    }

    /// Its icon stands in the middle of the avatars above it, and its words below their names.
    pub fn below_people(mut self) -> Self {
        self.below_people = true;
        self
    }

    /// The control does not get a name from the title, so give it one.
    pub fn show<R>(self, ui: &mut Ui, pal: &Palette, control: impl FnOnce(&mut Ui) -> R) -> R {
        /// Above and below a control that is taller than the row.
        const AIR: f32 = 8.0;
        let (rect, inner) = group_row(ui, pal);
        let key = ui.next_auto_id().with("settings control");
        let reserved = ui
            .data(|data| data.get_temp::<egui::Vec2>(key))
            .unwrap_or_default();
        let gap = if reserved.x > 0.0 { ROW_PAD } else { 0.0 };
        let lead = self.lead_width();
        let wrap = (inner.width() - lead - reserved.x - gap).max(80.0);
        let words = self.words(ui, pal, wrap);
        let natural = row_height(&words);
        let height = natural.max(reserved.y + 2.0 * AIR);
        let (area, response) = ui.allocate_exact_size(vec2(rect.width(), height), Sense::hover());
        self.describe(ui, &response);
        let left = area.left_center() + vec2(ROW_PAD, 0.0);
        self.paint_lead(ui, pal, left);
        words.paint(ui, left + vec2(lead, 0.0));
        // Not the whole height, or a taller control could not be told from one that fits.
        let middle = (natural - 2.0 * AIR).max(reserved.y);
        let bounds = Rect::from_min_size(
            pos2(area.left() + ROW_PAD, area.center().y - middle / 2.0),
            vec2(area.width() - 2.0 * ROW_PAD, natural - 2.0 * AIR),
        );
        let (inner, used) = place::row(ui, bounds, Align::Max, |ui| {
            ui.spacing_mut().item_spacing.x = 8.0;
            control(ui)
        });
        if (used.size() - reserved).abs().max_elem() > 0.5 {
            ui.data_mut(|data| data.insert_temp(key, used.size()));
            ui.ctx()
                .request_discard("Clarity: a setting changed its control");
            ui.ctx().request_repaint();
        }
        inner
    }

    /// The row while its title is typed: `field` takes the place of the words, and the controls
    /// that keep or drop it are at the end. The row stays as tall as it was, unless the field says
    /// that something is wrong. Returns the response of the field, and what the controls return.
    pub fn edit<R>(
        self,
        ui: &mut Ui,
        pal: &Palette,
        field: Field,
        controls: impl FnOnce(&mut Ui) -> R,
    ) -> (Response, R) {
        let (rect, inner) = group_row(ui, pal);
        let lead = self.lead_width();
        let height = row_height(&self.words(ui, pal, inner.width() - lead));
        self.paint_lead(ui, pal, pos2(inner.left(), rect.top() + height / 2.0));
        let above = (height - 32.0) / 2.0;
        let place = inner
            .with_min_x(inner.left() + lead)
            .with_min_y(inner.top() + above);
        let mut child = ui.new_child(
            UiBuilder::new()
                .max_rect(place)
                .layout(Layout::top_down(Align::Min)),
        );
        let output = field.in_row().show_beside(&mut child, pal, controls);
        let used = child.min_rect().height() + 2.0 * above;
        ui.allocate_space(vec2(rect.width(), used));
        output
    }

    fn words(&self, ui: &Ui, pal: &Palette, width: f32) -> Words {
        let plain = |size, color| TextFormat::simple(FontId::proportional(size), color);
        // A code is a little smaller, because its letters are wider.
        let code = |size, color| TextFormat::simple(FontId::new(size - 0.5, mono()), color);
        let bright = match self.is_error() {
            true => danger_text(pal),
            false => pal.text_bright,
        };
        let format = match self.title == self.code {
            true => code(BUTTON_TEXT, bright),
            false => plain(BUTTON_TEXT, bright),
        };
        let mut title = LayoutJob::default();
        color_emoji::append(&mut title, self.title, 0.0, format.clone());
        if self.you {
            let color = pal.text_dim;
            title.append(YOU, 4.0, TextFormat { color, ..format });
        }
        let mut below = LayoutJob::default();
        let color = match self.wrong {
            true => danger_text(pal),
            false => pal.text_muted,
        };
        if !self.sub.is_empty() {
            color_emoji::append(&mut below, self.sub, 0.0, plain(NEUTRAL_TEXT, color));
        }
        if let Some(own) = self.own_code() {
            let mut gap = 0.0;
            if !below.is_empty() {
                // The line breaks here if it has to.
                below.append(" ", 0.0, plain(NEUTRAL_TEXT, color));
                gap = 4.0;
            }
            below.append(own, gap, code(NEUTRAL_TEXT, color));
        }
        Words::styled(ui, title, below, self.wrong, width)
    }

    /// The code, unless it is the title already, or the row says what is wrong instead.
    fn own_code(&self) -> Option<&'a str> {
        let shown = !self.code.is_empty() && self.title != self.code && !self.wrong;
        shown.then_some(self.code)
    }

    /// The whole row is about what went wrong, and not only its second line.
    fn is_error(&self) -> bool {
        self.wrong && self.sub.is_empty()
    }

    fn describe(&self, ui: &Ui, response: &Response) {
        let title = match self.you {
            true => Cow::Owned(format!("{} {YOU}", self.title)),
            false => Cow::Borrowed(self.title),
        };
        response.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Label, true, &*title));
        if self.is_error() {
            announce(response, Tone::Error, &title);
        }
        let sub = Some(self.sub).filter(|sub| !sub.is_empty());
        let below: Vec<_> = sub.into_iter().chain(self.own_code()).collect();
        if !below.is_empty() {
            let below = below.join(", ");
            paint::describe(response, |node| node.set_description(&*below));
        }
        if let Some(sentence) = sub.filter(|_| self.wrong || self.news) {
            // Something of its own, so that it is read out when it comes.
            let told = ui.interact(response.rect, response.id.with("told"), Sense::hover());
            told.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Label, true, sentence));
            let tone = if self.wrong { Tone::Error } else { Tone::Info };
            announce(&told, tone, sentence);
        }
    }

    /// Between the padding of the row and its words.
    fn lead_width(&self) -> f32 {
        const GAP: f32 = 12.0;
        /// The words start in one line with those of a [`settings_link`].
        const BESIDE_AVATAR: f32 = 8.0;
        match self.lead {
            _ if self.below_people => AVATAR + BESIDE_AVATAR,
            Lead::None => 0.0,
            Lead::Avatar(..) | Lead::Washed(..) => AVATAR + BESIDE_AVATAR,
            Lead::Icon(..) => ICON + GAP,
        }
    }

    /// `left` is the middle of the left edge.
    fn paint_lead(&self, ui: &Ui, pal: &Palette, left: Pos2) {
        let size = lead_size(self.lead);
        let room = if self.below_people { AVATAR } else { size };
        let square = Rect::from_center_size(left + vec2(room / 2.0, 0.0), egui::Vec2::splat(size));
        match self.lead {
            Lead::None => {}
            Lead::Icon(icon, color) => {
                let plain = match self.is_error() {
                    true => danger_text(pal),
                    false => pal.text_muted,
                };
                icons::paint(ui, icon, square, color.unwrap_or(plain));
            }
            Lead::Washed(icon, color) => paint_washed(ui, icon, square, color),
            Lead::Avatar(name, presence) => {
                let below = paint::surface(ui, pal);
                paint_person(ui.painter(), pal, square, name, presence, below);
            }
        }
    }
}

const AVATAR: f32 = 32.0;
const ICON: f32 = 18.0;

fn lead_size(lead: Lead) -> f32 {
    match lead {
        Lead::None => 0.0,
        Lead::Icon(..) => ICON,
        Lead::Avatar(..) | Lead::Washed(..) => AVATAR,
    }
}

/// An icon on a wash of its color, as large as the avatars around it.
pub(super) fn paint_washed(ui: &Ui, icon: Icon, rect: Rect, color: Color32) {
    let wash = color.gamma_multiply(0.14);
    ui.painter().rect_filled(rect, CONTROL_RADIUS, wash);
    let square = Rect::from_center_size(rect.center(), egui::Vec2::splat(ICON));
    icons::paint(ui, icon, square, color);
}

fn row_height(words: &Words) -> f32 {
    (words.height() + 24.0).max(48.0)
}

/// [`SettingsRow`] in short. Pass an empty `sub` to leave the line out.
pub fn settings_row<R>(
    ui: &mut Ui,
    pal: &Palette,
    title: &str,
    sub: &str,
    control: impl FnOnce(&mut Ui) -> R,
) -> R {
    SettingsRow::new(title).sub(sub).show(ui, pal, control)
}

/// A row of a group that goes somewhere, such as a conversation. All of it is one control.
pub fn settings_link(ui: &mut Ui, pal: &Palette, row: NavRow) -> Response {
    group_row(ui, pal);
    // What the row draws starts and ends where the words of the other rows do.
    Frame::NONE
        .inner_margin(Margin::symmetric(8, 4))
        .show(ui, |ui| row.washed().show(ui, pal))
        .inner
}

/// Rows of a group that are on their way, where each [`settings_link`] will have its icon and words.
pub fn settings_skeleton(ui: &mut Ui, pal: &Palette, rows: usize) {
    group_row(ui, pal);
    let margin = Margin::symmetric(ROW_PAD as i8 - 4, 8);
    let frame = Frame::NONE.inner_margin(margin);
    frame.show(ui, |ui| super::skeleton(ui, pal, rows));
}

/// A setting that is typed. The label of the field is the title of the row, and its help or its
/// error is the line below that. Returns the response of the field.
pub fn settings_field(ui: &mut Ui, pal: &Palette, field: Field) -> Response {
    let ((title, sub, wrong), field) = field.at_the_end_of_row();
    let row = SettingsRow::new(title).sub(sub).wrong(wrong);
    row.show(ui, pal, |ui| {
        let size = vec2(ui.available_width().min(280.0), 32.0);
        let down = Layout::top_down(Align::Min);
        ui.allocate_ui_with_layout(size, down, |ui| field.show(ui, pal))
            .inner
    })
}

/// A setting that is on or off. The whole row is the switch, and `title` is its name. Returns the
/// new value when it was used.
pub fn settings_switch(
    ui: &mut Ui,
    pal: &Palette,
    title: &str,
    sub: &str,
    on: bool,
) -> Option<bool> {
    let (rect, inner) = group_row(ui, pal);
    let words = Words::lay(ui, pal, title, sub, inner.width() - 36.0 - ROW_PAD);
    let size = vec2(rect.width(), row_height(&words));
    let (area, response) = ui.allocate_exact_size(size, Sense::click());
    choice::describe_switch(ui, &response, on, title);
    if !sub.is_empty() {
        paint::describe(&response, |node| node.set_description(sub));
    }
    let area = area.shrink2(vec2(ROW_PAD, 0.0));
    words.paint(ui, area.left_center());
    choice::paint_switch_at_end(ui, pal, area, on, &response);
    paint::finish(ui, response).clicked().then_some(!on)
}

/// Anything else between the hairlines of a group, with the padding of a row.
pub fn settings_block<R>(ui: &mut Ui, pal: &Palette, add: impl FnOnce(&mut Ui) -> R) -> R {
    group_row(ui, pal);
    let margin = Margin::symmetric(ROW_PAD as i8, 12);
    Frame::NONE
        .inner_margin(margin)
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing.y = 8.0;
            add(ui)
        })
        .inner
}

/// The hairline above every row but the first. Found from the position, so rows may come and go or
/// sit in a disabled scope. Returns the space for the row and that space without its padding.
fn group_row(ui: &mut Ui, pal: &Palette) -> (Rect, Rect) {
    let rect = ui.available_rect_before_wrap();
    let group = ui
        .stack()
        .iter()
        .find(|node| node.tags().contains(GROUP))
        .filter(|group| rect.top() - group.max_rect.top() >= 1.0);
    if let Some(group) = group {
        // It belongs to the group, so a row that is off does not dim it.
        let mut painter = ui.painter().clone();
        painter.set_opacity(*group.tags().get_downcast(GROUP).unwrap_or(&1.0));
        painter.hline(
            egui::Rangef::new(rect.left() + ROW_PAD, rect.right()),
            rect.top(),
            Stroke::new(1.0, pal.border_soft),
        );
    }
    (rect, rect.shrink2(vec2(ROW_PAD, 0.0)))
}

/// A thin line across the width that is left.
pub fn hairline(ui: &mut Ui, pal: &Palette) {
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 1.0), Sense::hover());
    ui.painter().hline(
        rect.x_range(),
        rect.center().y,
        Stroke::new(1.0, pal.border_soft),
    );
}

/// The title of a page, with an optional line about it.
pub fn page_title(ui: &mut Ui, pal: &Palette, title: &str, sub: &str) -> Response {
    let shown = ui.scope(|ui| {
        ui.spacing_mut().item_spacing.y = 4.0;
        let label = ui.add(plain(super::heading(title, 20.0, pal.text_bright)));
        paint::describe_heading(&label, title);
        if !sub.is_empty() {
            wrapped(ui, text(sub, BUTTON_TEXT, pal.text_muted));
        }
        label
    });
    shown.inner
}
