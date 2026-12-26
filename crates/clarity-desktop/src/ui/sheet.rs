//! Modal dialogs.

use egui::{
    Align2, Area, Color32, Context, CornerRadius, Direction, Frame, Id, Key, LayerId, Margin,
    Order, Rect, Sense, Shadow, Stroke, Ui, UiBuilder, UiKind, Vec2, accesskit, pos2, vec2,
};

use super::{
    button::{Button, IconButton, Kind, Size},
    feedback::{Tone, note},
    heading,
    layer::{self, Kind as LayerKind},
    paint,
    place::{self, Add},
    text, wrapped,
};
use crate::{
    icons::Icon,
    theme::{Palette, SHEET_RADIUS},
};

/// The corner radius of the window itself, which the dimmed part follows.
const WINDOW_RADIUS: u8 = 12;
const BORDER: f32 = 1.0;
const PAD: f32 = 20.0;
/// Between a sheet and the edge of the window.
const EDGE: f32 = 20.0;

/// A dialog that dims the app and takes the keyboard. Esc and a click beside it dismiss it.
///
/// Draw it every frame while it is open and stop when `dismissed`. The first text field gets focus.
/// Without one it is the primary button of its [`Actions`], or Cancel when they need a second look.
/// When the sheet closes from the keyboard, focus goes back to where it was opened from.
#[must_use = "call show"]
pub struct Sheet<'a> {
    id: &'a str,
    title: &'a str,
    subtitle: Option<&'a str>,
    width: f32,
    /// Between the title and the content.
    gap: f32,
    close: bool,
    /// For icons beside the close icon.
    beside: f32,
    finder: bool,
}

pub struct SheetOutput<R> {
    pub inner: R,
    /// Esc, a click beside the sheet, or its close icon.
    pub dismissed: bool,
}

impl<'a> Sheet<'a> {
    /// 440 wide.
    pub fn new(id: &'a str, title: &'a str) -> Self {
        Self {
            id,
            title,
            subtitle: None,
            width: 440.0,
            gap: 16.0,
            close: false,
            beside: 0.0,
            finder: false,
        }
    }

    pub fn subtitle(mut self, subtitle: &'a str) -> Self {
        self.subtitle = Some(subtitle);
        self
    }

    pub fn width(mut self, width: f32) -> Self {
        self.width = width;
        self
    }

    /// Adds a close icon. Only for sheets without a Cancel button.
    pub fn close_icon(mut self) -> Self {
        self.close = true;
        self
    }

    /// Keeps this much room for more icons beside the close icon, which the content draws.
    pub fn beside(mut self, room: f32) -> Self {
        self.beside = room;
        self
    }

    /// A field with what it finds below it. Its top stays in the upper part of the window while the
    /// results come and go. The title is only spoken, and the content reaches the edges: a
    /// [`finder_field`](super::finder_field), a hairline and [`finder_results`].
    pub fn finder(mut self) -> Self {
        self.finder = true;
        self
    }

