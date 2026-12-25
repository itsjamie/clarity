//! Buttons, form fields and settings.

use egui::{Frame, Ui, vec2};

use super::{Gallery, LONG, STATES, State, pose, surfaces, tipped};
use crate::{
    icons::Icon,
    theme::Palette,
    ui::{
        Actions, Badge, Button, CopyButton, Field, IconButton, Kind, Presence, Select,
        SettingsGroup, SettingsRow, Size, card_pair, copy_code, page_title, plain, search_field,
        segmented, settings_block, settings_field, settings_group, settings_row, settings_switch,
        slider, strong, text, wrapped,
    },
};

impl Gallery {
    pub(super) fn buttons(&mut self, ui: &mut Ui, pal: &Palette) {
        every_state(ui, pal);
        ui.add_space(20.0);
        ui.horizontal(|ui| {
            ui.set_min_height(Size::Large.height());
            for (label, size) in [
                ("Compact", Size::Compact),
                ("Regular", Size::Regular),
                ("Large", Size::Large),
            ] {
                Button::primary(label).size(size).show(ui, pal);
                Button::neutral(label)
                    .size(size)
                    .icon(Icon::Plus)
                    .show(ui, pal);
                IconButton::new(Icon::More, label)
                    .size(size.height())
                    .kind(Kind::Neutral)
                    .show(ui, pal);
                ui.add_space(12.0);
            }
        });
        ui.add_space(12.0);
        ui.horizontal(|ui| {
            Button::neutral("All messages")
                .icon(Icon::Bell)
                .show(ui, pal);
            for badge in [
                Badge::Unread(3),
                Badge::Mention(12),
                Badge::Mention(140),
                Badge::Dot,
                Badge::Room,
            ] {
                IconButton::new(Icon::Chat, "Chat")
                    .badge(badge)
                    .show(ui, pal);
            }
            ui.add_space(12.0);
            IconButton::new(Icon::Close, "Close")
                .size(28.0)
                .show(ui, pal);
            let save = Button::primary("Save").busy(self.busy).show(ui, pal);
            if save.clicked() {
                self.busy = true;
            }
            ui.allocate_ui(vec2(180.0, 32.0), |ui| {
                Button::neutral(LONG).icon(Icon::Hash).show(ui, pal);
            });
            ui.allocate_ui(vec2(180.0, 32.0), |ui| {
                Button::primary("Full width").full_width().show(ui, pal);
            });
        });
        ui.add_space(20.0);
        surfaces(ui, pal, |ui| on_a_surface(ui, pal));
        ui.add_space(20.0);
        tips(ui, pal);
    }

    pub(super) fn forms(&mut self, ui: &mut Ui, pal: &Palette) {
        ui.horizontal_top(|ui| {
            ui.spacing_mut().item_spacing.x = 32.0;
            ui.vertical(|ui| {
                ui.set_width(320.0);
                ui.spacing_mut().item_spacing.y = 16.0;
                self.fields(ui, pal);
            });
            ui.vertical(|ui| {
                ui.set_width(240.0);
                ui.spacing_mut().item_spacing.y = 12.0;
                self.searches(ui, pal);
            });
            ui.vertical(|ui| {
                ui.set_width(400.0);
                ui.spacing_mut().item_spacing.y = 12.0;
                self.choices(ui, pal);
            });
        });
    }

    fn fields(&mut self, ui: &mut Ui, pal: &Palette) {
        Field::new("Group name", &mut self.name)
            .limit(40)
            .show(ui, pal);
        Field::new("Friend code", &mut self.query)
            .hint("clr-XXXX-XXXX")
            .mono()
            .show(ui, pal);
        pose(ui, State::Focus, |ui| {
            Field::new("Focused", &mut self.name).show(ui, pal);
        });
        Field::new("Invitation", &mut self.code)
            .mono()
            .error(Some("That code has expired. Ask for a new one."))
            .show(ui, pal);
        Field::new("Password", &mut self.note)
            .secret()
            .hint("Optional")
            .help("People need it as well as the link.")
            .show(ui, pal);
        ui.add_enabled_ui(false, |ui| {
            Field::new("Turned off", &mut self.name).show(ui, pal);
        });
    }

