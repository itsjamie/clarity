//! Menus, popovers and tooltips.
//!
//! All of them measure themselves in a pass that nobody sees, so they appear in place and at their
//! real size. [`super::layer`] decides which are open and what the keyboard does in them.

use egui::{
    Align, Color32, CornerRadius, FontId, Frame, Id, Key, LayerId, Layout, Margin, Order, Popup,
    PopupCloseBehavior, PopupKind, Pos2, Rect, RectAlign, Response, Sense, Shadow, Stroke, Tooltip,
    Ui, Vec2, WidgetInfo, WidgetType, accesskit, pos2, vec2,
};

use super::{
    button::{danger_text, describe_trigger},
    layer::{self, Kind, Origin, Via},
    paint, place, plain, text,
};
use crate::{
    icons::{self, Icon},
    theme::{BUTTON_TEXT, CARD_RADIUS, CONTROL_RADIUS, NEUTRAL_TEXT, Palette},
};

/// Between a trigger and what it opens.
const GAP: f32 = 4.0;
/// Between a layer and the edge of the window.
const EDGE: f32 = 8.0;
const MENU_PAD: f32 = 5.0;
const ROW: f32 = 32.0;

/// The surface of menus and popovers.
pub(crate) fn raised_frame(pal: &Palette, pad: f32) -> Frame {
    Frame::NONE
        .fill(pal.raised)
        .stroke(Stroke::new(1.0, pal.border_strong))
        .corner_radius(CornerRadius::same(CARD_RADIUS))
        .inner_margin(Margin::same(pad as i8))
        .shadow(Shadow {
            offset: [0, 8],
            blur: 24,
            spread: 0,
            color: Color32::from_black_alpha(110),
        })
}

/// Shows `label` below a control under the pointer, with its keys after it in a quieter color.
/// Also shows when Tab or an arrow key moves focus there, because an icon alone has no name.
pub fn tooltip(response: Response, pal: &Palette, label: &str, keys: Option<&str>) -> Response {
    explained(response, pal, label, keys, "")
}

/// The same with a sentence below the label. Empty for none.
pub fn explained(
    response: Response,
    pal: &Palette,
    label: &str,
    keys: Option<&str>,
    hint: &str,
) -> Response {
    tip(&response, pal, (label, keys, hint), RectAlign::BOTTOM_START);
    response
}

/// The same at the right of the control, for a column of them, where it would cover the next one.
pub fn side_tooltip(response: Response, pal: &Palette, label: &str) -> Response {
    tip(&response, pal, (label, None, ""), RectAlign::RIGHT);
    response
}

fn tip(
    response: &Response,
    pal: &Palette,
    (label, keys, more): (&str, Option<&str>, &str),
    align: RectAlign,
) {
    hint(response, pal, align, |ui| {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 8.0;
            if !label.is_empty() {
                ui.add(plain(text(label, NEUTRAL_TEXT, pal.text_bright)).wrap());
            }
            if let Some(keys) = keys {
                ui.label(text(keys, NEUTRAL_TEXT, pal.text_dim));
            }
        });
        if !more.is_empty() {
            ui.add(egui::Label::new(text(more, NEUTRAL_TEXT, pal.text_muted)).wrap());
        }
    });
}

/// A tooltip with something large before its words, such as an emoji and who chose it.
pub fn tooltip_with(response: Response, pal: &Palette, large: &str, label: &str) -> Response {
    hint(&response, pal, RectAlign::BOTTOM_START, |ui| {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 8.0;
            ui.add(plain(text(large, 28.0, pal.text_bright)));
            ui.add(plain(text(label, NEUTRAL_TEXT, pal.text_bright)).wrap());
        });
    });
    response
}

fn hint(response: &Response, pal: &Palette, align: RectAlign, add: impl FnOnce(&mut Ui)) {
    let ctx = &response.ctx;
    let focused = response.has_focus()
        && paint::via(ctx) == Via::Travel
        && response.enabled()
        && !is_open(response);
    let open = focused || Tooltip::should_show_tooltip(response, true);
    // Below it would cover the next line of the menu.
    let align = match layer::with(ctx, |stack, _| stack.is_menu(response.layer_id)) {
        true => RectAlign::TOP_START,
        false => align,
    };
    #[cfg(debug_assertions)]
    let open = open || super::gallery::posed(ctx).is_some_and(|pose| pose.tip);
    let mut tip = Tooltip::for_widget(response).gap(6.0);
    tip.popup = tip.popup.open(open).align(align).frame(
        Frame::NONE
            .fill(pal.raised)
            .stroke(Stroke::new(1.0, pal.border_strong))
            .corner_radius(CornerRadius::same(CONTROL_RADIUS))
            .inner_margin(Margin::symmetric(10, 6)),
    );
    tip.show(|ui| {
        ui.set_max_width(280.0);
        ui.spacing_mut().item_spacing.y = 2.0;
        add(ui);
    });
}

