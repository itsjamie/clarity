//! Buttons with a label, buttons with only an icon, and copy buttons.

use egui::{
    Color32, CornerRadius, FontId, Id, Pos2, Rect, Response, Stroke, StrokeKind, Ui, Vec2,
    WidgetInfo, WidgetType, accesskit, pos2, response::Flags, vec2,
};

use super::{
    feedback,
    menu::{explained, raised_frame, tooltip},
    paint::{self, Look},
    place,
    row::{Badge, paint_badge},
};
use crate::{
    icons::{self, Icon},
    theme::{BUTTON_PADDING, BUTTON_TEXT, CONTROL_RADIUS, Palette},
};

/// What a button is for. At most one `Primary` per view.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Kind {
    Primary,
    #[default]
    Neutral,
    /// Nothing until the pointer is over it.
    Ghost,
    /// The same for a fact that opens more about itself: like the small text beside it.
    Quiet,
    /// The same over a picture, which can have any color. It needs the shade of a
    /// [`super::PictureBar`] behind it.
    Over,
    /// Opens something destructive, or undoes itself easily.
    Danger,
    /// The final step of a destructive confirmation, and nothing else.
    DangerSolid,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Size {
    /// 28, inside rows and banners.
    Compact,
    /// 32
    #[default]
    Regular,
    /// 40, beside form fields and at the end of a dialog.
    Large,
}

impl Size {
    pub fn height(self) -> f32 {
        match self {
            Self::Compact => 28.0,
            Self::Regular => 32.0,
            Self::Large => 40.0,
        }
    }

    fn padding(self) -> f32 {
        match self {
            Self::Compact => 10.0,
            Self::Regular => BUTTON_PADDING,
            Self::Large => 16.0,
        }
    }
}

const ICON: f32 = 16.0;
/// Every icon has some air inside its square.
const AIR: f32 = 2.0;
/// Between the square of an icon and the label. With the air it looks like 8.
const GAP: f32 = 6.0;
/// The bars that show how loud something is.
const BARS: Vec2 = vec2(14.0, 12.0);

/// The colors of a control in one moment.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Ink {
    pub fill: Color32,
    pub edge: Color32,
    pub text: Color32,
}

impl Ink {
    /// The colors of a toggle that is on.
    fn press(&mut self, pal: &Palette, look: Look) {
        self.fill = pal.accent_dim.lerp_to_gamma(
            pal.accent.gamma_multiply(0.26),
            if look.pressed { 1.0 } else { look.hover },
        );
        // A visible outline distinguishes a latched button from a transient hover wash.
        self.edge = pal.accent;
        self.text = pal.accent_text;
    }
}

impl Kind {
    fn font(self) -> FontId {
        match self {
            Self::Quiet => FontId::proportional(12.5),
            _ => paint::control_font(BUTTON_TEXT),
        }
    }

    /// The colors of a control of this kind in `ui`, which may be turned off.
    pub(crate) fn ink(self, ui: &Ui, pal: &Palette, look: Look) -> Ink {
        match self.off(pal) {
            Some(off) if !ui.is_enabled() => off,
            _ => self.on(pal, look, paint::surface(ui, pal)),
        }
    }

