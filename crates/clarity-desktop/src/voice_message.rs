//! Voice messages: the row that records one in place of the message box, and their card in the
//! history. Recording is a part of [`Upload`], which says what leads to what.
use super::{
    Contents, Draft, Fetch, Files, Here, Outcome, Start, Upload, Want, Work, aside, until,
};
use crate::{
    groups::{
        channel_chat::playing::{clock, length, place, sounds},
        still_drawn, voice_setup,
    },
    icons::Icon,
    theme::CARD_RADIUS,
    ui::{
        Button, COMPOSER, IconButton, Kind, Size, Tone, describe, hear, heard as said, keyed,
        layer_open, live_bars, note, plain, seek_bars, sheet_open, text,
    },
};
use clarity_client::{
    clip::{
        Clip, Ended, Player, PlayerProblem, PlayerState, Recorded, Recorder, Recording,
        RecordingProblem,
    },
    presence::MediaFile,
};
use clarity_identity::Audio;
use clarity_protocol::{ChannelMessage, Media, MediaKind};
use egui::{Align, Key, Layout, Rect, Sense, Ui, UiBuilder, pos2, vec2};
use std::{
    sync::Arc,
    time::{Duration, Instant},
};

/// Nobody says anything in less. It keeps the Enter that chose the entry of the menu from sending
/// the message as well.
const SHORTEST: u32 = 500;
/// How often the bars move, and how long the microphone can stay open without its red dot.
const TICK: Duration = Duration::from_millis(50);
/// Most microphones open sooner. After this the row says what it waits for.
const PATIENCE: Duration = Duration::from_millis(500);
const UNPLAYABLE: &str = "This can't be played here.";

/// What records a voice message.
pub(super) enum Tape {
    /// The next frame opens the microphone.
    Due,
    Runs(Recorder),
    /// For pictures and tests.
    #[cfg(any(test, debug_assertions))]
    Posed(Recording),
}

impl Tape {
    fn state(&self) -> Recording {
        match self {
            Self::Due => Recording::Opening,
            Self::Runs(recorder) => recorder.state(),
            #[cfg(any(test, debug_assertions))]
            Self::Posed(recording) => recording.clone(),
        }
    }
}

/// What becomes of a recording once its file is there.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum Then {
    /// It waits for the user.
    #[default]
    Wait,
    /// The same, and the user may not know why it ended.
    Left,
    Send,
}

/// Listening to a voice message before it goes out. It goes with the draft.
#[derive(Default)]
pub(super) struct Review {
    /// Why the recording ended by itself.
    note: Option<&'static str>,
    /// Once somebody wants to hear it.
    clip: Option<Fetch<Clip>>,
}

impl Upload {
    fn voice(&mut self) {
        if matches!(self, Self::Idle | Self::Refused(_)) {
            *self = Self::Voice {
                nonce: uuid::Uuid::new_v4().to_string(),
                tape: Tape::Due,
                then: Then::Wait,
                since: Instant::now(),
                heard: Default::default(),
            };
        }
    }

    /// The end of the recording is wanted, and the message at once with it.
    fn sends(&mut self) {
        if let Self::Voice { tape, then, .. } = self
            && let Recording::Running { milliseconds, .. } = tape.state()
            && milliseconds >= SHORTEST
        {
            *then = Then::Send;
        }
    }

    /// What the recorder says now. Why it ended by itself, once there is a file.
    fn taped(&mut self, recording: Recording) -> Option<Taped> {
        let Self::Voice { nonce, then, .. } = self else {
            return None;
        };
        let (next, taped) = match recording {
            Recording::Done(recorded) => {
                let left = "The recording stopped when you left.";
                let taped = Taped {
                    sends: *then == Then::Send,
                    note: early(recorded.ended).or((*then == Then::Left).then_some(left)),
                };
                let file = Draft {
                    nonce: std::mem::take(nonce),
                    unique: true,
                    ..Draft::new(Contents::Media(file(recorded)))
                };
                (Self::Chosen(file), Some(taped))
            }
            Recording::Refused(RecordingProblem::Stopped) => (Self::Idle, None),
            Recording::Refused(why) => (Self::Refused(refusal(why).into()), None),
            Recording::Opening | Recording::Running { .. } | Recording::Finishing => return None,
        };
        *self = next;
        taped
    }
}

