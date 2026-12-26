//! The sound devices of calls, how you talk, and what cleans up your microphone.
//! Choices are saved on this computer, which is the only one that ever sees a
//! device's identifier, and count at once, also during a call. Only an explicit
//! test opens a microphone or plays a sound here.
use super::{Groups, group_voice::PushToTalk};
use crate::{
    theme::Palette,
    ui::{
        Button, Select, SettingsRow, Tone, field_label, keyed, meter, note, settings_block,
        settings_group, settings_row, settings_switch,
    },
};
use clarity_client::voice::{
    AudioDevice, MicTest, SpeakerTest, TestSound, VoiceDevices, VoiceInput, VoiceOutput,
    VoiceProcessing,
};
use clarity_identity::{Audio, SoundDevice};
use egui::{Ui, vec2};
use std::time::{Duration, Instant};
use tokio::{
    runtime::Handle,
    sync::oneshot::{self, error::TryRecvError},
};

/// Between two looks, so a device that is plugged in shows up by itself.
const AGAIN: Duration = Duration::from_secs(3);

/// What a call uses. A device that is gone stays the choice: the call waits for
/// it and never takes another one by itself.
pub(super) fn routes(audio: &Audio) -> (VoiceInput, VoiceOutput) {
    match made_up() {
        true => (VoiceInput::Test(processing(audio)), VoiceOutput::Test),
        false => (microphone(audio), speakers(audio)),
    }
}

/// Tests, and whoever tries a debug build this way, must not open a real
/// microphone nor list real devices.
fn made_up() -> bool {
    cfg!(test) || crate::trial()
}

fn speakers(audio: &Audio) -> VoiceOutput {
    let device = audio.speakers.as_ref();
    VoiceOutput::Speakers(device.map(|d| AudioDevice::speakers(d.id.clone(), d.name.clone())))
}

fn microphone(audio: &Audio) -> VoiceInput {
    let device = audio.microphone.as_ref();
    VoiceInput::Microphone {
        device: device.map(|d| AudioDevice::microphone(d.id.clone(), d.name.clone())),
        processing: processing(audio),
    }
}

/// What the user wants. The engine leaves out what this computer can't do.
fn processing(audio: &Audio) -> VoiceProcessing {
    VoiceProcessing {
        noise_suppression: audio.noise_suppression,
        automatic_gain: audio.automatic_volume,
        echo_cancellation: audio.echo_cancellation,
    }
}

#[derive(Default)]
pub(super) struct Setup {
    /// What the last look found. None before the first one.
    found: Option<Found>,
    look: Look<oneshot::Receiver<Found>>,
    /// A picker was drawn since the last frame was driven.
    drawn: bool,
    test: Test<MicTest>,
    sound: Test<SpeakerTest>,
}

pub(super) struct Found {
    /// None if they could not be listed.
    devices: Option<VoiceDevices>,
    /// What can clean up a microphone on this computer.
    cleanup: VoiceProcessing,
}

impl Found {
    /// Takes a moment.
    fn look() -> Self {
        #[cfg(any(test, debug_assertions))]
        if made_up() {
            return Self::demo(&["Desk speakers", "Headset"]);
        }
        Self {
            cleanup: VoiceProcessing::available(),
            devices: VoiceDevices::discover().ok(),
        }
    }

    /// Devices that are not from this computer.
    #[cfg(any(test, debug_assertions))]
    fn demo(names: &[&str]) -> Self {
        let list = |make: fn(String, String) -> AudioDevice| {
            let device = |name: &&str| make((*name).to_owned(), (*name).to_owned());
            names.iter().map(device).collect()
        };
        Self {
            devices: Some(VoiceDevices {
                inputs: list(AudioDevice::microphone),
                outputs: list(AudioDevice::speakers),
            }),
            cleanup: VoiceProcessing {
                noise_suppression: true,
                automatic_gain: true,
                echo_cancellation: true,
            },
        }
    }
}

/// Looks for devices while a picker shows, one look at a time.
///
/// - Due: starts as soon as a picker shows.
/// - Running: a thread of its own answers through the channel. A page that
///   closes leaves it running, and the next one takes its answer.
/// - Rested: enough until then.
///
/// An answer, or a thread that is gone without one, leads to Rested. No state
/// is terminal.
#[derive(Debug, Default, PartialEq, Eq)]
enum Look<R> {
    #[default]
    Due,
    Running(R),
    Rested(Instant),
}