pub(super) fn popup_id(trigger: &Response) -> Id {
    trigger.id.with("kit popup")
}

/// Whether the menu, popover or context menu of this control is open.
pub(crate) fn is_open(trigger: &Response) -> bool {
    let id = popup_id(trigger);
    layer::with(&trigger.ctx, |stack, _| stack.is_open(id))
}

/// A list of commands behind `trigger`, which toggles it. Arrow keys move, Enter picks, Esc closes
/// and returns focus to the trigger. Picking closes it. Call it every frame.
pub fn menu(ui: &mut Ui, pal: &Palette, trigger: &Response, add: impl FnOnce(&mut Ui)) {
    describe_trigger(trigger, is_open(trigger), accesskit::HasPopup::Menu);
    toggle(trigger, Kind::Menu);
    show(ui, pal, trigger, &Shape::menu(trigger.rect), add);
}

/// Where somebody asks for the commands of `target`, and with what: a right click, or Shift+F10
/// while it has focus.
fn asked(target: &Response) -> Option<(Pos2, Via)> {
    if target.secondary_clicked()
        && let Some(at) = target.interact_pointer_pos()
    {
        return Some((at, Via::Pointer));
    }
    let keys = |input: &mut egui::InputState| input.consume_key(egui::Modifiers::SHIFT, Key::F10);
    let under = target.rect.shrink2(vec2(12.0, 4.0));
    (target.has_focus() && target.ctx.input_mut(keys)).then(|| (under.left_bottom(), Via::Key))
}

/// The same commands behind a right click on `target`, or Shift+F10 while it has focus.
pub fn context_menu(ui: &mut Ui, pal: &Palette, target: &Response, add: impl FnOnce(&mut Ui)) {
    let ctx = &target.ctx;
    let id = popup_id(target).with("at");
    if let Some((at, via)) = asked(target) {
        open(target, Kind::Menu, via);
        ctx.data_mut(|data| data.insert_temp(id, Rect::from_pos(at)));
    }
    let anchor = ctx
        .data(|data| data.get_temp::<Rect>(id))
        .unwrap_or(target.rect);
    show(ui, pal, target, &Shape::menu(anchor), add);
}

/// Controls beside `trigger`, which toggles it: settings, a profile card, a picker. Tab moves
/// between them and stays inside, Esc closes. Picking something does not close it, call
/// [`super::close_layer`] for that. Call it every frame.
pub fn popover<R>(
    ui: &mut Ui,
    pal: &Palette,
    trigger: &Response,
    width: f32,
    add: impl FnOnce(&mut Ui) -> R,
) -> Option<R> {
    describe_trigger(trigger, is_open(trigger), accesskit::HasPopup::Dialog);
    toggle(trigger, Kind::Popover);
    let shape = Shape {
        anchor: trigger.rect,
        width: [width, width],
        pad: 16.0,
        role: accesskit::Role::Dialog,
    };
    show(ui, pal, trigger, &shape, add)
}

/// Lets a right click, or Shift+F10, open the [`popover`] of `trigger` as well. For a person or a
/// thing whose commands are all in there. Call it right before.
pub fn right_click_opens(trigger: &Response) {
    if let Some((_, via)) = asked(trigger)
        && !is_open(trigger)
    {
        open(trigger, Kind::Popover, via);
    }
}

/// Opens the menu of `trigger` as a click on it would, for a shortcut or a command elsewhere.
pub fn open_menu(trigger: &Response) {
    open(trigger, Kind::Menu, paint::via(&trigger.ctx));
}

/// Opens the popover of `trigger` as a click on it would.
pub fn open_popover(trigger: &Response) {
    open(trigger, Kind::Popover, paint::via(&trigger.ctx));
}

