//! The behavior every screen relies on, tested through real input and the accessibility tree.

use std::sync::LazyLock;

use egui::{
    Key, Modifiers, Pos2, Rect, Sense, Ui, Vec2, accesskit::Role, pos2, text::LayoutJob, vec2,
};

use super::{
    testing::{Bench, contrast},
    *,
};
use crate::{icons::Icon, theme::Palette};

static PAL: LazyLock<Palette> = LazyLock::new(Palette::clarity);

const LONG: &str = "The Saturday night screen sharing and board game society";

/// One of each control that only reports clicks.
type Clickable = fn(&mut Ui) -> bool;
const CLICKABLE: [(&str, Role, Clickable); 9] = [
    ("Save", Role::Button, |ui| {
        Button::primary("Save").show(ui, &PAL).clicked()
    }),
    ("Mute", Role::Button, |ui| {
        IconButton::new(Icon::Mic, "Mute").show(ui, &PAL).clicked()
    }),
    ("general", Role::Button, |ui| {
        NavRow::new("general")
            .icon(Icon::Hash)
            .show(ui, &PAL)
            .clicked()
    }),
    ("Mara", Role::Button, |ui| {
        let row = NavRow::new("Mara").avatar("Mara", Presence::Online);
        row.selected(true).show(ui, &PAL).clicked()
    }),
    ("Push to talk", Role::Switch, |ui| {
        switch_row(ui, &PAL, false, "Push to talk", "Hold V to speak")
    }),
    ("Show me as online", Role::Switch, |ui| {
        settings_group(ui, &PAL, None, |ui| {
            settings_switch(ui, &PAL, "Show me as online", "", false).is_some()
        })
    }),
    ("Mentions", Role::RadioButton, |ui| {
        // With no choice yet, Tab goes to the first segment.
        let options = [(0, "Mentions"), (1, "All")];
        segmented(ui, &PAL, "Notify me about", &options, -1).is_some()
    }),
    ("Copy link", Role::Button, |ui| {
        CopyButton::new("Copy link", "https://clarity.example")
            .show(ui, &PAL)
            .clicked()
    }),
    ("Copy friend code", Role::Button, |ui| {
        copy_text(ui, &PAL, "Copy friend code", "CLR-9QF2").clicked()
    }),
];

fn counting(control: Clickable) -> impl FnMut(&mut Ui, &mut u32) + 'static {
    move |ui, used| *used += u32::from(control(ui))
}

#[test]
fn every_control_has_its_role_and_name() {
    for (name, role, control) in CLICKABLE {
        let bench = Bench::new(0, counting(control));
        let seen = bench.get(name);
        assert_eq!(seen.role, role, "{name}");
        assert!(seen.control && seen.enabled && !seen.focused, "{name}");
        bench.assert_no_id_clash();
    }
}

#[test]
fn a_click_enter_and_space_each_use_a_control_once() {
    for (name, _, control) in CLICKABLE {
        let mut bench = Bench::new(0, counting(control));
        bench.click(name);
        assert_eq!(bench.state, 1, "a click on {name}");
        bench.wait(2.1); // Copy buttons have their usual names again.
        bench.key(Key::Tab);
        assert_eq!(bench.focused(), name);
        for key in [Key::Enter, Key::Space] {
            bench.state = 0;
            bench.key(key);
            assert_eq!(bench.state, 1, "{key:?} on {name}");
            bench.hold(key);
            bench.hold(key);
            bench.hold(key);
            assert_eq!(bench.state, 2, "held {key:?} on {name}");
            bench.key(key);
        }
    }
}

#[test]
fn a_control_that_is_off_does_nothing_and_says_so() {
    for (name, _, control) in CLICKABLE {
        let mut bench = Bench::new(0, move |ui, used: &mut u32| {
            ui.add_enabled_ui(false, |ui| *used += u32::from(control(ui)));
        });
        assert!(!bench.get(name).enabled, "{name}");
        bench.click(name);
        for key in [Key::Tab, Key::Enter, Key::Space] {
            bench.key(key);
        }
        assert_ne!(bench.focused(), name);
        assert_eq!(bench.state, 0, "{name}");
    }
}

#[test]
fn a_busy_button_keeps_its_width_and_focus_and_ignores_every_use() {
    for icon in [None, Some(Icon::Link)] {
        let mut bench = Bench::new((false, 0), move |ui, (busy, used): &mut (bool, u32)| {
            let mut button = Button::primary("Create group").busy(*busy);
            if let Some(icon) = icon {
                button = button.icon(icon);
            }
            *used += u32::from(button.show(ui, &PAL).clicked());
        });
        let rest = bench.get("Create group").rect;
        bench.key(Key::Tab);
        bench.state.0 = true;
        bench.step(vec![]);
        let busy = bench.get("Create group");
        assert_eq!(busy.rect, rest);
        assert!(busy.focused && busy.busy && !busy.enabled);
        bench.key(Key::Enter);
        bench.click("Create group");
        assert_eq!(bench.state.1, 0);
    }
    let mut bench = Bench::new(0, |ui, used: &mut u32| {
        let button = IconButton::new(Icon::Mic, "Mute").busy(true);
        *used += u32::from(button.show(ui, &PAL).clicked());
    });
    assert!(bench.get("Mute").busy);
    bench.click("Mute");
    assert_eq!(bench.state, 0);
}

#[test]
fn the_ring_shows_where_the_keyboard_is_and_never_after_a_click() {
    let mut bench = Bench::new((), |ui, ()| {
        Button::neutral("First").show(ui, &PAL);
        Button::neutral("Second").show(ui, &PAL);
    });
    assert_eq!(bench.ring(), None);
    bench.key(Key::Tab);
    bench.key(Key::Tab);
    let second = bench.get("Second");
    assert!(second.focused);
    let ring = bench.ring().expect("a ring");
    assert_eq!(ring, second.rect.expand(2.0), "2 outside its edge");
    bench.click("First");
    assert_eq!(bench.ring(), None);
}

/// Ctrl+N after a click opened a dialog whose focus nobody could see.
#[test]
fn a_dialog_that_a_shortcut_opened_shows_where_its_focus_is() {
    let open = |keys: Option<(Modifiers, Key)>| {
        let mut bench = Bench::new(false, |ui, open: &mut bool| {
            Button::neutral("Mute").show(ui, &PAL);
            *open |= ui.input(|input| input.modifiers.command && input.key_pressed(Key::N));
            if *open {
                Confirm::new("ask", "Create a room?", "", "Create").show(ui.ctx(), &PAL);
            }
        });
        bench.click("Mute");
        match keys {
            Some((modifiers, key)) => bench.keys(modifiers, key),
            None => bench.state = true,
        }
        bench.step(vec![]);
        bench.step(vec![]);
        assert!(bench.has("Create a room?"));
        bench.ring()
    };
    assert_eq!(open(None), None, "the mouse did it");
    assert!(open(Some((Modifiers::COMMAND, Key::N))).is_some());
}

/// Everything painted inside `rect` must also end there.
#[track_caller]
fn assert_inside(bench: &Bench<impl Sized>, rect: Rect) {
    let mut cut = 0;
    for (text, place, _) in bench.texts() {
        assert!(
            rect.expand(0.6).contains_rect(place),
            "{text:?} at {place:?} leaves {rect:?}"
        );
        cut += usize::from(text.starts_with("The Saturday"));
    }
    assert!(cut > 0, "nothing was painted");
}

#[test]
fn long_text_is_cut_inside_its_control_and_named_in_full() {
    let controls: [fn(&mut Ui); 9] = [
        |ui| {
            Button::neutral(LONG).icon(Icon::Hash).show(ui, &PAL);
        },
        |ui| {
            Button::primary(LONG)
                .size(Size::Large)
                .full_width()
                .show(ui, &PAL);
        },
        |ui| {
            NavRow::new(LONG)
                .icon(Icon::Hash)
                .badge(Badge::Mention(120))
                .show(ui, &PAL);
        },
        |ui| {
            let row = NavRow::new(LONG).avatar(LONG, Presence::Online);
            row.subtitle(LONG).caption(LONG).show(ui, &PAL);
        },
        |ui| {
            let row = NavRow::new(LONG).icon(Icon::Hash).selected(true);
            row.trailing(|ui| {
                Button::neutral("Join").size(Size::Compact).show(ui, &PAL);
            })
            .show(ui, &PAL);
        },
        |ui| {
            let modes = [(0, LONG), (1, LONG)];
            segmented(ui, &PAL, "Mode", &modes, 0);
        },
        |ui| {
            Select::new(LONG).show(ui, &PAL, &[(0, LONG)], 0);
        },
        |ui| {
            copy_text(ui, &PAL, LONG, LONG);
        },
        |ui| {
            pane_header(
                ui,
                &PAL,
                |ui| ui.add(plain(strong(LONG, 15.0, PAL.text_bright))),
                |ui| {
                    IconButton::new(Icon::Search, "Search").show(ui, &PAL);
                },
            );
        },
    ];
    for (index, control) in controls.into_iter().enumerate() {
        let bench = Bench::new((), move |ui, ()| {
            ui.set_max_width(200.0);
            control(ui);
        });
        assert!(bench.has(LONG), "control {index}");
        assert_inside(&bench, Rect::from_min_size(Pos2::ZERO, vec2(200.0, 60.0)));
    }
}

#[test]
fn a_last_line_is_never_next_to_nothing() {
    let sentences = [
        "You get a new friend code and lose access to your groups and direct messages.",
        "Your identity lives on this device only. If you lose the device, you get a new friend \
         code. A recovery code brings back your groups.",
    ];
    let last = |lines: &egui::Galley| lines.rows.last().expect("it has words").size.x;
    for (sentence, width) in sentences
        .into_iter()
        .flat_map(|sentence| (24..70).map(move |tens| (sentence, tens as f32 * 10.0)))
    {
        let bench = Bench::new(None, move |ui, lines| {
            let font = FontId::proportional(12.5);
            let job = LayoutJob::simple(sentence.to_owned(), font, PAL.text, width);
            let greedy = ui.painter().layout_job(job.clone());
            *lines = Some((greedy, paint::paragraph(ui, job)));
        });
        let (greedy, lines) = bench.state.expect("it was drawn");
        assert_eq!(lines.rows.len(), greedy.rows.len(), "no more lines");
        assert_eq!(lines.text(), sentence);
        assert!(lines.size().x <= width);
        if lines.rows.len() == 1 {
            continue;
        }
        assert!(
            last(&lines) >= width / 4.0,
            "{width}: {:?}",
            lines.rows.last().map(|row| row.text())
        );
    }
}

#[test]
fn a_short_sentence_after_a_break_keeps_its_line() {
    let words = "A sentence that takes up nearly all of its line.\nDone.";
    let bench = Bench::new(None, move |ui, width| {
        let font = FontId::proportional(12.5);
        let job = LayoutJob::simple(words.to_owned(), font, PAL.text, 320.0);
        *width = Some((
            paint::paragraph(ui, job.clone()),
            ui.painter().layout_job(job),
        ));
    });
    let (lines, plain) = bench.state.expect("it was drawn");
    assert_eq!(lines.size(), plain.size());
}

#[test]
fn long_sentences_wrap_and_stay_inside() {
    let views: [fn(&mut Ui); 4] = [
        |ui| {
            banner(ui, &PAL, Tone::Error, LONG, Some("Try again"));
        },
        |ui| {
            note(ui, &PAL, Tone::Error, LONG);
        },
        |ui| {
            settings_group(ui, &PAL, None, |ui| {
                settings_row(ui, &PAL, LONG, LONG, |ui| {
                    Button::neutral("Change").show(ui, &PAL);
                });
            });
        },
        |ui| {
            settings_group(ui, &PAL, None, |ui| {
                settings_switch(ui, &PAL, LONG, LONG, true);
            });
        },
    ];
    for view in views {
        let bench = Bench::new((), move |ui, ()| {
            ui.set_max_width(260.0);
            view(ui);
        });
        assert_inside(&bench, Rect::from_min_size(Pos2::ZERO, vec2(260.0, 240.0)));
        let whole = bench.texts().iter().any(|(text, ..)| text == LONG);
        assert!(whole, "a sentence is never cut");
    }
}

#[test]
fn fields_and_buttons_have_the_heights_of_the_design() {
    let bench = Bench::new(String::new(), |ui, text| {
        Field::new("Name", text).show(ui, &PAL);
        Field::new("Code", text).mono().show(ui, &PAL);
        search_field(ui, &PAL, text, "Search");
        for (label, size) in [
            ("Compact", Size::Compact),
            ("Regular", Size::Regular),
            ("Large", Size::Large),
        ] {
            Button::neutral(label).size(size).show(ui, &PAL);
        }
        NavRow::new("general").icon(Icon::Hash).show(ui, &PAL);
        NavRow::new("Mara")
            .avatar("Mara", Presence::None)
            .show(ui, &PAL);
        Select::new("Quality").show(ui, &PAL, &[(0, "Sharp")], 0);
        Select::new("Speaker")
            .large()
            .show(ui, &PAL, &[(0, "Sharp")], 0);
    });
    for (name, height) in [
        ("Name", 40.0),
        ("Code", 40.0),
        ("Search", 32.0),
        ("Compact", 28.0),
        ("Regular", 32.0),
        ("Large", 40.0),
        ("general", 32.0),
        ("Mara", 36.0),
        ("Quality", 32.0),
        ("Speaker", 40.0),
    ] {
        assert_eq!(bench.get(name).rect.height(), height, "{name}");
    }
}