impl<R> Look<R> {
    fn due(&self, now: Instant) -> bool {
        match self {
            Self::Due => true,
            Self::Running(_) => false,
            Self::Rested(until) => now >= *until,
        }
    }

    /// Only a look that is due can start.
    fn start(&mut self, channel: R, now: Instant) {
        if self.due(now) {
            *self = Self::Running(channel);
        }
    }

    fn answered(&mut self, now: Instant) {
        if matches!(self, Self::Running(_)) {
            *self = Self::Rested(now + AGAIN);
        }
    }
}

/// The test of the microphone, which nobody else hears, or of the speakers.
///
/// - Off.
/// - Running: it has the device until somebody stops it, the page closes or it
///   ends by itself. A call takes the microphone from it.
/// - Over: it ended without showing that the device works, so the page says
///   what to check. Choosing another device leads back to Off.
///
/// Starting one replaces whatever was before, such as the test of the
/// microphone that was chosen until then. No state is terminal.
#[derive(Debug, Default, PartialEq, Eq)]
enum Test<T> {
    #[default]
    Off,
    Running(T),
    Over,
}

impl<T> Test<T> {
    /// It ended by itself, and shows that the device works or leaves that open.
    fn ended(&mut self, works: bool) {
        if matches!(self, Self::Running(_)) {
            *self = if works { Self::Off } else { Self::Over };
        }
    }

    fn other_device(&mut self) {
        if matches!(self, Self::Over) {
            *self = Self::Off;
        }
    }
}

/// What a picker offers.
#[derive(Debug, PartialEq, Eq)]
struct Offer {
    /// The first follows the system.
    rows: Vec<String>,
    chosen: usize,
    /// The chosen device is not connected.
    gone: bool,
}

/// "System default", then the devices, and the chosen one also when it is gone.
/// A name that repeats gets a number.
fn offer(chosen: Option<&SoundDevice>, found: Option<&[(&str, &str)]>) -> Offer {
    let mut rows = vec!["System default".to_owned()];
    let devices = found.unwrap_or_default();
    for (i, (_, name)) in devices.iter().enumerate() {
        let same = devices[..i].iter().filter(|(_, n)| n == name).count();
        rows.push(match same {
            0 => (*name).to_owned(),
            n => format!("{name} ({})", n + 1),
        });
    }
    let Some(device) = chosen else {
        return Offer {
            rows,
            chosen: 0,
            gone: false,
        };
    };
    if let Some(i) = devices.iter().position(|(id, _)| *id == device.id) {
        return Offer {
            rows,
            chosen: i + 1,
            gone: false,
        };
    }
    // Before the first look nobody knows.
    let gone = found.is_some();
    rows.push(match gone {
        true => format!("{} (not connected)", device.name),
        false => device.name.clone(),
    });
    Offer {
        chosen: rows.len() - 1,
        rows,
        gone,
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Microphone,
    Speakers,
}

impl Kind {
    const BOTH: [Self; 2] = [Self::Microphone, Self::Speakers];

    fn label(self) -> &'static str {
        match self {
            Self::Microphone => "Microphone",
            Self::Speakers => "Speakers",
        }
    }

    fn choice(self, audio: &mut Audio) -> &mut Option<SoundDevice> {
        match self {
            Self::Microphone => &mut audio.microphone,
            Self::Speakers => &mut audio.speakers,
        }
    }

    fn list(self, devices: &VoiceDevices) -> &[AudioDevice] {
        match self {
            Self::Microphone => &devices.inputs,
            Self::Speakers => &devices.outputs,
        }
    }
}

const GONE: &str = "It isn't connected. Connect it, or pick another.";
const NO_LIST: &str = "Couldn't list your devices. The system default still works.";
/// Below this the level is the noise of a room.
const QUIET: f32 = 0.15;

impl Setup {
    /// The call needs the microphone, or nothing on screen says that it listens.
    pub(super) fn stop_tests(&mut self) {
        self.test = Test::Off;
        self.sound = Test::Off;
    }

