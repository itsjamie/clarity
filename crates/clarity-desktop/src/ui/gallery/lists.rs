//! Rows, people, icons, menus and popovers.

use egui::{Frame, Rect, Response, Ui, UiBuilder, Vec2, vec2};

use super::{Gallery, LONG, STATES, State, live, pose, sidebar, surfaces};
use crate::{
    icons::{self, Icon},
    theme::Palette,
    ui::{
        Badge, Button, ChipLook, CopyButton, Field, IconButton, Kind, MenuItem, NavRow, Offer,
        Pointed, Presence, Select, Size, avatar_with, chip, close_layer, context_menu,
        emoji_button, hairline, keyed, link, live_pill, menu, menu_check, menu_danger,
        menu_heading, menu_item, menu_separator, open_menu, open_popover, plain, popover, section,
        slider, status_icon, strong, suggest, switch_row, tag, text,
    },
};

pub(super) fn rows(ui: &mut Ui, pal: &Palette) {
    ui.horizontal_top(|ui| {
        ui.spacing_mut().item_spacing.x = 16.0;
        sidebar(ui, pal, |ui| home_sidebar(ui, pal));
        sidebar(ui, pal, |ui| group_sidebar(ui, pal));
        sidebar(ui, pal, |ui| row_states(ui, pal));
        ui.vertical(|ui| {
            ui.set_width(330.0);
            let results = Frame::NONE.fill(pal.raised).corner_radius(11);
            results.inner_margin(6).show(ui, |ui| palette_rows(ui, pal));
            ui.add_space(16.0);
            friend_rows(ui, pal);
        });
    });
}

fn row_tools(pal: &Palette) -> impl FnOnce(&mut Ui) + '_ {
    move |ui| {
        live(ui, |ui| {
            IconButton::new(Icon::Star, "Pin").size(24.0).show(ui, pal);
            IconButton::new(Icon::More, "More").size(24.0).show(ui, pal);
        });
    }
}

fn plus(ui: &mut Ui, pal: &Palette, label: &str) -> Response {
    IconButton::new(Icon::Plus, label).size(24.0).show(ui, pal)
}

fn home_sidebar(ui: &mut Ui, pal: &Palette) {
    let person = |name, presence| NavRow::new(name).avatar(name, presence);
    NavRow::new("Home")
        .icon(Icon::Home)
        .selected(true)
        .show(ui, pal);
    NavRow::new("Friends")
        .icon(Icon::People)
        .badge(Badge::Mention(2))
        .show(ui, pal);
    ui.add_space(8.0);
    section(ui, pal, "Direct messages", |ui| {
        plus(ui, pal, "New message");
    });
    person("Priya Nair", Presence::None)
        .subtitle("Message request")
        .in_column()
        .unread(true)
        .badge(Badge::Mention(1))
        .show(ui, pal);
    person("Mara Kovacs", Presence::Online)
        .unread(true)
        .badge(Badge::Unread(3))
        .show(ui, pal);
    person("Dan Reyes", Presence::Online).show(ui, pal);
    person("June Tan", Presence::Offline)
        .dimmed(true)
        .caption("Ended")
        .show(ui, pal);
    ui.add_space(8.0);
    section(ui, pal, "Friends", |ui| {
        plus(ui, pal, "Add a friend");
    });
    person("Mara Kovacs", Presence::Online)
        .trailing(|ui| {
            Button::neutral("Join").size(Size::Compact).show(ui, pal);
        })
        .filled_end()
        .keep_trailing()
        .show(ui, pal);
    pose(ui, State::Hover, |ui| {
        person("Dan Reyes", Presence::Online)
            .trailing(row_tools(pal))
            .show(ui, pal);
    });
    person("Ade Okafor", Presence::Offline)
        .dimmed(true)
        .caption("2h ago")
        .show(ui, pal);
}