    pub fn show<R>(
        self,
        ctx: &Context,
        pal: &Palette,
        body: impl FnOnce(&mut Ui) -> R,
    ) -> SheetOutput<R> {
        let id = Id::new("clarity sheet").with(self.id);
        let area = LayerId::new(Order::Foreground, id);
        let origin = layer::origin(ctx);
        let (opening, escaped) = layer::with(ctx, |stack, via| {
            stack.open(id, LayerKind::Sheet, area, origin, via);
            (stack.is_opening(id), stack.take_dismissed(id))
        });
        ctx.memory_mut(|memory| memory.set_modal_layer(area));

        let window = ctx.content_rect();
        let width = self.width.min(window.width() - 2.0 * EDGE);
        let (top, tallest, pad) = if self.finder {
            (finder_top(window), finder_room(window), 0.0)
        } else {
            let tallest = window.height() - 2.0 * (EDGE + BORDER);
            (top(ctx, id, window), tallest, PAD)
        };
        let mut closed = false;
        let mut close_icon = None;
        let shown = Area::new(id)
            .kind(UiKind::Modal)
            .order(Order::Foreground)
            .sense(Sense::hover())
            .pivot(Align2::CENTER_TOP)
            .fixed_pos(pos2(window.center().x, top))
            .default_size(vec2(width, tallest))
            .sizing_pass(opening)
            .show(ctx, |ui| {
                let backdrop = backdrop(ui, window);
                // Clicks on the sheet itself must not reach the backdrop.
                let inner = ui
                    .scope_builder(UiBuilder::new().sense(Sense::CLICK | Sense::DRAG), |ui| {
                        let content = |ui: &mut Ui| {
                            ui.set_width(width - 2.0 * (pad + BORDER));
                            if self.finder {
                                return body(ui);
                            }
                            let top = self.header(ui, pal);
                            let inner = body(ui);
                            if self.close {
                                let (icon, close) = close_button(ui, pal, top);
                                close_icon = Some(icon);
                                closed = close;
                            }
                            inner
                        };
                        let scroll = |ui: &mut Ui| scroll(ui, pal, (tallest, pad), content);
                        frame(pal).show(ui, scroll).inner
                    })
                    .inner;
                paint::describe_layer(ui, |node| {
                    node.set_role(accesskit::Role::Dialog);
                    node.set_label(self.title);
                    if let Some(subtitle) = self.subtitle {
                        node.set_description(subtitle);
                    }
                    node.set_modal();
                });
                (inner, backdrop)
            });
        let (inner, backdrop) = shown.inner;
        let resized = layer::with(ctx, |stack, _| {
            stack.drawn(id, shown.response.rect, Rect::NOTHING)
        });
        if resized {
            ctx.request_discard("Clarity: a sheet has a new size");
            ctx.request_repaint();
        }
        if !opening {
            layer::hold_focus(ctx, id, area, close_icon);
        }
        SheetOutput {
            inner,
            dismissed: escaped || backdrop || closed || shown.response.should_close(),
        }
    }

    /// Returns where the close icon goes.
    fn header(&self, ui: &mut Ui, pal: &Palette) -> Rect {
        let row = Rect::from_min_size(ui.cursor().min, vec2(ui.available_width(), 24.0));
        ui.scope(|ui| {
            ui.spacing_mut().item_spacing.y = 4.0;
            ui.scope(|ui| {
                if self.close {
                    ui.set_max_width(ui.available_width() - 32.0 - self.beside);
                }
                let title = wrapped(ui, heading(self.title, 17.0, pal.text_bright));
                paint::describe_heading(&title, self.title);
            });
            if let Some(subtitle) = self.subtitle {
                wrapped(ui, text(subtitle, 13.5, pal.text_muted));
            }
        });
        ui.add_space(self.gap - ui.spacing().item_spacing.y);
        row
    }
}

/// A picture that has the whole window to itself, and with [`window_filled`] all of the display. Like
/// a sheet, it is above everything, and nothing below it can be used. True when Esc was pressed.
pub fn fill_window(ctx: &Context, title: &str, body: impl FnOnce(&mut Ui)) -> bool {
    let id = Id::new("clarity full window");
    let area = LayerId::new(Order::Foreground, id);
    let origin = layer::origin(ctx);
    let (opening, escaped) = layer::with(ctx, |stack, via| {
        stack.open(id, LayerKind::Sheet, area, origin, via);
        (stack.is_opening(id), stack.take_dismissed(id))
    });
    ctx.memory_mut(|memory| memory.set_modal_layer(area));
    let window = ctx.content_rect();
    Area::new(id)
        .kind(UiKind::Modal)
        .order(Order::Foreground)
        .sense(Sense::hover())
        .fixed_pos(window.min)
        .default_size(window.size())
        .show(ctx, |ui| {
            ui.set_min_size(window.size());
            ui.painter().rect_filled(window, 0, Color32::BLACK);
            body(ui);
            paint::describe_layer(ui, |node| {
                node.set_role(accesskit::Role::Dialog);
                node.set_label(title);
                node.set_modal();
            });
        });
    layer::with(ctx, |stack, _| stack.drawn(id, window, Rect::NOTHING));
    if !opening {
        layer::hold_focus(ctx, id, area, None);
    }
    let pass = ctx.cumulative_pass_nr();
    ctx.data_mut(|data| data.insert_temp(id, pass));
    escaped
}

/// Whether [`fill_window`] drew in the last pass or in this one.
pub fn window_filled(ctx: &Context) -> bool {
    let last = ctx.data(|data| data.get_temp::<u64>(Id::new("clarity full window")));
    last.is_some_and(|last| ctx.cumulative_pass_nr().abs_diff(last) <= 1)
}