struct Taped {
    sends: bool,
    note: Option<&'static str>,
}

fn file(recorded: Recorded) -> MediaFile {
    MediaFile {
        kind: MediaKind::Voice,
        name: "Voice message.webm".into(),
        bytes: recorded.file,
        milliseconds: recorded.milliseconds,
        sides: None,
        waveform: Some(recorded.bars).filter(|bars| !bars.is_empty()),
        still: None,
    }
}

fn early(ended: Ended) -> Option<&'static str> {
    match ended {
        Ended::Asked => None,
        Ended::TimeLimit | Ended::SizeLimit => {
            Some("That's as long as a voice message can be, so the recording stopped.")
        }
        Ended::MicrophoneLost | Ended::SourceClosed => {
            Some("Your microphone was disconnected, so the recording stopped.")
        }
    }
}

fn refusal(why: RecordingProblem) -> &'static str {
    match why {
        RecordingProblem::Runtime => {
            "Voice messages can't be recorded here, because a part of GStreamer is missing."
        }
        _ => "Your microphone isn't working. Try again, or choose another one in Settings.",
    }
}

fn silence(why: PlayerProblem) -> &'static str {
    match why {
        PlayerProblem::NoSpeakers => {
            "Your speakers aren't connected. Connect them, or choose others in Settings."
        }
        PlayerProblem::Damaged | PlayerProblem::MissingParts => UNPLAYABLE,
    }
}

/// What the user wants from the row of a recorder.
pub(in crate::groups::channel_chat) enum Act {
    Cancel,
    Send,
    /// The row took a click, so the keys go back to "Send".
    Stay,
}

impl Files {
    /// Records a voice message in place of the message box. The microphone opens with the next
    /// frame, and the red dot is there before.
    pub(in crate::groups::channel_chat) fn voice(&mut self, ctx: &egui::Context) {
        // The microphone would hear it.
        self.stop_loads();
        self.upload.voice();
        self.dot = Some(ctx.cumulative_frame_nr());
    }

    /// The microphone is open, or about to be.
    pub(in crate::groups::channel_chat) fn hears(&self) -> bool {
        matches!(self.upload, Upload::Voice { .. })
    }

    /// The message box is a recorder, or plays what was recorded.
    pub(in crate::groups::channel_chat) fn has_voice(&self) -> bool {
        self.hears() || matches!(&self.upload, Upload::Chosen(file) if file.voice().is_some())
    }

    /// Ends a recording and keeps it, because nobody sees its red dot any more.
    pub(in crate::groups::channel_chat) fn leave_voice(&mut self) {
        if let Upload::Voice {
            then: then @ Then::Wait,
            ..
        } = &mut self.upload
        {
            *then = Then::Left;
        }
        self.stop_voice();
    }

    /// Ends a recording and keeps it. Does nothing without one.
    fn stop_voice(&mut self) {
        let Upload::Voice { tape, .. } = &self.upload else {
            return;
        };
        match tape {
            Tape::Due => self.upload = Upload::Idle,
            Tape::Runs(recorder) => recorder.stop(),
            #[cfg(any(test, debug_assertions))]
            Tape::Posed(_) => {}
        }
    }

    /// Throws away what is or was recorded, and closes the microphone. False if there is nothing.
    pub(in crate::groups::channel_chat) fn discard_voice(&mut self) -> bool {
        let had = self.has_voice();
        if had {
            self.upload = Upload::Idle;
            self.review = None;
        }
        had
    }

