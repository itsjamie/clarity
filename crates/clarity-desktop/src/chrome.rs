//! The frame around every screen: the title bar, the rail with your groups,
//! the sidebar that belongs to the screen, what you are in right now, and
//! your card. Only a picture alone and the first run hide the rail and the
//! sidebar.
//!
//! The groups keep going whatever is on screen, so this only reads them and
//! moves between places. The lists themselves are in `home_sidebar.rs` and
//! `group_sidebar.rs`.

use egui::{
    Align, CornerRadius, FontId, Frame, Layout, Margin, Rect, Response, ScrollArea, Sense, Stroke,
    Ui, UiBuilder, Vec2, WidgetInfo, WidgetType, pos2, vec2,
};

use clarity_protocol::SharingState;

use crate::groups::{
    CallAct, CallEnd, CallModel, Connection, Groups, OnAir, Place, Tile, call_buttons,
};
use crate::home_sidebar::home_sidebar;
use crate::host::{HostStage, PresenterView};
use crate::icons::{self, Icon};
use crate::state::{AppState, Mode, Screen, Session, SettingsSection};
use crate::theme::{BUTTON_TEXT, CARD_RADIUS, Palette};
use crate::ui::{
    Badge, IconButton, NavRow, Presence, Size, Tone, avatar_with, copy_text, focus_ring, hairline,
    initials, keep_focus, keyed, note, paint_badge, paint_initials, plain, section, side_tooltip,
    skeleton_fill, stay_in_view, strong, tooltip,
};
use crate::watch::WatchStage;

const TITLE_BAR: f32 = 44.0;
const RAIL: f32 = 64.0;
const SIDEBAR: f32 = 240.0;
const TILE: f32 = 44.0;

/// Where you are at the left, the search in the middle, then what of your
/// screen others can see, and the window controls.
pub fn title_bar(ui: &mut Ui, pal: &Palette, state: &mut AppState, groups: &mut Groups) {
    const CONTROLS: f32 = 3.0 * 40.0;
    egui::Panel::top("titlebar")
        .exact_size(TITLE_BAR)
        .frame(Frame::NONE.fill(pal.panel))
        .show(ui, |ui| {
            let bar = ui.max_rect();
            // The whole bar moves the window. Start the move once: sending it
            // on every frame of the drag would grab the window again and
            // again, and it would never let go. The keyboard has no use for
            // it, so Tab goes past.
            let sense = Sense::CLICK | Sense::DRAG;
            let drag = ui.interact(bar, ui.id().with("drag"), sense);
            if drag.drag_started_by(egui::PointerButton::Primary) {
                ui.ctx().send_viewport_cmd(egui::ViewportCommand::StartDrag);
            } else if drag.double_clicked_by(egui::PointerButton::Primary) {
                toggle_maximized(ui);
            }

            let width = (bar.width() * 0.32).clamp(220.0, 380.0);
            let search = Rect::from_center_size(bar.center(), vec2(width, 28.0));
            if let Some((icon, name)) = location(state, groups) {
                // The icon stands in the middle of the rail below it.
                let middle = pos2(bar.left() + RAIL / 2.0, bar.center().y);
                let square = Rect::from_center_size(middle, Vec2::splat(16.0));
                icons::paint(ui, icon, square, pal.text_dim);
                let words = bar
                    .with_min_x(square.right() + 8.0)
                    .with_max_x(search.left() - 16.0);
                within(ui, words, Layout::left_to_right(Align::Center), |ui| {
                    ui.add(plain(strong(name, BUTTON_TEXT, pal.text_bright)).truncate());
                });
            }
            // The first run has nothing to search yet.
            let main = matches!(state.mode, Mode::Main { .. });
            if main && search_button(ui, pal, search).clicked() {
                state.open_palette();
            }
            let controls = bar.with_min_x(bar.right() - CONTROLS);
            let pill = bar
                .with_min_x(search.right() + 16.0)
                .with_max_x(controls.left() - 12.0);
            within(ui, pill, Layout::right_to_left(Align::Center), |ui| {
                if let Some((to, paused)) = capture(state, groups)
                    // The header of the room says it already.
                    && !(to == Screen::Room && state.on_screen(to) && !state.room_alone())
                    && capture_pill(ui, pal, to, paused).clicked()
                {
                    if to == Screen::Groups {
                        groups.open_call();
                    }
                    state.go(to);
                }
            });
            within(ui, controls, Layout::left_to_right(Align::Center), |ui| {
                window_controls(ui, pal);
            });
        });
}

