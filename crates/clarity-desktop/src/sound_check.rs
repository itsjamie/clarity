//! Listens on this computer to the sound that a new room would share, before
//! anybody is there.
use crate::presenter::AudioScope;
use crate::theme::Palette;
use crate::ui::{Button, Size, Tone, heard, note};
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
        reply: mpsc::Receiver<Reading>,
    },
    Reading(Reading),
}

/// What a check found.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reading {
    /// How loud the loudest moment was, in decibels. Zero is the limit.
    Heard(i16),
    /// Viewers would hear nothing. Says what to do about it.
    Nothing(&'static str),
}

pub const NOTHING_PLAYS: Reading =
    Reading::Nothing("Nothing is playing. Start something and test again.");
const NOTHING_ARRIVED: Reading =
    Reading::Nothing("No sound arrived. Play something and test again.");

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
            *self = Self::Reading(NOTHING_ARRIVED);
        }
    }

    fn poll(&mut self) {
        if let Self::Measuring { reply, .. } = self {
            *self = match reply.try_recv() {
                Ok(result) => Self::Reading(result),
                Err(mpsc::TryRecvError::Disconnected) => Self::Reading(NOTHING_ARRIVED),
                Err(mpsc::TryRecvError::Empty) => return,
            };
        }
    }

    /// The control that picks the sound, with the button for a check beside it.
    /// `select` draws it as wide as it is told.
    pub fn beside<R>(
        &mut self,
        ui: &mut egui::Ui,
        pal: &Palette,
        scope: &AudioScope,
        select: impl FnOnce(&mut egui::Ui, f32) -> R,
    ) -> R {
        const GAP: f32 = 8.0;
        let test = Button::neutral("Test")
            .about("the sound")
            .size(Size::Large)
            .busy(matches!(self, Self::Measuring { .. }))
            .enabled(!scope.silent());
        let row = ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = GAP;
            let picked = select(ui, ui.available_width() - test.natural(ui) - GAP);
            if test.show(ui, pal).clicked() {
                self.start(scope.clone(), ui.ctx().clone());
            }
            picked
        });
        row.inner
    }

    /// The line below it: who hears this, or what the check found.
    pub fn line(&mut self, ui: &mut egui::Ui, pal: &Palette, scope: &AudioScope) {
        self.poll();
        let loud;
        let (tone, words) = match self {
            _ if *scope == AudioScope::Unsupported => (Tone::Info, AudioScope::NO_SINGLE_APPS),
            _ if scope.silent() => (Tone::Info, "Viewers only see your screen."),
            Self::Idle => (Tone::Info, "Viewers hear it while you share."),
            Self::Measuring { .. } => (Tone::Info, "Listening for two seconds…"),
            Self::Reading(Reading::Heard(level)) => {
                loud = format!("Viewers can hear this. The loudest moment was {level} dB.");
                (Tone::Info, loud.as_str())
            }
            Self::Reading(Reading::Nothing(why)) => (Tone::Warning, *why),
        };
        let line = note(ui, pal, tone, words);
        if !matches!(self, Self::Idle) {
            heard(&line);
        }
    }
}

fn measure(scope: AudioScope, cancelled: impl Fn() -> bool) -> Reading {
    use clarity_client::audio_apps::DefaultAudioDecision;
    let (mut audio, filter) = scope.capture();
    if let Some(filter) = filter {
        let DefaultAudioDecision::Share(apps) = filter.inspect() else {
            return NOTHING_PLAYS;
        };
        audio = clarity_client::AudioCapture::Streams {
            targets: apps.iter().map(|a| a.serial.to_string()).collect(),
        };
    }
    match clarity_client::check_audio_inputs(audio, cancelled) {
        Ok(level) if level > -60 => Reading::Heard(level),
        Ok(_) => NOTHING_PLAYS,
        Err(_) => NOTHING_ARRIVED,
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
    send.send(Reading::Heard(-23)).unwrap();
    test.poll();
    assert!(matches!(test, SoundCheck::Reading(Reading::Heard(-23))));
    assert!(weak.upgrade().is_none());
    assert!(send.send(NOTHING_PLAYS).is_err());
}