/// What a popup looks like and where it goes.
pub(crate) struct Shape {
    pub anchor: Rect,
    /// Least and most, without the padding.
    pub width: [f32; 2],
    pub pad: f32,
    pub role: accesskit::Role,
}

impl Shape {
    pub fn menu(anchor: Rect) -> Self {
        Self {
            anchor,
            width: [180.0, 320.0],
            pad: MENU_PAD,
            role: accesskit::Role::Menu,
        }
    }
}

/// What the items of a menu need together. One icon or check moves the labels of all of them, so
/// that they line up, and items above it learn of it only when they have been drawn.
#[derive(Clone, Copy, Debug, Default)]
struct Columns {
    lead: bool,
    /// The widest item without its icon.
    widest: f32,
}

const LEAD: f32 = ICON + 9.0;
const ICON: f32 = 16.0;

impl Columns {
    fn key(ui: &Ui) -> Id {
        ui.layer_id().id.with("menu columns")
    }

    fn update(ui: &Ui, write: impl FnOnce(&mut Self)) -> Self {
        let key = Self::key(ui);
        ui.data_mut(|data| {
            let columns = data.get_temp_mut_or_default::<Self>(key);
            write(columns);
            *columns
        })
    }

    fn width(self) -> f32 {
        self.widest + if self.lead { LEAD } else { 0.0 }
    }
}

pub(crate) fn toggle(trigger: &Response, kind: Kind) {
    if !trigger.clicked() {
        return;
    }
    if is_open(trigger) {
        let id = popup_id(trigger);
        layer::with(&trigger.ctx, |stack, via| stack.close(id, via));
    } else {
        // A screen reader clicks without the mouse, and so does Enter.
        let by_pointer = trigger.clicked_by(egui::PointerButton::Primary);
        open(
            trigger,
            kind,
            if by_pointer { Via::Pointer } else { Via::Key },
        );
    }
}

fn open(trigger: &Response, kind: Kind, via: Via) {
    open_as(popup_id(trigger), trigger, kind, via);
}

pub(super) fn open_as(id: Id, trigger: &Response, kind: Kind, via: Via) {
    let origin = Origin {
        id: trigger.id,
        area: trigger.layer_id,
    };
    let area = LayerId::new(Order::Foreground, id);
    layer::with(&trigger.ctx, |stack, _| {
        stack.open(id, kind, area, Some(origin), via);
    });
}

/// How tall something can be above or below this.
pub(super) fn beside(window: Rect, trigger: Rect) -> f32 {
    let below = window.bottom() - trigger.bottom();
    let above = trigger.top() - window.top();
    below.max(above) - GAP
}

/// Where a layer goes: below its trigger, or above where that has no room, or else over it. Its left
/// edge follows the trigger, or its right edge in the right half of the window.
pub(super) fn place(window: Rect, trigger: Rect, size: Vec2) -> Pos2 {
    let below = trigger.bottom() + GAP;
    let above = trigger.top() - GAP - size.y;
    let y = if below + size.y <= window.bottom() {
        below
    } else if above >= window.top() {
        above
    } else {
        window.bottom() - size.y
    };
    // A button in the right half is mostly the last one of its row, and what it opens stays below
    // that row. A click with the right button has no width, so its menu goes on from the pointer.
    let ends = trigger.width() > 0.0 && trigger.center().x > window.center().x;
    let fits = [
        trigger.left() + size.x <= window.right(),
        trigger.right() - size.x >= window.left(),
    ];
    let x = match (ends, fits) {
        (true, [_, true]) | (false, [false, _]) => trigger.right() - size.x,
        _ => trigger.left(),
    };
    pos2(
        x.min(window.right() - size.x).max(window.left()),
        y.max(window.top()),
    )
}

/// Between everything that opens and the edge of the window.
pub(super) fn room(ctx: &egui::Context) -> Rect {
    ctx.content_rect().shrink(EDGE)
}

/// One open layer of a menu, a popover or a picker, wherever its owner wants it.
pub(super) struct Float {
    pub id: Id,
    /// The paint layer it lies above.
    pub over: LayerId,
    /// What it belongs to. A press there is not one outside of it.
    pub anchor: Rect,
    pub corner: Pos2,
    /// With the padding.
    pub width: f32,
    pub pad: f32,
}

