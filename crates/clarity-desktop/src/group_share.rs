use clarity_client::{
    CaptureError, CaptureRequest, CaptureStream, SourceConfig, VideoCodecId,
    audio_apps::AudioApplication,
    voice::{ScreenEncoding, ShareAudio, ShareStatus, VoiceCommand, share_applications},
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
    Live(VideoCodecId),
    Paused(VideoCodecId),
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
            (Self::Starting | Self::Paused(_), Status(S::Live(codec))) => Self::Live(codec),
            (Self::Live(_), Status(S::Paused(codec))) => Self::Paused(codec),
            (Self::Starting | Self::Live(_) | Self::Paused(_), Stop | Status(S::Stopping)) => {
                Self::Stopping
            }
            (Self::Live(_) | Self::Paused(_), Switch) => Self::Switching,
            (Self::Switching, Status(S::Idle)) => Self::Choosing,
            (
                Self::Starting | Self::Live(_) | Self::Paused(_) | Self::Stopping,
                Status(S::Idle),
            ) => Self::Idle,
            (_, Status(S::Failed)) => Self::Failed,
            (state, _) => state,
        }
    }
}

type Ticket = oneshot::Receiver<Result<CaptureStream, CaptureError>>;
type Snapshot = Result<Vec<AudioApplication>, ()>;

/// Off is the default for every choice. Find enters Loading, whose receiver
/// owns the sole discovery result. A snapshot becomes Available or Unavailable.
/// An explicit choice from that snapshot enters Selected. Reset (including
/// cancel, switch completion or failure) drops any ticket and returns to Off.
#[derive(Default)]
enum Sound {
    #[default]
    Off,
    Loading(oneshot::Receiver<Snapshot>),
    Available(Vec<AudioApplication>),
    Selected(AudioApplication),
    Unavailable,
}

enum Choice {
    Find(oneshot::Receiver<Snapshot>),
    Found(Snapshot),
    Pick(usize),
    Reset,
}

impl Sound {
    fn apply(&mut self, choice: Choice) {
        *self = match (std::mem::take(self), choice) {
            (_, Choice::Reset) => Self::Off,
            (_, Choice::Find(rx)) => Self::Loading(rx),
            (Self::Loading(_), Choice::Found(Ok(apps))) => Self::Available(apps),
            (Self::Loading(_), Choice::Found(Err(_))) => Self::Unavailable,
            (Self::Available(mut apps), Choice::Pick(i)) if i < apps.len() => {
                Self::Selected(apps.remove(i))
            }
            (state, _) => state,
        };
    }

    fn selection(&self) -> Option<&AudioApplication> {
        match self {
            Self::Selected(app) => Some(app),
            _ => None,
        }
    }

    fn label(&self) -> String {
        self.selection().map_or_else(
            || "Video only".into(),
            |app| format!("Audio from {}", app.display_name()),
        )
    }

    fn picker(&mut self, ui: &mut egui::Ui, rt: &Handle) {
        if let Self::Loading(rx) = self {
            match rx.try_recv() {
                Ok(result) => self.apply(Choice::Found(result)),
                Err(oneshot::error::TryRecvError::Closed) => self.apply(Choice::Found(Err(()))),
                Err(oneshot::error::TryRecvError::Empty) => {}
            }
        }
        ui.horizontal_wrapped(|ui| {
            ui.label(self.label());
            if matches!(self, Self::Loading(_)) {
                ui.spinner();
            } else if ui.button("Find app audio").clicked() {
                let (tx, rx) = oneshot::channel();
                self.apply(Choice::Find(rx));
                let wake = ui.ctx().clone();
                rt.spawn_blocking(move || {
                    let _ = tx.send(share_applications().ok_or(()));
                    wake.request_repaint();
                });
            }
            if !matches!(self, Self::Off) && ui.button("Use video only").clicked() {
                self.apply(Choice::Reset);
            }
        });
        if let Self::Available(apps) = self {
            if apps.is_empty() {
                ui.small("Play sound in the app, then search again.");
                return;
            }
            #[cfg(windows)]
            ui.small("Shares all sound from the selected process and its children, including other tabs.");
            #[cfg(not(windows))]
            ui.small("Choose one playback stream to share.");
            let mut pick = None;
            egui::ScrollArea::vertical()
                .id_salt("group-share-sound")
                .max_height(120.0)
                .show(ui, |ui| {
                    for (i, app) in apps.iter().enumerate() {
                        if ui
                            .button(format!("{} · {}", app.display_name(), app.serial))
                            .clicked()
                        {
                            pick = Some(i);
                        }
                    }
                });
            if let Some(i) = pick {
                self.apply(Choice::Pick(i));
            }
        } else if matches!(self, Self::Unavailable) {
            ui.small("App audio unavailable. You can still share video.");
        }
    }
}

