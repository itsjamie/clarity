//! A screen you watch, with controls that lie over it while somebody wants
//! them. It is the same on the stage, alone in the app's window, and in a
//! window of its own.
use super::{
    CallAct, CallModel, Caller, Screen, Watched,
    call_view::{Notice, Spot, mic_button, takes_focus, tell_over},
};
use crate::{
    icons::{self, Icon},
    placement::Placement,
    screen_tools::{Act, Fits, Home, Look, Tools, pressed},
    theme::Palette,
    ui::{Kind, PictureBar, Reach, context_menu, focus_ring, keyed, plain, spinner, strong, text},
    volume::Sound,
};
use egui::{Align, Color32, Id, Layout, Rect, Sense, Ui, UiBuilder, WidgetInfo, WidgetType, vec2};

/// The same on the stage and on the full display, so the focus stays with it.
pub(super) fn id(who: &str) -> Id {
    Id::new(("call screen", who))
}

/// Fills `rect` with the screen of `who`. Give it the `call` where the bar
/// below the stage is out of sight.
pub(super) fn show(
    ui: &mut Ui,
    pal: &Palette,
    rect: Rect,
    (name, who, screen): (&str, &Caller, &Watched),
    call: Option<&CallModel>,
) -> Option<CallAct> {
    let response = ui.interact(rect, id(&who.id), Sense::click());
    let state = status(screen).map(|(words, _)| words);
    let title = match state {
        Some(state) => format!("Screen of {name}, {state}"),
        None => format!("Screen of {name}"),
    };
    response.widget_info(|| WidgetInfo::labeled(WidgetType::Image, true, title.as_str()));
    takes_focus(ui, &who.id, Spot::Screen, &response);
    picture(ui, pal, rect, screen);
    let fill = response.double_clicked() || pressed(ui, &response);
    let mut act = fill.then(|| CallAct::FullScreen(who.id.clone()));
    let reach = match screen.placement {
        Placement::Stage => Reach::Picture,
        _ => Reach::Window,
    };
    let tools = tools(name, screen);
    let does = |act| does(who, screen, act);
    let (_, chosen) = PictureBar::new(&response, reach).show(
        ui,
        |ui| {
            ui.add(plain(strong(name, 13.5, Color32::WHITE)));
            if let Some((words, color)) = status(screen) {
                ui.add(plain(text(words, 12.5, color(pal))));
            }
        },
        |ui| {
            let mic = call.and_then(|call| mic_button(ui, pal, call, 32.0, Kind::Over));
            // A drag or an open menu does not carry over to another stream.
            let fits = match rect.width() {
                width if width < 192.0 => Fits::Tiny,
                width if width < 240.0 => Fits::Compact,
                width => Fits::over(width),
            };
            let look = (Look::Over, fits);
            let chosen = keyed(ui, screen.stream, |ui| tools.show(ui, pal, look, |_| {}));
            chosen.map(does).or(mic)
        },
    );
    act = chosen.or(act);
    context_menu(ui, pal, &response, |ui| {
        act = tools.menu(ui, pal).map(does).or(act.take());
    });
    if reach == Reach::Picture {
        // Inside the edge, because there may be nothing outside of it. With the window to itself
        // it needs no ring: the keyboard cannot be anywhere else.
        focus_ring(ui, rect.shrink(4.0), 4.0, &response);
    }
    act
}

/// All of a window that belongs to one screen.
pub(super) fn window(
    ui: &mut Ui,
    pal: &Palette,
    name: &str,
    who: &Caller,
    news: &[Notice],
) -> Option<CallAct> {
    let Screen::Watched(screen) = &who.screen else {
        return None;
    };
    let Placement::Window(window) = screen.placement else {
        return None;
    };
    let area = ui.max_rect();
    let act = show(ui, pal, area, (name, who, screen), None);
    let act = tell_over(ui, pal, news, area).or(act);
    let key = window.full_screen_key(ui);
    act.or_else(|| key.then(|| CallAct::FullScreen(who.id.clone())))
}

type Color = fn(&Palette) -> Color32;

/// What is not as it should be with the picture, in a few words.
fn status(screen: &Watched) -> Option<(&'static str, Color)> {
    if screen.paused {
        Some(("Paused", |pal| pal.amber))
    } else if screen.restarting {
        Some(("Reconnecting the picture…", |pal| pal.amber))
    } else {
        screen.reduced.map(|why| (why, (|pal| pal.amber) as Color))
    }
}

