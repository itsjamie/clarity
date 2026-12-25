//! Interactive Windows-only variant of the disposable voice lab. Drive the
//! desktop picker with egui input, restricting clicks to the lab's own apps.
#[cfg(not(windows))]
fn main() {
    panic!("the picker fixture requires Windows");
}

#[cfg(windows)]
#[path = "../../clarity-client/examples/support/voice_lab.rs"]
mod voice_lab;

/// What the app draws its picker with.
#[cfg(windows)]
#[path = "../src"]
#[allow(dead_code, unused_imports)]
mod desktop {
    pub mod color_emoji;
    pub mod gifs;
    pub mod icons;
    pub mod message_parts;
    pub mod share_check;
    pub mod share_picker;
    pub mod share_sound;
    pub mod theme;
    pub mod ui;
}
#[cfg(windows)]
use desktop::{
    color_emoji, gifs, icons, message_parts, share_check, share_picker, share_sound, theme, ui,
};

/// The peers of the lab share real windows, which are their own.
#[cfg(windows)]
fn trial() -> bool {
    false
}

#[cfg(windows)]
#[tokio::main]
async fn main() {
    voice_lab::run(picker::pick).await;
}

/// Inside the picker itself, because only the lab's own apps may be clicked.
#[cfg(windows)]
#[allow(dead_code)]
mod picker {
    include!("../src/group_share.rs");
    use crate::share_picker::What;
    use clarity_client::{CaptureTarget, audio_apps::playing_applications};
    use std::time::Duration;
    use tokio::runtime::Handle;
    use windows_sys::Win32::UI::WindowsAndMessaging::GetWindowThreadProcessId;

    /// The picker without the rest of the app.
    struct Window {
        ctx: egui::Context,
        pal: Palette,
        controls: Controls,
        recent: Recent,
    }

    /// The text to click. What a select offers lies above its window, and the
    /// name of a window stands above the select.
    enum Match {
        First,
        Last,
    }

    impl Window {
        fn open() -> Self {
            let ctx = egui::Context::default();
            crate::theme::install_fonts(&ctx);
            egui_extras::install_image_loaders(&ctx);
            let mut controls = Controls::default();
            controls.choose();
            Self {
                ctx,
                pal: Palette::clarity(),
                controls,
                recent: Recent::default(),
            }
        }

        fn frame(&mut self, events: Vec<egui::Event>) -> (egui::FullOutput, Option<VoiceCommand>) {
            let mut command = None;
            let mut output = self.ctx.run_ui(
                egui::RawInput {
                    events,
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(1600., 900.),
                    )),
                    ..Default::default()
                },
                |ui| {
                    let ctx = ui.ctx().clone();
                    let runtime = Handle::current();
                    let helper = Some((&runtime, &ctx));
                    if let Some(next) = self.controls.drive(&ctx, helper) {
                        command = Some(next);
                    }
                    let recent = &mut self.recent;
                    let usual = CaptureProfile::default();
                    self.controls.sheet(&ctx, &self.pal, helper, usual, recent);
                },
            );
            output.textures_delta.clear();
            (output, command)
        }

        fn click(&mut self, label: &str, which: Match) -> Option<VoiceCommand> {
            // Layout can settle on a second pass after a scroll area opens.
            self.frame(vec![]);
            let shapes = self.frame(vec![]).0.shapes;
            let mut found = shapes.into_iter().filter_map(|shape| {
                if let egui::epaint::Shape::Text(text) = shape.shape
                    && text.galley.text().contains(label)
                {
                    let center = text.pos + text.galley.size() / 2.;
                    return shape.clip_rect.contains(center).then_some(center);
                }
                None
            });
            let pos = match which {
                Match::First => found.next(),
                Match::Last => found.next_back(),
            }
            .expect("fixture button missing");
            for pressed in [true, false] {
                let (_, command) = self.frame(vec![
                    egui::Event::PointerMoved(pos),
                    egui::Event::PointerButton {
                        pos,
                        button: egui::PointerButton::Primary,
                        pressed,
                        modifiers: Default::default(),
                    },
                ]);
                if command.is_some() {
                    return command;
                }
            }
            None
        }
    }

    pub(super) async fn pick() -> VoiceCommand {
        let tag = std::env::var("CLARITY_PICKER_TAG").unwrap();
        assert!(tag.len() == 16 && tag.bytes().all(|b| b.is_ascii_hexdigit()));
        let music = format!("Music{tag}");
        let excluded = format!("Clarity{tag}");
        let mut picker = Window::open();
        let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
        let wait = async || {
            assert!(tokio::time::Instant::now() < deadline, "picker timeout");
            tokio::time::sleep(Duration::from_millis(50)).await;
        };
        loop {
            let live = playing_applications().expect("playback graph");
            if [&music, &excluded]
                .into_iter()
                .all(|name| live.iter().any(|a| a.binary.as_ref() == Some(name)))
                && clarity_client::capture_sources()
                    .iter()
                    .any(|source| source.detail == music)
            {
                break;
            }
            wait().await;
        }
        // Opening the picker finds windows, and apps that play sound.
        picker.frame(vec![]);
        while matches!(picker.controls.sound.apps, Apps::Loading(_)) {
            wait().await;
            picker.frame(vec![]);
        }
        let Apps::Found(apps) = &mut picker.controls.sound.apps else {
            panic!("discovery failed")
        };
        assert!(!apps.iter().any(|a| a.binary.as_ref() == Some(&excluded)));
        apps.retain(|a| a.binary.as_ref() == Some(&music));
        assert_eq!(apps.len(), 1);
        let selected = apps[0].clone();
        assert!(picker.click("No sound", Match::First).is_none());
        assert!(picker.click(&music, Match::Last).is_none());
        assert!(picker.controls.sound.selection() == Some(&selected));
        let Phase::Picking(Picker::Listed(list), _) = &mut picker.controls.phase else {
            panic!("missing window list")
        };
        // Never select a display, another process or an arbitrary HWND.
        let left = list.keep(|what| {
            let What::Captured(source) = what else {
                return false;
            };
            let CaptureTarget::Window(window) = source.target else {
                return false;
            };
            let mut owner = 0;
            // SAFETY: the API checks the enumerated HWND and writes one process ID.
            unsafe {
                GetWindowThreadProcessId(window as _, &mut owner);
            }
            source.detail == music && u64::from(owner) == selected.serial
        });
        assert_eq!(left, 1, "expected the music fixture window");
        assert!(picker.click(&music, Match::First).is_none(), "only chosen");
        let mut submitted = picker.click("Start sharing", Match::First);
        while submitted.is_none() {
            wait().await;
            submitted = picker.frame(vec![]).1;
        }
        let command = submitted.unwrap();
        assert_eq!(picker.controls.state(), Share::Starting);
        assert!(
            matches!(&command, VoiceCommand::Share { audio: ShareAudio::Application(app), .. } if app == &selected)
        );
        command
    }
}
