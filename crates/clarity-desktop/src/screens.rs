//! Screen bodies rendered into the central area: Home, Friends, Settings, and
//! Onboarding, plus the command palette and the create-room modal overlays.

use eframe::egui::{
    self, Align, Color32, CornerRadius, Frame, Layout, Margin, Rect, Sense, Stroke, vec2,
};

use crate::state::{AppState, Attempt, Mode, Overlay, PresenceLinkState, Screen, Session, Tone};
use crate::theme::Palette;
use crate::ui::{
    accent_button, avatar, card, chevron_down, field_label, heading, mono_text, section_label,
    strong, switch_row, text,
};

const PAGE_WIDTH: f32 = 940.0;

pub fn home(ui: &mut egui::Ui, pal: &Palette, state: &mut AppState) {
    scrolled_page(ui, pal, |ui| {
        constrained(ui, PAGE_WIDTH, |ui| {
            let name = state
                .store
                .identity
                .as_ref()
                .map(|i| i.display_name())
                .unwrap_or_default();
            ui.add(
                egui::Label::new(heading(format!("Hi, {name}"), 30.0, pal.text_bright)).truncate(),
            );
            ui.add_space(14.0);
            card(ui, pal.card, pal.border, Margin::same(0), |ui| {
                let (rect, _) =
                    ui.allocate_exact_size(vec2(ui.available_width(), 172.0), Sense::hover());
                let mut content = rect.shrink(24.0);
                if rect.width() >= 680.0 {
                    coast(ui, rect);
                    content.max.x = rect.right() - 300.0;
                }
                ui.scope_builder(egui::UiBuilder::new().max_rect(content), |ui| {
                    ui.label(heading("Connect with friends", 22.0, pal.text_bright));
                    ui.label(text(
                        "Join a group for chat and voice, or add a friend with their code.",
                        14.0,
                        pal.text_muted,
                    ));
                    ui.add_space(10.0);
                    ui.horizontal(|ui| {
                        if accent_button(ui, pal, "Join a group", 38.0).clicked() {
                            state.go(Screen::Groups);
                        }
                        if crate::ui::neutral_button(ui, pal, "Add a friend", 38.0).clicked() {
                            state.go(Screen::Friends);
                        }
                    });
                });
            });
            ui.add_space(18.0);
            incoming_invites(ui, pal, state);
            ui.label(heading("Screen sharing", 20.0, pal.text_bright));
            ui.add_space(5.0);
            let mut join = None;
            if state.hosted_rooms().next().is_none() {
                card(ui, pal.card_alt, pal.border, Margin::same(20), |ui| {
                    ui.set_min_width(ui.available_width());
                    ui.label(strong("Friends’ rooms appear here", 16.0, pal.text_bright));
                    ui.label(text("Choose Create room to share your screen, or Join by link if someone sent you a room link.", 14.0, pal.text_muted));
                });
            }
            for (name, room) in state.hosted_rooms() {
                use clarity_protocol::SharingState;
                let (label, color) = match room.sharing_state {
                    SharingState::Live => ("Sharing now", pal.green),
                    SharingState::Paused => ("Sharing paused", pal.amber),
                    SharingState::Idle => ("Room open", pal.text_muted),
                };
                card(ui, pal.card, pal.border, Margin::same(18), |ui| {
                    ui.horizontal(|ui| {
                        avatar(
                            ui,
                            44.0,
                            &crate::ui::initials(name),
                            pal.accent_dim,
                            pal.accent_text,
                        );
                        ui.add_space(6.0);
                        ui.allocate_ui_with_layout(
                            vec2(ui.available_width() - 120.0, 44.0),
                            Layout::top_down(Align::Min),
                            |ui| {
                                ui.spacing_mut().item_spacing.y = 3.0;
                                ui.add(
                                    egui::Label::new(strong(name, 16.0, pal.text_bright))
                                        .truncate(),
                                );
                                ui.label(text(
                                    format!(
                                        "{label}  ·  {} here",
                                        room.viewer_count.saturating_add(1)
                                    ),
                                    13.0,
                                    color,
                                ));
                            },
                        );
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if accent_button(ui, pal, "Join room", 36.0).clicked() {
                                join = Some(room.viewer_url.clone());
                            }
                        });
                    });
                });
            }
            if let Some(url) = join {
                state.join_room(url);
            }
            if !state.presence_view.link.connected() {
                ui.add_space(12.0);
                connection_banner(ui, pal, state.presence_view.link);
            }
        })
    });
}

fn coast(ui: &egui::Ui, rect: Rect) {
    let art = Rect::from_min_size(rect.right_bottom() - vec2(360.0, 172.0), vec2(360.0, 172.0));
    egui::Image::new(egui::include_image!("../assets/coast.svg"))
        .corner_radius(egui::CornerRadius {
            se: 11,
            ..Default::default()
        })
        .paint_at(ui, art);
}

/// The dimmed full-window scrim behind a modal; clicking it closes the
/// overlay.
fn scrim(ctx: &egui::Context, id: &str, state: &mut AppState) {
    // The full window (viewport minus any notches), so the scrim dims
    // everything behind the modal.
    let screen = ctx.content_rect();
    egui::Area::new(egui::Id::new(id))
        .fixed_pos(screen.left_top())
        .order(egui::Order::Middle)
        .show(ctx, |ui| {
            let scrim = ui.allocate_rect(screen, Sense::click());
            ui.painter().rect_filled(
                screen,
                CornerRadius::same(12),
                Color32::from_black_alpha(150),
            );
            if scrim.clicked() {
                state.close_overlay();
            }
        });
}

/// The create-room modal — the design's create flow, floating over the
/// current screen. Opened from the sidebar, ⌘N, or the palette; picks the
/// capture profile and opens a room. Dismissed by the scrim, the close
/// button, or Escape.
pub fn create_room_modal(ctx: &egui::Context, pal: &Palette, state: &mut AppState) {
    let Overlay::Create { error } = &state.overlay else {
        return;
    };
    let error = error.clone();
    // Opening a room leaves the one being watched; say so before it happens.
    let watching = state.session.watching().is_some_and(|view| !view.ended());
    scrim(ctx, "create-scrim", state);

    egui::Window::new("create-room")
        .title_bar(false)
        .order(egui::Order::Foreground)
        .resizable(false)
        .fixed_size(vec2(460.0, 0.0))
        .anchor(egui::Align2::CENTER_TOP, vec2(0.0, 96.0))
        .frame(
            Frame::NONE
                .fill(pal.card)
                .stroke(Stroke::new(1.0_f32, pal.border_strong))
                .corner_radius(CornerRadius::same(14))
                .inner_margin(Margin::same(22)),
        )
        .show(ctx, |ui| {
            ui.spacing_mut().item_spacing = vec2(0.0, 14.0);
            ui.horizontal(|ui| {
                ui.label(heading("Create room", 20.0, pal.text_bright));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if modal_close(ui, pal).clicked() {
                        state.close_overlay();
                    }
                });
            });

            field_label(ui, pal, "Who can join");
            let access_labels: Vec<&str> = crate::state::RoomAccess::ALL
                .iter()
                .map(|a| a.label())
                .collect();
            let access_idx = crate::state::RoomAccess::ALL
                .iter()
                .position(|a| *a == state.new_room_access)
                .unwrap_or(0);
            if let Some(i) = dropdown(ui, pal, "create-access", &access_labels, access_idx) {
                state.new_room_access = crate::state::RoomAccess::ALL[i];
            }

            field_label(ui, pal, "Capture profile");
            ui.horizontal(|ui| {
                let w = (ui.available_width() - 8.0) / 2.0;
                profile_button(
                    ui,
                    pal,
                    w,
                    "Text",
                    "Sharp at 30 fps",
                    !state.new_room_motion,
                    || {
                        state.new_room_motion = false;
                    },
                );
                ui.add_space(8.0);
                profile_button(
                    ui,
                    pal,
                    w,
                    "Motion",
                    "Smooth at 60 fps",
                    state.new_room_motion,
                    || {
                        state.new_room_motion = true;
                    },
                );
            });

            #[cfg(windows)]
            {
                use crate::presenter::AudioScope;
                let previous = state.room_audio.clone();
                let label = match &state.room_audio {
                    AudioScope::Off => "Video only".to_owned(),
                    AudioScope::Unsupported => "Video only (app audio unavailable)".into(),
                    AudioScope::Filtered => "Apps except Discord".into(),
                    AudioScope::All => "All system audio, including calls".into(),
                    AudioScope::Application(name) => format!("{name} and child processes"),
                };
                field_label(ui, pal, "Room audio");
                egui::ComboBox::from_id_salt("room-audio")
                    .width(ui.available_width())
                    .selected_text(label)
                    .show_ui(ui, |ui| {
                        ui.selectable_value(&mut state.room_audio, AudioScope::Off, "Video only");
                        if clarity_client::supports_process_loopback() {
                            ui.selectable_value(
                                &mut state.room_audio,
                                AudioScope::Filtered,
                                "Apps except Discord",
                            );
                            for name in &state.audio_choices {
                                ui.selectable_value(
                                    &mut state.room_audio,
                                    AudioScope::Application(name.clone()),
                                    format!("{name} and child processes"),
                                );
                            }
                        }
                        ui.selectable_value(
                            &mut state.room_audio,
                            AudioScope::All,
                            "All system audio, including calls",
                        );
                    });
                if previous != state.room_audio {
                    state.sound_check = Default::default();
                }
                state.sound_check.ui(ui, &state.room_audio);
            }
            field_label(ui, pal, "Room expires in");
            let expiry_labels: Vec<&str> = crate::state::RoomExpiry::ALL
                .iter()
                .map(|e| e.label())
                .collect();
            let expiry_idx = crate::state::RoomExpiry::ALL
                .iter()
                .position(|e| *e == state.new_room_expiry)
                .unwrap_or(0);
            if let Some(i) = dropdown(ui, pal, "create-expiry", &expiry_labels, expiry_idx) {
                state.new_room_expiry = crate::state::RoomExpiry::ALL[i];
            }

            if let Some(error) = &error {
                ui.label(text(error, 11.5, pal.red));
            } else if watching {
                ui.label(text(
                    "Opening a room leaves the room you're watching.",
                    11.5,
                    pal.text_dim,
                ));
            }

            ui.add_space(2.0);
            if accent_button(ui, pal, "Create room", 44.0)
                .on_hover_cursor(egui::CursorIcon::PointingHand)
                .clicked()
            {
                try_open_room(state);
            }
        });
}