#[derive(Default)]
pub(super) struct Controls {
    phase: Phase<Ticket>,
    sound: Sound,
    profile: CaptureProfile,
    encoding: ScreenEncoding,
}

impl Controls {
    pub(super) fn starting(&self) -> bool {
        matches!(self.phase, Phase::Starting)
    }

    pub(super) fn update(&mut self, status: ShareStatus) {
        self.phase.apply(Event::Status(status));
        if matches!(status, ShareStatus::Idle | ShareStatus::Failed) {
            self.sound.apply(Choice::Reset);
        }
    }

    /// Capture is running or about to. Paused still holds the source.
    pub(super) fn active(&self) -> bool {
        matches!(
            self.phase,
            Phase::Live(_) | Phase::Paused(_) | Phase::Starting
        )
    }

    pub(super) fn stop(&mut self) -> Option<VoiceCommand> {
        if !self.active() {
            return None;
        }
        self.phase.apply(Event::Stop);
        Some(VoiceCommand::StopShare)
    }

    fn cancel(&mut self) {
        self.phase.apply(Event::Cancel);
        self.sound.apply(Choice::Reset);
    }

    pub(super) fn label(&self) -> &'static str {
        match self.phase {
            Phase::Live(VideoCodecId::Av1) => " - Sharing screen (AV1)",
            Phase::Live(_) => " · Sharing screen (VP8)",
            Phase::Paused(VideoCodecId::Av1) => " - Screen paused (AV1)",
            Phase::Paused(_) => " · Screen paused (VP8)",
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
            ui.collapsing("Share screen", |ui| {
                self.sound.picker(ui, rt);
                ui.horizontal_wrapped(|ui| {
                    ui.label("Encoder");
                    ui.selectable_value(&mut self.encoding, ScreenEncoding::Auto, "Auto")
                        .on_hover_text("Prefer hardware AV1 when available");
                    ui.selectable_value(&mut self.encoding, ScreenEncoding::Vp8, "VP8")
                        .on_hover_text("Use software encoding if someone cannot watch AV1");
                });
                ui.horizontal_wrapped(|ui| {
                    for profile in [CaptureProfile::Text, CaptureProfile::Motion] {
                        ui.selectable_value(&mut self.profile, profile, profile.title());
                    }
                    if ui
                        .add_enabled(
                            stable
                                && matches!(
                                    self.sound,
                                    Sound::Off | Sound::Selected(_) | Sound::Unavailable
                                ),
                            egui::Button::new("Share screen"),
                        )
                        .clicked()
                    {
                        self.phase.apply(Event::Choose);
                    }
                    ui.small("Visible to everyone in this call");
                });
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
                self.cancel();
            }
        }
        if matches!(self.phase, Phase::Opening(_)) && ui.button("Cancel selection").clicked() {
            self.cancel();
        }
        if let Phase::Opening(rx) = &mut self.phase {
            match rx.try_recv() {
                Ok(Ok(stream)) => {
                    self.phase.apply(Event::Submit);
                    ui.ctx().request_repaint();
                    return Some(VoiceCommand::Share {
                        source: Box::new(SourceConfig::Screen(stream)),
                        encoding: self.encoding,
                        motion: self.profile == CaptureProfile::Motion,
                        audio: self
                            .sound
                            .selection()
                            .cloned()
                            .map_or(ShareAudio::Off, ShareAudio::Application),
                    });
                }
                Ok(Err(CaptureError::Cancelled)) => self.cancel(),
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
                "{}{} · {}",
                self.profile.title(),
                self.label(),
                self.sound.label()
            ));
            if matches!(self.phase, Phase::Live(_) | Phase::Paused(_)) {
                let pause = matches!(self.phase, Phase::Live(_));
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
            if self.active() && ui.button("Stop sharing").clicked() {
                return self.stop();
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

    fn application() -> AudioApplication {
        AudioApplication {
            serial: 42,
            binary: Some("media".into()),
            label: "Music".into(),
        }
    }

    #[test]
    fn sound_requires_an_explicit_choice_from_the_current_snapshot() {
        let mut sound = Sound::default();
        assert!(sound.selection().is_none());
        let (tx, rx) = oneshot::channel();
        sound.apply(Choice::Find(rx));
        sound.apply(Choice::Reset);
        assert!(tx.send(Ok(vec![application()])).is_err());
        sound.apply(Choice::Found(Ok(vec![application()])));
        assert!(matches!(sound, Sound::Off));
        sound.apply(Choice::Find(oneshot::channel().1));
        sound.apply(Choice::Found(Err(())));
        assert!(matches!(sound, Sound::Unavailable));
        sound.apply(Choice::Find(oneshot::channel().1));
        sound.apply(Choice::Found(Ok(vec![application()])));
        sound.apply(Choice::Pick(1));
        assert!(sound.selection().is_none());
        sound.apply(Choice::Pick(0));
        assert_eq!(sound.selection(), Some(&application()));
        sound.apply(Choice::Find(oneshot::channel().1));
        assert!(sound.selection().is_none());
    }

    #[test]
    fn switch_cancel_and_failure_clear_audio_consent() {
        let mut controls = Controls {
            phase: Phase::Live(VideoCodecId::Vp8),
            sound: Sound::Selected(application()),
            ..Default::default()
        };
        controls.phase.apply(Switch);
        controls.update(S::Stopping);
        controls.update(S::Idle);
        assert!(matches!(controls.sound, Sound::Off));
        controls.sound = Sound::Selected(application());
        controls.cancel();
        assert!(matches!(controls.sound, Sound::Off));
        controls.sound = Sound::Selected(application());
        controls.update(S::Failed);
        assert!(matches!(controls.sound, Sound::Off));
    }

    #[test]
    fn stop_ends_only_a_share_that_can_send() {
        for phase in [
            Phase::Starting,
            Phase::Live(VideoCodecId::Vp8),
            Phase::Paused(VideoCodecId::Av1),
        ] {
            let mut controls = Controls {
                phase,
                ..Default::default()
            };
            assert!(controls.active());
            assert!(matches!(controls.stop(), Some(VoiceCommand::StopShare)));
            assert!(matches!(controls.phase, Phase::Stopping));
            assert!(controls.stop().is_none());
        }
        for phase in [
            Phase::Idle,
            Phase::Choosing,
            Phase::Switching,
            Phase::Failed,
        ] {
            let mut controls = Controls {
                phase,
                ..Default::default()
            };
            assert!(!controls.active());
            assert!(controls.stop().is_none());
        }
    }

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
        phase.apply(Status(S::Live(VideoCodecId::Av1)));
        assert!(matches!(phase, Phase::Live(_)));
        phase.apply(Status(S::Paused(VideoCodecId::Av1)));
        assert!(matches!(phase, Phase::Paused(_)));
        phase.apply(Status(S::Live(VideoCodecId::Av1)));
        assert!(matches!(phase, Phase::Live(_)));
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
        for initial in [
            Phase::<()>::Starting,
            Phase::Live(VideoCodecId::Vp8),
            Phase::Paused(VideoCodecId::Vp8),
        ] {
            let mut phase = initial;
            phase.apply(Stop);
            phase.apply(Status(S::Live(VideoCodecId::Av1)));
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
