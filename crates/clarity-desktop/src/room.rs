//! The Room screen: one frame for both roles.
//!
//! ```text
//! header:      what the room does now, and what belongs to the whole room
//! notices:     who wants in, and trouble beside a picture that still plays
//! stage:       the picture, or one message that says why there is none   | panel: Chat,
//! control bar: what belongs to the picture                               | People, Stats
//! ```
//!
//! [`room_presenter`] and [`room_viewer`] fill it through [`Side`], each from the stage that its
//! machine is at (`crate::host` and `crate::watch`). In theatre and in full screen there is only the
//! stage, with the controls over it while someone needs them. A picture that somebody watches can
//! also have a window of its own, see [`crate::placement`].
//!
//! The room outlives sharing: "Stop sharing" keeps the chat and everyone's connection, and only
//! "Close room" ends it for everyone.

use std::time::Duration;

use clarity_client::{presenter::PresenterCommand, viewer::ViewerCommand};
use eframe::egui::{
    self, Align, Color32, Context, CornerRadius, CursorIcon, Frame, Id, LayerId, Layout, Rect,
    Response, Sense, Shadow, Shape, Stroke, StrokeKind, Ui, UiBuilder, accesskit,
    epaint::RectShape, vec2,
};

use crate::groups::{Groups, Roster};
use crate::home::friends_connection;
use crate::icons::{self, Icon};
use crate::placement::{Move, Placement};
use crate::screen_tools::{self, Look};
use crate::state::{AppState, ChatOrigin, Overlay, Role, Screen, Session};
use crate::theme::{Palette, SHEET_RADIUS};
use crate::ui::{
    self, Badge, Button, IconButton, Kind, PictureBar, Reach, Size, describe, empty_state, keyed,
    layer_open, live_pill, pane_header, paused_pill, place, plain, strong, text,
};
use crate::watch::Presenter;

#[cfg(any(test, debug_assertions))]
#[path = "room_demo.rs"]
pub mod demo;
#[path = "room_layout.rs"]
mod room_layout;
#[path = "room_panel.rs"]
mod room_panel;
#[path = "room_people.rs"]
mod room_people;
#[path = "room_presenter.rs"]
mod room_presenter;
#[path = "room_stage.rs"]
mod room_stage;
#[path = "room_stats.rs"]
mod room_stats;
#[path = "room_viewer.rs"]
mod room_viewer;

pub use room_layout::RoomUi;
use room_layout::{Draft, Focus, Place, Sheet, Tab};
pub use room_people::Caller;
pub use room_presenter::{FEW, FULL};

const HEADER: f32 = 48.0;
const BAR: f32 = 56.0;
const PANEL: f32 = 300.0;
/// Between something that floats over the stage and the edge of the stage.
const INSET: f32 = 12.0;
/// The window's title bar, which lies over the stage in theatre.
const TITLE_BAR: f32 = 44.0;
/// What the grip adds to the panel over a picture with the window to itself.
const GRIP: f32 = 8.0;

/// What one role puts into the frame.
trait Side {
    fn title(&self, state: &AppState) -> Title;
    fn parts(&self, state: &AppState) -> Parts;
    /// The first control of the header.
    fn invite(&self, _: &mut Ui, _: &Palette, _: &mut AppState) {}
    /// The last control of the header.
    fn options(&self, _: &mut Ui, _: &Palette, _: &mut AppState) {}
    /// Rows above the stage. Draws nothing when [`Parts::notices`] is false.
    fn notices(&self, ui: &mut Ui, pal: &Palette, state: &mut AppState, people: &Roster);
    /// Fills `ui`, which is the stage, with its surface and the picture. A message goes into
    /// `clear`, the part that nothing covers. Returns what the controls lie over.
    fn stage(
        &self,
        ui: &mut Ui,
        pal: &Palette,
        state: &mut AppState,
        groups: &mut Groups,
        clear: Rect,
    ) -> Response;
    /// The controls of the picture, on a bar or over a picture that is so wide. Over it they are
    /// all there is, so they end with the way back and with what ends it.
    fn controls(&self, ui: &mut Ui, pal: &Palette, state: &mut AppState, at: (Look, f32));
    /// The red button at the end of the bar.
    fn end(&self, ui: &mut Ui, pal: &Palette, state: &mut AppState);
    fn sheets(&self, _: &Context, _: &Palette, _: &mut AppState) {}
}