    fn on(self, pal: &Palette, look: Look, surface: Color32) -> Ink {
        let clear = Color32::TRANSPARENT;
        // (rest, hover, pressed)
        let (fill, edge, text) = match self {
            Self::Primary => (
                [
                    pal.accent,
                    paint::lighten(pal.accent, 0.14),
                    pal.accent.lerp_to_gamma(pal.page, 0.14),
                ],
                [clear; 2],
                [pal.on_accent; 2],
            ),
            Self::Neutral => {
                let rest = paint::step_up(pal, surface);
                (
                    [
                        rest,
                        paint::lighten(rest, 0.07),
                        rest.lerp_to_gamma(pal.page, 0.18),
                    ],
                    [pal.border, pal.border_strong],
                    [pal.text_bright; 2],
                )
            }
            Self::Ghost | Self::Quiet => (
                [
                    clear,
                    Color32::from_white_alpha(18),
                    Color32::from_white_alpha(30),
                ],
                [clear; 2],
                match self {
                    Self::Quiet => [pal.text_dim, pal.text_bright],
                    _ => [pal.text, pal.text_bright],
                },
            ),
            Self::Over => (
                [
                    clear,
                    Color32::from_white_alpha(30),
                    Color32::from_white_alpha(50),
                ],
                [clear; 2],
                [Color32::WHITE; 2],
            ),
            Self::Danger => (
                [
                    pal.red.gamma_multiply(0.16),
                    pal.red.gamma_multiply(0.26),
                    pal.red.gamma_multiply(0.30),
                ],
                [clear; 2],
                // The wash gets denser, so its text has to get lighter.
                [danger_text(pal), paint::lighten(pal.red, 0.4)],
            ),
            Self::DangerSolid => (
                [
                    pal.red,
                    paint::lighten(pal.red, 0.14),
                    pal.red.lerp_to_gamma(pal.page, 0.14),
                ],
                [clear; 2],
                [paint::on_red(pal); 2],
            ),
        };
        Ink {
            fill: if look.pressed {
                fill[2]
            } else {
                fill[0].lerp_to_gamma(fill[1], look.hover)
            },
            edge: if look.pressed {
                edge[0]
            } else {
                edge[0].lerp_to_gamma(edge[1], look.hover)
            },
            text: text[0].lerp_to_gamma(text[1], look.hover),
        }
    }

    /// Dark text on a faded fill cannot be read, so filled kinds turn into washes while they are
    /// off.
    fn off(self, pal: &Palette) -> Option<Ink> {
        let (fill, text) = match self {
            Self::Primary => (pal.accent, pal.accent_text),
            Self::DangerSolid => (pal.red, danger_text(pal)),
            _ => return None,
        };
        Some(Ink {
            fill: fill.gamma_multiply(0.4),
            edge: Color32::TRANSPARENT,
            text,
        })
    }
}

/// Red text on a red wash. A little lighter than `red`, which would miss 4.5 to 1 there.
pub(crate) fn danger_text(pal: &Palette) -> Color32 {
    paint::lighten(pal.red, 0.22)
}

/// A button with a label.
#[must_use = "call show"]
pub struct Button<'a> {
    label: &'a str,
    about: &'a str,
    pressed: Option<bool>,
    kind: Kind,
    size: Size,
    icon: Option<Icon>,
    short: bool,
    busy: bool,
    enabled: bool,
    full_width: bool,
    floating: bool,
    min_width: f32,
    shortcut: Option<&'a str>,
    hint: Option<&'a str>,
    level: Option<f32>,
}

impl<'a> Button<'a> {
    /// Neutral and regular.
    pub fn new(label: &'a str) -> Self {
        Self {
            label,
            about: "",
            pressed: None,
            kind: Kind::Neutral,
            size: Size::Regular,
            icon: None,
            short: false,
            busy: false,
            enabled: true,
            full_width: false,
            floating: false,
            min_width: 0.0,
            shortcut: None,
            hint: None,
            level: None,
        }
    }

    pub fn primary(label: &'a str) -> Self {
        Self::new(label).kind(Kind::Primary)
    }

    pub fn neutral(label: &'a str) -> Self {
        Self::new(label)
    }

    pub fn ghost(label: &'a str) -> Self {
        Self::new(label).kind(Kind::Ghost)
    }

    pub fn danger(label: &'a str) -> Self {
        Self::new(label).kind(Kind::Danger)
    }

    pub fn kind(mut self, kind: Kind) -> Self {
        self.kind = kind;
        self
    }

    pub fn size(mut self, size: Size) -> Self {
        self.size = size;
        self
    }