impl Float {
    /// Draws it, and once more in the same frame when it has another size than before.
    pub fn show<R>(
        self,
        ctx: &egui::Context,
        pal: &Palette,
        add: impl FnOnce(&mut Ui) -> R,
    ) -> Option<R> {
        let id = self.id;
        let opening = layer::with(ctx, |stack, _| stack.is_opening(id));
        let corner = Rect::from_pos(self.corner);
        let shown = Popup::new(id, ctx.clone(), corner, self.over)
            .kind(PopupKind::Menu)
            // The kit decides what a click does.
            .close_behavior(PopupCloseBehavior::IgnoreClicks)
            .layout(Layout::top_down_justified(Align::Min))
            .align(RectAlign::BOTTOM_START)
            .align_alternatives(&[])
            .gap(0.0)
            .width(self.width)
            // The default sense would make the frame itself a stop for the Tab key.
            .sense(Sense::CLICK)
            .frame(raised_frame(pal, self.pad))
            .show(add)?;
        if shown.response.should_close() {
            layer::with(ctx, |stack, via| stack.close(id, via));
        }
        let resized = layer::with(ctx, |stack, _| {
            stack.drawn(id, shown.response.rect, self.anchor)
        });
        if resized {
            ctx.request_discard("Clarity: a menu has a new size");
            ctx.request_repaint();
        }
        if !opening {
            layer::hold_focus(ctx, id, LayerId::new(Order::Foreground, id), None);
        }
        Some(shown.inner)
    }
}

/// Draws the popup of `trigger` if it is open.
pub(crate) fn show<R>(
    ui: &mut Ui,
    pal: &Palette,
    trigger: &Response,
    shape: &Shape,
    add: impl FnOnce(&mut Ui) -> R,
) -> Option<R> {
    let ctx = ui.ctx().clone();
    let id = popup_id(trigger);
    let (open, opening) = layer::with(&ctx, |stack, _| (stack.is_open(id), stack.is_opening(id)));
    if !open {
        return None;
    }
    if !ui.is_enabled() {
        // Its owner still draws it, so say so.
        layer::with(&ctx, |stack, _| stack.close(id, Via::Pointer));
        return None;
    }
    if !ui.clip_rect().intersects(trigger.rect) {
        layer::with(&ctx, |stack, _| stack.drift(id));
        ctx.request_repaint();
        return None;
    }
    let window = room(&ctx);
    // A long list scrolls beside its trigger, and half a row at its end says that it goes on. Other
    // content may use the height of the window.
    let menu = shape.role != accesskit::Role::Dialog;
    let tallest = if menu {
        (beside(window, shape.anchor) - 2.0 * shape.pad).clamp(4.5 * ROW, 12.5 * ROW)
    } else {
        window.height() - 2.0 * shape.pad
    };
    let size = egui::AreaState::load(&ctx, id)
        .and_then(|area| area.size)
        .unwrap_or_default();
    let float = Float {
        id,
        over: trigger.layer_id,
        anchor: shape.anchor,
        corner: place(window, shape.anchor, size),
        width: shape.width[1] + 2.0 * shape.pad,
        pad: shape.pad,
    };
    float.show(&ctx, pal, |ui| {
        ui.set_max_height(tallest);
        let inner = egui::ScrollArea::vertical()
            .max_height(tallest)
            .show(ui, |ui| {
                // Later passes have the width that was measured in the first.
                if ui.is_sizing_pass() {
                    ui.set_max_width(shape.width[1]);
                }
                ui.set_min_width(shape.width[0]);
                if !menu {
                    let inner = add(ui);
                    layer::keep_focus(ui);
                    return inner;
                }
                ui.spacing_mut().item_spacing.y = 0.0;
                Columns::update(ui, |columns| {
                    columns.lead &= !opening;
                    columns.widest = 0.0;
                });
                let inner = add(ui);
                let width = Columns::update(ui, |_| {}).width();
                ui.set_min_width(width.min(shape.width[1]));
                inner
            })
            .inner;
        let name = trigger.id.accesskit_id();
        paint::describe_layer(ui, |node| {
            node.set_role(shape.role);
            node.set_labelled_by([name]);
        });
        inner
    })
}

/// One command in a menu.
#[must_use = "call show"]
pub struct MenuItem<'a> {
    label: &'a str,
    icon: Option<Icon>,
    checked: Option<bool>,
    danger: bool,
    enabled: bool,
    role: Option<accesskit::Role>,
    caption: Option<&'a str>,
}