    /// The same for Esc, unless the keyboard is on something else in the window.
    pub(in crate::groups::channel_chat) fn escape_voice(&mut self) -> bool {
        !self.elsewhere && self.discard_voice()
    }

    /// Something was recorded here that the server does not have yet.
    pub(in crate::groups::channel_chat) fn has_recording(&self) -> bool {
        match &self.upload {
            Upload::Voice { tape, .. } => {
                matches!(
                    tape.state(),
                    Recording::Running { .. } | Recording::Finishing | Recording::Done(_)
                )
            }
            other => other.file().is_some_and(|file| file.unique),
        }
    }

    /// For good, also while it is on its way.
    pub(in crate::groups::channel_chat) fn discard_recording(&mut self) {
        if self.has_recording() {
            self.upload = Upload::Idle;
            self.review = None;
        }
    }

    /// Opens the microphone, and closes it once its red dot is not on screen any more. True when
    /// the user wants the message to go out, and it is there now.
    pub(in crate::groups::channel_chat) fn drive_voice(
        &mut self,
        ctx: &egui::Context,
        audio: &Audio,
    ) -> bool {
        let Upload::Voice { tape, then, .. } = &mut self.upload else {
            return false;
        };
        ctx.request_repaint_after(TICK);
        if !still_drawn(ctx, self.dot) {
            self.leave_voice();
        } else if matches!(tape, Tape::Due) {
            *tape = Tape::Runs(Recorder::voice(voice_setup::routes(audio).0));
        } else if *then == Then::Send {
            self.stop_voice();
        }
        let Upload::Voice { tape, .. } = &self.upload else {
            return false;
        };
        let recording = tape.state();
        self.upload.taped(recording).is_some_and(|taped| {
            self.review = Some(Review {
                note: taped.note,
                clip: None,
            });
            taped.sends
        })
    }

    /// Makes the draft ready to be heard, and takes the answer.
    pub(super) fn drive_review(
        &mut self,
        ctx: &egui::Context,
        runtime: Option<&tokio::runtime::Handle>,
    ) {
        let Upload::Chosen(draft) = &self.upload else {
            self.review = None;
            return;
        };
        let (Some(review), Some(file)) = (&mut self.review, draft.voice()) else {
            return;
        };
        let Some(clip) = &mut review.clip else { return };
        if let Fetch::Going(work) = clip {
            work.start(ctx, runtime, || Some(open(file.bytes.clone())));
            clip.poll();
            if let Fetch::Done(clip) = clip {
                self.start = Some(Start {
                    id: draft.nonce.clone(),
                    sent_at: None,
                    clip: clip.clone(),
                    at: self.from,
                });
            }
        }
    }

    /// Plays the draft.
    fn listen(&mut self, here: Here, nonce: &str, at: Duration) {
        self.from = at;
        if here.playing.play(nonce) {
            return;
        }
        let review = self.review.get_or_insert_default();
        match &review.clip {
            Some(Fetch::Done(clip)) => {
                self.start = Some(Start {
                    id: nonce.to_owned(),
                    sent_at: None,
                    clip: clip.clone(),
                    at,
                });
            }
            Some(Fetch::Going(_)) => {}
            Some(Fetch::Failed(_)) | None => review.clip = Some(Fetch::Going(Work::Due)),
        }
    }