    /// Takes the answer of a look, and starts the next one when it is due and a
    /// picker shows.
    pub(super) fn drive(&mut self, ctx: &egui::Context, runtime: Option<&Handle>) {
        let now = Instant::now();
        let shows = std::mem::take(&mut self.drawn);
        if let Look::Running(answer) = &mut self.look {
            match answer.try_recv() {
                Ok(found) => {
                    self.found = Some(found);
                    self.look.answered(now);
                }
                Err(TryRecvError::Empty) => {}
                Err(TryRecvError::Closed) => self.look.answered(now),
            }
        }
        if let Some(runtime) = runtime
            && shows
            && self.look.due(now)
        {
            let (answer, channel) = oneshot::channel();
            self.look.start(channel, now);
            let wake = ctx.clone();
            runtime.spawn_blocking(move || {
                let _ = answer.send(Found::look());
                wake.request_repaint();
            });
        }
    }

    /// Somebody looks at the list, so keep it current.
    fn draws(&mut self, ctx: &egui::Context) {
        self.drawn = true;
        let left = match self.look {
            Look::Due => Duration::ZERO,
            Look::Rested(until) => until.saturating_duration_since(Instant::now()),
            Look::Running(_) => return,
        };
        ctx.request_repaint_after(left.max(Duration::from_millis(20)));
    }

    /// Some once the devices are known.
    fn devices(&self, kind: Kind) -> Option<&[AudioDevice]> {
        let devices = self.found.as_ref()?.devices.as_ref()?;
        Some(kind.list(devices))
    }

    fn offer(&self, kind: Kind, chosen: Option<&SoundDevice>) -> Offer {
        let devices = self.devices(kind);
        let named: Option<Vec<_>> = devices.map(|d| d.iter().map(|d| (d.id(), d.name())).collect());
        offer(chosen, named.as_deref())
    }

    /// A picker with this width. Changes the choice.
    fn pick(
        &self,
        ui: &mut Ui,
        pal: &Palette,
        kind: Kind,
        offer: &Offer,
        width: f32,
    ) -> Option<Option<SoundDevice>> {
        let rows: Vec<_> = offer.rows.iter().map(String::as_str).enumerate().collect();
        let select = Select::new(kind.label()).width(width);
        let picked = select.show(ui, pal, &rows, offer.chosen)?;
        let device = picked
            .checked_sub(1)
            .and_then(|i| self.devices(kind)?.get(i));
        Some(device.map(|device| SoundDevice {
            id: device.id().to_owned(),
            name: device.name().to_owned(),
        }))
    }

    /// Settings > Voice and audio. True when a choice changed. The call that
    /// goes on says what its talk key does.
    fn show(
        &mut self,
        ui: &mut Ui,
        pal: &Palette,
        audio: &mut Audio,
        call: Option<&PushToTalk>,
    ) -> bool {
        self.draws(ui.ctx());
        let before = audio.clone();
        settings_group(ui, pal, Some("Devices"), |ui| {
            self.device(ui, pal, Kind::Microphone, audio);
            self.mic_test(ui, pal, audio, call.is_some());
            self.device(ui, pal, Kind::Speakers, audio);
            self.speaker_test(ui, pal, audio);
        });
        if self.no_list() {
            note(ui, pal, Tone::Warning, NO_LIST);
        }
        settings_group(ui, pal, Some("Your microphone"), |ui| {
            let talk = call.unwrap_or(&PushToTalk::Off);
            talk.switches(&mut audio.push_to_talk, |title, about, on| {
                settings_switch(ui, pal, title, about, on)
            });
            self.cleanup(ui, pal, audio);
        });
        if audio.microphone != before.microphone {
            self.test.other_device();
        }
        if audio.speakers != before.speakers {
            self.sound.other_device();
        }
        // The bar shows the microphone that is chosen, not the one before.
        if matches!(&self.test, Test::Running(test) if *test.input() != routes(audio).0) {
            self.start_test(audio);
        }
        *audio != before
    }

    /// The row with the devices of this kind.
    fn device(&self, ui: &mut Ui, pal: &Palette, kind: Kind, audio: &mut Audio) {
        let offer = self.offer(kind, kind.choice(audio).as_ref());
        let sub = match (&self.found, kind) {
            _ if offer.gone => GONE,
            (None, Kind::Microphone) => "Looking for your devices…",
            _ => "",
        };
        let picked = settings_row(ui, pal, kind.label(), sub, |ui| {
            self.pick(ui, pal, kind, &offer, 260.0)
        });
        if let Some(device) = picked {
            *kind.choice(audio) = device;
        }
    }

