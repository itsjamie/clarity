//! Rows in sidebars and lists, with their badges and section headers.

use std::{borrow::Cow, sync::Arc};

use egui::{
    Align, Color32, CornerRadius, FontFamily, FontId, Galley, Id, Pos2, Rect, Response, Sense, Ui,
    Vec2, WidgetInfo, WidgetType, pos2, style::ScrollAnimation, vec2,
};

use super::{
    avatar::{Presence, paint_person},
    button::Size,
    menu::{explained, tooltip},
    paint::{self, Look, line},
    place::{self, Add},
};
use crate::{
    icons::{self, Icon},
    theme::{BUTTON_TEXT, CONTROL_RADIUS, NEUTRAL_TEXT, Palette, medium},
};

/// Something new behind a row or a button. Counts of zero show nothing.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Badge {
    #[default]
    None,
    /// White: new messages.
    Unread(u32),
    /// Red: messages that name you, or requests that wait for you.
    Mention(u32),
    /// Something new without a count.
    Dot,
    /// A muted conversation: its bell, and in quiet grey how much is unread there. It asks for
    /// nothing, so its row stays dimmed.
    Muted { unread: u32, mentions: u32 },
    /// Green: somebody has a room open there. The screen in it tells it from a number, also without
    /// its color. Whatever it stands on says it in words.
    Room,
}

impl Badge {
    /// Whether it asks for attention.
    pub fn any(self) -> bool {
        match self {
            Self::None | Self::Muted { .. } | Self::Room => false,
            Self::Unread(count) | Self::Mention(count) => count > 0,
            Self::Dot => true,
        }
    }

    /// In words, for assistive technology.
    pub fn text(self) -> Option<String> {
        match self {
            Self::None | Self::Room => None,
            Self::Unread(count) => shown(count).map(|count| format!("{count} unread")),
            Self::Mention(count) => shown(count).map(|count| format!("{count} new for you")),
            Self::Dot => Some("New".to_owned()),
            Self::Muted { unread, mentions } => {
                let mut words = "Muted".to_owned();
                if let Some(unread) = shown(unread) {
                    words += &format!(", {unread} unread");
                }
                if let Some(count) = shown(mentions) {
                    let s = if mentions == 1 { "" } else { "s" };
                    words += &format!(", {count} mention{s}");
                }
                Some(words)
            }
        }
    }

    /// As it shows. More than 99 is "99+".
    pub fn label(self) -> Option<String> {
        match self {
            Self::Unread(count) | Self::Mention(count) => shown(count),
            Self::Muted { unread, .. } => shown(unread),
            Self::None | Self::Dot | Self::Room => None,
        }
    }
}

/// A count as a small mark shows it. More than 99 is only "many".
fn shown(count: u32) -> Option<String> {
    match count {
        0 => None,
        1..=99 => Some(count.to_string()),
        _ => Some("99+".to_owned()),
    }
}

/// Between the edge of a row, its lead and its words.
const EDGE: f32 = 8.0;
const DOT: f32 = 8.0;
pub(super) const YOU: &str = "(you)";

/// The current row of a list, as of the last pass that drew it.
#[derive(Clone, Copy)]
struct Current {
    /// The pass in which it became the current one, or in which its list got too small for it.
    since: u64,
    last: u64,
    view: Rect,
}

/// For the current row of a list. Scrolls to it when it becomes that, in case that happened
/// somewhere else, such as with a shortcut or in the search, and when its list gets too small for
/// it. Otherwise people scroll where they like.
pub(crate) fn stay_in_view(ui: &Ui, id: Id, rect: Rect) {
    /// After so many passes egui shows where it scrolled to.
    const SCROLLS: u64 = 2;
    /// A new list learns its size on the way, so the first place may be wrong.
    const TRIES: u64 = 3;
    let key = id.with("in view");
    let (now, view) = (ui.ctx().cumulative_pass_nr(), ui.clip_rect());
    let inside = |view: Rect| view.contains_rect(rect);
    let before: Option<Current> = ui.data(|data| data.get_temp(key));
    let since = match before {
        Some(before) if before.last + 1 >= now => {
            let smaller = before.view.height() > view.height() && inside(before.view);
            if smaller { now } else { before.since }
        }
        _ => now,
    };
    let last = now;
    ui.data_mut(|data| data.insert_temp(key, Current { since, last, view }));
    let age = now - since;
    if age < TRIES * SCROLLS && !inside(view) {
        if age.is_multiple_of(SCROLLS) {
            // A bit of its neighbors says that the list goes on.
            let shown = rect.expand2(vec2(0.0, rect.height() / 2.0));
            ui.scroll_to_rect_animation(shown, None, ScrollAnimation::none());
        }
        ui.ctx().request_repaint();
    }
}