fn group_sidebar(ui: &mut Ui, pal: &Palette) {
    let channel = |name| NavRow::new(name).icon(Icon::Hash).id_salt(name);
    section(ui, pal, "Text channels", |ui| {
        plus(ui, pal, "Add a channel");
    });
    channel("general").selected(true).show(ui, pal);
    channel("plans")
        .unread(true)
        .badge(Badge::Mention(1))
        .show(ui, pal);
    channel("photos")
        .unread(true)
        .badge(Badge::Unread(120))
        .show(ui, pal);
    channel("music").show(ui, pal);
    channel("bots")
        .badge(Badge::Muted {
            unread: 12,
            mentions: 1,
        })
        .show(ui, pal);
    ui.add_space(8.0);
    section(ui, pal, "Voice channels", |ui| {
        plus(ui, pal, "Add a voice channel");
    });
    NavRow::new("Lounge")
        .icon_colored(Icon::Speaker, pal.green)
        .unread(true)
        .show(ui, pal);
    let people = [
        ("Mara Kovacs", Presence::Speaking, None),
        ("Dan Reyes", Presence::None, Some((Icon::MicOff, "Muted"))),
        (
            "Jamie",
            Presence::None,
            Some((Icon::HeadphonesOff, "Deafened")),
        ),
    ];
    for (name, presence, off) in people {
        NavRow::new(name)
            .avatar(name, presence)
            .size(Size::Compact)
            .indent(32.0)
            .you(name == "Jamie")
            .status(move |ui| match off {
                Some((icon, label)) => {
                    status_icon(ui, pal, icon, label, pal.text_dim);
                }
                None => {
                    live_pill(ui, pal);
                }
            })
            .show(ui, pal);
    }
    NavRow::new("Quiet room").icon(Icon::Speaker).show(ui, pal);
}

fn row_states(ui: &mut Ui, pal: &Palette) {
    let states = || STATES.iter().filter(|(state, _)| *state != State::Busy);
    for (state, label) in states() {
        pose(ui, *state, |ui| {
            NavRow::new(label)
                .icon(Icon::Hash)
                .trailing(row_tools(pal))
                .show(ui, pal);
        });
    }
    ui.add_space(8.0);
    for (state, label) in states() {
        pose(ui, *state, |ui| {
            NavRow::new(label)
                .avatar("Mara Kovacs", Presence::Online)
                .selected(true)
                .badge(Badge::Unread(4))
                .show(ui, pal);
        });
    }
    ui.add_space(8.0);
    NavRow::new(LONG)
        .icon(Icon::Hash)
        .unread(true)
        .badge(Badge::Mention(3))
        .show(ui, pal);
    NavRow::new(LONG)
        .avatar(LONG, Presence::Offline)
        .caption("3 days ago")
        .show(ui, pal);
    NavRow::new(LONG)
        .avatar(LONG, Presence::Online)
        .you(true)
        .show(ui, pal);
    pose(ui, State::Hover, |ui| {
        NavRow::new(LONG)
            .icon(Icon::Hash)
            .trailing(row_tools(pal))
            .show(ui, pal);
    });
}

/// What a finder shows below its field.
pub(super) fn palette_rows(ui: &mut Ui, pal: &Palette) {
    ui.spacing_mut().item_spacing.y = 2.0;
    pose(ui, State::Hover, |ui| {
        NavRow::new("general")
            .icon(Icon::Hash)
            .unread(true)
            .badge(Badge::Unread(2))
            .caption("Weekend crew")
            .result(false)
            .show(ui, pal);
    });
    NavRow::new("Mara Kovacs")
        .avatar("Mara Kovacs", Presence::Online)
        .caption("Friend")
        .result(false)
        .show(ui, pal);
    NavRow::new("Join Lounge")
        .icon_colored(Icon::Speaker, pal.green)
        .caption("Weekend crew, 3 here")
        .result(true)
        .show(ui, pal);
    NavRow::new("Create a room")
        .icon(Icon::ShareScreen)
        .caption("Ctrl N")
        .result(false)
        .show(ui, pal);
}

fn friend_rows(ui: &mut Ui, pal: &Palette) {
    let more = |ui: &mut Ui| {
        IconButton::new(Icon::More, "More").size(28.0).show(ui, pal);
    };
    NavRow::new("Mara Kovacs")
        .avatar("Mara Kovacs", Presence::Online)
        .subtitle("Sharing Display 1, 4 watching")
        .trailing(|ui| {
            Button::primary("Join").size(Size::Compact).show(ui, pal);
            more(ui);
        })
        .keep_trailing()
        .show(ui, pal);
    NavRow::new("Dan Reyes")
        .avatar("Dan Reyes", Presence::Offline)
        .subtitle("Last seen 2 hours ago")
        .trailing(|ui| {
            Button::neutral("Message").size(Size::Compact).show(ui, pal);
            more(ui);
        })
        .keep_trailing()
        .show(ui, pal);
    NavRow::new(LONG)
        .avatar(LONG, Presence::None)
        .subtitle("A second line that is also much too long to fit into this narrow list")
        .trailing(more)
        .keep_trailing()
        .show(ui, pal);
}