/// The picture at the largest size that fits, or why there is none.
fn picture(ui: &mut Ui, pal: &Palette, rect: Rect, screen: &Watched) {
    ui.painter().rect_filled(rect, 0, Color32::BLACK);
    match &screen.picture {
        Some(texture) => {
            let size = texture.size_vec2();
            let scale = (rect.width() / size.x).min(rect.height() / size.y);
            let place = Rect::from_center_size(rect.center(), size * scale);
            egui::Image::new(texture).paint_at(ui, place);
            if screen.restarting {
                // The last picture stands still behind it.
                ui.painter()
                    .rect_filled(rect, 0, Color32::from_black_alpha(140));
                message(ui, pal, rect, None, "Reconnecting the picture…");
            }
        }
        None if screen.paused => message(ui, pal, rect, Some(Icon::Pause), "Screen paused"),
        None => message(ui, pal, rect, None, "Waiting for the picture…"),
    }
}

/// Words in the middle of a picture, below an icon or a sign that it goes on.
fn message(ui: &mut Ui, pal: &Palette, rect: Rect, icon: Option<Icon>, words: &str) {
    let inside = Rect::from_center_size(rect.center(), vec2(rect.width() - 16.0, 56.0));
    let builder = UiBuilder::new()
        .max_rect(inside)
        .layout(Layout::top_down(Align::Center));
    ui.scope_builder(builder, |ui| {
        ui.spacing_mut().item_spacing.y = 8.0;
        match icon {
            Some(icon) => {
                icons::show(ui, icon, 24.0, pal.text_muted);
            }
            None => spinner(ui, pal, 24.0),
        }
        ui.add(plain(text(words, 13.5, pal.text)).truncate());
    });
}

/// What a call offers over a screen.
pub(super) fn tools<'a>(name: &'a str, screen: &Watched) -> Tools<'a> {
    Tools {
        name,
        picture: true,
        placement: screen.placement,
        sound: screen.sound,
        saving: screen.saving,
        reduced: screen.reduced.is_some(),
        readout: screen.readout(),
        home: Home::Call,
        stop: (Icon::Close, "Stop watching"),
    }
}

/// What the call has to do for it.
pub(super) fn does(who: &Caller, screen: &Watched, act: Act) -> CallAct {
    let id = who.id.clone();
    match act {
        Act::FullScreen => CallAct::FullScreen(id),
        Act::PopOut => CallAct::PopOut(id),
        Act::PictureInPicture => CallAct::PictureInPicture(id),
        Act::BringBack => CallAct::BringBack(id),
        Act::KeepOnTop => CallAct::KeepOnTop(id),
        Act::Sound(Sound::Mute) => CallAct::MuteScreen(id),
        Act::Sound(Sound::Level(percent, dragging)) => CallAct::ScreenVolume {
            id,
            percent,
            dragging,
        },
        Act::Save => CallAct::SaveBandwidth {
            id,
            save: !screen.saving,
        },
        Act::Stop => CallAct::StopWatching(id),
    }
}

#[cfg(test)]
mod tests {
    use super::super::model::testing::{person, watched};
    use super::*;
    use crate::ui::testing::Bench;
    use egui::{Key, Modifiers, PointerButton, Vec2, accesskit::Role, pos2};

    type Shown = (Caller, Vec<CallAct>);

    const LARGE: Vec2 = vec2(1056.0, 594.0);
    const NARROW: Vec2 = vec2(300.0, 169.0);
    const PICTURE: &str = "Screen of Dan";

    /// Dan's screen over all of a window, and what was chosen there.
    fn bench(size: Vec2, screen: Watched) -> Bench<Shown> {
        let dan = person("dan", Screen::Watched(screen));
        Bench::sized(size, (dan, vec![]), |ui, (dan, acts)| {
            let Screen::Watched(screen) = &dan.screen else {
                return;
            };
            let act = match screen.placement {
                Placement::Window(_) => window(ui, &Palette::clarity(), "Dan", dan, &[]),
                _ => {
                    let view = ("Dan", &*dan, screen);
                    show(ui, &Palette::clarity(), ui.max_rect(), view, None)
                }
            };
            acts.extend(act);
        })
    }

    fn on_stage(size: Vec2) -> Bench<Shown> {
        bench(size, watched(Placement::Stage))
    }

    fn dan() -> String {
        "PA_dan".into()
    }