/// A page with one menu at `at`, and the names of what was picked.
fn menu_at(at: Pos2, size: Vec2) -> Bench<Vec<String>> {
    Bench::sized(size, vec![], move |ui, picked: &mut Vec<String>| {
        if Button::neutral("Before").show(ui, &PAL).clicked() {
            picked.push("Before".to_owned());
        }
        let place = Rect::from_min_size(at, Vec2::splat(32.0));
        let mut corner = ui.new_child(egui::UiBuilder::new().max_rect(place));
        let more = IconButton::new(Icon::More, "More").show(&mut corner, &PAL);
        menu(&mut corner, &PAL, &more, |ui| {
            let mut pick = |used: egui::Response, name: &str| {
                if used.clicked() {
                    picked.push(name.to_owned());
                }
            };
            pick(
                menu_item(ui, &PAL, Some(Icon::PersonAdd), "Invite"),
                "Invite",
            );
            pick(menu_check(ui, &PAL, true, "Muted"), "Muted");
            let off = MenuItem::new("Not now").enabled(false).show(ui, &PAL);
            pick(off, "Not now");
            pick(menu_item(ui, &PAL, None, "Rename"), "Rename");
            menu_separator(ui, &PAL);
            pick(menu_danger(ui, &PAL, Some(Icon::Leave), "Leave"), "Leave");
        });
    })
}

#[test]
fn a_menu_says_what_it_is() {
    let mut bench = menu_at(pos2(400.0, 300.0), vec2(1000.0, 700.0));
    assert_eq!(bench.get("More").expanded, Some(false));
    assert!(!bench.has("Invite"));
    bench.click("More");
    assert_eq!(bench.get("More").expanded, Some(true));
    let role = |name: &str| bench.get(name).role;
    assert_eq!(role("Invite"), Role::MenuItem);
    assert_eq!(role("Muted"), Role::MenuItemCheckBox);
    assert_eq!(bench.get("Muted").on, Some(true));
    assert!(!bench.get("Not now").enabled);
    bench.assert_no_id_clash();
}

#[test]
fn a_menu_opens_from_the_keyboard_and_gives_focus_back() {
    let mut bench = menu_at(pos2(400.0, 300.0), vec2(1000.0, 700.0));
    let open = |bench: &mut Bench<_>| {
        while bench.focused() != "More" {
            bench.key(Key::Tab);
        }
        bench.key(Key::Enter);
    };
    open(&mut bench);
    assert_eq!(bench.focused(), "Invite", "in the frame that opened it");

    for next in ["Muted", "Rename", "Leave", "Invite"] {
        bench.key(Key::ArrowDown);
        assert_eq!(bench.focused(), next, "skips what is off, and wraps");
    }
    for (key, name) in [
        (Key::ArrowUp, "Leave"),
        (Key::Home, "Invite"),
        (Key::End, "Leave"),
        (Key::Tab, "Invite"),
    ] {
        bench.key(key);
        assert_eq!(bench.focused(), name, "{key:?}");
    }
    bench.key(Key::Escape);
    assert!(!bench.has("Invite"));
    assert_eq!(bench.focused(), "More");
    assert_eq!(bench.state, [""; 0]);

    open(&mut bench);
    bench.key(Key::ArrowDown);
    bench.hold(Key::Enter);
    assert_eq!(bench.state, ["Muted"]);
    bench.hold(Key::Enter);
    assert!(!bench.has("Invite"), "a pick closes it");
    assert_eq!(bench.focused(), "More");
    bench.hold(Key::Enter);
    assert!(
        !bench.has("Invite"),
        "and the held key does not open it again"
    );
    assert_eq!(bench.state, ["Muted"]);
}

#[test]
fn a_menu_stays_open_until_something_in_it_is_picked() {
    let mut bench = menu_at(pos2(400.0, 300.0), vec2(1000.0, 700.0));
    bench.click("More");
    bench.click("Not now");
    assert!(bench.has("Invite") && bench.state.is_empty());
    bench.click("Leave");
    assert_eq!(bench.state, ["Leave"]);
    bench.step(vec![]);
    assert!(!bench.has("Invite"));
    assert_eq!(bench.focused(), "", "a click leaves no focus behind");
}

#[test]
fn a_menu_closes_on_its_trigger_and_on_a_click_elsewhere() {
    let mut bench = menu_at(pos2(400.0, 300.0), vec2(1000.0, 700.0));
    bench.click("More");
    bench.click("More");
    assert!(!bench.has("Invite"));
    bench.click("More");
    assert!(bench.has("Invite"));
    bench.click("Before");
    assert!(!bench.has("Invite"));
    assert_eq!(bench.state, ["Before"], "the same click works there");
}

#[test]
fn a_menu_appears_at_its_size_inside_the_window_wherever_its_trigger_is() {
    let size = vec2(600.0, 400.0);
    let window = Rect::from_min_size(Pos2::ZERO, size);
    for x in [0.0, 280.0, 568.0] {
        for y in [40.0, 200.0, 368.0] {
            let mut bench = menu_at(pos2(x, y), size);
            bench.click("More");
            let at = |bench: &Bench<_>| {
                let items = ["Invite", "Muted", "Not now", "Rename", "Leave"];
                items.map(|name| bench.get(name).rect)
            };
            let first = at(&bench);
            for rect in first {
                assert!(
                    window.shrink(8.0).contains_rect(rect),
                    "{rect:?} for {x} {y}"
                );
                assert_eq!(rect.width(), first[0].width());
                assert!(
                    !rect.intersects(bench.get("More").rect),
                    "it covers its trigger"
                );
            }
            let painted = bench.texts().iter().any(|(text, ..)| text == "Invite");
            assert!(painted, "it shows in the first frame");
            bench.step(vec![]);
            assert_eq!(at(&bench), first, "and stays as it is");
        }
    }
}

#[test]
fn a_long_menu_scrolls_to_the_item_with_focus() {
    let mut bench = Bench::sized(vec2(600.0, 400.0), (), |ui, ()| {
        let list = Button::neutral("List").show(ui, &PAL);
        menu(ui, &PAL, &list, |ui| {
            for index in 1..=40 {
                menu_item(ui, &PAL, None, &format!("Channel {index}"));
            }
        });
    });
    bench.click("List");
    bench.key(Key::End);
    assert_eq!(bench.focused(), "Channel 40");
    for _ in 0..30 {
        bench.step(vec![]);
    }
    let last = bench.get("Channel 40").rect;
    assert!(last.bottom() <= 392.0, "{last:?}");
    assert!(
        last.top() >= bench.get("List").rect.bottom(),
        "beside its trigger"
    );
    bench.key(Key::ArrowDown);
    assert_eq!(bench.focused(), "Channel 1", "it wraps");
}

#[test]
fn a_long_menu_ends_in_the_middle_of_a_row_so_it_shows_that_it_goes_on() {
    let mut bench = Bench::new((), |ui, ()| {
        let list = Button::neutral("List").show(ui, &PAL);
        menu(ui, &PAL, &list, |ui| {
            for index in 1..=40 {
                menu_item(ui, &PAL, None, &format!("Channel {index}"));
            }
        });
    });
    bench.click("List");
    let texts = bench.texts();
    let cut = texts
        .iter()
        .find(|(_, rect, clip)| rect.top() < clip.bottom() && clip.bottom() < rect.bottom());
    assert!(cut.is_some(), "{texts:?}");
}

#[test]
fn a_right_click_or_shift_f10_opens_a_context_menu() {
    let mut bench = Bench::new(0, |ui, picked: &mut i32| {
        ui.add_space(100.0);
        let row = NavRow::new("Mara").show(ui, &PAL);
        context_menu(ui, &PAL, &row, |ui| {
            if menu_item(ui, &PAL, None, "Pin").clicked() {
                *picked += 1;
            }
        });
    });
    let at = pos2(300.0, bench.get("Mara").rect.center().y);
    bench.press_at(at, egui::PointerButton::Secondary);
    let item = bench.get("Pin").rect;
    assert!(item.left() >= at.x && item.top() >= at.y, "at the pointer");
    assert!(item.left() < at.x + 20.0 && item.top() < at.y + 20.0);
    bench.key(Key::Escape);
    assert!(!bench.has("Pin"));

    bench.click_at(pos2(900.0, 600.0));
    bench.key(Key::Tab);
    assert_eq!(bench.focused(), "Mara");
    bench.keys(Modifiers::SHIFT, Key::F10);
    assert_eq!(bench.focused(), "Pin");
    bench.key(Key::Enter);
    assert_eq!(bench.state, 1);
    bench.step(vec![]);
    assert_eq!(bench.focused(), "Mara");
}

#[derive(Default)]
struct Audio {
    device: usize,
    volume: f32,
    tested: u32,
}

/// A popover with a select, a slider and a button.
fn popover_bench() -> Bench<Audio> {
    Bench::new(Audio::default(), |ui, audio: &mut Audio| {
        ui.add_space(200.0);
        let settings = IconButton::new(Icon::Settings, "Audio settings").show(ui, &PAL);
        popover(ui, &PAL, &settings, 300.0, |ui| {
            let devices = [(0, "Default"), (1, "Studio Display"), (2, "Headset")];
            let microphone = Select::new("Microphone");
            if let Some(device) = microphone.show(ui, &PAL, &devices, audio.device) {
                audio.device = device;
            }
            let spoken = format!("{}%", audio.volume);
            slider(
                ui,
                &PAL,
                "Volume",
                &mut audio.volume,
                0.0..=100.0,
                5.0,
                &spoken,
            );
            if Button::neutral("Test").show(ui, &PAL).clicked() {
                audio.tested += 1;
            }
            if Button::neutral("Done").show(ui, &PAL).clicked() {
                close_layer(ui);
            }
        });
        Button::neutral("Behind").show(ui, &PAL);
    })
}

#[test]
fn a_popover_stays_open_while_its_controls_are_used() {
    let mut bench = popover_bench();
    bench.click("Audio settings");
    bench.click("Test");
    bench.click("Test");
    assert_eq!(bench.state.tested, 2);
    bench.click("Microphone");
    bench.click("Headset");
    assert_eq!(bench.state.device, 2);
    bench.step(vec![]);
    assert!(!bench.has("Studio Display"), "the list closed");
    assert_eq!(bench.get("Microphone").value.as_deref(), Some("Headset"));
    bench.click("Done");
    bench.step(vec![]);
    assert!(!bench.has("Microphone"));
}

#[test]
fn escape_closes_a_list_before_the_popover_it_is_in() {
    let mut bench = popover_bench();
    bench.key(Key::Tab);
    bench.key(Key::Enter);
    assert_eq!(bench.focused(), "Microphone");
    bench.key(Key::Enter);
    assert_eq!(bench.focused(), "Default", "what is chosen now");
    bench.hold(Key::Escape);
    bench.hold(Key::Escape);
    bench.hold(Key::Escape);
    assert!(!bench.has("Default"));
    assert_eq!(
        bench.focused(),
        "Microphone",
        "holding Esc closes one layer"
    );
    bench.key(Key::Escape);
    bench.key(Key::Escape);
    assert!(!bench.has("Microphone"));
    assert_eq!(bench.focused(), "Audio settings");
}

#[test]
fn tab_stays_in_a_popover_and_arrows_move_a_slider() {
    let mut bench = popover_bench();
    bench.key(Key::Tab);
    bench.key(Key::Enter);
    for name in ["Volume", "Test", "Done", "Microphone", "Volume"] {
        bench.key(Key::Tab);
        assert_eq!(bench.focused(), name);
    }
    bench.key(Key::ArrowRight);
    bench.key(Key::ArrowUp);
    bench.key(Key::ArrowLeft);
    bench.step(vec![]);
    assert_eq!(bench.state.volume, 5.0);
    assert_eq!(bench.focused(), "Volume");
    assert_eq!(bench.get("Volume").value.as_deref(), Some("5%"));
    bench.keys(Modifiers::SHIFT, Key::Tab);
    assert_eq!(bench.focused(), "Microphone");
}

const PANELS: [(u8, &str); 3] = [(0, "Chat"), (1, "People"), (2, "Stats")];

fn panel_picker(ui: &mut Ui, panel: &mut u8) {
    Button::neutral("Before").show(ui, &PAL);
    if let Some(next) = segmented(ui, &PAL, "Panel", &PANELS, *panel) {
        *panel = next;
    }
    Button::neutral("After").show(ui, &PAL);
}

#[test]
fn tab_stops_once_on_the_current_segment_and_arrows_choose_within_it() {
    let mut bench = Bench::new(1, panel_picker);
    for name in ["Before", "People", "After"] {
        bench.key(Key::Tab);
        assert_eq!(bench.focused(), name);
    }
    bench.keys(Modifiers::SHIFT, Key::Tab);
    assert_eq!(bench.focused(), "People");
    for (key, choice) in [
        (Key::ArrowRight, 2),
        (Key::ArrowDown, 0),
        (Key::ArrowLeft, 2),
        (Key::ArrowUp, 1),
        (Key::Home, 0),
        (Key::End, 2),
    ] {
        bench.key(key);
        bench.step(vec![]);
        let name = PANELS[choice].1;
        assert_eq!(bench.focused(), name, "{key:?}");
        assert_eq!(bench.get(name).on, Some(true));
        assert_eq!(bench.ring(), Some(bench.get(name).rect.expand(2.0)));
    }
    bench.key(Key::Tab);
    assert_eq!(bench.focused(), "After");
    bench.assert_no_id_clash();
}