/// The main window has no system frame. Give its edges to the window manager
/// on the initial press so dragging stays native even outside the app.
pub fn resize_frame(ui: &mut Ui, pal: &Palette, rect: Rect) {
    use egui::{CursorIcon as Cursor, viewport::ResizeDirection as Dir};
    if ui.input(|i| i.viewport().maximized == Some(true) || i.viewport().fullscreen == Some(true)) {
        return;
    }
    let edge = 5.0;
    let corner = 16.0;
    let (left, right, top, bottom) = (rect.left(), rect.right(), rect.top(), rect.bottom());
    let across = left + corner..=right - corner;
    let down = top + edge..=bottom - corner;
    let north = top..=top + edge;
    let south = bottom - edge..=bottom;
    let west = left..=left + edge;
    let east = right - edge..=right;
    let nw = left..=left + corner;
    let ne = right - corner..=right;
    let low = bottom - corner..=bottom;
    // The upper corners stop above the caption buttons. The lower ones
    // offer a larger target, including the visible grip at bottom right.
    let handles = [
        (
            across.clone(),
            north.clone(),
            Dir::North,
            Cursor::ResizeVertical,
        ),
        (across, south, Dir::South, Cursor::ResizeVertical),
        (west, down.clone(), Dir::West, Cursor::ResizeHorizontal),
        (east, down, Dir::East, Cursor::ResizeHorizontal),
        (
            nw.clone(),
            north.clone(),
            Dir::NorthWest,
            Cursor::ResizeNwSe,
        ),
        (ne.clone(), north, Dir::NorthEast, Cursor::ResizeNeSw),
        (nw, low.clone(), Dir::SouthWest, Cursor::ResizeNeSw),
        (ne, low, Dir::SouthEast, Cursor::ResizeNwSe),
    ];
    for (i, (x, y, direction, cursor)) in handles.into_iter().enumerate() {
        let area = Rect::from_x_y_ranges(x, y);
        let id = ui.id().with(("resize frame", i));
        let handle = ui.interact(area, id, Sense::DRAG).on_hover_cursor(cursor);
        if handle.drag_started_by(egui::PointerButton::Primary) {
            ui.ctx()
                .send_viewport_cmd(egui::ViewportCommand::BeginResize(direction));
        }
        if direction == Dir::SouthEast {
            let color = if handle.hovered() {
                pal.text_bright
            } else {
                pal.text_dim
            };
            for length in [5.0, 9.0, 13.0] {
                let start = pos2(right - length, bottom - 3.0);
                let end = pos2(right - 3.0, bottom - length);
                ui.painter()
                    .line_segment([start, end], Stroke::new(1.2, color));
            }
        }
    }
}

fn within(ui: &mut Ui, rect: Rect, layout: Layout, add: impl FnOnce(&mut Ui)) {
    ui.scope_builder(UiBuilder::new().max_rect(rect).layout(layout), add);
}

/// The place on screen, in the words its own page uses. None on the first run.
fn location(state: &AppState, groups: &Groups) -> Option<(Icon, String)> {
    let (icon, name) = match state.screen()? {
        Screen::Home => (Icon::Home, "Home"),
        Screen::Friends => (Icon::People, "Friends"),
        Screen::Settings => (Icon::Settings, "Settings"),
        Screen::Room => match session_entry(state) {
            Some(room) => return Some((Icon::Monitor, room.title)),
            None => (Icon::Monitor, "Room"),
        },
        Screen::Groups => return groups.here(groups.roster().names(&state.store)),
    };
    Some((icon, name.to_owned()))
}

/// Where the user's own screen is shared from right now, and whether it is
/// paused. None while nothing is captured.
fn capture(state: &AppState, groups: &Groups) -> Option<(Screen, bool)> {
    let room = state.session.hosting().and_then(|view| view.sharing());
    match room {
        Some(SharingState::Live) => return Some((Screen::Room, false)),
        Some(SharingState::Paused) => return Some((Screen::Room, true)),
        Some(SharingState::Idle) | None => {}
    }
    match groups.call()?.on_air {
        OnAir::Live => Some((Screen::Groups, false)),
        OnAir::Paused => Some((Screen::Groups, true)),
        OnAir::No => None,
    }
}

/// Stands on every screen that does not say it otherwise while the user's own
/// screen is captured.
fn capture_pill(ui: &mut Ui, pal: &Palette, to: Screen, paused: bool) -> Response {
    let (label, color) = match paused {
        true => ("Share paused", pal.amber),
        false => ("Sharing your screen", pal.green),
    };
    let font = FontId::new(12.5, crate::theme::medium());
    let words = ui.painter().layout_no_wrap(label.into(), font, color);
    let size = vec2(words.size().x + 34.0, 24.0);
    let (rect, response) = ui.allocate_exact_size(size, Sense::click());
    response.widget_info(|| WidgetInfo::labeled(WidgetType::Button, true, label));
    let strength = if response.hovered() { 0.24 } else { 0.16 };
    let painter = ui.painter();
    painter.rect_filled(rect, CornerRadius::same(12), color.gamma_multiply(strength));
    painter.circle_filled(rect.left_center() + vec2(13.0, 0.0), 3.5, color);
    let at = rect.left_center() + vec2(23.0, -words.size().y / 2.0);
    painter.galley(at, words, color);
    focus_ring(ui, rect, 12.0, &response);
    let hint = match to {
        Screen::Groups => "Go to the call",
        _ => "Go to your room",
    };
    let response = response.on_hover_cursor(egui::CursorIcon::PointingHand);
    tooltip(response, pal, hint, None)
}