/// Validates the create form and opens an idle room. Sharing starts later,
/// from inside the room. A friends-only room needs at least one confirmed
/// contact to build the allowlist from.
fn try_open_room(state: &mut AppState) {
    if state.new_room_access == crate::state::RoomAccess::FriendsOnly
        && state.store.contacts.active().next().is_none()
    {
        state.set_overlay(Overlay::Create {
            error: Some(
                "No confirmed friends to allow yet. Add a friend first, or pick another access rule."
                    .to_owned(),
            ),
        });
        return;
    }
    // Apply the chosen profile so the capture matches the modal.
    state.store.settings.capture_profile = if state.new_room_motion {
        clarity_identity::CaptureProfile::Motion
    } else {
        clarity_identity::CaptureProfile::Text
    };
    let _ = state.store.persist_settings();
    state.open_room();
}

/// The join-by-link modal: paste a room link and join it. Validates the link
/// before navigating, so a bad paste shows an inline error instead of dropping
/// into a failing session. Opened from the sidebar; dismissed by the scrim, the
/// close button, or Escape.
pub fn join_room_modal(ctx: &egui::Context, pal: &Palette, state: &mut AppState) {
    if !matches!(state.overlay, Overlay::Join { .. }) {
        return;
    }
    // Joining leaves the room being watched; say so before it happens.
    let watching = state.session.watching().is_some_and(|view| !view.ended());
    scrim(ctx, "join-scrim", state);

    let mut close = false;
    let mut submit = false;
    egui::Window::new("join-room")
        .title_bar(false)
        .order(egui::Order::Foreground)
        .resizable(false)
        .fixed_size(vec2(460.0, 0.0))
        .anchor(egui::Align2::CENTER_TOP, vec2(0.0, 96.0))
        .frame(
            Frame::NONE
                .fill(pal.card)
                .stroke(Stroke::new(1.0_f32, pal.border_strong))
                .corner_radius(CornerRadius::same(14))
                .inner_margin(Margin::same(22)),
        )
        .show(ctx, |ui| {
            let Overlay::Join { draft, error } = &mut state.overlay else {
                return;
            };
            ui.spacing_mut().item_spacing = vec2(0.0, 14.0);
            ui.horizontal(|ui| {
                ui.label(heading("Join by link", 20.0, pal.text_bright));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    close = modal_close(ui, pal).clicked();
                });
            });

            field_label(ui, pal, "Room link");
            let entered = crate::ui::text_field(
                ui,
                pal,
                draft,
                "https://clarity.example/r/…#key",
                44.0,
                13.0,
                true,
            )
            .lost_focus()
                && ui.input(|i| i.key_pressed(egui::Key::Enter));

            if let Some(error) = error {
                ui.label(text(error.as_str(), 11.5, pal.red));
            } else if watching {
                ui.label(text(
                    "Joining leaves the room you're watching.",
                    11.5,
                    pal.text_dim,
                ));
            } else {
                ui.label(text(
                    "Paste the link a friend shared. It opens their live room.",
                    11.5,
                    pal.text_dim,
                ));
            }

            let clicked = accent_button(ui, pal, "Join room", 44.0)
                .on_hover_cursor(egui::CursorIcon::PointingHand)
                .clicked();
            submit = clicked || entered;
        });
    if close {
        state.close_overlay();
    } else if submit {
        try_join(state);
    }
}

/// Validates the join draft and either joins the room or records an error.
fn try_join(state: &mut AppState) {
    let Overlay::Join { draft, error } = &mut state.overlay else {
        return;
    };
    let link = draft.trim().to_owned();
    if link.is_empty() {
        *error = Some("Paste a room link to join.".to_owned());
        return;
    }
    match clarity_client::invite::parse_invitation(&link) {
        Ok(_) => state.join_room(link),
        Err(_) => {
            *error = Some("That doesn't look like a Clarity room link.".to_owned());
        }
    }
}

/// Explains why a new room can't be opened or joined while one is hosted,
/// and offers the way back to it. Nothing is closed or left from here: the
/// user closes their room deliberately, from the room.
pub fn busy_modal(ctx: &egui::Context, pal: &Palette, state: &mut AppState) {
    let Overlay::Busy(attempt) = state.overlay else {
        return;
    };
    scrim(ctx, "busy-scrim", state);
    let body = match attempt {
        Attempt::Join => {
            "Close your room before joining another, so your viewers aren't left without a presenter."
        }
        Attempt::Create => {
            "You can host one room at a time. Close your room before opening a new one."
        }
    };
    let mut back = false;
    let mut dismiss = false;
    egui::Window::new("busy")
        .title_bar(false)
        .order(egui::Order::Foreground)
        .resizable(false)
        .fixed_size(vec2(420.0, 0.0))
        .anchor(egui::Align2::CENTER_TOP, vec2(0.0, 120.0))
        .frame(
            Frame::NONE
                .fill(pal.card)
                .stroke(Stroke::new(1.0_f32, pal.border_strong))
                .corner_radius(CornerRadius::same(14))
                .inner_margin(Margin::same(22)),
        )
        .show(ctx, |ui| {
            ui.spacing_mut().item_spacing = vec2(0.0, 12.0);
            ui.horizontal(|ui| {
                ui.label(heading("Already hosting", 20.0, pal.text_bright));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    dismiss = modal_close(ui, pal).clicked();
                });
            });
            ui.label(strong("You're hosting a room", 16.0, pal.text_bright));
            ui.label(text(body, 12.5, pal.text_muted));
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 8.0;
                let go = accent_button(ui, pal, "Go to your room", 38.0)
                    .on_hover_cursor(egui::CursorIcon::PointingHand);
                // Focus the safe action, so Enter returns to the room.
                if !ui.memory(|m| m.focused().is_some()) {
                    go.request_focus();
                }
                back = go.clicked();
                dismiss |= crate::ui::neutral_button(ui, pal, "Not now", 38.0)
                    .on_hover_cursor(egui::CursorIcon::PointingHand)
                    .clicked();
            });
        });
    if back {
        state.go(Screen::Room);
    } else if dismiss {
        state.close_overlay();
    }
}