#[test]
fn a_screen_reader_can_reach_each_member_of_a_named_segmented_control() {
    let mut bench = Bench::new(1, panel_picker);
    let group = bench.get_as(Role::RadioGroup, "Panel").id;
    let members = PANELS.map(|(_, name)| bench.get_as(Role::RadioButton, name).id);
    let mut output = bench
        .ctx
        .run_ui(Default::default(), |ui| panel_picker(ui, &mut 1));
    output.textures_delta.clear();
    let tree = output.platform_output.accesskit_update.unwrap();
    let (_, node) = tree.nodes.iter().find(|(id, _)| *id == group).unwrap();
    assert_eq!(node.children(), members);

    bench.focus("Stats");
    bench.step(vec![]);
    assert_eq!(bench.focused(), "Stats");
    assert_eq!(bench.state, 1, "focus alone leaves the choice in place");
    bench.key(Key::Space);
    assert_eq!(bench.state, 2);
    bench.invoke("People");
    assert_eq!(bench.state, 1);
    bench.click("Chat");
    assert_eq!(bench.state, 0);
}

#[test]
fn a_segmented_control_keeps_the_arrow_keys_inside_a_popover() {
    let mut bench = Bench::new(0, |ui, panel| {
        let open = Button::neutral("View").show(ui, &PAL);
        popover(ui, &PAL, &open, 310.0, |ui| panel_picker(ui, panel));
    });
    bench.key(Key::Tab);
    bench.key(Key::Enter);
    bench.key(Key::Tab);
    assert_eq!(bench.focused(), "Chat");
    bench.key(Key::ArrowDown);
    assert_eq!(bench.focused(), "People");
    assert_eq!(bench.state, 1);
    bench.key(Key::Tab);
    assert_eq!(bench.focused(), "After");
}

#[test]
fn a_select_takes_a_new_choice_from_the_keyboard() {
    let mut bench = Bench::new(1, |ui, choice: &mut i32| {
        let options = [(0, "Smooth motion"), (1, "Sharp text"), (2, "Both")];
        if let Some(next) = Select::new("Quality").show(ui, &PAL, &options, *choice) {
            *choice = next;
        }
        Select::new("Speaker")
            .empty("Choose a speaker")
            .show(ui, &PAL, &options, 9);
    });
    let trigger = bench.get("Quality");
    assert_eq!(trigger.role, Role::ComboBox);
    assert_eq!(trigger.value.as_deref(), Some("Sharp text"));
    let width = trigger.rect.width();
    let empty = bench.get("Speaker").value.clone();
    assert_eq!(empty.as_deref(), Some("Choose a speaker"));

    bench.key(Key::Tab);
    bench.key(Key::Space);
    let chosen = bench.get("Sharp text");
    assert_eq!(chosen.role, Role::ListBoxOption);
    assert_eq!((chosen.on, chosen.focused), (Some(true), true));
    bench.key(Key::ArrowDown);
    bench.key(Key::Enter);
    bench.step(vec![]);
    assert_eq!(bench.state, 2);
    assert_eq!(bench.focused(), "Quality");
    assert_eq!(bench.get("Quality").rect.width(), width, "it does not jump");
}

#[test]
fn a_select_is_wide_enough_for_its_longest_option() {
    const LONGEST: &str = "Sharp text and smooth motion";
    let bench = Bench::new((), |ui, ()| {
        let options = [(0, "Sharp text"), (1, LONGEST)];
        Select::new("Natural").show(ui, &PAL, &options, 1);
        let wide = Select::new("Wide").width(400.0);
        wide.show(ui, &PAL, &options, 1);
    });
    let widths: Vec<_> = bench
        .texts()
        .into_iter()
        .filter(|(text, ..)| text == LONGEST)
        .map(|(_, rect, _)| rect.width())
        .collect();
    assert_eq!(widths.len(), 2);
    assert_eq!(widths[0], widths[1], "it is cut");
    assert!(bench.get("Natural").rect.width() < 300.0);
}

#[test]
fn a_slider_leaves_a_value_between_two_steps_alone_until_it_is_moved() {
    let mut bench = Bench::new((52.0, 0), |ui, (volume, changes): &mut (f32, u32)| {
        let used = slider(ui, &PAL, "Volume", volume, 0.0..=200.0, 5.0, "");
        *changes += u32::from(used.changed());
    });
    bench.step(vec![]);
    assert_eq!(bench.state, (52.0, 0));
    bench.key(Key::Tab);
    bench.key(Key::ArrowRight);
    assert_eq!(bench.state, (55.0, 1));
}

#[test]
fn home_and_end_seek_to_the_exact_edges_of_a_clip_and_keep_the_cursor_there() {
    let mut bench = Bench::new(1.0, |ui, seconds| {
        ui.set_max_width(180.0);
        seek_bars(ui, &PAL, ("Position", ""), &[], seconds, 6.25);
        Button::neutral("Play").show(ui, &PAL);
        for key in [Key::Home, Key::End, Key::ArrowDown, Key::ArrowUp] {
            assert!(
                !ui.input(|input| input.key_pressed(key)),
                "{key:?} reached chat"
            );
        }
    });
    bench.key(Key::Tab);
    for (key, at) in [
        (Key::ArrowDown, 0.0),
        (Key::End, 6.25),
        (Key::ArrowUp, 6.25),
        (Key::Home, 0.0),
        (Key::ArrowDown, 0.0),
        (Key::ArrowUp, 1.0),
    ] {
        bench.key(key);
        assert_eq!(bench.state, at);
        assert_eq!(bench.focused(), "Position");
    }
    bench.key(Key::Tab);
    assert_eq!(bench.focused(), "Play");
}

#[test]
fn disabled_sliders_ignore_even_an_accessibility_request_already_on_its_way() {
    use egui::accesskit::{Action, ActionData, ActionRequest, TreeId};
    let mut bench = Bench::new((50.0, true), |ui, (level, enabled)| {
        ui.add_enabled_ui(*enabled, |ui| {
            slider(ui, &PAL, "Level", level, 0.0..=100.0, 5.0, "");
        });
    });
    let request = |action| {
        egui::Event::AccessKitActionRequest(ActionRequest {
            action,
            target_tree: TreeId::ROOT,
            target_node: bench.get("Level").id,
            data: (action == Action::SetValue).then_some(ActionData::NumericValue(40.0)),
        })
    };
    let events = [Action::Increment, Action::Decrement, Action::SetValue].map(request);
    bench.state.1 = false;
    for event in &events {
        bench.step(vec![event.clone()]);
        assert_eq!(bench.state.0, 50.0);
        assert!(!bench.get("Level").enabled);
    }
    bench.state.1 = true;
    for (event, expected) in events.into_iter().zip([55.0, 50.0, 40.0]) {
        bench.step(vec![event]);
        assert_eq!(bench.state.0, expected);
    }
}

#[test]
fn a_slider_follows_the_pointer_and_assistive_technology() {
    let mut bench = Bench::new(50.0, |ui, volume: &mut f32| {
        ui.set_max_width(214.0);
        slider(ui, &PAL, "Volume", volume, 0.0..=200.0, 5.0, "");
    });
    let rect = bench.get("Volume").rect;
    assert_eq!(bench.get("Volume").role, Role::Slider);
    bench.click_at(rect.left_center());
    assert_eq!(bench.state, 0.0);
    bench.click_at(rect.right_center() - vec2(1.0, 0.0));
    assert_eq!(bench.state, 200.0);
    bench.click_at(rect.center() + vec2(0.4, 0.0));
    assert_eq!(bench.state, 100.0, "it snaps to a step");
    bench.key(Key::Tab);
    for _ in 0..30 {
        bench.key(Key::ArrowRight);
    }
    assert_eq!(bench.state, 200.0, "and stops at the end");
}

#[derive(Default)]
struct Desk {
    open: bool,
    name: String,
    role: usize,
    created: Vec<String>,
    behind: u32,
    error: bool,
}

/// A page with a sheet that asks for a name.
fn sheet_bench(size: Vec2) -> Bench<Desk> {
    Bench::sized(size, Desk::default(), |ui, desk: &mut Desk| {
        if Button::neutral("New group").show(ui, &PAL).clicked() {
            desk.open = true;
        }
        if Button::neutral("Behind").show(ui, &PAL).clicked() {
            desk.behind += 1;
        }
        if !desk.open {
            return;
        }
        let sheet = Sheet::new("create", "Create a group").subtitle("It starts with two channels.");
        let shown = sheet.show(ui.ctx(), &PAL, |ui| {
            let error = desk
                .error
                .then_some("You already have a group with this name.");
            Field::new("Name", &mut desk.name)
                .error(error)
                .show(ui, &PAL);
            let roles = [(0, "Anyone"), (1, "Only you")];
            let who = Select::new("Who can invite");
            if let Some(role) = who.show(ui, &PAL, &roles, desk.role) {
                desk.role = role;
            }
            Actions::new("Create")
                .enabled(!desk.name.is_empty())
                .show(ui, &PAL)
        });
        if shown.inner == Some(Choice::Confirm) {
            desk.created.push(desk.name.clone());
        }
        if shown.inner.is_some() || shown.dismissed {
            desk.open = false;
        }
    })
}

#[test]
fn a_sheet_takes_focus_in_its_first_frame_and_gets_what_is_typed() {
    let mut bench = sheet_bench(vec2(1000.0, 700.0));
    bench.key(Key::Tab);
    bench.key(Key::Enter);
    assert_eq!(bench.focused(), "Name");
    let dialog = bench.get_as(Role::Dialog, "Create a group");
    let about = dialog.description.as_deref();
    assert_eq!(about, Some("It starts with two channels."));
    bench.assert_no_id_clash();
    bench.write("Weekend");
    bench.write(" crew");
    assert_eq!(bench.state.name, "Weekend crew");
    bench.key(Key::Enter);
    assert_eq!(
        bench.state.created,
        ["Weekend crew"],
        "Enter in the field creates it"
    );
    bench.step(vec![]);
    assert!(!bench.has("Create a group"));
    assert_eq!(bench.focused(), "New group");
}

#[test]
fn the_key_that_opens_a_sheet_does_not_answer_it_while_it_is_held() {
    let mut bench = sheet_bench(vec2(1000.0, 700.0));
    bench.state.name = "Weekend crew".to_owned();
    bench.key(Key::Tab);
    for _ in 0..5 {
        bench.hold(Key::Enter);
    }
    assert_eq!(bench.focused(), "Name");
    assert_eq!(bench.state.created, [""; 0]);
}

#[test]
fn nothing_behind_a_sheet_can_be_reached() {
    let mut bench = sheet_bench(vec2(1000.0, 700.0));
    bench.click("New group");
    bench.write("x");
    for name in [
        "Who can invite",
        "Cancel",
        "Create",
        "Name",
        "Who can invite",
    ] {
        bench.key(Key::Tab);
        assert_eq!(bench.focused(), name);
    }
    bench.keys(Modifiers::SHIFT, Key::Tab);
    bench.keys(Modifiers::SHIFT, Key::Tab);
    assert_eq!(bench.focused(), "Create");
    // Assistive technology presses a control without the pointer or the focus.
    bench.invoke("Behind");
    assert_eq!((bench.state.behind, bench.state.open), (0, true));
    bench.click("Behind");
    assert_eq!(bench.state.behind, 0);
    assert!(!bench.state.open, "a click beside it only dismisses it");
    bench.step(vec![]);
    bench.invoke("Behind");
    bench.invoke("New group");
    bench.invoke("Cancel");
    assert_eq!((bench.state.behind, bench.state.open), (1, false));
    bench.click("Behind");
    assert_eq!(bench.state.behind, 2);
}

#[test]
fn a_click_inside_a_sheet_does_not_dismiss_it() {
    let mut bench = sheet_bench(vec2(1000.0, 700.0));
    bench.click("New group");
    let title = bench.get_as(Role::Heading, "Create a group").rect;
    bench.click_at(title.center());
    bench.click("It starts with two channels.");
    assert!(bench.state.open);
    bench.write("lost");
    assert_eq!(bench.state.name, "", "the click took the focus");
    bench.key(Key::Tab);
    assert_eq!(
        bench.focused(),
        "Who can invite",
        "and Tab goes on from there"
    );
}

#[test]
fn escape_closes_a_list_in_a_sheet_before_the_sheet() {
    let mut bench = sheet_bench(vec2(1000.0, 700.0));
    bench.key(Key::Tab);
    bench.key(Key::Enter);
    bench.key(Key::Tab);
    bench.key(Key::Enter);
    assert_eq!(bench.focused(), "Anyone");
    bench.key(Key::Escape);
    assert!(bench.state.open);
    assert_eq!(bench.focused(), "Who can invite");
    bench.key(Key::Escape);
    bench.step(vec![]);
    assert!(!bench.state.open);
    assert_eq!(bench.state.created, [""; 0]);
    assert_eq!(bench.focused(), "New group");
}

#[test]
fn a_list_opens_in_front_of_its_sheet_every_time() {
    let mut bench = sheet_bench(vec2(1000.0, 700.0));
    for time in 1..=3 {
        bench.click("New group");
        for (name, role) in [("Only you", 1), ("Anyone", 0)] {
            bench.tap("Who can invite");
            bench.step(vec![]);
            bench.click(name);
            assert_eq!(bench.state.role, role, "sheet {time}, {name}");
        }
        bench.click("Cancel");
        assert!(!bench.state.open);
    }
}

#[test]
fn a_sheet_appears_at_its_size_and_keeps_its_title_in_place() {
    for size in [vec2(940.0, 600.0), vec2(1920.0, 1080.0), vec2(360.0, 240.0)] {
        let mut bench = sheet_bench(size);
        bench.click("New group");
        let sheet = |bench: &Bench<_>| bench.get_as(Role::Dialog, "Create a group").rect;
        let first = sheet(&bench);
        let window = Rect::from_min_size(Pos2::ZERO, size);
        assert!(
            window.shrink(20.0).contains_rect(first),
            "{first:?} in {size}"
        );
        assert_eq!(first.width(), 440.0_f32.min(size.x - 40.0));
        assert!(
            (first.center() - window.center()).length() < 1.0,
            "{first:?}"
        );
        let painted = bench
            .texts()
            .iter()
            .any(|(text, ..)| text == "Create a group");
        assert!(painted, "it shows in the first frame");
        bench.step(vec![]);
        assert_eq!(sheet(&bench), first, "and stays as it is");

        bench.state.error = true;
        bench.step(vec![]);
        let grown = sheet(&bench);
        assert!(
            window.shrink(20.0).contains_rect(grown),
            "{grown:?} in {size}"
        );
        if size.y > 300.0 {
            assert_eq!(grown.top(), first.top());
            assert!(grown.height() > first.height() + 10.0);
        }
    }
}

