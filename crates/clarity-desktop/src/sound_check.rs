use crate::presenter::AudioScope;
use std::sync::{Arc, mpsc};

/// Idle starts a local check on demand. Measuring owns the only strong
/// lifetime token. Source changes and dismissal drop it and the result
/// channel. A reply produces a Reading, which can start another check.
#[derive(Default)]
pub enum SoundCheck {
    #[default]
    Idle,
    Measuring {
        _token: Arc<()>,
        reply: mpsc::Receiver<String>,
    },
    Reading(String),
}

impl SoundCheck {
    fn start(&mut self, scope: AudioScope, ctx: egui::Context) {
        let token = Arc::new(());
        let weak = Arc::downgrade(&token);
        let (send, reply) = mpsc::channel();
        *self = Self::Measuring {
            _token: token,
            reply,
        };
        if std::thread::Builder::new()
            .name("clarity-sound-check".into())
            .spawn(move || {
                let result = measure(scope, || weak.strong_count() == 0);
                if send.send(result).is_ok() {
                    ctx.request_repaint();
                }
            })
            .is_err()
        {
            *self = Self::Reading("Could not start the audio check.".into());
        }
    }

    fn poll(&mut self) {
        if let Self::Measuring { reply, .. } = self {
            *self = match reply.try_recv() {
                Ok(result) => Self::Reading(result),
                Err(mpsc::TryRecvError::Disconnected) => {
                    Self::Reading("Audio check unavailable.".into())
                }
                Err(mpsc::TryRecvError::Empty) => return,
            };
        }
    }

    pub fn ui(&mut self, ui: &mut egui::Ui, scope: &AudioScope) {
        if matches!(scope, AudioScope::Off | AudioScope::Unsupported) {
            return;
        }
        self.poll();
        ui.horizontal_wrapped(|ui| {
            if matches!(self, Self::Measuring { .. }) {
                ui.spinner();
                ui.label("Checking inputs locally for two seconds…");
            } else if ui.small_button("Test audio locally").clicked() {
                self.start(scope.clone(), ui.ctx().clone());
            }
            if let Self::Reading(text) = self {
                ui.label(text.as_str());
            }
        });
    }
}

fn measure(scope: AudioScope, cancelled: impl Fn() -> bool) -> String {
    use clarity_client::audio_apps::DefaultAudioDecision;
    let (mut audio, filter) = scope.capture();
    if let Some(filter) = filter {
        let DefaultAudioDecision::Share(apps) = filter.inspect() else {
            return "No eligible source. Play sound and retry.".into();
        };
        audio = clarity_client::AudioCapture::Streams {
            targets: apps.iter().map(|a| a.serial.to_string()).collect(),
        };
    }
    match clarity_client::check_audio_inputs(audio, cancelled) {
        Ok(db) if db > -60 => format!("Signal detected · {db} dBFS"),
        Ok(_) => "Quiet input. Play sound and retry.".into(),
        Err(_) => "No signal. Check the source and retry.".into(),
    }
}

#[test]
fn only_the_current_check_can_display_its_reading() {
    let (send, reply) = mpsc::channel();
    let token = Arc::new(());
    let weak = Arc::downgrade(&token);
    let mut test = SoundCheck::Measuring {
        _token: token,
        reply,
    };
    test.poll();
    assert!(weak.upgrade().is_some());
    send.send("OK".into()).unwrap();
    test.poll();
    assert!(matches!(&test, SoundCheck::Reading(s) if s == "OK"));
    assert!(weak.upgrade().is_none());
    assert!(send.send("old".into()).is_err());
}