    pub fn icon(mut self, icon: Icon) -> Self {
        self.icon = Some(icon);
        self
    }

    /// Only the icon, where there is no room for the label. That goes into the tooltip.
    pub fn short(mut self, short: bool) -> Self {
        self.short = short;
        self
    }

    /// Makes it a toggle. On shows in the accent color and reaches assistive technology.
    pub fn pressed(mut self, pressed: bool) -> Self {
        self.pressed = Some(pressed);
        self
    }

    /// Whom or what it is for, when several buttons on a page have this label: "Let in" about "Mara".
    /// Assistive technology says it after the label, because it does not read the row around the
    /// button.
    pub fn about(mut self, what: &'a str) -> Self {
        self.about = what;
        self
    }

    /// Its request is running. Keeps the width and the focus, and ignores clicks.
    pub fn busy(mut self, busy: bool) -> Self {
        self.busy = busy;
        self
    }

    /// Off when the button cannot work now. `ui.is_enabled()` counts as well.
    pub fn enabled(mut self, enabled: bool) -> Self {
        self.enabled = enabled;
        self
    }

    pub fn full_width(mut self) -> Self {
        self.full_width = true;
        self
    }

    /// Lies over other content, such as the way back to the end of a list: round, with a shadow.
    pub fn floating(mut self) -> Self {
        self.floating = true;
        self
    }

    pub fn min_width(mut self, width: f32) -> Self {
        self.min_width = width;
        self
    }

    /// Named in the tooltip.
    pub fn shortcut(mut self, keys: &'a str) -> Self {
        self.shortcut = Some(keys);
        self
    }

    /// A tooltip that says more than the label, for example why the button is off. Assistive
    /// technology reads it as well.
    pub fn hint(mut self, hint: &'a str) -> Self {
        self.hint = Some(hint);
        self
    }

    /// Small bars at the end that show how loud something is, from 0 to 1. They are flat at 0.
    pub fn level(mut self, level: Option<f32>) -> Self {
        self.level = level;
        self
    }

    pub fn show(self, ui: &mut Ui, pal: &Palette) -> Response {
        if let Some(icon) = self.icon.filter(|_| self.short) {
            return IconButton {
                kind: self.kind,
                pressed: self.pressed,
                busy: self.busy,
                enabled: self.enabled,
                shortcut: self.shortcut,
                hint: self.hint,
                level: self.level,
                ..IconButton::new(icon, self.label).size(self.size.height())
            }
            .show(ui, pal);
        }
        place::on_or_off(ui, self.enabled, |ui, id| self.show_here(ui, pal, id))
    }

    /// The width that fits the whole label, or only the icon if it is [`Self::short`].
    pub fn natural(&self, ui: &Ui) -> f32 {
        if self.short {
            return self.size.height() + self.level.map_or(0.0, |_| BARS.x + AIR);
        }
        let font = self.kind.font();
        let label = paint::line(ui, self.label, font, Color32::WHITE, f32::INFINITY);
        (label.size().x + self.around()).max(self.size.height())
    }

    fn padding(&self) -> f32 {
        match self.kind {
            // As much as there is around the icon alone.
            Kind::Quiet => 6.0,
            _ => self.size.padding(),
        }
    }

    /// Everything beside the label.
    fn around(&self) -> f32 {
        self.padding() * 2.0 + self.lead() + self.tail()
    }

    fn lead(&self) -> f32 {
        self.icon.map_or(0.0, |_| ICON + GAP - AIR)
    }

    fn tail(&self) -> f32 {
        self.level.map_or(0.0, |_| GAP + AIR + BARS.x)
    }