/// A page that asks before it removes something, or before it does something harmless.
fn confirm_bench(danger: bool) -> Bench<(bool, Vec<Choice>)> {
    Bench::new(
        (false, vec![]),
        move |ui, (open, answers): &mut (bool, Vec<Choice>)| {
            let more = IconButton::new(Icon::More, "More").show(ui, &PAL);
            menu(ui, &PAL, &more, |ui| {
                menu_item(ui, &PAL, None, "Pin");
                if menu_danger(ui, &PAL, None, "Remove").clicked() {
                    *open = true;
                }
            });
            if *open {
                let ask =
                    Confirm::new("ask", "Remove Mara?", "Their messages stay.", "Remove Mara");
                let ask = if danger { ask.danger() } else { ask };
                if let Some(answer) = ask.show(ui.ctx(), &PAL) {
                    answers.push(answer);
                    *open = false;
                }
            }
        },
    )
}

/// People with a button each that takes them out of the list, and a field below them.
struct Crowd {
    people: Vec<&'static str>,
    asks: bool,
    asked: Option<&'static str>,
    /// Something above the list, which is there for as long as Dan is.
    news: bool,
    name: String,
}

fn crowd(asks: bool) -> Bench<Crowd> {
    let crowd = Crowd {
        people: vec!["Ade", "Dan", "Mara"],
        asks,
        asked: None,
        news: false,
        name: String::new(),
    };
    Bench::new(crowd, |ui, crowd| {
        if crowd.news && crowd.people.contains(&"Dan") {
            ui.allocate_space(vec2(100.0, 90.0));
        }
        for person in crowd.people.clone() {
            keyed(ui, person, |ui| {
                let row = SettingsRow::new(person);
                let used = row.show(ui, &PAL, |ui| {
                    IconButton::new(Icon::Info, &format!("About {person}")).show(ui, &PAL);
                    let button = Button::neutral("Remove").about(person);
                    button.show(ui, &PAL).clicked()
                });
                if used && crowd.asks {
                    crowd.asked = Some(person);
                } else if used {
                    crowd.people.retain(|other| *other != person);
                }
            });
        }
        keyed(ui, "somebody else", |ui| {
            settings_field(ui, &PAL, Field::new("Name", &mut crowd.name));
        });
        keep_focus(ui);
        if let Some(person) = crowd.asked {
            let ask = Confirm::new("ask", "Remove them?", "You can add them again.", "Yes");
            match ask.show(ui.ctx(), &PAL) {
                Some(Choice::Confirm) => {
                    crowd.people.retain(|other| *other != person);
                    crowd.asked = None;
                }
                Some(Choice::Cancel) => crowd.asked = None,
                None => {}
            }
        }
    })
}

#[test]
fn a_row_that_leaves_its_list_passes_the_keyboard_to_its_neighbor() {
    let mut bench = crowd(false);
    bench.focus("Remove Dan");
    bench.key(Key::Enter);
    bench.step(vec![]);
    // The one that took its place, then the one above, and what is left at the end.
    assert_eq!(bench.focused(), "Remove Mara");
    bench.key(Key::Space);
    bench.step(vec![]);
    assert_eq!(bench.focused(), "Remove Ade");
    bench.key(Key::Enter);
    bench.step(vec![]);
    assert_eq!(bench.state.people, [""; 0]);
    assert_eq!(bench.focused(), "Name");
}

#[test]
fn a_row_that_was_asked_about_passes_the_keyboard_on_after_the_answer() {
    for news in [false, true] {
        let mut bench = crowd(true);
        bench.state.people = vec!["Ade", "Dan", "Mara", "Priya", "Tomas"];
        bench.state.news = news;
        bench.focus("Remove Dan");
        bench.key(Key::Enter);
        bench.step(vec![]);
        bench.focus("Yes");
        bench.key(Key::Enter);
        for _ in 0..3 {
            bench.step(vec![]);
        }
        assert_eq!(bench.state.people, ["Ade", "Mara", "Priya", "Tomas"]);
        // Wherever it is now.
        assert_eq!(bench.focused(), "Remove Mara", "{news}");
    }
}

#[test]
fn a_button_that_leaves_a_popover_passes_the_keyboard_on_in_there() {
    let mut bench = Bench::new(vec!["Ade", "Dan"], |ui, people| {
        let door = Button::neutral("Requests").show(ui, &PAL);
        popover(ui, &PAL, &door, 200.0, |ui| {
            for person in people.clone() {
                let admit = Button::neutral("Admit").about(person);
                if keyed(ui, person, |ui| admit.show(ui, &PAL)).clicked() {
                    people.retain(|other| *other != person);
                }
            }
        });
    });
    bench.focus("Requests");
    for next in ["Admit Ade", "Admit Dan"] {
        bench.key(Key::Enter);
        bench.step(vec![]);
        assert_eq!(bench.focused(), next);
    }
}

#[test]
fn a_row_that_somebody_else_takes_away_passes_nothing_on() {
    // A key that is just being pressed was meant for the row.
    let mut bench = crowd(false);
    bench.focus("About Dan");
    bench.key(Key::Enter);
    bench.focus("Remove Dan");
    bench.state.people.retain(|person| *person != "Dan");
    bench.step(vec![]);
    bench.step(vec![]);
    assert_eq!(bench.focused(), "");
}

#[test]
fn the_title_of_a_page_has_the_keyboard_when_nothing_else_is_left() {
    // People, or a page without them.
    let mut bench = Bench::new(vec!["Ade"], |ui, people: &mut Vec<&str>| {
        Button::neutral("Far above").show(ui, &PAL);
        ui.add_space(200.0);
        starts_here(&page_title(ui, &PAL, "People", ""));
        for person in people.clone() {
            let remove = Button::neutral("Remove").about(person);
            if keyed(ui, person, |ui| remove.show(ui, &PAL)).clicked() {
                people.retain(|other| *other != person);
            }
        }
        keep_focus(ui);
        ui.add_space(200.0);
        Button::neutral("Far below").show(ui, &PAL);
    });
    let title = |bench: &Bench<Vec<&str>>| bench.get_as(Role::Heading, "People").focused;
    assert!(title(&bench), "it is the first page");
    bench.key(Key::Tab);
    bench.step(vec![]);
    assert_eq!(bench.focused(), "Remove Ade");
    bench.key(Key::Enter);
    bench.step(vec![]);
    bench.step(vec![]);
    assert!(title(&bench));
    assert_eq!(bench.ring(), None, "it is no control");
    // It keeps it, and does nothing with a key.
    bench.key(Key::Enter);
    bench.wait(1.0);
    assert!(title(&bench));
    bench.key(Key::Tab);
    bench.step(vec![]);
    assert_eq!(bench.focused(), "Far below");
    // Nothing moves for somebody with a mouse.
    for by_mouse in [false, true] {
        bench.state.push("Dan");
        bench.step(vec![]);
        match by_mouse {
            true => bench.click("Remove Dan"),
            false => bench.focus("Remove Dan"),
        }
        bench.state.clear();
        bench.step(vec![]);
        bench.step(vec![]);
        assert_eq!(title(&bench), !by_mouse);
    }
}

#[test]
fn a_title_that_was_used_last_passes_the_focus_on_to_nothing() {
    let mut bench = Bench::new((), |ui, _| {
        starts_here(&page_title(ui, &PAL, "People", ""));
        Button::neutral("Invite").show(ui, &PAL);
        keep_focus(ui);
    });
    bench.key(Key::Enter);
    bench.key(Key::Tab);
    bench.step(vec![]);
    assert_eq!(bench.focused(), "Invite");
    // This lets go of the button.
    bench.key(Key::Escape);
    bench.step(vec![]);
    assert_eq!(bench.focused(), "");
}

#[test]
fn a_row_that_its_menu_took_out_passes_the_keyboard_on() {
    let people = vec!["Ade", "Dan", "Mara"];
    let mut bench = Bench::new(people, |ui, people: &mut Vec<&str>| {
        for person in people {
            keyed(ui, *person, |ui| {
                let more = Button::neutral("More").about(person).show(ui, &PAL);
                menu(ui, &PAL, &more, |ui| {
                    if menu_item(ui, &PAL, None, "Remove").clicked() {
                        close_layer(ui);
                    }
                });
            });
        }
        keep_focus(ui);
    });
    bench.focus("More Dan");
    bench.key(Key::Enter);
    bench.step(vec![]);
    bench.key(Key::Enter);
    bench.step(vec![]);
    assert_eq!(bench.focused(), "More Dan");
    // The server takes a moment.
    bench.state.retain(|person| *person != "Dan");
    bench.step(vec![]);
    bench.step(vec![]);
    assert_eq!(bench.focused(), "More Mara");
}

#[test]
fn a_button_that_turns_itself_off_passes_the_keyboard_to_the_other_one_of_its_row() {
    // Three things that can be put in order.
    let mut bench = Bench::new(vec!["A", "B", "C"], |ui, order: &mut Vec<&str>| {
        let last = order.len() - 1;
        let mut moved = None;
        for (index, name) in order.iter().enumerate() {
            keyed(ui, *name, |ui| {
                ui.horizontal(|ui| {
                    let up = Button::neutral("Up").about(name).enabled(index > 0);
                    if up.show(ui, &PAL).clicked() {
                        moved = Some((index, index - 1));
                    }
                    let down = Button::neutral("Down").about(name).enabled(index < last);
                    if down.show(ui, &PAL).clicked() {
                        moved = Some((index, index + 1));
                    }
                });
            });
        }
        if let Some((from, to)) = moved {
            order.swap(from, to);
        }
        keep_focus(ui);
    });
    for (start, other, order) in [
        ("Up C", "Down C", ["C", "A", "B"]),
        ("Down C", "Up C", ["A", "B", "C"]),
    ] {
        bench.focus(start);
        for _ in 0..2 {
            assert_eq!(bench.focused(), start);
            bench.key(Key::Enter);
            bench.step(vec![]);
        }
        assert_eq!(bench.state, order);
        assert_eq!(bench.focused(), other);
    }
}

#[test]
fn a_mouse_click_leaves_no_focus_behind_when_its_row_goes_away() {
    let mut bench = crowd(false);
    bench.click("Remove Dan");
    bench.step(vec![]);
    assert_eq!(bench.state.people, ["Ade", "Mara"]);
    assert_eq!(bench.focused(), "");
}

#[test]
fn another_page_does_not_get_the_focus_of_the_last_one() {
    let mut bench = Bench::new(1, |ui, page: &mut u32| {
        let mut next = *page;
        for row in 0..4 {
            let label = format!("Row {row} on page {page}");
            keyed(ui, label.clone(), |ui| {
                if Button::neutral(&label).show(ui, &PAL).clicked() {
                    next += 1;
                }
            });
        }
        keep_focus(ui);
        *page = next;
    });
    bench.focus("Row 2 on page 1");
    bench.key(Key::Enter);
    bench.step(vec![]);
    bench.step(vec![]);
    assert!(bench.has("Row 2 on page 2"));
    assert_eq!(bench.focused(), "");
}

#[test]
fn the_current_row_shows_itself_when_it_becomes_the_current_one() {
    let state = (25, 200.0);
    let mut bench = Bench::sized(vec2(300.0, 200.0), state, |ui, (current, height)| {
        let list = egui::ScrollArea::vertical().max_height(*height);
        list.show(ui, |ui| {
            for row in 0..30 {
                let label = format!("Row {row}");
                NavRow::new(&label).selected(row == *current).show(ui, &PAL);
            }
        });
    });
    let shown = |bench: &Bench<(i32, f32)>, row: i32| {
        let row = bench.get(&format!("Row {row}")).rect;
        0.0 <= row.top() && row.bottom() <= bench.state.1
    };
    // The first pass does not know yet what else is in the window.
    bench.state.1 = 160.0;
    while bench.moving {
        bench.step(vec![]);
    }
    assert!(shown(&bench, 25), "it opens there");
    // People may still look elsewhere.
    bench.point_at(pos2(100.0, 100.0));
    bench.step(vec![egui::Event::MouseWheel {
        unit: egui::MouseWheelUnit::Point,
        delta: vec2(0.0, 2000.0),
        phase: egui::TouchPhase::Move,
        modifiers: Modifiers::NONE,
    }]);
    for _ in 0..90 {
        bench.step(vec![]);
    }
    assert!(!shown(&bench, 25) && shown(&bench, 1));
    let mut change = |to| {
        bench.state = to;
        bench.step(vec![]);
        while bench.moving {
            bench.step(vec![]);
        }
        assert!(shown(&bench, to.0), "{to:?}");
    };
    change((14, 160.0));
    // Something else needs a part of the window.
    change((14, 90.0));
}

#[test]
fn a_dangerous_question_starts_on_cancel_and_enter_never_confirms_it() {
    let mut bench = confirm_bench(true);
    bench.click("More");
    bench.click("Remove");
    bench.step(vec![]);
    assert_eq!(bench.focused(), "Cancel");
    bench.key(Key::Enter);
    assert_eq!(bench.state.1, [Choice::Cancel]);

    bench.click("More");
    bench.click("Remove");
    bench.step(vec![]);
    bench.click("Their messages stay.");
    assert_eq!(bench.focused(), "");
    bench.key(Key::Enter);
    assert_eq!(bench.state.1.len(), 1, "Enter without focus does nothing");
    bench.click("Remove Mara");
    assert_eq!(bench.state.1, [Choice::Cancel, Choice::Confirm]);
}

