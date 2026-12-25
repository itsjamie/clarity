//! Recording your screen for a conversation: the choice of what, the recording itself, and a look at
//! it before anybody else sees it. [`ScreenRecorder::drive`] runs every frame, on any page and while
//! the window is hidden, so a recording goes on wherever the user is.
use super::{
    CallAct, Drive, Groups, Intent, channel_chat::audience, out_of_view, voice_setup::routes,
};
use crate::{
    downloads::{self, Export},
    film::{Film, Reel, clock, fit},
    icons::Icon,
    names::Names,
    notice::{self, Notice},
    share_check::Gap,
    share_picker::{self, Ask, Helper, List, Recent, Words},
    share_sound::Sound,
    theme::{CONTROL_RADIUS, Palette},
    ui::{
        self, Actions, Button, Sheet, Size, Tone, ends, field_label, heard, note, plain, saved_to,
        sheet_room, sheet_text, spinner, strong, switch_row, text,
    },
    video_file,
};
use clarity_client::{
    CaptureError, FrameSink, SourceConfig,
    clip::{
        ChosenFile, Clip, Ended, Player, Recorded, Recorder, Recording, RecordingProblem, look_at,
    },
    presence::MediaFile,
    voice::ShareAudio,
};
use clarity_identity::Audio;
use clarity_protocol::GroupSnapshot;
use egui::{Align, Color32, Layout, Rect, Sense, TextureHandle, TextureOptions, Ui, vec2};
use std::{path::PathBuf, sync::Arc, time::Duration};
use tokio::{runtime::Handle, sync::oneshot};

/// The conversation that a recording is for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Home {
    pub group: String,
    pub channel: String,
    /// Under this the conversation keeps a place for it.
    pub nonce: String,
    /// The most bytes that its server takes.
    pub largest: usize,
}

/// Why nothing was recorded.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Why {
    /// Nothing can be captured here.
    Unavailable(Gap),
    Problem(RecordingProblem),
}

impl Why {
    fn words(&self) -> [&'static str; 2] {
        use RecordingProblem::{AppSound, Microphone, Runtime, Screen, Stopped};
        match self {
            Self::Unavailable(gap) => gap.words(),
            Self::Problem(Runtime) => [
                "A part of GStreamer is missing or damaged.",
                "Install GStreamer again, then restart Clarity Share.",
            ],
            Self::Problem(Microphone) => [
                "Your microphone doesn't answer.",
                "Another app may be using it. Record without it, or choose another one in Settings.",
            ],
            Self::Problem(Screen | Stopped) => [
                "What you chose can't be recorded.",
                "Choose something else, or open it again first.",
            ],
            Self::Problem(AppSound) => [
                "The sound of that app can't be recorded any more.",
                "Choose it again while it plays, or record without sound.",
            ],
        }
    }
}

/// The open picker.
#[derive(Debug, PartialEq)]
enum Picker<L, T> {
    /// Nobody has looked yet what there is.
    Asked,
    Listed(L),
    /// What was chosen is opened for whoever has the ticket. Where the desktop has a picker of its
    /// own, that one is open now.
    Opening(L, T),
}

/// A recording of your screen, from the choice to the moment it is sent. `K` is one that is there.
///
/// ```text
/// Off       --record-->            Choosing
/// Choosing  --cancel-->            Over, or back to Look with the earlier one
/// Choosing  --opened-->            Starting
/// Choosing  --not to be had-->     Failed
/// Starting  --the first picture--> Running, and the earlier one is gone
/// Starting  --stop-->              Over, or back to Look with the earlier one
/// Starting  --refused-->           Failed
/// Running   --stop-->              Ending
/// Running | Ending  --the file-->  Look
/// Running | Ending  --refused-->   Failed
/// Look      --record again-->      Choosing, with this one as the earlier one
/// Look      --close | send-->      Over, with the recording
/// Failed    --try again-->         Choosing
/// Failed    --close-->             Over, or back to Look with the earlier one
/// any but Off and Over  --discard-->  Over
/// Over      --the conversation hears of it-->  Off
/// Off       --"Review and send" in the message box-->  Look
/// Off       --a conversation went away before the server had its recording-->  Look
/// ```
///
/// And while it is Choosing, see [`Picker`]:
///
/// ```text
/// Asked | Listed  --list-->        Listed, again after another look
/// Listed          --open-->        Opening, with a ticket
/// ```
///
/// - A recording ends because somebody stops it, at its longest or largest, or because what it
///   recorded was closed. That is the business of the [`Recorder`]. Whatever the reason, the look at
///   it follows, on any page.
/// - Nothing is sent before the user has seen it, and nothing that was recorded goes away without
///   the user saying so. "Record again" replaces it only once the next one runs.
/// - The conversation keeps a place for it from the start. Over is how it hears what comes there.
///   Whoever closes the look finds the recording in the message box. It goes out only from the look,
///   so "Review and send" there opens it again.
/// - Where that conversation is gone, the look stays open until the recording is saved or discarded.
/// - The state owns the ticket, the recorder and the file. A late answer finds its state gone, and
///   with it the devices close.
/// - It belongs to the conversation where it began, whatever is on screen since. Only another account
///   or another server ends all of it. No terminal state.
#[derive(Debug, PartialEq)]
enum Phase<L, T, R, K> {
    Off,
    Choosing(Home, Picker<L, T>, Option<K>),
    Starting(Home, R, Option<K>),
    Running(Home, R),
    Ending(Home, R),
    Look(Home, K),
    Failed(Home, Why, Option<K>),
    Over(Home, End<K>),
}

/// A recording as its conversation gets it, with the picture for the message box.
pub(super) type WithPicture = (MediaFile, Option<TextureHandle>);

/// What comes of a recording.
#[derive(Debug, PartialEq)]
pub(super) enum End<K> {
    Nothing,
    /// It waits in the message box.
    Kept(K),
    /// It goes out now.
    Sent(K),
}

#[derive(Debug)]
enum Event<L, T, R, K> {
    Record(Home),
    /// One is back that lost its conversation, or that somebody wants to see before it goes out.
    Back(Home, K),
    /// What there is to record.
    List(L),
    Open(T),
    Opened(R),
    /// Nothing is recorded, for this reason.
    Refuse(Why),
    /// The first picture is there.
    Began,
    Stop,
    Done(K),
    Again,
    /// Leaves the picker, the look or what failed.
    Close,
    Send,
    Discard,
}