    /// The two pickers alone, one below the other. True when a choice changed.
    pub(super) fn pickers(&mut self, ui: &mut Ui, pal: &Palette, audio: &mut Audio) -> bool {
        self.draws(ui.ctx());
        let mut changed = false;
        for kind in Kind::BOTH {
            let offer = self.offer(kind, kind.choice(audio).as_ref());
            ui.scope(|ui| {
                ui.spacing_mut().item_spacing.y = 6.0;
                field_label(ui, pal, kind.label());
                let width = ui.available_width();
                if let Some(device) = self.pick(ui, pal, kind, &offer, width) {
                    *kind.choice(audio) = device;
                    changed = true;
                }
                if offer.gone {
                    note(ui, pal, Tone::Warning, GONE);
                }
            });
        }
        if self.no_list() {
            note(ui, pal, Tone::Warning, NO_LIST);
        }
        changed
    }

    fn no_list(&self) -> bool {
        matches!(&self.found, Some(Found { devices: None, .. }))
    }

    fn start_test(&mut self, audio: &Audio) {
        // The one before lets go of its microphone first.
        self.test = Test::Off;
        self.test = MicTest::start(routes(audio).0).map_or(Test::Over, Test::Running);
    }

    fn mic_test(&mut self, ui: &mut Ui, pal: &Palette, audio: &Audio, in_call: bool) {
        let peak = match &self.test {
            Test::Running(test) => test.peak(),
            _ => None,
        };
        if peak.is_none() {
            // Only the user can say whether the bar moved.
            self.test.ended(false);
        }
        let sub = match &self.test {
            Test::Running(_) => "Say something. Nobody else hears it.",
            Test::Over => "If the bar didn't move, check your microphone and its permission.",
            Test::Off if in_call => "In a call, your own tile lights up while the others hear you.",
            Test::Off => "Shows how loud you are, for 10 seconds.",
        };
        let row = SettingsRow::new("Test your microphone").news(sub);
        let pressed = row.show(ui, pal, |ui| {
            let button = match peak {
                Some(peak) => {
                    let level = peak.sqrt();
                    let words = match level < QUIET {
                        true => "Quiet",
                        false => "It hears you",
                    };
                    ui.allocate_ui(vec2(160.0, 6.0), |ui| {
                        meter(ui, pal, "Microphone level", level, words);
                    });
                    ui.ctx().request_repaint_after(Duration::from_millis(50));
                    Button::neutral("Stop")
                }
                None => Button::neutral("Test").enabled(!in_call),
            };
            // The same button with and without the level beside it.
            keyed(ui, "microphone test", |ui| button.show(ui, pal).clicked())
        });
        if pressed && peak.is_some() {
            self.test = Test::Off;
        } else if pressed {
            self.start_test(audio);
            ui.ctx().request_repaint();
        }
    }

    fn speaker_test(&mut self, ui: &mut Ui, pal: &Palette, audio: &Audio) {
        if let Test::Running(test) = &self.sound {
            match test.sound() {
                TestSound::Playing => ui.ctx().request_repaint_after(Duration::from_millis(50)),
                how => self.sound.ended(how == TestSound::Played),
            }
        }
        let failed = "The sound didn't play. Check the speakers, or choose others.";
        let failed = matches!(self.sound, Test::Over).then_some(failed);
        let row = SettingsRow::new("Test your speakers").sub("Plays a short sound.");
        let pressed = row.wrong(failed).show(ui, pal, |ui| {
            let playing = matches!(self.sound, Test::Running(_));
            let button = Button::neutral("Play sound").busy(playing);
            button.show(ui, pal).clicked()
        });
        if pressed {
            self.sound = Test::Running(SpeakerTest::start(routes(audio).1));
            ui.ctx().request_repaint();
        }
    }

    /// The rows about what happens to your voice.
    fn cleanup(&self, ui: &mut Ui, pal: &Palette, audio: &mut Audio) {
        let works = self.found.as_ref().map(|found| found.cleanup);
        if works == Some(VoiceProcessing::OFF) {
            return settings_block(ui, pal, |ui| {
                let sentence = "This computer can't clean up your voice. Noise suppression, \
                                automatic volume and echo cancellation need GStreamer's \
                                webrtcdsp plugin.";
                note(ui, pal, Tone::Info, sentence);
            });
        }
        let mut set = |title, sub, on: &mut bool| {
            if let Some(next) = settings_switch(ui, pal, title, sub, *on) {
                *on = next;
            }
        };
        set(
            "Noise suppression",
            "Less fan and keyboard noise.",
            &mut audio.noise_suppression,
        );
        set(
            "Automatic volume",
            "Keeps your voice at an even level.",
            &mut audio.automatic_volume,
        );
        if works.is_none_or(|works| works.echo_cancellation) {
            set(
                "Echo cancellation",
                "Keeps others from hearing themselves through your speakers.",
                &mut audio.echo_cancellation,
            );
        }
    }
}