/// A small "×" close button for a modal's header.
pub(crate) fn modal_close(ui: &mut egui::Ui, pal: &Palette) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(egui::Vec2::splat(24.0), Sense::click());
    if resp.hovered() {
        ui.painter()
            .rect_filled(rect, CornerRadius::same(6), Color32::from_white_alpha(14));
    }
    let c = rect.center();
    let color = if resp.hovered() {
        pal.text_bright
    } else {
        pal.text_dim
    };
    for d in [vec2(-4.0, -4.0), vec2(-4.0, 4.0)] {
        ui.painter()
            .line_segment([c + d, c - d], Stroke::new(1.4_f32, color));
    }
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
}

fn faux_select(ui: &mut egui::Ui, pal: &Palette, value: &str) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 40.0), Sense::click());
    let border = if resp.hovered() {
        pal.border_strong
    } else {
        pal.border
    };
    ui.painter().rect(
        rect,
        CornerRadius::same(8),
        pal.window,
        Stroke::new(1.0_f32, border),
        egui::StrokeKind::Inside,
    );
    ui.painter().text(
        rect.left_center() + vec2(11.0, 0.0),
        egui::Align2::LEFT_CENTER,
        value,
        egui::FontId::new(13.0, egui::FontFamily::Proportional),
        pal.text_bright,
    );
    chevron_down(
        ui.painter(),
        rect.right_center() - vec2(14.0, 0.0),
        pal.text_dim,
    );
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// A real dropdown: the select field opens a popup list of `options` on click.
/// Returns the newly chosen index on the frame the selection changes. `id` must
/// be stable across frames so the open/closed state persists.
fn dropdown(
    ui: &mut egui::Ui,
    pal: &Palette,
    id: &str,
    options: &[&str],
    selected: usize,
) -> Option<usize> {
    let current = options.get(selected).copied().unwrap_or("");
    let field = faux_select(ui, pal, current);
    let mut chosen = None;
    egui::Popup::from_toggle_button_response(&field)
        .id(egui::Id::new(id))
        .width(field.rect.width())
        .gap(4.0)
        .frame(
            Frame::NONE
                .fill(pal.card)
                .stroke(Stroke::new(1.0_f32, pal.border_strong))
                .corner_radius(CornerRadius::same(9))
                .inner_margin(Margin::same(5)),
        )
        .show(|ui| {
            ui.spacing_mut().item_spacing.y = 2.0;
            for (i, option) in options.iter().enumerate() {
                if dropdown_item(ui, pal, option, i == selected).clicked() {
                    chosen = Some(i);
                }
            }
        });
    chosen
}

/// One row in a dropdown popup: hover highlight, accent fill when selected.
fn dropdown_item(ui: &mut egui::Ui, pal: &Palette, label: &str, selected: bool) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 34.0), Sense::click());
    let bg = if selected {
        pal.accent_dim
    } else if resp.hovered() {
        Color32::from_white_alpha(12)
    } else {
        Color32::TRANSPARENT
    };
    ui.painter().rect_filled(rect, CornerRadius::same(7), bg);
    ui.painter().text(
        rect.left_center() + vec2(11.0, 0.0),
        egui::Align2::LEFT_CENTER,
        label,
        egui::FontId::new(13.0, egui::FontFamily::Proportional),
        if selected { pal.text_bright } else { pal.text },
    );
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// A field label above a dropdown; returns the newly chosen index on change.
fn labeled_dropdown(
    ui: &mut egui::Ui,
    pal: &Palette,
    label: &str,
    id: &str,
    options: &[&str],
    selected: usize,
) -> Option<usize> {
    let mut next = selected;
    crate::ui::settings_select(ui, pal, id, label, options[selected], |ui| {
        for (i, option) in options.iter().enumerate() {
            ui.selectable_value(&mut next, i, *option);
        }
    });
    (next != selected).then_some(next)
}

fn profile_button(
    ui: &mut egui::Ui,
    pal: &Palette,
    w: f32,
    title: &str,
    sub: &str,
    selected: bool,
    mut on_click: impl FnMut(),
) {
    let (rect, resp) = ui.allocate_exact_size(vec2(w, 58.0), Sense::click());
    let (fill, border) = if selected {
        (
            pal.accent_dim.gamma_multiply(0.75),
            pal.accent.gamma_multiply(0.55),
        )
    } else {
        (
            Color32::TRANSPARENT,
            if resp.hovered() {
                pal.border_strong
            } else {
                pal.border
            },
        )
    };
    ui.painter().rect(
        rect,
        CornerRadius::same(9),
        fill,
        Stroke::new(1.0_f32, border),
        egui::StrokeKind::Inside,
    );
    let title_c = if selected { pal.text_bright } else { pal.text };
    ui.painter().text(
        rect.left_top() + vec2(12.0, 11.0),
        egui::Align2::LEFT_TOP,
        title,
        egui::FontId::new(12.5, egui::FontFamily::Proportional),
        title_c,
    );
    ui.painter().text(
        rect.left_top() + vec2(12.0, 30.0),
        egui::Align2::LEFT_TOP,
        sub,
        egui::FontId::new(11.0, egui::FontFamily::Proportional),
        pal.text_muted,
    );
    if resp.clicked() {
        on_click();
    }
}

/// What clicking a palette row does.
#[derive(Clone)]
enum PaletteAction {
    Create,
    JoinByLink,
    Go(Screen),
    /// Join a room by its viewer URL.
    Join(String),
}

/// One palette row: its label (the filter target), a right-aligned mono hint,
/// and its action.
struct PaletteEntry {
    label: String,
    hint: String,
    action: PaletteAction,
}

/// True when `label` matches the palette query: case-insensitive substring, or
/// the query's characters appearing in order (a cheap fuzzy match).
fn palette_match(query: &str, label: &str) -> bool {
    let query = query.trim().to_lowercase();
    if query.is_empty() {
        return true;
    }
    let label = label.to_lowercase();
    if label.contains(&query) {
        return true;
    }
    let mut chars = label.chars();
    'query: for wanted in query.chars().filter(|c| !c.is_whitespace()) {
        for candidate in chars.by_ref() {
            if candidate == wanted {
                continue 'query;
            }
        }
        return false;
    }
    true
}