/// Looks like the field it opens.
fn search_button(ui: &mut Ui, pal: &Palette, rect: Rect) -> Response {
    let response = ui.interact(rect, ui.id().with("search"), Sense::click());
    response.widget_info(|| WidgetInfo::labeled(WidgetType::Button, true, "Search"));
    let (border, color) = match response.hovered() {
        true => (pal.border_strong, pal.text),
        false => (pal.border, pal.text_dim),
    };
    ui.painter().rect(
        rect,
        CornerRadius::same(8),
        pal.input,
        Stroke::new(1.0, border),
        egui::StrokeKind::Inside,
    );
    let icon = Rect::from_center_size(rect.left_center() + vec2(18.0, 0.0), Vec2::splat(16.0));
    icons::paint(ui, Icon::Search, icon, color);
    let write = |at, align, words: String| {
        let font = FontId::proportional(13.0);
        ui.painter().text(at, align, words, font, color);
    };
    let label = rect.left_center() + vec2(34.0, 0.0);
    write(label, egui::Align2::LEFT_CENTER, "Search".into());
    let keys = format!("{} K", crate::theme::mod_key());
    let end = rect.right_center() - vec2(12.0, 0.0);
    write(end, egui::Align2::RIGHT_CENTER, keys);
    focus_ring(ui, rect, 8.0, &response);
    response.on_hover_cursor(egui::CursorIcon::PointingHand)
}

fn toggle_maximized(ui: &Ui) {
    let maximized = ui.input(|i| i.viewport().maximized.unwrap_or(false));
    ui.ctx()
        .send_viewport_cmd(egui::ViewportCommand::Maximized(!maximized));
}