pub(super) fn people(ui: &mut Ui, pal: &Palette) {
    ui.spacing_mut().item_spacing.y = 20.0;
    for (presence, name) in [
        (Presence::None, "Jamie"),
        (Presence::Offline, "Dan Reyes"),
        (Presence::Online, "Mara Kovacs"),
        (Presence::Speaking, "W M"),
        (Presence::Online, "clr-ABCD-EFGH"),
    ] {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 20.0;
            for size in [20.0, 24.0, 32.0, 36.0, 48.0, 72.0, 96.0] {
                avatar_with(ui, pal, size, name, presence);
            }
        });
    }
    surfaces(ui, pal, |ui| {
        ui.horizontal(|ui| {
            for (name, presence) in [
                ("Mara Kovacs", Presence::Online),
                ("Dan Reyes", Presence::Offline),
                ("June Tan", Presence::Speaking),
                ("Ade", Presence::None),
            ] {
                avatar_with(ui, pal, 36.0, name, presence);
            }
        });
        ui.horizontal(|ui| {
            live_pill(ui, pal);
            tag(ui, pal, "Request");
            tag(ui, pal, "Owner");
            status_icon(ui, pal, Icon::Crown, "Owner", pal.text_dim);
            status_icon(ui, pal, Icon::MicOff, "Muted", pal.text_dim);
        });
    });
    in_a_conversation(ui, pal);
}

/// A name that opens a card, reactions, emoji, and what lies over a list.
fn in_a_conversation(ui: &mut Ui, pal: &Palette) {
    for (state, name) in STATES {
        if state == State::Busy {
            continue;
        }
        keyed(ui, name, |ui| {
            ui.horizontal(|ui| {
                ui.set_min_height(36.0);
                ui.spacing_mut().item_spacing.x = 12.0;
                pose(ui, state, |ui| {
                    let person = strong("Mara Kovacs", 14.0, pal.text_bright);
                    link(ui, pal, person, "Profile of Mara Kovacs");
                    let mine = ChipLook {
                        on: true,
                        ..ChipLook::default()
                    };
                    let waits = ChipLook {
                        waits: true,
                        ..mine
                    };
                    for (emoji, count, name, look) in [
                        ("👍", 2, "Thumbs up, 2", ChipLook::default()),
                        ("🎉", 3, "Party popper, 3", mine),
                        ("😮", 1, "Face with open mouth, 1", waits),
                    ] {
                        chip(ui, pal, emoji, (&format!("{emoji} {count}"), name), look);
                    }
                    emoji_button(ui, pal, 36.0, "😀", "Grin", false);
                    emoji_button(ui, pal, 36.0, "😎", "Cool", true);
                    let latest = Button::neutral("Jump to latest").icon(Icon::ArrowDown);
                    latest.floating().show(ui, pal);
                });
                ui.add(plain(text(name, 12.0, pal.text_dim)));
            });
        });
    }
}

pub(super) fn icons(ui: &mut Ui, pal: &Palette) {
    let cell = vec2(118.0, 72.0);
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = vec2(8.0, 8.0);
        for icon in Icon::ALL {
            ui.allocate_ui(cell, |ui| {
                ui.set_min_size(cell);
                ui.vertical_centered(|ui| {
                    ui.horizontal(|ui| {
                        ui.set_min_height(32.0);
                        for size in [16.0, 18.0, 24.0, 32.0] {
                            icons::show(ui, *icon, size, pal.text);
                        }
                    });
                    ui.add(plain(text(icon.name(), 11.5, pal.text_dim)));
                });
            });
        }
    });
}