/// The palette's candidate rows: the fixed actions, every room friends are
/// hosting right now, and the contact list. Owned strings so rendering can
/// mutate `state` afterwards.
fn palette_entries(state: &AppState) -> [(&'static str, Vec<PaletteEntry>); 3] {
    let modifier = crate::theme::mod_key();
    // A running session is one keystroke away from anywhere.
    let back = match &state.session {
        Session::None => None,
        Session::Hosting { .. } => Some("Go to your room"),
        Session::Watching { .. } => Some("Go to the room you're watching"),
    };
    let mut actions: Vec<PaletteEntry> = back
        .map(|label| PaletteEntry {
            label: label.to_owned(),
            hint: String::new(),
            action: PaletteAction::Go(Screen::Room),
        })
        .into_iter()
        .collect();
    actions.extend([
        PaletteEntry {
            label: "Create a room".to_owned(),
            hint: format!("{modifier} N"),
            action: PaletteAction::Create,
        },
        PaletteEntry {
            label: "Join a room by link".to_owned(),
            hint: String::new(),
            action: PaletteAction::JoinByLink,
        },
        PaletteEntry {
            label: "Add a friend".to_owned(),
            hint: format!("{modifier} Shift A"),
            action: PaletteAction::Go(Screen::Friends),
        },
        PaletteEntry {
            label: "Open groups".to_owned(),
            hint: String::new(),
            action: PaletteAction::Go(Screen::Groups),
        },
        PaletteEntry {
            label: "Open settings".to_owned(),
            hint: format!("{modifier} ,"),
            action: PaletteAction::Go(Screen::Settings),
        },
    ]);
    let rooms: Vec<PaletteEntry> = state
        .hosted_rooms()
        .map(|(name, room)| PaletteEntry {
            label: format!("Join {name}'s room"),
            hint: match room.sharing_state {
                clarity_protocol::SharingState::Live => "live",
                clarity_protocol::SharingState::Paused => "paused",
                clarity_protocol::SharingState::Idle => "idle",
            }
            .to_owned(),
            action: PaletteAction::Join(room.viewer_url.clone()),
        })
        .collect();
    let friends: Vec<PaletteEntry> = state
        .store
        .contacts
        .iter()
        .map(|contact| {
            let presence = state.presence_view.friends.get(&contact.code);
            let hint = if contact.pending {
                "pending".to_owned()
            } else if presence.is_some_and(|friend| friend.online) {
                "online".to_owned()
            } else if let Some(seconds) = presence.and_then(|f| f.last_seen_seconds_ago) {
                clarity_core::ago_compact(seconds)
            } else {
                "friend".to_owned()
            };
            // A friend hosting a room jumps straight into it; anyone else
            // lands on the Friends screen.
            let action = presence
                .and_then(|friend| friend.hosting.as_ref())
                .map(|room| PaletteAction::Join(room.viewer_url.clone()))
                .unwrap_or(PaletteAction::Go(Screen::Friends));
            PaletteEntry {
                label: contact.name.clone(),
                hint,
                action,
            }
        })
        .collect();
    [
        ("Actions", actions),
        ("Open rooms", rooms),
        ("Friends", friends),
    ]
}

pub fn command_palette(ctx: &egui::Context, pal: &Palette, state: &mut AppState) {
    if !matches!(state.overlay, Overlay::Palette { .. }) {
        return;
    }
    scrim(ctx, "palette-scrim", state);

    let groups = palette_entries(state);
    let mut chosen: Option<PaletteAction> = None;
    egui::Window::new("palette")
        .title_bar(false)
        .order(egui::Order::Foreground)
        .resizable(false)
        .fixed_size(vec2(520.0, 0.0))
        .anchor(egui::Align2::CENTER_TOP, vec2(0.0, 120.0))
        .frame(
            Frame::NONE
                .fill(pal.card)
                .stroke(Stroke::new(1.0_f32, pal.border_strong))
                .corner_radius(CornerRadius::same(12))
                .inner_margin(Margin::same(10)),
        )
        .show(ctx, |ui| {
            let Overlay::Palette { query } = &mut state.overlay else {
                return;
            };
            let edit = egui::TextEdit::singleline(query)
                .hint_text("Jump to a friend, room, or setting…")
                .desired_width(f32::INFINITY)
                .margin(Margin::symmetric(12, 10))
                .font(egui::FontId::new(14.0, egui::FontFamily::Proportional));
            ui.add(edit).request_focus();
            let query = query.clone();
            let mut any = false;
            for (title, entries) in &groups {
                let visible: Vec<&PaletteEntry> = entries
                    .iter()
                    .filter(|entry| palette_match(&query, &entry.label))
                    .collect();
                if visible.is_empty() {
                    continue;
                }
                any = true;
                ui.add_space(8.0);
                section_label(ui, pal, title, None);
                ui.add_space(4.0);
                for entry in visible {
                    if palette_row(ui, pal, &entry.label, &entry.hint).clicked() {
                        chosen = Some(entry.action.clone());
                    }
                }
            }
            if !any {
                ui.add_space(8.0);
                Frame::NONE
                    .inner_margin(Margin::symmetric(12, 8))
                    .show(ui, |ui| {
                        ui.label(text("Nothing matches.", 12.5, pal.text_dim));
                    });
            }
        });
    if let Some(action) = chosen {
        match action {
            PaletteAction::Create => state.open_create(),
            PaletteAction::JoinByLink => state.open_join(),
            PaletteAction::Go(screen) => state.go(screen),
            PaletteAction::Join(url) => state.join_room(url),
        }
    }
}

fn palette_row(ui: &mut egui::Ui, pal: &Palette, label: &str, hint: &str) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 40.0), Sense::click());
    if resp.hovered() {
        ui.painter()
            .rect_filled(rect, CornerRadius::same(8), Color32::from_white_alpha(12));
    }
    ui.painter().text(
        rect.left_center() + vec2(10.0, 0.0),
        egui::Align2::LEFT_CENTER,
        label,
        egui::FontId::new(13.0, egui::FontFamily::Proportional),
        pal.text,
    );
    ui.painter().text(
        rect.right_center() - vec2(10.0, 0.0),
        egui::Align2::RIGHT_CENTER,
        hint,
        egui::FontId::new(10.5, crate::theme::mono()),
        pal.text_dim,
    );
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
}

// --- Friends ---

pub fn friends(ui: &mut egui::Ui, pal: &Palette, state: &mut AppState) {
    scrolled_page(ui, pal, |ui| {
        ui.label(heading("Add a friend", 30.0, pal.text_bright));
        constrained(ui, PAGE_WIDTH, |ui| {
            ui.label(text(
                "Send your friend code or enter theirs. Once the request is accepted, you’ll see each other’s rooms.",
                14.0,
                pal.text_muted,
            ));
        });

        ui.add_space(14.0);
        incoming_invites(ui, pal, state);
        constrained(ui, PAGE_WIDTH, |ui| {
            ui.spacing_mut().item_spacing.x = 18.0;
            if ui.available_width() < 720.0 {
                your_code_card(ui, pal, state, 0.0);
                ui.add_space(8.0);
                their_code_card(ui, pal, state);
                return;
            }
            ui.columns(2, |cols| {
                their_code_card(&mut cols[1], pal, state);
                let height = cols[1].min_rect().height();
                your_code_card(&mut cols[0], pal, state, height);
            });
        });

        ui.add_space(24.0);
        let pending: Vec<clarity_identity::Contact> =
            state.store.contacts.pending().cloned().collect();
        constrained(ui, PAGE_WIDTH, |ui| {
            section_label(ui, pal, "Sent requests", None);
            ui.add_space(10.0);
            if pending.is_empty() {
                ui.label(text("No pending requests.", 12.5, pal.text_dim));
            } else {
                ui.spacing_mut().item_spacing.y = 8.0;
                let mut cancel = None;
                for contact in &pending {
                    // The remaining life, so the row explains its own later
                    // disappearance; invites age out after the TTL. "pending"
                    // covers contacts saved before the added-at field existed,
                    // which never expire.
                    let meta = match contact.added_seconds_ago() {
                        Some(seconds) => {
                            let remaining =
                                clarity_identity::INVITE_TTL_SECONDS.saturating_sub(seconds);
                            if remaining <= 60 {
                                format!("{} · expires any moment", contact.code)
                            } else {
                                format!("{} · expires in {}m", contact.code, remaining.div_ceil(60))
                            }
                        }
                        None => format!("{} · pending", contact.code),
                    };
                    if pending_invite(ui, pal, &contact.name, &meta) {
                        cancel = Some(contact.code.clone());
                    }
                }
                if let Some(code) = cancel {
                    state.store.contacts.remove(&code);
                    let _ = state.store.persist_contacts();
                }
            }
        });
    });
}

fn your_code_card(ui: &mut egui::Ui, pal: &Palette, state: &mut AppState, height: f32) {
    let code = state
        .store
        .identity
        .as_ref()
        .map(|identity| identity.friend_code())
        .unwrap_or_else(|| "clr-????-????".to_owned());
    card(ui, pal.card, pal.border, Margin::same(22), |ui| {
        ui.spacing_mut().item_spacing = vec2(0.0, 0.0);
        // Match the adjacent form, excluding card padding and stroke.
        ui.set_min_height((height - 46.0).max(0.0));
        section_label(ui, pal, "Share your friend code", None);
        ui.add_space(16.0);
        code_plate(ui, pal, &code);
        ui.add_space(12.0);
        ui.horizontal(|ui| {
            let w = (ui.available_width() - 8.0) / 2.0;
            if neutral_button_wide(ui, pal, w, "Copy code").clicked() {
                ui.ctx().copy_text(code.clone());
            }
            ui.add_space(8.0);
            if outline_button_wide(ui, pal, w, "Change code").clicked()
                && let Some(mut identity) = state.store.identity.clone()
            {
                let result = identity
                    .rotate()
                    .map_err(|err| err.to_string())
                    .and_then(|()| {
                        state
                            .store
                            .save_identity(identity)
                            .map_err(|err| err.to_string())
                    });
                record_identity_save(ui, result);
            }
        });
        identity_save_error(ui, pal);
        ui.add_space(16.0);
        ui.label(text(
            "Send this code privately. Changing it retires the old code and keeps your existing friends.",
            12.0,
            pal.text_dim,
        ));
    });
}