/// The same three as on every other window. What becomes of the app when it
/// closes is up to `closing::Exit`.
fn window_controls(ui: &mut Ui, pal: &Palette) {
    ui.spacing_mut().item_spacing.x = 0.0;
    if caption_button(ui, pal, Caption::Minimize, "Minimize") {
        let minimize = egui::ViewportCommand::Minimized(true);
        ui.ctx().send_viewport_cmd(minimize);
    }
    let maximized = ui.input(|i| i.viewport().maximized.unwrap_or(false));
    let size = if maximized { "Restore" } else { "Maximize" };
    if caption_button(ui, pal, Caption::Size, size) {
        toggle_maximized(ui);
    }
    if caption_button(ui, pal, Caption::Close, "Close") {
        ui.ctx().send_viewport_cmd(egui::ViewportCommand::Close);
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Caption {
    Close,
    Size,
    Minimize,
}

fn caption_button(ui: &mut Ui, pal: &Palette, button: Caption, label: &str) -> bool {
    let (rect, response) = ui.allocate_exact_size(vec2(40.0, 32.0), Sense::click());
    response.widget_info(|| WidgetInfo::labeled(WidgetType::Button, true, label));
    let painter = ui.painter();
    if response.hovered() {
        let fill = match button {
            Caption::Close => pal.red.gamma_multiply(0.6),
            _ => pal.raised,
        };
        painter.rect_filled(rect, 5, fill);
    }
    let sign = Rect::from_center_size(rect.center(), Vec2::splat(10.0));
    let stroke = Stroke::new(1.2, pal.text);
    match button {
        Caption::Close => {
            painter.line_segment([sign.left_top(), sign.right_bottom()], stroke);
            painter.line_segment([sign.left_bottom(), sign.right_top()], stroke);
        }
        Caption::Size => {
            painter.rect_stroke(sign, 1, stroke, egui::StrokeKind::Middle);
        }
        Caption::Minimize => {
            painter.hline(sign.x_range(), sign.center().y, stroke);
        }
    }
    focus_ring(ui, rect.shrink(2.0), 5.0, &response);
    tooltip(response, pal, label, None).clicked()
}

/// The rail and the sidebar.
pub fn sidebar(ui: &mut Ui, pal: &Palette, state: &mut AppState, groups: &mut Groups) {
    let panel = |name, width: f32| {
        egui::Panel::left(name)
            .exact_size(width)
            .resizable(false)
            .frame(Frame::NONE.fill(pal.panel))
    };
    panel("rail", RAIL).show(ui, |ui| rail(ui, pal, state, groups));
    panel("sidebar", SIDEBAR).show(ui, |ui| {
        let bounds = ui.max_rect();
        // Tab goes down the sidebar as the eye does, so the list is drawn
        // first and needs to know how much the foot took in the last pass.
        let key = ui.id().with("foot height");
        let height = ui.data(|data| data.get_temp::<f32>(key)).unwrap_or(0.0);
        let edge = bounds.bottom() - height;
        // The Home sidebar has a row for the room.
        let mut lists_room = false;
        part(ui, "list", bounds.with_max_y(edge), |ui| {
            match state.screen() {
                Some(Screen::Settings) => settings_sidebar(ui, pal, state),
                Some(Screen::Groups) if groups.open_group_id().is_some() => {
                    groups.sidebar(ui, pal, &state.store);
                }
                _ => {
                    lists_room = true;
                    home_sidebar(ui, pal, state, groups);
                }
            }
        });
        let used = part(ui, "foot", bounds.with_min_y(edge), |ui| {
            if let Some(call) = groups.call() {
                call_card(ui, pal, state, groups, &call);
            } else if let Some(end) = groups.call_end() {
                ended_card(ui, pal, state, groups, &end);
            }
            if !lists_room {
                room_card(ui, pal, state);
            }
            hairline(ui, pal);
            you_card(ui, pal, state, groups);
        });
        if (used - height).abs() > 0.5 {
            ui.data_mut(|data| data.insert_temp(key, used));
            let why = "Clarity: the foot of the sidebar has another height";
            ui.ctx().request_discard(why);
            ui.ctx().request_repaint();
        }
    });
}

/// One of the two parts of the sidebar. Its controls stay the same ones
/// whatever the other part does. Returns its height.
fn part(ui: &mut Ui, name: &str, rect: Rect, add: impl FnOnce(&mut Ui)) -> f32 {
    let builder = UiBuilder::new()
        .id(ui.id().with(name))
        .max_rect(rect)
        .layout(Layout::top_down(Align::Min));
    let show = |ui: &mut Ui| {
        ui.spacing_mut().item_spacing.y = 0.0;
        add(ui);
        ui.min_rect().height()
    };
    ui.scope_builder(builder, show).inner
}

/// The top of a sidebar: a row as tall as the header of the page beside it,
/// with the same line below.
pub fn sidebar_header(ui: &mut Ui, pal: &Palette, row: NavRow) -> Response {
    let (_, rect) = ui.allocate_space(vec2(ui.available_width(), 48.0));
    let line = Stroke::new(1.0, pal.border_soft);
    ui.painter()
        .hline(rect.x_range(), rect.bottom() - 0.5, line);
    let inside = rect.shrink2(vec2(8.0, 4.0));
    let mut ui = ui.new_child(UiBuilder::new().max_rect(inside));
    let row = row.size(Size::Large).in_column().unread(true);
    row.show(&mut ui, pal)
}

/// The rows of a sidebar. Each `name` keeps its own scroll.
pub fn sidebar_rows(ui: &mut Ui, name: impl egui::AsIdSalt, add: impl FnOnce(&mut Ui)) {
    ScrollArea::vertical()
        .id_salt(name)
        .auto_shrink([false, false])
        .show(ui, |ui| {
            let margin = Margin::symmetric(8, 12);
            Frame::NONE.inner_margin(margin).show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 2.0;
                add(ui);
                keep_focus(ui);
            });
        });
}

/// A quiet sentence where rows would be.
pub fn sidebar_note(ui: &mut Ui, pal: &Palette, sentence: &str) {
    let margin = Margin::symmetric(8, 4);
    Frame::NONE.inner_margin(margin).show(ui, |ui| {
        note(ui, pal, Tone::Info, sentence);
    });
}

/// What a tile shows.
#[derive(Clone, Copy)]
enum Face<'a> {
    Home,
    Letters(&'a str),
    Add,
}

/// Which rooms are open that you could go into: your own that you left, or those of friends.
/// Nothing where that is on the page anyway.
fn rooms_elsewhere(ctx: &egui::Context, state: &AppState, groups: &Groups) -> Option<String> {
    if state.on_screen(Screen::Home) {
        return None;
    }
    let now = std::time::Instant::now();
    if let Some(closes) = state.left_rooms.open(now).map(|room| room.closes_at).min() {
        ctx.request_repaint_after(closes - now);
        return Some("your room is still open".into());
    }
    if state.on_screen(Screen::Friends) {
        return None;
    }
    let roster = groups.roster();
    let rooms = state.hosted_rooms(roster.names(&state.store));
    let names: Vec<_> = rooms
        .filter(|(_, room)| !state.watches(room))
        .map(|(name, _)| name)
        .collect();
    match names[..] {
        [] => None,
        [name] => Some(format!("{name} has a room open")),
        _ => Some(format!("{} friends have a room open", names.len())),
    }
}

