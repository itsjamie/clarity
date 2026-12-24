//! Windows owns the setting, including any override in Task Manager.
use std::sync::mpsc::{self, Receiver, TryRecvError};
use windows::ApplicationModel::{StartupTask, StartupTaskState as Status};

/// Unknown starts a read on first display. Pending owns one reply channel
/// until completion. Ready allows a new request. Unavailable can be retried.
/// No terminal state. Discarding the channel discards any late reply.
pub enum Startup {
    Unknown,
    Pending(Receiver<Option<Status>>),
    Ready(Status),
    Unavailable,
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

impl Startup {
    fn request(&mut self, ctx: &egui::Context, enable: Option<bool>) {
        let (send, reply) = mpsc::channel();
        let ctx = ctx.clone();
        *self = Self::Pending(reply);
        if std::thread::Builder::new()
            .name("clarity-startup".into())
            .spawn(move || {
                let _ = send.send(update(enable).ok());
                ctx.request_repaint();
            })
            .is_err()
        {
            *self = Self::Unavailable;
        }
    }

    fn poll(&mut self) {
        if let Self::Pending(reply) = self {
            *self = match reply.try_recv() {
                Ok(Some(status)) => Self::Ready(status),
                Err(TryRecvError::Empty) => return,
                _ => Self::Unavailable,
            };
        }
    }

    pub fn ui(&mut self, ui: &mut egui::Ui, pal: &crate::theme::Palette) {
        self.poll();
        match self {
            Self::Unknown => self.request(ui.ctx(), None),
            Self::Pending(_) => {
                ui.spinner();
            }
            Self::Ready(status) if matches!(*status, Status::Enabled | Status::Disabled) => {
                let enabled = *status == Status::Enabled;
                if crate::ui::switch_row(
                    ui,
                    pal,
                    enabled,
                    "Start in the system tray when I sign in",
                    "",
                ) {
                    self.request(ui.ctx(), Some(!enabled));
                }
            }
            _ => {
                ui.label(match self {
                    Self::Ready(Status::DisabledByUser) => {
                        "Enable Clarity in Windows Settings → Apps → Startup."
                    }
                    Self::Ready(Status::EnabledByPolicy) => {
                        "Your organization starts Clarity at sign-in."
                    }
                    Self::Ready(_) => "Your organization disabled startup.",
                    _ => "Startup requires the installed Windows package.",
                });
                if crate::ui::neutral_button(ui, pal, "Check startup again", 36.0).clicked() {
                    self.request(ui.ctx(), None);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn startup_only_changes_on_a_reply_from_the_current_request() {
        let (send, rx) = mpsc::channel();
        let mut startup = Startup::Pending(rx);
        startup.poll();
        assert!(matches!(startup, Startup::Pending(_)));
        send.send(Some(Status::DisabledByUser)).unwrap();
        startup.poll();
        assert!(matches!(startup, Startup::Ready(Status::DisabledByUser)));
        let (send, rx) = mpsc::channel();
        startup = Startup::Pending(rx);
        drop(send);
        startup.poll();
        assert!(matches!(startup, Startup::Unavailable));
    }
}