fn their_code_card(ui: &mut egui::Ui, pal: &Palette, state: &mut AppState) {
    card(ui, pal.card, pal.border, Margin::same(22), |ui| {
        ui.spacing_mut().item_spacing = vec2(0.0, 0.0);
        section_label(ui, pal, "Enter a friend code", None);
        ui.add_space(16.0);
        crate::ui::text_field(
            ui,
            pal,
            &mut state.friend_code_draft,
            "clr-XXXX-XXXX",
            52.0,
            17.0,
            true,
        );
        ui.add_space(12.0);
        field_label(ui, pal, "Nickname (optional, only visible to you)");
        ui.add_space(7.0);
        crate::ui::text_field(
            ui,
            pal,
            &mut state.friend_name_draft,
            "e.g. Mara",
            40.0,
            13.0,
            false,
        );
        if let Some(error) = &state.friend_error {
            ui.add_space(8.0);
            ui.label(text(error, 11.5, pal.red));
        }
        ui.add_space(16.0);
        if accent_button_wide(ui, pal, ui.available_width(), "Send friend request", 42.0).clicked()
        {
            add_friend(state);
        }
    });
}

/// Adds the drafted friend code, clearing the inputs on success or surfacing the
/// reason on failure.
fn add_friend(state: &mut AppState) {
    let own = state
        .store
        .identity
        .as_ref()
        .map(|identity| identity.friend_code())
        .unwrap_or_default();
    let code = state.friend_code_draft.clone();
    let name = if state.friend_name_draft.trim().is_empty() {
        code.clone()
    } else {
        state.friend_name_draft.clone()
    };
    match state.store.contacts.add(&code, &name, &own) {
        Ok(()) => {
            let _ = state.store.persist_contacts();
            state.friend_code_draft.clear();
            state.friend_name_draft.clear();
            state.friend_error = None;
        }
        Err(error) => state.friend_error = Some(error.to_string()),
    }
}

/// The centered, accent-bordered monospace plate that shows one's own code.
fn code_plate(ui: &mut egui::Ui, pal: &Palette, code: &str) {
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 54.0), Sense::hover());
    ui.painter().rect(
        rect,
        CornerRadius::same(10),
        pal.window,
        Stroke::new(1.0_f32, pal.accent_dim.gamma_multiply(2.0)),
        egui::StrokeKind::Inside,
    );
    ui.painter().text(
        rect.center(),
        egui::Align2::CENTER_CENTER,
        code,
        egui::FontId::new(20.0, crate::theme::mono()),
        pal.text_bright,
    );
}

/// The "Friend requests" section: codes the server reports as waiting on this
/// identity, minus contacts already added and requests dismissed earlier.
/// Renders nothing when there are none. Accepting is just adding the requester
/// as a contact — the per-frame subscription sync makes the pair mutual, which
/// lights up presence (and confirms the contact) on both sides.
fn incoming_invites(ui: &mut egui::Ui, pal: &Palette, state: &mut AppState) {
    let incoming: Vec<String> = state
        .presence_view
        .requests
        .iter()
        .filter(|code| state.store.contacts.name_of(code).is_none())
        .filter(|code| !state.store.settings.dismissed_requests.contains(code))
        .cloned()
        .collect();
    if incoming.is_empty() {
        return;
    }
    constrained(ui, PAGE_WIDTH, |ui| {
        section_label(
            ui,
            pal,
            "Invites for you",
            Some(&incoming.len().to_string()),
        );
        ui.add_space(10.0);
        ui.spacing_mut().item_spacing.y = 8.0;
        let mut accepted = None;
        let mut dismissed = None;
        for code in &incoming {
            match incoming_invite(ui, pal, code) {
                Some(true) => accepted = Some(code.clone()),
                Some(false) => dismissed = Some(code.clone()),
                None => {}
            }
        }
        if let Some(code) = accepted {
            accept_request(state, &code);
        }
        if let Some(code) = dismissed {
            state.store.settings.dismissed_requests.push(code);
            let _ = state.store.persist_settings();
        }
    });
    ui.add_space(34.0);
}

/// Renders one incoming request; `Some(true)` when Accept was clicked,
/// `Some(false)` for Dismiss.
fn incoming_invite(ui: &mut egui::Ui, pal: &Palette, code: &str) -> Option<bool> {
    card(
        ui,
        pal.card_alt,
        pal.border,
        Margin::symmetric(16, 13),
        |ui| {
            ui.horizontal(|ui| {
                avatar(ui, 30.0, &crate::ui::initials(code), pal.raised, pal.text);
                ui.add_space(14.0);
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing = vec2(0.0, 3.0);
                    ui.label(strong(code, 13.0, pal.text_bright));
                    ui.label(mono_text("added you and is waiting", 10.5, pal.text_dim));
                });
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let dismiss = crate::ui::outline_button(ui, pal, "Dismiss", 30.0).clicked();
                    ui.add_space(6.0);
                    let accept = accent_button(ui, pal, "Accept", 30.0).clicked();
                    if accept {
                        Some(true)
                    } else if dismiss {
                        Some(false)
                    } else {
                        None
                    }
                })
                .inner
            })
            .inner
        },
    )
}

/// Adds the requester back as a contact, which accepts the invite. The name
/// defaults to the code, the same fallback the add form uses; it can be edited
/// later like any contact.
fn accept_request(state: &mut AppState, code: &str) {
    let own = state
        .store
        .identity
        .as_ref()
        .map(|identity| identity.friend_code())
        .unwrap_or_default();
    match state.store.contacts.add(code, code, &own) {
        Ok(()) => {
            let _ = state.store.persist_contacts();
        }
        Err(error) => state.friend_error = Some(error.to_string()),
    }
}

/// Renders one pending invite; returns true if its Cancel was clicked.
fn pending_invite(ui: &mut egui::Ui, pal: &Palette, name: &str, meta: &str) -> bool {
    card(
        ui,
        pal.card_alt,
        pal.border,
        Margin::symmetric(16, 13),
        |ui| {
            ui.horizontal(|ui| {
                avatar(ui, 30.0, &crate::ui::initials(name), pal.raised, pal.text);
                ui.add_space(14.0);
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing = vec2(0.0, 3.0);
                    ui.label(strong(name, 13.0, pal.text_bright));
                    ui.label(mono_text(meta, 10.5, pal.text_dim));
                });
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    crate::ui::outline_button(ui, pal, "Cancel", 30.0).clicked()
                })
                .inner
            })
            .inner
        },
    )
}

// --- Settings ---