impl<L, T, R, K> Phase<L, T, R, K> {
    fn apply(&mut self, event: Event<L, T, R, K>) {
        use Event as E;
        let back = |home, earlier| match earlier {
            Some(earlier) => Self::Look(home, earlier),
            None => Self::Over(home, End::Nothing),
        };
        *self = match (std::mem::replace(self, Self::Off), event) {
            (Self::Off, E::Record(home)) => Self::Choosing(home, Picker::Asked, None),
            (Self::Off, E::Back(home, take)) => Self::Look(home, take),
            (Self::Choosing(home, Picker::Asked | Picker::Listed(_), earlier), E::List(list)) => {
                Self::Choosing(home, Picker::Listed(list), earlier)
            }
            (Self::Choosing(home, Picker::Listed(list), earlier), E::Open(ticket)) => {
                Self::Choosing(home, Picker::Opening(list, ticket), earlier)
            }
            (Self::Choosing(home, Picker::Opening(..), earlier), E::Opened(recorder)) => {
                Self::Starting(home, recorder, earlier)
            }
            (Self::Choosing(home, _, earlier), E::Close) => back(home, earlier),
            (Self::Choosing(home, _, earlier), E::Refuse(why)) => Self::Failed(home, why, earlier),

            (Self::Starting(home, recorder, _), E::Began) => Self::Running(home, recorder),
            (Self::Starting(home, _, earlier), E::Stop) => back(home, earlier),
            (Self::Starting(home, _, earlier), E::Refuse(why)) => Self::Failed(home, why, earlier),
            (Self::Running(home, recorder), E::Stop) => Self::Ending(home, recorder),
            // Even one that began and ended between two frames.
            (
                Self::Starting(home, ..) | Self::Running(home, _) | Self::Ending(home, _),
                E::Done(take),
            ) => Self::Look(home, take),
            (Self::Running(home, _) | Self::Ending(home, _), E::Refuse(why)) => {
                Self::Failed(home, why, None)
            }

            (Self::Look(home, take), E::Again) => Self::Choosing(home, Picker::Asked, Some(take)),
            (Self::Look(home, take), E::Close) => Self::Over(home, End::Kept(take)),
            (Self::Look(home, take), E::Send) => Self::Over(home, End::Sent(take)),

            (Self::Failed(home, _, earlier), E::Again) => {
                Self::Choosing(home, Picker::Asked, earlier)
            }
            (Self::Failed(home, _, earlier), E::Close) => back(home, earlier),

            (
                Self::Choosing(home, ..)
                | Self::Starting(home, ..)
                | Self::Running(home, _)
                | Self::Ending(home, _)
                | Self::Look(home, _)
                | Self::Failed(home, ..),
                E::Discard,
            ) => Self::Over(home, End::Nothing),
            (state, _) => state,
        };
    }

    /// What is over, once.
    fn over(&mut self) -> Option<(Home, End<K>)> {
        match std::mem::replace(self, Self::Off) {
            Self::Over(home, end) => Some((home, end)),
            other => {
                *self = other;
                None
            }
        }
    }

    fn home(&self) -> Option<&Home> {
        match self {
            Self::Off => None,
            Self::Choosing(home, ..)
            | Self::Starting(home, ..)
            | Self::Running(home, _)
            | Self::Ending(home, _)
            | Self::Look(home, _)
            | Self::Failed(home, ..)
            | Self::Over(home, _) => Some(home),
        }
    }

    /// The recording that would be lost with this state.
    fn kept(&self) -> Option<&K> {
        match self {
            Self::Look(_, take) => Some(take),
            Self::Choosing(.., earlier)
            | Self::Starting(.., earlier)
            | Self::Failed(.., earlier) => earlier.as_ref(),
            Self::Off | Self::Running(..) | Self::Ending(..) | Self::Over(..) => None,
        }
    }
}

/// A source and its sound, open and ready to be recorded.
type Opened = Result<(SourceConfig, Option<String>), Opening>;

/// Why there is no source.
enum Opening {
    Cancelled,
    Refused(Why),
}

/// One recording that is there.
struct Take {
    recorded: Recorded,
    seen: Seen,
    film: Film,
    download: Download,
}

/// A copy in the Downloads folder, for a recording that no conversation takes any more.
///
/// ```text
/// None | Failed  --"Download"-->    Saving, which hears from the one that writes it where it is
/// Saving         --it is there-->   Saved. Without the recording, nothing is lost now
/// Saving         --anything else--> Failed
/// ```
enum Download {
    None,
    Saving(oneshot::Receiver<Option<PathBuf>>),
    Saved(PathBuf),
    Failed,
}

/// ```text
/// Reading  --its clip and its still--> Ready
/// Reading  --neither-->                Unseen
/// ```
///
/// All of them can be sent, once nothing is read any more.
enum Seen {
    Reading(oneshot::Receiver<Option<(Clip, Option<Still>)>>),
    Ready {
        clip: Clip,
        player: Player,
        frames: FrameSink,
        still: Option<(TextureHandle, Still)>,
    },
    /// A part that plays it is missing on this computer. Others may have it.
    Unseen,
}

/// A picture as it is sent, and its pixels.
struct Still {
    file: Arc<Vec<u8>>,
    image: egui::ColorImage,
}

impl Take {
    fn new(recorded: Recorded, helper: Option<Helper>) -> Self {
        let (tx, rx) = oneshot::channel();
        if let Some((rt, ctx)) = helper {
            let (file, wake) = (recorded.file.clone(), ctx.clone());
            rt.spawn(async move {
                let _ = tx.send(read(file).await);
                wake.request_repaint();
            });
        }
        Self {
            recorded,
            seen: Seen::Reading(rx),
            film: Film::default(),
            download: Download::None,
        }
    }

    fn save(&mut self, helper: Option<Helper>) {
        let (tx, rx) = oneshot::channel();
        if let Some((rt, ctx)) = helper {
            let (file, wake) = (self.recorded.file.clone(), ctx.clone());
            rt.spawn_blocking(move || {
                let name = Export::Media(video_file::RECORDING.into());
                let _ = tx.send(downloads::save(name, &file).ok());
                wake.request_repaint();
            });
        }
        self.download = Download::Saving(rx);
    }