/// Height and text of a badge in a row, and of the smaller one on an icon.
const IN_ROW: [f32; 2] = [18.0, 11.5];
const ON_ICON: [f32; 2] = [16.0, 11.0];
/// The bell of a muted conversation, and the space between it and its number.
const BELL: f32 = 16.0;
const BESIDE_BELL: f32 = 4.0;

fn beside_bell(ui: &Ui, badge: Badge, color: Color32) -> Arc<Galley> {
    let label = badge.label().unwrap_or_default();
    line(ui, &label, FontId::proportional(12.0), color, f32::INFINITY)
}

fn badge_size(ui: &Ui, badge: Badge, [height, font]: [f32; 2]) -> Vec2 {
    match (badge, badge.label()) {
        (Badge::Dot, _) => Vec2::splat(DOT),
        (Badge::Room, _) => Vec2::splat(height),
        (Badge::Muted { .. }, None) => Vec2::splat(BELL),
        (Badge::Muted { .. }, Some(_)) => {
            let count = beside_bell(ui, badge, Color32::WHITE).size().x;
            vec2(BELL + BESIDE_BELL + count, BELL)
        }
        (_, Some(label)) => {
            let font = FontId::new(font, medium());
            let text = line(ui, &label, font, Color32::WHITE, f32::INFINITY);
            vec2((text.size().x + height * 0.55).max(height), height)
        }
        _ => Vec2::ZERO,
    }
}

/// Paints a badge centered on `at`, for a control that no part of the kit covers. On an icon or a
/// tile it is smaller, cut out with a ring of the surface color `cut`, and grows to the right. Say
/// what it means with [`Badge::text`] in the description of the control.
pub fn paint_badge(ui: &Ui, pal: &Palette, at: Pos2, badge: Badge, cut: Option<Color32>) {
    let label = badge.label();
    let form = if cut.is_some() { ON_ICON } else { IN_ROW };
    let mut rect = Rect::from_center_size(at, badge_size(ui, badge, form));
    if rect.width() == 0.0 {
        return;
    }
    if let Badge::Muted { .. } = badge {
        return paint_muted(ui, rect, badge, pal.text_dim);
    }
    let round = |rect: Rect| CornerRadius::same((rect.height() / 2.0).round() as u8);
    let painter = ui.painter();
    if let Some(cut) = cut {
        rect = rect.translate(vec2((rect.width() - rect.height()) / 2.0, 0.0));
        let outer = rect.expand(2.0);
        painter.rect_filled(outer, round(outer), cut);
    }
    let (fill, text) = match badge {
        Badge::Mention(_) => (pal.red, paint::on_red(pal)),
        Badge::Room => (pal.green, pal.page),
        _ => (pal.text_bright, pal.page),
    };
    painter.rect_filled(rect, round(rect), fill);
    if badge == Badge::Room {
        let screen = Rect::from_center_size(rect.center(), Vec2::splat(rect.height() - 4.0));
        icons::paint(ui, Icon::Monitor, screen, text);
    }
    if let Some(label) = label {
        let font = FontId::new(form[1], medium());
        let text = line(ui, &label, font, text, f32::INFINITY);
        let left = rect.center().x - text.size().x / 2.0;
        paint::put(ui, pos2(left, rect.center().y), text);
    }
}

fn paint_muted(ui: &Ui, rect: Rect, badge: Badge, color: Color32) {
    let bell = Rect::from_center_size(
        rect.left_center() + vec2(BELL / 2.0, 0.0),
        Vec2::splat(BELL),
    );
    icons::paint(ui, Icon::BellOff, bell, color);
    let count = bell.right_center() + vec2(BESIDE_BELL, 0.0);
    paint::put(ui, count, beside_bell(ui, badge, color));
}