/// What a [`Sheet::finder`] found, below its field and the hairline. `to_top` scrolls back to the first
/// row, with the title above it.
pub fn finder_results<R>(
    ui: &mut Ui,
    pal: &Palette,
    to_top: bool,
    add: impl FnOnce(&mut Ui) -> R,
) -> R {
    const PAD: f32 = 8.0;
    const TALLEST: f32 = 440.0;
    let room = finder_room(ui.ctx().content_rect()) - ui.min_rect().height();
    let area = egui::ScrollArea::vertical()
        .id_salt("results")
        .auto_shrink([false, true]);
    let area = if to_top {
        area.vertical_scroll_offset(0.0)
    } else {
        area
    };
    scroll_in(ui, pal, area, (room.min(TALLEST), PAD), |ui| {
        ui.spacing_mut().item_spacing.y = 2.0;
        add(ui)
    })
}

/// Everything inside the border. It scrolls when the window is too low for it.
fn scroll<R>(
    ui: &mut Ui,
    pal: &Palette,
    size: (f32, f32),
    content: impl FnOnce(&mut Ui) -> R,
) -> R {
    // Otherwise it could not outgrow the size it had in the last pass.
    ui.set_max_height(size.0);
    scroll_in(ui, pal, egui::ScrollArea::vertical(), size, content)
}

fn scroll_in<R>(
    ui: &mut Ui,
    pal: &Palette,
    area: egui::ScrollArea,
    (tallest, pad): (f32, f32),
    content: impl FnOnce(&mut Ui) -> R,
) -> R {
    // egui fades the whole width of what scrolls, which here includes the round corners.
    let fade = ui.spacing().scroll.fade;
    ui.spacing_mut().scroll.fade.strength = 0.0;
    let out = area.max_height(tallest).show(ui, |ui| {
        ui.spacing_mut().scroll.fade = fade;
        let padding = Margin::same(pad as i8);
        Frame::NONE.inner_margin(padding).show(ui, content).inner
    });
    ui.spacing_mut().scroll.fade = fade;
    let seen = out.inner_rect.shrink2(vec2(f32::from(SHEET_RADIUS), 0.0));
    let strip = vec2(seen.width(), fade.size);
    let above = out.state.offset.y;
    let below = out.content_size.y - seen.height() - above;
    for (hidden, top, direction) in [
        (above, seen.top(), Direction::TopDown),
        (below, seen.bottom() - fade.size, Direction::BottomUp),
    ] {
        let strength = (hidden / fade.size).clamp(0.0, 1.0) * fade.strength;
        ui.painter().add(egui::Shape::gradient_rect(
            Rect::from_min_size(pos2(seen.left(), top), strip),
            direction,
            [pal.raised.gamma_multiply(strength), Color32::TRANSPARENT],
        ));
    }
    out.inner
}

/// How high the content of a sheet can be in this window before all of it scrolls. For a sheet with
/// a list that scrolls by itself, so that its buttons stay.
pub fn sheet_room(ctx: &Context) -> f32 {
    ctx.content_rect().height() - 2.0 * (EDGE + BORDER + PAD)
}

/// In the top third, and higher in a low window, which needs the room below for the results.
fn finder_top(window: Rect) -> f32 {
    window.top() + (window.height() * 0.15).max(EDGE)
}

/// How high the content of a finder can be in this window.
fn finder_room(window: Rect) -> f32 {
    window.bottom() - finder_top(window) - EDGE - 2.0 * BORDER
}

/// Where the top of a sheet goes: centered when it opens, and then there while its content grows,
/// so that a message that appears in it does not move the title. A new window size centers it again.
fn top(ctx: &Context, id: Id, window: Rect) -> f32 {
    let key = id.with("top");
    let Some(height) = layer::with(ctx, |stack, _| stack.height(id)) else {
        ctx.data_mut(|data| data.remove::<(Rect, f32)>(key));
        return window.top() + EDGE;
    };
    let kept = ctx
        .data(|data| data.get_temp::<(Rect, f32)>(key))
        .filter(|(seen, _)| *seen == window);
    let (_, top) = kept.unwrap_or((window, window.center().y - height / 2.0));
    ctx.data_mut(|data| data.insert_temp(key, (window, top)));
    top.min(window.bottom() - EDGE - height)
        .max(window.top() + EDGE)
}

/// Dims the window. Returns whether it was clicked.
fn backdrop(ui: &mut Ui, window: Rect) -> bool {
    let id = ui.id().with("backdrop");
    let clicked = ui
        .interact(window, id, Sense::CLICK | Sense::DRAG)
        .clicked();
    let radius = if ui.input(|input| input.viewport().maximized == Some(true)) {
        0
    } else {
        WINDOW_RADIUS
    };
    ui.painter().rect_filled(
        window,
        CornerRadius::same(radius),
        Color32::from_black_alpha(150),
    );
    clicked
}