    fn poll(&mut self, ctx: &egui::Context, audio: &Audio) {
        if let Download::Saving(rx) = &mut self.download {
            match rx.try_recv() {
                Ok(Some(path)) => self.download = Download::Saved(path),
                Ok(None) | Err(oneshot::error::TryRecvError::Closed) => {
                    self.download = Download::Failed
                }
                Err(oneshot::error::TryRecvError::Empty) => {}
            }
        }
        let Seen::Reading(rx) = &mut self.seen else {
            return;
        };
        self.seen = match rx.try_recv() {
            Ok(Some((clip, still))) => {
                let frames = FrameSink::default();
                let wake = ctx.clone();
                let (_, output) = routes(audio);
                let changed = move || wake.request_repaint();
                let player = Player::new(clip.clone(), output, frames.clone(), changed);
                let still = still.map(|still| {
                    let image = still.image.clone();
                    let texture = ctx.load_texture("recording", image, TextureOptions::LINEAR);
                    (texture, still)
                });
                Seen::Ready {
                    clip,
                    player,
                    frames,
                    still,
                }
            }
            Ok(None) | Err(oneshot::error::TryRecvError::Closed) => Seen::Unseen,
            Err(oneshot::error::TryRecvError::Empty) => return,
        };
    }

    fn reading(&self) -> bool {
        matches!(self.seen, Seen::Reading(_))
    }

    fn parcel(self) -> WithPicture {
        let (picture, still) = match self.seen {
            Seen::Ready { still, .. } => still.map(|(picture, still)| (picture, still.file)),
            _ => None,
        }
        .unzip();
        (video_file::recorded(&self.recorded, still), picture)
    }
}

async fn read(file: Arc<Vec<u8>>) -> Option<(Clip, Option<Still>)> {
    let facts = look_at(ChosenFile::Bytes(file)).await.ok()?;
    let clip = facts.clip.ok()?;
    let still = facts.still.and_then(|frame| {
        Some(Still {
            file: Arc::new(video_file::still(&frame)?),
            image: video_file::image(&frame),
        })
    });
    Some((clip, still))
}

/// What pages show of a recording that goes on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OnTape {
    Starting,
    Running(Duration),
    Ending,
}

impl OnTape {
    fn words(self, microphone: bool) -> String {
        match self {
            Self::Starting => "Starting to record your screen…".into(),
            Self::Running(at) if microphone => {
                format!("Recording your screen and microphone {}", clock(at))
            }
            Self::Running(at) => format!("Recording your screen {}", clock(at)),
            Self::Ending => "Getting your recording ready…".into(),
        }
    }
}

/// What the look at a recording needs to know of its conversation.
pub(super) struct Goes<'a> {
    /// "#general", or the name of a friend. None when nobody can write there any more.
    pub to: Option<&'a str>,
    /// Who can open it, and for how long.
    pub audience: &'a str,
    /// The user is in a call.
    pub call: bool,
}

/// What records.
enum Tape {
    Live(Recorder),
    /// For pictures and tests. No device is open.
    #[cfg(any(test, debug_assertions))]
    Posed(Recording),
}

impl Tape {
    fn state(&self) -> Recording {
        match self {
            Self::Live(recorder) => recorder.state(),
            #[cfg(any(test, debug_assertions))]
            Self::Posed(recording) => recording.clone(),
        }
    }

    fn stop(&self) {
        match self {
            Self::Live(recorder) => recorder.stop(),
            #[cfg(any(test, debug_assertions))]
            Self::Posed(_) => {}
        }
    }
}

pub(super) struct ScreenRecorder {
    phase: Phase<List, oneshot::Receiver<Opened>, Tape, Take>,
    /// Without it nothing of this computer is looked at.
    runtime: Option<Handle>,
    sound: Sound,
    /// "Include my microphone". Off for every new recording.
    microphone: bool,
}

impl Default for ScreenRecorder {
    fn default() -> Self {
        Self {
            phase: Phase::Off,
            runtime: None,
            sound: Sound::default(),
            microphone: false,
        }
    }
}

/// What the app has to do about it.
#[derive(Debug, PartialEq)]
pub(super) enum News {
    /// The microphone goes into the recording now, and not into a call.
    TakesMicrophone,
    /// It ended, and the look at it is open. Somebody asked for that, or it ended by itself.
    Ended { by_itself: bool },
    /// Nothing came of it. Whoever looks at something else should hear about it.
    Failed,
}

impl ScreenRecorder {
    /// Another one can begin.
    pub(super) fn idle(&self) -> bool {
        matches!(self.phase, Phase::Off)
    }

    /// Opens the picker, for the conversation that keeps a place for it.
    pub(super) fn record(&mut self, home: Home) {
        self.choose(Event::Record(home));
    }

    /// Whatever leads to the picker, nothing is heard before the user asks for it there.
    fn choose(&mut self, event: Event<List, oneshot::Receiver<Opened>, Tape, Take>) {
        self.microphone = false;
        self.sound = Sound::default();
        self.phase.apply(event);
    }

    /// Shows a recording again that waited in a conversation, or that lost it.
    fn take_back(&mut self, home: Home, file: MediaFile, helper: Option<Helper>) {
        let recorded = Recorded {
            file: file.bytes,
            milliseconds: file.milliseconds,
            size: file.sides,
            bars: vec![],
            ended: Ended::Asked,
        };
        let take = Take::new(recorded, helper);
        self.phase.apply(Event::Back(home, take));
    }

    /// The conversation it is for.
    pub(super) fn home(&self) -> Option<&Home> {
        self.phase.home()
    }

    /// A recording goes on.
    pub(super) fn on_tape(&self) -> Option<OnTape> {
        match &self.phase {
            Phase::Starting(..) => Some(OnTape::Starting),
            Phase::Running(_, recorder) => Some(OnTape::Running(match recorder.state() {
                Recording::Running { milliseconds, .. } => {
                    Duration::from_millis(milliseconds.into())
                }
                _ => return Some(OnTape::Ending),
            })),
            Phase::Ending(..) => Some(OnTape::Ending),
            _ => None,
        }
    }

    /// One would be lost if the app ended now.
    pub(super) fn unsent(&self) -> bool {
        let kept = self.phase.kept();
        self.on_tape().is_some()
            || kept.is_some_and(|take| !matches!(take.download, Download::Saved(_)))
    }

    pub(super) fn stop(&mut self) {
        if let Phase::Running(_, recorder) = &self.phase {
            recorder.stop();
        }
        self.phase.apply(Event::Stop);
    }

    /// Everything of it goes away. Ask before.
    pub(super) fn discard(&mut self) {
        self.phase.apply(Event::Discard);
    }

    /// The look at it is open, so nothing else should be heard.
    pub(super) fn looks(&self) -> bool {
        matches!(self.phase, Phase::Look(..))
    }

