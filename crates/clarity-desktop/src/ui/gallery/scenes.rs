//! What the app says back, its dialogs, and pieces of screens made of all of it.

use clarity_protocol::qr;
use egui::{
    Align, Context, CornerRadius, FontId, Frame, Label, Layout, Margin, Rect, Sense, Shape, Ui,
    UiBuilder, Vec2, WidgetInfo, WidgetType, pos2, vec2,
};

use super::{Gallery, LONG, State, lists::palette_rows, live, pose, sidebar, tipped};
use crate::{
    icons::{self, Icon},
    theme::{Palette, bold},
    ui::{
        Actions, Badge, Button, Choice, Confirm, CopyButton, Field, IconButton, Kind, Presence,
        Sheet, Size, Tone, avatar_with, banner, banner_actions, copy_field, copy_text, empty_state,
        finder_field, finder_results, focus_ring, hairline, hover_tools, live_pill, menu,
        menu_danger, menu_item, menu_separator, note, outcome, paint_badge, pane_header, plain,
        qr_card, settings_group, settings_row, settings_switch, sheet_text, shows_tools, skeleton,
        spinner, strong, text, tooltip, waiting,
    },
};

pub(super) fn feedback(ui: &mut Ui, pal: &Palette, code: &str) {
    ui.spacing_mut().item_spacing.y = 8.0;
    channel_header(ui, pal, "general", true);
    ui.scope(|ui| {
        ui.set_max_width(360.0);
        channel_header(ui, pal, LONG, false);
    });
    ui.add_space(8.0);
    banner(ui, pal, Tone::Info, "You joined muted.", Some("Unmute"));
    let trying = "Can't reach the server. Trying again\u{2026}";
    banner(ui, pal, Tone::Warning, trying, None);
    let failed = "The message wasn't sent.";
    banner(ui, pal, Tone::Error, failed, Some("Try again"));
    ui.scope(|ui| {
        ui.set_max_width(360.0);
        let long = "Clarity Share can't use your microphone. Allow it in Windows settings, then try \
                    again.";
        banner(ui, pal, Tone::Error, long, Some("Open settings"));
    });
    let news = "Friends and people in your groups now see your name, Jamie.";
    banner_actions(ui, pal, Tone::Info, news, ["OK", "Change name"]);
    ui.add_space(8.0);
    ui.horizontal_top(|ui| {
        ui.spacing_mut().item_spacing.x = 32.0;
        ui.vertical(|ui| {
            ui.set_width(240.0);
            skeleton(ui, pal, 5);
            ui.add_space(12.0);
            note(ui, pal, Tone::Info, "32 of 40 characters");
            note(ui, pal, Tone::Warning, "This is your last recovery code.");
            let wrong = "That code doesn't work. Check it for a missing letter.";
            note(ui, pal, Tone::Error, wrong);
        });
        ui.vertical(|ui| {
            ui.set_width(260.0);
            ui.horizontal(|ui| {
                for size in [14.0, 16.0, 20.0, 32.0] {
                    spinner(ui, pal, size);
                }
            });
            ui.add_space(8.0);
            let link = "https://clarity.example";
            CopyButton::new("Copy invite link", link).show(ui, pal);
            CopyButton::new("Copy code", code)
                .icon_only()
                .size(Size::Compact)
                .show(ui, pal);
            for state in [State::Rest, State::Hover, State::Focus] {
                pose(ui, state, |ui| {
                    copy_text(ui, pal, "Copy friend code", code);
                });
            }
            copy_field(ui, pal, "Copy code", code, Kind::Neutral);
            let link = "https://clarity.example/r/3f9c2a71";
            copy_field(ui, pal, "Copy link", link, Kind::Neutral);
        });
        let width = ui.available_width().clamp(200.0, 460.0);
        view(ui, pal, width, |ui| {
            let about = "Pick a window or a whole display. You choose who can join.";
            let title = "Nothing is shared yet";
            empty_state(ui, pal, Icon::ShareScreen, title, about, |ui| {
                Button::primary("Share screen")
                    .size(Size::Large)
                    .show(ui, pal);
                Button::neutral("Copy invite link")
                    .size(Size::Large)
                    .show(ui, pal);
            });
        });
    });
    ui.add_space(8.0);
    ui.horizontal_top(|ui| {
        ui.spacing_mut().item_spacing.x = 16.0;
        view(ui, pal, 260.0, |ui| {
            let about = "This can take a few seconds.";
            waiting(ui, pal, "Looking up the invitation", about, |_| {});
        });
        view(ui, pal, 260.0, |ui| {
            let over = "This code no longer works.";
            outcome(ui, pal, (Icon::Clock, pal.text_dim), over, |ui| {
                Button::primary("New code").show(ui, pal);
            });
        });
    });
}

