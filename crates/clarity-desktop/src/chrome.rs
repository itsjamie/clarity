//! The window chrome: the custom title bar and the left sidebar. Both persist
//! across every screen (the sidebar hides only in theatre mode).

use eframe::egui::{
    self, Align, Color32, CornerRadius, Frame, Layout, Margin, Sense, Stroke, Vec2, vec2,
};

use clarity_protocol::SharingState;

use crate::host::{HostPhase, Share};
use crate::state::{AppState, Mode, Screen, Session};
use crate::theme::Palette;
use crate::ui::{avatar, mono_text, section_label, status_dot, strong, text};
use crate::watch::WatchPhase;

const SIDEBAR_W: f32 = 236.0;

pub fn title_bar(ui: &mut egui::Ui, pal: &Palette, state: &mut AppState) {
    egui::Panel::top("titlebar")
        .exact_size(44.0)
        .frame(
            Frame::NONE
                .fill(pal.panel)
                .inner_margin(Margin::symmetric(14, 0))
                .stroke(Stroke::NONE),
        )
        .show(ui, |ui| {
            // The whole bar is a drag handle for moving the window. Start the OS
            // move once, on drag start — sending it every dragged() frame
            // re-grabs the window each frame so it never releases on mouse-up.
            let bar = ui.max_rect();
            if ui
                .interact(bar, ui.id().with("drag"), Sense::click_and_drag())
                .drag_started()
            {
                ui.ctx().send_viewport_cmd(egui::ViewportCommand::StartDrag);
            }

            ui.horizontal_centered(|ui| {
                ui.add_space(4.0);
                ui.label(strong(window_title(state), 14.0, pal.text_bright));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.spacing_mut().item_spacing.x = 0.0;
                    let maximized = ui.input(|i| i.viewport().maximized.unwrap_or(false));
                    #[cfg(windows)]
                    let to_tray = state.tray.available();
                    #[cfg(not(windows))]
                    let to_tray = false;
                    if caption_button(ui, pal, Caption::Close, "Quit Clarity") {
                        ui.ctx().send_viewport_cmd(egui::ViewportCommand::Close);
                    }
                    if caption_button(
                        ui,
                        pal,
                        Caption::Size,
                        if maximized { "Restore" } else { "Maximize" },
                    ) {
                        ui.ctx()
                            .send_viewport_cmd(egui::ViewportCommand::Maximized(!maximized));
                    }
                    if caption_button(
                        ui,
                        pal,
                        Caption::Minimize,
                        if to_tray {
                            "Hide in system tray"
                        } else {
                            "Minimize"
                        },
                    ) {
                        #[cfg(windows)]
                        if to_tray {
                            state.tray.hide(ui.ctx());
                        }
                        if !to_tray {
                            ui.ctx()
                                .send_viewport_cmd(egui::ViewportCommand::Minimized(true));
                        }
                    }
                    ui.add_space(18.0);
                    // The first run has nothing to search or run yet.
                    if matches!(state.mode, Mode::Main { .. }) {
                        if search_button(ui, pal).clicked() {
                            state.open_palette();
                        }
                        ui.add_space(8.0);
                    }
                    if capture_indicator(ui, pal, state).is_some_and(|r| r.clicked()) {
                        state.go(Screen::Room);
                    }
                });
            });
        });
}

fn window_title(state: &AppState) -> String {
    let suffix = match state.mode {
        Mode::FirstRun { .. } => "Welcome",
        Mode::Main { screen } => match (screen, &state.session) {
            (Screen::Home, _) => "Home",
            // In the Room, reflect the real session rather than a fixed name.
            (Screen::Room, Session::Hosting { .. }) => "Your room",
            (Screen::Room, Session::Watching { view, .. }) => view.headline(),
            (Screen::Room, Session::None) => "Room",
            (Screen::Friends, _) => "Add a friend",
            (Screen::Groups, _) => "Groups",
            (Screen::Settings, _) => "Settings",
        },
    };
    format!("Clarity — {suffix}")
}