    /// What the conversation gets in the place that it kept. Told once.
    pub(super) fn over(&mut self) -> Option<(Home, End<WithPicture>)> {
        let (home, end) = self.phase.over()?;
        let end = match end {
            End::Nothing => End::Nothing,
            End::Kept(take) => End::Kept(take.parcel()),
            End::Sent(take) => End::Sent(take.parcel()),
        };
        Some((home, end))
    }

    /// Takes what the picker and the recorder have to say.
    pub(super) fn drive(
        &mut self,
        ctx: &egui::Context,
        runtime: Option<&Handle>,
        audio: &Audio,
    ) -> Option<News> {
        /// The clock shows seconds, and one that ended by itself is noticed as soon.
        const TICK: Duration = Duration::from_millis(100);
        self.sound.poll();
        self.runtime = runtime.cloned();
        let recorder = match &mut self.phase {
            Phase::Choosing(home, Picker::Opening(_, ticket), _) => {
                let largest = home.largest;
                let opened = match ticket.try_recv() {
                    Ok(opened) => opened,
                    Err(oneshot::error::TryRecvError::Empty) => return None,
                    Err(oneshot::error::TryRecvError::Closed) => {
                        Err(Opening::Refused(Why::Problem(RecordingProblem::Screen)))
                    }
                };
                ctx.request_repaint();
                return self.opened(opened, largest, audio);
            }
            Phase::Look(_, take) => {
                take.poll(ctx, audio);
                // Nobody could stop it from there.
                if out_of_view(ctx)
                    && let Seen::Ready { player, .. } = &take.seen
                {
                    player.pause();
                }
                return None;
            }
            Phase::Starting(_, recorder, _)
            | Phase::Running(_, recorder)
            | Phase::Ending(_, recorder) => recorder,
            _ => return None,
        };
        ctx.request_repaint_after(TICK);
        match recorder.state() {
            Recording::Opening | Recording::Finishing => None,
            Recording::Running { .. } => {
                self.phase.apply(Event::Began);
                None
            }
            Recording::Done(recorded) => {
                let by_itself = recorded.ended != Ended::Asked;
                let take = Take::new(recorded, runtime.map(|rt| (rt, ctx)));
                self.phase.apply(Event::Done(take));
                Some(News::Ended { by_itself })
            }
            Recording::Refused(problem) => {
                self.phase.apply(Event::Refuse(Why::Problem(problem)));
                Some(News::Failed)
            }
        }
    }

    fn opened(&mut self, opened: Opened, largest: usize, audio: &Audio) -> Option<News> {
        match opened {
            Ok((source, sound)) => {
                let microphone = self.microphone.then(|| routes(audio).0);
                let recorder = Recorder::screen(source, sound, microphone, largest);
                self.phase.apply(Event::Opened(Tape::Live(recorder)));
                self.microphone.then_some(News::TakesMicrophone)
            }
            Err(Opening::Cancelled) => {
                self.phase.apply(Event::Close);
                None
            }
            Err(Opening::Refused(why)) => {
                self.phase.apply(Event::Refuse(why));
                None
            }
        }
    }

    /// The picker, the look at it, and questions about it, over any page.
    pub(super) fn sheet(
        &mut self,
        ctx: &egui::Context,
        pal: &Palette,
        recent: &mut Recent,
        goes: Goes,
    ) {
        match &mut self.phase {
            Phase::Choosing(..) => {
                let runtime = self.runtime.clone();
                let helper = runtime.as_ref().map(|rt| (rt, ctx));
                self.picker(ctx, pal, helper, recent, goes.call);
            }
            Phase::Look(_, take) => {
                let event = match look(ctx, pal, take, &goes) {
                    Some(Decision::Save) => {
                        return take.save(self.runtime.as_ref().map(|rt| (rt, ctx)));
                    }
                    Some(Decision::Send) => Event::Send,
                    Some(Decision::Again) => Event::Again,
                    Some(Decision::Discard) => Event::Discard,
                    Some(Decision::Close) => Event::Close,
                    None => return,
                };
                if let (Event::Again | Event::Close, Seen::Ready { player, .. }) =
                    (&event, &take.seen)
                {
                    player.pause();
                }
                match event {
                    Event::Again => self.choose(event),
                    _ => self.phase.apply(event),
                }
            }
            Phase::Failed(_, why, _) => match failed(ctx, pal, why) {
                Some(ui::Choice::Confirm) => self.choose(Event::Again),
                Some(ui::Choice::Cancel) => self.phase.apply(Event::Close),
                None => {}
            },
            Phase::Off
            | Phase::Starting(..)
            | Phase::Running(..)
            | Phase::Ending(..)
            | Phase::Over(..) => {}
        }
    }

    fn picker(
        &mut self,
        ctx: &egui::Context,
        pal: &Palette,
        helper: Option<Helper>,
        recent: &mut Recent,
        call: bool,
    ) {
        let look = match &self.phase {
            Phase::Choosing(_, Picker::Asked, _) => true,
            Phase::Choosing(_, Picker::Listed(_), _) => share_picker::came_back(ctx),
            _ => false,
        };
        if look && let Some(helper) = helper {
            self.look_around(helper, recent);
        }
        let Phase::Choosing(_, picker, _) = &mut self.phase else {
            return;
        };
        let (list, opening) = match picker {
            Picker::Asked => (None, false),
            Picker::Listed(list) => (Some(list), false),
            Picker::Opening(list, _) => (Some(list), true),
        };
        let list = match list {
            Some(list) => {
                // Whoever offers a recording has made sure that this computer can do it.
                let _ = list.take_news(ctx);
                Some(list)
            }
            None => None,
        };
        let words = Words::recording(match call {
            true => "Up to 2 minutes. The voices of your call are never in it.",
            false => "Up to 2 minutes. You see it before anyone else does.",
        });
        let (sound, microphone) = (&mut self.sound, &mut self.microphone);
        let options = |ui: &mut Ui| options(ui, pal, (sound, microphone), call);
        match share_picker::show(ctx, pal, &words, list, opening, options) {
            Some(Ask::Close) => self.phase.apply(Event::Close),
            Some(Ask::Again) => {
                if let Some(helper) = helper {
                    self.look_around(helper, recent);
                }
            }
            Some(Ask::Share) => self.open(helper, recent),
            None => {}
        }
    }

    /// Finds out what there is to record, and which apps play sound.
    fn look_around(&mut self, helper: Helper, recent: &Recent) {
        let list = match &self.phase {
            Phase::Choosing(_, Picker::Listed(before), _) => before.again(helper, recent),
            _ => List::find(helper, recent, || None),
        };
        self.phase.apply(Event::List(list));
        self.sound.look(helper);
    }