    fn searches(&mut self, ui: &mut Ui, pal: &Palette) {
        search_field(ui, pal, &mut self.query, "Search messages");
        search_field(ui, pal, &mut self.search, "Search people");
        pose(ui, State::Focus, |ui| {
            ui.push_id("focus", |ui| {
                search_field(ui, pal, &mut self.note, "Search")
            });
        });
        let raised = Frame::NONE.fill(pal.raised).corner_radius(11);
        raised.inner_margin(12).show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 12.0;
            Field::new("On raised", &mut self.name).show(ui, pal);
            ui.push_id("raised", |ui| {
                search_field(ui, pal, &mut self.query, "Search")
            });
        });
        // A small form on a page: its title names the field, and nothing needs cancelling.
        let card = Frame::NONE.fill(pal.card).corner_radius(11);
        card.stroke(egui::Stroke::new(1.0, pal.border_soft))
            .inner_margin(16)
            .show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 12.0;
                ui.add(plain(strong("Join a group", 15.0, pal.text_bright)));
                Field::new("Invitation link or code", &mut self.query)
                    .hint("Paste it here")
                    .hide_label()
                    .show(ui, pal);
                Actions::new("Join group")
                    .without_cancel()
                    .enabled(!self.query.is_empty())
                    .show(ui, pal);
            });
    }

    fn choices(&mut self, ui: &mut Ui, pal: &Palette) {
        let modes = [(0, "All"), (1, "Mentions"), (2, "Muted")];
        if let Some(mode) = segmented(ui, pal, "Notifications", &modes, self.mode) {
            self.mode = mode;
        }
        ui.add_enabled_ui(false, |ui| {
            ui.push_id("off", |ui| segmented(ui, pal, "Theme", &modes[..2], 1));
        });
        let qualities = [(0, "Smooth motion"), (1, "Sharp text"), (2, LONG)];
        if let Some(quality) = Select::new("Quality").show(ui, pal, &qualities, self.quality) {
            self.quality = quality;
        }
        for state in [State::Hover, State::Focus, State::Off] {
            pose(ui, state, |ui| {
                ui.push_id(state as u8, |ui| {
                    Select::new("Microphone")
                        .width(260.0)
                        .show(ui, pal, &qualities, 2);
                });
            });
        }
        Select::new("Speaker")
            .large()
            .width(260.0)
            .empty("Choose a speaker")
            .show(ui, pal, &qualities, 9);
        ui.scope(|ui| {
            ui.set_width(260.0);
            let spoken = format!("{}%", self.volume);
            slider(
                ui,
                pal,
                "Volume",
                &mut self.volume,
                0.0..=200.0,
                5.0,
                &spoken,
            );
            pose(ui, State::Focus, |ui| {
                slider(ui, pal, "Volume", &mut 0.0, 0.0..=1.0, 0.1, "0%");
            });
            ui.add_enabled_ui(false, |ui| {
                slider(ui, pal, "Volume", &mut 0.5, 0.0..=1.0, 0.1, "50%");
            });
        });
    }

    pub(super) fn settings(&mut self, ui: &mut Ui, pal: &Palette) {
        ui.vertical(|ui| {
            ui.set_width(ui.available_width().min(640.0));
            page_title(
                ui,
                pal,
                "Voice and audio",
                "How you sound in calls and rooms.",
            );
            ui.add_space(16.0);
            settings_group(ui, pal, Some("Devices"), |ui| self.devices(ui, pal));
            ui.add_space(24.0);
            settings_group(ui, pal, Some("Notifications"), |ui| self.notices(ui, pal));
            ui.add_space(24.0);
            SettingsGroup::new()
                .title("People")
                .note("What is true of the whole group stands below it.")
                .busy(true)
                .show(ui, pal, |ui| self.people(ui, pal));
            ui.add_space(24.0);
            settings_group(ui, pal, None, |ui| {
                let about = "You need a new invitation to come back.";
                settings_row(ui, pal, "Leave group", about, |ui| {
                    Button::danger("Leave group").show(ui, pal);
                });
            });
            ui.add_space(24.0);
            card_pair(ui, pal, |ui, at| {
                let words = [
                    "Join a group.",
                    "Create a group. You own it and decide who joins.",
                ];
                wrapped(ui, text(words[at], 14.0, pal.text));
            });
        });
    }

    fn people(&mut self, ui: &mut Ui, pal: &Palette) {
        let you = SettingsRow::new("Mara").avatar("Mara", Presence::Online);
        you.you(true).code("clr-K7QD-9FXM").show(ui, pal, |ui| {
            IconButton::new(Icon::More, "More for Mara").show(ui, pal);
        });
        let typed = Field::new("Your name", &mut self.name).help("Everyone in the group sees it.");
        settings_field(ui, pal, typed);
        let typed = Field::new("Your status", &mut self.note).error(Some("Use fewer words."));
        settings_field(ui, pal, typed);
        let row = SettingsRow::new("Dan").avatar("Dan", Presence::None);
        let row = row.sub("In Weekend crew").code("clr-STUV-WXYZ");
        row.show(ui, pal, |_| {});
        let row = SettingsRow::new("general").icon(Icon::Hash);
        row.edit(ui, pal, Field::new("Name", &mut self.name), |ui| {
            Button::primary("Save").show(ui, pal);
            Button::ghost("Cancel").show(ui, pal);
        });
        let row = SettingsRow::new("clarity.example").icon_colored(Icon::Server, pal.green);
        row.sub("Connected").show(ui, pal, |_| {});
        settings_block(ui, pal, |ui| {
            let code = "7f3a9c04d1e25b68".repeat(4);
            copy_code(ui, pal, "Copy recovery code", &code, Kind::Neutral);
        });
        let row = SettingsRow::error("The server didn't answer.").icon(Icon::Warning);
        row.show(ui, pal, |ui| {
            Button::neutral("Try again").show(ui, pal);
        });
    }

    fn devices(&mut self, ui: &mut Ui, pal: &Palette) {
        let devices = [
            (0, "Default microphone"),
            (1, "Studio Display microphone"),
            (2, LONG),
        ];
        settings_row(ui, pal, "Microphone", "", |ui| {
            let select = Select::new("Microphone").width(240.0);
            if let Some(next) = select.show(ui, pal, &devices, self.quality) {
                self.quality = next;
            }
        });
        let about = "Raise it if people say you are quiet.";
        settings_row(ui, pal, "Input volume", about, |ui| {
            ui.set_width(200.0);
            let spoken = format!("{}%", self.volume);
            slider(
                ui,
                pal,
                "Input volume",
                &mut self.volume,
                0.0..=200.0,
                5.0,
                &spoken,
            );
        });
        let about = "You hear yourself for five seconds.";
        settings_row(ui, pal, "Test your microphone", about, |ui| {
            Button::neutral("Start test").show(ui, pal);
        });
    }

    fn notices(&mut self, ui: &mut Ui, pal: &Palette) {
        let about = "Friends see a green dot while Clarity Share is open.";
        if let Some(on) = settings_switch(ui, pal, "Show me as online", about, self.on) {
            self.on = on;
        }
        pose(ui, State::Focus, |ui| {
            settings_switch(ui, pal, "Focused", "", true);
        });
        ui.add_enabled_ui(false, |ui| {
            let about = "Turn on notifications first.";
            settings_switch(ui, pal, "Play a sound", about, false);
        });
        settings_row(ui, pal, "Group messages", "", |ui| {
            let modes = [(0, "All"), (1, "Mentions"), (2, "Off")];
            if let Some(mode) = segmented(ui, pal, "Group messages", &modes, self.mode) {
                self.mode = mode;
            }
        });
        settings_row(
            ui,
            pal,
            "Your friend code, which is long enough to need a second line here",
            "Anyone who has it can ask to be your friend. It says nothing about your messages, \
             your groups or where you are.",
            |ui| {
                CopyButton::new("Copy", &self.code).show(ui, pal);
            },
        );
        settings_block(ui, pal, |ui| {
            ui.add(plain(text(
                "Anything else goes in a block.",
                13.5,
                pal.text,
            )));
            Field::new("Nickname", &mut self.name).show(ui, pal);
        });
    }
}