/// Home, one tile per group, and the page to add one.
fn rail(ui: &mut Ui, pal: &Palette, state: &mut AppState, groups: &mut Groups) {
    let on_groups = state.on_screen(Screen::Groups);
    let open = groups.open_group_id().filter(|_| on_groups);
    let open = open.map(str::to_owned);
    let adding = on_groups && matches!(groups.place(), Some(Place::Add | Place::Invitation));
    // Friends, direct messages and your room are all reached from Home.
    let at_home = !state.on_screen(Screen::Settings) && open.is_none() && !adding;
    ScrollArea::vertical()
        .id_salt("rail")
        .auto_shrink([false, false])
        .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden)
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 8.0;
            ui.add_space(8.0);
            let asking = state.friend_requests().count() + state.at_the_door().len();
            let home = Tile {
                rooms: rooms_elsewhere(ui.ctx(), state, groups),
                ..groups.home_tile(asking)
            };
            if tile(ui, pal, &home, Face::Home, at_home).clicked() {
                state.go(Screen::Home);
            }
            let middle = pos2(ui.max_rect().center().x, ui.cursor().top());
            let line = Rect::from_center_size(middle, vec2(28.0, 1.0));
            ui.painter().rect_filled(line, 0, pal.border_strong);
            ui.add_space(8.0);
            if !groups.loaded() && groups.connection() == Connection::Connecting {
                for _ in 0..2 {
                    let (row, _) = ui.allocate_exact_size(vec2(RAIL, TILE), Sense::hover());
                    let rect = Rect::from_center_size(row.center(), Vec2::splat(TILE));
                    let fill = skeleton_fill(ui, pal);
                    ui.painter().rect_filled(rect, CornerRadius::same(12), fill);
                }
            }
            for group in groups.tiles() {
                let current = open.as_deref() == Some(&group.id);
                let letters = initials(&group.name);
                let face = Face::Letters(&letters);
                let shown = keyed(ui, ("group", &group.id), |ui| {
                    let shown = tile(ui, pal, &group, face, current);
                    let moved = groups.group_menu(ui, pal, &shown, &group.id);
                    if moved {
                        state.go(Screen::Groups);
                    }
                    shown
                });
                if shown.clicked() {
                    groups.open_group(&group.id);
                    state.go(Screen::Groups);
                }
            }
            let add = keyed(ui, "add a group", |ui| {
                tile(ui, pal, &Tile::plain("Add a group"), Face::Add, adding)
            });
            if add.clicked() {
                groups.open_add();
                state.go(Screen::Groups);
            }
            ui.add_space(8.0);
        });
}

/// A place in the rail. The bar at its edge is tall where you are and short
/// where something is new. The red number counts what calls you, and takes the
/// place of the mark for an open room.
fn tile(ui: &mut Ui, pal: &Palette, place: &Tile, face: Face, current: bool) -> Response {
    let (row, response) = ui.allocate_exact_size(vec2(RAIL, TILE), Sense::click());
    let rect = Rect::from_center_size(row.center(), Vec2::splat(TILE));
    let count = Badge::Mention(place.mentions);
    let badge = match place.rooms {
        Some(_) if !count.any() => Badge::Room,
        _ => count,
    };
    let named = |news: Option<String>| {
        let words = [Some(place.name.clone()), news, place.rooms.clone()];
        words.into_iter().flatten().collect::<Vec<_>>().join(", ")
    };
    let news = count
        .text()
        .or_else(|| place.unread.then(|| "unread".to_owned()));
    let name = named(news);
    response
        .widget_info(|| WidgetInfo::selected(WidgetType::SelectableLabel, true, current, &*name));
    if current {
        stay_in_view(ui, response.id, row);
    }
    if response.gained_focus() {
        response.scroll_to_me(None);
    }
    let over = response.hovered();
    let ink = match (current, over || place.unread) {
        (true, _) => pal.on_accent,
        (false, true) => pal.text_bright,
        (false, false) => pal.text_muted,
    };
    let painter = ui.painter();
    let fill = match (current, over) {
        (true, _) => Some(pal.accent),
        // The same step as under a button.
        (false, true) => Some(pal.raised.lerp_to_gamma(egui::Color32::WHITE, 0.07)),
        // It is an action among places, so it stays in the background.
        (false, false) if matches!(face, Face::Add) => None,
        (false, false) => Some(pal.raised),
    };
    if let Some(fill) = fill {
        painter.rect_filled(rect, CornerRadius::same(12), fill);
    }
    match face {
        // The color would look like the selection when you are elsewhere.
        Face::Home if current => {
            egui::Image::new(egui::include_image!("../assets/clarity-logo.svg")).paint_at(ui, rect);
        }
        Face::Home => {
            egui::Image::new(egui::include_image!("../assets/clarity-mark.svg"))
                .tint(ink)
                .paint_at(ui, rect.shrink(4.0));
        }
        Face::Letters(letters) => {
            let font = FontId::new(15.0, crate::theme::bold());
            paint_initials(painter, rect.center(), letters, font, ink);
        }
        Face::Add => {
            let sign = Rect::from_center_size(rect.center(), Vec2::splat(20.0));
            icons::paint(ui, Icon::Plus, sign, ink);
        }
    }
    let height = match (current, over, place.unread) {
        (true, ..) => 32.0,
        (_, true, _) => 20.0,
        (.., true) => 8.0,
        _ => 0.0,
    };
    let time = ui.style().animation_time;
    let height = ui
        .ctx()
        .animate_value_with_time(response.id.with("bar"), height, time);
    if height > 0.5 {
        let middle = pos2(row.left() + 2.0, row.center().y);
        let bar = Rect::from_center_size(middle, vec2(4.0, height));
        painter.rect_filled(bar, CornerRadius::same(2), pal.text_bright);
    }
    // A wide number covers more of the tile, so that it stays in the rail.
    let inward = match place.mentions {
        0..10 => 6.0,
        10..100 => 11.0,
        _ => 17.0,
    };
    let corner = rect.right_bottom() - vec2(inward, 6.0);
    paint_badge(ui, pal, corner, badge, Some(pal.panel));
    focus_ring(ui, rect, 12.0, &response);
    let response = response.on_hover_cursor(egui::CursorIcon::PointingHand);
    side_tooltip(response, pal, &named(None))
}