    fn show_here(self, ui: &mut Ui, pal: &Palette, id: Id) -> Response {
        let height = self.size.height();
        let padding = self.padding();
        let font = self.kind.font();
        let (beside, around) = (self.lead() + self.tail(), self.around());
        let natural = self.natural(ui);
        let room = if ui.layout().main_wrap() {
            ui.max_rect().width()
        } else {
            ui.available_width()
        };
        let width = if self.full_width || ui.layout().horizontal_justify() {
            room
        } else {
            natural.max(self.min_width).min(room)
        };
        let (_, rect) = ui.allocate_space(vec2(width.max(height), height));
        let mut response = ui.interact(rect, id, place::clicks(ui));
        if self.busy {
            response
                .flags
                .remove(Flags::CLICKED | Flags::FAKE_PRIMARY_CLICKED);
        }
        let enabled = ui.is_enabled() && !self.busy;
        response.widget_info(|| {
            let name = format!("{} {}", self.label, self.about);
            match self.pressed {
                Some(on) => WidgetInfo::selected(WidgetType::Button, enabled, on, name.trim_end()),
                None => WidgetInfo::labeled(WidgetType::Button, enabled, name.trim_end()),
            }
        });
        paint::describe(&response, |node| {
            if self.busy {
                node.set_busy();
            }
            if let Some(keys) = self.shortcut {
                node.set_keyboard_shortcut(keys);
            }
            if let Some(hint) = self.hint {
                node.set_description(hint);
            }
        });
        let mut elided = false;
        if ui.is_rect_visible(rect) {
            let look = if self.busy {
                Look::default()
            } else {
                Look::of(ui, &response)
            };
            let mut ink = self.kind.ink(ui, pal, look);
            if self.pressed == Some(true) {
                ink.press(pal, look);
            }
            let mut radius = CONTROL_RADIUS;
            if self.floating {
                radius = (height / 2.0) as u8;
                ink.edge = pal.border_strong;
                let shadow = raised_frame(pal, 0.0).shadow;
                ui.painter().add(shadow.as_shape(rect, radius));
            }
            paint_round_box(ui, rect, radius, ink);
            let label = paint::line(ui, self.label, font, ink.text, rect.width() - around + 0.5);
            elided = label.elided;
            let start = if rect.width() > natural + 0.5 {
                rect.center().x - (label.size().x + beside) / 2.0
            } else {
                rect.left() + padding - self.icon.map_or(0.0, |_| AIR)
            };
            let icon = Rect::from_center_size(
                pos2(start + ICON / 2.0, rect.center().y),
                Vec2::splat(ICON),
            );
            // Without an icon to replace, the spinner takes the place of the label.
            let hidden = self.busy && self.icon.is_none();
            if hidden {
                feedback::paint_spinner(ui, rect.center(), ICON, ink.text);
            } else {
                match self.icon {
                    Some(_) if self.busy => {
                        feedback::paint_spinner(ui, icon.center(), ICON, ink.text);
                    }
                    Some(shape) => icons::paint(ui, shape, icon, ink.text),
                    None => {}
                }
                let text = pos2(
                    start + self.icon.map_or(0.0, |_| ICON + GAP),
                    icon.center().y,
                );
                if let Some(level) = self.level {
                    let end = text + vec2(label.size().x + GAP + AIR, 0.0);
                    paint_bars(ui, end, level, ink.text);
                }
                paint::put(ui, text, label);
            }
            paint::focus_ring(ui, rect, f32::from(radius), &response);
        }
        let response = if self.busy {
            response
        } else {
            paint::finish(ui, response)
        };
        match (self.hint, elided) {
            (Some(hint), _) => tooltip(response, pal, hint, self.shortcut),
            (None, true) => tooltip(response, pal, self.label, self.shortcut),
            (None, false) => match self.shortcut {
                Some(keys) => tooltip(response, pal, "", Some(keys)),
                None => response,
            },
        }
    }
}

pub(crate) fn paint_box(ui: &Ui, rect: Rect, ink: Ink) {
    paint_round_box(ui, rect, CONTROL_RADIUS, ink);
}

