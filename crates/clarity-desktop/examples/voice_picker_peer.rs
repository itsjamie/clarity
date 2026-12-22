//! Interactive Windows-only variant of the disposable voice lab. Drive the
//! desktop picker with egui input, restricting clicks to the lab's own apps.
#[cfg(not(windows))]
fn main() {
    panic!("the picker fixture requires Windows");
}

#[cfg(windows)]
#[path = "../../clarity-client/examples/support/voice_lab.rs"]
mod voice_lab;

#[cfg(windows)]
#[tokio::main]
async fn main() {
    voice_lab::run(picker::pick).await;
}

#[cfg(windows)]
mod picker {
    include!("../src/group_share.rs");
    use clarity_client::{CaptureTarget, audio_apps::playing_applications};
    use std::time::Duration;
    use windows_sys::Win32::UI::WindowsAndMessaging::GetWindowThreadProcessId;

    #[derive(Default)]
    struct Picker {
        ctx: egui::Context,
        controls: Controls,
    }

    impl Picker {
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
                    if let Some(next) = self.controls.show(ui, &Handle::current(), true) {
                        command = Some(next);
                    }
                },
            );
            output.textures_delta.clear();
            (output, command)
        }

        fn click(&mut self, label: &str) -> Option<VoiceCommand> {
            // Layout can settle on a second pass after a scroll area opens.
            self.frame(vec![]);
            let pos = self
                .frame(vec![])
                .0
                .shapes
                .into_iter()
                .find_map(|shape| {
                    if let egui::epaint::Shape::Text(text) = shape.shape
                        && text.galley.text().contains(label)
                    {
                        let center = text.pos + text.galley.size() / 2.;
                        return shape.clip_rect.contains(center).then_some(center);
                    }
                    None
                })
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
        let mut picker = Picker::default();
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
        assert!(picker.click("Find app audio").is_none());
        while matches!(picker.controls.sound, Sound::Loading(_)) {
            wait().await;
            picker.frame(vec![]);
        }
        let Sound::Available(apps) = &mut picker.controls.sound else {
            panic!("discovery failed")
        };
        assert!(!apps.iter().any(|a| a.binary.as_ref() == Some(&excluded)));
        apps.retain(|a| a.binary.as_ref() == Some(&music));
        assert_eq!(apps.len(), 1);
        let selected = apps[0].clone();
        assert!(picker.click(&music).is_none());
        assert!(picker.controls.sound.selection() == Some(&selected));
        assert!(picker.click("Share screen").is_none());
        let Phase::Listed(sources) = &mut picker.controls.phase else {
            panic!("missing window list")
        };
        // Never select a display, another process or an arbitrary HWND.
        sources.retain(|source| {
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
        assert_eq!(sources.len(), 1, "expected the music fixture window");
        let mut submitted = picker.click(&music);
        while submitted.is_none() {
            wait().await;
            submitted = picker.frame(vec![]).1;
        }
        let command = submitted.unwrap();
        assert!(picker.controls.starting());
        assert!(
            matches!(&command, VoiceCommand::Share { audio: ShareAudio::Application(app), .. } if app == &selected)
        );
        command
    }
}