/// The sections of the app's settings, one of which is on screen.
fn settings_sidebar(ui: &mut Ui, pal: &Palette, state: &mut AppState) {
    let back = NavRow::new("Back").icon(Icon::ArrowLeft);
    let back = sidebar_header(ui, pal, back);
    let back = tooltip(back, pal, "", Some("Esc")).clicked();
    let mut open = None;
    sidebar_rows(ui, "settings sidebar", |ui| {
        for (title, sections) in SettingsSection::GROUPS {
            section(ui, pal, title, |_| {});
            for &page in sections {
                let row = NavRow::new(page.label())
                    .icon(page.icon())
                    .selected(page == state.settings.section);
                if row.show(ui, pal).clicked() {
                    open = Some(page);
                }
            }
            ui.add_space(8.0);
        }
    });
    if back {
        state.close_settings();
    } else if let Some(section) = open {
        state.open_settings(section);
    }
}

/// Inside the edge of the card for what you are in.
const INSET: i8 = 4;

/// What you are in has a card of its own, so that nobody takes its buttons
/// for a part of the card below, which is about you.
fn inset(ui: &mut Ui, pal: &Palette, add: impl FnOnce(&mut Ui)) {
    Frame::NONE
        .fill(pal.card)
        .corner_radius(CornerRadius::same(CARD_RADIUS))
        .outer_margin(Margin::same(8))
        .inner_margin(Margin::same(INSET))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing = vec2(4.0, 2.0);
            add(ui);
        });
}

/// A row in that card, with its icon and words in line with the lists above.
fn in_card(row: NavRow) -> NavRow {
    row.in_column().indent(-f32::from(INSET))
}

/// The call you are in. Its words open its page.
fn call_card(
    ui: &mut Ui,
    pal: &Palette,
    state: &mut AppState,
    groups: &mut Groups,
    call: &CallModel,
) {
    const LEAVE: f32 = 32.0;
    let (mut open, mut act) = (false, None);
    inset(ui, pal, |ui| {
        let place = format!("{}, {}", call.channel_name, call.group_name);
        let (words, color) = call.state(pal);
        let row = NavRow::new(words)
            .icon(Icon::Signal)
            .tone(color)
            .subtitle(&place)
            .id_salt("call");
        open = in_card(row).show(ui, pal).clicked();
        ui.horizontal(|ui| {
            act = call_buttons(ui, pal, call, LEAVE, |ui| {
                // Leaving stands apart from what is used all the time.
                ui.add_space(ui.available_width() - LEAVE);
                None
            });
        });
    });
    if let Some(act) = act {
        groups.call_act(act);
    }
    if open && groups.open_call() {
        state.go(Screen::Groups);
    }
}