fn paint_round_box(ui: &Ui, rect: Rect, radius: u8, ink: Ink) {
    ui.painter().rect(
        rect,
        CornerRadius::same(radius),
        ink.fill,
        Stroke::new(1.0, ink.edge),
        StrokeKind::Inside,
    );
}

/// How loud something is, from 0 to 1, in bars that start here and have their middle on one line.
fn paint_bars(ui: &Ui, left: Pos2, level: f32, color: Color32) {
    const WIDTH: f32 = 2.0;
    /// As sound looks in most apps. One bar for all of it would look like a slider.
    const REACH: [f32; 4] = [0.6, 1.0, 0.75, 0.45];
    for (at, reach) in REACH.into_iter().enumerate() {
        let height = WIDTH + (BARS.y - WIDTH) * level.clamp(0.0, 1.0) * reach;
        let middle = left + vec2((2 * at + 1) as f32 * WIDTH - WIDTH / 2.0, 0.0);
        let bar = Rect::from_center_size(middle, vec2(WIDTH, height));
        ui.painter().rect_filled(bar, 1, color);
    }
}

/// A square button with only an icon. Its label is the accessible name and the tooltip.
#[must_use = "call show"]
pub struct IconButton<'a> {
    icon: Icon,
    label: &'a str,
    size: f32,
    kind: Kind,
    pressed: Option<bool>,
    busy: bool,
    enabled: bool,
    shortcut: Option<&'a str>,
    hint: Option<&'a str>,
    level: Option<f32>,
    badge: Badge,
    color: Option<Color32>,
}

impl<'a> IconButton<'a> {
    /// Ghost and 32 square.
    pub fn new(icon: Icon, label: &'a str) -> Self {
        Self {
            icon,
            label,
            size: 32.0,
            kind: Kind::Ghost,
            pressed: None,
            busy: false,
            enabled: true,
            shortcut: None,
            hint: None,
            level: None,
            badge: Badge::None,
            color: None,
        }
    }

    /// The side of the square. The icon follows: 16 up to 28, 18 at 32, 20 at 40, 22 at 44.
    pub fn size(mut self, size: f32) -> Self {
        self.size = size;
        self
    }

    pub fn kind(mut self, kind: Kind) -> Self {
        self.kind = kind;
        self
    }

    /// Makes it a toggle. On shows in the accent color and reaches assistive technology.
    pub fn pressed(mut self, pressed: bool) -> Self {
        self.pressed = Some(pressed);
        self
    }

    /// Its request is running. Keeps the focus and ignores clicks.
    pub fn busy(mut self, busy: bool) -> Self {
        self.busy = busy;
        self
    }

    /// Off when the button cannot work now. `ui.is_enabled()` counts as well.
    pub fn enabled(mut self, enabled: bool) -> Self {
        self.enabled = enabled;
        self
    }

    pub fn shortcut(mut self, keys: &'a str) -> Self {
        self.shortcut = Some(keys);
        self
    }

    pub fn badge(mut self, badge: Badge) -> Self {
        self.badge = badge;
        self
    }

    /// Overrides the icon color, at rest and under the pointer.
    pub fn color(mut self, color: Color32) -> Self {
        self.color = Some(color);
        self
    }

    pub fn show(self, ui: &mut Ui, pal: &Palette) -> Response {
        place::on_or_off(ui, self.enabled, |ui, id| self.show_here(ui, pal, id))
    }