pub fn settings(ui: &mut egui::Ui, pal: &Palette, state: &mut AppState) {
    scrolled_page(ui, pal, |ui| {
        ui.label(heading("Settings", 30.0, pal.text_bright));
        ui.add_space(14.0);
        constrained(ui, PAGE_WIDTH, |ui| {
            ui.spacing_mut().item_spacing = vec2(0.0, 16.0);
            identity_card(ui, pal, state);

            settings_card(ui, pal, "Notifications", |ui| {
                use clarity_identity::GroupAlerts;
                let mode = state.store.settings.group_alerts;
                let mut next = mode;
                let label = match mode {
                    GroupAlerts::Off => "Off",
                    GroupAlerts::Enabled => "Notify me",
                    GroupAlerts::Quiet => "Quiet until resumed",
                };
                crate::ui::settings_select(
                    ui,
                    pal,
                    "group-alerts",
                    "Group messages",
                    label,
                    |ui| {
                        ui.selectable_value(&mut next, GroupAlerts::Off, "Off");
                        ui.selectable_value(&mut next, GroupAlerts::Enabled, "Notify me");
                        if mode != GroupAlerts::Off {
                            ui.selectable_value(
                                &mut next,
                                GroupAlerts::Quiet,
                                "Quiet until resumed",
                            );
                        }
                    },
                );
                let hint = match mode {
                    GroupAlerts::Off => {
                        "Turning on alerts connects you to Groups in the background. Friends may see you online. Alerts hide names and messages."
                    }
                    GroupAlerts::Enabled => {
                        "Alerts hide names and messages. Choose which messages trigger alerts in Groups. Friends may see you online."
                    }
                    GroupAlerts::Quiet => {
                        "Alerts are paused on this device. You stay connected to Groups and friends may see you online."
                    }
                };
                ui.label(text(hint, 12.5, pal.text_dim));
                if next != mode {
                    state.set_group_alerts(next);
                }
                if state.alert_save.is_err() {
                    ui.label("Could not save group alerts. This change may be lost on restart.");
                    if crate::ui::neutral_button(ui, pal, "Retry saving alerts", 36.0).clicked() {
                        state.set_group_alerts(state.store.settings.group_alerts);
                    }
                }
                #[cfg(windows)]
                {
                    let prefs = &mut state.store.settings;
                    if switch_row(
                        ui,
                        pal,
                        prefs.notify_favorites,
                        "Pinned friends start sharing",
                        "",
                    ) {
                        prefs.notify_favorites = !prefs.notify_favorites;
                        let _ = state.store.persist_settings();
                    }
                    let prefs = &mut state.store.settings;
                    if switch_row(
                        ui,
                        pal,
                        prefs.notify_viewers,
                        "Viewers join or leave my room",
                        "",
                    ) {
                        prefs.notify_viewers = !prefs.notify_viewers;
                        let _ = state.store.persist_settings();
                    }
                }
            });
            capture_card(ui, pal, state);
            #[cfg(windows)]
            settings_card(ui, pal, "Quick Share", |ui| {
                if switch_row(
                    ui,
                    pal,
                    state.store.settings.quick_share,
                    "Enable Quick Share",
                    "Start sharing and copy an invite. Anyone with the link can watch. Paste it into any chat.",
                ) {
                    state.store.settings.quick_share = !state.store.settings.quick_share;
                    let _ = state.store.persist_settings();
                }
                crate::quick_share::settings(ui, pal, state);
                if state.store.settings.quick_share {
                    ui.label(text(
                        "Stop sharing with Ctrl+Alt+Shift+F10. The room stays open.",
                        12.0,
                        pal.text_dim,
                    ));
                    if let crate::quick_share::Hotkey::Unavailable(..) = &state.stop_hotkey {
                        ui.label("Stop shortcut unavailable. Use the tray menu.");
                    }
                }
                if let crate::quick_share::Hotkey::Unavailable(_, error) = &state.quick_hotkey {
                    ui.label(text(error, 12.0, pal.text_dim));
                }
            });
            #[cfg(windows)]
            settings_card(ui, pal, "Windows", |ui| {
                state.startup.ui(ui, pal);
                if state.tray.available()
                    && crate::ui::neutral_button(ui, pal, "Hide Clarity in the system tray", 36.0)
                        .clicked()
                {
                    state.tray.hide(ui.ctx());
                }
            });
            network_card(ui, pal, state);
            ui.collapsing("Advanced video", |ui| codec_card(ui, pal, state));
        });
    });
}

fn identity_card(ui: &mut egui::Ui, pal: &Palette, state: &mut AppState) {
    settings_card(ui, pal, "Profile", |ui| {
        ui.spacing_mut().item_spacing.x = 16.0;
        let mut changed = false;
        ui.columns(2, |cols| {
            changed |= labeled_edit(&mut cols[0], pal, "Display name", &mut state.name_draft);
            changed |= labeled_edit(&mut cols[1], pal, "This device", &mut state.device_draft);
        });
        if changed {
            record_identity_save(ui, commit_identity_names(state));
        }
        identity_save_error(ui, pal);
        ui.label(text(
            "This profile lives on this device. If you lose it, you’ll need a new friend code.",
            12.0,
            pal.text_dim,
        ));
    });
}

fn capture_card(ui: &mut egui::Ui, pal: &Palette, state: &mut AppState) {
    let profile = state.store.settings.capture_profile;
    let max = state.store.settings.max_capture.clone();
    settings_card(ui, pal, "Screen sharing", |ui| {
        ui.spacing_mut().item_spacing.x = 16.0;
        let mut next_profile = profile;
        let mut next_max = max.clone();
        ui.columns(2, |cols| {
            use clarity_identity::CaptureProfile::{Motion, Text};
            let profiles = [Text.label(), Motion.label()];
            let psel = usize::from(profile == Motion);
            if let Some(i) = labeled_dropdown(
                &mut cols[0],
                pal,
                "Profile",
                "settings-profile",
                &profiles,
                psel,
            ) {
                next_profile = if i == 0 { Text } else { Motion };
            }
            let maxes = ["2560 × 1440", "1920 × 1080"];
            let msel = usize::from(!max.starts_with("2560"));
            if let Some(i) = labeled_dropdown(
                &mut cols[1],
                pal,
                "Maximum resolution",
                "settings-max",
                &maxes,
                msel,
            ) {
                next_max = maxes[i].to_owned();
            }
        });
        if next_profile != profile || next_max != max {
            state.store.settings.capture_profile = next_profile;
            state.store.settings.max_capture = next_max;
            let _ = state.store.persist_settings();
        }
        #[cfg(windows)]
        {
            let prefs = &mut state.store.settings;
            if switch_row(
                ui,
                pal,
                prefs.hdr_tone_mapping,
                "Convert HDR to SDR",
                "Experimental. Requires Direct3D 12.",
            ) {
                prefs.hdr_tone_mapping = !prefs.hdr_tone_mapping;
                let _ = state.store.persist_settings();
            }
            let prefs = &mut state.store.settings;
            if switch_row(
                ui,
                pal,
                prefs.close_when_empty,
                "Close empty rooms",
                "Close my room five minutes after the last viewer leaves.",
            ) {
                prefs.close_when_empty = !prefs.close_when_empty;
                let _ = state.store.persist_settings();
            }
        }
        let audio = state.store.settings.include_system_audio;
        if switch_row(
            ui,
            pal,
            audio,
            "Include system audio",
            "Shares sound from the selected source when available.",
        ) {
            state.store.settings.include_system_audio = !audio;
            let _ = state.store.persist_settings();
        }
    });
}

fn network_card(ui: &mut egui::Ui, pal: &Palette, state: &mut AppState) {
    settings_card(ui, pal, "Network", |ui| {
        ui.scope(|ui| {
            ui.spacing_mut().item_spacing.y = 7.0;
            field_label(ui, pal, "Clarity server");

            // Committed when the field loses focus (Enter included) or the
            // screen changes; the presence link then reconnects to it once.
            if crate::ui::text_field(
                ui,
                pal,
                &mut state.server_draft,
                "https://clarity.example",
                40.0,
                12.5,
                true,
            )
            .lost_focus()
            {
                state.commit_server_draft();
            }
        });
        connection_banner(ui, pal, state.presence_view.link);
        let relay = state.store.settings.always_relay;
        if switch_row(
            ui,
            pal,
            relay,
            "Always relay through my server",
            "Hides your IP from peers. Adds latency and uses your server's bandwidth.",
        ) {
            state.store.settings.always_relay = !relay;
            let _ = state.store.persist_settings();
        }
    });
}

/// Writes the drafted display/device names back into the identity and persists.
fn commit_identity_names(state: &mut AppState) -> Result<(), String> {
    let name = state.name_draft.trim().to_owned();
    let device = state.device_draft.trim().to_owned();
    if let Some(mut identity) = state.store.identity.clone() {
        identity.set_display_name(name);
        identity.set_device_name(device);
        state
            .store
            .save_identity(identity)
            .map_err(|err| err.to_string())?;
    }
    Ok(())
}

fn record_identity_save(ui: &egui::Ui, result: Result<(), String>) {
    let id = egui::Id::new("identity-save-error");
    ui.data_mut(|data| match result {
        Ok(()) => data.remove::<String>(id),
        Err(error) => {
            data.insert_temp(id, error);
        }
    });
}