    /// Opens what was chosen, with the sound that was chosen for it.
    fn open(&mut self, helper: Option<Helper>, recent: &mut Recent) {
        let Phase::Choosing(_, Picker::Listed(list), _) = &mut self.phase else {
            return;
        };
        let Some(chosen) = list.confirm(recent) else {
            // It is gone, and the list has to show what there is now.
            if let Some(helper) = helper {
                self.look_around(helper, recent);
            }
            return;
        };
        let (Some((_, source)), Some((rt, ctx))) = (chosen.open(helper), helper) else {
            return;
        };
        let sound = match crate::trial() {
            // Something to hear, where nobody can choose it.
            true => ShareAudio::TestTone,
            false => self.sound.submit(),
        };
        let (mut tx, ticket) = oneshot::channel();
        self.phase.apply(Event::Open(ticket));
        let wake = ctx.clone();
        rt.spawn(async move {
            let ready = async {
                let source = source.await.unwrap_or(Err(CaptureError::Cancelled));
                let source = source.map_err(|error| match error {
                    CaptureError::Cancelled => Opening::Cancelled,
                    CaptureError::Unavailable => Opening::Refused(Why::Unavailable(Gap::Desktop)),
                    CaptureError::Failed(_) => {
                        Opening::Refused(Why::Problem(RecordingProblem::Screen))
                    }
                })?;
                let sound = sound.for_recording(&source).await;
                let gone = Opening::Refused(Why::Problem(RecordingProblem::AppSound));
                sound.map(|sound| (source, sound)).map_err(|_| gone)
            };
            tokio::select! {
                biased;
                _ = tx.closed() => {}
                ready = ready => {
                    let _ = tx.send(ready);
                    wake.request_repaint();
                }
            }
        });
    }
}

/// How a recording belongs to the conversations, to the call and to the rest of the app.
impl Groups {
    /// "Record your screen", in the conversation on screen.
    pub(super) fn record_screen(&mut self, group: &GroupSnapshot, channel: &str) {
        let Some(media) = group.media.as_ref().filter(|_| self.recorder.idle()) else {
            return;
        };
        if let Some(nonce) = self.chats.record() {
            self.recorder.record(Home {
                group: group.id.clone(),
                channel: channel.to_owned(),
                nonce,
                largest: media.size as usize,
            });
        }
    }

    pub(super) fn drive_recorder(&mut self, ctx: &egui::Context, with: &Drive) {
        let audio = &with.store.settings.audio;
        let away = !notice::in_front(ctx);
        let told = match self.recorder.drive(ctx, with.runtime, audio) {
            Some(News::TakesMicrophone) => {
                // Whoever records speaks to somebody else now.
                self.voice.act(CallAct::Mute);
                None
            }
            Some(News::Ended { by_itself: true }) => Some(Notice::Recorded),
            Some(News::Failed) => Some(Notice::NotRecorded),
            Some(News::Ended { by_itself: false }) | None => None,
        };
        let told = told.filter(|_| away).map(Intent::Tell);
        self.intents.extend(told);
        if self.recorder.looks() {
            self.playing.pause();
        }
        if let Some((home, end)) = self.recorder.over() {
            self.chats.recorded_screen(ctx, home, end);
        }
        if self.recorder.idle()
            && let Some((home, file)) = self.chats.take_unseen()
        {
            let helper = with.runtime.map(|rt| (rt, ctx));
            self.recorder.take_back(home, file, helper);
        }
    }

    pub(super) fn recorder_sheet(
        &mut self,
        ctx: &egui::Context,
        pal: &Palette,
        names: Names,
        recent: &mut Recent,
    ) {
        let Some(home) = self.recorder.home() else {
            return;
        };
        let roster = self.roster();
        let group = roster.group(&home.group);
        let group = group.filter(|_| self.chats.records(&home.nonce));
        let to = group.and_then(|group| match &group.direct {
            Some(direct) => Some(names.of(&direct.peer).to_owned()),
            None => {
                let channel = group.channels.iter().find(|it| it.id == home.channel)?;
                Some(format!("#{}", channel.name))
            }
        });
        let goes = Goes {
            to: to.as_deref(),
            audience: audience(group.is_some_and(|group| group.direct.is_some())),
            call: self.voice.place().is_some(),
        };
        self.recorder.sheet(ctx, pal, recent, goes);
    }

    /// The bar on every page while a recording goes on.
    pub fn recording_bar(&mut self, ui: &mut Ui, pal: &Palette) {
        let Some(tape) = self.recorder.on_tape() else {
            return;
        };
        let microphone = self.recorder.microphone;
        let muted = microphone && self.call().is_some_and(|call| !call.phase.mic_on());
        if bar(
            ui,
            pal,
            &tape.words(microphone),
            muted,
            tape != OnTape::Ending,
        ) {
            self.stop_recording();
        }
    }

    /// Something is recorded, or was and is not with the server yet.
    pub fn has_recording(&self) -> bool {
        self.recorder.unsent() || self.chats.has_recording()
    }

    /// Something is recorded or played.
    pub fn uses_media(&self) -> bool {
        self.has_recording() || self.playing.plays()
    }

    /// Names the recording that goes on, for the tray.
    #[cfg(windows)]
    pub fn recording(&self) -> Option<&str> {
        let home = self.recorder.home()?;
        self.recorder.on_tape().map(|_| home.nonce.as_str())
    }

    /// The look at it opens.
    pub fn stop_recording(&mut self) {
        self.recorder.stop();
    }

    /// For good. The user was asked.
    pub fn discard_recording(&mut self) {
        self.recorder.discard();
        self.chats.discard_recordings();
    }
}

/// What goes into the recording beside the picture.
fn options(ui: &mut Ui, pal: &Palette, (sound, microphone): (&mut Sound, &mut bool), call: bool) {
    const SOUND: f32 = 180.0;
    ui.horizontal_top(|ui| {
        ui.spacing_mut().item_spacing = vec2(20.0, 6.0);
        ui.vertical(|ui| {
            ui.set_width(SOUND);
            field_label(ui, pal, "Sound");
            sound.select(ui, pal, SOUND);
        });
        ui.vertical(|ui| {
            ui.set_width(ui.available_width().min(230.0));
            // In line with the choice beside it, which has a label above it.
            ui.add_space(15.0);
            let sub = match call {
                true => "You'll be muted in the call.",
                false => "Adds your voice.",
            };
            if switch_row(ui, pal, *microphone, "Include my microphone", sub) {
                *microphone = !*microphone;
            }
        });
    });
    ui.add_space(6.0);
    let line = vec2(ui.available_width(), 16.0);
    ui.allocate_ui_with_layout(line, Layout::left_to_right(Align::Center), |ui| {
        ui.add(plain(text(sound.about("recorded"), 12.0, pal.text_muted)).truncate());
    });
}