/// Whether the user's screen is being captured right now, as the title bar
/// shows it: `Live`, `Paused`, or `None` when nothing is captured.
fn capture_state(state: &AppState) -> Option<SharingState> {
    state
        .session
        .hosting()
        .and_then(|view| view.sharing())
        .filter(|sharing| *sharing != SharingState::Idle)
}

/// The title bar's live-capture pill, on every screen while the user's
/// screen is shared or paused; clicking it returns to the room.
fn capture_indicator(ui: &mut egui::Ui, pal: &Palette, state: &AppState) -> Option<egui::Response> {
    let sharing = capture_state(state)?;
    let (label, color) = match sharing {
        SharingState::Paused => ("Share paused", pal.amber),
        _ => ("Sharing your screen", pal.green),
    };
    let font = egui::FontId::new(10.5, crate::theme::mono());
    let galley = ui
        .painter()
        .layout_no_wrap(label.to_owned(), font.clone(), color);
    let size = vec2(galley.size().x + 30.0, 23.0);
    let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
    let fill = if resp.hovered() {
        color.gamma_multiply(0.22)
    } else {
        color.gamma_multiply(0.14)
    };
    ui.painter().rect(
        rect,
        CornerRadius::same(255),
        fill,
        Stroke::new(1.0_f32, color.gamma_multiply(0.45)),
        egui::StrokeKind::Inside,
    );
    ui.painter()
        .circle_filled(rect.left_center() + vec2(12.0, 0.0), 3.0, color);
    ui.painter().galley(
        rect.left_center() + vec2(20.0, -galley.size().y / 2.0),
        galley,
        color,
    );
    Some(
        resp.on_hover_cursor(egui::CursorIcon::PointingHand)
            .on_hover_text("Back to your room"),
    )
}

/// The sidebar's entry for the running session: what it is and how it
/// stands, one click (or Enter) from the Room. `None` with no session.
fn session_entry(state: &AppState) -> Option<(&'static str, String, SessionTone)> {
    match &state.session {
        Session::None => None,
        Session::Hosting { view, .. } => {
            let here = view.connected_viewers() + 1;
            let (sub, tone) = match &view.phase {
                HostPhase::Creating => ("setting up…".to_owned(), SessionTone::Pending),
                HostPhase::Ended { .. } => (view.status().to_lowercase(), SessionTone::Off),
                HostPhase::Open(open) if open.closing => {
                    ("closing…".to_owned(), SessionTone::Pending)
                }
                HostPhase::Open(open) => match open.share {
                    Share::Picking { .. } => {
                        ("choosing a source…".to_owned(), SessionTone::Pending)
                    }
                    Share::Starting { .. } => ("starting…".to_owned(), SessionTone::Pending),
                    Share::Live => (format!("sharing · {here} here"), SessionTone::Live),
                    Share::Paused => (format!("paused · {here} here"), SessionTone::Pending),
                    Share::Idle => ("open · not sharing".to_owned(), SessionTone::Idle),
                },
            };
            Some(("Your room", sub, tone))
        }
        Session::Watching { view, .. } => {
            let tone = match view.phase {
                WatchPhase::Live { recovering: false } => SessionTone::Live,
                WatchPhase::Ended(_) => SessionTone::Off,
                _ => SessionTone::Pending,
            };
            Some((view.headline(), view.status().to_lowercase(), tone))
        }
    }
}

#[derive(Clone, Copy)]
enum SessionTone {
    Live,
    Idle,
    Pending,
    Off,
}