fn frame(pal: &Palette) -> Frame {
    Frame::NONE
        .fill(pal.raised)
        .stroke(Stroke::new(BORDER, pal.border_strong))
        .corner_radius(CornerRadius::same(SHEET_RADIUS))
        .shadow(Shadow {
            offset: [0, 16],
            blur: 48,
            spread: 0,
            color: Color32::from_black_alpha(140),
        })
}

/// Drawn after the body so that Tab reaches it last.
fn close_button(ui: &mut Ui, pal: &Palette, row: Rect) -> (Id, bool) {
    let size = 28.0;
    let corner = Rect::from_center_size(
        row.right_center() + vec2(6.0 - size / 2.0, 0.0),
        Vec2::splat(size),
    );
    let place = UiBuilder::new().id(ui.id().with("close")).max_rect(corner);
    let mut ui = ui.new_child(place);
    let response = IconButton::new(Icon::Close, "Close")
        .size(size)
        .shortcut("Esc")
        .show(&mut ui, pal);
    (response.id, response.clicked())
}

/// What someone decided in a dialog.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Choice {
    Cancel,
    Confirm,
}

/// How much of a second look an action needs.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Care {
    None,
    /// There is something to check first.
    Check,
    /// Something will be lost.
    Danger,
}

/// The last row of a sheet or a form: Cancel, then the primary action, at the trailing end.
///
/// In a sheet, Enter confirms from anywhere except a control that uses Enter itself. When the
/// action needs a second look Enter does nothing and Cancel gets the first focus.
#[must_use = "call show"]
pub struct Actions<'a> {
    confirm: &'a str,
    cancel: Option<&'a str>,
    care: Care,
    busy: bool,
    /// Whether Cancel works.
    back: bool,
    enabled: bool,
    next: bool,
    leading: Option<Add<'a>>,
}

impl<'a> Actions<'a> {
    pub fn new(confirm: &'a str) -> Self {
        Self {
            confirm,
            cancel: Some("Cancel"),
            care: Care::None,
            busy: false,
            back: true,
            enabled: true,
            next: false,
            leading: None,
        }
    }

    /// Another word for Cancel, such as "Stay in call".
    pub fn cancel(mut self, label: &'a str) -> Self {
        self.cancel = Some(label);
        self
    }

    /// For a sheet with a close icon, or a form on a page.
    pub fn without_cancel(mut self) -> Self {
        self.cancel = None;
        self
    }

    /// Something will be lost. The label repeats the verb: "Remove Mara".
    pub fn danger(mut self) -> Self {
        self.care = Care::Danger;
        self
    }

    /// There is something to check before the action.
    pub fn check_first(mut self) -> Self {
        self.care = self.care.max(Care::Check);
        self
    }

    /// The request is running.
    pub fn busy(mut self, busy: bool) -> Self {
        self.busy = busy;
        self
    }

    /// The same for one that Cancel would not stop, so Cancel waits as well.
    pub fn committed(mut self, busy: bool) -> Self {
        self.back = !busy;
        self.busy(busy)
    }

    /// Whether the primary action can work now. This leaves Cancel as it is.
    pub fn enabled(mut self, enabled: bool) -> Self {
        self.enabled = enabled;
        self
    }

    /// Whether the keyboard goes on to the primary action now, because the last choice before it
    /// was just made.
    pub fn next(mut self, next: bool) -> Self {
        self.next = next;
        self
    }

    /// Something before the buttons, such as another way to go on, or how it will be done. It gets
    /// the rest of the width, and the row is as high as it.
    pub fn leading(mut self, add: impl FnOnce(&mut Ui) + 'a) -> Self {
        self.leading = Some(Box::new(add));
        self
    }

    /// Once in `ui`. The buttons keep the focus when something above them comes or goes.
    pub fn show(self, ui: &mut Ui, pal: &Palette) -> Option<Choice> {
        place::keyed(ui, "actions", |ui| self.row(ui, pal))
    }