fn failed(ctx: &egui::Context, pal: &Palette, why: &Why) -> Option<ui::Choice> {
    let [what, help] = why.words();
    let sheet = Sheet::new("recording failed", "Your screen wasn't recorded");
    let sheet = sheet.show(ctx, pal, |ui| {
        ui.spacing_mut().item_spacing.y = 8.0;
        sheet_text(ui, pal, what);
        sheet_text(ui, pal, help);
        ui.add_space(8.0);
        Actions::new("Try again").cancel("Close").show(ui, pal)
    });
    match sheet.dismissed {
        true => Some(ui::Choice::Cancel),
        false => sheet.inner,
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Decision {
    Send,
    /// Into the Downloads folder.
    Save,
    Again,
    Discard,
    Close,
}

/// Why it is as long as it is, if the user did not end it.
fn ended(why: Ended) -> Option<&'static str> {
    match why {
        Ended::Asked => None,
        Ended::TimeLimit => Some("That's as long as a recording can be, so it stopped."),
        Ended::SizeLimit => Some("That's as large as a recording can be, so it stopped."),
        Ended::SourceClosed => Some("What you recorded was closed, so the recording stopped."),
        Ended::MicrophoneLost => {
            Some("Your microphone was disconnected, so the recording stopped.")
        }
    }
}

const GONE: &str = "You can't send it to this conversation any more. Download it to keep it.";
const NOT_SAVED: &str = "Can't save the recording. Check your Downloads folder.";

/// Before anybody else sees it.
fn look(ctx: &egui::Context, pal: &Palette, take: &mut Take, goes: &Goes) -> Option<Decision> {
    const WIDTH: f32 = 640.0;
    let sheet = Sheet::new("recording", "Your recording")
        .subtitle("Only you have seen it so far.")
        .width(WIDTH);
    let sheet = sheet.show(ctx, pal, |ui| {
        ui.spacing_mut().item_spacing.y = 0.0;
        // What stands around the picture. The rest of the window is for the picture.
        let key = ui.id().with("around the recording");
        let around: f32 = ui.data(|data| data.get_temp(key)).unwrap_or(0.0);
        let own = take.recorded.size.unwrap_or((16, 9));
        let own = vec2(own.0.into(), own.1.into());
        let most = vec2(ui.available_width(), (sheet_room(ctx) - around).max(120.0));
        let place = fit(Rect::from_min_size(ui.cursor().min, most), own);
        let size = vec2(most.x, place.height());
        let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
        ui.painter()
            .rect_filled(rect, CONTROL_RADIUS, Color32::BLACK);
        picture(ui, pal, rect, take);
        if let Some(words) = ended(take.recorded.ended) {
            ui.add_space(12.0);
            note(ui, pal, Tone::Warning, words);
        }
        ui.add_space(12.0);
        let mut again = false;
        let answer = match (goes.to, &take.download) {
            (Some(to), _) => {
                sheet_text(ui, pal, goes.audience);
                ui.add_space(16.0);
                let send = format!("Send to {}", short(to));
                let actions = Actions::new(&send).cancel("Discard").busy(take.reading());
                let leading = |ui: &mut Ui| {
                    again = Button::ghost("Record again").show(ui, pal).clicked();
                };
                let answer = actions.leading(leading).show(ui, pal);
                answer.map(|answer| (answer, Decision::Send))
            }
            (None, Download::Saved(path)) => {
                heard(&saved_to(ui, pal, &path.display().to_string()));
                ui.add_space(16.0);
                let answer = Actions::new("Done").without_cancel().show(ui, pal);
                answer.map(|answer| (answer, Decision::Discard))
            }
            (None, download) => {
                let (tone, words) = match download {
                    Download::Failed => (Tone::Error, NOT_SAVED),
                    _ => (Tone::Warning, GONE),
                };
                note(ui, pal, tone, words);
                ui.add_space(16.0);
                let saving = matches!(download, Download::Saving(_));
                let actions = Actions::new("Download").cancel("Discard").busy(saving);
                let answer = actions.show(ui, pal);
                answer.map(|answer| (answer, Decision::Save))
            }
        };
        let rest = ui.min_rect().height() - rect.height();
        if (rest - around).abs() > 0.5 {
            ui.data_mut(|data| data.insert_temp(key, rest));
            ctx.request_discard("Clarity: other words around a recording");
            ctx.request_repaint();
        }
        match answer {
            _ if again => Some(Decision::Again),
            Some((ui::Choice::Confirm, decision)) => Some(decision),
            Some((ui::Choice::Cancel, _)) => Some(Decision::Discard),
            None => None,
        }
    });
    if !sheet.dismissed {
        return sheet.inner;
    }
    match (goes.to, &take.download) {
        // The message box shows its picture, and leads back here.
        (Some(_), _) => (!take.reading()).then_some(Decision::Close),
        (None, Download::Saved(_)) => Some(Decision::Discard),
        // It would be lost.
        (None, _) => None,
    }
}

/// A name that leaves room for the other buttons.
fn short(name: &str) -> String {
    const MOST: usize = 24;
    match name.chars().count() > MOST {
        true => name.chars().take(MOST - 1).chain(['…']).collect(),
        false => name.to_owned(),
    }
}

fn picture(ui: &mut Ui, pal: &Palette, rect: Rect, take: &mut Take) {
    let film = &mut take.film;
    match &take.seen {
        Seen::Ready {
            clip,
            player,
            frames,
            still,
        } => {
            let reel = Reel {
                name: "Your recording",
                clip,
                player,
                frames,
                still: still.as_ref().map(|(texture, _)| texture),
            };
            if film.show(ui, pal, rect, reel) {
                player.play();
            }
        }
        Seen::Reading(_) => {
            let middle = Rect::from_center_size(rect.center(), egui::Vec2::splat(24.0));
            ui.scope_builder(egui::UiBuilder::new().max_rect(middle), |ui| {
                spinner(ui, pal, 24.0);
            });
        }
        Seen::Unseen => {
            let line = Rect::from_center_size(rect.center(), vec2(rect.width() - 32.0, 40.0));
            let layout = Layout::centered_and_justified(egui::Direction::TopDown);
            let builder = egui::UiBuilder::new().max_rect(line).layout(layout);
            ui.scope_builder(builder, |ui| {
                let why = "This computer can't play it. You can still send it.";
                ui.add(plain(text(why, 13.0, pal.text)));
            });
        }
    }
}

/// The bar on every page while a recording goes on. True when it is to end.
fn bar(ui: &mut Ui, pal: &Palette, says: &str, muted: bool, runs: bool) -> bool {
    const HEIGHT: f32 = 40.0;
    let frame = egui::Frame::NONE.fill(pal.raised);
    let panel = egui::Panel::top("recording")
        .exact_size(HEIGHT)
        .frame(frame);
    let shown = panel.show(ui, |ui| {
        let line = ui.max_rect().shrink2(vec2(16.0, 0.0));
        let leading = |ui: &mut Ui| {
            let (dot, _) = ui.allocate_exact_size(vec2(10.0, 10.0), Sense::hover());
            ui.painter().circle_filled(dot.center(), 5.0, pal.red);
            ui.add(plain(strong(says, 13.5, pal.text_bright)));
            if muted {
                let words = "You're muted in the call";
                ui.add(plain(text(words, 12.5, pal.text_muted)).truncate());
            }
        };
        let trailing = |ui: &mut Ui| {
            let stop = Button::danger("Stop")
                .icon(Icon::Stop)
                .size(Size::Compact)
                .enabled(runs);
            stop.show(ui, pal).clicked()
        };
        ends(ui, line, leading, trailing).1
    });
    shown.inner
}

/// Every state of a recording, for pictures and tests.
#[cfg(any(test, debug_assertions))]
impl Groups {
    /// Shows one of the scenes that begin with `record`. False when it is none of them.
    pub(super) fn demo_recording(&mut self, ctx: &egui::Context, scene: &str) -> bool {
        use crate::{demo_pictures, film::made_up};
        self.change_demo(|crew| {
            crew.media = Some(clarity_protocol::MediaLimits { size: 50 << 20 });
        });
        self.record_screen(&self.roster()[0], "general");
        let phase = &mut self.recorder.phase;
        phase.apply(Event::List(List::made_up(demo_pictures::sources())));
        if scene == "record" {
            if let Phase::Choosing(_, Picker::Listed(list), _) = phase {
                list.choose(share_picker::DEMO_WINDOW);
            }
            return true;
        }
        let nothing = || Event::Refuse(Why::Problem(RecordingProblem::Screen));
        if scene == "record-failed" {
            phase.apply(nothing());
            return true;
        }
        phase.apply(Event::Open(oneshot::channel().1));
        let milliseconds = 42_000;
        phase.apply(Event::Opened(Tape::Posed(Recording::Running {
            milliseconds,
            bytes: 4 << 20,
            levels: vec![],
        })));
        if scene == "record-muted" {
            self.recorder.microphone = true;
            self.voice.act(CallAct::Mute);
            let muted = clarity_client::voice::VoiceEvent::Muted;
            self.voice.says(ctx, vec![muted]);
            return true;
        }
        if scene == "record-running" {
            return true;
        }
        let ended = match scene {
            "record-look" | "record-gone" => Ended::Asked,
            "record-closed" => Ended::SourceClosed,
            _ => return false,
        };
        let clip = made_up();
        let size = clip
            .size()
            .map(|(width, height)| (width as u16, height as u16));
        let mut take = Take::new(
            Recorded {
                file: clip.file().clone(),
                milliseconds: clip.length().as_millis() as u32,
                size,
                bars: vec![],
                ended,
            },
            None,
        );
        let (tell, told) = oneshot::channel();
        let frame = demo_pictures::frame((640, 360), demo_pictures::picture);
        let still = video_file::still(&frame).map(|file| Still {
            file: Arc::new(file),
            image: video_file::image(&frame),
        });
        let _ = tell.send(Some((clip, still)));
        take.seen = Seen::Reading(told);
        take.poll(ctx, &Audio::default());
        phase.apply(Event::Done(take));
        if scene == "record-gone"
            && let Some(home) = self.recorder.home()
        {
            self.chats.recorded(&home.nonce, Ok(None));
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::testing::Bench;
    use clarity_client::clip::PlayerState;

    type P = Phase<&'static str, &'static str, &'static str, &'static str>;
    type E = Event<&'static str, &'static str, &'static str, &'static str>;

    fn home() -> Home {
        Home {
            group: "crew".into(),
            channel: "general".into(),
            nonce: "one".into(),
            largest: 50 << 20,
        }
    }

    fn why() -> Why {
        Why::Problem(RecordingProblem::Screen)
    }

    /// Every state, with an earlier recording where there can be one.
    fn all() -> Vec<P> {
        let mut all = vec![
            P::Off,
            P::Running(home(), "tape"),
            P::Ending(home(), "tape"),
            P::Look(home(), "take"),
            P::Over(home(), End::Nothing),
            P::Over(home(), End::Kept("take")),
            P::Over(home(), End::Sent("take")),
        ];
        for earlier in [None, Some("earlier")] {
            all.extend([
                P::Choosing(home(), Picker::Asked, earlier),
                P::Choosing(home(), Picker::Listed("list"), earlier),
                P::Choosing(home(), Picker::Opening("list", "ticket"), earlier),
                P::Starting(home(), "tape", earlier),
                P::Failed(home(), why(), earlier),
            ]);
        }
        all
    }

    fn after(mut phase: P, event: E) -> P {
        phase.apply(event);
        phase
    }

    #[test]
    fn a_recording_goes_from_the_choice_to_the_conversation() {
        let mut phase = P::Off;
        for (event, next) in [
            (E::Record(home()), P::Choosing(home(), Picker::Asked, None)),
            (
                E::List("list"),
                P::Choosing(home(), Picker::Listed("list"), None),
            ),
            (
                E::List("again"),
                P::Choosing(home(), Picker::Listed("again"), None),
            ),
            (
                E::Open("ticket"),
                P::Choosing(home(), Picker::Opening("again", "ticket"), None),
            ),
            (E::Opened("tape"), P::Starting(home(), "tape", None)),
            (E::Began, P::Running(home(), "tape")),
            (E::Stop, P::Ending(home(), "tape")),
            (E::Done("take"), P::Look(home(), "take")),
            (E::Send, P::Over(home(), End::Sent("take"))),
        ] {
            phase.apply(event);
            assert_eq!(phase, next);
        }
        assert_eq!(phase.over(), Some((home(), End::Sent("take"))));
        assert_eq!(phase, P::Off);
        assert_eq!(phase.over(), None, "it is told once");
    }

    /// The look at one that is there, and the message about one that is not.
    fn asks_what_next(failed: bool) -> Bench<ScreenRecorder> {
        let clip = crate::film::made_up();
        let recorded = Recorded {
            file: clip.file().clone(),
            milliseconds: 1_000,
            size: None,
            bars: vec![],
            ended: Ended::Asked,
        };
        let mut take = Take::new(recorded, None);
        let (tell, told) = oneshot::channel();
        let _ = tell.send(Some((clip, None)));
        take.seen = Seen::Reading(told);
        let recorder = ScreenRecorder {
            phase: match failed {
                true => Phase::Failed(home(), why(), None),
                false => Phase::Look(home(), take),
            },
            microphone: true,
            ..Default::default()
        };
        let mut bench = Bench::new(recorder, |ui, recorder| {
            let ctx = ui.ctx().clone();
            recorder.drive(&ctx, None, &Audio::default());
            let goes = Goes {
                to: Some("#general"),
                audience: "",
                call: false,
            };
            recorder.sheet(&ctx, &Palette::clarity(), &mut Recent::default(), goes);
        });
        bench.step(vec![]);
        bench
    }

    #[test]
    fn the_microphone_is_off_again_for_the_next_recording() {
        for (failed, button) in [(false, "Record again"), (true, "Try again")] {
            let mut bench = asks_what_next(failed);
            bench.click(button);
            assert!(matches!(bench.state.phase, Phase::Choosing(..)));
            assert!(!bench.state.microphone, "after {button}");
        }
    }

    #[test]
    fn a_recording_pauses_when_its_window_goes_into_the_tray() {
        let mut bench = asks_what_next(false);
        let plays = |bench: &Bench<ScreenRecorder>| {
            let Phase::Look(_, take) = &bench.state.phase else {
                panic!("the look is closed")
            };
            let Seen::Ready { player, .. } = &take.seen else {
                panic!("it was not read")
            };
            matches!(
                player.state(),
                PlayerState::Playing | PlayerState::Waiting { plays: true }
            )
        };
        bench.focus("Play");
        bench.key(egui::Key::Enter);
        assert!(plays(&bench));
        bench.hidden = true;
        bench.step(vec![]);
        assert!(!plays(&bench));
    }

    #[test]
    fn a_recording_that_comes_back_is_looked_at_again() {
        let back = after(P::Off, E::Back(home(), "take"));
        assert_eq!(back, P::Look(home(), "take"));
    }

    #[test]
    fn closing_the_look_keeps_the_recording() {
        let closed = after(P::Look(home(), "take"), E::Close);
        assert_eq!(closed, P::Over(home(), End::Kept("take")));
    }

    #[test]
    fn a_recording_that_ends_by_itself_is_kept_wherever_it_was() {
        for phase in [
            P::Starting(home(), "tape", Some("earlier")),
            P::Running(home(), "tape"),
            P::Ending(home(), "tape"),
        ] {
            assert_eq!(after(phase, E::Done("take")), P::Look(home(), "take"));
        }
    }

    #[test]
    fn the_earlier_recording_stays_until_the_next_one_runs() {
        let again = after(P::Look(home(), "take"), E::Again);
        assert_eq!(again, P::Choosing(home(), Picker::Asked, Some("take")));
        let kept = P::Look(home(), "take");
        assert_eq!(after(again, E::Close), kept);
        let starting = || P::Starting(home(), "tape", Some("take"));
        assert_eq!(after(starting(), E::Stop), kept);
        let failed = after(starting(), E::Refuse(why()));
        assert_eq!(failed, P::Failed(home(), why(), Some("take")));
        assert_eq!(after(failed, E::Close), kept);
        assert_eq!(starting().kept(), Some(&"take"));
        assert_eq!(after(starting(), E::Began).kept(), None);
    }

    #[test]
    fn what_fails_says_why_and_can_be_tried_again() {
        for phase in [
            P::Choosing(home(), Picker::Listed("list"), None),
            P::Choosing(home(), Picker::Opening("list", "ticket"), None),
            P::Starting(home(), "tape", None),
            P::Running(home(), "tape"),
            P::Ending(home(), "tape"),
        ] {
            let failed = after(phase, E::Refuse(why()));
            assert_eq!(failed, P::Failed(home(), why(), None));
        }
        let failed = || P::Failed(home(), why(), None);
        let again = P::Choosing(home(), Picker::Asked, None);
        assert_eq!(after(failed(), E::Again), again);
        assert_eq!(after(failed(), E::Close), P::Over(home(), End::Nothing));
        for phase in [again, P::Starting(home(), "tape", None)] {
            let event = match phase {
                P::Starting(..) => E::Stop,
                _ => E::Close,
            };
            assert_eq!(after(phase, event), P::Over(home(), End::Nothing));
        }
    }

    #[test]
    fn whatever_goes_on_can_be_discarded_and_its_place_is_free_again() {
        for phase in all() {
            let was = format!("{phase:?}");
            let discarded = after(phase, E::Discard);
            match was.as_str() {
                "Off" => assert_eq!(discarded, P::Off),
                _ if was.contains("Over") => assert_eq!(format!("{discarded:?}"), was),
                _ => assert_eq!(discarded, P::Over(home(), End::Nothing), "{was}"),
            }
        }
    }

    #[test]
    fn what_comes_too_late_changes_nothing() {
        let other = Home {
            nonce: "two".into(),
            ..home()
        };
        for phase in all() {
            let was = format!("{phase:?}");
            let stays = |event: E| {
                let mut phase = all().into_iter().find(|it| format!("{it:?}") == was);
                let phase = phase.as_mut().expect("one of them");
                phase.apply(event);
                assert_eq!(format!("{phase:?}"), was);
            };
            if phase != P::Off {
                stays(E::Record(other.clone()));
                stays(E::Back(other.clone(), "late"));
            }
            if !matches!(phase, P::Choosing(..)) {
                stays(E::List("late"));
                stays(E::Open("late"));
                stays(E::Opened("late"));
            }
            if !matches!(phase, P::Starting(..)) {
                stays(E::Began);
            }
            if !matches!(phase, P::Starting(..) | P::Running(..)) {
                stays(E::Stop);
            }
            if !matches!(phase, P::Starting(..) | P::Running(..) | P::Ending(..)) {
                stays(E::Done("late"));
            }
            if !matches!(phase, P::Look(..)) {
                stays(E::Send);
            }
            if !matches!(phase, P::Look(..) | P::Failed(..)) {
                stays(E::Again);
            }
        }
    }
}