    /// Why the recording ended by itself.
    pub(in crate::groups::channel_chat) fn voice_note(&self) -> Option<&'static str> {
        self.review.as_ref()?.note
    }

    /// Why the draft can't be heard.
    pub(in crate::groups::channel_chat) fn voice_failure(
        &self,
        here: Here,
    ) -> Option<&'static str> {
        match here
            .playing
            .player(&self.chosen()?.nonce)
            .map(Player::state)
        {
            Some(PlayerState::Failed(why)) => Some(silence(why)),
            _ => self.review.as_ref()?.clip.as_ref()?.failure(),
        }
    }

    /// The recorder, or the player for what it recorded. `takes_keys` puts the focus on "Send".
    pub(in crate::groups::channel_chat) fn voice_row(
        &mut self,
        ui: &mut Ui,
        here: Here,
        takes_keys: bool,
    ) -> Option<Act> {
        const PAD: f32 = 8.0;
        const TIME: f32 = 36.0;
        const DOT: f32 = 4.0;
        let pal = here.pal;
        let mut act = None;
        let (rect, _) =
            ui.allocate_exact_size(vec2(ui.available_width(), COMPOSER), Sense::hover());
        let inside = rect.shrink2(vec2(PAD, 0.0));
        let part = |ui: &mut Ui, layout: Layout| {
            let mut part = ui.new_child(UiBuilder::new().max_rect(inside).layout(layout));
            part.spacing_mut().item_spacing.x = PAD;
            part
        };
        let mut left = part(ui, Layout::left_to_right(Align::Center));
        let mut right = part(ui, Layout::right_to_left(Align::Center));
        let small = |button: Button<'static>| button.size(Size::Compact);
        // First for the eyes and for Tab, but the keys start at "Send".
        if small(Button::ghost("Cancel"))
            .show(&mut left, pal)
            .clicked()
        {
            act = Some(Act::Cancel);
        }
        let send = small(Button::primary("Send")).show(&mut right, pal);
        if takes_keys {
            send.request_focus();
        }
        let focused = ui.memory(|memory| memory.focused());
        let control = focused.and_then(|id| ui.ctx().read_response(id));
        self.elsewhere = control.is_some_and(|control| !rect.contains(control.rect.center()));
        // Also after a click on something else in the row.
        let free = focused.is_none() && !layer_open(ui.ctx());
        let enter = free && ui.input(|input| input.key_pressed(Key::Enter));
        let sends = ui.is_enabled() && (send.clicked() || enter);
        let between = |left: &Ui, right: &Ui| {
            Rect::from_x_y_ranges(
                left.min_rect().right() + PAD..=right.min_rect().left() - PAD,
                inside.y_range(),
            )
        };
        match &mut self.upload {
            Upload::Voice {
                tape, since, heard, ..
            } => {
                let recording = tape.state();
                let opens = matches!(recording, Recording::Opening);
                if let Recording::Running {
                    milliseconds,
                    levels,
                    ..
                } = recording
                {
                    *heard = (milliseconds, levels);
                }
                let stop = IconButton::new(Icon::Stop, "Stop")
                    .size(32.0)
                    .enabled(!opens);
                let stop = stop.kind(Kind::Neutral).show(&mut right, pal);
                // Nobody sees it behind a dialog or a large picture.
                if !sheet_open(ui.ctx()) {
                    self.dot = Some(ui.ctx().cumulative_frame_nr());
                }
                let place = between(&left, &right);
                let across = |place: Rect| {
                    UiBuilder::new()
                        .max_rect(place)
                        .layout(Layout::left_to_right(Align::Center))
                };
                if opens {
                    // Nothing that is said now is recorded, so nothing looks like it.
                    if since.elapsed() >= PATIENCE {
                        let words = "Waiting for the microphone…";
                        let words = plain(text(words, 13.5, pal.text_muted)).truncate();
                        said(&ui.new_child(across(place)).add(words));
                    }
                } else {
                    let (time, levels) = &*heard;
                    let time = clock(Duration::from_millis((*time).into()));
                    let dot = pos2(place.left() + DOT, place.center().y);
                    ui.painter().circle_filled(dot, DOT, pal.red);
                    let words = place.with_min_x(dot.x + DOT + PAD);
                    let mut words = ui.new_child(across(words));
                    let shown = words.add(plain(text(&time, 13.5, pal.text)));
                    shown.widget_info(|| {
                        let name = format!("Recording, {time}");
                        egui::WidgetInfo::labeled(egui::WidgetType::Label, true, name)
                    });
                    let bars = place.with_min_x(dot.x + DOT + PAD + TIME + PAD);
                    live_bars(ui, bars.shrink2(vec2(0.0, 9.0)), levels, pal.text_muted);
                    hear(ui, "status", "Recording.");
                }
                if stop.clicked() {
                    self.stop_voice();
                    act = Some(Act::Stay);
                }
                if sends {
                    self.upload.sends();
                }
            }
            Upload::Chosen(draft) => {
                if sends {
                    act = Some(Act::Send);
                }
                hear(ui, "status", "Recording stopped.");
                let nonce = draft.nonce.clone();
                let Some(file) = draft.voice().cloned() else {
                    return act;
                };
                let player = here.playing.player(&nonce);
                if play_button(&mut left, here, player, 32.0, true) {
                    self.listen(here, &nonce, Duration::ZERO);
                }
                right.add(plain(text(
                    times(player, file.milliseconds),
                    12.5,
                    pal.text_muted,
                )));
                let place = between(&left, &right);
                let mut place = ui.new_child(
                    UiBuilder::new()
                        .max_rect(place)
                        .layout(Layout::left_to_right(Align::Center)),
                );
                let sound = (file.waveform.as_deref(), file.milliseconds);
                if let Some(at) = wave(&mut place, here, player, sound) {
                    self.listen(here, &nonce, at);
                }
            }
            _ => {}
        }
        act
    }

    /// A voice message in the history.
    pub(super) fn voice_card(&mut self, ui: &mut Ui, here: Here, message: &ChannelMessage) {
        const WIDTH: f32 = 360.0;
        const HEIGHT: f32 = 68.0;
        const PAD: f32 = 12.0;
        const SIDE: f32 = 36.0;
        const LINE: f32 = 24.0;
        let Some(Media::Available {
            milliseconds,
            waveform,
            expires_at,
            ..
        }) = &message.media
        else {
            return;
        };
        let pal = here.pal;
        let size = vec2(ui.available_width().min(WIDTH), HEIGHT);
        let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
        let edge = egui::Stroke::new(1.0, pal.border_soft);
        let inside = egui::StrokeKind::Inside;
        ui.painter().rect(rect, CARD_RADIUS, pal.card, edge, inside);
        let row = |ui: &mut Ui, place: Rect, layout: Layout| {
            let mut row = ui.new_child(UiBuilder::new().max_rect(place).layout(layout));
            row.spacing_mut().item_spacing.x = 4.0;
            row
        };
        let across = Layout::left_to_right(Align::Center);
        let left = Rect::from_center_size(
            pos2(rect.left() + PAD + SIDE / 2.0, rect.center().y),
            vec2(SIDE, SIDE),
        );
        let mut left = row(ui, left, across);
        let player = here.playing.player(&message.id);
        let loads = self.read(message, Want::Play).filter(|read| read.going());
        let loads = loads.map(|read| read.progress.after("Loading…"));
        match &loads {
            Some(_) => self.button(&mut left, here, message, Want::Play, SIDE),
            None => {
                if play_button(&mut left, here, player, SIDE, !self.hears()) {
                    self.play(here, message);
                }
            }
        }
        let rest = Rect::from_min_max(
            pos2(rect.left() + 2.0 * PAD + SIDE, rect.top() + 8.0),
            pos2(rect.right() - PAD, rect.bottom() - 6.0),
        );
        let mut bars = row(ui, rest.with_max_y(rest.bottom() - LINE), across);
        let sound = (waveform.as_deref(), *milliseconds);
        if let Some(at) = wave(&mut bars, here, player, sound) {
            self.play_from(here, message, at);
        }
        let below = rest.with_min_y(rest.bottom() - LINE);
        let end = rest.with_min_y(below.top()).with_max_x(rest.right() + 6.0);
        let mut end = row(ui, end, Layout::right_to_left(Align::Center));
        self.button(&mut end, here, message, Want::Save, LINE);
        if let Some(player) = player {
            speed_button(&mut end, here, player);
        }
        let below = below.with_max_x(end.min_rect().left() - 6.0);
        let about = loads.unwrap_or_else(|| {
            let times = times(player, *milliseconds);
            match until(*expires_at) {
                Some(until) => format!("{times}, until {until}"),
                None => times,
            }
        });
        let about = plain(text(about, 12.0, pal.text_muted)).truncate();
        row(ui, below, across).add(about);
        if let Some(PlayerState::Failed(why)) = player.map(Player::state) {
            ui.add_space(4.0);
            note(ui, pal, Tone::Error, silence(why));
        }
    }
}

