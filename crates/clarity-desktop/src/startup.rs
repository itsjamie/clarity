//! Whether Clarity starts when somebody signs in to Windows. Windows owns the
//! setting, including any override in Task Manager.
use std::sync::mpsc::{self, Receiver, TryRecvError};
use windows::ApplicationModel::StartupTask;
pub use windows::ApplicationModel::StartupTaskState as Status;

use crate::{
    theme::Palette,
    ui::{Button, SettingsRow, settings_switch, spinner},
};

/// What Windows said last.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Answer {
    /// It knows no such setting. Only the installed Clarity has one.
    Missing,
    Is(Status),
}

impl Answer {
    fn chosen(on: bool) -> Self {
        Self::Is(if on {
            Status::Enabled
        } else {
            Status::Disabled
        })
    }
}

/// ```text
/// Stale  --the page shows it--> Asking, to read it
/// Known  --the switch-->        Asking, to change it
/// Asking --the switch-->        Asking, and the change comes after the answer
/// Asking --the answer-->        Known, or Asking for the change that waits
/// Known  --the page opens again, or the window gets the focus--> Stale
/// ```
///
/// Every request has a reply channel of its own, so a late answer to an
/// earlier one can't be mistaken for this one. Only one runs at a time, so the
/// last choice is the one that stays. No terminal state.
#[derive(Debug)]
pub enum Startup {
    /// To be read, with what it was before.
    Stale(Option<Answer>),
    Asking {
        /// What the switch says meanwhile.
        shown: Option<Answer>,
        /// Chosen since then.
        then: Option<bool>,
        reply: Receiver<Answer>,
    },
    Known(Answer),
}

fn update(enable: Option<bool>) -> windows::core::Result<Status> {
    let task = StartupTask::GetAsync(windows::core::h!("ClarityStartup"))?.join()?;
    match enable {
        Some(true) => return task.RequestEnableAsync()?.join(),
        Some(false) => task.Disable()?,
        None => {}
    }
    task.State()
}

/// Asks on a thread, because Windows may take its time or ask the user.
fn ask(ctx: &egui::Context, enable: Option<bool>) -> Receiver<Answer> {
    let (send, reply) = mpsc::channel();
    let ctx = ctx.clone();
    // Without the thread the channel closes, which counts as no answer.
    let _ = std::thread::Builder::new()
        .name("clarity-startup".into())
        .spawn(move || {
            let _ = send.send(update(enable).map_or(Answer::Missing, Answer::Is));
            ctx.request_repaint();
        });
    reply
}

impl Startup {
    /// It may have changed outside of Clarity.
    pub fn reopen(&mut self) {
        if let Self::Known(answer) = *self {
            *self = Self::Stale(Some(answer));
        }
    }

    fn shown(&self) -> Option<Answer> {
        match *self {
            Self::Stale(shown) | Self::Asking { shown, .. } => shown,
            Self::Known(answer) => Some(answer),
        }
    }

    /// The user used the switch.
    fn choose(&mut self, on: bool, ask: impl FnOnce(Option<bool>) -> Receiver<Answer>) {
        match self {
            Self::Asking { shown, then, .. } => {
                *shown = Some(Answer::chosen(on));
                *then = Some(on);
            }
            _ => self.request(Some(on), ask),
        }
    }

    fn request(
        &mut self,
        enable: Option<bool>,
        ask: impl FnOnce(Option<bool>) -> Receiver<Answer>,
    ) {
        *self = Self::Asking {
            shown: enable.map(Answer::chosen).or(self.shown()),
            then: None,
            reply: ask(enable),
        };
    }

    /// Takes the answer that arrived, and asks what is to be asked next.
    fn advance(&mut self, ask: impl FnOnce(Option<bool>) -> Receiver<Answer>) {
        let next = match self {
            Self::Stale(_) => None,
            Self::Known(_) => return,
            Self::Asking { then, reply, .. } => {
                let answer = match reply.try_recv() {
                    Ok(answer) => answer,
                    Err(TryRecvError::Empty) => return,
                    Err(TryRecvError::Disconnected) => Answer::Missing,
                };
                match then.take() {
                    // Windows decides about it, so a switch that is refused goes back.
                    Some(on) if answer != Answer::Missing => Some(on),
                    _ => {
                        *self = Self::Known(answer);
                        return;
                    }
                }
            }
        };
        self.request(next, ask);
    }

    /// The row under Startup and window.
    pub fn row(&mut self, ui: &mut egui::Ui, pal: &Palette) {
        const TITLE: &str = "Start when I sign in";
        let back = |event: &egui::Event| matches!(event, egui::Event::WindowFocused(true));
        if ui.input(|input| input.events.iter().any(back)) {
            self.reopen();
        }
        let ctx = ui.ctx().clone();
        self.advance(|enable| ask(&ctx, enable));
        let why = match self.shown() {
            None => {
                return SettingsRow::new(TITLE)
                    .sub(IN_TRAY)
                    .show(ui, pal, |ui| spinner(ui, pal, 16.0));
            }
            Some(Answer::Is(status @ (Status::Enabled | Status::Disabled))) => {
                let on = status == Status::Enabled;
                if let Some(on) = settings_switch(ui, pal, TITLE, IN_TRAY, on) {
                    self.choose(on, |enable| ask(&ctx, enable));
                }
                return;
            }
            Some(Answer::Is(Status::DisabledByUser)) => {
                let sub = "Turned off in Windows. Turn Clarity Share on there, under Startup apps.";
                let open = SettingsRow::new(TITLE).sub(sub).show(ui, pal, |ui| {
                    Button::neutral("Open Startup apps").show(ui, pal).clicked()
                });
                if open {
                    open_startup_apps();
                }
                return;
            }
            Some(Answer::Is(Status::EnabledByPolicy)) => {
                "Your organization starts Clarity Share when you sign in."
            }
            Some(Answer::Is(_)) => "Your organization turned this off.",
            Some(Answer::Missing) => "This needs the installed version of Clarity Share.",
        };
        SettingsRow::new(TITLE).sub(why).show(ui, pal, |_| {});
    }

