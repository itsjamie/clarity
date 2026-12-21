use clarity_client::{
    CaptureError, CaptureRequest, CaptureStream, SourceConfig,
    voice::{ShareStatus, VoiceCommand},
};
use clarity_identity::CaptureProfile;
use tokio::{runtime::Handle, sync::oneshot};

/// Each call starts idle. Pick opens an explicit, single-use chooser.
/// Its receiver is the ticket. Only that receiver can submit capture.
/// Cancel discards the ticket. Starting, Live, Paused and Stopping follow
/// the worker. Switching stops before opening another picker and never
/// reuses a source. Failure permits retry. Recovery, leave or a channel
/// switch drops the entire flow, including any outstanding permission.
#[derive(Default)]
enum Phase<P> {
    #[default]
    Idle,
    Choosing,
    #[cfg(windows)]
    Listed(Vec<clarity_client::CaptureSource>),
    Opening(P),
    Starting,
    Live,
    Paused,
    Stopping,
    Switching,
    Failed,
}

enum Event<P> {
    Choose,
    #[cfg(windows)]
    List(Vec<clarity_client::CaptureSource>),
    Open(P),
    Cancel,
    Submit,
    Stop,
    Switch,
    Status(ShareStatus),
}

impl<P> Phase<P> {
    fn apply(&mut self, event: Event<P>) {
        use Event::*;
        use ShareStatus as S;
        *self = match (std::mem::take(self), event) {
            (Self::Idle | Self::Failed, Choose) => Self::Choosing,
            #[cfg(windows)]
            (Self::Choosing | Self::Listed(_), List(sources)) => Self::Listed(sources),
            #[cfg(windows)]
            (Self::Listed(_), Open(ticket)) => Self::Opening(ticket),
            #[cfg(windows)]
            (Self::Listed(_), Cancel) => Self::Idle,
            (Self::Choosing, Open(ticket)) => Self::Opening(ticket),
            (Self::Choosing | Self::Opening(_), Cancel) => Self::Idle,
            (Self::Opening(_), Submit) => Self::Starting,
            (Self::Starting | Self::Paused, Status(S::Live)) => Self::Live,
            (Self::Live, Status(S::Paused)) => Self::Paused,
            (Self::Starting | Self::Live | Self::Paused, Stop | Status(S::Stopping)) => {
                Self::Stopping
            }
            (Self::Live | Self::Paused, Switch) => Self::Switching,
            (Self::Switching, Status(S::Idle)) => Self::Choosing,
            (Self::Starting | Self::Live | Self::Paused | Self::Stopping, Status(S::Idle)) => {
                Self::Idle
            }
            (_, Status(S::Failed)) => Self::Failed,
            (state, _) => state,
        }
    }
}

type Ticket = oneshot::Receiver<Result<CaptureStream, CaptureError>>;

#[derive(Default)]
pub(super) struct Controls {
    phase: Phase<Ticket>,
    profile: CaptureProfile,
}

impl Controls {
    pub(super) fn starting(&self) -> bool {
        matches!(self.phase, Phase::Starting)
    }

    pub(super) fn update(&mut self, status: ShareStatus) {
        self.phase.apply(Event::Status(status));
    }