/// How somebody talks.
#[cfg(any(test, debug_assertions))]
pub(in crate::groups::channel_chat) fn posed_bars() -> Vec<u8> {
    let swing = |n: u32| 4 + (n * 7 % 23).max(n * 5 % 17) as u8;
    (0..64)
        .map(|n| if n % 13 == 12 { 1 } else { swing(n) })
        .collect()
}

/// For pictures and tests.
#[cfg(any(test, debug_assertions))]
impl Files {
    fn posed_voice(tape: Recording) -> Self {
        Self {
            upload: Upload::Voice {
                nonce: "test".into(),
                tape: Tape::Posed(tape),
                then: Then::Wait,
                since: Instant::now(),
                heard: Default::default(),
            },
            ..Self::default()
        }
    }

    pub(in crate::groups::channel_chat) fn recording(ctx: &egui::Context) -> Self {
        let mut files = Self::posed_voice(Recording::Running {
            milliseconds: 7_300,
            bytes: 30_000,
            levels: posed_bars(),
        });
        files.dot = Some(ctx.cumulative_frame_nr());
        files
    }

    /// The microphone takes its time.
    pub(in crate::groups::channel_chat) fn opening(ctx: &egui::Context) -> Self {
        let mut files = Self::posed_voice(Recording::Opening);
        if let Upload::Voice { since, .. } = &mut files.upload {
            *since = since.checked_sub(PATIENCE).unwrap_or(*since);
        }
        files.dot = Some(ctx.cumulative_frame_nr());
        files
    }