fn side(session: &Session) -> Option<&'static dyn Side> {
    match session {
        Session::None => None,
        Session::Hosting { .. } => Some(&room_presenter::Presenter),
        Session::Watching { .. } => Some(&room_viewer::Viewer),
    }
}

/// The pill after the name, the same as in a call.
#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Pill {
    #[default]
    None,
    Live,
    Paused,
}

impl Pill {
    fn show(self, ui: &mut Ui, pal: &Palette) {
        match self {
            Self::None => {}
            Self::Live => {
                live_pill(ui, pal);
            }
            Self::Paused => describe(&paused_pill(ui, pal), |node| {
                node.set_role(accesskit::Role::Status);
                node.set_label("Paused");
                node.set_live(accesskit::Live::Polite);
            }),
        }
    }
}

/// What the header says.
#[derive(Default)]
struct Title {
    name: String,
    pill: Pill,
    /// The state in a few words. Empty when the stage or the pill says it.
    phrase: String,
    /// Who can join a room of your own, in a few words.
    access: Option<(Icon, &'static str)>,
    /// "3 here", then "3h 12m left". Without enough room the last one goes first.
    facts: Vec<String>,
}

/// Which parts of the frame the room has a use for now.
#[derive(Clone, Copy, Default)]
struct Parts {
    /// Whether the stage shows a picture. Without one it is a page like any other.
    picture: bool,
    /// Of the panel. Without any there is no panel.
    tabs: &'static [Tab],
    /// The control bar, for a picture on this page.
    controls: bool,
    /// Whether the picture keeps its place, see [`RoomUi::keep_place`].
    shared: bool,
    notices: bool,
    /// Whether the first button on the stage is what to do next, now or in a moment. If not, it is
    /// a way out.
    step: bool,
}

impl Parts {
    fn has_panel(self) -> bool {
        !self.tabs.is_empty()
    }

    /// What the button for the panel is called.
    fn opener(self) -> &'static str {
        match self.tabs {
            [Tab::Stats] => "Stats",
            [Tab::Chat] => "Chat",
            [Tab::Chat, Tab::Stats] => "Chat and stats",
            _ => "Chat and people",
        }
    }
}

/// What the stage is filled with.
fn surface(pal: &Palette, picture: bool) -> Color32 {
    if picture { pal.stage } else { pal.window }
}

fn parts(state: &AppState) -> Parts {
    side(&state.session)
        .map(|side| side.parts(state))
        .unwrap_or_default()
}