    pub(super) fn label(&self) -> &'static str {
        match self.phase {
            Phase::Live => " · Sharing screen",
            Phase::Paused => " · Screen paused",
            Phase::Starting => " · Starting share",
            Phase::Stopping | Phase::Switching => " · Stopping share",
            _ => "",
        }
    }

    fn open(&mut self, ctx: &egui::Context, rt: &Handle, request: CaptureRequest) {
        let (mut tx, rx) = oneshot::channel();
        self.phase.apply(Event::Open(rx));
        let wake = ctx.clone();
        rt.spawn(async move {
            tokio::select! {
                biased;
                _ = tx.closed() => {}
                result = CaptureStream::open(request) => {
                    let _ = tx.send(result);
                    wake.request_repaint();
                }
            }
        });
    }

    pub(super) fn show(
        &mut self,
        ui: &mut egui::Ui,
        rt: &Handle,
        stable: bool,
    ) -> Option<VoiceCommand> {
        if matches!(self.phase, Phase::Idle | Phase::Failed) {
            if matches!(self.phase, Phase::Failed) {
                ui.label("Screen sharing failed. Choose a source to try again.");
            }
            ui.horizontal_wrapped(|ui| {
                for profile in [CaptureProfile::Text, CaptureProfile::Motion] {
                    ui.selectable_value(&mut self.profile, profile, profile.title());
                }
                if ui
                    .add_enabled(stable, egui::Button::new("Share screen"))
                    .clicked()
                {
                    self.phase.apply(Event::Choose);
                }
                ui.small("Video only · Visible to everyone in this call");
            });
        }
        if matches!(self.phase, Phase::Choosing) {
            #[cfg(windows)]
            self.phase
                .apply(Event::List(clarity_client::capture_sources()));
            #[cfg(not(windows))]
            self.open(
                ui.ctx(),
                rt,
                CaptureRequest {
                    show_cursor: true,
                    ..Default::default()
                },
            );
        }
        #[cfg(windows)]
        if let Phase::Listed(sources) = &self.phase {
            let mut selection = None;
            egui::ScrollArea::vertical()
                .id_salt("voice-share-picker")
                .max_height(180.0)
                .show(ui, |ui| {
                    ui.label("Select a display or window to share with this call.");
                    for source in sources {
                        if ui
                            .button(format!("{} · {}", source.name, source.detail))
                            .clicked()
                        {
                            selection = Some(source.clone());
                        }
                    }
                });
            if let Some(source) = selection {
                if clarity_client::capture_sources().contains(&source) {
                    self.open(
                        ui.ctx(),
                        rt,
                        CaptureRequest {
                            target: Some(source.target),
                            show_cursor: true,
                            ..Default::default()
                        },
                    );
                } else {
                    self.update(ShareStatus::Failed);
                    ui.ctx().request_repaint();
                }
            } else if ui.button("Refresh sources").clicked() {
                self.phase
                    .apply(Event::List(clarity_client::capture_sources()));
            } else if ui.button("Cancel selection").clicked() {
                self.phase.apply(Event::Cancel);
            }
        }
        if matches!(self.phase, Phase::Opening(_)) && ui.button("Cancel selection").clicked() {
            self.phase.apply(Event::Cancel);
        }
        if let Phase::Opening(rx) = &mut self.phase {
            match rx.try_recv() {
                Ok(Ok(stream)) => {
                    self.phase.apply(Event::Submit);
                    ui.ctx().request_repaint();
                    return Some(VoiceCommand::Share {
                        source: Box::new(SourceConfig::Screen(stream)),
                        motion: self.profile == CaptureProfile::Motion,
                    });
                }
                Ok(Err(CaptureError::Cancelled)) => self.phase.apply(Event::Cancel),
                Ok(Err(_)) | Err(oneshot::error::TryRecvError::Closed) => {
                    self.update(ShareStatus::Failed)
                }
                Err(oneshot::error::TryRecvError::Empty) => return None,
            }
            ui.ctx().request_repaint();
        }
        if self.label().is_empty() {
            return None;
        }
        ui.horizontal_wrapped(|ui| {
            ui.label(format!(
                "{}{} · Video only",
                self.profile.title(),
                self.label()
            ));
            if matches!(self.phase, Phase::Live | Phase::Paused) {
                let pause = matches!(self.phase, Phase::Live);
                if ui
                    .button(if pause { "Pause share" } else { "Resume share" })
                    .clicked()
                {
                    return Some(VoiceCommand::PauseShare(pause));
                }
                if ui
                    .button("Switch source")
                    .on_hover_text("Stop sharing before choosing another display or window")
                    .clicked()
                {
                    self.phase.apply(Event::Switch);
                    return Some(VoiceCommand::StopShare);
                }
            }
            if matches!(self.phase, Phase::Live | Phase::Paused | Phase::Starting)
                && ui.button("Stop sharing").clicked()
            {
                self.phase.apply(Event::Stop);
                return Some(VoiceCommand::StopShare);
            }
            None
        })
        .inner
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use Event::*;
    use ShareStatus as S;

    #[test]
    fn switch_waits_for_stop_and_never_reuses_a_permission() {
        let mut phase = Phase::Idle;
        phase.apply(Choose);
        #[cfg(windows)]
        {
            phase.apply(List(vec![]));
            phase.apply(List(vec![]));
            phase.apply(Cancel);
            assert!(matches!(phase, Phase::Idle));
            phase.apply(Choose);
            phase.apply(List(vec![]));
        }
        phase.apply(Open(1));
        assert!(matches!(phase, Phase::Opening(1)));
        phase.apply(Submit);
        phase.apply(Status(S::Starting));
        assert!(matches!(phase, Phase::Starting));
        phase.apply(Status(S::Live));
        assert!(matches!(phase, Phase::Live));
        phase.apply(Status(S::Paused));
        assert!(matches!(phase, Phase::Paused));
        phase.apply(Status(S::Live));
        assert!(matches!(phase, Phase::Live));
        phase.apply(Switch);
        phase.apply(Status(S::Stopping));
        assert!(matches!(phase, Phase::Switching));
        phase.apply(Status(S::Idle));
        assert!(matches!(phase, Phase::Choosing));
        phase.apply(Cancel);
        assert!(matches!(phase, Phase::Idle));
    }

    #[test]
    fn cancel_retires_picker_and_stop_ignores_late_start() {
        let (tx, rx) = oneshot::channel();
        let mut phase = Phase::Choosing;
        phase.apply(Open(rx));
        phase.apply(Cancel);
        assert!(tx.send(()).is_err());
        phase.apply(Submit);
        assert!(matches!(phase, Phase::Idle));
        for initial in [Phase::<()>::Starting, Phase::Live, Phase::Paused] {
            let mut phase = initial;
            phase.apply(Stop);
            phase.apply(Status(S::Live));
            assert!(matches!(phase, Phase::Stopping));
            phase.apply(Status(S::Idle));
            assert!(matches!(phase, Phase::Idle));
            phase.apply(Status(S::Failed));
            assert!(matches!(phase, Phase::Failed));
            phase.apply(Choose);
            assert!(matches!(phase, Phase::Choosing));
        }
    }
}