#[test]
fn a_dangerous_answer_that_fails_keeps_the_keyboard_and_can_be_given_again() {
    type State = (bool, Vec<Choice>);
    let mut bench = Bench::new((false, vec![]), |ui, (failed, answers): &mut State| {
        let body = "They need a new invitation to come back.";
        let ask = Confirm::new("ask", "Remove Dan?", body, "Remove Dan").danger();
        let why = failed.then_some("Can't reach the server.");
        answers.extend(ask.error(why).show(ui.ctx(), &PAL));
    });
    bench.step(vec![]);
    bench.focus("Remove Dan");
    for (failed, times) in [(true, 1), (false, 2), (true, 3)] {
        bench.key(Key::Enter);
        assert_eq!(bench.state.1, vec![Choice::Confirm; times]);
        bench.state.0 = failed;
        bench.step(vec![]);
        bench.step(vec![]);
        assert_eq!(bench.has("Can't reach the server."), failed);
        assert_eq!(bench.focused(), "Remove Dan");
    }
}

#[test]
fn the_close_icon_keeps_the_keyboard_while_the_sheet_fills() {
    let mut bench = Bench::new(false, |ui, loaded: &mut bool| {
        let sheet = Sheet::new("people", "People").close_icon();
        sheet.show(ui.ctx(), &PAL, |ui| {
            if *loaded {
                note(ui, &PAL, Tone::Info, "Two of them");
                Button::neutral("Invite").show(ui, &PAL);
            }
        });
    });
    bench.step(vec![]);
    bench.focus("Close");
    bench.state = true;
    bench.step(vec![]);
    bench.step(vec![]);
    assert_eq!(bench.focused(), "Close");
}

#[test]
fn a_question_with_something_to_check_starts_on_cancel() {
    let mut bench = Bench::new(vec![], |ui, answers: &mut Vec<Choice>| {
        let ask = Confirm::new("ask", "Link it?", "Only if it is yours.", "Link it");
        answers.extend(ask.check_first().show(ui.ctx(), &PAL));
    });
    bench.step(vec![]);
    assert_eq!(bench.focused(), "Cancel");
    bench.click("Only if it is yours.");
    assert_eq!(bench.focused(), "");
    bench.key(Key::Enter);
    assert_eq!(bench.state, [], "Enter without focus does nothing");
    bench.click("Link it");
    assert_eq!(bench.state, [Choice::Confirm]);
}

#[test]
fn a_question_whose_answer_can_not_be_taken_back_waits_for_it() {
    let mut bench = Bench::new((false, vec![]), |ui, (busy, answers): &mut (_, Vec<_>)| {
        let ask = Confirm::new("ask", "Link it?", "Only if it is yours.", "Link it");
        answers.extend(ask.cancel("Not now").committed(*busy).show(ui.ctx(), &PAL));
    });
    bench.step(vec![]);
    for busy in [true, false] {
        bench.state.0 = busy;
        bench.step(vec![]);
        for name in ["Not now", "Link it"] {
            assert_eq!(bench.get(name).enabled, !busy, "{name}");
            bench.click(name);
        }
        let given = if busy { 0 } else { 2 };
        assert_eq!(bench.state.1.len(), given, "{:?}", bench.state.1);
    }
}

#[test]
fn a_question_asked_with_enter_in_a_field_gives_the_cursor_back() {
    let state = (String::new(), false);
    let mut bench = Bench::new(state, |ui, (name, asked): &mut (String, bool)| {
        let field = Field::new("Code", name).show(ui, &PAL);
        Button::neutral("After").show(ui, &PAL);
        *asked |= submitted(ui, &field);
        if *asked {
            let ask = Confirm::new("ask", "Use it?", "It works once.", "Use").danger();
            *asked = ask.show(ui.ctx(), &PAL).is_none();
        }
    });
    // However the cursor got into the field.
    for by_mouse in [true, false] {
        if by_mouse {
            bench.click("Code");
        } else {
            bench.focus("Code");
        }
        bench.write("x");
        bench.key(Key::Enter);
        bench.step(vec![]);
        assert!(bench.has("Use it?"));
        assert_eq!(bench.focused(), "Cancel");
        let cancel = bench.get("Cancel").rect;
        assert_eq!(bench.ring(), Some(cancel.expand(2.0)), "{by_mouse}");
        bench.key(Key::Escape);
        bench.step(vec![]);
        assert!(!bench.has("Use it?"));
        assert_eq!(bench.focused(), "Code");
    }
    assert_eq!(bench.state.0, "xx");
}

#[test]
fn a_harmless_question_is_answered_with_enter() {
    let mut bench = confirm_bench(false);
    bench.click("More");
    bench.click("Remove");
    bench.step(vec![]);
    assert_eq!(bench.focused(), "Remove Mara");
    bench.key(Key::Enter);
    assert_eq!(bench.state.1, [Choice::Confirm]);
}

#[test]
fn focus_returns_to_the_menu_that_a_sheet_was_opened_from() {
    let mut bench = confirm_bench(true);
    bench.key(Key::Tab);
    bench.key(Key::Enter);
    bench.key(Key::End);
    bench.key(Key::Enter);
    bench.step(vec![]);
    assert_eq!(bench.focused(), "Cancel");
    bench.key(Key::Escape);
    bench.step(vec![]);
    assert_eq!(bench.state.1, [Choice::Cancel]);
    assert_eq!(bench.focused(), "More");
}

#[test]
fn a_question_can_be_about_something_that_goes_away_with_it() {
    let mut bench = Bench::new((true, false), |ui, (there, asking): &mut (bool, bool)| {
        if *there && Button::danger("Remove Mara").show(ui, &PAL).clicked() {
            *asking = true;
        }
        if *asking {
            let ask = Confirm::new("ask", "Remove Mara?", "Their messages stay.", "Remove");
            let answer = ask.danger().show(ui.ctx(), &PAL);
            *asking = answer.is_none();
            *there = answer != Some(Choice::Confirm);
        }
    });
    bench.key(Key::Tab);
    bench.key(Key::Enter);
    bench.step(vec![]);
    bench.key(Key::Tab);
    assert_eq!(bench.focused(), "Remove");
    bench.key(Key::Enter);
    // The button that would get focus back is gone. The bench fails if focus is said to be there.
    bench.step(vec![]);
    assert_eq!(bench.names(), [""; 0]);
    bench.step(vec![]);
    assert_eq!(bench.focused(), "");
}

#[test]
fn a_question_over_a_sheet_closes_alone() {
    let mut bench = Bench::new((true, false), |ui, (below, above): &mut (bool, bool)| {
        if *below {
            let out = Sheet::new("members", "Members")
                .close_icon()
                .show(ui.ctx(), &PAL, |ui| {
                    if Button::danger("Remove").show(ui, &PAL).clicked() {
                        *above = true;
                    }
                });
            *below = !out.dismissed;
        }
        if *above {
            let ask = Confirm::new("ask", "Remove Mara?", "Their messages stay.", "Remove Mara");
            *above = ask.danger().show(ui.ctx(), &PAL).is_none();
        }
    });
    assert_eq!(bench.focused(), "Remove", "never the close icon");
    bench.key(Key::Enter);
    bench.step(vec![]);
    assert_eq!(bench.focused(), "Cancel");
    bench.key(Key::Tab);
    bench.key(Key::Tab);
    assert_eq!(bench.focused(), "Cancel", "Tab stays in the upper one");
    bench.key(Key::Escape);
    bench.step(vec![]);
    assert_eq!(bench.state, (true, false));
    assert_eq!(bench.focused(), "Remove");
    bench.key(Key::Tab);
    assert_eq!(bench.focused(), "Close");
    bench.key(Key::Enter);
    assert_eq!(bench.state, (false, false));
}

#[test]
fn a_question_opens_in_front_of_its_sheet_every_time() {
    let mut bench = Bench::new((false, 0), |ui, (asking, removed): &mut (bool, u32)| {
        let _ = Sheet::new("members", "Members").show(ui.ctx(), &PAL, |ui| {
            if Button::danger("Remove").show(ui, &PAL).clicked() {
                *asking = true;
            }
        });
        if *asking {
            let ask = Confirm::new("ask", "Remove Mara?", "Their messages stay.", "Remove Mara");
            let answer = ask.danger().show(ui.ctx(), &PAL);
            *asking = answer.is_none();
            *removed += u32::from(answer == Some(Choice::Confirm));
        }
    });
    for time in 1..=3 {
        bench.tap("Remove");
        bench.step(vec![]);
        bench.tap("Remove Mara");
        assert_eq!(bench.state, (false, time));
        // This brings the sheet to the front, as before the first time.
        let title = bench.get_as(Role::Heading, "Members").rect;
        bench.click_at(title.center());
    }
}

#[test]
fn a_tall_sheet_scrolls_to_what_has_focus() {
    let mut bench = Bench::sized(vec2(940.0, 600.0), (), |ui, ()| {
        let _ = Sheet::new("many", "Many rows").show(ui.ctx(), &PAL, |ui| {
            for index in 1..=40 {
                NavRow::new(&format!("Row {index}")).show(ui, &PAL);
            }
            Actions::new("Done").show(ui, &PAL)
        });
    });
    let window = Rect::from_min_size(Pos2::ZERO, vec2(940.0, 600.0)).shrink(20.0);
    let sheet = bench.get_as(Role::Dialog, "Many rows").rect;
    assert!(window.contains_rect(sheet), "{sheet:?}");
    bench.key(Key::Tab);
    for _ in 0..40 {
        bench.step(vec![]);
    }
    let focused = bench.focused().to_owned();
    let rect = bench.get(&focused).rect;
    assert!(window.contains_rect(rect), "{focused} is at {rect:?}");
}

/// Two rows with controls of their own, and what was used.
fn rows_bench() -> Bench<Vec<&'static str>> {
    Bench::new(vec![], |ui, used: &mut Vec<&'static str>| {
        ui.set_max_width(240.0);
        for name in ["general", "plans"] {
            let mut call = false;
            let row = NavRow::new(name)
                .icon(Icon::Hash)
                .badge(Badge::Unread(3))
                .trailing(|ui| {
                    let label = if name == "general" {
                        "Call general"
                    } else {
                        "Call plans"
                    };
                    call = IconButton::new(Icon::Speaker, label)
                        .size(24.0)
                        .show(ui, &PAL)
                        .clicked();
                })
                .show(ui, &PAL);
            if row.clicked() {
                used.push(name);
            }
            if call {
                used.push("call");
            }
        }
        Button::neutral("After").show(ui, &PAL);
    })
}

#[test]
fn keyboard_focus_reveals_clipped_room_details_even_when_the_name_fits() {
    const ABOUT: &str = "At the Saturday movie night";
    for below in [true, false] {
        let mut bench = Bench::new((), move |ui, ()| {
            ui.set_max_width(116.0);
            let row = NavRow::new("Dan");
            let row = if below {
                row.subtitle(ABOUT)
            } else {
                row.caption(ABOUT)
            };
            row.show(ui, &PAL);
        });
        assert_eq!(bench.shortened(), [ABOUT]);
        let revealed = |bench: &Bench<_>| {
            let row = bench.get("Dan").rect;
            bench
                .texts()
                .iter()
                .any(|(text, rect, _)| text == ABOUT && !row.intersects(*rect))
        };
        assert!(!revealed(&bench));
        bench.key(Key::Tab);
        bench.step(vec![]);
        assert!(revealed(&bench), "room details below the name: {below}");
    }
}

#[test]
fn row_controls_show_on_hover_without_moving_anything() {
    let mut bench = rows_bench();
    assert!(!bench.has("Call general"));
    let places = |bench: &Bench<_>| ["general", "plans", "After"].map(|name| bench.get(name).rect);
    let rest = places(&bench);
    bench.point_at(rest[0].center());
    bench.step(vec![]);
    assert!(bench.has("Call general") && !bench.has("Call plans"));
    assert_eq!(places(&bench), rest);
    bench.assert_no_id_clash();
    bench.click("Call general");
    assert_eq!(bench.state, ["call"], "and not the row");
    bench.click("general");
    assert_eq!(bench.state, ["call", "general"]);
    bench.point_at(rest[2].center());
    bench.step(vec![]);
    assert!(!bench.has("Call general"));
}

#[test]
fn the_controls_of_other_rows_wait_until_an_open_menu_has_closed() {
    const NAMES: [&str; 3] = ["Mara", "Dan", "June"];
    let mut bench = Bench::new((), |ui, ()| {
        ui.set_max_width(240.0);
        for name in NAMES {
            let more = format!("More for {name}");
            let row = NavRow::new(name).trailing(|ui| {
                let more = IconButton::new(Icon::More, &more).size(24.0).show(ui, &PAL);
                menu(ui, &PAL, &more, |ui| {
                    menu_item(ui, &PAL, None, "Rename");
                });
            });
            row.show(ui, &PAL);
        }
    });
    let shown = |bench: &Bench<_>| NAMES.map(|name| bench.has(&format!("More for {name}")));
    let start = |bench: &Bench<_>, name| bench.get(name).rect.left_center() + vec2(4.0, 0.0);
    bench.point_at(start(&bench, "Mara"));
    bench.step(vec![]);
    assert_eq!(shown(&bench), [true, false, false]);
    bench.click("More for Mara");
    bench.point_at(start(&bench, "June"));
    bench.step(vec![]);
    assert!(bench.has("Rename"));
    assert_eq!(shown(&bench), [true, false, false], "the menu is hers");
    bench.key(Key::Escape);
    bench.step(vec![]);
    assert!(!bench.has("Rename") && bench.has("More for June"));
}