enum Lead<'a> {
    None,
    Icon(Icon, Option<Color32>),
    Avatar(&'a str, Presence),
}

/// A full-width row that goes somewhere: a place in a sidebar, a person, a search result.
///
/// From left to right: icon or avatar, label, status, caption, badge. Trailing controls take the
/// place of the caption and the badge while they show, so nothing else moves.
#[must_use = "call show"]
pub struct NavRow<'a> {
    label: &'a str,
    you: bool,
    lead: Lead<'a>,
    size: Size,
    selected: Option<bool>,
    dimmed: bool,
    unread: bool,
    badge: Badge,
    caption: Option<&'a str>,
    subtitle: Option<&'a str>,
    indent: f32,
    id: Option<Id>,
    washed: bool,
    status: Option<Add<'a>>,
    trailing: Option<Add<'a>>,
    keep_trailing: bool,
    /// From the trailing controls to the edge of the row.
    end: f32,
    in_column: bool,
    result: bool,
    tone: Option<Color32>,
}

impl<'a> NavRow<'a> {
    /// 32 tall, 36 with an avatar, 48 with a subtitle.
    pub fn new(label: &'a str) -> Self {
        Self {
            label,
            you: false,
            lead: Lead::None,
            size: Size::Regular,
            selected: None,
            dimmed: false,
            unread: false,
            badge: Badge::None,
            caption: None,
            subtitle: None,
            indent: 0.0,
            id: None,
            washed: false,
            status: None,
            trailing: None,
            keep_trailing: false,
            end: 4.0,
            in_column: false,
            result: false,
            tone: None,
        }
    }

    pub fn icon(mut self, icon: Icon) -> Self {
        self.lead = Lead::Icon(icon, None);
        self
    }

    /// An icon that states a fact with its color, such as a green speaker for a live call.
    pub fn icon_colored(mut self, icon: Icon, color: Color32) -> Self {
        self.lead = Lead::Icon(icon, Some(color));
        self
    }

    /// States a fact with the color of its label and icon, such as a green "Connected".
    pub fn tone(mut self, color: Color32) -> Self {
        self.tone = Some(color);
        self
    }

    pub fn avatar(mut self, name: &'a str, presence: Presence) -> Self {
        self.lead = Lead::Avatar(name, presence);
        self
    }

    /// Its icon stands on a wash like those of the rows around it, see [`super::settings_link`].
    pub(super) fn washed(mut self) -> Self {
        self.washed = true;
        self
    }

    /// `Compact` is 28 tall with an avatar of 20, for people under a voice channel.
    pub fn size(mut self, size: Size) -> Self {
        self.size = size;
        self
    }

    /// The one that is open. It scrolls into view when it becomes that, so a shortcut to the next
    /// place shows where it went.
    pub fn selected(mut self, selected: bool) -> Self {
        self.selected = Some(selected);
        self
    }

    /// One of the results under a field that keeps the focus, so Tab skips it. `marked` is the one
    /// that Enter opens. It has the ring that focus would have.
    pub fn result(mut self, marked: bool) -> Self {
        self.selected = Some(marked);
        self.result = true;
        self
    }

    /// Whether this is you. Adds a quiet "(you)" after the label.
    pub fn you(mut self, you: bool) -> Self {
        self.you = you;
        self
    }

    /// Ended or offline. Still readable. A muted conversation is so by its badge.
    pub fn dimmed(mut self, dimmed: bool) -> Self {
        self.dimmed = dimmed;
        self
    }

    /// Bright and medium weight.
    pub fn unread(mut self, unread: bool) -> Self {
        self.unread = unread;
        self
    }

    pub fn badge(mut self, badge: Badge) -> Self {
        self.badge = badge;
        self
    }

    /// A quiet word at the end of the row, such as "2h" or the group of a search result.
    pub fn caption(mut self, caption: &'a str) -> Self {
        self.caption = Some(caption);
        self
    }

    /// A second line under the label.
    pub fn subtitle(mut self, subtitle: &'a str) -> Self {
        self.subtitle = Some(subtitle);
        self
    }

