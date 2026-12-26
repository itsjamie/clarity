use super::PresenterLink;
use crate::state::{AppState, Mode, Screen, Session};
use crate::theme::Palette;
use egui::{Event, Key, Rect, Shape, vec2};

#[test]
#[ignore = "runs with a disposable desktop profile"]
fn join_accepts_paste_on_open_and_busy_returns_to_host() {
    use crate::state::Overlay;
    if crate::groups::alert_fixture::run_in_disposable_profile() {
        return;
    }
    let ctx = egui::Context::default();
    crate::theme::install_fonts(&ctx);
    let mut state = AppState::new(clarity_identity::Store::open().unwrap());
    state.mode = Mode::Main {
        screen: Screen::Groups,
    };
    let mut groups = crate::groups::Groups::default();
    let pal = Palette::clarity();
    let mut draw = |state: &mut AppState, events| {
        let mut output = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Default::default(), vec2(1040., 680.))),
                events,
                ..Default::default()
            },
            |_| match state.overlay {
                Overlay::Join { .. } => crate::dialogs::join_modal(&ctx, &pal, state, &mut groups),
                Overlay::Busy(_) => crate::dialogs::busy_modal(&ctx, &pal, state),
                _ => {}
            },
        );
        output.textures_delta.clear();
    };
    // Enter counts once until it is let go.
    let enter = || {
        let key = |pressed| Event::Key {
            key: Key::Enter,
            physical_key: None,
            pressed,
            repeat: false,
            modifiers: Default::default(),
        };
        vec![key(true), key(false)]
    };
    state.open_join();
    draw(&mut state, vec![]);
    draw(&mut state, vec![Event::Paste("bad link".into())]);
    draw(&mut state, enter());
    assert!(matches!(&state.overlay,Overlay::Join{draft,wrong:true} if draft=="bad link"));
    state.escape();
    draw(&mut state, vec![]);
    let runtime = tokio::runtime::Runtime::new().unwrap();
    let (link, mut commands) =
        PresenterLink::channels(runtime.handle(), &ctx, state.store.settings.capture_profile);
    state.set_session(Session::Hosting {
        link,
        view: crate::room::demo::presenter_view("live"),
    });
    state.set_overlay(Overlay::Busy(crate::state::Attempt::Join));
    draw(&mut state, vec![]);
    draw(&mut state, vec![]);
    draw(&mut state, enter());
    assert!(matches!(
        state.mode,
        Mode::Main {
            screen: Screen::Room
        }
    ));
    assert!(matches!(state.overlay, Overlay::None));
    assert!(commands.try_recv().is_err());
}

#[test]
#[ignore = "runs with a disposable desktop profile"]
fn welcome_keeps_guest_and_continue_visible_and_names_the_server_it_came_with() {
    if crate::groups::alert_fixture::run_in_disposable_profile() {
        return;
    }
    for preset in [false, true] {
        let ctx = egui::Context::default();
        crate::theme::install_fonts(&ctx);
        let mut state = AppState::new(clarity_identity::Store::open().unwrap());
        if preset {
            state.store.settings.signaling_server = "https://rooms.example".into();
            assert!(state.apply_scene("onboarding"));
        }
        let mut draw = |events| {
            let mut out = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(Default::default(), vec2(1040., 610.))),
                    events,
                    ..Default::default()
                },
                |ui| crate::onboarding::onboarding(ui, &Palette::clarity(), &mut state),
            );
            out.textures_delta.clear();
            out.shapes
                .into_iter()
                .filter_map(|s| {
                    let Shape::Text(t) = s.shape else { return None };
                    let bounds = Rect::from_min_size(t.pos, t.galley.size());
                    s.clip_rect
                        .contains_rect(bounds)
                        .then(|| (t.galley.text().to_owned(), bounds.center()))
                })
                .collect::<std::collections::HashMap<_, _>>()
        };
        draw(vec![]);
        let labels = draw(vec![]);
        assert!(labels.contains_key("Continue"));
        for start in [
            "Joining as a guest?",
            "Friends and people in your groups and rooms see this name.",
        ] {
            assert!(labels.keys().any(|text| text.starts_with(start)), "{start}");
        }
        // The field for a link is there either way, so nobody has to change a
        // server first.
        assert!(labels.contains_key("Paste it here"));
        let named = labels.keys().any(|text| text.contains("rooms.example"));
        assert_eq!(named, preset);
    }
}

#[test]
fn failed_replacement_preserves_the_active_name_until_an_applied_swap_or_stop() {
    use super::Event as Update;
    use clarity_protocol::SharingState;
    let runtime = tokio::runtime::Runtime::new().unwrap();
    let ctx = egui::Context::default();
    let (mut link, _commands) = PresenterLink::channels(
        runtime.handle(),
        &ctx,
        clarity_identity::Settings::default().capture_profile,
    );
    let mut view = crate::room::demo::presenter_view("live");
    let mut deliver = |link: &mut PresenterLink, event| {
        assert!(link.forward.send(event).is_ok());
        link.pump(&ctx, &mut view);
    };
    deliver(
        &mut link,
        Update::SourceApplied(secrecy::SecretString::from("Display 1")),
    );
    deliver(
        &mut link,
        Update::ShareFailed(crate::host::Problem::plain("Window closed")),
    );
    assert_eq!(link.source_label, "Display 1");
    deliver(
        &mut link,
        Update::SourceApplied(secrecy::SecretString::from("Editor")),
    );
    deliver(&mut link, Update::Sharing(SharingState::Live));
    deliver(&mut link, Update::Sharing(SharingState::Paused));
    assert_eq!(link.source_label, "Editor");
    deliver(&mut link, Update::Sharing(SharingState::Idle));
    assert!(link.source_label.is_empty());
}