/// A small one, with one thing in the middle.
fn view(ui: &mut Ui, pal: &Palette, width: f32, add: impl FnOnce(&mut Ui)) {
    let border = egui::Stroke::new(1.0, pal.border_soft);
    Frame::NONE.stroke(border).corner_radius(11).show(ui, |ui| {
        ui.set_width(width);
        ui.set_height(280.0);
        add(ui);
    });
}

fn channel_header(ui: &mut Ui, pal: &Palette, name: &str, loading: bool) {
    pane_header(
        ui,
        pal,
        |ui| {
            icons::show(ui, Icon::Hash, 18.0, pal.text_dim);
            ui.add(plain(strong(name, 15.0, pal.text_bright)));
            if loading {
                spinner(ui, pal, 14.0);
            }
        },
        |ui| {
            for (icon, label) in [(Icon::Search, "Search"), (Icon::Bell, "Notifications")] {
                IconButton::new(icon, label).show(ui, pal);
            }
            if loading {
                IconButton::new(Icon::People, "Members")
                    .pressed(true)
                    .show(ui, pal);
            }
            IconButton::new(Icon::More, "More").show(ui, pal);
        },
    );
}

/// What the dialogs page shows.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Dialog {
    /// A form that is filled in, refused, or sent.
    Create,
    Taken,
    Creating,
    /// Something to look at, with a close icon.
    Invite,
    /// A code for the camera of a phone.
    Camera,
    /// A field with what it finds below it.
    Find,
    /// Taller than the window.
    Shortcuts,
    /// A dangerous question that is asked, answered, or has failed.
    Remove,
    Removing,
    Failed,
    /// A question without danger.
    Leave,
    /// One that nobody should answer by accident.
    Check,
}

/// Its word in a scene, and its button.
pub(super) const DIALOGS: [(&str, Dialog, &str); 12] = [
    ("create", Dialog::Create, "Create a group"),
    ("taken", Dialog::Taken, "With an error"),
    ("creating", Dialog::Creating, "While it is sent"),
    ("invite", Dialog::Invite, "With a close icon"),
    ("camera", Dialog::Camera, "For a camera"),
    ("find", Dialog::Find, "Find something"),
    ("shortcuts", Dialog::Shortcuts, "Taller than the window"),
    ("remove", Dialog::Remove, "Remove Mara"),
    ("removing", Dialog::Removing, "While removing"),
    ("failed", Dialog::Failed, "When that failed"),
    ("leave", Dialog::Leave, "Without danger"),
    ("check", Dialog::Check, "Something to check first"),
];