    pub(in crate::groups::channel_chat) fn recorded_voice() -> Self {
        let mut files = Self::posed_voice(Recording::Opening);
        files.upload.taped(Recording::Done(Recorded {
            file: Arc::default(),
            milliseconds: 12_400,
            size: None,
            bars: posed_bars(),
            ended: Ended::Asked,
        }));
        files
    }

    /// For the test with a real server, which runs on Windows.
    #[cfg(all(test, windows))]
    pub(in crate::groups::channel_chat) fn send_voice(&mut self) {
        self.upload.sends();
    }

    /// The third of these loads, and the fourth could not be loaded.
    pub(in crate::groups::channel_chat) fn hearing(messages: &[ChannelMessage]) -> Self {
        let mut files = Self::default();
        for message in messages.iter().skip(2) {
            files.ask(message, Want::Play);
        }
        files.reads[0].job =
            super::Job::Play(Fetch::Going(Work::Running(super::super::demo::never())));
        files.reads[1].job = super::Job::Play(Fetch::Failed(super::UNPLAYABLE));
        files
    }
}

impl Draft {
    /// It is a voice message.
    pub(super) fn voice(&self) -> Option<&MediaFile> {
        match &self.contents {
            Contents::Media(file) if file.kind == MediaKind::Voice => Some(file),
            _ => None,
        }
    }
}

async fn open(bytes: Arc<Vec<u8>>) -> Outcome<Clip> {
    let clip = aside(move || Clip::read(bytes)).await.and_then(Result::ok);
    clip.ok_or(UNPLAYABLE)
}