    /// For a scene: Windows said this, or never answers.
    #[cfg(any(test, debug_assertions))]
    pub fn demo(status: Option<Status>) -> Self {
        if let Some(status) = status {
            return Self::Known(Answer::Is(status));
        }
        let (send, reply) = mpsc::channel();
        std::mem::forget(send);
        Self::Asking {
            shown: None,
            then: None,
            reply,
        }
    }
}

const IN_TRAY: &str = "Clarity Share starts in the system tray, without a window.";

/// The page of Windows that lists what starts with it.
fn open_startup_apps() {
    let _ = std::process::Command::new("explorer.exe")
        .arg("ms-settings:startupapps")
        .spawn();
}

#[cfg(test)]
mod tests {
    use super::*;

    const ON: Answer = Answer::Is(Status::Enabled);
    const OFF: Answer = Answer::Is(Status::Disabled);

    /// Windows, answered by hand. Holds what it was asked and where the answer goes.
    #[derive(Default)]
    struct Desk(Vec<(Option<bool>, mpsc::Sender<Answer>)>);

    impl Desk {
        fn ask(&mut self, enable: Option<bool>) -> Receiver<Answer> {
            let (send, reply) = mpsc::channel();
            self.0.push((enable, send));
            reply
        }

        fn asked(&self) -> Vec<Option<bool>> {
            self.0.iter().map(|(enable, _)| *enable).collect()
        }

        fn answer(&self, answer: Answer) {
            self.0.last().expect("asked").1.send(answer).unwrap();
        }
    }

    #[test]
    fn startup_only_changes_on_a_reply_from_the_current_request() {
        let mut desk = Desk::default();
        let mut startup = Startup::Stale(None);
        startup.advance(|enable| desk.ask(enable));
        startup.advance(|enable| desk.ask(enable));
        assert_eq!(desk.asked(), [None], "it is read once");
        assert_eq!(startup.shown(), None);
        desk.answer(Answer::Is(Status::DisabledByUser));
        startup.advance(|enable| desk.ask(enable));
        assert!(matches!(
            startup,
            Startup::Known(Answer::Is(Status::DisabledByUser))
        ));
        // Without the thread there is no answer.
        startup.reopen();
        startup.advance(|enable| desk.ask(enable));
        desk.0.clear();
        startup.advance(|enable| desk.ask(enable));
        assert!(matches!(startup, Startup::Known(Answer::Missing)));
    }

    #[test]
    fn a_switch_shows_the_choice_until_windows_has_decided() {
        let mut desk = Desk::default();
        let mut startup = Startup::Known(OFF);
        startup.choose(true, |enable| desk.ask(enable));
        assert_eq!(startup.shown(), Some(ON));
        assert_eq!(desk.asked(), [Some(true)]);
        // Task Manager said no before, and that counts more.
        desk.answer(Answer::Is(Status::DisabledByUser));
        startup.advance(|enable| desk.ask(enable));
        assert_eq!(startup.shown(), Some(Answer::Is(Status::DisabledByUser)));
    }

    #[test]
    fn the_last_choice_wins_when_windows_is_slow() {
        let mut desk = Desk::default();
        let mut startup = Startup::Known(OFF);
        for on in [true, false, true, false] {
            startup.choose(on, |enable| desk.ask(enable));
            assert_eq!(startup.shown(), Some(Answer::chosen(on)));
        }
        assert_eq!(desk.asked(), [Some(true)], "one at a time");
        desk.answer(ON);
        startup.advance(|enable| desk.ask(enable));
        assert_eq!(startup.shown(), Some(OFF), "it does not jump back");
        assert_eq!(desk.asked(), [Some(true), Some(false)]);
        desk.answer(OFF);
        startup.advance(|enable| desk.ask(enable));
        assert!(matches!(startup, Startup::Known(OFF)));
    }

    #[test]
    fn a_page_that_opens_again_reads_it_again_and_shows_the_last_answer_meanwhile() {
        let mut desk = Desk::default();
        let mut startup = Startup::Known(ON);
        startup.reopen();
        assert_eq!(startup.shown(), Some(ON));
        startup.advance(|enable| desk.ask(enable));
        assert_eq!(startup.shown(), Some(ON));
        startup.reopen();
        assert_eq!(desk.asked(), [None], "one read is enough");
        desk.answer(OFF);
        startup.advance(|enable| desk.ask(enable));
        assert_eq!(startup.shown(), Some(OFF));
    }
}