    /// Starts the words where small rows of one line do, for a sidebar that has several kinds.
    pub fn in_column(mut self) -> Self {
        self.in_column = true;
        self
    }

    /// Moves the content to the right. 32 puts an avatar under the label of the row above.
    pub fn indent(mut self, indent: f32) -> Self {
        self.indent = indent;
        self
    }

    /// Keeps focus on this row when rows above it come and go. Use the id of what it stands for.
    pub fn id_salt(mut self, salt: impl egui::AsId) -> Self {
        self.id = Some(Id::new(salt));
        self
    }

    /// Icons or a pill that always show, such as a muted microphone.
    pub fn status(mut self, add: impl FnOnce(&mut Ui) + 'a) -> Self {
        self.status = Some(Box::new(add));
        self
    }

    /// Trailing controls appear on hover, focus or selection. They get their own responses.
    pub fn trailing(mut self, add: impl FnOnce(&mut Ui) + 'a) -> Self {
        self.trailing = Some(Box::new(add));
        self
    }

    /// The last trailing control has a fill, whose edge then stands in line with the badges of other
    /// rows. Without a fill it is the icon that does.
    pub fn filled_end(mut self) -> Self {
        self.end = EDGE;
        self
    }

    /// Shows the trailing controls all the time, for lists on a page.
    pub fn keep_trailing(mut self) -> Self {
        self.keep_trailing = true;
        self
    }

    fn height(&self) -> f32 {
        // Results are of all kinds, so they share one height.
        let person = matches!(self.lead, Lead::Avatar(..)) || self.result;
        match self.subtitle {
            Some(_) => 48.0,
            None if person && self.size == Size::Regular => 36.0,
            None => self.size.height(),
        }
    }

    fn avatar_size(&self) -> f32 {
        match (self.size, self.subtitle) {
            (Size::Compact, _) => 20.0,
            _ if self.in_column => 24.0,
            (_, Some(_)) => 32.0,
            (Size::Regular, _) => 24.0,
            (Size::Large, _) => 28.0,
        }
    }

    /// Selected or unread. These stand out from the rest at first sight.
    fn bright(&self) -> bool {
        self.selected == Some(true) || self.unread
    }

    fn faint(&self) -> bool {
        self.dimmed || matches!(self.badge, Badge::Muted { .. })
    }

    /// The color of the words beside the label.
    fn quiet(&self, pal: &Palette) -> Color32 {
        // On the lighter fill of a selection `text_dim` cannot be read.
        if self.selected == Some(true) {
            pal.text_muted
        } else {
            pal.text_dim
        }
    }

    pub fn show(mut self, ui: &mut Ui, pal: &Palette) -> Response {
        let size = vec2(ui.available_width(), self.height());
        let (auto, rect) = ui.allocate_space(size);
        let id = self.id.map_or(auto, |salt| ui.id().with(("row", salt)));
        let sense = if self.result {
            Sense::CLICK
        } else {
            Sense::click()
        };
        let response = ui.interact(rect, id, sense);
        if self.selected == Some(true) && !self.result {
            stay_in_view(ui, id, rect);
        }
        let name = if self.you {
            Cow::Owned(format!("{} {YOU}", self.label))
        } else {
            Cow::Borrowed(self.label)
        };
        self.describe(ui, &response, &name);

        let marked = self.result && self.selected == Some(true);
        let look = if self.result && !marked {
            // Only one row stands out, or nobody could tell which one Enter opens.
            Look::default()
        } else {
            Look::of(ui, &response)
        };
        let below = self.paint_fill(ui, pal, rect, look);
        let mut words = rect;
        words.min.x = self.paint_lead(ui, pal, rect, below, look);
        let (right, caption_cut) = self.show_end(ui, pal, words, &response, look);
        words.max.x = right;
        let elided = self.paint_words(ui, pal, words, look);
        let radius = f32::from(CONTROL_RADIUS);
        if marked {
            paint::ring(ui, rect.shrink(2.0), radius - 2.0);
        } else {
            paint::inner_ring(ui, rect, radius, &response);
        }
        let response = paint::finish(ui, response);
        if elided || caption_cut {
            let about = match (self.subtitle, self.caption) {
                (Some(subtitle), Some(caption)) => Cow::Owned(format!("{subtitle}\n{caption}")),
                (subtitle, caption) => Cow::Borrowed(subtitle.or(caption).unwrap_or_default()),
            };
            explained(response, pal, &name, None, &about)
        } else {
            response
        }
    }