impl Gallery {
    pub(super) fn menus(&mut self, ui: &mut Ui, pal: &Palette) {
        ui.horizontal(|ui| {
            let more = IconButton::new(Icon::More, "More")
                .kind(Kind::Neutral)
                .show(ui, pal);
            menu(ui, pal, &more, |ui| self.group_menu(ui, pal));
            if self.opens("group", true) {
                open_menu(&more);
            }
            ui.add_space(260.0);
            let bell = Button::neutral("Notifications")
                .icon(Icon::Bell)
                .show(ui, pal);
            menu(ui, pal, &bell, |ui| self.notice_menu(ui, pal));
            if self.opens("notices", false) {
                open_menu(&bell);
            }
            ui.add_space(60.0);
            let list = Button::neutral("Long list").show(ui, pal);
            menu(ui, pal, &list, |ui| {
                menu_item(ui, pal, None, LONG);
                for index in 2..=40 {
                    menu_item(ui, pal, None, &format!("Channel {index}"));
                }
            });
            if self.opens("list", false) {
                open_menu(&list);
            }
            let row = NavRow::new("Right click me").icon(Icon::Hash).show(ui, pal);
            context_menu(ui, pal, &row, |ui| {
                menu_item(ui, pal, Some(Icon::Star), "Pin");
                menu_item(ui, pal, Some(Icon::Copy), "Copy friend code");
                menu_separator(ui, pal);
                menu_danger(ui, pal, Some(Icon::PersonRemove), "Remove friend");
            });
        });
        ui.add_space(320.0);
        ui.horizontal(|ui| {
            posed_menu(ui, pal, "Rest and hover", State::Hover);
            posed_menu(ui, pal, "Pressed", State::Pressed);
            posed_menu(ui, pal, "Focus", State::Focus);
        });
        ui.add_space(8.0);
        self.open_select(ui, pal);
        self.corner_menu(ui, pal);
    }

    fn group_menu(&mut self, ui: &mut Ui, pal: &Palette) {
        menu_item(ui, pal, Some(Icon::PersonAdd), "Invite people");
        menu_item(ui, pal, Some(Icon::Settings), "Group settings");
        MenuItem::new("Search")
            .icon(Icon::Search)
            .caption("Ctrl F")
            .show(ui, pal);
        if menu_check(ui, pal, self.on, "Show me as online").clicked() {
            self.on = !self.on;
        }
        MenuItem::new("Mark all read").enabled(false).show(ui, pal);
        menu_separator(ui, pal);
        menu_danger(ui, pal, Some(Icon::Leave), "Leave group");
    }

    fn notice_menu(&mut self, ui: &mut Ui, pal: &Palette) {
        menu_heading(ui, pal, "Notify me about");
        for (mode, label) in ["All messages", "Mentions only", "Nothing"]
            .into_iter()
            .enumerate()
        {
            if menu_check(ui, pal, self.mode == mode, label).clicked() {
                self.mode = mode;
            }
        }
        menu_separator(ui, pal);
        if menu_check(ui, pal, self.on, "Play a sound").clicked() {
            self.on = !self.on;
        }
    }

    fn open_select(&mut self, ui: &mut Ui, pal: &Palette) {
        // The next widget is the trigger.
        let trigger = ui.next_auto_id();
        let devices = [
            (0, "Default microphone"),
            (1, "Studio Display microphone"),
            (2, LONG),
        ];
        let select = Select::new("Microphone").width(220.0);
        if let Some(next) = select.show(ui, pal, &devices, self.quality) {
            self.quality = next;
        }
        if self.opens("select", false)
            && let Some(trigger) = ui.ctx().read_response(trigger)
        {
            open_menu(&trigger);
        }
    }

    fn corner_menu(&mut self, ui: &mut Ui, pal: &Palette) {
        let window = ui.ctx().content_rect();
        let corner =
            Rect::from_min_size(window.right_bottom() - vec2(48.0, 48.0), Vec2::splat(32.0));
        let mut ui = ui.new_child(UiBuilder::new().max_rect(corner));
        ui.set_clip_rect(window);
        let button = IconButton::new(Icon::Plus, "In the corner")
            .kind(Kind::Neutral)
            .show(&mut ui, pal);
        menu(&mut ui, pal, &button, |ui| {
            menu_item(ui, pal, Some(Icon::Attach), "Attach a file");
            menu_item(ui, pal, Some(Icon::Gif), "Add a GIF");
        });
        if self.opens("corner", false) {
            open_menu(&button);
        }
    }