impl<'a> MenuItem<'a> {
    pub fn new(label: &'a str) -> Self {
        Self {
            label,
            icon: None,
            checked: None,
            danger: false,
            enabled: true,
            role: None,
            caption: None,
        }
    }

    pub fn icon(mut self, icon: Icon) -> Self {
        self.icon = Some(icon);
        self
    }

    /// Shows a check mark while on. Space for it is kept while off.
    pub fn checked(mut self, checked: bool) -> Self {
        self.checked = Some(checked);
        self
    }

    /// Red. Put it last, after a separator.
    pub fn danger(mut self) -> Self {
        self.danger = true;
        self
    }

    pub fn enabled(mut self, enabled: bool) -> Self {
        self.enabled = enabled;
        self
    }

    /// Quiet text at the end: a shortcut or a detail.
    pub fn caption(mut self, caption: &'a str) -> Self {
        self.caption = Some(caption);
        self
    }

    pub(super) fn role(mut self, role: accesskit::Role) -> Self {
        self.role = Some(role);
        self
    }

    pub fn show(self, ui: &mut Ui, pal: &Palette) -> Response {
        place::on_or_off(ui, self.enabled, |ui, id| self.show_here(ui, pal, id))
    }

    fn show_here(self, ui: &mut Ui, pal: &Palette, id: Id) -> Response {
        const PAD: f32 = 9.0;
        let font = FontId::proportional(BUTTON_TEXT);
        let quiet = FontId::proportional(NEUTRAL_TEXT);
        let whole = paint::line(ui, self.label, font.clone(), pal.text, f32::INFINITY);
        let caption = self
            .caption
            .map(|caption| paint::line(ui, caption, quiet, pal.text_dim, 160.0));
        let tail = caption.as_ref().map_or(0.0, |line| line.size().x + 24.0);
        let natural = whole.size().x + tail + 2.0 * PAD;
        let columns = Columns::update(ui, |columns| {
            columns.lead |= self.icon.is_some() || self.checked.is_some();
            columns.widest = columns.widest.max(natural);
        });
        let lead = if columns.lead { LEAD } else { 0.0 };
        let width = if ui.is_sizing_pass() {
            0.0
        } else {
            ui.available_width()
        };
        let (rect, response) = place::allocate(ui, id, vec2(width, ROW));
        let enabled = ui.is_enabled();
        response.widget_info(|| match self.checked {
            Some(on) => WidgetInfo::selected(WidgetType::Button, enabled, on, self.label),
            None => WidgetInfo::labeled(WidgetType::Button, enabled, self.label),
        });
        paint::describe(&response, |node| {
            node.set_role(self.role.unwrap_or(if self.checked.is_some() {
                accesskit::Role::MenuItemCheckBox
            } else {
                accesskit::Role::MenuItem
            }));
            if let Some(caption) = self.caption {
                node.set_description(caption);
            }
        });
        // The row under a moving pointer becomes the current one, so there is only ever one.
        if response.hovered() && ui.input(|input| input.pointer.delta() != Vec2::ZERO) {
            layer::pointing(ui.ctx());
            if !response.has_focus() {
                response.request_focus();
            }
        }
        if response.clicked() {
            layer::close_layer(ui);
        }
        if ui.is_rect_visible(rect) {
            let look = paint::Look::of(ui, &response);
            let marked = paint::keyboard_focus(ui, &response);
            let hover = if marked { 1.0 } else { look.hover };
            let (color, wash) = if self.danger {
                let lighter = paint::lighten(pal.red, 0.4);
                let color = danger_text(pal).lerp_to_gamma(lighter, hover);
                (color, pal.red.gamma_multiply(0.18))
            } else {
                (pal.text_bright, Color32::from_white_alpha(20))
            };
            let fill = wash.gamma_multiply(if look.pressed { 1.5 } else { hover });
            ui.painter()
                .rect_filled(rect, CornerRadius::same(CONTROL_RADIUS - 1), fill);
            let left = rect.left() + PAD;
            let square =
                Rect::from_center_size(pos2(left + ICON / 2.0, rect.center().y), Vec2::splat(ICON));
            let quiet = if self.danger { color } else { pal.text_muted };
            match (self.checked, self.icon) {
                (Some(true), _) => icons::paint(ui, Icon::Check, square, pal.text_bright),
                (_, Some(icon)) => icons::paint(ui, icon, square, quiet),
                _ => {}
            }
            let room = rect.right() - PAD - tail - left - lead;
            let label = paint::line(ui, self.label, font, color, room + 0.5);
            let elided = label.elided;
            paint::put(ui, pos2(left + lead, rect.center().y), label);
            if let Some(caption) = caption {
                let start = rect.right() - PAD - caption.size().x;
                paint::put(ui, pos2(start, rect.center().y), caption);
            }
            paint::inner_ring(ui, rect, f32::from(CONTROL_RADIUS) - 1.0, &response);
            let response = paint::finish(ui, response);
            return if elided {
                tooltip(response, pal, self.label, None)
            } else {
                response
            };
        }
        paint::finish(ui, response)
    }
}