/// The last call, which ended without the user leaving it.
fn ended_card(
    ui: &mut Ui,
    pal: &Palette,
    state: &mut AppState,
    groups: &mut Groups,
    end: &CallEnd,
) {
    let (mut open, mut close) = (false, false);
    inset(ui, pal, |ui| {
        let row = NavRow::new(end.reason.brief())
            .icon_colored(Icon::LeaveCall, pal.amber)
            .subtitle("See what happened")
            .id_salt("call")
            .trailing(|ui| {
                let button = IconButton::new(Icon::Close, "Close").size(28.0);
                close = button.show(ui, pal).clicked();
            })
            .keep_trailing();
        open = in_card(row).show(ui, pal).clicked();
    });
    if close {
        groups.call_act(CallAct::Leave);
    } else if open && groups.open_call() {
        state.go(Screen::Groups);
    }
}

/// The room you host or watch. It takes you back there.
fn room_card(ui: &mut Ui, pal: &Palette, state: &mut AppState) {
    let Some(entry) = session_entry(state) else {
        return;
    };
    let mut open = false;
    inset(ui, pal, |ui| {
        open = in_card(entry.row(pal)).show(ui, pal).clicked();
    });
    if open {
        state.go(Screen::Room);
    }
}

/// Your name and friend code, and the way to the settings.
fn you_card(ui: &mut Ui, pal: &Palette, state: &mut AppState, groups: &Groups) {
    let Some(identity) = &state.store.identity else {
        return;
    };
    // Friends and groups have a connection each, to the same server.
    let lost = groups.connection() == Connection::Retrying;
    let presence = match state.presence_view.link.connected() && !lost {
        true => Presence::Online,
        false => Presence::Offline,
    };
    let mut settings = false;
    Frame::NONE.inner_margin(8).show(ui, |ui| {
        let row = vec2(ui.available_width(), 40.0);
        ui.allocate_ui_with_layout(row, Layout::left_to_right(Align::Center), |ui| {
            ui.spacing_mut().item_spacing.x = 8.0;
            let code = identity.friend_code();
            let name = Some(identity.display_name()).filter(|name| !name.is_empty());
            avatar_with(ui, pal, 36.0, name.unwrap_or(&code), presence);
            ui.vertical(|ui| {
                ui.set_width(ui.available_width() - 40.0);
                ui.spacing_mut().item_spacing.y = 0.0;
                match name {
                    Some(name) => {
                        ui.add(plain(strong(name, BUTTON_TEXT, pal.text_bright)).truncate());
                    }
                    // The code alone is in the middle of the card.
                    None => ui.add_space(11.0),
                }
                copy_text(ui, pal, "Copy friend code", &code);
            });
            let keys = format!("{} ,", crate::theme::mod_key());
            settings = IconButton::new(Icon::Settings, "Settings")
                .shortcut(&keys)
                .pressed(state.on_screen(Screen::Settings))
                .show(ui, pal)
                .clicked();
        });
    });
    if settings {
        match state.on_screen(Screen::Settings) {
            true => state.close_settings(),
            false => state.go(Screen::Settings),
        }
    }
}

/// The color beside the words that say how a room stands.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SessionTone {
    /// A picture goes out or comes in.
    Live,
    /// Nothing to see yet, and nothing wrong.
    Quiet,
    /// Paused, or in trouble.
    Interrupted,
    Over,
}

impl SessionTone {
    fn color(self, pal: &Palette) -> egui::Color32 {
        match self {
            Self::Live => pal.green,
            Self::Quiet => pal.text_muted,
            Self::Interrupted => pal.amber,
            Self::Over => pal.text_dim,
        }
    }
}

/// The room you host or watch: what it is called, how it stands, and how many
/// people ask to come in.
pub struct SessionEntry {
    title: String,
    sub: String,
    tone: SessionTone,
    asking: u32,
}

impl SessionEntry {
    pub fn row(&self, pal: &Palette) -> NavRow<'_> {
        NavRow::new(&self.title)
            .icon_colored(Icon::Monitor, self.tone.color(pal))
            .subtitle(&self.sub)
            .unread(self.asking > 0)
            .badge(Badge::Mention(self.asking))
            .id_salt("room")
    }
}

/// None without a room.
pub fn session_entry(state: &AppState) -> Option<SessionEntry> {
    let asking = state.at_the_door().len();
    let (title, (sub, tone)) = match &state.session {
        Session::None => return None,
        Session::Hosting { view, .. } => ("Your room".to_owned(), hosted(view, asking)),
        Session::Watching { view, .. } => {
            let stage = view.stage();
            let words = stage.phrase().to_owned();
            (view.title(), (words, watched(stage)))
        }
    };
    let asking = u32::try_from(asking).unwrap_or(u32::MAX);
    Some(SessionEntry {
        title,
        sub,
        tone,
        asking,
    })
}