impl Gallery {
    pub(super) fn dialogs(&mut self, ui: &mut Ui, pal: &Palette) {
        ui.horizontal_wrapped(|ui| {
            for (word, dialog, label) in DIALOGS {
                let button = Button::neutral(label).show(ui, pal);
                if button.clicked() || self.opens(word, dialog == Dialog::Create) {
                    self.dialog = Some(dialog);
                    self.note = match dialog {
                        Dialog::Create | Dialog::Find => "",
                        _ => "Weekend crew",
                    }
                    .to_owned();
                }
            }
        });
        ui.add_space(16.0);
        // Something behind the dialog.
        settings_group(ui, pal, Some("Weekend crew"), |ui| {
            for name in ["Mara Kovacs", "Dan Reyes", "June Tan", "Ade Okafor"] {
                settings_row(ui, pal, name, "Member", |ui| {
                    IconButton::new(Icon::More, "More").show(ui, pal);
                });
            }
        });
        let Some(dialog) = self.dialog else {
            return;
        };
        self.dialog = match dialog {
            Dialog::Create | Dialog::Taken | Dialog::Creating => self.create(ui.ctx(), pal, dialog),
            Dialog::Invite => invite(ui.ctx(), pal).then_some(dialog),
            Dialog::Camera => camera(ui.ctx(), pal).then_some(dialog),
            Dialog::Find => find(ui.ctx(), pal, &mut self.note).then_some(dialog),
            Dialog::Shortcuts => shortcuts(ui.ctx(), pal).then_some(dialog),
            Dialog::Remove | Dialog::Removing | Dialog::Failed => remove(ui.ctx(), pal, dialog),
            Dialog::Leave => {
                let leave = Confirm::new(
                    "leave-call",
                    "Leave the call in Lounge?",
                    "Opening a room ends your call.",
                    "Leave and open room",
                );
                let answer = leave.cancel("Stay in call").show(ui.ctx(), pal);
                answer.is_none().then_some(dialog)
            }
            Dialog::Check => {
                let link = Confirm::new(
                    "link-device",
                    "Use your groups on this device?",
                    "Only go on if you just made this code on another device of yours.",
                    "Link this device",
                );
                let answer = link.cancel("Not now").check_first().show(ui.ctx(), pal);
                answer.is_none().then_some(dialog)
            }
        };
    }

    fn create(&mut self, ctx: &Context, pal: &Palette, dialog: Dialog) -> Option<Dialog> {
        let taken = dialog == Dialog::Taken && self.note == "Weekend crew";
        let error = taken.then_some("You already have a group with this name.");
        let shown = Sheet::new("create-group", "Create a group")
            .subtitle("A group has its own channels, calls and members.")
            .show(ctx, pal, |ui| {
                ui.spacing_mut().item_spacing.y = 16.0;
                Field::new("Name", &mut self.note)
                    .hint("Weekend crew")
                    .limit(40)
                    .error(error)
                    .show(ui, pal);
                settings_group(ui, pal, None, |ui| {
                    let about = "You can change this later.";
                    if let Some(on) = settings_switch(ui, pal, "Members can invite", about, self.on)
                    {
                        self.on = on;
                    }
                });
                Actions::new("Create group")
                    .enabled(!self.note.is_empty() && error.is_none())
                    .busy(dialog == Dialog::Creating)
                    .leading(|ui| {
                        Button::ghost("Join instead")
                            .size(Size::Large)
                            .show(ui, pal);
                    })
                    .show(ui, pal)
            });
        match shown.inner {
            _ if shown.dismissed => None,
            Some(Choice::Confirm) => Some(Dialog::Creating),
            Some(Choice::Cancel) => None,
            None => Some(dialog),
        }
    }
}

/// Returns whether it stays open.
fn invite(ctx: &Context, pal: &Palette) -> bool {
    let sheet = Sheet::new("invite", "Invite people to Weekend crew")
        .subtitle("The link works once, for one person.")
        .width(480.0)
        .close_icon();
    let out = sheet.show(ctx, pal, |ui| {
        let link = "https://clarity.example/join#3f9c2a71d1e25b683f9c2a71d1e25b68";
        copy_field(ui, pal, "Copy link", link, Kind::Primary);
    });
    !out.dismissed
}