fn every_state(ui: &mut Ui, pal: &Palette) {
    let button = |button: Button, state, ui: &mut Ui| {
        button.busy(state == State::Busy).show(ui, pal);
    };
    let icon = |button: IconButton, state, ui: &mut Ui| {
        button.busy(state == State::Busy).show(ui, pal);
    };
    table(
        ui,
        pal,
        116.0,
        &[
            ("Primary", &|ui, state| {
                button(Button::primary("Share screen"), state, ui);
            }),
            ("Neutral", &|ui, state| {
                button(Button::neutral("Copy link").icon(Icon::Link), state, ui);
            }),
            ("Ghost", &|ui, state| {
                button(Button::ghost("Decline"), state, ui);
            }),
            ("Quiet", &|ui, state| {
                let access = Button::new("Friends only").icon(Icon::Lock);
                button(access.kind(Kind::Quiet), state, ui);
            }),
            ("Danger", &|ui, state| {
                button(Button::danger("Leave call"), state, ui);
            }),
            ("Danger solid", &|ui, state| {
                button(Button::new("Remove").kind(Kind::DangerSolid), state, ui);
            }),
            ("Icon", &|ui, state| {
                icon(IconButton::new(Icon::Settings, "Settings"), state, ui);
                let bell = IconButton::new(Icon::Bell, "Notifications");
                icon(bell.kind(Kind::Neutral), state, ui);
            }),
            ("Toggle", &|ui, state| {
                let people = IconButton::new(Icon::People, "Members");
                icon(people.pressed(true), state, ui);
                let pointers = IconButton::new(Icon::Pointer, "Pointers");
                icon(pointers.pressed(false), state, ui);
            }),
            (CALL_BAR, &|ui, state| {
                let mute = IconButton::new(Icon::Mic, "Mute").size(44.0);
                icon(mute.kind(Kind::Neutral), state, ui);
                let unmute = IconButton::new(Icon::MicOff, "Unmute").size(44.0);
                icon(unmute.kind(Kind::Danger), state, ui);
            }),
        ],
    );
}