pub fn view(ui: &mut Ui, pal: &Palette, state: &mut AppState, groups: &mut Groups) {
    let Some(side) = side(&state.session) else {
        return no_room(ui, pal, state);
    };
    // The time left changes without anything happening.
    ui.ctx().request_repaint_after(Duration::from_secs(1));
    let asked = state.room.focus;
    let people = groups.roster();
    let parts = side.parts(state);
    let alone = state.room_alone();
    let place = place_of(ui.ctx(), alone);
    let panel = parts.has_panel() && state.room.panel.shows(place);

    let page = ui.max_rect();
    let mut rest = page;
    if !alone {
        let bounds = cut_top(&mut rest, HEADER);
        region(ui, "header", bounds, pal.window, |ui| {
            header(ui, pal, state, side, parts, place, &people);
        });
    }
    let beside = (panel && place == Place::Beside).then(|| cut_right(&mut rest, PANEL));
    if parts.notices {
        notices(ui, pal, &mut rest, |ui| {
            side.notices(ui, pal, state, &people)
        });
    } else if state.session.role() == Role::None && state.presence_view.link.trouble().is_some() {
        // The room has ended, and with it knows nothing about the server any more.
        notices(ui, pal, &mut rest, |ui| friends_connection(ui, pal, state));
    }
    let bar = (parts.controls && !alone).then(|| cut_bottom(&mut rest, BAR));

    let free = free_of_bars(rest, state.room.placement, parts.notices);
    let over = (panel && place == Place::Over).then(|| match alone {
        true => state.room.card.within(free),
        false => rest.with_min_x(rest.right() - PANEL),
    });
    let clear = over.map_or(rest, |over| wider_side(rest, over));
    let mut stage = part(ui, "stage", rest, surface(pal, parts.picture));
    let screen = side.stage(&mut stage, pal, state, groups, clear);
    if parts.picture {
        takes_focus(state, Focus::Screen, &screen);
    }

    if let Some(bounds) = bar {
        region(ui, "controls", bounds, pal.window, |ui| {
            control_bar(ui, pal, state, side);
        });
    }
    if alone {
        over_picture(&mut stage, pal, state, side, &screen, parts.picture);
    }
    if let Some(bounds) = beside {
        region(ui, "panel", bounds, pal.panel, |ui| {
            let edge = Stroke::new(1.0, pal.border_soft);
            ui.painter()
                .vline(bounds.left() + 0.5, bounds.y_range(), edge);
            room_panel::show(ui, pal, state, &people, (parts.tabs, place));
        });
    } else if let Some(bounds) = over {
        let (fill, top) = match alone {
            true => (pal.raised, GRIP),
            false => (pal.panel, 0.0),
        };
        let inner = bounds.with_min_y(bounds.top() + top);
        let mut ui = part(ui, "panel", inner, fill);
        ui.set_clip_rect(rest);
        ui.painter().add(over_stage(pal, bounds, alone));
        block(&ui, bounds);
        ui.shrink_clip_rect(bounds);
        if alone {
            if ui.rect_contains_pointer(bounds) {
                // Not gone with the controls of the picture.
                ui.ctx().set_cursor_icon(CursorIcon::Default);
            }
            // Down to the tabs, which start a little below their edge.
            let grip = ui::grip(&ui, pal, bounds.with_max_y(bounds.top() + 2.0 * GRIP));
            state.room.card.drag(grip.drag_delta());
            if grip.drag_stopped() {
                state.room.card.let_go(free);
            }
        }
        room_panel::show(&mut ui, pal, state, &people, (parts.tabs, place));
    }
    side.sheets(&ui.ctx().clone(), pal, state);
    if asked.is_some_and(|asked| asked != Focus::Step) && state.room.focus == asked {
        // What it names is not on the screen.
        state.room.focus = None;
    }
    if !alone {
        go_on(ui, state, parts, page, rest);
    }
}

/// Moves the keyboard on when the control that it was on went away with what the room did before: to
/// the next step on the stage, or else to the button for the chat and people, which does no harm.
fn go_on(ui: &Ui, state: &mut AppState, parts: Parts, page: Rect, stage: Rect) {
    let ctx = ui.ctx();
    let focused = ctx.memory(|memory| memory.focused());
    if focused.is_some_and(|id| is_lost(ui, id, page)) {
        state.room.focus.get_or_insert(Focus::Step);
    } else if focused.is_some() || ui.input(|input| input.pointer.any_pressed()) {
        state.room.focus.take_if(|focus| *focus == Focus::Step);
    }
    if state.room.focus != Some(Focus::Step) {
        return;
    }
    if parts.has_panel() && !parts.step {
        state.room.focus = Some(Focus::Opener);
        ctx.request_repaint();
    } else if let Some(next) = ui::first_control(ui, stage) {
        state.room.focus = None;
        ctx.memory_mut(|memory| memory.request_focus(next));
        ctx.request_repaint();
    }
}

