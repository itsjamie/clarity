//! Call routes are chosen before joining. Only an explicit test opens
//! capture here. Device identifiers never leave this desktop.
use clarity_client::voice::{
    AudioDevice, MicTest, VoiceDevices, VoiceInput, VoiceOutput, VoiceProcessing,
};
use std::time::Duration;
use tokio::sync::oneshot::{self, error::TryRecvError};

#[derive(Default)]
pub(super) struct Setup {
    devices: VoiceDevices,
    input: Option<AudioDevice>,
    output: Option<AudioDevice>,
    processing: Processing,
    task: Task<oneshot::Receiver<Scan>, MicTest>,
}

struct Scan {
    endpoints: Result<VoiceDevices, String>,
    dsp: bool,
    echo: bool,
}

/// Unknown before the first scan. A scan can find the plugin even without
/// an endpoint provider. Available retains user choices on refresh.
/// WithEcho exposes an opt-in speaker reference for calls. Losing probe
/// support resets that choice while retaining the other filters.
/// Unavailable removes the controls. Rediscovery starts with effects off.
#[derive(Default)]
enum Processing {
    #[default]
    Unknown,
    Available(VoiceProcessing),
    WithEcho {
        filters: VoiceProcessing,
        enabled: bool,
    },
    Unavailable,
}

impl Processing {
    fn discovered(&mut self, supported: bool, echo: bool) {
        *self = if supported && echo {
            Self::WithEcho {
                filters: self.settings(),
                enabled: self.echo_enabled(),
            }
        } else if supported {
            Self::Available(self.settings())
        } else {
            Self::Unavailable
        };
    }

    fn echo_enabled(&self) -> bool {
        matches!(self, Self::WithEcho { enabled: true, .. })
    }

    fn settings(&self) -> VoiceProcessing {
        match self {
            Self::Available(settings)
            | Self::WithEcho {
                filters: settings, ..
            } => *settings,
            _ => VoiceProcessing::OFF,
        }
    }
}

/// Ready, ScanFailed and TestEnded accept a scan or a local test.
/// Scanning owns its private reply channel until completion or failure.
/// Testing owns capture until stop, timeout or failure. Cancel drops
/// either resource. No call can start while a task owns either one.
#[derive(Default)]
enum Task<R, T> {
    #[default]
    Ready,
    Scanning(R),
    ScanFailed,
    Testing(T),
    TestEnded,
}

enum Action<R, T> {
    Scan(R),
    Scanned,
    ScanFailed,
    Test(T),
    TestEnded,
    Cancel,
}

impl<R, T> Task<R, T> {
    fn busy(&self) -> bool {
        matches!(self, Self::Scanning(_) | Self::Testing(_))
    }

    fn apply(&mut self, action: Action<R, T>) {
        *self = match action {
            Action::Cancel => Self::Ready,
            Action::Scan(channel) if !self.busy() => Self::Scanning(channel),
            Action::Scanned if matches!(self, Self::Scanning(_)) => Self::Ready,
            Action::ScanFailed if matches!(self, Self::Scanning(_)) => Self::ScanFailed,
            Action::Test(meter) if !self.busy() => Self::Testing(meter),
            Action::TestEnded if !matches!(self, Self::Scanning(_)) => Self::TestEnded,
            _ => return,
        };
    }
}

fn available<T: PartialEq>(choice: &Option<T>, list: &[T]) -> bool {
    choice.as_ref().is_none_or(|d| list.contains(d))
}

fn select(ui: &mut egui::Ui, label: &str, choice: &mut Option<AudioDevice>, list: &[AudioDevice]) {
    let current = choice.as_ref().map_or("System default", AudioDevice::name);
    egui::ComboBox::from_label(label)
        .selected_text(current)
        .show_ui(ui, |ui| {
            ui.selectable_value(choice, None, "System default");
            for (i, item) in list.iter().enumerate() {
                ui.selectable_value(
                    choice,
                    Some(item.clone()),
                    format!("{}. {}", i + 1, item.name()),
                );
            }
        });
}