    fn describe(&self, ui: &Ui, response: &Response, name: &str) {
        let enabled = ui.is_enabled();
        response.widget_info(|| match self.selected {
            Some(on) => WidgetInfo::selected(WidgetType::SelectableLabel, enabled, on, name),
            None => WidgetInfo::labeled(WidgetType::Button, enabled, name),
        });
        let presence = match self.lead {
            Lead::Avatar(_, presence) => presence.text(),
            _ => None,
        };
        let badge = self.badge.text();
        let more: Vec<_> = [presence, self.subtitle, self.caption, badge.as_deref()]
            .into_iter()
            .flatten()
            .collect();
        if !more.is_empty() {
            paint::describe(response, |node| node.set_description(more.join(", ")));
        }
    }

    /// Returns the opaque color that is now behind the content.
    fn paint_fill(&self, ui: &Ui, pal: &Palette, rect: Rect, look: Look) -> Color32 {
        let below = paint::surface(ui, pal);
        let step = paint::step_up(pal, below);
        let fill = if look.pressed {
            step.gamma_multiply(0.85)
        } else if self.selected == Some(true) {
            step.lerp_to_gamma(paint::lighten(step, 0.03), look.hover)
        } else {
            Color32::TRANSPARENT.lerp_to_gamma(step.gamma_multiply(0.55), look.hover)
        };
        ui.painter()
            .rect_filled(rect, CornerRadius::same(CONTROL_RADIUS), fill);
        // The current page stays distinct from a hovered or focused neighbor. Leave the
        // outer two points for the focus ring, and keep the text and icons in their columns.
        if self.selected == Some(true) && !self.result {
            let mark = Rect::from_center_size(rect.left_center() + vec2(4.5, 0.0), vec2(3.0, 16.0));
            ui.painter().rect_filled(mark, 2, pal.accent);
        }
        below.blend(fill)
    }

    /// Returns where the words start.
    fn paint_lead(&self, ui: &Ui, pal: &Palette, rect: Rect, below: Color32, look: Look) -> f32 {
        let compact = self.size == Size::Compact;
        // The same column for icons and avatars keeps labels in one line down the sidebar.
        let slot = if compact {
            20.0
        } else {
            self.avatar_size().max(24.0)
        };
        let left = rect.left() + EDGE + self.indent;
        let square = |size| {
            let middle = pos2(left + slot / 2.0, rect.center().y);
            Rect::from_center_size(middle, Vec2::splat(size))
        };
        match self.lead {
            Lead::None => return left,
            Lead::Icon(icon, color) => {
                let rest = if self.bright() {
                    pal.text
                } else if self.faint() {
                    pal.text_faint
                } else {
                    pal.text_dim
                };
                let rest = rest.lerp_to_gamma(pal.text, look.hover);
                let color = color.or(self.tone).unwrap_or(rest);
                if self.washed {
                    super::page::paint_washed(ui, icon, square(self.avatar_size()), color);
                    return left + slot + EDGE;
                }
                icons::paint(ui, icon, square(if compact { 16.0 } else { 18.0 }), color);
            }
            Lead::Avatar(name, presence) => {
                let mut painter = ui.painter().clone();
                if self.faint() && !self.bright() {
                    painter.multiply_opacity(0.6);
                }
                let square = square(self.avatar_size());
                paint_person(&painter, pal, square, name, presence, below);
            }
        }
        left + slot + EDGE
    }