/// Whether this is a control of the page that is not there any more. A text field does not count,
/// because what is typed next was not meant for a button.
fn is_lost(ui: &Ui, control: egui::Id, page: Rect) -> bool {
    let ctx = ui.ctx();
    if layer_open(ctx) || egui::TextEdit::load_state(ctx, control).is_some() {
        return false;
    }
    ctx.viewport(|viewport| {
        let before = viewport.prev_pass.widgets.get(control);
        let ours = before.is_none_or(|before| {
            before.layer_id == ui.layer_id() && page.contains(before.rect.center())
        });
        ours && viewport.this_pass.widgets.get(control).is_none()
    })
}

fn place_of(ctx: &Context, alone: bool) -> Place {
    Place::new(ctx.content_rect().width(), alone)
}

fn cut_top(rest: &mut Rect, height: f32) -> Rect {
    let (cut, below) = rest.split_top_bottom_at_y(rest.top() + height);
    *rest = below;
    cut
}

fn cut_bottom(rest: &mut Rect, height: f32) -> Rect {
    let (above, cut) = rest.split_top_bottom_at_y(rest.bottom() - height);
    *rest = above;
    cut
}

fn cut_right(rest: &mut Rect, width: f32) -> Rect {
    let (left, cut) = rest.split_left_right_at_x(rest.right() - width);
    *rest = left;
    cut
}

/// Where the panel can go over a picture with the window to itself. It never covers the controls,
/// nor the title bar, which in theatre comes and goes over the top of the stage, except above a
/// notice.
fn free_of_bars(stage: Rect, placement: Placement, notices: bool) -> Rect {
    let mut free = stage.shrink(INSET);
    if placement == Placement::Theatre && !notices {
        free.min.y += TITLE_BAR;
    }
    free.max.y -= PictureBar::HEIGHT;
    free
}

/// What is left of the stage beside what lies `over` it.
fn wider_side(stage: Rect, over: Rect) -> Rect {
    let left = stage.with_max_x(over.left());
    let right = stage.with_min_x(over.right());
    match left.width() < right.width() {
        true => right,
        false => left,
    }
}

/// One part of the frame. Its id comes from its name, so that focus and open popups stay when
/// another part comes or goes. `surface` tells the controls on it what they stand on.
fn part(ui: &mut Ui, name: &str, bounds: Rect, surface: Color32) -> Ui {
    let fill = egui::UiStackInfo::default().with_frame(Frame::NONE.fill(surface));
    let mut part = ui.new_child(
        UiBuilder::new()
            .id(ui.id().with(name))
            .max_rect(bounds)
            .layout(Layout::top_down(Align::Min))
            .ui_stack_info(fill),
    );
    part.shrink_clip_rect(bounds);
    part
}

/// A [`part`] that is filled with its surface.
fn region(ui: &mut Ui, name: &str, bounds: Rect, surface: Color32, add: impl FnOnce(&mut Ui)) {
    let mut part = part(ui, name, bounds, surface);
    part.painter().rect_filled(bounds, 0, surface);
    add(&mut part);
}

/// Keeps the pointer away from what is below. Tab does not stop here.
fn block(ui: &Ui, bounds: Rect) -> Response {
    ui.interact(bounds, ui.id().with("backing"), Sense::CLICK | Sense::DRAG)
}

/// The surface of the panel over the stage: a card that floats, or a strip at its side. It is filled
/// under its edge too, which lets through what is below, and that moves.
fn over_stage(pal: &Palette, bounds: Rect, floats: bool) -> Shape {
    let (radius, fill) = match floats {
        true => (CornerRadius::same(SHEET_RADIUS), pal.raised),
        false => (CornerRadius::ZERO, pal.panel),
    };
    let shadow = Shadow {
        offset: [0, 8],
        blur: 24,
        spread: 0,
        color: Color32::from_black_alpha(140),
    };
    let edge = Stroke::new(1.0, pal.border_strong);
    let edge = match floats {
        true => RectShape::stroke(bounds, radius, edge, StrokeKind::Inside).into(),
        false => Shape::vline(bounds.left() + 0.5, bounds.y_range(), edge),
    };
    let surface = RectShape::filled(bounds, radius, fill);
    Shape::Vec(vec![
        shadow.as_shape(bounds, radius).into(),
        surface.into(),
        edge,
    ])
}