/// Pauses what is heard. True when somebody wants to hear it.
fn play_button(ui: &mut Ui, here: Here, player: Option<&Player>, side: f32, enabled: bool) -> bool {
    let heard = player.filter(|player| sounds(player));
    let (icon, label) = match heard {
        Some(_) => (Icon::Pause, "Pause"),
        None => (Icon::Play, "Play voice message"),
    };
    let button = IconButton::new(icon, label).size(side).kind(Kind::Neutral);
    let button = button.enabled(enabled);
    let clicked = keyed(ui, Want::Play, |ui| button.show(ui, here.pal)).clicked();
    if clicked && let Some(player) = heard {
        player.pause();
        return false;
    }
    clicked
}

fn speed_button(ui: &mut Ui, here: Here, player: &Player) {
    let label = format!("{}×", player.speed().factor());
    let button = Button::ghost(&label).size(Size::Compact).hint("Speed");
    let button = button.show(ui, here.pal);
    describe(&button, |node| node.set_label(format!("Speed {label}")));
    if button.clicked() {
        here.playing.next_speed(player);
    }
}

/// "0:12", or "0:03 / 0:12" once somebody listens.
fn times(player: Option<&Player>, milliseconds: u32) -> String {
    let whole = length(milliseconds);
    match player.map(place) {
        Some(place) if !place.is_zero() => format!("{} / {whole}", clock(place)),
        _ => whole,
    }
}