    /// Everything after the label: status, caption, badge and trailing controls. `rect` is the row
    /// without its lead. Returns where the words end and whether the caption was cut.
    fn show_end(
        &mut self,
        ui: &mut Ui,
        pal: &Palette,
        rect: Rect,
        response: &Response,
        look: Look,
    ) -> (f32, bool) {
        let hovered = ui.rect_contains_pointer(response.rect) || look.hover >= 1.0;
        let reveal = self.trailing.is_some()
            && (self.keep_trailing
                || self.selected == Some(true)
                || (hovered && !super::layer::opened_beside(ui, response.rect))
                || response.has_focus()
                || paint::keyboard_focus(ui, response)
                // Focus that is about to move from the row to its controls must find them.
                || response.lost_focus()
                || super::layer::holds_open(ui, response.rect)
                || super::menu::is_open(response));
        let hidden = !reveal && paint::tabbing_back(ui);
        let trailing = self.trailing.take().filter(|_| reveal || hidden);
        // Always make this child, so that ids of the rows below do not depend on hover.
        let bounds = Rect::from_min_max(rect.min, rect.max - vec2(self.end, 0.0));
        let (_, used) = place::row(ui, bounds, Align::Max, |ui| {
            ui.spacing_mut().item_spacing.x = 2.0;
            if hidden {
                ui.set_opacity(0.0);
            }
            if let Some(trailing) = trailing {
                trailing(ui);
            }
        });
        let middle = rect.center().y;
        let mut right = if reveal {
            used.left() - 6.0
        } else {
            rect.right() - EDGE
        };
        let mut caption_cut = false;
        if !reveal || self.keep_trailing {
            let size = badge_size(ui, self.badge, IN_ROW);
            if size.x > 0.0 {
                let place = Rect::from_center_size(pos2(right - size.x / 2.0, middle), size);
                if let Badge::Muted { .. } = self.badge {
                    paint_muted(ui, place, self.badge, self.quiet(pal));
                    let mark = ui.interact(place, response.id.with("muted"), Sense::hover());
                    tooltip(mark, pal, &self.badge.text().unwrap_or_default(), None);
                } else {
                    paint_badge(ui, pal, place.center(), self.badge, None);
                }
                right -= size.x + 6.0;
            }
            if let Some(caption) = self.caption {
                let font = FontId::new(12.0, FontFamily::Proportional);
                let room = (right - rect.left()) * 0.5;
                let caption = line(ui, caption, font, self.quiet(pal), room);
                caption_cut = caption.elided;
                let start = right - caption.size().x;
                paint::put(ui, pos2(start, middle), caption);
                right = start - EDGE;
            }
        }
        if let Some(status) = self.status.take() {
            let bounds = Rect::from_min_max(rect.min, pos2(right, rect.bottom()));
            let (_, used) = place::row(ui, bounds, Align::Max, |ui| {
                ui.spacing_mut().item_spacing.x = 6.0;
                status(ui);
            });
            if used.width() > 1.0 {
                right = used.left() - EDGE;
            }
        }
        (right, caption_cut)
    }

    /// The label and the line below it. Returns whether either is cut.
    fn paint_words(&self, ui: &Ui, pal: &Palette, rect: Rect, look: Look) -> bool {
        let (rest, over) = match (self.bright(), self.subtitle, self.faint()) {
            _ if let Some(tone) = self.tone => (tone, tone),
            (true, ..) => (pal.text_bright, pal.text_bright),
            // It has to stand out from the line below it.
            (_, Some(_), false) => (pal.text, pal.text_bright),
            (_, None, true) => (pal.text_dim, pal.text),
            _ => (pal.text_muted, pal.text),
        };
        let family = if self.unread || self.tone.is_some() {
            medium()
        } else {
            FontFamily::Proportional
        };
        let room = rect.width().max(0.0);
        let font = FontId::new(BUTTON_TEXT, family);
        let color = rest.lerp_to_gamma(over, look.hover);
        let you = self.you.then(|| self.quiet(pal));
        let (label, mut elided) = person_name(ui, self.label, you, (font, color), room);
        let apart = if self.subtitle.is_some() { 9.0 } else { 0.0 };
        let mut at = rect.left_center() - vec2(0.0, apart);
        for part in label {
            let width = part.size().x;
            paint::put(ui, at, part);
            at.x += width + 4.0;
        }
        if let Some(subtitle) = self.subtitle {
            let font = FontId::new(12.0, FontFamily::Proportional);
            let color = if self.faint() {
                self.quiet(pal)
            } else {
                pal.text_muted
            };
            let subtitle = line(ui, subtitle, font, color, room);
            elided |= subtitle.elided;
            paint::put(ui, rect.left_center() + vec2(0.0, apart), subtitle);
        }
        elided
    }
}