/// Returns whether it stays open.
fn camera(ctx: &Context, pal: &Palette) -> bool {
    let sheet = Sheet::new("camera", "Link a device").close_icon();
    let out = sheet.show(ctx, pal, |ui| {
        let code = qr::encode(b"https://clarity.example/link#K7QM4RTX9P");
        ui.vertical_centered(|ui| {
            if let Some(code) = code {
                qr_card(ui, &code, 288.0, "QR code for linking a device");
            }
        });
    });
    !out.dismissed
}

/// Returns whether it stays open. It always finds the same.
fn find(ctx: &Context, pal: &Palette, query: &mut String) -> bool {
    let sheet = Sheet::new("find", "Search").width(560.0).finder();
    let out = sheet.show(ctx, pal, |ui| {
        ui.spacing_mut().item_spacing.y = 0.0;
        let names = ("Search", "Find a place or person");
        finder_field(ui, pal, query, names, false);
        hairline(ui, pal);
        finder_results(ui, pal, false, |ui| palette_rows(ui, pal));
    });
    !out.dismissed
}

/// Returns whether it stays open.
fn shortcuts(ctx: &Context, pal: &Palette) -> bool {
    let sheet = Sheet::new("shortcuts", "Keyboard shortcuts").close_icon();
    let out = sheet.show(ctx, pal, |ui| {
        sheet_text(ui, pal, "They work everywhere except in a dialog.");
        ui.add_space(8.0);
        settings_group(ui, pal, None, |ui| {
            for index in 1..=20 {
                settings_row(ui, pal, &format!("Go to group {index}"), "", |ui| {
                    ui.add(plain(text(format!("Ctrl {index}"), 12.5, pal.text_dim)));
                });
            }
        });
    });
    !out.dismissed
}

fn remove(ctx: &Context, pal: &Palette, dialog: Dialog) -> Option<Dialog> {
    let failed = "Can't reach the server. Check your connection, then try again.";
    let question = Confirm::new(
        "remove",
        "Remove Mara from Weekend crew?",
        "Mara loses access to every channel and call. Their messages stay. They can come back with a \
         new invitation.",
        "Remove Mara",
    );
    let answer = question
        .danger()
        .busy(dialog == Dialog::Removing)
        .error((dialog == Dialog::Failed).then_some(failed))
        .show(ctx, pal);
    match answer {
        Some(Choice::Confirm) => Some(Dialog::Removing),
        Some(Choice::Cancel) => None,
        None => Some(dialog),
    }
}

/// Pieces of screens, to see how the parts look beside each other.
pub(super) fn together(ui: &mut Ui, pal: &Palette, code: &str) {
    ui.horizontal_top(|ui| {
        ui.spacing_mut().item_spacing.x = 0.0;
        rail(ui, pal);
        ui.add_space(8.0);
        sidebar(ui, pal, |ui| {
            call_panel(ui, pal);
            hairline(ui, pal);
            you_card(ui, pal, code);
        });
        ui.add_space(16.0);
        ui.vertical(|ui| {
            ui.set_width(ui.available_width().min(680.0));
            conversation(ui, pal);
            ui.add_space(16.0);
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 12.0;
                for state in [State::Rest, State::Hover, State::Focus] {
                    picture(ui, pal, state);
                }
            });
        });
    });
}

/// One tile per group. The kit has no part for these, because nothing else looks like them.
fn rail(ui: &mut Ui, pal: &Palette) {
    let groups = [
        ("Weekend crew", true, false, Badge::None),
        ("Board games", false, true, Badge::Mention(3)),
        ("Family", false, false, Badge::None),
    ];
    Frame::NONE.fill(pal.panel).inner_margin(10).show(ui, |ui| {
        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = 8.0;
            for (name, current, unread, badge) in groups {
                let (rect, response) = ui.allocate_exact_size(Vec2::splat(44.0), Sense::click());
                response.widget_info(|| {
                    WidgetInfo::selected(WidgetType::SelectableLabel, true, current, name)
                });
                let (fill, color) = if current {
                    (pal.accent, pal.on_accent)
                } else {
                    (pal.raised, pal.text_bright)
                };
                let painter = ui.painter();
                painter.rect_filled(rect, CornerRadius::same(12), fill);
                let letters = crate::ui::initials(name);
                let galley = painter.layout_no_wrap(letters, FontId::new(15.0, bold()), color);
                painter.galley(rect.center() - galley.size() / 2.0, galley, color);
                let bar = if current { 28.0 } else { 8.0 };
                if current || unread {
                    let at = pos2(rect.left() - 8.0, rect.center().y);
                    let bar = Rect::from_center_size(at, vec2(4.0, bar));
                    painter.rect_filled(bar, CornerRadius::same(2), pal.text_bright);
                }
                let corner = rect.right_bottom() - Vec2::splat(6.0);
                paint_badge(ui, pal, corner, badge, Some(pal.panel));
                focus_ring(ui, rect, 12.0, &response);
                tooltip(response, pal, name, None);
            }
        });
    });
}