fn header(
    ui: &mut Ui,
    pal: &Palette,
    state: &mut AppState,
    side: &dyn Side,
    parts: Parts,
    place: Place,
    people: &Roster,
) {
    let title = side.title(state);
    let budget = (ui.available_width() - 840.0).clamp(52.0, 310.0);
    let (asks, ()) = pane_header(
        ui,
        pal,
        |ui| heading(ui, pal, &title),
        |ui| {
            side.invite(ui, pal, state);
            if let Some(view) = state.session.hosting()
                && matches!(view.stage(), crate::host::HostStage::Live { .. })
            {
                let viewers: Vec<_> = room_people::watching(view, people.names(&state.store))
                    .into_iter()
                    .filter_map(|(_, name, viewer)| viewer.connected.then_some(name))
                    .collect();
                crate::audience::show(ui, pal, Some(&viewers), budget);
            }
            if state.session.can_chat() {
                let (icon, label, hint) = if state.room.alerts.muted() {
                    (
                        Icon::BellOff,
                        "Unmute room notifications",
                        "Resume notifications for this room",
                    )
                } else {
                    (
                        Icon::Bell,
                        "Mute room notifications",
                        "Mute notifications until you leave. Room audio stays on.",
                    )
                };
                let bell = Button::ghost(label).icon(icon).short(true).hint(hint);
                if keyed(ui, "room alerts", |ui| bell.show(ui, pal)).clicked() {
                    state.room.alerts.toggle(state.session.messages());
                    #[cfg(windows)]
                    state.tray.sounds.room_changed();
                }
            }
            if parts.controls {
                let button = IconButton::new(Icon::Theatre, "Theatre").shortcut("T");
                if keyed(ui, "theatre", |ui| button.show(ui, pal)).clicked() {
                    state.room.place(Move::Theatre);
                }
            }
            if parts.has_panel() {
                let open = state.room.panel.shows(place);
                let button = IconButton::new(Icon::SidePanel, parts.opener())
                    .pressed(open)
                    .badge(if open { Badge::None } else { unread(state) });
                let button = keyed(ui, "opener", |ui| button.show(ui, pal));
                if button.clicked() {
                    state.room.toggle_panel(place);
                }
                takes_focus(state, Focus::Opener, &button);
            }
            side.options(ui, pal, state);
        },
    );
    if asks {
        state.room.sheet = Sheet::Details;
    }
}

fn unread(state: &AppState) -> Badge {
    let new = |message: &&crate::state::ChatMessage| message.origin == ChatOrigin::Unread;
    Badge::Unread(state.session.messages().iter().filter(new).count() as u32)
}

/// Moves the keyboard to `response` if it is what [`Focus`] was asked for.
fn takes_focus(state: &mut AppState, name: Focus, response: &Response) {
    if state.room.focus.take_if(|focus| *focus == name).is_some() {
        response.request_focus();
    }
}