pub fn menu_item(ui: &mut Ui, pal: &Palette, icon: Option<Icon>, label: &str) -> Response {
    let mut item = MenuItem::new(label);
    item.icon = icon;
    item.show(ui, pal)
}

pub fn menu_check(ui: &mut Ui, pal: &Palette, checked: bool, label: &str) -> Response {
    MenuItem::new(label).checked(checked).show(ui, pal)
}

/// A destructive item. Put it last, after a separator.
pub fn menu_danger(ui: &mut Ui, pal: &Palette, icon: Option<Icon>, label: &str) -> Response {
    let mut item = MenuItem::new(label).danger();
    item.icon = icon;
    item.show(ui, pal)
}

pub fn menu_separator(ui: &mut Ui, pal: &Palette) {
    let width = if ui.is_sizing_pass() {
        0.0
    } else {
        ui.available_width()
    };
    let (rect, _) = ui.allocate_exact_size(vec2(width, 2.0 * MENU_PAD + 1.0), Sense::hover());
    // Runs to the edges of the menu.
    let line = rect.expand2(vec2(MENU_PAD, 0.0));
    ui.painter()
        .with_clip_rect(ui.clip_rect().expand(MENU_PAD))
        .hline(
            line.x_range(),
            line.center().y,
            Stroke::new(1.0, pal.border),
        );
}

/// Names the items below it.
pub fn menu_heading(ui: &mut Ui, pal: &Palette, label: &str) {
    let font = FontId::new(NEUTRAL_TEXT - 0.5, crate::theme::medium());
    let line = paint::line(ui, label, font, pal.text_dim, 280.0);
    let (rect, response) = ui.allocate_exact_size(vec2(line.size().x + 18.0, 28.0), Sense::hover());
    response.widget_info(|| WidgetInfo::labeled(WidgetType::Label, true, label));
    paint::put(ui, pos2(rect.left() + 9.0, rect.center().y), line);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_layer_goes_where_it_fits_beside_its_trigger() {
        let window = Rect::from_min_size(pos2(8.0, 8.0), vec2(584.0, 384.0));
        let size = vec2(200.0, 150.0);
        let at = |x, y| {
            place(
                window,
                Rect::from_min_size(pos2(x, y), Vec2::splat(32.0)),
                size,
            )
        };
        assert_eq!(at(100.0, 40.0), pos2(100.0, 76.0), "below");
        assert_eq!(at(100.0, 300.0), pos2(100.0, 146.0), "above");
        assert_eq!(at(250.0, 40.0), pos2(250.0, 76.0), "left edges in line");
        assert_eq!(at(330.0, 40.0), pos2(162.0, 76.0), "right edges in line");
        assert_eq!(at(550.0, 40.0), pos2(382.0, 76.0), "right edges in line");
        assert_eq!(at(0.0, 40.0), pos2(8.0, 76.0), "off the left edge");
        assert_eq!(at(570.0, 40.0), pos2(392.0, 76.0), "off the right edge");

        let tall = vec2(200.0, 300.0);
        let trigger = Rect::from_min_size(pos2(100.0, 180.0), Vec2::splat(32.0));
        assert_eq!(place(window, trigger, tall), pos2(100.0, 92.0), "over it");
        let pointer = |x| Rect::from_min_size(pos2(x, 40.0), Vec2::ZERO);
        let menu = place(window, pointer(330.0), size);
        assert_eq!(menu.x, 330.0, "from the pointer on");
        assert_eq!(place(window, pointer(500.0), size).x, 300.0);
        let huge = vec2(900.0, 900.0);
        assert_eq!(place(window, trigger, huge), window.min);
    }
}