fn identity_save_error(ui: &mut egui::Ui, pal: &Palette) {
    if let Some(error) =
        ui.data(|data| data.get_temp::<String>(egui::Id::new("identity-save-error")))
    {
        ui.label(text(
            format!("Identity change not saved. {error}"),
            12.0,
            pal.red,
        ));
    }
}

/// A settings section: an uppercase mono label over its content, in a card.
/// Idle starts on expansion. A worker owns one reply channel per scan.
/// Completion caches Ready or Failed until Refresh drops the old receiver.
pub enum CodecScan {
    Idle,
    Scanning(std::sync::mpsc::Receiver<Vec<clarity_client::VideoCodecCapability>>),
    Ready(Vec<clarity_client::VideoCodecCapability>),
    Failed,
}

impl CodecScan {
    fn poll(&mut self, ctx: &egui::Context) {
        match self {
            Self::Idle => {
                let (tx, rx) = std::sync::mpsc::channel();
                let ctx = ctx.clone();
                *self = Self::Scanning(rx);
                std::thread::spawn(move || {
                    let _ = tx.send(clarity_client::video_codec_inventory());
                    ctx.request_repaint();
                });
            }
            Self::Scanning(rx) => match rx.try_recv() {
                Ok(rows) => *self = Self::Ready(rows),
                Err(std::sync::mpsc::TryRecvError::Disconnected) => *self = Self::Failed,
                Err(_) => ctx.request_repaint_after(std::time::Duration::from_millis(100)),
            },
            _ => {}
        }
    }
}

/// The ranked codec list: every codec the engine knows, in the user's order,
/// each labelled hardware or software so the ranking is an informed choice.
/// Reordering persists the full explicit ranking.
fn codec_card(ui: &mut egui::Ui, pal: &Palette, state: &mut AppState) {
    use clarity_client::VideoCodecId;
    settings_card(ui, pal, "Codec preference", |ui| {
        if !matches!(state.codecs, CodecScan::Scanning(_))
            && crate::ui::neutral_button(ui, pal, "Refresh encoders", 36.0).clicked()
        {
            state.codecs = CodecScan::Idle;
        }
        state.codecs.poll(ui.ctx());
        let CodecScan::Ready(inventory) = &state.codecs else {
            ui.label(if matches!(state.codecs, CodecScan::Failed) {
                "Encoder scan failed"
            } else {
                "Checking available encoders…"
            });
            return;
        };
        // Effective order: the persisted ranking's known ids, then anything
        // it does not mention in the engine's default order — a codec added
        // by a newer build appears rather than vanishing.
        let mut order: Vec<VideoCodecId> = Vec::new();
        for id in state
            .store
            .settings
            .codec_ranking
            .iter()
            .filter_map(|id| VideoCodecId::parse(id))
            .chain(VideoCodecId::ALL)
        {
            if !order.contains(&id) {
                order.push(id);
            }
        }
        let mut moved: Option<(usize, usize)> = None;
        let last = order.len() - 1;
        for (index, codec) in order.iter().enumerate() {
            let capability = inventory.iter().find(|entry| entry.codec == *codec);
            let hardware = capability.is_some_and(|entry| entry.hardware);
            let available = capability.is_some_and(|entry| entry.available);
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 10.0;
                ui.add_sized(
                    vec2(14.0, 20.0),
                    egui::Label::new(mono_text(format!("{}", index + 1), 10.0, pal.text_faint)),
                );
                let name_color = if available {
                    pal.text_bright
                } else {
                    pal.text_dim
                };
                ui.add_sized(
                    vec2(44.0, 20.0),
                    egui::Label::new(strong(codec.label(), 12.5, name_color)),
                );
                let (badge, badge_color) = if hardware {
                    ("hardware", pal.accent_text)
                } else {
                    ("software", pal.text_muted)
                };
                Frame::new()
                    .fill(if hardware {
                        pal.accent_wash
                    } else {
                        pal.raised
                    })
                    .corner_radius(CornerRadius::same(99))
                    .inner_margin(Margin::symmetric(7, 2))
                    .show(ui, |ui| {
                        ui.label(mono_text(badge, 9.0, badge_color));
                    });
                if !available {
                    ui.label(mono_text("not on this machine", 9.5, pal.text_faint));
                }
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.spacing_mut().item_spacing.x = 4.0;
                    ui.add_enabled_ui(index < last, |ui| {
                        if rank_button(ui, pal, false) {
                            moved = Some((index, index + 1));
                        }
                    });
                    ui.add_enabled_ui(index > 0, |ui| {
                        if rank_button(ui, pal, true) {
                            moved = Some((index, index - 1));
                        }
                    });
                });
            });
            if index < last {
                ui.add_space(4.0);
            }
        }
        if let Some((from, to)) = moved {
            order.swap(from, to);
            state.store.settings.codec_ranking =
                order.iter().map(|id| id.id().to_owned()).collect();
            let _ = state.store.persist_settings();
        }
        ui.add_space(14.0);
        ui.label(text(
            "Every codec this machine can encode is offered, best first; a viewer takes the \
             first it can decode. Hardware encoding is effectively free — software encoding \
             costs CPU at high resolutions.",
            12.0,
            pal.text_dim,
        ));
    });
}

/// A small square rank-reorder button; the arrow is painted (the bundled
/// fonts carry no triangle glyphs), pointing up when `up`.
fn rank_button(ui: &mut egui::Ui, pal: &Palette, up: bool) -> bool {
    let enabled = ui.is_enabled();
    let color = if enabled {
        pal.text_muted
    } else {
        pal.text_faint
    };
    let response = ui.add_sized(
        vec2(24.0, 22.0),
        egui::Button::new("")
            .fill(Color32::TRANSPARENT)
            .stroke(Stroke::new(1.0, pal.border)),
    );
    let center = response.rect.center();
    let (w, h) = (8.0, 4.5);
    let half = vec2(w / 2.0, h / 2.0);
    let points = if up {
        vec![
            center + vec2(-half.x, half.y),
            center + vec2(half.x, half.y),
            center + vec2(0.0, -half.y),
        ]
    } else {
        vec![
            center + vec2(-half.x, -half.y),
            center + vec2(half.x, -half.y),
            center + vec2(0.0, half.y),
        ]
    };
    ui.painter()
        .add(egui::Shape::convex_polygon(points, color, Stroke::NONE));
    if response.hovered() {
        ui.painter().rect_stroke(
            response.rect,
            4.0,
            Stroke::new(1.0, pal.border_strong),
            egui::StrokeKind::Inside,
        );
    }
    response.clicked()
}

fn settings_card(ui: &mut egui::Ui, pal: &Palette, label: &str, body: impl FnOnce(&mut egui::Ui)) {
    card(ui, pal.card, pal.border, Margin::same(24), |ui| {
        ui.spacing_mut().item_spacing = vec2(16.0, 14.0);
        ui.set_min_width(ui.available_width());
        let title = ui.label(heading(label, 18.0, pal.text_bright));
        if crate::development_env("CLARITY_SETTINGS_SECTION").as_deref()
            == Some(std::ffi::OsStr::new(label))
        {
            title.scroll_to_me(Some(Align::Min));
        }
        body(ui);
    });
}

/// A labelled editable field; returns true while its text is changing.
fn labeled_edit(ui: &mut egui::Ui, pal: &Palette, label: &str, buffer: &mut String) -> bool {
    ui.spacing_mut().item_spacing.y = 7.0;
    field_label(ui, pal, label);
    crate::ui::text_field(ui, pal, buffer, "", 40.0, 13.0, false).changed()
}

/// A status banner reflecting the live presence connection to the server:
/// green when connected, amber while connecting or reconnecting, red when the
/// address is unusable or the server refused. Honest about real state rather
/// than asserting a fixed "reachable".
fn connection_banner(ui: &mut egui::Ui, pal: &Palette, link: PresenceLinkState) {
    let (tone, msg) = link.banner();
    let dot = match tone {
        Tone::Good => pal.green,
        Tone::Pending => pal.amber,
        Tone::Bad => pal.red,
    };
    Frame::NONE
        .fill(dot.gamma_multiply(0.14))
        .stroke(Stroke::new(1.0_f32, dot.gamma_multiply(0.4)))
        .corner_radius(CornerRadius::same(9))
        .inner_margin(Margin::symmetric(13, 11))
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                crate::ui::status_dot(ui, 6.0, dot);
                ui.add_space(9.0);
                ui.label(text(msg, 12.0, dot.gamma_multiply(1.15)));
            });
        });
}