fn call_panel(ui: &mut Ui, pal: &Palette) {
    Frame::NONE.inner_margin(8).show(ui, |ui| {
        ui.spacing_mut().item_spacing.y = 2.0;
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 6.0;
            icons::show(ui, Icon::Signal, 16.0, pal.green);
            ui.add(plain(strong("Connected", 12.5, pal.green)));
        });
        let place = text("Lounge, Weekend crew", 12.5, pal.text_muted);
        ui.add(plain(place).truncate());
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 8.0;
            IconButton::new(Icon::MicOff, "Unmute")
                .kind(Kind::Danger)
                .shortcut("Ctrl Shift M")
                .show(ui, pal);
            IconButton::new(Icon::Headphones, "Deafen")
                .kind(Kind::Neutral)
                .shortcut("Ctrl Shift D")
                .show(ui, pal);
            IconButton::new(Icon::ShareScreen, "Share screen")
                .kind(Kind::Neutral)
                .show(ui, pal);
            IconButton::new(Icon::LeaveCall, "Leave call")
                .kind(Kind::Danger)
                .show(ui, pal);
        });
    });
}

fn you_card(ui: &mut Ui, pal: &Palette, code: &str) {
    Frame::NONE.inner_margin(8).show(ui, |ui| {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 8.0;
            avatar_with(ui, pal, 36.0, "Jamie", Presence::Online);
            ui.vertical(|ui| {
                ui.set_width(ui.available_width() - 40.0);
                ui.spacing_mut().item_spacing.y = 0.0;
                ui.add(plain(strong("Jamie", 13.5, pal.text_bright)).truncate());
                copy_text(ui, pal, "Copy friend code", code);
            });
            IconButton::new(Icon::Settings, "Settings")
                .shortcut("Ctrl ,")
                .show(ui, pal);
        });
    });
}

fn conversation(ui: &mut Ui, pal: &Palette) {
    ui.spacing_mut().item_spacing.y = 0.0;
    channel_header(ui, pal, "general", false);
    ui.add_space(20.0);
    message(
        ui,
        pal,
        "Mara Kovacs",
        "Same time on Saturday? I found the expansion, so we can finally play with five.",
        State::Rest,
    );
    message(
        ui,
        pal,
        "Dan Reyes",
        "Yes. I'll share my screen for the map again, it was much easier to follow that way than \
         passing the box around.",
        State::Hover,
    );
    message(ui, pal, "June Tan", "Count me in.", State::Focus);
}