const CALL_BAR: &str = "Call bar";

fn on_a_surface(ui: &mut Ui, pal: &Palette) {
    ui.horizontal(|ui| {
        Button::primary("Join").show(ui, pal);
        Button::neutral("Message").show(ui, pal);
        Button::ghost("Ignore").show(ui, pal);
    });
    ui.horizontal(|ui| {
        Button::danger("Leave").show(ui, pal);
        Button::new("Delete").kind(Kind::DangerSolid).show(ui, pal);
        Button::neutral("Off").enabled(false).show(ui, pal);
    });
    ui.horizontal(|ui| {
        IconButton::new(Icon::Star, "Pin").show(ui, pal);
        IconButton::new(Icon::Star, "Pin")
            .kind(Kind::Neutral)
            .show(ui, pal);
        IconButton::new(Icon::Bell, "Alerts")
            .badge(Badge::Mention(2))
            .show(ui, pal);
        pose(ui, State::Hover, |ui| {
            IconButton::new(Icon::Trash, "Delete").show(ui, pal);
        });
        pose(ui, State::Focus, |ui| {
            IconButton::new(Icon::Reply, "Reply").show(ui, pal);
        });
        IconButton::new(Icon::StarFilled, "Unpin")
            .color(pal.amber)
            .show(ui, pal);
    });
}

/// What a control says about itself after a moment.
fn tips(ui: &mut Ui, pal: &Palette) {
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 120.0;
        tipped(ui, |ui| {
            IconButton::new(Icon::Mic, "Mute")
                .shortcut("Ctrl Shift M")
                .show(ui, pal);
        });
        tipped(ui, |ui| {
            Button::neutral("Search").shortcut("Ctrl K").show(ui, pal);
        });
        tipped(ui, |ui| {
            Button::primary("Create group")
                .enabled(false)
                .hint(
                    "Only the owner of this server can create groups. Ask them for an invitation.",
                )
                .show(ui, pal);
        });
        IconButton::new(Icon::Trash, "Delete")
            .enabled(false)
            .show(ui, pal);
    });
    ui.add_space(64.0);
}

/// One row of a [`table`]: what it is, and how to draw it in a state.
type Line<'a> = (&'a str, &'a dyn Fn(&mut Ui, State));

/// Every state of a few controls, one column per state.
fn table(ui: &mut Ui, pal: &Palette, cell: f32, lines: &[Line]) {
    const LABEL: f32 = 92.0;
    ui.scope(|ui| {
        ui.spacing_mut().item_spacing = vec2(8.0, 8.0);
        // Switches have no busy state.
        let states = &STATES[..if cell < 80.0 { 5 } else { 6 }];
        ui.horizontal(|ui| {
            ui.add_space(LABEL + 8.0);
            for (_, name) in states {
                ui.allocate_ui_with_layout(vec2(cell, 16.0), *ui.layout(), |ui| {
                    ui.set_min_width(cell);
                    ui.add(plain(text(*name, 11.5, pal.text_dim)));
                });
            }
        });
        for (label, draw) in lines {
            ui.horizontal(|ui| {
                let height = if *label == CALL_BAR { 44.0 } else { 32.0 };
                ui.allocate_ui_with_layout(vec2(LABEL, height), *ui.layout(), |ui| {
                    ui.set_min_width(LABEL);
                    ui.add(plain(text(*label, 12.5, pal.text_muted)));
                });
                for (state, _) in states {
                    ui.allocate_ui_with_layout(vec2(cell, height), *ui.layout(), |ui| {
                        ui.set_min_width(cell);
                        pose(ui, *state, |ui| draw(ui, *state));
                    });
                }
            });
        }
    });
}