// --- Onboarding ---

pub fn onboarding(ui: &mut egui::Ui, pal: &Palette, state: &mut AppState) {
    egui::ScrollArea::vertical()
        .auto_shrink([false, false])
        .show(ui, |ui| {
            let avail = ui.available_rect_before_wrap();
            ui.add_space(((avail.height() - 540.0) / 2.0).max(18.0));
            ui.horizontal(|ui| {
                ui.add_space(((avail.width() - 490.0) / 2.0 - 8.0).max(0.0));
                constrained(ui, 490.0, |ui| {
                    ui.spacing_mut().item_spacing.y = 8.0;
                    card(ui, pal.card, pal.border, Margin::ZERO, |ui| {
                        let (rect, _) = ui
                            .allocate_exact_size(vec2(ui.available_width(), 172.0), Sense::hover());
                        coast(ui, rect);
                        ui.painter().text(
                            rect.left_center() + vec2(28.0, 0.0),
                            egui::Align2::LEFT_CENTER,
                            "Clarity",
                            egui::FontId::new(36.0, crate::theme::bold()),
                            pal.text_bright,
                        );
                    });
                    ui.add_space(12.0);
                    ui.label(heading(
                        "What should friends call you?",
                        24.0,
                        pal.text_bright,
                    ));
                    ui.label(text(
                        "Your profile stays on this device. You can change your name later.",
                        14.0,
                        pal.text_muted,
                    ));
                    ui.add_space(8.0);
                    field_label(ui, pal, "Display name");
                    let submit = crate::ui::text_field(
                        ui,
                        pal,
                        &mut state.name_draft,
                        "Your name",
                        44.0,
                        15.0,
                        false,
                    )
                    .lost_focus()
                        && ui.input(|i| i.key_pressed(egui::Key::Enter));
                    ui.add_space(6.0);
                    field_label(ui, pal, "Clarity server");
                    crate::ui::text_field(
                        ui,
                        pal,
                        &mut state.server_draft,
                        "https://clarity.example",
                        40.0,
                        14.0,
                        false,
                    );
                    ui.label(text(
                        "Use the same server address as your friends.",
                        13.0,
                        pal.text_muted,
                    ));
                    ui.add_space(10.0);
                    if accent_button_wide(ui, pal, ui.available_width(), "Continue", 44.0).clicked()
                        || submit
                    {
                        create_identity(state);
                    }
                    if let Mode::FirstRun { error: Some(error) } = &state.mode {
                        ui.label(text(error, 13.0, pal.red));
                    }
                    ui.add_space(16.0);
                });
            });
        });
}

/// Creates and persists the identity from the onboarding draft, then goes
/// home. A failure stays on the first run and says why.
fn create_identity(state: &mut AppState) {
    let fail = |state: &mut AppState, message: String| {
        state.mode = Mode::FirstRun {
            error: Some(message),
        };
    };
    let name = state.name_draft.trim().to_owned();
    if name.is_empty() {
        fail(state, "Enter a display name to continue.".to_owned());
        return;
    }
    let device = if state.device_draft.trim().is_empty() {
        "This device".to_owned()
    } else {
        state.device_draft.trim().to_owned()
    };
    let server = state.server_draft.trim();
    if !server.is_empty() {
        state.store.settings.signaling_server = server.to_owned();
        if let Err(error) = state.store.persist_settings() {
            fail(state, error.to_string());
            return;
        }
    }
    state.server_draft = state.store.settings.signaling_server.clone();
    match clarity_identity::Identity::create(name, device) {
        Ok(identity) => match state.store.save_identity(identity) {
            Ok(()) => state.finish_first_run(),
            Err(error) => fail(state, error.to_string()),
        },
        Err(error) => fail(state, error.to_string()),
    }
}

// --- Shared page scaffolding ---

/// A vertically scrolling screen body with the design's outer padding.
pub(crate) fn scrolled_page(ui: &mut egui::Ui, _pal: &Palette, body: impl FnOnce(&mut egui::Ui)) {
    egui::ScrollArea::vertical()
        .auto_shrink([false, false])
        .show(ui, |ui| {
            Frame::NONE
                .inner_margin(Margin {
                    left: 40,
                    right: 40,
                    top: 38,
                    bottom: 48,
                })
                .show(ui, |ui| {
                    ui.set_max_width(ui.available_width().min(PAGE_WIDTH));
                    body(ui);
                });
        });
}

/// Runs `body` in a left-aligned column capped at `width` (or the available
/// width, whichever is smaller), the design's max-width content measure.
fn constrained<R>(ui: &mut egui::Ui, width: f32, body: impl FnOnce(&mut egui::Ui) -> R) -> R {
    let w = width.min(ui.available_width());
    ui.allocate_ui_with_layout(vec2(w, 0.0), Layout::top_down(Align::Min), body)
        .inner
}

fn accent_button_wide(
    ui: &mut egui::Ui,
    pal: &Palette,
    w: f32,
    label: &str,
    h: f32,
) -> egui::Response {
    wide_button(ui, w, h, label, pal.on_accent, pal.accent, pal.accent)
}

fn neutral_button_wide(ui: &mut egui::Ui, pal: &Palette, w: f32, label: &str) -> egui::Response {
    wide_button(ui, w, 36.0, label, pal.text, pal.raised, pal.border_strong)
}

fn outline_button_wide(ui: &mut egui::Ui, pal: &Palette, w: f32, label: &str) -> egui::Response {
    wide_button(
        ui,
        w,
        36.0,
        label,
        pal.text_muted,
        Color32::TRANSPARENT,
        pal.border,
    )
}

/// A button that fills a given width, for form actions that span a column.
fn wide_button(
    ui: &mut egui::Ui,
    w: f32,
    h: f32,
    label: &str,
    fg: Color32,
    fill: Color32,
    border: Color32,
) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(vec2(w, h), Sense::click());
    let bg = if resp.hovered() && fill != Color32::TRANSPARENT {
        crate::ui::lighten(fill, 0.06)
    } else if resp.hovered() {
        Color32::from_white_alpha(14)
    } else {
        fill
    };
    ui.painter().rect(
        rect,
        CornerRadius::same(8),
        bg,
        Stroke::new(1.0_f32, border),
        egui::StrokeKind::Inside,
    );
    ui.painter().text(
        rect.center(),
        egui::Align2::CENTER_CENTER,
        label,
        egui::FontId::new(12.5, crate::theme::medium()),
        fg,
    );
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
}

#[cfg(test)]
mod tests {
    use super::palette_match;

    #[test]
    fn palette_match_accepts_substrings_and_subsequences() {
        assert!(palette_match("", "Create a room"));
        assert!(palette_match("room", "Create a room"));
        assert!(palette_match("ROOM", "Create a room"));
        assert!(palette_match("crm", "Create a room"));
        assert!(palette_match("mara", "Join Mara's room"));
        assert!(!palette_match("settings", "Create a room"));
        assert!(!palette_match("zzz", "Join Mara's room"));
    }
}

#[test]
fn scan_results_are_cached_and_disconnected_workers_report_failure() {
    let ctx = egui::Context::default();
    let (tx, rx) = std::sync::mpsc::channel();
    let mut scan = CodecScan::Scanning(rx);
    scan.poll(&ctx);
    assert!(matches!(scan, CodecScan::Scanning(_)));
    tx.send(Vec::new()).unwrap();
    scan.poll(&ctx);
    scan.poll(&ctx);
    assert!(matches!(scan, CodecScan::Ready(_)));
    let (tx, rx) = std::sync::mpsc::channel();
    drop(tx);
    scan = CodecScan::Scanning(rx);
    scan.poll(&ctx);
    assert!(matches!(scan, CodecScan::Failed));
}