/// The session entry as a full-width row: a status dot, the session's name,
/// and a one-line state. Highlighted while the Room is shown.
fn session_row(
    ui: &mut egui::Ui,
    pal: &Palette,
    title: &str,
    sub: &str,
    tone: SessionTone,
    current: bool,
) -> egui::Response {
    let dot = match tone {
        SessionTone::Live => pal.green,
        SessionTone::Idle => pal.text_dim,
        SessionTone::Pending => pal.amber,
        SessionTone::Off => pal.text_faint,
    };
    let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 44.0), Sense::click());
    let (fill, border) = if current {
        (pal.accent_wash, pal.accent_dim.gamma_multiply(2.4))
    } else if resp.hovered() {
        (Color32::from_white_alpha(10), pal.border_strong)
    } else {
        (Color32::TRANSPARENT, pal.border)
    };
    ui.painter().rect(
        rect,
        CornerRadius::same(8),
        fill,
        Stroke::new(1.0_f32, border),
        egui::StrokeKind::Inside,
    );
    ui.painter()
        .circle_filled(rect.left_center() + vec2(14.0, 0.0), 3.5, dot);
    ui.painter().text(
        rect.left_top() + vec2(26.0, 8.0),
        egui::Align2::LEFT_TOP,
        title,
        egui::FontId::new(12.5, crate::theme::medium()),
        pal.text_bright,
    );
    ui.painter().text(
        rect.left_top() + vec2(26.0, 25.0),
        egui::Align2::LEFT_TOP,
        sub,
        egui::FontId::new(9.5, crate::theme::mono()),
        dot,
    );
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
}

enum Caption {
    Close,
    Size,
    Minimize,
}

fn caption_button(ui: &mut egui::Ui, pal: &Palette, button: Caption, label: &str) -> bool {
    let (rect, resp) = ui.allocate_exact_size(vec2(40.0, 32.0), Sense::click());
    let p = ui.painter();
    if resp.hovered() {
        p.rect_filled(
            rect,
            5,
            if matches!(button, Caption::Close) {
                pal.red.gamma_multiply(0.6)
            } else {
                pal.raised
            },
        );
    }
    let r = egui::Rect::from_center_size(rect.center(), Vec2::splat(10.0));
    let stroke = Stroke::new(1.2, pal.text);
    match button {
        Caption::Close => {
            p.line_segment([r.left_top(), r.right_bottom()], stroke);
            p.line_segment([r.left_bottom(), r.right_top()], stroke);
        }
        Caption::Size => {
            p.rect_stroke(r, 1, stroke, egui::StrokeKind::Middle);
        }
        Caption::Minimize => {
            p.hline(r.x_range(), r.center().y, stroke);
        }
    }
    resp.on_hover_text(label).clicked()
}

/// The full-width "Join by link" button under Create, matching the design's
/// sidebar. Neutral (transparent, bordered) so Create stays the primary action.
fn join_link_button(ui: &mut egui::Ui, pal: &Palette) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 32.0), Sense::click());
    let (fg, bg, border) = if resp.hovered() {
        (pal.text, Color32::from_white_alpha(10), pal.border_strong)
    } else {
        (pal.text_muted, Color32::TRANSPARENT, pal.border)
    };
    ui.painter().rect(
        rect,
        CornerRadius::same(8),
        bg,
        Stroke::new(1.0_f32, border),
        egui::StrokeKind::Inside,
    );
    let galley = ui.painter().layout_no_wrap(
        "Join by link".to_owned(),
        egui::FontId::new(12.0, crate::theme::medium()),
        fg,
    );
    ui.painter()
        .galley(rect.center() - galley.size() / 2.0, galley, fg);
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
}

fn search_button(ui: &mut egui::Ui, pal: &Palette) -> egui::Response {
    let label = format!("Search or run · {} K", crate::theme::mod_key());
    let galley = ui.painter().layout_no_wrap(
        label.clone(),
        egui::FontId::new(10.5, crate::theme::mono()),
        pal.text_dim,
    );
    let size = vec2(galley.size().x + 18.0, 23.0);
    let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
    let border = if resp.hovered() {
        pal.border_strong
    } else {
        pal.border
    };
    let fg = if resp.hovered() {
        pal.text
    } else {
        pal.text_dim
    };
    ui.painter().rect(
        rect,
        CornerRadius::same(6),
        pal.card,
        Stroke::new(1.0_f32, border),
        egui::StrokeKind::Inside,
    );
    let galley =
        ui.painter()
            .layout_no_wrap(label, egui::FontId::new(10.5, crate::theme::mono()), fg);
    ui.painter()
        .galley(rect.center() - galley.size() / 2.0, galley, fg);
    resp
}