#[test]
fn tab_reaches_the_controls_of_each_row_in_order() {
    let mut bench = rows_bench();
    let order = ["general", "Call general", "plans", "Call plans", "After"];
    for name in order {
        bench.key(Key::Tab);
        assert_eq!(bench.focused(), name);
    }
    for name in order.into_iter().rev().skip(1) {
        bench.keys(Modifiers::SHIFT, Key::Tab);
        assert_eq!(bench.focused(), name, "and the same way back");
    }
}

#[test]
fn rows_stand_equally_far_apart_whatever_they_show() {
    let rows: [fn(NavRow) -> NavRow; 8] = [
        |row| row,
        |row| row.dimmed(true),
        |row| row.selected(true),
        |row| row.badge(Badge::Mention(3)).caption("2h"),
        |row| row.you(true).unread(true),
        |row| {
            row.status(|ui| {
                status_icon(ui, &PAL, Icon::MicOff, "Muted", PAL.text_dim);
            })
        },
        |row| {
            row.trailing(|ui| {
                IconButton::new(Icon::More, "More")
                    .size(28.0)
                    .show(ui, &PAL);
            })
        },
        |row| {
            row.keep_trailing().trailing(|ui| {
                Button::neutral("Join").size(Size::Compact).show(ui, &PAL);
            })
        },
    ];
    let bench = Bench::new((), move |ui, ()| {
        ui.spacing_mut().item_spacing.y = 2.0;
        for (index, with) in rows.iter().enumerate() {
            let row = NavRow::new("Mara").avatar("Mara", Presence::Offline);
            let used = with(row).show(ui, &PAL);
            assert_eq!(used.rect.top(), index as f32 * 38.0, "row {index}");
        }
    });
    bench.assert_no_id_clash();
}

#[test]
fn the_current_row_has_its_own_mark_even_with_the_focus_on_another_row() {
    let mut bench = Bench::new("Home", |ui, active| {
        for name in ["Home", "Friends"] {
            NavRow::new(name).selected(name == *active).show(ui, &PAL);
        }
    });
    bench.key(Key::Tab);
    bench.key(Key::Tab);
    let friends = bench.get("Friends").rect;
    for current in ["Home", "Friends"] {
        bench.state = current;
        bench.step(vec![]);
        let marks: Vec<_> = bench
            .boxes()
            .into_iter()
            .filter(|shape| shape.fill == PAL.accent)
            .collect();
        assert_eq!(marks.len(), 1);
        let mark = marks[0].rect;
        assert!(bench.get(current).rect.contains_rect(mark));
        assert!(mark.right() < bench.text(current).left());
        assert!(contrast(marks[0].fill, PAL.raised) >= 3.0);
        assert_eq!(friends, bench.get("Friends").rect);
        assert_eq!(bench.ring(), Some(friends.shrink(2.0)));
    }
}

#[test]
fn a_row_says_everything_it_shows() {
    let bench = Bench::new((), |ui, ()| {
        NavRow::new("Mara Kovacs")
            .avatar("Mara Kovacs", Presence::Online)
            .badge(Badge::Mention(2))
            .caption("2h")
            .selected(true)
            .status(|ui| {
                status_icon(ui, &PAL, Icon::MicOff, "Muted", PAL.text_dim);
            })
            .show(ui, &PAL);
        avatar_with(ui, &PAL, 36.0, "Dan Reyes", Presence::Offline);
        IconButton::new(Icon::Chat, "Chat")
            .badge(Badge::Unread(4))
            .show(ui, &PAL);
        IconButton::new(Icon::People, "Members")
            .pressed(true)
            .show(ui, &PAL);
        spinner(ui, &PAL, 16.0);
        section(ui, &PAL, "Direct messages", |_| {});
    });
    let row = bench.get("Mara Kovacs");
    assert_eq!(
        row.description.as_deref(),
        Some("Online, 2h, 2 new for you")
    );
    assert_eq!(row.on, Some(true));
    assert_eq!(bench.get("Muted").role, Role::Image);
    assert!(bench.has("Dan Reyes, offline"));
    assert_eq!(bench.get("Chat").description.as_deref(), Some("4 unread"));
    assert_eq!(bench.get("Members").on, Some(true));
    assert_eq!(bench.get("Loading").role, Role::ProgressIndicator);
    assert_eq!(bench.get("Direct messages").role, Role::Heading);
}

#[test]
fn a_section_heading_shows_all_its_words_with_and_without_a_control() {
    let bench = Bench::sized(vec2(240.0, 200.0), (), |ui, _| {
        section(ui, &PAL, "Direct messages", |_| {});
        section(ui, &PAL, "Voice channels", |ui| {
            IconButton::new(Icon::Plus, "Add a voice channel")
                .size(24.0)
                .show(ui, &PAL);
        });
    });
    // A heading that is cut still has its whole text as a name.
    for heading in ["Direct messages", "Voice channels"] {
        let width = bench.text(heading).width();
        assert!(width > 80.0, "{heading} is {width} wide");
    }
    let button = bench.get("Add a voice channel").rect;
    assert!(bench.text("Voice channels").right() < button.left());
}

/// Three messages with a toolbar, and what was picked.
fn messages_bench() -> Bench<Vec<String>> {
    Bench::new(vec![], |ui, picked: &mut Vec<String>| {
        ui.spacing_mut().item_spacing.y = 0.0;
        ui.add_space(40.0);
        for author in ["Mara", "Dan", "June"] {
            let size = vec2(500.0, 24.0);
            let sense = Sense::focusable_noninteractive();
            let (_, message) = ui.allocate_exact_size(size, sense);
            message
                .widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Other, true, author));
            hover_tools(ui, &PAL, &message, 20.0, |ui| {
                let reply = format!("Reply to {author}");
                IconButton::new(Icon::Reply, &reply)
                    .size(28.0)
                    .show(ui, &PAL);
                let more = format!("More for {author}");
                let more = IconButton::new(Icon::More, &more).size(28.0).show(ui, &PAL);
                menu(ui, &PAL, &more, |ui| {
                    if menu_item(ui, &PAL, None, "Copy text").clicked() {
                        picked.push(author.to_owned());
                    }
                });
            });
        }
        Button::neutral("After").show(ui, &PAL);
    })
}

#[test]
fn a_message_toolbar_belongs_to_one_message_and_stays_while_it_is_used() {
    let mut bench = messages_bench();
    let shown = |bench: &Bench<_>| {
        ["Mara", "Dan", "June"].map(|name| bench.has(&format!("Reply to {name}")))
    };
    assert_eq!(shown(&bench), [false; 3]);
    let after = bench.get("After").rect;
    let dan = bench.get("Dan").rect;
    bench.point_at(dan.center());
    assert_eq!(shown(&bench), [false, true, false]);
    let reply = bench.get("Reply to Dan").rect;
    assert!(reply.right() < dan.right() && reply.center().y > dan.top());
    assert!(reply.top() < dan.top(), "it reaches over the message above");
    bench.step(vec![]);
    assert_eq!(bench.get("Reply to Dan").rect, reply, "it does not jump");

    // Its upper edge lies over the message above, which must not take the pointer.
    bench.point_at(reply.center_top() + vec2(0.0, 2.0));
    for _ in 0..3 {
        bench.step(vec![]);
        assert_eq!(shown(&bench), [false, true, false]);
    }
    bench.click("More for Dan");
    for name in ["Copy text", "June"] {
        // The menu hangs over June, but not over the start of that line.
        let at = bench.get(name).rect.left_center() + vec2(4.0, 0.0);
        bench.point_at(at);
        bench.step(vec![]);
        assert_eq!(shown(&bench), [false, true, false], "its menu is open");
    }
    bench.click("Copy text");
    assert_eq!(bench.state, ["Dan"]);
    bench.point_at(after.center());
    bench.step(vec![]);
    assert_eq!(shown(&bench), [false; 3]);
    assert_eq!(bench.get("After").rect, after, "nothing moved");
    bench.assert_no_id_clash();
}

#[test]
fn a_message_toolbar_is_the_next_stop_after_its_message() {
    let mut bench = messages_bench();
    for name in [
        "Mara",
        "Reply to Mara",
        "More for Mara",
        "Dan",
        "Reply to Dan",
    ] {
        bench.key(Key::Tab);
        assert_eq!(bench.focused(), name);
    }
    assert!(!bench.has("Reply to Mara"));
    for name in ["Dan", "More for Mara", "Reply to Mara", "Mara"] {
        bench.keys(Modifiers::SHIFT, Key::Tab);
        assert_eq!(bench.focused(), name);
    }
}

#[test]
fn settings_rows_keep_their_height() {
    let mut bench = Bench::new(false, |ui, on: &mut bool| {
        ui.set_max_width(600.0);
        settings_group(ui, &PAL, Some("Voice"), |ui| {
            settings_row(ui, &PAL, "Volume", "", |ui| {
                Button::neutral("Test").show(ui, &PAL);
            });
            settings_row(ui, &PAL, "Tall", "", |ui| {
                Button::neutral("Large one")
                    .size(Size::Large)
                    .show(ui, &PAL);
            });
            if let Some(next) = settings_switch(ui, &PAL, "Sounds", "For new messages.", *on) {
                *on = next;
            }
            settings_block(ui, &PAL, |ui| Button::neutral("In a block").show(ui, &PAL));
        });
        Button::neutral("After").show(ui, &PAL);
    });
    let first = bench.get("After").rect;
    for _ in 0..5 {
        bench.step(vec![]);
    }
    assert_eq!(bench.get("After").rect, first);
    let test = bench.get("Test").rect;
    assert_eq!(test.right(), 600.0 - 17.0, "against the end of the row");
    assert_eq!(bench.get("Volume").rect.height(), 48.0);
    assert_eq!(bench.get("Volume").rect.center().y, test.center().y);
    bench.click_at(bench.text("For new messages.").center());
    assert!(bench.state, "the whole row is the switch");
    bench.step(vec![]);
    assert_eq!(bench.get("Sounds").on, Some(true));
    assert_eq!(bench.get("Voice").role, Role::Heading);
}

#[test]
fn a_settings_row_says_all_that_it_shows() {
    let bench = Bench::new((), |ui, ()| {
        ui.set_max_width(600.0);
        settings_group(ui, &PAL, None, |ui| {
            let plain = |_: &mut Ui| {};
            let mara = SettingsRow::new("Mara").avatar("Mara", Presence::Online);
            mara.you(true).code("clr-ABCD-EFGH").show(ui, &PAL, plain);
            // Somebody without a name.
            let code = "clr-JKLM-NPQR";
            let row = SettingsRow::new(code).code(code).sub("Joined today");
            row.show(ui, &PAL, plain);
            let row = SettingsRow::new("Dan").sub("In Weekend crew");
            row.code("clr-STUV-WXYZ").show(ui, &PAL, plain);
            let row = SettingsRow::new("Calls").icon(Icon::Speaker);
            row.sub("Available").show(ui, &PAL, plain);
            let row = SettingsRow::new("Shortcut").sub("Works in every app.");
            row.wrong(Some("Choose another.")).show(ui, &PAL, plain);
            SettingsRow::error("It didn't work.").show(ui, &PAL, plain);
            let row = SettingsRow::new("Test").news("Say something.");
            row.show(ui, &PAL, plain);
        });
    });
    for (name, about) in [
        ("Mara (you)", "clr-ABCD-EFGH"),
        ("clr-JKLM-NPQR", "Joined today"),
        ("Dan", "In Weekend crew, clr-STUV-WXYZ"),
        ("Calls", "Available"),
        ("Shortcut", "Choose another."),
        ("Test", "Say something."),
    ] {
        let row = bench.get(name);
        assert_eq!(row.description.as_deref().unwrap_or_default(), about);
    }
    assert_eq!(bench.get("It didn't work.").role, Role::Alert);
    // Read out when they come, and a line that never changes is not.
    assert_eq!(bench.get("Choose another.").role, Role::Alert);
    assert_eq!(bench.get("Say something.").role, Role::Status);
    assert!(!bench.seen().any(|seen| seen.name == "In Weekend crew"));
    assert!(!bench.has("Works in every app."));
    let left = |text: &str| bench.text(text).left();
    let sign = left("Choose another.") - left("Shortcut");
    assert_eq!(sign, 20.0, "room for a sign, as below a field");
}

#[test]
fn a_row_stays_as_tall_while_its_title_is_typed() {
    let mut bench = Bench::new((false, None, String::new()), |ui, state| {
        ui.set_max_width(600.0);
        let (typing, wrong, name) = state;
        settings_group(ui, &PAL, None, |ui| {
            let row = SettingsRow::new("general").sub("Everyone").icon(Icon::Hash);
            if *typing {
                let field = Field::new("Name", name).error(*wrong);
                row.edit(ui, &PAL, field, |ui| {
                    Button::primary("Save").show(ui, &PAL);
                    Button::ghost("Cancel").show(ui, &PAL);
                });
            } else {
                row.show(ui, &PAL, |ui| Button::neutral("Rename").show(ui, &PAL));
            }
        });
        Button::neutral("After").show(ui, &PAL);
    });
    let before = bench.get("After").rect;
    bench.state.0 = true;
    bench.step(vec![]);
    bench.step(vec![]);
    assert_eq!(bench.get("After").rect, before);
    let [field, save, cancel] = ["Name", "Save", "Cancel"].map(|name| bench.get(name).rect);
    assert_eq!(field.center().y, save.center().y);
    assert!(field.width() > 300.0, "it takes what the buttons leave");
    assert_eq!(field.right() + 8.0, save.left());
    assert_eq!(save.right() + 8.0, cancel.left());
    assert_eq!(cancel.right(), 600.0 - 17.0);
    for name in ["Name", "Save", "Cancel"] {
        bench.key(Key::Tab);
        assert_eq!(bench.focused(), name);
    }
    bench.state.1 = Some("Somebody took that name.");
    bench.step(vec![]);
    bench.step(vec![]);
    assert!(bench.get("After").rect.top() > before.top(), "room for why");
    assert_eq!(bench.get("Name").rect, field);
}