    fn row(self, ui: &mut Ui, pal: &Palette) -> Option<Choice> {
        const GAP: f32 = 16.0;
        ui.add_space(20.0 - ui.spacing().item_spacing.y);
        // From the last pass. `column` asks for another one when it was wrong.
        let key = ui.next_auto_id().with("leading height");
        let before: f32 = ui.data(|data| data.get_temp(key)).unwrap_or(0.0);
        let size = vec2(ui.available_width(), before.max(Size::Large.height()));
        let (_, bounds) = ui.allocate_space(size);
        // Read before the buttons, which use Enter themselves when they have focus.
        let area = ui.layer_id();
        let idle = ui.memory(|memory| memory.focused()).is_none();
        let ready = self.enabled && !self.busy && ui.is_enabled();
        let entered = ready
            && self.care == Care::None
            && idle
            && layer::with(ui.ctx(), |stack, _| stack.is_top(area) && stack.has_sheet())
            && ui.input(|input| input.modifiers.is_none() && input.key_pressed(Key::Enter));
        let leading = self.leading;
        let first = |ui: &mut Ui, rest: Rect| {
            leading.map_or(0.0, |add| place::column(ui, rest, rest.width(), add).1)
        };
        let (height, choice) = place::split(ui, bounds, GAP, first, |ui| {
            ui.spacing_mut().item_spacing.x = 8.0;
            let mut choice = None;
            let ctx = ui.ctx().clone();
            let offer = |id| layer::with(&ctx, |stack, _| stack.offer_focus(area, id));
            if let Some(label) = self.cancel {
                let cancel = Button::new(label).size(Size::Large).enabled(self.back);
                let cancel = cancel.show(ui, pal);
                if self.care != Care::None {
                    offer(cancel.id);
                }
                if cancel.clicked() {
                    choice = Some(Choice::Cancel);
                }
            }
            let kind = match self.care {
                Care::Danger => Kind::DangerSolid,
                Care::None | Care::Check => Kind::Primary,
            };
            let confirm = Button::new(self.confirm)
                .kind(kind)
                .size(Size::Large)
                .busy(self.busy)
                .enabled(self.enabled)
                .show(ui, pal);
            if self.care == Care::None {
                offer(confirm.id);
            }
            if self.next {
                confirm.request_focus();
            }
            if confirm.clicked() {
                choice = Some(Choice::Confirm);
            }
            choice
        });
        if height != before {
            ui.data_mut(|data| data.insert_temp(key, height));
        }
        if entered && choice.is_none() {
            return Some(Choice::Confirm);
        }
        choice
    }
}

/// A question before something happens: a title, what will change, and two answers. Esc and a click
/// beside it answer `Cancel`.
#[must_use = "call show"]
pub struct Confirm<'a> {
    id: &'a str,
    title: &'a str,
    body: &'a str,
    actions: Actions<'a>,
    error: Option<&'a str>,
}

impl<'a> Confirm<'a> {
    pub fn new(id: &'a str, title: &'a str, body: &'a str, confirm: &'a str) -> Self {
        Self {
            id,
            title,
            body,
            actions: Actions::new(confirm),
            error: None,
        }
    }

    pub fn danger(mut self) -> Self {
        self.actions = self.actions.danger();
        self
    }

    /// There is something to check before the answer.
    pub fn check_first(mut self) -> Self {
        self.actions = self.actions.check_first();
        self
    }

    pub fn cancel(mut self, label: &'a str) -> Self {
        self.actions = self.actions.cancel(label);
        self
    }

    pub fn busy(mut self, busy: bool) -> Self {
        self.actions = self.actions.busy(busy);
        self
    }

    pub fn committed(mut self, busy: bool) -> Self {
        self.actions = self.actions.committed(busy);
        self
    }

    /// Why it did not work the last time.
    pub fn error(mut self, error: Option<&'a str>) -> Self {
        self.error = error;
        self
    }

    pub fn show(self, ctx: &Context, pal: &Palette) -> Option<Choice> {
        let mut sheet = Sheet::new(self.id, self.title);
        // The text answers the title, so they stand close together.
        sheet.gap = 8.0;
        let out = sheet.show(ctx, pal, |ui| {
            sheet_text(ui, pal, self.body);
            if let Some(error) = self.error {
                ui.add_space(8.0);
                note(ui, pal, Tone::Error, error);
            }
            self.actions.show(ui, pal)
        });
        out.inner.or(out.dismissed.then_some(Choice::Cancel))
    }
}

/// A paragraph in a dialog or on a page.
pub fn sheet_text(ui: &mut Ui, pal: &Palette, body: &str) {
    wrapped(ui, text(body, 13.5, pal.text));
}