/// The name of the room, then its state, who can join, and the quiet facts. The state is only cut
/// once the facts and the words of who can join are gone. Returns whether someone wants to know more
/// about who can join.
fn heading(ui: &mut Ui, pal: &Palette, title: &Title) -> bool {
    const NAME: f32 = 15.0;
    const PHRASE: f32 = 13.5;
    const FACTS: f32 = 12.5;
    let measure = |ui: &Ui, words: egui::RichText| {
        let galley = egui::WidgetText::from(words).into_galley(
            ui,
            Some(egui::TextWrapMode::Extend),
            f32::INFINITY,
            egui::TextStyle::Body,
        );
        galley.size().x
    };
    if ui.available_width() < 420.0 {
        // Leave room for the sharing status and access control on narrow windows.
        ui.spacing_mut().item_spacing.x = 4.0;
    } else {
        icons::show(ui, Icon::Monitor, 18.0, pal.text_muted);
    }
    let whole = ui.available_width();
    let name = strong(&title.name, NAME, pal.text_bright);
    let name = ui.scope(|ui| {
        ui.set_max_width(whole / 2.0);
        ui.add(plain(name).truncate())
    });
    describe(&name.inner, |node| {
        node.set_role(accesskit::Role::Heading);
        node.set_label(title.name.as_str());
    });
    title.pill.show(ui, pal);

    let gap = ui.spacing().item_spacing.x;
    let phrase = text(&title.phrase, PHRASE, pal.text_muted);
    let access = |short: bool| {
        title.access.map(|(icon, words)| {
            let button = Button::new(words).icon(icon).kind(Kind::Quiet);
            button.size(Size::Compact).short(short)
        })
    };
    let facts = |count: usize| {
        let shown: Vec<_> = title.facts.iter().take(count).map(String::as_str).collect();
        text(shown.join(" · "), FACTS, pal.text_dim)
    };
    let after = |ui: &Ui, (short, count): (bool, usize)| {
        let access = access(short).map_or(0.0, |button| button.natural(ui) + gap);
        access + measure(ui, facts(count)) + gap
    };
    // Whether who can join is only an icon, and how many of the facts stand after it.
    let ways = [(false, 2), (false, 1), (true, 2), (true, 1)];
    let room = ui.available_width() - measure(ui, phrase.clone());
    let fits = |way: &(bool, usize)| after(ui, *way) <= room;
    let way = ways.into_iter().find(fits).unwrap_or((true, 0));
    if !title.phrase.is_empty() {
        let width = ui.available_width() - after(ui, way);
        let phrase = ui.scope(|ui| {
            ui.set_max_width(width.max(0.0));
            ui.add(plain(phrase).truncate())
        });
        describe(&phrase.inner, |node| {
            node.set_role(accesskit::Role::Status);
            node.set_label(title.phrase.as_str());
            node.set_live(accesskit::Live::Polite);
        });
    }
    let (short, count) = way;
    let asks = access(short).is_some_and(|button| {
        let button = keyed(ui, "access", |ui| button.show(ui, pal));
        describe(&button, |node| {
            let words = title.access.map_or("", |(_, words)| words);
            node.set_label(format!("Access: {words}"));
        });
        button.clicked()
    });
    if count > 0 && !title.facts.is_empty() {
        ui.add(plain(facts(count)));
    }
    asks
}

/// Everything between the header and the stage, on the surface of the header. As tall as it needs.
fn notices(ui: &mut Ui, pal: &Palette, rest: &mut Rect, add: impl FnOnce(&mut Ui)) {
    const PAD: f32 = 8.0;
    let below = ui.painter().add(Shape::Noop);
    let mut rows = part(ui, "notices", rest.shrink(PAD), pal.window);
    rows.spacing_mut().item_spacing.y = PAD;
    add(&mut rows);
    let strip = cut_top(rest, rows.min_rect().height() + 2.0 * PAD);
    let line = Stroke::new(1.0, pal.border_soft);
    let edge = Shape::hline(strip.x_range(), strip.bottom() - 0.5, line);
    let fill = Shape::rect_filled(strip, 0, pal.window);
    ui.painter().set(below, Shape::Vec(vec![fill, edge]));
}

fn control_bar(ui: &mut Ui, pal: &Palette, state: &mut AppState, side: &dyn Side) {
    let bounds = ui.max_rect();
    let line = Stroke::new(1.0, pal.border_soft);
    ui.painter()
        .hline(bounds.x_range(), bounds.top() + 0.5, line);
    let row = bounds.shrink2(vec2(INSET, 0.0));
    place::row(ui, row, Align::Min, |ui| {
        ui.spacing_mut().item_spacing.x = 8.0;
        side.controls(ui, pal, state, (Look::Bar, bounds.width()));
    });
    place::row(ui, row, Align::Max, |ui| side.end(ui, pal, state));
}