pub fn sidebar(
    ui: &mut egui::Ui,
    pal: &Palette,
    state: &mut AppState,
    groups: &mut crate::groups::Groups,
) -> Option<crate::groups::Jump> {
    let mut jump = None;
    egui::Panel::left("communities")
        .exact_size(64.0)
        .resizable(false)
        .frame(Frame::NONE.fill(pal.window))
        .show(ui, |ui| {
            egui::ScrollArea::vertical()
                .id_salt("icons")
                .show(ui, |ui| {
                    ui.spacing_mut().item_spacing.y = 9.0;
                    ui.add_space(5.0);
                    let mut tile = |label: &str, active: bool, caption: Option<String>| {
                        let (row, r) = ui.allocate_exact_size(vec2(64., 44.), Sense::click());
                        let rect = egui::Rect::from_center_size(row.center(), Vec2::splat(44.));
                        if active || r.hovered() {
                            ui.painter().rect_filled(
                                egui::Rect::from_center_size(
                                    row.left_center(),
                                    vec2(8., if active { 29. } else { 14. }),
                                ),
                                4,
                                pal.accent,
                            );
                        }
                        if let Some(text) = caption {
                            ui.painter().rect_filled(
                                rect,
                                if active || r.hovered() { 13 } else { 22 },
                                if active {
                                    pal.accent
                                } else if r.hovered() {
                                    pal.accent_dim
                                } else {
                                    pal.raised
                                },
                            );
                            ui.painter().text(
                                rect.center(),
                                egui::Align2::CENTER_CENTER,
                                text,
                                egui::FontId::new(16., crate::theme::bold()),
                                pal.text_bright,
                            );
                        } else {
                            egui::Image::new(egui::include_image!("../assets/clarity-logo.svg"))
                                .paint_at(ui, rect);
                        }
                        r.on_hover_cursor(egui::CursorIcon::PointingHand)
                            .on_hover_text(label)
                            .clicked()
                    };
                    if tile(
                        "Clarity · Friends and rooms",
                        !state.on_screen(Screen::Groups),
                        None,
                    ) {
                        groups.directory();
                        state.go(Screen::Home);
                    }
                    let mut clicked = None;
                    for (id, name) in groups.icons() {
                        if tile(
                            name,
                            groups.selected_group(id),
                            Some(crate::ui::initials(name)),
                        ) {
                            clicked = Some(id.clone());
                        }
                    }
                    if let Some(id) = clicked {
                        state.go(Screen::Groups);
                        groups.open_group(id);
                    }
                    if tile(
                        "Join or create a group",
                        state.on_screen(Screen::Groups) && !groups.in_group(),
                        Some("+".into()),
                    ) {
                        groups.directory();
                        state.go(Screen::Groups);
                    }
                });
        });
    egui::Panel::left("sidebar")
        .exact_size(SIDEBAR_W)
        .resizable(false)
        .frame(Frame::NONE.fill(pal.panel))
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing = vec2(0.0, 0.0);

            // The identity footer, pinned to the bottom, is the entry to Settings.
            egui::Panel::bottom("sidebar-footer")
                .exact_size(60.0)
                .resizable(false)
                .frame(Frame::NONE.fill(pal.panel))
                .show(ui, |ui| identity_footer(ui, pal, state));

            if state.on_screen(Screen::Groups) && groups.in_group() {
                egui::CentralPanel::default()
                    .frame(Frame::NONE.fill(pal.panel).inner_margin(10))
                    .show(ui, |ui| {
                        egui::ScrollArea::vertical()
                            .id_salt("channels")
                            .show(ui, |ui| {
                                jump = groups.sidebar(ui, pal, &state.store.contacts);
                            });
                    });
                return;
            }
            // Create a room / join by link.
            egui::Panel::top("sidebar-actions")
                .resizable(false)
                .frame(Frame::NONE.fill(pal.panel).inner_margin(Margin {
                    left: 12,
                    right: 12,
                    top: 14,
                    bottom: 10,
                }))
                .show(ui, |ui| {
                    let invites = state
                        .presence_view
                        .requests
                        .iter()
                        .filter(|code| state.store.contacts.name_of(code).is_none())
                        .filter(|code| !state.store.settings.dismissed_requests.contains(code))
                        .count();
                    for (screen, label, icon) in [
                        (
                            Screen::Home,
                            "Home",
                            egui::include_image!("../assets/home.svg"),
                        ),
                        (
                            Screen::Groups,
                            "Groups & messages",
                            egui::include_image!("../assets/groups.svg"),
                        ),
                        (
                            Screen::Friends,
                            "Add a friend",
                            egui::include_image!("../assets/friend.svg"),
                        ),
                        (
                            Screen::Settings,
                            "Settings",
                            egui::include_image!("../assets/settings.svg"),
                        ),
                    ] {
                        let selected = state.on_screen(screen);
                        let (rect, response) = ui
                            .allocate_exact_size(vec2(ui.available_width(), 37.0), Sense::click());
                        if selected || response.hovered() {
                            ui.painter().rect_filled(
                                rect,
                                8,
                                if selected { pal.accent_dim } else { pal.raised },
                            );
                        }
                        let fg = if selected { pal.accent_text } else { pal.text };
                        egui::Image::new(icon).tint(fg).paint_at(
                            ui,
                            egui::Rect::from_center_size(
                                rect.left_center() + vec2(20.0, 0.0),
                                Vec2::splat(18.0),
                            ),
                        );
                        ui.painter().text(
                            rect.left_center() + vec2(40.0, 0.0),
                            egui::Align2::LEFT_CENTER,
                            label,
                            egui::FontId::new(14.0, crate::theme::medium()),
                            fg,
                        );
                        if screen == Screen::Friends && invites > 0 {
                            ui.painter().text(
                                rect.right_center() - vec2(14.0, 0.0),
                                egui::Align2::RIGHT_CENTER,
                                invites,
                                egui::FontId::proportional(14.0),
                                pal.accent,
                            );
                        }
                        if response
                            .on_hover_cursor(egui::CursorIcon::PointingHand)
                            .clicked()
                        {
                            state.go(screen);
                        }
                        ui.add_space(3.0);
                    }
                    ui.add_space(15.0);
                    if let Some((title, sub, tone)) = session_entry(state) {
                        let current = state.on_screen(Screen::Room);
                        if session_row(ui, pal, title, &sub, tone, current).clicked() {
                            state.go(Screen::Room);
                        }
                        ui.add_space(10.0);
                    }
                    if !state.on_screen(Screen::Groups) {
                        room_actions(ui, pal, state);
                    }
                });

            // Live now + friends, scrolling in the middle.
            egui::CentralPanel::default()
                .frame(Frame::NONE.fill(pal.panel))
                .show(ui, |ui| {
                    egui::ScrollArea::vertical()
                        .auto_shrink([false, false])
                        .show(ui, |ui| {
                            Frame::NONE
                                .inner_margin(Margin::symmetric(8, 6))
                                .show(ui, |ui| {
                                    ui.spacing_mut().item_spacing = vec2(0.0, 6.0);
                                    if state.on_screen(Screen::Groups) {
                                        jump = groups.sidebar(ui, pal, &state.store.contacts);
                                        ui.add_space(12.0);
                                        ui.separator();
                                        room_actions(ui, pal, state);
                                        ui.add_space(10.0);
                                    }
                                    live_now(ui, pal, state);
                                    ui.add_space(4.0);
                                    friends_list(ui, pal, state);
                                });
                        });
                });
        });
    jump
}