#[test]
fn a_setting_that_is_typed_says_what_is_wrong_beside_its_title() {
    let mut bench = Bench::new((None, String::new()), |ui, (wrong, name)| {
        ui.set_max_width(600.0);
        settings_group(ui, &PAL, None, |ui| {
            let field = Field::new("Display name", name).help("Friends see it.");
            settings_field(ui, &PAL, field.error(*wrong));
        });
        Button::neutral("After").show(ui, &PAL);
    });
    let before = bench.get("After").rect;
    let field = |bench: &Bench<_>| bench.get("Display name").clone();
    let about = |bench: &Bench<_>| field(bench).description.unwrap_or_default();
    assert_eq!(field(&bench).rect.height(), 32.0);
    assert_eq!(field(&bench).rect.right(), 600.0 - 17.0);
    assert_eq!(about(&bench), "Friends see it.");
    bench.state.0 = Some("Enter a name.");
    bench.step(vec![]);
    bench.step(vec![]);
    assert_eq!(about(&bench), "Enter a name.");
    let shown = |text: &str| {
        bench
            .texts()
            .iter()
            .filter(|(seen, ..)| seen == text)
            .count()
    };
    assert_eq!(shown("Enter a name."), 1);
    assert_eq!(shown("Friends see it."), 0);
    assert_eq!(bench.get("After").rect, before, "nothing moves");
}

#[test]
fn a_row_below_people_is_in_line_with_their_names() {
    let mut name = String::new();
    let bench = Bench::new((), move |ui, ()| {
        ui.set_max_width(600.0);
        settings_group(ui, &PAL, None, |ui| {
            let mara = SettingsRow::new("Mara").avatar("Mara", Presence::None);
            mara.show(ui, &PAL, |_| {});
            let row = SettingsRow::new("Somebody else").icon(Icon::Plus);
            row.below_people().show(ui, &PAL, |_| {});
            let row = SettingsRow::new("").icon(Icon::Plus).below_people();
            row.edit(ui, &PAL, Field::new("Name", &mut name), |_| {});
        });
    });
    let left = |text: &str| bench.text(text).left();
    let field = bench.get("Name").rect.left();
    for name in ["Mara", "Somebody else"] {
        assert!((left(name) - field).abs() < 2.0, "{name}");
    }
}

#[test]
fn a_busy_group_says_so_beside_its_title_and_moves_nothing() {
    let mut bench = Bench::new(false, |ui, busy: &mut bool| {
        let group = SettingsGroup::new().title("Members").busy(*busy);
        group.note("They see it at once.").show(ui, &PAL, |ui| {
            Button::neutral("Remove").show(ui, &PAL);
        });
        Button::neutral("After").show(ui, &PAL);
    });
    bench.focus("Remove");
    let before = ["Remove", "After"].map(|name| bench.get(name).rect);
    bench.state = true;
    bench.step(vec![]);
    assert_eq!(["Remove", "After"].map(|name| bench.get(name).rect), before);
    assert_eq!(bench.focused(), "Remove");
    assert!(bench.moving, "the mark turns");
    assert!(bench.has("They see it at once."));
}

#[test]
fn a_select_looks_for_its_options_each_time_it_opens() {
    let mut bench = Bench::new((0, None), |ui, (looked, picked): &mut (u32, _)| {
        let find = || {
            *looked += 1;
            vec![
                (1, "Left display".to_owned()),
                (2, "Right display".to_owned()),
            ]
        };
        let select = Select::new("Display").empty("Choose one");
        let value = picked.map(|_: i32| "A display");
        let next = select.show_found(ui, &PAL, value, &picked.unwrap_or(0), find);
        *picked = next.or(*picked);
    });
    assert_eq!(bench.get("Display").value.as_deref(), Some("Choose one"));
    for times in 1..3 {
        bench.click("Display");
        for _ in 0..5 {
            bench.step(vec![]);
        }
        assert_eq!(bench.state.0, times);
        let other = ["Left display", "Right display"][times as usize - 1];
        bench.click(other);
        assert_eq!(bench.state.1, Some(times as i32));
        bench.step(vec![]);
        assert!(!bench.has(other));
        assert_eq!(bench.get("Display").value.as_deref(), Some("A display"));
    }
}

#[test]
fn a_code_that_people_compare_shows_all_of_itself() {
    let code = "0123456789abcdef".repeat(4);
    for width in [700.0, 420.0, 300.0] {
        let whole = code.clone();
        let mut bench = Bench::new((), move |ui, ()| {
            ui.set_max_width(width);
            copy_code(ui, &PAL, "Copy code", &whole, Kind::Neutral);
        });
        let shown = bench.text(&code);
        let button = bench.get("Copy code").rect;
        assert!(shown.right() < button.left(), "{width}");
        assert!(button.right() < width);
        assert!(bench.get(&code).rect.contains_rect(shown));
        bench.click("Copy code");
        assert_eq!(bench.copied(), Some(&*code));
    }
}

#[test]
fn search_empties_with_its_button_and_keeps_focus() {
    let mut bench = Bench::new(String::new(), |ui, query: &mut String| {
        search_field(ui, &PAL, query, "Search people");
        Button::neutral("After").show(ui, &PAL);
    });
    assert_eq!(bench.get("Search people").role, Role::SearchInput);
    assert!(!bench.has("Clear"));
    bench.click("Search people");
    bench.write("mara");
    assert_eq!(bench.state, "mara");
    bench.step(vec![]);
    bench.click("Clear");
    assert_eq!(bench.state, "");
    bench.step(vec![]);
    assert_eq!(bench.focused(), "Search people");
    bench.write("d");
    assert_eq!(bench.state, "d");
}

#[test]
fn a_pasted_secret_can_be_cleared_from_the_finder_without_opening_a_result() {
    let mut bench = Bench::new(("abc123".to_owned(), 0), |ui, (query, changes)| {
        let names = ("Search", "Find a place or person");
        let field = finder_field(ui, &PAL, query, names, true);
        *changes += u32::from(field.changed());
    });
    let field = bench.get("Search").rect;
    let clear = bench.get("Clear search");
    assert_eq!(clear.rect.size(), Vec2::splat(32.0));
    assert!(field.contains_rect(clear.rect));
    assert!(
        bench
            .texts()
            .iter()
            .all(|(text, ..)| !text.contains("abc123"))
    );
    bench.key(Key::Tab);
    bench.key(Key::Tab);
    assert_eq!(bench.focused(), "Clear search");
    bench.key(Key::Enter);
    bench.step(vec![]);
    assert_eq!(bench.state, (String::new(), 1));
    assert!(!bench.has("Clear search"));
    assert_eq!(bench.get("Search").rect, field);
    assert_eq!(bench.focused(), "Search");
    bench.write("mara");
    bench.step(vec![]);
    bench.click("Clear search");
    assert_eq!(bench.state, (String::new(), 3));
    assert_eq!(bench.focused(), "Search");
}

#[test]
fn a_field_keeps_focus_when_something_appears_above_it() {
    let mut bench = Bench::new((false, String::new()), |ui, (more, text)| {
        if *more {
            banner(ui, &PAL, Tone::Error, "The message was not sent.", None);
            Button::neutral("New").show(ui, &PAL);
        }
        Field::new("Name", text).show(ui, &PAL);
        search_field(ui, &PAL, &mut String::new(), "Search");
    });
    for name in ["Name", "Search"] {
        bench.state.0 = false;
        bench.step(vec![]);
        bench.click(name);
        bench.state.0 = true;
        bench.step(vec![]);
        bench.step(vec![]);
        assert_eq!(bench.focused(), name);
    }
}

/// Over the dark fill, the line of a field came out in the color of a card and could not be seen.
#[test]
fn the_line_around_a_field_can_be_seen_on_every_surface() {
    let bench = Bench::new(String::new(), |ui, buffer| {
        Field::new("Name", buffer).show(ui, &PAL);
        segmented(ui, &PAL, "Quality", &[(0, "Text"), (1, "Motion")], 0);
        copy_field(ui, &PAL, "Copy code", "CLR-9QF2", Kind::Neutral);
    });
    let mut boxes = bench.boxes();
    boxes.retain(|shape| shape.fill == PAL.input);
    assert_eq!(boxes.len(), 3);
    // The fill of a box ends where its own line begins.
    let editable = boxes.remove(0).stroke;
    assert_eq!(editable.width, 1.0);
    let line = egui::Stroke::new(1.0, PAL.border);
    assert!(boxes.iter().all(|shape| shape.stroke == line), "{boxes:?}");
    for surface in [PAL.panel, PAL.window, PAL.card, PAL.raised] {
        let outline = contrast(surface.blend(editable.color), surface);
        assert!(outline >= 3.0, "{outline} on {surface:?}");
        let seen = contrast(surface.blend(PAL.border), surface);
        assert!(seen > 1.2, "{seen} on {surface:?}");
    }
}

#[test]
fn the_message_box_shows_focus_even_while_the_message_is_too_long() {
    for wrong in [false, true] {
        let mut bench = Bench::new(false, move |ui, writes| {
            let below = ui.painter().add(egui::Shape::Noop);
            let rect = Rect::from_min_size(Pos2::ZERO, vec2(260.0, COMPOSER));
            message_box(ui, &PAL, below, rect, wrong, *writes);
        });
        let idle = bench.boxes()[0].clone();
        bench.state = true;
        bench.step(vec![]);
        let active = bench.boxes()[0].clone();
        assert_eq!(idle.rect, active.rect);
        assert!(active.stroke.width > idle.stroke.width);
        assert_eq!(
            active.stroke.color,
            if wrong { PAL.red } else { PAL.accent }
        );
        for line in [idle.stroke, active.stroke] {
            assert!(contrast(PAL.window.blend(line.color), PAL.window) >= 3.0);
        }
    }
}

#[test]
fn switches_sliders_and_selections_have_visible_edges_at_rest() {
    let bench = Bench::new((), |ui, ()| {
        switch_row(ui, &PAL, false, "Mute", "");
        slider(ui, &PAL, "Volume", &mut 0.0, 0.0..=100.0, 5.0, "0%");
        segmented(ui, &PAL, "Panel", &PANELS, 0);
        IconButton::new(Icon::Mic, "Mic")
            .pressed(true)
            .show(ui, &PAL);
    });
    let boxes = bench.boxes();
    let track = |height| {
        boxes
            .iter()
            .find(|shape| shape.rect.height() == height)
            .unwrap()
            .fill
    };
    for color in [track(20.0), track(4.0)] {
        for surface in [PAL.window, PAL.panel, PAL.card, PAL.raised] {
            assert!(
                contrast(surface.blend(color), surface) >= 3.0,
                "{color:?} on {surface:?}"
            );
        }
    }
    assert!(contrast(track(20.0), PAL.text_bright) >= 3.0);
    for (name, background) in [("Chat", PAL.input), ("Mic", PAL.raised)] {
        let rect = bench.get(name).rect;
        let selected = boxes.iter().find(|shape| shape.rect == rect).unwrap();
        let edge = background.blend(selected.stroke.color);
        assert!(contrast(edge, background) >= 3.0, "{name}");
    }
}

#[test]
fn what_went_wrong_is_said_out_loud_wherever_it_stands() {
    let mut bench = Bench::new((false, String::new()), |ui, (failed, code)| {
        ui.set_max_width(600.0);
        let expired = failed.then_some("That code has expired.");
        Field::new("Code", code).error(expired).show(ui, &PAL);
        if !*failed {
            return;
        }
        note(ui, &PAL, Tone::Error, "Not sent.");
        note(ui, &PAL, Tone::Info, "Only measurements.");
        settings_group(ui, &PAL, None, |ui| {
            let row = SettingsRow::error("It didn't work.");
            row.show(ui, &PAL, |_| {});
        });
    });
    assert!(bench.spoken().is_empty());
    bench.state.0 = true;
    bench.step(vec![]);
    let said = ["That code has expired.", "Not sent.", "It didn't work."];
    assert_eq!(bench.spoken(), said, "each of them once");
}

#[test]
fn a_field_says_what_is_wrong_with_it() {
    let bench = Bench::new(String::new(), |ui, text| {
        let error = Some("That code has expired.");
        Field::new("Code", text)
            .help("From a friend")
            .error(error)
            .show(ui, &PAL);
        Field::new("Password", text)
            .help("Optional")
            .secret()
            .hide_label()
            .show(ui, &PAL);
    });
    let code = bench.get("Code");
    assert_eq!(code.description.as_deref(), Some("That code has expired."));
    assert_eq!(
        bench.get_as(Role::Alert, "That code has expired.").name,
        "That code has expired."
    );
    assert!(!bench.has("From a friend"), "the error takes its place");
    assert_eq!(
        bench.get("Password").description.as_deref(),
        Some("Optional")
    );
    let labels = bench
        .texts()
        .into_iter()
        .filter(|(text, ..)| text == "Password");
    assert_eq!(labels.count(), 0);
}