impl Groups {
    /// Settings > Voice and audio. True when a choice changed and is to be saved.
    #[must_use]
    pub fn audio_settings(&mut self, ui: &mut Ui, pal: &Palette, audio: &mut Audio) -> bool {
        let talk = (!self.voice.can_join()).then(|| self.voice.push_to_talk());
        let changed = self.setup.show(ui, pal, audio, talk.as_ref());
        let sentence = "Group calls start peer to peer. Your server can forward media on request or when upload is limited.";
        note(ui, pal, Tone::Info, sentence);
        changed
    }
}

#[cfg(any(test, debug_assertions))]
impl Setup {
    pub(super) fn found_demo(&mut self, names: &[&str]) {
        self.found = Some(Found::demo(names));
    }
}

#[cfg(test)]
impl Setup {
    /// A test that hears a synthetic microphone.
    pub(super) fn test_demo(&mut self) {
        self.start_test(&Audio::default());
    }

    pub(super) fn listens(&self) -> bool {
        matches!(self.test, Test::Running(_))
    }

    /// Whether a look for devices has ended.
    pub(super) fn has_looked(&self) -> bool {
        self.found.is_some()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::{popover, testing::Bench};

    fn device(id: &str, name: &str) -> SoundDevice {
        SoundDevice {
            id: id.into(),
            name: name.into(),
        }
    }

    #[test]
    fn a_look_repeats_while_a_picker_shows_and_never_runs_twice() {
        let now = Instant::now();
        let mut look = Look::default();
        assert!(look.due(now));
        look.start(1, now);
        assert!(!look.due(now + AGAIN));
        look.start(2, now + AGAIN);
        assert_eq!(look, Look::Running(1));
        look.answered(now);
        assert_eq!(look, Look::Rested(now + AGAIN));
        look.start(3, now);
        look.answered(now + AGAIN);
        assert_eq!(look, Look::Rested(now + AGAIN), "nothing was asked");
        look.start(4, now + AGAIN);
        assert_eq!(look, Look::Running(4));
    }

    #[test]
    fn only_a_test_that_ran_and_left_it_open_says_what_to_check() {
        for (works, after) in [(false, Test::Over), (true, Test::Off)] {
            let mut test = Test::Off;
            test.ended(works);
            assert_eq!(test, Test::Off);
            test = Test::Running(1);
            test.ended(works);
            assert_eq!(test, after);
        }
        let mut test = Test::Over;
        test.ended(true);
        assert_eq!(test, Test::Over);
        // That was about the device before.
        test.other_device();
        assert_eq!(test, Test::Off);
        test = Test::Running(1);
        test.other_device();
        assert_eq!(test, Test::Running(1));
    }

    /// The page alone, in a call or not.
    fn page(call: Option<PushToTalk>) -> Bench<(Setup, Audio)> {
        let mut setup = Setup::default();
        setup.found_demo(&["Desk", "Headset"]);
        Bench::new((setup, Audio::default()), move |ui, (setup, audio)| {
            setup.show(ui, &Palette::clarity(), audio, call.as_ref());
        })
    }

    #[test]
    fn each_device_has_its_test_below_it_and_the_microphone_comes_first() {
        let mut bench = page(None);
        bench.click("Push to talk");
        bench.step(vec![]);
        let mut rows = vec![
            "Microphone",
            "Test",
            "Speakers",
            "Play sound",
            "Push to talk",
        ];
        #[cfg(windows)]
        rows.push("Use F8 in every app");
        rows.extend(["Noise suppression", "Automatic volume", "Echo cancellation"]);
        let tops: Vec<_> = rows.iter().map(|row| bench.get(row).rect.top()).collect();
        assert!(tops.is_sorted_by(|a, b| a < b), "{rows:?} at {tops:?}");
    }

    #[test]
    fn push_to_talk_is_a_setting_with_and_without_a_call() {
        use clarity_identity::TalkKey;
        for call in [None, Some(PushToTalk::Off)] {
            let mut bench = page(call);
            for choice in [TalkKey::InApp, TalkKey::Off] {
                bench.click("Push to talk");
                assert_eq!(bench.state.1.push_to_talk, choice);
                bench.step(vec![]);
            }
            #[cfg(windows)]
            {
                assert!(!bench.has("Use F8 in every app"));
                bench.click("Push to talk");
                bench.step(vec![]);
                bench.click("Use F8 in every app");
                assert_eq!(bench.state.1.push_to_talk, TalkKey::Anywhere);
            }
        }
    }

    #[test]
    fn a_sound_tries_the_speakers_and_the_button_keeps_the_focus() {
        let mut bench = page(None);
        bench.focus("Play sound");
        bench.key(egui::Key::Enter);
        assert!(matches!(bench.state.0.sound, Test::Running(_)));
        let start = Instant::now();
        while !matches!(bench.state.0.sound, Test::Off) {
            assert!(start.elapsed() < Duration::from_secs(60), "it never ends");
            std::thread::sleep(Duration::from_millis(5));
            bench.step(vec![]);
        }
        assert_eq!(bench.focused(), "Play sound");
        assert!(!bench.state.0.listens());
    }

    #[test]
    fn a_sound_that_did_not_play_says_so_until_other_speakers_are_chosen() {
        const FAILED: &str = "The sound didn't play. Check the speakers, or choose others.";
        let mut bench = page(None);
        bench.state.0.sound = Test::Over;
        bench.step(vec![]);
        assert!(bench.has(FAILED));
        bench.click("Microphone");
        bench.click("Headset");
        bench.step(vec![]);
        assert!(bench.has(FAILED), "that is about the speakers");
        bench.click("Speakers");
        bench.click("Headset");
        bench.step(vec![]);
        assert!(!bench.has(FAILED));
    }

    #[test]
    fn only_devices_with_the_same_name_get_a_number() {
        let found = [
            ("1", "Speakers (USB)"),
            ("2", "Speakers"),
            ("3", "Headset"),
            ("4", "Speakers"),
        ];
        let rows = [
            "System default",
            "Speakers (USB)",
            "Speakers",
            "Headset",
            "Speakers (2)",
        ];
        assert_eq!(offer(None, Some(&found)).rows, rows);
        // The identifier decides, also for a device with another name now.
        let renamed = device("4", "Kitchen");
        let shown = offer(Some(&renamed), Some(&found));
        assert_eq!((shown.chosen, shown.gone), (4, false));
        assert_eq!(shown.rows, rows);
    }

    #[test]
    fn a_device_that_is_gone_stays_chosen_and_says_so() {
        let headset = device("9", "Headset");
        let found = [("1", "Speakers")];
        let shown = offer(Some(&headset), Some(&found));
        assert_eq!(shown.rows[shown.chosen], "Headset (not connected)");
        assert!(shown.gone);
        let shown = offer(Some(&headset), Some(&[]));
        assert_eq!((shown.chosen, shown.gone), (1, true));
        // Nobody has looked yet, or nobody could.
        let shown = offer(Some(&headset), None);
        assert_eq!(shown.rows, ["System default", "Headset"]);
        assert_eq!((shown.chosen, shown.gone), (1, false));
    }

    #[test]
    fn a_call_changes_its_devices_from_a_popover() {
        let mut setup = Setup::default();
        setup.found_demo(&["Desk", "Headset"]);
        let mut bench = Bench::new(
            (setup, Audio::default(), 0),
            |ui, (setup, audio, changes)| {
                let pal = Palette::clarity();
                let settings = Button::neutral("Audio settings").show(ui, &pal);
                let changed = popover(ui, &pal, &settings, 320.0, |ui| {
                    setup.pickers(ui, &pal, audio)
                });
                *changes += usize::from(changed == Some(true));
            },
        );
        bench.click("Audio settings");
        bench.click("Speakers");
        bench.click("Headset");
        let headset = device("Headset", "Headset");
        let (setup, audio, changes) = &bench.state;
        assert!(setup.drawn, "so somebody looks for them");
        assert_eq!((&audio.speakers, *changes), (&Some(headset), 1));
        assert_eq!(audio.microphone, None);
        // Both stay in sight, with what was chosen.
        bench.step(vec![]);
        assert_eq!(bench.get("Speakers").value.as_deref(), Some("Headset"));
        assert_eq!(
            bench.get("Microphone").value.as_deref(),
            Some("System default")
        );
        bench.assert_no_id_clash();
    }

    #[test]
    fn a_running_test_goes_on_with_the_microphone_that_is_chosen_next() {
        let mut setup = Setup::default();
        setup.found_demo(&["Desk", "Headset"]);
        setup.test_demo();
        let mut bench = Bench::new((setup, Audio::default()), |ui, (setup, audio)| {
            setup.show(ui, &Palette::clarity(), audio, None);
        });
        let hears = |bench: &Bench<(Setup, Audio)>| match &bench.state.0.test {
            Test::Running(test) => test.input().clone(),
            other => panic!("{:?}", matches!(other, Test::Over)),
        };
        assert!(hears(&bench) == VoiceInput::Test(processing(&Audio::default())));
        bench.click("Noise suppression");
        bench.step(vec![]);
        let (_, audio) = &bench.state;
        assert!(!audio.noise_suppression);
        assert!(hears(&bench) == VoiceInput::Test(processing(audio)));
        // None starts by itself.
        bench.click("Stop");
        bench.click("Noise suppression");
        bench.step(vec![]);
        assert!(bench.has("Test") && !bench.state.0.listens());
    }

    #[test]
    fn the_button_of_the_microphone_test_keeps_the_focus() {
        let mut bench = Bench::new(
            (Setup::default(), Audio::default()),
            |ui, (setup, audio)| {
                setup.show(ui, &Palette::clarity(), audio, None);
            },
        );
        bench.focus("Test");
        for _ in 0..2 {
            bench.key(egui::Key::Enter);
            bench.step(vec![]);
            assert!(bench.state.0.listens());
            assert!(bench.has("Microphone level"));
            assert_eq!(bench.focused(), "Stop");
            bench.key(egui::Key::Enter);
            bench.step(vec![]);
            assert!(!bench.state.0.listens());
            assert_eq!(bench.focused(), "Test");
        }
    }

    #[test]
    fn devices_are_looked_for_only_while_a_picker_shows() {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap();
        let ctx = egui::Context::default();
        let mut setup = Setup {
            // Nobody's real devices are listed here.
            look: Look::Rested(Instant::now() + AGAIN),
            ..Setup::default()
        };
        setup.drawn = true;
        setup.drive(&ctx, Some(runtime.handle()));
        assert!(!setup.drawn, "every frame has to draw it again");
        assert!(matches!(setup.look, Look::Rested(_)));
        setup.look = Look::Due;
        setup.drive(&ctx, Some(runtime.handle()));
        assert!(matches!(setup.look, Look::Due), "no picker shows");
        setup.drawn = true;
        setup.drive(&ctx, None);
        assert!(matches!(setup.look, Look::Due), "nothing can look");
        // The answer counts also after the page is closed.
        let (answer, channel) = oneshot::channel();
        setup.look = Look::Running(channel);
        let _ = answer.send(Found {
            devices: None,
            cleanup: VoiceProcessing::OFF,
        });
        setup.drive(&ctx, None);
        assert!(setup.no_list() && matches!(setup.look, Look::Rested(_)));
    }

    #[test]
    fn calls_use_the_saved_devices_and_clean_up_unless_told_otherwise() {
        let audio = Audio::default();
        let (input, output) = (microphone(&audio), speakers(&audio));
        let every = VoiceProcessing {
            noise_suppression: true,
            automatic_gain: true,
            echo_cancellation: true,
        };
        let plain = VoiceInput::Microphone {
            device: None,
            processing: every,
        };
        assert!(input == plain && output == VoiceOutput::Speakers(None));
        let audio = Audio {
            microphone: Some(device("m", "Desk")),
            speakers: Some(device("s", "Headset")),
            echo_cancellation: false,
            ..Audio::default()
        };
        let named = VoiceInput::Microphone {
            device: Some(AudioDevice::microphone("m".into(), "Desk".into())),
            processing: VoiceProcessing {
                echo_cancellation: false,
                ..every
            },
        };
        let headset = AudioDevice::speakers("s".into(), "Headset".into());
        let (input, output) = (microphone(&audio), speakers(&audio));
        assert!(input == named && output == VoiceOutput::Speakers(Some(headset)));
    }
}