fn room_actions(ui: &mut egui::Ui, pal: &Palette, state: &mut AppState) {
    if start_room_button(ui, pal).clicked() {
        state.open_create();
    }
    ui.add_space(6.0);
    if join_link_button(ui, pal).clicked() {
        state.open_join();
    }
}

/// The bottom-of-sidebar identity card: this device's name and friend code, a
/// full-width button into Settings.
fn identity_footer(ui: &mut egui::Ui, pal: &Palette, state: &mut AppState) {
    let area = ui.max_rect();
    // Hover background and the top hairline, painted before the content.
    if ui.rect_contains_pointer(area) {
        ui.painter()
            .rect_filled(area, CornerRadius::ZERO, Color32::from_white_alpha(8));
    }
    ui.painter().hline(
        area.x_range(),
        area.top(),
        Stroke::new(1.0_f32, pal.border_soft),
    );

    if let Some(identity) = &state.store.identity {
        let name = identity.display_name().to_owned();
        let code = identity.friend_code();
        Frame::NONE
            .inner_margin(Margin::symmetric(14, 11))
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    avatar(
                        ui,
                        26.0,
                        &crate::ui::initials(&name),
                        pal.accent.gamma_multiply(0.55),
                        pal.accent_text,
                    );
                    ui.add_space(9.0);
                    ui.vertical(|ui| {
                        ui.spacing_mut().item_spacing = vec2(0.0, 2.0);
                        ui.add(egui::Label::new(strong(&name, 13.0, pal.text_bright)).truncate());
                        ui.label(mono_text(&code, 9.5, pal.text_dim));
                    });
                });
            });
    }

    if ui
        .interact(area, ui.id().with("identity-footer"), Sense::click())
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .clicked()
    {
        state.go(Screen::Settings);
    }
}