/// A control of the picture. On a bar with room for the `word` it says what it is beside its icon,
/// or else in a tooltip.
fn tool(at: Look, icon: Icon, label: &str, word: bool) -> Button<'_> {
    let button = Button::new(label).icon(icon);
    match at {
        Look::Bar => button.size(Size::Large).short(!word),
        Look::Over => button.kind(Kind::Over).short(true),
    }
}

/// Whether a bar of this width has room for all of these.
fn fit(ui: &Ui, width: f32, row: &[Button]) -> bool {
    let gap = ui.spacing().item_spacing.x;
    let needs: f32 = row.iter().map(|button| button.natural(ui) + gap).sum();
    needs - gap <= width - 2.0 * INSET
}

/// The controls over a picture with a window to itself. They go away while nobody needs them, and
/// with them the mouse cursor and the title bar.
fn over_picture(
    ui: &mut Ui,
    pal: &Palette,
    state: &mut AppState,
    side: &dyn Side,
    screen: &Response,
    picture: bool,
) {
    let title = side.title(state);
    let bar = PictureBar::new(screen, Reach::Window);
    // Without a picture there is nothing that they could cover.
    bar.stays(!picture).show(
        ui,
        |ui| {
            let name = strong(&title.name, 13.5, Color32::WHITE);
            ui.add(plain(name).truncate());
            if title.pill == Pill::Paused {
                title.pill.show(ui, pal);
            }
            if !title.phrase.is_empty() {
                let quiet = Color32::from_white_alpha(190);
                ui.add(plain(text(&title.phrase, 12.5, quiet)).truncate());
            }
        },
        |ui| side.controls(ui, pal, state, (Look::Over, screen.rect.width())),
    );
}

/// What the stage is for egui, with a picture and without one, so that the title bar can go with the
/// controls over it. A window of its own can be one of the system or a layer in this one.
fn screen_id(ctx: &Context, layer: LayerId, picture: bool) -> Id {
    Id::new(("room screen", ctx.viewport_id(), layer, picture))
}

/// Over a picture that has the window of the app to itself: the chat, which is not beside it, and
/// the way out of theatre.
fn way_back(ui: &mut Ui, pal: &Palette, state: &mut AppState) {
    if !state.room_alone() {
        return;
    }
    if parts(state).has_panel() {
        let open = state.room.panel.shows(Place::Over);
        let shown = open && state.room.panel.tab() == Tab::Chat;
        let chat = screen_tools::button(Look::Over, Icon::Chat, "Chat")
            .pressed(shown)
            .badge(if open { Badge::None } else { unread(state) })
            .show(ui, pal);
        if chat.clicked() {
            state.room.toggle_chat(Place::Over);
        }
        takes_focus(state, Focus::Opener, &chat);
    }
    if state.room.placement == Placement::Theatre {
        let leave = screen_tools::button(Look::Over, Icon::Theatre, "Leave theatre");
        if leave.shortcut("T").show(ui, pal).clicked() {
            state.room.place(Move::Back);
        }
    }
}

/// The Room screen without a room.
fn no_room(ui: &mut Ui, pal: &Palette, state: &mut AppState) {
    let title = "You're not in a room";
    let body = "Create one to share your screen, or join with a link from a friend.";
    empty_state(ui, pal, Icon::Monitor, title, body, |ui| {
        let create = Button::primary("Create a room").size(Size::Large);
        if create.show(ui, pal).clicked() {
            state.open_create();
        }
        let join = Button::new("Join with a link or code").size(Size::Large);
        if join.show(ui, pal).clicked() {
            state.open_join();
        }
    });
}

/// Where the title bar of the window goes.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum TitleBar {
    Above,
    /// Over the top of the stage, so that the picture does not move when it appears. This much of it
    /// shows, from 0 to 1.
    Over(f32),
    Hidden,
}