/// The bars, and on them the place. Returns where to begin when nothing is there to play it yet.
fn wave(
    ui: &mut Ui,
    here: Here,
    player: Option<&Player>,
    (levels, length): (Option<&[u8]>, u32),
) -> Option<Duration> {
    let whole = length as f32 / 1000.0;
    let mut seconds = player.map_or(0.0, |player| place(player).as_secs_f32().min(whole));
    let said = times(player, length);
    let named = ("Place in the voice message", said.as_str());
    let bars = levels.unwrap_or_default();
    let moved = seek_bars(ui, here.pal, named, bars, &mut seconds, whole).changed();
    if player.is_some_and(sounds) {
        ui.ctx().request_repaint_after(TICK);
    }
    let at = moved.then(|| Duration::from_secs_f32(seconds))?;
    match player {
        Some(player) => player.seek(at),
        None => return Some(at),
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use Recording as R;

    fn runs(milliseconds: u32) -> R {
        R::Running {
            milliseconds,
            bytes: 0,
            levels: vec![],
        }
    }

    fn done(ended: Ended) -> R {
        R::Done(Recorded {
            file: Arc::default(),
            milliseconds: 12_400,
            size: None,
            bars: vec![1, 2],
            ended,
        })
    }

    /// A recorder that says this.
    fn voice(tape: R) -> Files {
        Files::posed_voice(tape)
    }

    #[test]
    fn a_recorder_takes_only_a_free_place() {
        let mut files = Files::refused();
        files.upload.voice();
        assert!(files.hears() && files.busy());
        let mut files = Files::with_file("map.png");
        files.upload.voice();
        assert!(!files.has_voice() && files.chosen().is_some());
    }

    #[test]
    fn a_recording_becomes_the_draft_or_says_why_there_is_none() {
        for going in [R::Opening, runs(3), R::Finishing] {
            let mut files = voice(R::Opening);
            assert!(files.upload.taped(going).is_none() && files.hears());
        }
        for (ended, noted) in [
            (Ended::Asked, false),
            (Ended::TimeLimit, true),
            (Ended::MicrophoneLost, true),
        ] {
            let mut files = voice(R::Opening);
            let taped = files.upload.taped(done(ended)).unwrap();
            assert_eq!((taped.sends, taped.note.is_some()), (false, noted));
            let file = files.chosen().unwrap();
            assert_eq!(file.nonce, "test");
            assert_eq!(file.voice().unwrap().waveform, Some(vec![1, 2]));
            assert!(files.has_voice() && !files.hears());
            // Nothing comes twice.
            assert!(files.upload.taped(done(ended)).is_none());
        }
        let mut files = voice(R::Opening);
        files.leave_voice();
        let taped = files.upload.taped(done(Ended::Asked)).unwrap();
        assert!(
            taped
                .note
                .is_some_and(|note| note.contains("when you left"))
        );
        let mut files = voice(R::Opening);
        let stopped = R::Refused(RecordingProblem::Stopped);
        assert!(files.upload.taped(stopped).is_none());
        assert!(matches!(files.upload, Upload::Idle));
        let mut files = voice(R::Opening);
        let refused = R::Refused(RecordingProblem::Microphone);
        assert!(files.upload.taped(refused).is_none());
        assert!(matches!(files.upload, Upload::Refused(_)));
    }

    #[test]
    fn send_ends_a_recording_once_there_is_something_in_it() {
        for (tape, wanted) in [
            (R::Opening, false),
            (runs(SHORTEST - 1), false),
            (runs(SHORTEST), true),
            (R::Finishing, false),
        ] {
            let mut files = voice(tape);
            files.upload.sends();
            let taped = files.upload.taped(done(Ended::Asked)).unwrap();
            assert_eq!(taped.sends, wanted);
        }
    }

    #[test]
    fn a_recorder_ends_before_it_begins_if_nobody_sees_it() {
        let ctx = egui::Context::default();
        let mut files = Files::default();
        files.voice(&ctx);
        files.leave_voice();
        assert!(matches!(files.upload, Upload::Idle));
        files.voice(&ctx);
        files.dot = None;
        assert!(!files.drive_voice(&ctx, &Audio::default()));
        assert!(matches!(files.upload, Upload::Idle));
    }

    #[test]
    fn whoever_stops_sending_a_voice_message_still_has_it() {
        let mut files = voice(R::Opening);
        files.upload.taped(done(Ended::Asked));
        files.send(String::new(), None);
        assert!(!files.has_voice() && files.busy());
        assert!(files.upload.remove().is_some());
        assert_eq!(files.chosen().unwrap().nonce, "test");
        // Also when it could not be sent.
        files.send(String::new(), None);
        files
            .upload
            .sent(Err(clarity_protocol::GroupError::Unavailable));
        assert!(files.upload.remove().is_some());
        assert_eq!(files.chosen().unwrap().nonce, "test");
        assert!(files.discard_voice() && !files.busy() && !files.discard_voice());
    }

    #[test]
    fn the_draft_plays_once_it_was_opened() {
        let runtime = tokio::runtime::Runtime::new().unwrap();
        let ctx = egui::Context::default();
        let file = include_bytes!("../../clarity-media/src/clip/fixtures/chromium-opus.webm");
        for (bytes, plays) in [(&file[..], true), (&b"no sound"[..], false)] {
            let mut files = voice(R::Opening);
            files.upload.taped(R::Done(Recorded {
                file: Arc::new(bytes.to_vec()),
                milliseconds: 1_000,
                size: None,
                bars: vec![],
                ended: Ended::Asked,
            }));
            let group = &super::super::super::tests::counts(0)[0];
            super::super::super::tests::with_here(group, |here| {
                files.listen(here, "test", Duration::ZERO);
                let going = |files: &Files| {
                    let clip = files.review.as_ref().unwrap().clip.as_ref();
                    matches!(clip, Some(Fetch::Going(_)))
                };
                while going(&files) {
                    files.drive_review(&ctx, Some(runtime.handle()));
                }
                assert_eq!(files.voice_failure(here).is_none(), plays);
            });
            assert_eq!(
                files.take_start().is_some_and(|start| start.id == "test"),
                plays
            );
        }
    }

    #[test]
    fn a_time_is_shown_once_somebody_listens() {
        assert_eq!(times(None, 12_400), "0:12");
        let ctx = egui::Context::default();
        let mut playing = crate::groups::channel_chat::Playing::default();
        playing.posed(&ctx, "group", "text", "a");
        let player = playing.player("a").unwrap();
        assert_eq!(times(Some(player), 1_000), "0:00 / 0:01");
    }
}