#[test]
fn copying_says_so_for_two_seconds_and_nothing_moves() {
    let controls: [Clickable; 4] = [
        |ui| {
            CopyButton::new("Copy it", "CLR-9QF2")
                .show(ui, &PAL)
                .clicked()
        },
        |ui| {
            let button = CopyButton::new("Copy it", "CLR-9QF2").size(Size::Compact);
            button.icon_only().show(ui, &PAL).clicked()
        },
        |ui| copy_text(ui, &PAL, "Copy it", "CLR-9QF2").clicked(),
        |ui| copy_field(ui, &PAL, "Copy it", "CLR-9QF2", Kind::Neutral).clicked(),
    ];
    for control in controls {
        let mut bench = Bench::new(0, counting(control));
        let rest = bench.get("Copy it").rect;
        bench.click("Copy it");
        assert_eq!(bench.copied(), Some("CLR-9QF2"));
        assert_eq!(bench.get("Copied").rect, rest, "at once");
        bench.wait(1.5);
        assert!(bench.has("Copied"));
        bench.wait(0.6);
        assert!(!bench.has("Copied"));
        assert_eq!(bench.get("Copy it").rect, rest);
    }
}

#[test]
fn a_code_is_shown_whole_where_there_is_no_room_for_its_icon() {
    let shown = |width: f32| {
        let bench = Bench::new((), move |ui, ()| {
            ui.set_max_width(width);
            copy_text(ui, &PAL, "Copy friend code", "clr-9QF2-NKD7");
        });
        let whole = bench.get("Copy friend code").rect.width();
        (whole, bench.text("clr-9QF2-NKD7").width())
    };
    let (whole, text) = shown(400.0);
    assert!(whole > text + 12.0, "there is room for the icon");
    assert_eq!(shown(whole - 4.0), (whole - 4.0, text));
}

#[test]
fn the_copy_target_includes_the_space_around_a_friend_code() {
    let mut bench = Bench::new((), |ui, ()| {
        ui.add_space(8.0);
        copy_text(ui, &PAL, "Copy friend code", "clr-9QF2-NKD7");
    });
    let target = bench.get("Copy friend code").visible;
    assert!(target.height() >= 24.0);
    let icon = bench
        .boxes()
        .into_iter()
        .find(|shape| shape.brush.is_some())
        .expect("copy icon at rest")
        .rect;
    assert!(target.expand(0.5).contains_rect(icon));
    assert!(icon.left() > bench.text("clr-9QF2-NKD7").right());
    bench.click_at(target.center_bottom() - vec2(0.0, 1.0));
    assert_eq!(bench.copied(), Some("clr-9QF2-NKD7"));
}

#[test]
fn an_icon_button_shows_its_name_and_keys_when_the_keyboard_gets_there() {
    let mut bench = Bench::new((), |ui, ()| {
        IconButton::new(Icon::Mic, "Mute")
            .shortcut("Ctrl Shift M")
            .show(ui, &PAL);
        Button::neutral("Search").shortcut("Ctrl K").show(ui, &PAL);
        Button::primary("Create")
            .enabled(false)
            .hint("Give it a name first")
            .show(ui, &PAL);
    });
    let painted = |bench: &Bench<_>, text: &str| bench.texts().iter().any(|(t, ..)| t == text);
    assert!(!painted(&bench, "Mute"));
    bench.key(Key::Tab);
    bench.step(vec![]);
    assert!(painted(&bench, "Mute") && painted(&bench, "Ctrl Shift M"));
    bench.key(Key::Tab);
    bench.step(vec![]);
    assert!(!painted(&bench, "Mute") && painted(&bench, "Ctrl K"));

    let create = bench.get("Create").rect.center();
    bench.click_at(pos2(900.0, 600.0));
    // A tip that follows a click at once would only be in the way.
    bench.wait(1.0);
    bench.point_at(create);
    bench.wait(1.0);
    bench.wait(1.0);
    assert!(
        painted(&bench, "Give it a name first"),
        "also while it is off"
    );
}

/// egui would take this one from the font of the words, where it is as narrow as the letters.
#[test]
fn an_emoji_has_its_room_in_every_text() {
    const SIGN: &str = "↕️";
    let texts: [fn(&mut Ui); 14] = [
        |ui| drop(ui.add(plain(text(SIGN, 14.0, PAL.text)))),
        |ui| drop(wrapped(ui, strong(SIGN, 14.0, PAL.text))),
        |ui| {
            centered_text(ui, SIGN, FontId::proportional(14.0), PAL.text);
        },
        |ui| drop(link(ui, &PAL, heading(SIGN, 14.0, PAL.text), "Profile")),
        |ui| drop(Button::neutral(SIGN).show(ui, &PAL)),
        |ui| drop(NavRow::new(SIGN).show(ui, &PAL)),
        |ui| SettingsRow::new(SIGN).show(ui, &PAL, |_| {}),
        |ui| SettingsRow::new("Name").sub(SIGN).show(ui, &PAL, |_| {}),
        |ui| drop(Field::new("Name", &mut SIGN.to_owned()).show(ui, &PAL)),
        |ui| {
            drop(
                Field::new("Name", &mut String::new())
                    .hint(SIGN)
                    .show(ui, &PAL),
            )
        },
        |ui| _ = switch_row(ui, &PAL, true, SIGN, ""),
        |ui| _ = switch_row(ui, &PAL, true, "Name", SIGN),
        |ui| drop(banner(ui, &PAL, Tone::Error, SIGN, None)),
        |ui| drop(avatar_with(ui, &PAL, 28.0, SIGN, Presence::None)),
    ];
    for (i, add) in texts.into_iter().enumerate() {
        let bench = Bench::new((), move |ui, ()| add(ui));
        assert!(bench.text(SIGN).width() > 12.0, "text {i}");
    }
    let mut bench = Bench::new((), |ui, ()| {
        IconButton::new(Icon::Mic, SIGN).show(ui, &PAL);
    });
    bench.key(Key::Tab);
    bench.step(vec![]);
    assert!(bench.text(SIGN).width() > 12.0, "a tooltip");
}

#[test]
fn what_is_secret_is_not_painted() {
    let bench = Bench::new("ab 1️⃣".to_owned(), |ui, text| {
        Field::new("Password", text)
            .secret()
            .hide_label()
            .show(ui, &PAL);
    });
    let texts: Vec<_> = bench.texts().into_iter().map(|(text, ..)| text).collect();
    assert_eq!(texts, ["••••••"]);
}

#[test]
fn a_long_tooltip_wraps() {
    let mut bench = Bench::new((), |ui, ()| {
        IconButton::new(Icon::Mic, LONG).show(ui, &PAL);
    });
    bench.key(Key::Tab);
    bench.step(vec![]);
    let tip = bench.text(LONG);
    assert!(tip.width() <= 280.0 && tip.height() > 24.0, "{tip:?}");
}

#[test]
fn a_control_can_say_more_than_its_name() {
    const MORE: &str = "The others hear nothing of what you share.";
    let mut bench = Bench::new((), |ui, ()| {
        Button::ghost("Sound").hint(MORE).show(ui, &PAL);
        Button::ghost("Pointer")
            .icon(Icon::Pointer)
            .short(true)
            .hint(MORE)
            .show(ui, &PAL);
        Select::new("Picture size")
            .hint(MORE)
            .show(ui, &PAL, &[(0, "Fit")], 0);
    });
    for name in ["Sound", "Pointer", "Picture size"] {
        assert_eq!(bench.get(name).description.as_deref(), Some(MORE), "{name}");
        bench.key(Key::Tab);
        bench.step(vec![]);
        assert_eq!(bench.focused(), name);
        let more = bench.text(MORE);
        // An icon has no words, so the name comes first.
        if name == "Pointer" {
            assert!(bench.text(name).bottom() <= more.top());
        }
    }
}

#[test]
fn the_bars_of_a_level_are_flat_in_silence_and_move_nothing_when_it_gets_loud() {
    let draw = |level: Option<f32>, short: bool| {
        let bench = Bench::new((), move |ui, ()| {
            Button::ghost("Sound")
                .icon(Icon::Speaker)
                .short(short)
                .level(level)
                .show(ui, &PAL);
        });
        let button = bench.get("Sound").rect;
        let mut bars = bench.boxes();
        bars.retain(|shape| shape.rect.width() == 2.0);
        assert!(bars.iter().all(|bar| button.contains_rect(bar.rect)));
        let bars: Vec<_> = bars.iter().map(|bar| bar.rect.height()).collect();
        (button.width(), bars)
    };
    for short in [false, true] {
        let (width, bars) = draw(None, short);
        assert!(bars.is_empty());
        let (with_bars, silent) = draw(Some(0.0), short);
        assert!(with_bars > width);
        assert_eq!(silent, [2.0; 4], "a silent room shows no sound");
        let (still, loud) = draw(Some(1.0), short);
        assert_eq!(still, with_bars);
        assert!(loud.iter().all(|height| *height > 5.0), "{loud:?}");
    }
}

#[test]
fn a_banner_has_one_action_and_is_announced() {
    let mut bench = Bench::new(0, |ui, tried: &mut u32| {
        let action = Some("Try again");
        let used = banner(ui, &PAL, Tone::Error, "The message was not sent.", action);
        *tried += u32::from(used.is_some_and(|button| button.clicked()));
        assert!(banner(ui, &PAL, Tone::Info, "You joined muted.", None).is_none());
    });
    assert_eq!(bench.get("The message was not sent.").role, Role::Alert);
    assert_eq!(bench.get("You joined muted.").role, Role::Status);
    assert_eq!(bench.get("You joined muted.").rect.height(), 40.0);
    bench.click("Try again");
    assert_eq!(bench.state, 1);
}

#[test]
fn a_banner_can_have_two_actions_and_keeps_its_words_beside_them() {
    let long = "Friends and people in your groups now see your name.";
    let mut bench = Bench::sized(vec2(360.0, 200.0), [0; 2], |ui, used: &mut [u32; 2]| {
        let now = banner_actions(ui, &PAL, Tone::Info, long, ["OK", "Change name"]);
        for (count, now) in used.iter_mut().zip(now) {
            *count += u32::from(now);
        }
    });
    let [words, ok, change] = [
        bench.text(long),
        bench.get("OK").rect,
        bench.get("Change name").rect,
    ];
    assert!(words.right() <= ok.left() && ok.right() < change.left());
    assert!(bench.get(long).rect.contains_rect(change), "{change:?}");
    bench.click("OK");
    assert_eq!(bench.state, [1, 0]);
    bench.click("Change name");
    assert_eq!(bench.state, [1, 1]);
}

#[test]
fn an_empty_view_sits_in_the_middle_with_its_actions_side_by_side() {
    let bench = Bench::sized(vec2(800.0, 600.0), (), |ui, ()| {
        let body = "Pick a window or a whole display. You choose who can join.";
        empty_state(
            ui,
            &PAL,
            Icon::ShareScreen,
            "Nothing is shared yet",
            body,
            |ui| {
                Button::primary("Share screen")
                    .size(Size::Large)
                    .show(ui, &PAL);
                Button::neutral("Copy link")
                    .size(Size::Large)
                    .show(ui, &PAL);
            },
        );
    });
    let title = bench.get("Nothing is shared yet").rect;
    let (share, copy) = (bench.get("Share screen").rect, bench.get("Copy link").rect);
    assert!((title.center().x - 400.0).abs() < 1.0);
    assert!((share.union(copy).center().x - 400.0).abs() < 1.0);
    assert_eq!(
        (share.top(), copy.left()),
        (copy.top(), share.right() + 8.0)
    );
    let above = title.top() - 52.0;
    assert!(
        (above - (600.0 - share.bottom())).abs() < 1.5,
        "{above} above"
    );
    let lines = "Pick a window or a whole display.\nYou choose who can join.";
    assert!(
        bench.text(lines).width() < 380.0,
        "one line for each sentence"
    );
}

#[test]
fn a_popup_of_egui_closes_before_the_sheet_below_it() {
    let mut bench = Bench::new(true, |ui, open: &mut bool| {
        if !*open {
            return;
        }
        let out = Sheet::new("old", "Old controls").show(ui.ctx(), &PAL, |ui| {
            egui::ComboBox::from_label("Device")
                .selected_text("One")
                .show_ui(ui, |ui| {
                    let _ = ui.selectable_label(false, "Two");
                });
        });
        *open = !out.dismissed;
    });
    // The box of an old select is unnamed, and its label is on the right.
    let label = bench.get("Device").rect;
    bench.click_at(label.left_center() - vec2(20.0, 0.0));
    bench.step(vec![]);
    assert!(bench.has("Two"));
    bench.key(Key::Escape);
    bench.step(vec![]);
    assert!(bench.state && !bench.has("Two"));
    bench.key(Key::Escape);
    bench.step(vec![]);
    assert!(!bench.state);
}

#[test]
fn a_page_at_rest_does_not_ask_for_more_frames() {
    let mut bench = Bench::new(false, |ui, open: &mut bool| {
        NavRow::new("general")
            .icon(Icon::Hash)
            .badge(Badge::Dot)
            .show(ui, &PAL);
        settings_group(ui, &PAL, Some("Voice"), |ui| {
            settings_row(ui, &PAL, "Volume", "", |ui| {
                slider(ui, &PAL, "Volume", &mut 0.5, 0.0..=1.0, 0.1, "50%");
            });
        });
        CopyButton::new("Copy", "text").show(ui, &PAL);
        skeleton(ui, &PAL, 3);
        spinner(ui, &PAL, 16.0);
        let more = Button::neutral("More").show(ui, &PAL);
        menu(ui, &PAL, &more, |ui| {
            menu_item(ui, &PAL, None, "Pin");
        });
        if *open {
            let ask = Confirm::new("ask", "Remove Mara?", "Their messages stay.", "Remove");
            let _ = ask.show(ui.ctx(), &PAL);
        }
    });
    let settles = |bench: &mut Bench<bool>, what: &str| {
        for _ in 0..4 {
            bench.step(vec![]);
        }
        assert!(!bench.moving, "{what}");
    };
    settles(&mut bench, "with reduced motion");
    bench.click("More");
    settles(&mut bench, "with a menu");
    bench.key(Key::Escape);
    bench.state = true;
    settles(&mut bench, "with a sheet");
}