    #[test]
    fn a_double_click_or_enter_fills_the_display_and_space_does_nothing() {
        let mut bench = on_stage(LARGE);
        let middle = pos2(500.0, 200.0);
        bench.click_at(middle);
        bench.wait(1.0);
        assert_eq!(bench.state.1, [], "one click is not enough");
        bench.click_at(middle);
        bench.click_at(middle);
        assert_eq!(bench.state.1, [CallAct::FullScreen(dan())]);
        bench.focus(PICTURE);
        for key in [Key::Space, Key::K] {
            bench.key(key);
        }
        assert_eq!(bench.state.1.len(), 1, "nobody can pause it for Dan");
        bench.key(Key::Enter);
        assert_eq!(bench.state.1.len(), 2);
    }

    #[test]
    fn what_can_be_done_with_a_picture_is_over_it_and_in_its_menu() {
        type Open = fn(&mut Bench<Shown>);
        let opens: [Open; 2] = [
            |bench| bench.press_at(pos2(500.0, 200.0), PointerButton::Secondary),
            |bench| {
                bench.focus(PICTURE);
                bench.keys(Modifiers::SHIFT, Key::F10);
            },
        ];
        let saving = CallAct::SaveBandwidth {
            id: dan(),
            save: true,
        };
        let both = [
            ("Full screen", CallAct::FullScreen(dan())),
            ("Open in a window", CallAct::PopOut(dan())),
            ("Picture in picture", CallAct::PictureInPicture(dan())),
            ("Mute this screen", CallAct::MuteScreen(dan())),
            ("Stop watching", CallAct::StopWatching(dan())),
        ];
        for open in opens {
            for (label, act) in both.iter().chain([&("Save bandwidth", saving.clone())]) {
                let mut bench = on_stage(LARGE);
                bench.step(vec![]);
                open(&mut bench);
                let role = match *label {
                    "Mute this screen" | "Save bandwidth" => Role::MenuItemCheckBox,
                    _ => Role::MenuItem,
                };
                bench.click_at(bench.get_as(role, label).rect.center());
                assert_eq!(bench.state.1, std::slice::from_ref(act), "{label}");
            }
        }
        for (label, act) in both {
            let mut bench = on_stage(LARGE);
            bench.click(label);
            assert_eq!(bench.state.1, [act], "{label}");
        }
        let mut bench = on_stage(LARGE);
        bench.click("Picture quality");
        bench.click("Save bandwidth");
        assert_eq!(bench.state.1, [saving]);
    }

    #[test]
    fn controls_over_a_picture_stay_inside_it_and_apart_at_any_size() {
        for width in [
            200.0, 240.0, 300.0, 359.0, 360.0, 500.0, 639.0, 640.0, 1600.0,
        ] {
            for placement in [Placement::Stage, Placement::Full, Placement::own_window()] {
                if matches!(placement, Placement::Window(_)) && width < 400.0 {
                    // No window is that small.
                    continue;
                }
                let size = vec2(width, (width * 9.0 / 16.0).max(120.0));
                let mut bench = bench(size, watched(placement));
                bench.point_at(pos2(40.0, 40.0));
                let picture = Rect::from_min_size(egui::Pos2::ZERO, size);
                let buttons: Vec<_> = bench
                    .seen()
                    .filter(|seen| seen.control && seen.name != PICTURE)
                    .map(|seen| (seen.name.clone(), seen.rect))
                    .collect();
                assert!(buttons.len() >= 4, "{buttons:?}");
                for (i, (name, rect)) in buttons.iter().enumerate() {
                    assert!(picture.contains_rect(*rect), "{name} at {width}");
                    for (other, place) in &buttons[..i] {
                        let apart = !rect.shrink(0.5).intersects(*place);
                        assert!(apart, "{name} and {other} at {width}");
                    }
                }
                let name = bench.text("Dan");
                let first = buttons[0].1.left();
                assert!(name.right() < first, "the name at {width}");
            }
        }
    }