/// Follows the stage, like the header of the room, so that the two agree.
/// Somebody who waits for an answer comes before who is there already.
fn hosted(view: &PresenterView, asking: usize) -> (String, SessionTone) {
    let stage = view.stage();
    let lost = view.offline() && stage != HostStage::Closing;
    let with_people = |words: &str| match view.connected_viewers() {
        0 => format!("{words}, only you here"),
        others => format!("{words}, {} here", others + 1),
    };
    let words = match stage {
        _ if lost => "Can't reach the server".to_owned(),
        _ if asking == 1 => "Somebody wants to join".to_owned(),
        _ if asking > 1 => format!("{asking} people want to join"),
        HostStage::Live { .. } | HostStage::Paused | HostStage::Idle => with_people(stage.phrase()),
        _ => stage.phrase().to_owned(),
    };
    let tone = match stage {
        HostStage::Ended { .. } => SessionTone::Over,
        HostStage::Paused => SessionTone::Interrupted,
        _ if lost => SessionTone::Interrupted,
        _ if view.live() => SessionTone::Live,
        _ => SessionTone::Quiet,
    };
    (words, tone)
}

fn watched(stage: WatchStage<'_>) -> SessionTone {
    match stage {
        WatchStage::Watching(None) => SessionTone::Live,
        WatchStage::Joining
        | WatchStage::Waiting
        | WatchStage::NotSharing
        | WatchStage::Starting => SessionTone::Quiet,
        WatchStage::Watching(Some(_))
        | WatchStage::Paused
        | WatchStage::PresenterAway
        | WatchStage::Reconnecting { .. }
        | WatchStage::PictureLost
        | WatchStage::ServerLost { .. } => SessionTone::Interrupted,
        WatchStage::Ended(_) => SessionTone::Over,
    }
}

/// "Sharing, 4 here". The count includes the presenter, as everywhere.
pub fn room_state(room: &clarity_protocol::HostedRoom) -> String {
    let here = room.viewer_count.saturating_add(1);
    format!("{}, {here} here", doing(room.sharing_state))
}

/// What whoever has a room does there.
pub fn doing(sharing: SharingState) -> &'static str {
    match sharing {
        SharingState::Live => "Sharing",
        SharingState::Paused => "Paused",
        SharingState::Idle => "Not sharing",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::host::HostEvent;
    use crate::room::demo;

    /// The demo room at a stage, with its picture once viewers see it.
    fn room(scene: &str) -> PresenterView {
        let mut view = demo::presenter_view(scene);
        if view.sharing() == Some(SharingState::Live) {
            view.picture = demo::picture(&egui::Context::default());
        }
        view
    }

    #[test]
    fn choosing_another_source_is_still_sharing_in_the_sidebar() {
        let mut view = room("live");
        let sharing = hosted(&view, 0);
        assert_eq!(sharing.1, SessionTone::Live, "{sharing:?}");
        view.on(HostEvent::Share);
        assert_eq!(hosted(&view, 0), sharing);
    }

    #[test]
    fn the_sidebar_says_first_that_somebody_asks_to_come_in() {
        let view = room("live");
        let words = |asking| hosted(&view, asking);
        assert_eq!(words(0).0, "Sharing, 3 here");
        assert_eq!(words(1).0, "Somebody wants to join");
        assert_eq!(words(4).0, "4 people want to join");
        assert_eq!(words(1).1, SessionTone::Live, "it is still shared");
        // Nobody can be answered then.
        let lost = hosted(&room("reconnecting"), 1);
        assert_eq!(lost.0, "Can't reach the server");
    }

    /// Green in the sidebar means what LIVE means in the room.
    #[test]
    fn the_sidebar_is_green_only_while_the_room_is_live() {
        let mut live = 0;
        for scene in [
            "creating",
            "idle",
            "picking",
            "starting",
            "live",
            "alone",
            "paused",
            "reconnecting",
            "closing",
            "ended",
            "gone",
        ] {
            let view = room(scene);
            let (words, tone) = hosted(&view, 0);
            assert_eq!(tone == SessionTone::Live, view.live(), "{scene}: {words}");
            live += usize::from(view.live());
        }
        assert_eq!(live, 2, "shared with somebody, and with nobody yet");
        for scene in ["reconnecting", "unanswered"] {
            let lost = hosted(&room(scene), 0);
            let words = "Can't reach the server".to_owned();
            assert_eq!(lost, (words, SessionTone::Interrupted), "{scene}");
        }
    }

    #[test]
    fn a_room_where_nothing_is_wrong_never_looks_like_trouble_in_the_sidebar() {
        for scene in ["creating", "idle", "picking", "starting", "closing"] {
            let (words, tone) = hosted(&room(scene), 0);
            assert_eq!(tone, SessionTone::Quiet, "{scene}: {words}");
        }
        for stage in [
            WatchStage::Joining,
            WatchStage::Waiting,
            WatchStage::NotSharing,
            WatchStage::Starting,
        ] {
            assert_eq!(watched(stage), SessionTone::Quiet, "{stage:?}");
        }
    }
}
