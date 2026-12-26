//! How a screen is shared in a call, in the picker that rooms use too: its
//! sound, and what the picture is good for.
use super::{Shown, Sound};
use crate::{
    icons::Icon,
    share_picker::{ENDS_A_PAUSE, Words, best_for},
    theme::Palette,
    ui::{IconButton, field_label, plain, popover, switch_row, text},
};
use clarity_client::voice::ScreenEncoding;
use clarity_identity::CaptureProfile;
use egui::{Align, Layout, Ui, vec2};

/// How the next source is shared.
pub(super) struct How<'a> {
    pub(super) sound: &'a mut Sound,
    pub(super) profile: &'a mut CaptureProfile,
    pub(super) encoding: &'a mut ScreenEncoding,
}

/// Which sound goes with it, and what the picture is good for.
pub(super) fn options(ui: &mut Ui, pal: &Palette, how: How, first: bool) {
    const SOUND: f32 = 200.0;
    let How {
        sound,
        profile,
        encoding,
    } = how;
    ui.horizontal_top(|ui| {
        ui.spacing_mut().item_spacing = vec2(20.0, 6.0);
        ui.vertical(|ui| {
            ui.set_width(SOUND);
            field_label(ui, pal, "Sound");
            sound.select(ui, pal, SOUND);
        });
        ui.vertical(|ui| {
            field_label(ui, pal, "Best for");
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 8.0;
                if let Some(chosen) = best_for(ui, pal, *profile) {
                    *profile = chosen;
                }
                more(ui, pal, encoding, first);
            });
        });
    });
    ui.add_space(6.0);
    let line = vec2(ui.available_width(), 16.0);
    ui.allocate_ui_with_layout(line, Layout::left_to_right(Align::Center), |ui| {
        ui.add(plain(text(sound.about("shared"), 12.0, pal.text_muted)).truncate());
    });
}

/// What few people ever need.
fn more(ui: &mut Ui, pal: &Palette, encoding: &mut ScreenEncoding, first: bool) {
    let compatible = *encoding == ScreenEncoding::Vp8;
    let button = IconButton::new(Icon::More, "More options").pressed(compatible);
    let button = button.show(ui, pal);
    popover(ui, pal, &button, 280.0, |ui| {
        let sub = match first {
            true => "Turn this on if somebody can't see your screen.",
            // A picture that is running can't change to it.
            false => {
                "Turn this on if somebody can't see your screen. \
                 Everyone has to press Watch again."
            }
        };
        if switch_row(ui, pal, compatible, "Compatible video", sub) {
            *encoding = match compatible {
                true => ScreenEncoding::Auto,
                false => ScreenEncoding::Vp8,
            };
        }
    });
}

/// What sharing something means for the call.
pub(super) fn words(shown: &Shown) -> Words {
    match shown {
        Shown::Nothing => Words::first("Choose what everyone in this call should see."),
        Shown::Live(source) => {
            let name = source.name.as_deref().unwrap_or("Your screen");
            Words::instead(format!(
                "{name} stays shared until you share something else."
            ))
        }
        Shown::Paused(_) => Words::instead(ENDS_A_PAUSE),
    }
}

#[cfg(test)]
mod tests {
    use super::super::{Apps, Controls, OnAir, Phase, Picker, Posed, Share, Source};
    use super::*;
    use crate::{
        share_check::{Gap, UNAVAILABLE},
        share_picker::{List, Recent},
        ui::testing::Bench,
    };
    use clarity_client::{
        SharingGap, SharingPart, audio_apps::AudioApplication, voice::VoiceCommand,
    };
    use egui::{Key, Vec2, accesskit::Role};

    const NORMAL: Vec2 = vec2(1280.0, 800.0);
    const SMALL: Vec2 = vec2(940.0, 600.0);
    const PATTERN: &str = "Test pattern, 1920 × 1080";
    const SQUARE: &str = "Square test pattern, 720 × 720";

    /// The picker over a call that sees this.
    fn picking(list: List, shown: Shown) -> Controls {
        Controls {
            phase: Phase::Picking(Picker::Listed(list), shown),
            ..Default::default()
        }
    }