fn live_now(ui: &mut egui::Ui, pal: &Palette, state: &mut AppState) {
    let count = state.presence_view.live().count();
    if count == 0 {
        return;
    }
    let badge = count.to_string();
    Frame::NONE
        .inner_margin(Margin::symmetric(8, 2))
        .show(ui, |ui| section_label(ui, pal, "Open rooms", Some(&badge)));
    ui.add_space(4.0);

    let mut join = None;
    for (name, room) in state.hosted_rooms() {
        // "Here" counts everyone in the room including the presenter, the
        // same convention as the web sidebar and room panel headers
        // (`viewer_count` itself excludes the presenter).
        let here = room.viewer_count.saturating_add(1);
        // The design distinguishes a live share from a room sitting open idle.
        let (dot, label) = match room.sharing_state {
            clarity_protocol::SharingState::Live => (pal.green, format!("sharing · {here} here")),
            clarity_protocol::SharingState::Paused => (pal.amber, format!("paused · {here} here")),
            clarity_protocol::SharingState::Idle => {
                (pal.text_dim, format!("idle room · {here} here"))
            }
        };
        crate::ui::card(
            ui,
            pal.accent_wash,
            pal.accent_dim.gamma_multiply(2.4),
            Margin::same(9),
            |ui| {
                ui.set_min_width(ui.available_width());
                ui.horizontal(|ui| {
                    avatar(
                        ui,
                        26.0,
                        &crate::ui::initials(name),
                        pal.accent.gamma_multiply(0.55),
                        pal.accent_text,
                    );
                    ui.add_space(9.0);
                    ui.vertical(|ui| {
                        ui.spacing_mut().item_spacing = vec2(0.0, 2.0);
                        ui.add(egui::Label::new(strong(name, 13.0, pal.text_bright)).truncate());
                        ui.horizontal(|ui| {
                            status_dot(ui, 5.0, dot);
                            ui.add_space(3.0);
                            ui.label(mono_text(label, 9.5, dot));
                        });
                    });
                });
                ui.add_space(9.0);
                if crate::ui::neutral_button(ui, pal, "Join", 28.0)
                    .on_hover_cursor(egui::CursorIcon::PointingHand)
                    .clicked()
                {
                    join = Some(room.viewer_url.clone());
                }
            },
        );
        ui.add_space(6.0);
    }
    if let Some(url) = join {
        state.join_room(url);
    }
}