/// The name of somebody on one line, and of yourself with "(you)" after it, in the color of `you`.
/// Where those two have no room it is only "You". Returns the words from left to right, 4 apart,
/// and whether the name is not all there.
pub(crate) fn person_name(
    ui: &Ui,
    name: &str,
    you: Option<Color32>,
    (font, color): (FontId, Color32),
    room: f32,
) -> (Vec<Arc<Galley>>, bool) {
    let after = you.map(|quiet| {
        let font = FontId::proportional(font.size);
        line(ui, YOU, font, quiet, f32::INFINITY)
    });
    let taken = after.as_ref().map_or(0.0, |after| after.size().x + 4.0);
    let whole = line(ui, name, font.clone(), color, room - taken);
    let elided = whole.elided;
    let words = match after {
        Some(_) if elided => vec![line(ui, "You", font, color, room)],
        after => [Some(whole), after].into_iter().flatten().collect(),
    };
    (words, elided)
}

/// The name of a group of rows, with an optional control at the end, usually a plus button.
pub fn section(ui: &mut Ui, pal: &Palette, label: &str, trailing: impl FnOnce(&mut Ui)) {
    let size = vec2(ui.available_width(), 28.0);
    let (rect, response) = ui.allocate_exact_size(size, Sense::hover());
    response.widget_info(|| WidgetInfo::labeled(WidgetType::Label, true, label));
    paint::describe_heading(&response, label);
    let bounds = Rect::from_min_max(rect.min, rect.max - vec2(4.0, 0.0));
    let (_, used) = place::row(ui, bounds, Align::Max, |ui| {
        ui.spacing_mut().item_spacing.x = 2.0;
        trailing(ui);
    });
    let left = rect.left() + 8.0;
    let room = used.left().min(rect.right() - 8.0) - left - 8.0;
    let font = FontId::new(NEUTRAL_TEXT - 0.5, medium());
    let label = line(ui, label, font, pal.text_dim, room);
    paint::put(ui, pos2(left, rect.center().y), label);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn badges_count_to_99_and_say_nothing_about_zero() {
        assert_eq!(Badge::Unread(1).label().as_deref(), Some("1"));
        assert_eq!(Badge::Mention(99).label().as_deref(), Some("99"));
        assert_eq!(Badge::Mention(100).label().as_deref(), Some("99+"));
        for quiet in [Badge::None, Badge::Unread(0), Badge::Mention(0)] {
            assert_eq!(quiet.label(), None);
            assert_eq!(quiet.text(), None);
        }
        assert_eq!(Badge::Dot.label(), None);
        assert_eq!(Badge::Dot.text().as_deref(), Some("New"));
        assert_eq!(Badge::Unread(3).text().as_deref(), Some("3 unread"));
        assert_eq!(Badge::Mention(1).text().as_deref(), Some("1 new for you"));
        assert_eq!(Badge::Mention(3).text().as_deref(), Some("3 new for you"));
    }

    #[test]
    fn a_screen_reader_hears_the_number_that_everybody_else_sees() {
        let many = Badge::Muted {
            unread: 120,
            mentions: 120,
        };
        for (badge, words) in [
            (Badge::Unread(120), "99+ unread"),
            (Badge::Mention(120), "99+ new for you"),
            (many, "Muted, 99+ unread, 99+ mentions"),
        ] {
            assert_eq!(badge.label().as_deref(), Some("99+"));
            assert_eq!(badge.text().as_deref(), Some(words));
        }
    }

    #[test]
    fn a_muted_badge_counts_and_asks_for_nothing() {
        for (unread, mentions, number, words) in [
            (0, 0, None, "Muted"),
            (12, 0, Some("12"), "Muted, 12 unread"),
            (12, 1, Some("12"), "Muted, 12 unread, 1 mention"),
            (240, 2, Some("99+"), "Muted, 99+ unread, 2 mentions"),
        ] {
            let muted = Badge::Muted { unread, mentions };
            assert_eq!(muted.label().as_deref(), number);
            assert_eq!(muted.text().as_deref(), Some(words));
            assert!(!muted.any());
        }
    }
}