    fn bench(size: Vec2, controls: Controls) -> Bench<Controls> {
        let mut recent = Recent::default();
        let mut bench = Bench::sized(size, controls, move |ui, controls| {
            let usual = CaptureProfile::Motion;
            controls.sheet(ui.ctx(), &Palette::clarity(), None, usual, &mut recent);
        });
        bench.step(vec![]);
        bench
    }

    #[test]
    fn what_was_chosen_goes_to_the_call_once_the_button_was_pressed() {
        type Way = fn(&mut Bench<Controls>);
        let ways: [Way; 3] = [
            |bench| {
                bench.click(SQUARE);
                bench.click("Start sharing");
            },
            |bench| {
                let at = bench.get(SQUARE).rect.center();
                bench.click_at(at);
                bench.click_at(at);
            },
            |bench| {
                bench.focus(SQUARE);
                bench.key(Key::Enter);
                assert!(bench.state.drive(&bench.ctx, None).is_none(), "only chosen");
                bench.key(Key::Enter);
            },
        ];
        for share in ways {
            let mut bench = bench(NORMAL, picking(List::patterns(), Shown::Nothing));
            share(&mut bench);
            let command = bench.state.drive(&bench.ctx, None);
            assert!(matches!(command, Some(VoiceCommand::Share { .. })));
            assert_eq!(bench.state.state(), Share::Starting);
            assert_eq!(bench.state.source(), Some("Square test pattern"));
            bench.step(vec![]);
            assert!(!bench.has(SQUARE), "the picker has closed");
        }
    }

    #[test]
    fn a_share_is_good_for_what_the_settings_say_until_something_else_is_picked() {
        let motion = |pick: Option<&str>| {
            let mut bench = bench(NORMAL, picking(List::patterns(), Shown::Nothing));
            if let Some(name) = pick {
                bench.click(name);
            }
            bench.click(SQUARE);
            bench.click("Start sharing");
            let command = bench.state.drive(&bench.ctx, None);
            let Some(VoiceCommand::Share { motion, .. }) = command else {
                panic!("nothing is shared")
            };
            // It stays for the next share in this call.
            let stays = bench.state.profile == Some(CaptureProfile::Motion);
            assert_eq!(stays, motion);
            motion
        };
        // The bench has the settings of somebody who shares games.
        assert!(motion(None));
        assert!(!motion(Some("Text")));
    }

    #[test]
    fn a_source_that_takes_its_time_can_be_given_up() {
        let mut bench = bench(NORMAL, picking(List::patterns(), Shown::Nothing));
        // Its answer never comes.
        bench.state.pose(Posed::Opening("Test pattern", None));
        bench.step(vec![]);
        let opening = |controls: &Controls| {
            matches!(
                &controls.phase,
                Phase::Picking(Picker::Opening { .. }, Shown::Nothing)
            )
        };
        bench.click(SQUARE);
        assert!(opening(&bench.state));
        bench.key(Key::Escape);
        assert_eq!(bench.state.state(), Share::Off);
    }

    #[test]
    fn closing_the_picker_ends_the_pictures_that_are_being_made() {
        type End = fn(&mut Controls);
        let ends: [End; 5] = [
            |controls| controls.cancel(),
            |controls| controls.unavailable(),
            |controls| drop(controls.stop()),
            |controls| controls.interrupted(),
            // The user leaves.
            |controls| *controls = Controls::default(),
        ];
        for end in ends {
            let (list, finder) = List::with_finder();
            let mut controls = picking(list, Shown::Live(Source::named(Some("A"))));
            assert!(!finder.stopped());
            end(&mut controls);
            assert!(finder.stopped());
        }
    }

    /// The row of sound and quality was crooked, with every control at a height of its own.
    #[test]
    fn sound_quality_and_the_buttons_stand_in_one_line_below_the_pictures() {
        for (size, shown) in [
            (NORMAL, Shown::Nothing),
            (SMALL, Shown::Nothing),
            (SMALL, Shown::Live(Source::named(Some("A")))),
        ] {
            let share = view_words(&shown);
            let bench = bench(size, picking(List::made_up(vec![]), shown));
            let sound = bench.text("Sound");
            assert_eq!(sound.top(), bench.text("Best for").top());
            let select = bench.get_as(Role::ComboBox, "Sound").rect;
            let line = ["Text", "Motion", "More options", "Cancel", share];
            let mut before = select;
            for name in line {
                let next = bench.get(name).rect;
                assert!((next.center().y - select.center().y).abs() <= 1.0, "{name}");
                assert!(before.right() <= next.left(), "{name}");
                before = next;
            }
            // The line never scrolls away with the pictures.
            let scrolled = bench.texts().into_iter().filter(|(text, ..)| {
                text.starts_with("Display") || text == "Evening walk" || text == "Windows"
            });
            for (text, words, clip) in scrolled {
                let seen = words.intersect(clip);
                let above = !seen.is_positive() || seen.bottom() <= sound.top();
                assert!(above, "{text}");
            }
            assert!(before.bottom() < size.y);
        }
    }