    fn show_here(self, ui: &mut Ui, pal: &Palette, id: Id) -> Response {
        let tail = self.level.map_or(0.0, |_| BARS.x + AIR);
        let size = vec2(self.size + tail, self.size);
        let (rect, mut response) = place::allocate(ui, id, size);
        if self.busy {
            response
                .flags
                .remove(Flags::CLICKED | Flags::FAKE_PRIMARY_CLICKED);
        }
        let enabled = ui.is_enabled() && !self.busy;
        response.widget_info(|| match self.pressed {
            Some(on) => WidgetInfo::selected(WidgetType::Button, enabled, on, self.label),
            None => WidgetInfo::labeled(WidgetType::Button, enabled, self.label),
        });
        paint::describe(&response, |node| {
            if self.busy {
                node.set_busy();
            }
            if let Some(keys) = self.shortcut {
                node.set_keyboard_shortcut(keys);
            }
            let more = self.badge.text().or(self.hint.map(str::to_owned));
            if let Some(more) = more {
                node.set_description(more);
            }
        });
        if ui.is_rect_visible(rect) {
            let look = if self.busy {
                Look::default()
            } else {
                Look::of(ui, &response)
            };
            let mut ink = self.kind.ink(ui, pal, look);
            if self.kind == Kind::Ghost {
                ink.text = pal.text_muted.lerp_to_gamma(pal.text_bright, look.hover);
            }
            if self.pressed == Some(true) {
                ink.press(pal, look);
            }
            if let Some(color) = self.color {
                ink.text = color;
            }
            paint_box(ui, rect, ink);
            let icon: f32 = match self.size {
                size if size <= 28.0 => 16.0,
                size if size <= 36.0 => 18.0,
                size if size <= 40.0 => 20.0,
                size if size <= 44.0 => 22.0,
                _ => 24.0,
            };
            let middle = rect.center() - vec2(tail / 2.0, 0.0);
            if self.busy {
                feedback::paint_spinner(ui, middle, (icon - 2.0).min(18.0), ink.text);
            } else {
                let square = Rect::from_center_size(middle, Vec2::splat(icon));
                icons::paint(ui, self.icon, square, ink.text);
            }
            if let Some(level) = self.level {
                let end = middle + vec2(icon / 2.0 + AIR + 1.0, 0.0);
                paint_bars(ui, end, level, ink.text);
            }
            // At the corner of the icon, not of the button, so a ghost keeps it close.
            let out = if self.badge == Badge::Dot { -1.0 } else { 2.0 };
            let corner = middle + vec2(icon / 2.0 + out, 1.0 - icon / 2.0 - out);
            paint_badge(ui, pal, corner, self.badge, Some(paint::surface(ui, pal)));
            paint::focus_ring(ui, rect, f32::from(CONTROL_RADIUS), &response);
        }
        let response = if self.busy {
            response
        } else {
            paint::finish(ui, response)
        };
        let hint = self.hint.unwrap_or_default();
        explained(response, pal, self.label, self.shortcut, hint)
    }
}

/// Whether a button that answers one of several people was clicked. After an answer the next person
/// moves up, and the second click of a double click was not meant for them.
pub fn answered(button: &Response) -> bool {
    button.clicked() && !button.double_clicked()
}

/// Sets the state of a control that opens a menu, popover or list.
pub(crate) fn describe_trigger(trigger: &Response, open: bool, popup: accesskit::HasPopup) {
    paint::describe(trigger, |node| {
        node.set_has_popup(popup);
        node.set_expanded(open);
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::testing::contrast;

    #[test]
    fn labels_can_be_read_in_every_state_on_every_surface() {
        let pal = Palette::clarity();
        let kinds = [
            Kind::Primary,
            Kind::Neutral,
            Kind::Ghost,
            Kind::Quiet,
            Kind::Over,
            Kind::Danger,
            Kind::DangerSolid,
        ];
        let looks = [(0.0, false), (0.5, false), (1.0, false), (1.0, true)];
        for surface in [pal.panel, pal.window, pal.card, pal.card_alt, pal.raised] {
            for kind in kinds {
                for (hover, pressed) in looks {
                    let ink = kind.on(&pal, Look { hover, pressed }, surface);
                    let read = contrast(ink.text, surface.blend(ink.fill));
                    assert!(
                        read >= 4.5,
                        "{kind:?} on {surface:?}, hover {hover}, pressed {pressed}: {read}"
                    );
                }
            }
        }
    }
}