    pub(super) fn popovers(&mut self, ui: &mut Ui, pal: &Palette) {
        ui.horizontal(|ui| {
            let audio = IconButton::new(Icon::Settings, "Audio settings")
                .size(44.0)
                .kind(Kind::Neutral)
                .show(ui, pal);
            popover(ui, pal, &audio, 300.0, |ui| self.audio(ui, pal));
            if self.opens("audio", true) {
                open_popover(&audio);
            }
            ui.add_space(300.0);
            let person = NavRow::new("Mara Kovacs")
                .avatar("Mara Kovacs", Presence::Online)
                .show(ui, pal);
            popover(ui, pal, &person, 260.0, |ui| profile(ui, pal, &self.code));
            if self.opens("person", false) {
                open_popover(&person);
            }
        });
        ui.add_space(320.0);
        self.mention(ui, pal);
    }

    /// The people that a message box offers. `kit.popover.people` opens the list.
    fn mention(&mut self, ui: &mut Ui, pal: &Palette) {
        let field = Field::new("Message", &mut self.note).hint("Type @");
        let field = field.show(ui, pal);
        if self.opens("people", false) {
            self.note.push('@');
        }
        if !self.note.ends_with('@') {
            return;
        }
        let offers = [
            ("Mara Kovacs", None),
            ("Dan Reyes", Some("Friend")),
            (LONG, None),
        ];
        let offers = offers.map(|(name, detail)| Offer {
            key: name,
            name,
            emoji: None,
            detail,
        });
        match suggest(ui, pal, &field, field.rect, "People", &offers, self.mode) {
            Some(Pointed::Over(place)) => self.mode = place,
            Some(Pointed::Picked(place)) => {
                self.note.push_str(offers[place].name);
            }
            None => {}
        }
    }

    fn audio(&mut self, ui: &mut Ui, pal: &Palette) {
        ui.spacing_mut().item_spacing.y = 12.0;
        ui.add(plain(strong("Audio settings", 15.0, pal.text_bright)));
        let devices = [
            (0, "Default microphone"),
            (1, "Studio Display microphone"),
            (2, LONG),
        ];
        let select = Select::new("Microphone").width(300.0);
        if let Some(next) = select.show(ui, pal, &devices, self.quality) {
            self.quality = next;
        }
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
        hairline(ui, pal);
        if switch_row(ui, pal, self.on, "Push to talk", "Hold V to speak") {
            self.on = !self.on;
        }
        Button::neutral("Test microphone")
            .full_width()
            .show(ui, pal);
    }
}

/// The card behind a member.
fn profile(ui: &mut Ui, pal: &Palette, code: &str) {
    ui.spacing_mut().item_spacing.y = 8.0;
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 12.0;
        avatar_with(ui, pal, 48.0, "Mara Kovacs", Presence::Online);
        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = 2.0;
            ui.add_space(4.0);
            ui.add(plain(strong("Mara Kovacs", 15.0, pal.text_bright)));
            ui.add(plain(text("Online, moderator", 12.5, pal.text_muted)));
        });
    });
    ui.add_space(4.0);
    // It goes somewhere else, so the card has done its work.
    if Button::primary("Message")
        .full_width()
        .show(ui, pal)
        .clicked()
    {
        close_layer(ui);
    }
    ui.horizontal(|ui| {
        CopyButton::new("Copy friend code", code)
            .kind(Kind::Ghost)
            .show(ui, pal);
    });
}

/// A menu that cannot close, to look at its rows in one state.
fn posed_menu(ui: &mut Ui, pal: &Palette, name: &str, state: State) {
    ui.push_id(name, |ui| {
        crate::ui::menu::raised_frame(pal, 5.0).show(ui, |ui| {
            ui.vertical(|ui| {
                ui.set_width(210.0);
                ui.spacing_mut().item_spacing.y = 0.0;
                menu_heading(ui, pal, name);
                menu_check(ui, pal, true, "All messages");
                pose(ui, state, |ui| {
                    menu_check(ui, pal, false, "Mentions only");
                });
                menu_item(ui, pal, Some(Icon::BellOff), "Mute this channel");
                menu_separator(ui, pal);
                pose(ui, state, |ui| {
                    menu_danger(ui, pal, Some(Icon::Trash), "Delete channel");
                });
            });
        });
    });
}