/// A message as a screen would draw it. The kit adds the toolbar, the ring and the tooltip.
fn message(ui: &mut Ui, pal: &Palette, name: &str, body: &str, state: State) {
    ui.push_id(name, |ui| {
        let below = ui.painter().add(Shape::Noop);
        let content = Frame::NONE
            .inner_margin(Margin::symmetric(16, 6))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal_top(|ui| {
                    ui.spacing_mut().item_spacing.x = 12.0;
                    avatar_with(ui, pal, 36.0, name, Presence::None);
                    ui.vertical(|ui| {
                        ui.spacing_mut().item_spacing = vec2(8.0, 2.0);
                        ui.horizontal(|ui| {
                            ui.add(plain(strong(name, 14.0, pal.text_bright)));
                            time(ui, pal, state == State::Focus);
                        });
                        ui.add(Label::new(text(body, 14.5, pal.text)).wrap());
                    });
                });
            })
            .response;
        let id = content.id.with("message");
        let over = ui.interact(content.rect, id, Sense::focusable_noninteractive());
        over.widget_info(|| {
            WidgetInfo::labeled(WidgetType::Label, true, format!("{name}: {body}"))
        });
        pose(ui, state, |ui| {
            if shows_tools(ui, &over) {
                let lifted = Shape::rect_filled(over.rect, 8.0, pal.card);
                ui.painter().set(below, lifted);
            }
            focus_ring(ui, over.rect.shrink(4.0), 8.0, &over);
            hover_tools(ui, pal, &over, 20.0, |ui| {
                live(ui, |ui| message_tools(ui, pal));
            });
        });
    });
}

/// The whole date is one hover away.
fn time(ui: &mut Ui, pal: &Palette, tip: bool) {
    let label = plain(text("14:02", 11.5, pal.text_dim)).sense(Sense::hover());
    let whole = "Saturday, December 19 at 14:02";
    if tip {
        tipped(ui, |ui| tooltip(ui.add(label), pal, whole, None));
    } else {
        tooltip(ui.add(label), pal, whole, None);
    }
}

fn message_tools(ui: &mut Ui, pal: &Palette) {
    for (icon, label) in [
        (Icon::AddReaction, "Add a reaction"),
        (Icon::Reply, "Reply"),
    ] {
        IconButton::new(icon, label).size(28.0).show(ui, pal);
    }
    let more = IconButton::new(Icon::More, "More").size(28.0).show(ui, pal);
    menu(ui, pal, &more, |ui| {
        menu_item(ui, pal, Some(Icon::Copy), "Copy text");
        menu_item(ui, pal, Some(Icon::Pencil), "Edit");
        menu_separator(ui, pal);
        menu_danger(ui, pal, Some(Icon::Trash), "Delete");
    });
}

/// A shared screen, with controls that show while someone may want them.
fn picture(ui: &mut Ui, pal: &Palette, state: State) {
    ui.push_id(state as u8, |ui| {
        let (rect, response) = ui.allocate_exact_size(vec2(208.0, 124.0), Sense::click());
        response
            .widget_info(|| WidgetInfo::labeled(WidgetType::Button, true, "Watch Mara's screen"));
        ui.painter()
            .rect_filled(rect, CornerRadius::same(11), pal.stage);
        let middle = Rect::from_center_size(rect.center(), Vec2::splat(24.0));
        icons::paint(ui, Icon::Monitor, middle, pal.text_faint);
        let top = Rect::from_min_size(rect.min + Vec2::splat(8.0), vec2(120.0, 18.0));
        live_pill(&mut ui.new_child(UiBuilder::new().max_rect(top)), pal);
        pose(ui, state, |ui| {
            // Always made, so that what follows keeps its ids.
            let bar = Rect::from_min_max(pos2(rect.left(), rect.bottom() - 36.0), rect.max);
            let layout = Layout::left_to_right(Align::Center);
            let mut bar = ui.new_child(
                UiBuilder::new()
                    .max_rect(bar.shrink2(vec2(4.0, 0.0)))
                    .layout(layout),
            );
            bar.spacing_mut().item_spacing.x = 0.0;
            if shows_tools(ui, &response) {
                live(&mut bar, |ui| {
                    for (icon, label) in [
                        (Icon::Speaker, "Volume"),
                        (Icon::Popout, "Pop out"),
                        (Icon::Expand, "Full screen"),
                        (Icon::Close, "Stop watching"),
                    ] {
                        IconButton::new(icon, label).show(ui, pal);
                    }
                });
            }
            focus_ring(ui, rect, 11.0, &response);
        });
    });
}