    #[test]
    fn picture_in_picture_is_one_click_even_on_a_small_tile_and_can_shrink_further() {
        for width in [136., 190., 200., 240., 320., 640.] {
            let mut bench = on_stage(vec2(width, 144.0));
            bench.point_at(pos2(40.0, 40.0));
            let pip = bench.get("Picture in picture").rect;
            assert!(pip.left() >= 0.0 && pip.right() <= width, "{pip:?}");
            bench.click("Picture in picture");
            assert_eq!(bench.state.1, [CallAct::PictureInPicture(dan())]);
        }
        let pip = Placement::Stage.after(crate::placement::Move::PictureInPicture {
            ratio: 16. / 9.,
            corner: egui::Align2::RIGHT_BOTTOM,
        });
        let mut compact = bench(NARROW, watched(pip));
        compact.click("Bring back to the call");
        assert_eq!(compact.state.1, [CallAct::BringBack(dan())]);
    }

    #[test]
    fn a_narrow_picture_keeps_the_rest_behind_more() {
        let mut bench = on_stage(NARROW);
        for shown in [
            "Volume",
            "More",
            "Full screen",
            "Picture in picture",
            "Stop watching",
        ] {
            assert!(bench.has(shown), "{shown}");
        }
        assert!(!bench.has("Picture quality") && !bench.has("Open in a window"));
        bench.click("Volume");
        assert!(bench.has("Volume of Dan's screen"));
        bench.key(Key::Escape);
        bench.click("More");
        assert!(bench.has("Save bandwidth"));
        bench.click("Open in a window");
        assert_eq!(bench.state.1, [CallAct::PopOut(dan())]);
    }

    #[test]
    fn a_window_of_its_own_can_stay_on_top_fill_the_display_and_come_back() {
        let mut bench = bench(vec2(960.0, 540.0), watched(Placement::own_window()));
        assert!(!bench.has("Stop watching"), "closing it brings it back");
        bench.click("Keep on top");
        bench.click("Bring back to the call");
        bench.key(Key::F11);
        bench.key(Key::Escape);
        let expected = [
            CallAct::KeepOnTop(dan()),
            CallAct::BringBack(dan()),
            CallAct::FullScreen(dan()),
        ];
        assert_eq!(bench.state.1, expected, "Esc has nothing to leave");
        let Screen::Watched(screen) = &mut bench.state.0.screen else {
            unreachable!()
        };
        let Placement::Window(window) = &mut screen.placement else {
            unreachable!()
        };
        window.full = true;
        bench.key(Key::Escape);
        assert_eq!(bench.state.1.last(), Some(&CallAct::FullScreen(dan())));
        assert_eq!(bench.state.1.len(), 4);
        assert!(bench.has("Leave full screen"));
    }

    #[test]
    fn only_a_picture_with_something_around_it_needs_a_ring() {
        for (placement, needs) in [
            (Placement::Stage, true),
            (Placement::Full, false),
            (Placement::own_window(), false),
        ] {
            let mut bench = bench(LARGE, watched(placement));
            bench.focus(PICTURE);
            assert_eq!(bench.ring().is_some(), needs, "{placement:?}");
            bench.focus("Picture quality");
            assert!(bench.ring().is_some(), "its controls always need one");
        }
    }

    #[test]
    fn a_picture_that_is_not_as_it_should_be_says_why() {
        type Change = fn(&mut Watched);
        let changes: [(Change, &str, &str); 3] = [
            (|it| it.paused = true, "Paused", "Screen paused"),
            (
                |it| it.restarting = true,
                "Reconnecting the picture…",
                "Waiting for the picture…",
            ),
            (
                |it| it.reduced = Some("Reduced to protect voice"),
                "Reduced to protect voice",
                "Waiting for the picture…",
            ),
        ];
        for (change, state, instead) in changes {
            let mut screen = watched(Placement::Stage);
            change(&mut screen);
            let bench = bench(LARGE, screen);
            assert!(bench.has(&format!("{PICTURE}, {state}")));
            assert!(bench.has(state));
            assert!(bench.has(instead), "in the middle");
        }
        assert!(on_stage(LARGE).has("Waiting for the picture…"));
    }

    #[test]
    fn a_screen_without_sound_has_no_volume() {
        for size in [LARGE, NARROW] {
            let mut silent = watched(Placement::Stage);
            silent.sound = None;
            let mut bench = bench(size, silent);
            let volume = |bench: &Bench<Shown>| {
                let mut names = bench.names().into_iter();
                names.any(|name| name.contains("Volume") || name.contains("Mute"))
            };
            assert!(!volume(&bench));
            bench.press_at(pos2(100.0, 40.0), PointerButton::Secondary);
            assert!(bench.has("Save bandwidth"));
            assert!(!volume(&bench), "in the menu neither");
        }
    }
}