fn friends_list(ui: &mut egui::Ui, pal: &Palette, state: &mut AppState) {
    ui.add_space(4.0);
    let count = state.store.contacts.len();
    let badge = (count > 0).then(|| count.to_string());
    Frame::NONE
        .inner_margin(Margin::symmetric(8, 2))
        .show(ui, |ui| section_label(ui, pal, "Friends", badge.as_deref()));
    ui.add_space(2.0);

    if count == 0 {
        Frame::NONE
            .inner_margin(Margin::symmetric(9, 6))
            .show(ui, |ui| {
                ui.label(text(
                    "Use Add a friend to exchange codes.",
                    11.0,
                    pal.text_dim,
                ));
            });
    } else {
        let pins = &mut state.store.settings.favorites;
        let mut rows: Vec<_> = state.store.contacts.iter().collect();
        rows.sort_by_key(|contact| !pins.contains(&contact.code));
        for contact in rows {
            let presence = state.presence_view.friends.get(&contact.code);
            let pinned = state.store.settings.favorites.contains(&contact.code);
            let clicked = ui
                .push_id(&contact.code, |ui| {
                    friend_row(
                        ui,
                        pal,
                        &contact.name,
                        contact.pending,
                        presence.is_some_and(|friend| friend.online),
                        presence.and_then(|friend| friend.last_seen_seconds_ago),
                        pinned,
                    )
                })
                .inner;
            if clicked {
                if pinned {
                    state
                        .store
                        .settings
                        .favorites
                        .retain(|code| code != &contact.code);
                } else {
                    state.store.settings.favorites.push(contact.code.clone());
                }
                let _ = state.store.persist_settings();
            }
        }
    }

    ui.add_space(10.0);
}

fn friend_row(
    ui: &mut egui::Ui,
    pal: &Palette,
    name: &str,
    pending: bool,
    online: bool,
    last_seen: Option<u64>,
    pinned: bool,
) -> bool {
    let mut toggle = false;
    // Offline friends dim, per the design's faded rows with a "2d" label.
    let name_color = if online || pending {
        pal.text
    } else {
        pal.text_muted
    };
    Frame::NONE
        .inner_margin(Margin::symmetric(9, 7))
        .corner_radius(CornerRadius::same(7))
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                avatar(ui, 24.0, &crate::ui::initials(name), pal.raised, name_color);
                ui.add_space(9.0);
                let label = ui.label(strong(name, 12.5, name_color));
                if !pending {
                    label.on_hover_text("Right-click to copy a share request").context_menu(|ui| {
                        if ui.button("Copy share request").clicked() {
                            ui.ctx().copy_text(format!("Hey {name}, could you share your screen with me in Clarity? Paste the invite here when you're ready."));
                            ui.close();
                        }
                    });
                }
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if !pending {
                        toggle = ui
                            .add(egui::Button::new(if pinned { "★" } else { "☆" }).frame(false))
                            .on_hover_text(if pinned { "Unpin friend" } else { "Pin friend" })
                            .clicked();
                    }
                    if pending {
                        ui.label(mono_text("pending", 9.5, pal.amber));
                    } else if online {
                        status_dot(ui, 6.0, pal.green);
                    } else if let Some(seconds) = last_seen {
                        ui.label(mono_text(
                            clarity_core::ago_compact(seconds),
                            9.5,
                            pal.text_faint,
                        ));
                    } else {
                        status_dot(ui, 6.0, pal.text_faint);
                    }
                });
            });
        });
    toggle
}

fn start_room_button(ui: &mut egui::Ui, pal: &Palette) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 38.0), Sense::click());
    let bg = if resp.hovered() {
        crate::ui::lighten(pal.accent, 0.08)
    } else {
        pal.accent
    };
    ui.painter().rect_filled(rect, 8, bg);
    ui.painter().text(
        rect.center(),
        egui::Align2::CENTER_CENTER,
        "Create room",
        egui::FontId::new(14.0, crate::theme::medium()),
        pal.on_accent,
    );
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
        .on_hover_text(format!("{} N", crate::theme::mod_key()))
}