/// In theatre the title bar comes and goes with the controls. Nothing covers a notice, so it stays
/// above one. A room that fills the display has no window to move or close.
pub fn title_bar(ctx: &Context, state: &AppState) -> TitleBar {
    let parts = parts(state);
    if !state.room_alone() {
        return TitleBar::Above;
    }
    if state.room.placement == Placement::Full {
        return TitleBar::Hidden;
    }
    if parts.notices {
        return TitleBar::Above;
    }
    let stage = screen_id(ctx, LayerId::background(), parts.picture);
    match PictureBar::shown(ctx, stage, Reach::Window) {
        0.0 => TitleBar::Hidden,
        shown => TitleBar::Over(shown),
    }
}

/// The room fills the display.
pub fn fills_display(state: &AppState) -> bool {
    state.room_alone() && state.room.placement == Placement::Full
}

/// Turns theatre on where there is a picture, or off.
pub fn toggle_theatre(state: &mut AppState) {
    if state.room.placement.alone() || parts(state).controls {
        state.room.place(Move::Theatre);
    }
}

/// Shows the picture of a watched room on the whole display, or brings the window back.
pub fn toggle_full_screen(state: &mut AppState) {
    let full = state.room.placement == Placement::Full;
    if full || (state.session.watching().is_some() && parts(state).controls) {
        state.room.place(Move::FullScreen);
    }
}

/// The picture of a watched room in a window of its own. It stays open on every screen of the app,
/// so call it on each of them.
pub fn window(ctx: &Context, pal: &Palette, state: &mut AppState, groups: &mut Groups) {
    room_viewer::window(ctx, pal, state, groups);
}

/// Keeps the parts of the room in step with its session. Call it every frame before the shortcuts of
/// the app, because Esc closes the panel over the stage before anything below it.
pub fn before(ctx: &Context, state: &mut AppState, groups: &Groups) {
    recognize(state, &groups.roster());
    let parts = parts(state);
    let on_page = state.on_screen(Screen::Room);
    state.room.keep_place(parts.shared, on_page);
    state.room.panel.keep_to(parts.tabs);
    if !state.session.can_chat() {
        state.room.sheet = Sheet::None;
    }
    let over = place_of(ctx, state.room_alone()) == Place::Over
        && parts.has_panel()
        && state.room.panel.shows(Place::Over)
        && on_page;
    let top = matches!(state.overlay, Overlay::None) && !layer_open(ctx);
    if over
        && top
        && ctx.input_mut(|input| input.consume_key(egui::Modifiers::NONE, egui::Key::Escape))
    {
        state.room.close_panel();
    }
    save_data(state);
}

/// Passes the data saver on to whoever sends the picture.
fn save_data(state: &mut AppState) {
    let connected = match &state.session {
        Session::None => false,
        Session::Hosting { view, .. } => view.running(),
        Session::Watching { view, .. } => view.is_live(),
    };
    let Some(reduced) = state.room.data_saver.news(connected) else {
        return;
    };
    match &state.session {
        Session::None => {}
        Session::Hosting { link, .. } => link.command(PresenterCommand::LimitVideo { reduced }),
        Session::Watching { link, .. } => link.command(ViewerCommand::VideoLimit { reduced }),
    }
}

/// Finds out whose room this is, when a friend is presenting it.
fn recognize(state: &mut AppState, people: &Roster) {
    let Some(view) = state.session.watching() else {
        return;
    };
    let names = people.names(&state.store);
    let friend = state
        .presence_view
        .friends
        .iter()
        .find_map(|(code, friend)| {
            let room = friend.hosting.as_ref()?;
            (Some(&room.room_id) == view.room_code.as_ref()).then(|| {
                let presenter = Presenter {
                    code: code.clone(),
                    name: names.of(code).to_owned(),
                };
                (presenter, room.viewer_count + 1)
            })
        });
    // Without the server nobody tells who comes and goes.
    let told = state.presence_view.link.connected();
    let Some(view) = state.session.watching_mut() else {
        return;
    };
    let told = told && !view.server_lost;
    view.here = friend.as_ref().filter(|_| told).map(|(_, here)| *here);
    if let Some((presenter, _)) = friend {
        // Kept after the end, when the friend no longer lists it.
        view.presenter = Some(presenter);
    }
}