impl Setup {
    fn input(&self) -> VoiceInput {
        VoiceInput::Microphone {
            device: self.input.clone(),
            processing: self.processing.settings(),
        }
    }

    pub(super) fn routes(&self) -> Option<(VoiceInput, VoiceOutput)> {
        (!self.task.busy()
            && available(&self.input, &self.devices.inputs)
            && available(&self.output, &self.devices.outputs))
        .then(|| {
            (
                self.input(),
                VoiceOutput::Speakers {
                    device: self.output.clone(),
                    echo_cancel: self.processing.echo_enabled(),
                },
            )
        })
    }

    // Preserve explicit choices. The missing route now blocks rejoin until
    // rediscovered or deliberately replaced, even after dismissing the error.
    pub(super) fn invalidate_devices(&mut self) {
        self.devices = VoiceDevices::default();
    }

    pub(super) fn cancel(&mut self) {
        self.task.apply(Action::Cancel);
    }

    pub(super) fn busy(&self) -> bool {
        self.task.busy()
    }

    pub(super) fn show(&mut self, ui: &mut egui::Ui, rt: &tokio::runtime::Handle) {
        if let Task::Scanning(rx) = &mut self.task {
            match rx.try_recv() {
                Ok(scan) => {
                    self.processing.discovered(scan.dsp, scan.echo);
                    match scan.endpoints {
                        Ok(devices) => {
                            self.devices = devices;
                            self.task.apply(Action::Scanned);
                        }
                        Err(_) => {
                            self.devices = VoiceDevices::default();
                            self.task.apply(Action::ScanFailed);
                        }
                    }
                }
                Err(TryRecvError::Empty) => {
                    ui.label("Looking for audio devices...");
                    if ui.button("Cancel search").clicked() {
                        self.cancel();
                    }
                    ui.ctx().request_repaint_after(Duration::from_millis(100));
                    return;
                }
                _ => {
                    self.devices = VoiceDevices::default();
                    self.task.apply(Action::ScanFailed);
                }
            }
        }
        if let Task::Testing(test) = &self.task {
            if let Some(peak) = test.peak() {
                ui.label("Testing microphone locally for 10 seconds. Speak to check the level.");
                ui.add(egui::ProgressBar::new(peak.sqrt()).desired_width(220.0));
                ui.ctx().request_repaint_after(Duration::from_millis(50));
                if ui.button("Stop microphone test").clicked() {
                    self.cancel();
                }
                return;
            }
            self.task.apply(Action::TestEnded);
        }
        ui.horizontal_wrapped(|ui| {
            select(ui, "Microphone", &mut self.input, &self.devices.inputs);
            select(ui, "Speakers", &mut self.output, &self.devices.outputs);
            if ui.button("Find devices").clicked() {
                let (tx, rx) = oneshot::channel();
                self.task.apply(Action::Scan(rx));
                rt.spawn_blocking(move || {
                    let _ = tx.send(Scan {
                        dsp: VoiceProcessing::supported(),
                        echo: VoiceProcessing::echo_supported(),
                        endpoints: VoiceDevices::discover(),
                    });
                });
                ui.ctx().request_repaint();
            }
            if ui
                .add_enabled(
                    !self.task.busy() && available(&self.input, &self.devices.inputs),
                    egui::Button::new("Test microphone locally"),
                )
                .clicked()
            {
                self.task.apply(match MicTest::start(self.input()) {
                    Ok(meter) => Action::Test(meter),
                    Err(_) => Action::TestEnded,
                });
                ui.ctx().request_repaint();
            }
        });
        if let Processing::Available(processing)
        | Processing::WithEcho {
            filters: processing,
            ..
        } = &mut self.processing
        {
            ui.horizontal_wrapped(|ui| {
                ui.checkbox(&mut processing.noise_suppression, "Noise suppression");
                ui.checkbox(&mut processing.automatic_gain, "Automatic microphone gain");
            });
        } else if matches!(self.processing, Processing::Unknown) {
            ui.small("Find devices to check for microphone processing support.");
        } else {
            ui.small(
                "Noise suppression and automatic gain require the GStreamer webrtcdsp plugin.",
            );
        }
        if let Processing::WithEcho { enabled, .. } = &mut self.processing {
            ui.checkbox(enabled, "Echo cancellation during calls")
                .on_hover_text("Use incoming voice playback to reduce speaker echo. The local microphone test has no playback.");
        } else if matches!(self.processing, Processing::Available(_)) {
            ui.small("Echo cancellation needs the WebRTC echo probe and live audio mixer.");
        }
        if matches!(self.task, Task::ScanFailed) {
            ui.label("Could not list devices. Retry or choose system defaults.");
        }
        if matches!(self.task, Task::TestEnded) {
            ui.label("Microphone test ended. If the meter stayed still, check the input and microphone permissions.");
        }
        if !self.task.busy() && self.routes().is_none() {
            ui.label("A selected device is unavailable. Choose a replacement before joining.");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rediscovery_does_not_enable_processing_without_a_new_choice() {
        let mut setup = Setup::default();
        assert!(setup.input() == VoiceInput::DEFAULT);
        setup.processing.discovered(true, false);
        let Processing::Available(prefs) = &mut setup.processing else {
            panic!("missing controls")
        };
        prefs.noise_suppression = true;
        let chosen = setup.input();
        assert!(chosen != VoiceInput::DEFAULT);
        setup.processing.discovered(true, false);
        assert!(setup.routes().unwrap().0 == chosen);
        setup.processing.discovered(false, false);
        assert!(matches!(setup.processing, Processing::Unavailable));
        assert!(setup.input() == VoiceInput::DEFAULT);
        setup.processing.discovered(true, false);
        assert!(setup.input() == VoiceInput::DEFAULT);
    }

    #[test]
    fn echo_is_opt_in_and_loss_of_probe_clears_only_echo() {
        let mut setup = Setup::default();
        setup.processing.discovered(true, true);
        assert!(!setup.processing.echo_enabled());
        let Processing::WithEcho { filters, enabled } = &mut setup.processing else {
            panic!()
        };
        filters.automatic_gain = true;
        *enabled = true;
        setup.processing.discovered(true, true);
        assert!(matches!(
            setup.routes().unwrap().1,
            VoiceOutput::Speakers {
                echo_cancel: true,
                ..
            }
        ));
        setup.processing.discovered(true, false);
        assert!(!setup.processing.echo_enabled());
        assert!(setup.processing.settings().automatic_gain);
        setup.processing.discovered(true, true);
        assert!(!setup.processing.echo_enabled());
        setup.processing.discovered(false, false);
        assert!(matches!(setup.processing, Processing::Unavailable));
    }

    #[test]
    fn missing_selection_requires_explicit_replacement() {
        assert!(available(&None, &[1]));
        assert!(available(&Some(2), &[2, 1]));
        assert!(!available(&Some(2), &[1]));
        assert!(!available(&Some(2), &[]));
    }

    #[test]
    fn scanning_and_testing_are_exclusive_and_cancellation_retires_the_task() {
        use Action::*;
        let mut task = Task::default();
        task.apply(Scan(1));
        task.apply(Test(2));
        assert!(matches!(task, Task::Scanning(1)));
        task.apply(ScanFailed);
        assert!(matches!(task, Task::ScanFailed));
        task.apply(Scan(3));
        task.apply(Scanned);
        assert!(matches!(task, Task::Ready));
        task.apply(Test(4));
        task.apply(Scan(5));
        task.apply(Scanned);
        assert!(matches!(task, Task::Testing(4)));
        task.apply(TestEnded);
        assert!(matches!(task, Task::TestEnded));
        task.apply(Test(6));
        task.apply(Cancel);
        assert!(!task.busy());
        task.apply(Scan(7));
        task.apply(Cancel);
        task.apply(ScanFailed);
        assert!(matches!(task, Task::Ready));
    }
}