    fn view_words(shown: &Shown) -> &'static str {
        match shown {
            Shown::Nothing => "Start sharing",
            Shown::Live(_) | Shown::Paused(_) => "Share this instead",
        }
    }

    #[test]
    fn the_sound_of_one_app_is_chosen_by_its_name() {
        let app = |serial, label: &str| AudioApplication {
            serial,
            binary: Some(label.into()),
            label: label.into(),
        };
        let mut controls = picking(List::patterns(), Shown::Nothing);
        controls.sound.apps = Apps::Found(vec![app(1, "Browser"), app(2, "Music")]);
        let mut bench = bench(NORMAL, controls);
        bench.click("Sound");
        bench.click("Music");
        assert_eq!(bench.state.sound.selection(), Some(&app(2, "Music")));
        bench.click("Sound");
        bench.click("No sound");
        assert!(bench.state.sound.selection().is_none());
    }

    #[test]
    fn the_picker_shows_the_sound_that_goes_along_now_until_another_is_chosen() {
        let app = |serial, label: &str| AudioApplication {
            serial,
            binary: Some(label.into()),
            label: label.into(),
        };
        let halo = app(7, "Halo");
        let mut controls = picking(List::patterns(), Shown::Nothing);
        controls.sound = Sound::wanting(Some(halo.clone()));
        let mut bench = bench(NORMAL, controls);
        let chosen = |bench: &Bench<Controls>| {
            let select = bench.get_as(Role::ComboBox, "Sound");
            select.value.clone().unwrap_or_default()
        };
        // Also before anybody knows what plays something.
        assert_eq!(chosen(&bench), "Halo");
        bench.state.sound.apps = Apps::Found(vec![app(8, "Music"), halo.clone()]);
        bench.step(vec![]);
        assert_eq!(chosen(&bench), "Halo");
        // It has ended.
        bench.state.sound.apps = Apps::Found(vec![app(8, "Music")]);
        bench.step(vec![]);
        assert_eq!(chosen(&bench), "No sound");
        let ended = "The sound from Halo has ended. Only the picture is shared.";
        assert!(bench.has(ended));
        bench.click("Sound");
        bench.click("Music");
        bench.step(vec![]);
        assert_eq!(chosen(&bench), "Music");
        assert!(!bench.has(ended));
        // Another look finds the first one again, but nobody wants it any more.
        bench.click("Sound");
        bench.click("No sound");
        bench.state.sound.apps = Apps::Found(vec![app(8, "Music"), halo]);
        bench.step(vec![]);
        assert_eq!(chosen(&bench), "No sound");
        assert!(!bench.has(ended));
    }

    #[test]
    fn a_computer_that_cannot_share_gets_a_reason_instead_of_a_picker() {
        let gap = SharingGap::Blocked(SharingPart::Capture, "d3d11screencapturesrc");
        for opening in [false, true] {
            let (list, finder) = List::with_finder();
            let live = Shown::Live(Source::named(Some("A")));
            let mut bench = bench(NORMAL, picking(list, live));
            assert!(bench.has(PATTERN), "nobody waits for the answer");
            if opening {
                bench.state.pose(Posed::Opening("Test pattern", None));
            }
            finder.finds(gap.clone());
            bench.step(vec![]);
            bench.step(vec![]);
            assert!(bench.has(UNAVAILABLE));
            for words in Gap::Part(gap.clone()).words() {
                assert!(bench.has(words));
            }
            assert!(!bench.has(PATTERN));
            assert!(finder.stopped(), "nothing is looked at any more");
            bench.click("Close");
            // What was shared before goes on.
            assert_eq!(bench.state.on_air(), OnAir::Live);
            bench.step(vec![]);
            assert!(!bench.has(UNAVAILABLE));
        }
    }
}
