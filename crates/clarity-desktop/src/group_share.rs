// Sharing your own screen in a call: the choice and what follows from it.
// `drive` runs every frame, on any screen. The picker is a sheet, so it can
// open over any of them, and `view` draws it. An example includes this file,
// which rules out `//!`.
use crate::{
    share_check::Gap,
    share_picker::{self, Ask, Helper, List, Recent, Ticket},
    share_sound::{Apps, Sound},
    theme::Palette,
    ui::Motion,
};
use clarity_client::{
    CaptureError, FrameSink, SourceConfig,
    audio_apps::AudioApplication,
    call_sharing_gap,
    voice::{
        ScreenEncoding, ShareAudio, ShareNotice, ShareStatus, VoiceCommand, share_applications,
    },
};
#[cfg(any(test, debug_assertions))]
use clarity_client::{SharingGap, VideoFrame};
use clarity_identity::CaptureProfile;
use std::mem::discriminant;
use tokio::sync::{oneshot, watch};

#[path = "group_share_picker.rs"]
mod view;

/// Your own screen, as pages show it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Share {
    Off,
    /// The last try did not work, and nothing is shared.
    Failed,
    /// The share ended with this.
    Gone(Loss),
    /// The picker is open, and nothing is shared yet.
    Choosing,
    Starting,
    Live,
    Paused,
    /// Something else is about to take over. Until then the call sees what
    /// it saw.
    Changing,
    Stopping,
}

/// What a share can lose, and end with although nobody stopped it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Loss {
    /// What was shared was closed.
    Source,
    /// The connection to the call.
    Connection,
}

impl Share {
    /// The call sees this screen, or is about to.
    pub fn on(self) -> bool {
        match self {
            Self::Off | Self::Failed | Self::Gone(_) | Self::Choosing => false,
            Self::Starting | Self::Live | Self::Paused | Self::Changing | Self::Stopping => true,
        }
    }

    /// The picker can open for a first source.
    pub fn may_start(self) -> bool {
        matches!(self, Self::Off | Self::Failed | Self::Gone(_))
    }
}

/// Whether others see a screen right now. The sidebar, the tiles and the title
/// bar all ask this, so they never disagree. Draw it with `share_pill`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OnAir {
    No,
    Live,
    /// It is still shared, but shows nothing new.
    Paused,
}

/// The app whose sound goes along with a source.
///
/// `plays` says whether the others can hear it. True from the start, because
/// the worker shares nothing with the sound of an app that has ended. After
/// that the last look that worked decides. Only the stream that is captured
/// counts, so an app that was started again is another one. The looks end with
/// the source.
#[derive(Clone)]
struct Along {
    app: AudioApplication,
    plays: watch::Receiver<bool>,
}

impl Along {
    /// Without a `helper` nobody looks.
    fn new(
        app: AudioApplication,
        helper: Option<Helper>,
        look: impl Fn() -> Option<Vec<AudioApplication>> + Clone + Send + 'static,
    ) -> Self {
        let (told, plays) = watch::channel(true);
        let along = Self { app, plays };
        let Some((rt, ctx)) = helper else {
            return along;
        };
        let (app, wake) = (along.app.clone(), ctx.clone());
        rt.spawn(async move {
            loop {
                tokio::select! {
                    biased;
                    _ = told.closed() => return,
                    _ = tokio::time::sleep(LOOK) => {}
                }
                let look = tokio::task::spawn_blocking(look.clone());
                let Ok(Some(apps)) = look.await else {
                    continue;
                };
                let now = apps.iter().any(|it| it.same_stream(&app));
                if told.send_if_modified(|plays| std::mem::replace(plays, now) != now) {
                    wake.request_repaint();
                }
            }
        });
        along
    }
}

/// How often. The worker looks as often whether the source is still there.
const LOOK: std::time::Duration = std::time::Duration::from_secs(2);

/// What is shared, or about to be.
#[derive(Clone)]
struct Source {
    /// As its picker calls it. Not every system tells.
    name: Option<String>,
    sound: Option<Along>,
    /// Small pictures of it for as long as it is captured.
    frames: FrameSink,
    /// The newest of them that was shown.
    picture: Motion,
}

impl Source {
    fn named(name: Option<&str>) -> Self {
        Self {
            name: name.map(str::to_owned),
            sound: None,
            frames: FrameSink::default(),
            picture: Motion::default(),
        }
    }
}

/// What the call sees of this computer.
#[cfg_attr(test, derive(Clone, Debug, PartialEq))]
enum Shown {
    Nothing,
    Live(Source),
    Paused(Source),
}

impl Shown {
    /// The same source after this status.
    fn after(self, status: ShareStatus) -> Self {
        use ShareStatus as S;
        match (self, status) {
            (Self::Live(source) | Self::Paused(source), S::Live(_)) => Self::Live(source),
            (Self::Live(source) | Self::Paused(source), S::Paused(_)) => Self::Paused(source),
            (_, S::Idle | S::Stopping | S::Failed) => Self::Nothing,
            (shown, _) => shown,
        }
    }

    fn any(&self) -> bool {
        !matches!(self, Self::Nothing)
    }

    fn source(&self) -> Option<&Source> {
        match self {
            Self::Nothing => None,
            Self::Live(source) | Self::Paused(source) => Some(source),
        }
    }
}

/// The open picker. The receiver of what was chosen is the ticket, which alone
/// can submit a source.
#[cfg_attr(test, derive(Debug, PartialEq))]
enum Picker<P, L> {
    /// Nobody has looked yet what there is.
    Asked,
    Listed(L),
    /// What was chosen in the list is on its way. Where the desktop has a
    /// picker of its own, that one is open now.
    Opening {
        ticket: P,
        source: Source,
        list: L,
    },
    Missing(Gap),
}

/// Your screen in one call, from the choice to the end of it.
///
/// ```text
/// Settled | Failed | Gone  --choose-->        Picking, over what the call sees
/// Picking   --cancelled-->                    Settled
/// Picking   --not available-->                Failed
/// Picking   --source opened-->                Sent to the worker
/// Sent      --starting | changing-->          Opening
/// Opening   --live-->                         Settled, with the new source
/// Opening   --not changed-->                  Failed, with the source before it
/// Settled | Failed  --live | paused-->        Settled, after a pause or resume
/// Settled | Failed  --source gone-->          Gone
/// any that shares or is about to  --connection lost-->  Gone
/// Failed | Gone     --dismiss-->              Settled, once the user has read it
/// any that shares or is about to  --stop-->   Stopping
/// Stopping  --idle | connection lost-->       Settled, with nothing
/// any       --failed-->                       Failed, with nothing
/// ```
///
/// And while it is Picking, see [`Picker`]:
///
/// ```text
/// Asked | Listed    --list-->                 Listed, again after another look
/// Listed            --open-->                 Opening, with a ticket
/// any               --nothing can share-->    Missing, until it is closed
/// ```
///
/// - Choosing changes nothing here, only the button that shares it opens it,
///   see [`List`]. And nothing changes for the call until the worker has the
///   next source on, so giving up or a source that does not open leaves the
///   share as it was. Every state says what the call sees meanwhile.
/// - Each source needs a new ticket. A late answer finds its state gone.
/// - The list goes away with the picker, and with it whatever still makes
///   pictures for it.
/// - Losing the source while the picker is open only empties what is behind
///   the picker.
/// - Sent ends with the worker's own answer to the request, so an earlier
///   pause or resume can't pass for it.
/// - Nothing is shared again by itself. A lost connection ends the share and
///   closes the picker, with any ticket. How this or an earlier share ended is
///   told until it was read, however often the connection is lost.
/// - Leaving or another channel drops all of it. No terminal state.
#[cfg_attr(test, derive(Debug, PartialEq))]
enum Phase<P, L> {
    Settled(Shown),
    /// The last try did not work.
    Failed(Shown),
    Gone(Loss),
    Picking(Picker<P, L>, Shown),
    Sent(Source, Shown),
    Opening(Source, Shown),
    Stopping,
}

impl<P, L> Default for Phase<P, L> {
    fn default() -> Self {
        Self::Settled(Shown::Nothing)
    }
}

enum Event<P, L> {
    Choose,
    /// What there is to share.
    List(L),
    /// What was chosen is to be shared.
    Open(P, Source),
    Cancel,
    /// What was chosen is not there or can't be captured.
    Unavailable,
    /// Nothing can be.
    Missing(Gap),
    Submit,
    Stop,
    Dismiss,
    /// The connection to the call is lost.
    Interrupt,
    Status(ShareStatus),
    Notice(ShareNotice),
}

impl<P, L> Phase<P, L> {
    fn apply(&mut self, event: Event<P, L>) {
        use Event::*;
        use ShareNotice as N;
        use ShareStatus as S;
        *self = match (std::mem::take(self), event) {
            (told @ (Self::Failed(Shown::Nothing) | Self::Gone(_)), Interrupt) => told,
            (state, Interrupt) => match state.shown().any() || state.next().is_some() {
                true => Self::Gone(Loss::Connection),
                false => Self::default(),
            },

            (Self::Settled(shown) | Self::Failed(shown), Choose) => {
                Self::Picking(Picker::Asked, shown)
            }
            (Self::Gone(_), Choose) => Self::Picking(Picker::Asked, Shown::Nothing),
            (Self::Failed(shown), Dismiss) => Self::Settled(shown),
            (Self::Gone(_), Dismiss) => Self::Settled(Shown::Nothing),
            (Self::Picking(picker, shown), event) => Self::pick(picker, shown, event),

            // The worker's answer to the request, and how that went.
            (Self::Sent(next, _), Status(S::Starting)) => Self::Opening(next, Shown::Nothing),
            (Self::Sent(next, shown), Status(S::Changing(_))) => Self::Opening(next, shown),
            (Self::Opening(next, _), Status(S::Live(_))) => Self::Settled(Shown::Live(next)),
            (Self::Opening(_, shown), Notice(N::NotChanged)) => Self::Failed(shown),
            (_, Status(S::Failed)) => Self::Failed(Shown::Nothing),

            (Self::Sent(..) | Self::Opening(..), Stop) => Self::Stopping,
            (Self::Settled(shown) | Self::Failed(shown), Stop | Status(S::Stopping))
                if shown.any() =>
            {
                Self::Stopping
            }
            (Self::Opening(..) | Self::Stopping, Status(S::Idle)) => Self::Settled(Shown::Nothing),

            (Self::Settled(shown) | Self::Failed(shown), Notice(N::SourceGone)) if shown.any() => {
                Self::Gone(Loss::Source)
            }
            (Self::Sent(next, _), Notice(N::SourceGone)) => Self::Sent(next, Shown::Nothing),

            (Self::Settled(shown), Status(status)) => Self::Settled(shown.after(status)),
            (Self::Sent(next, shown), Status(status)) => Self::Sent(next, shown.after(status)),
            // The worker repeats what it does. Only news ends the notice.
            (Self::Failed(shown), Status(status)) => {
                let before = discriminant(&shown);
                let shown = shown.after(status);
                match discriminant(&shown) == before {
                    true => Self::Failed(shown),
                    false => Self::Settled(shown),
                }
            }
            (state, _) => state,
        }
    }

    /// While the picker is open.
    fn pick(picker: Picker<P, L>, shown: Shown, event: Event<P, L>) -> Self {
        use Event::*;
        match (picker, event) {
            (Picker::Asked | Picker::Listed(_), List(list)) => {
                Self::Picking(Picker::Listed(list), shown)
            }
            (Picker::Listed(list), Open(ticket, source)) => {
                let opening = Picker::Opening {
                    ticket,
                    source,
                    list,
                };
                Self::Picking(opening, shown)
            }
            (Picker::Opening { source, .. }, Submit) => Self::Sent(source, shown),
            (_, Missing(gap)) => Self::Picking(Picker::Missing(gap), shown),
            (_, Cancel) => Self::Settled(shown),
            (_, Unavailable) => Self::Failed(shown),
            (_, Stop) if shown.any() => Self::Stopping,
            (picker, Status(status)) => Self::Picking(picker, shown.after(status)),
            (picker, Notice(ShareNotice::SourceGone)) => Self::Picking(picker, Shown::Nothing),
            (picker, _) => Self::Picking(picker, shown),
        }
    }

    /// What the call sees now.
    fn shown(&self) -> &Shown {
        match self {
            Self::Settled(shown)
            | Self::Failed(shown)
            | Self::Picking(_, shown)
            | Self::Sent(_, shown)
            | Self::Opening(_, shown) => shown,
            Self::Gone(_) | Self::Stopping => &Shown::Nothing,
        }
    }

    /// What is about to be shared instead.
    fn next(&self) -> Option<&Source> {
        match self {
            Self::Sent(next, _) | Self::Opening(next, _) => Some(next),
            _ => None,
        }
    }

    /// Whoever has a picture that others see moving, or will see first.
    fn moving(&mut self) -> Option<&mut Source> {
        let (shown, next) = match self {
            Self::Settled(shown) | Self::Failed(shown) | Self::Picking(_, shown) => (shown, None),
            Self::Sent(next, shown) | Self::Opening(next, shown) => (shown, Some(next)),
            Self::Gone(_) | Self::Stopping => return None,
        };
        match shown {
            Shown::Nothing => next,
            Shown::Live(source) => Some(source),
            // It stands still for the others too.
            Shown::Paused(source) => Some(source).filter(|it| it.picture.texture().is_none()),
        }
    }
}

#[derive(Default)]
pub(super) struct Controls {
    phase: Phase<Ticket, List>,
    sound: Sound,
    /// What the picture is good for. As in the settings until it is picked for
    /// this call.
    profile: Option<CaptureProfile>,
    encoding: ScreenEncoding,
}

impl Controls {
    /// The picker covers the page, so what it stands over is told as it is.
    pub(super) fn state(&self) -> Share {
        let next = self.phase.next().is_some();
        match (&self.phase, self.phase.shown()) {
            (Phase::Stopping, _) => Share::Stopping,
            (Phase::Gone(loss), _) => Share::Gone(*loss),
            (_, Shown::Nothing) if next => Share::Starting,
            (_, _) if next => Share::Changing,
            (_, Shown::Live(_)) => Share::Live,
            (_, Shown::Paused(_)) => Share::Paused,
            (Phase::Failed(_), Shown::Nothing) => Share::Failed,
            (Phase::Picking(..), Shown::Nothing) => Share::Choosing,
            (_, Shown::Nothing) => Share::Off,
        }
    }

    /// What the others see of it now, whatever comes next.
    pub(super) fn on_air(&self) -> OnAir {
        match self.phase.shown() {
            Shown::Nothing => OnAir::No,
            Shown::Live(_) => OnAir::Live,
            Shown::Paused(_) => OnAir::Paused,
        }
    }

    /// What is shared, or what is about to be.
    pub(super) fn source(&self) -> Option<&str> {
        let source = self.phase.next().or(self.phase.shown().source())?;
        source.name.as_deref()
    }

    /// The app whose sound goes along with it, as people know it. None once
    /// that plays nothing any more.
    pub(super) fn sound(&self) -> Option<String> {
        let source = self.phase.next().or(self.phase.shown().source())?;
        let along = source.sound.as_ref().filter(|it| *it.plays.borrow())?;
        Some(along.app.display_name())
    }

    /// What the others see, or will see first. None before the first picture.
    pub(super) fn picture(&self) -> Option<&egui::TextureHandle> {
        let source = self.phase.shown().source().or(self.phase.next())?;
        source.picture.texture()
    }

    /// Takes the newest picture. Call it in the window that shows it and only
    /// then, because nothing is made of a picture that nobody takes.
    pub(super) fn refresh(&mut self, ctx: &egui::Context) {
        if let Some(source) = self.phase.moving() {
            source.picture.refresh(ctx, &source.frames);
        }
    }

    /// Another source could not take over, so the one before it is still on.
    pub(super) fn kept(&self) -> bool {
        matches!(&self.phase, Phase::Failed(shown) if shown.any())
    }

    pub(super) fn update(&mut self, status: ShareStatus) {
        self.phase.apply(Event::Status(status));
    }

    pub(super) fn notice(&mut self, notice: ShareNotice) {
        self.phase.apply(Event::Notice(notice));
    }

    /// Capture is running or about to. Paused still holds the source.
    pub(super) fn active(&self) -> bool {
        self.state().on() && !matches!(self.phase, Phase::Stopping)
    }

    /// Opens the picker, for a first source or for another one.
    pub(super) fn choose(&mut self) {
        let shared = self.phase.shown().source();
        let along = shared.and_then(|source| source.sound.as_ref());
        self.sound = Sound::wanting(along.map(|it| it.app.clone()));
        self.phase.apply(Event::Choose);
    }

    pub(super) fn pause(&mut self, pause: bool) -> Option<VoiceCommand> {
        let can = match self.state() {
            Share::Live => pause,
            Share::Paused => !pause,
            _ => false,
        };
        can.then_some(VoiceCommand::PauseShare(pause))
    }

    pub(super) fn stop(&mut self) -> Option<VoiceCommand> {
        if !self.active() {
            return None;
        }
        self.sound = Sound::default();
        self.phase.apply(Event::Stop);
        Some(VoiceCommand::StopShare)
    }

    /// The user has read how the last try or the share ended.
    pub(super) fn dismiss(&mut self) {
        self.phase.apply(Event::Dismiss);
    }

    /// The connection to the call is lost. What was chosen for the next share
    /// goes too, as in a new call.
    pub(super) fn interrupted(&mut self) {
        let mut phase = std::mem::take(&mut self.phase);
        phase.apply(Event::Interrupt);
        *self = Self {
            phase,
            ..Default::default()
        };
    }

    fn cancel(&mut self) {
        self.sound = Sound::default();
        self.phase.apply(Event::Cancel);
    }

    fn unavailable(&mut self) {
        self.sound = Sound::default();
        self.phase.apply(Event::Unavailable);
    }

    /// Takes the answers of the pickers. A source that opened is submitted.
    pub(super) fn drive(
        &mut self,
        ctx: &egui::Context,
        helper: Option<Helper>,
    ) -> Option<VoiceCommand> {
        self.sound.poll();
        let Phase::Picking(Picker::Opening { ticket, source, .. }, _) = &mut self.phase else {
            return None;
        };
        let result = match ticket.try_recv() {
            Ok(result) => result,
            Err(oneshot::error::TryRecvError::Empty) => return None,
            Err(oneshot::error::TryRecvError::Closed) => {
                self.unavailable();
                return None;
            }
        };
        ctx.request_repaint();
        match result {
            Ok(opened) => {
                let frames = source.frames.clone();
                let app = std::mem::take(&mut self.sound).selection().cloned();
                let along = |app| Along::new(app, helper, share_applications);
                source.sound = app.clone().map(along);
                self.phase.apply(Event::Submit);
                Some(VoiceCommand::Share {
                    source: Box::new(SourceConfig::Previewed(Box::new(opened), frames)),
                    encoding: self.encoding,
                    motion: self.profile == Some(CaptureProfile::Motion),
                    audio: app.map_or(ShareAudio::Off, ShareAudio::Application),
                })
            }
            Err(CaptureError::Cancelled) => {
                self.cancel();
                None
            }
            Err(CaptureError::Unavailable) => {
                self.sound = Sound::default();
                self.phase.apply(Event::Missing(Gap::Desktop));
                None
            }
            Err(CaptureError::Failed(_)) => {
                self.unavailable();
                None
            }
        }
    }

    /// The picker, while it is open. Without a `helper` nothing of this
    /// computer is looked at. `usual` is what the settings say a picture is
    /// good for.
    pub(super) fn sheet(
        &mut self,
        ctx: &egui::Context,
        pal: &Palette,
        helper: Option<Helper>,
        usual: CaptureProfile,
        recent: &mut Recent,
    ) {
        if let Some(helper) = helper
            && self.should_look(ctx)
        {
            self.look(helper, recent);
        }
        if let Phase::Picking(Picker::Listed(list) | Picker::Opening { list, .. }, _) =
            &mut self.phase
            && let Some(gap) = list.take_news(ctx)
        {
            self.phase.apply(Event::Missing(Gap::Part(gap)));
        }
        let Phase::Picking(picker, shown) = &mut self.phase else {
            return;
        };
        let (list, opening) = match picker {
            Picker::Asked => (None, false),
            Picker::Listed(list) => (Some(list), false),
            Picker::Opening { list, .. } => (Some(list), true),
            Picker::Missing(gap) => {
                if share_picker::missing(ctx, pal, gap) {
                    self.cancel();
                }
                return;
            }
        };
        let how = view::How {
            sound: &mut self.sound,
            profile: self.profile.get_or_insert(usual),
            encoding: &mut self.encoding,
        };
        let first = matches!(shown, Shown::Nothing);
        let options = |ui: &mut egui::Ui| view::options(ui, pal, how, first);
        match share_picker::show(ctx, pal, &view::words(shown), list, opening, options) {
            Some(Ask::Close) => self.cancel(),
            Some(Ask::Again) => {
                if let Some(helper) = helper {
                    self.look(helper, recent);
                }
            }
            Some(Ask::Share) => self.open(helper, recent),
            None => {}
        }
    }

    fn should_look(&self, ctx: &egui::Context) -> bool {
        match &self.phase {
            Phase::Picking(Picker::Asked, _) => true,
            Phase::Picking(Picker::Listed(_), _) => share_picker::came_back(ctx),
            _ => false,
        }
    }

    /// Finds out what there is to share, and which apps play sound.
    fn look(&mut self, helper: Helper, recent: &Recent) {
        let list = match &self.phase {
            Phase::Picking(Picker::Listed(before), _) => before.again(helper, recent),
            _ => List::find(helper, recent, call_sharing_gap),
        };
        self.phase.apply(Event::List(list));
        self.sound.look(helper);
    }

    /// Opens what was chosen.
    fn open(&mut self, helper: Option<Helper>, recent: &mut Recent) {
        let Phase::Picking(Picker::Listed(list), _) = &mut self.phase else {
            return;
        };
        let Some(chosen) = list.confirm(recent) else {
            // It is gone, and the list has to show what there is now.
            if let Some(helper) = helper {
                self.look(helper, recent);
            }
            return;
        };
        let Some((name, ticket)) = chosen.open(helper) else {
            return;
        };
        let source = Source::named(name.as_deref());
        self.phase.apply(Event::Open(ticket, source));
    }
}

/// A share that is made up, for the demo and for tests.
#[cfg(any(test, debug_assertions))]
pub enum Posed {
    /// This is shared, with the sound of this app.
    Live(&'static str, &'static str, VideoFrame),
    /// The picker, over whatever is shared. The first things in it look like
    /// this.
    Picking(Vec<VideoFrame>),
    /// The picker with nothing in it.
    Empty,
    /// This is chosen in the picker.
    Chosen(&'static str),
    /// It is to be shared, and has opened if there is a picture of it.
    Opening(&'static str, Option<VideoFrame>),
    /// Nothing can be shared here.
    Missing(SharingGap),
}

#[cfg(any(test, debug_assertions))]
impl Controls {
    pub(super) fn pose(&mut self, posed: Posed) {
        let shared = |name, picture| {
            let source = Source::named(Some(name));
            source.frames.put(picture);
            source
        };
        let app = |serial, label: &str| AudioApplication {
            serial,
            binary: Some(label.into()),
            label: label.into(),
        };
        match posed {
            Posed::Live(name, sound, picture) => {
                let source = Source {
                    sound: Some(Along::new(app(2, sound), None, || None)),
                    ..shared(name, picture)
                };
                self.phase = Phase::Settled(Shown::Live(source));
            }
            Posed::Picking(pictures) => {
                self.choose();
                self.phase.apply(Event::List(List::made_up(pictures)));
                self.sound.apps = Apps::Found(vec![app(1, "Browser"), app(2, "Music")]);
            }
            Posed::Empty => {
                self.choose();
                self.phase.apply(Event::List(List::empty()));
            }
            Posed::Chosen(name) => {
                if let Phase::Picking(Picker::Listed(list), _) = &mut self.phase {
                    list.choose(name);
                }
            }
            Posed::Opening(name, picture) => {
                self.pose(Posed::Chosen(name));
                let (tx, rx) = oneshot::channel();
                let source = match picture {
                    Some(picture) => {
                        let _ = tx.send(Ok(SourceConfig::Idle));
                        shared(name, picture)
                    }
                    None => {
                        // The answer never comes.
                        std::mem::forget(tx);
                        Source::named(Some(name))
                    }
                };
                self.phase.apply(Event::Open(rx, source));
            }
            Posed::Missing(gap) => {
                self.choose();
                self.phase.apply(Event::Missing(Gap::Part(gap)));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use Event::{
        Cancel, Choose, Dismiss, Interrupt, Missing, Notice, Open, Status, Stop, Submit,
        Unavailable,
    };
    use ShareStatus as S;
    use clarity_client::{SyntheticSource, VideoCodecId};
    use std::sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering::Relaxed},
    };

    /// These tests tell sources apart by their names.
    impl PartialEq for Source {
        fn eq(&self, other: &Self) -> bool {
            self.name == other.name
        }
    }

    impl std::fmt::Debug for Source {
        fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            self.name.fmt(f)
        }
    }

    /// Without a real ticket or list, which are told apart by numbers.
    type P = Phase<u8, u8>;

    fn source(name: &str) -> Source {
        Source::named(Some(name))
    }

    fn live(name: &str) -> Shown {
        Shown::Live(source(name))
    }

    fn paused(name: &str) -> Shown {
        Shown::Paused(source(name))
    }

    fn asked(shown: Shown) -> P {
        Phase::Picking(Picker::Asked, shown)
    }

    fn listed(list: u8, shown: Shown) -> P {
        Phase::Picking(Picker::Listed(list), shown)
    }

    fn opening((ticket, name, list): (u8, &str, u8), shown: Shown) -> P {
        let picker = Picker::Opening {
            ticket,
            source: source(name),
            list,
        };
        Phase::Picking(picker, shown)
    }

    fn missing(shown: Shown) -> P {
        Phase::Picking(Picker::Missing(Gap::Desktop), shown)
    }

    fn controls(phase: Phase<Ticket, List>) -> Controls {
        Controls {
            phase,
            ..Default::default()
        }
    }

    type Answer = oneshot::Sender<Result<SourceConfig, CaptureError>>;

    /// "B" was chosen and is about to open.
    fn waiting(shown: Shown) -> (Answer, Controls) {
        let (tx, rx) = oneshot::channel();
        let list = List::patterns();
        let mut controls = controls(Phase::Picking(Picker::Listed(list), shown));
        controls.phase.apply(Open(rx, source("B")));
        (tx, controls)
    }

    const LIVE: ShareStatus = S::Live(VideoCodecId::Av1);
    const PAUSED: ShareStatus = S::Paused(VideoCodecId::Av1);
    const CHANGING: ShareStatus = S::Changing(VideoCodecId::Av1);
    const CLOSED: P = Phase::Gone(Loss::Source);
    const CUT_OFF: P = Phase::Gone(Loss::Connection);

    #[test]
    fn a_notice_that_was_read_leaves_what_is_shared_alone() {
        for (told, read) in [
            (P::Failed(Shown::Nothing), P::Settled(Shown::Nothing)),
            (P::Failed(live("A")), P::Settled(live("A"))),
            (CLOSED, P::Settled(Shown::Nothing)),
            (CUT_OFF, P::Settled(Shown::Nothing)),
            (P::Settled(live("A")), P::Settled(live("A"))),
            (P::Stopping, P::Stopping),
            (
                P::Opening(source("B"), Shown::Nothing),
                P::Opening(source("B"), Shown::Nothing),
            ),
            (asked(live("A")), asked(live("A"))),
        ] {
            let mut phase = told;
            phase.apply(Dismiss);
            assert_eq!(phase, read);
        }
    }

    #[test]
    fn new_call_uses_auto_without_app_audio() {
        let controls = Controls::default();
        assert_eq!(controls.encoding, ScreenEncoding::Auto);
        assert!(controls.sound.selection().is_none());
    }

    fn application() -> AudioApplication {
        AudioApplication {
            serial: 42,
            binary: Some("media".into()),
            label: "Music".into(),
        }
    }

    fn found(apps: impl Into<Vec<AudioApplication>>) -> Apps {
        Apps::Found(apps.into())
    }

    /// Another app, or another stream of the same one.
    fn other(serial: u64, binary: &str) -> AudioApplication {
        AudioApplication {
            serial,
            binary: Some(binary.into()),
            label: "Another song".into(),
        }
    }

    #[test]
    fn a_sound_is_said_to_go_along_only_while_its_app_plays() {
        let (told, plays) = watch::channel(true);
        let app = application();
        let shared = Source {
            sound: Some(Along { app, plays }),
            ..source("A")
        };
        let mut controls = controls(Phase::Settled(Shown::Live(shared)));
        let music = Some("Music (media)");
        for (plays, said) in [(true, music), (false, None), (true, music), (false, None)] {
            told.send_replace(plays);
            assert_eq!(controls.sound().as_deref(), said);
        }
        // The next picker still looks for it, and says that it has ended.
        controls.choose();
        assert_eq!(controls.sound.wanted, Some(application()));
        assert_eq!(controls.sound(), None);
    }

    #[tokio::test(start_paused = true)]
    async fn the_app_that_goes_along_is_looked_for_until_its_source_is_gone() {
        let playing = Arc::new(Mutex::new(None));
        let there = playing.clone();
        let look = move || there.lock().expect("what plays").clone();
        let (ctx, woken) = (egui::Context::default(), Arc::new(AtomicBool::new(false)));
        let wakes = woken.clone();
        ctx.set_request_repaint_callback(move |_| wakes.store(true, Relaxed));
        let helper = (&tokio::runtime::Handle::current(), &ctx);
        let along = Along::new(application(), Some(helper), look);
        let next_song = AudioApplication {
            label: "Next song".into(),
            ..application()
        };
        let mut news = false;
        for (found, plays) in [
            (None, true),
            (Some(vec![other(43, "browser"), next_song]), true),
            // The number belongs to something else now, and the app to another number.
            (Some(vec![other(42, "game"), other(44, "media")]), false),
            (None, false),
            (Some(vec![]), false),
            (Some(vec![application()]), true),
        ] {
            *playing.lock().expect("what plays") = found;
            tokio::time::sleep(LOOK * 2).await;
            assert_eq!(*along.plays.borrow(), plays);
            news |= !plays;
            assert_eq!(woken.load(Relaxed), news, "only news is drawn");
        }
        drop(along);
        tokio::time::sleep(LOOK).await;
        assert_eq!(Arc::strong_count(&playing), 1, "nobody looks any more");
    }

    #[test]
    fn another_source_keeps_the_sound_that_goes_along_until_something_else_is_chosen() {
        let with_sound = |app: Option<_>| Source {
            sound: app.map(|app| Along::new(app, None, || None)),
            ..source("A")
        };
        for shown in [Shown::Live, Shown::Paused] {
            let shown = shown(with_sound(Some(application())));
            for phase in [Phase::Settled(shown.clone()), Phase::Failed(shown)] {
                let mut controls = controls(phase);
                assert_eq!(controls.sound().as_deref(), Some("Music (media)"));
                controls.choose();
                assert_eq!(controls.sound.wanted, Some(application()));
            }
        }
        for phase in [
            Phase::Settled(Shown::Live(with_sound(None))),
            // Whatever was shared before is over.
            Phase::Settled(Shown::Nothing),
            Phase::Gone(Loss::Source),
        ] {
            let mut controls = controls(phase);
            controls.sound = Sound::wanting(Some(application()));
            controls.choose();
            assert_eq!(controls.sound.wanted, None);
        }
    }

    #[test]
    fn no_source_gets_the_sound_of_a_picker_that_was_closed() {
        let sharing = |phase| Controls {
            phase,
            sound: Sound {
                apps: found([application()]),
                wanted: Some(application()),
            },
            ..Default::default()
        };
        let forgotten = |controls: &Controls| {
            controls.sound.wanted.is_none() && matches!(controls.sound.apps, Apps::Unknown)
        };
        let picking = || Phase::Picking(Picker::Asked, live("A"));
        for end in [Controls::cancel, Controls::unavailable] {
            let mut controls = sharing(picking());
            end(&mut controls);
            assert!(forgotten(&controls));
        }
        let mut controls = sharing(picking());
        assert!(controls.stop().is_some());
        assert!(forgotten(&controls));

        let (answer, waiting) = waiting(live("A"));
        let _ = answer.send(Ok(SourceConfig::Idle));
        let mut controls = sharing(waiting.phase);
        let command = controls.drive(&egui::Context::default(), None);
        assert!(
            matches!(command, Some(VoiceCommand::Share { audio: ShareAudio::Application(app), .. }) if app == application())
        );
        assert!(forgotten(&controls), "it belongs to that source now");
        assert_eq!(controls.state(), Share::Changing);
        controls.update(CHANGING);
        controls.update(LIVE);
        assert_eq!(controls.sound().as_deref(), Some("Music (media)"));
    }

    #[test]
    fn a_picker_that_ends_without_a_source_leaves_the_share_alone() {
        for (answer, kept) in [
            (Some(Err(CaptureError::Cancelled)), false),
            (Some(Err(CaptureError::Failed("no picture".into()))), true),
            (None, true),
        ] {
            let (tx, mut controls) = waiting(live("A"));
            match answer {
                Some(answer) => drop(tx.send(answer)),
                None => drop(tx),
            }
            assert!(controls.drive(&egui::Context::default(), None).is_none());
            assert_eq!(controls.state(), Share::Live);
            assert_eq!(controls.source(), Some("A"));
            assert_eq!(controls.kept(), kept);
        }
    }

    #[test]
    fn a_desktop_that_shows_its_screens_to_no_app_is_not_a_failure_to_try_again() {
        for shown in [Shown::Nothing, live("A")] {
            let (tx, mut controls) = waiting(shown.clone());
            let _ = tx.send(Err(CaptureError::Unavailable));
            assert!(controls.drive(&egui::Context::default(), None).is_none());
            let told = matches!(
                &controls.phase,
                Phase::Picking(Picker::Missing(Gap::Desktop), _)
            );
            assert!(told, "the sheet stays open and says why");
            controls.cancel();
            assert!(!controls.kept());
            let after = match shown.any() {
                true => Share::Live,
                false => Share::Off,
            };
            assert_eq!(controls.state(), after);
        }
    }

    #[test]
    fn a_computer_that_cannot_share_says_so_until_that_is_read() {
        for mut phase in [
            asked(live("A")),
            listed(1, live("A")),
            opening((1, "B", 1), live("A")),
        ] {
            phase.apply(Missing(Gap::Desktop));
            assert_eq!(phase, missing(live("A")));
            for late in [Event::List(2), Open(2, source("B")), Submit] {
                phase.apply(late);
                assert_eq!(phase, missing(live("A")));
            }
            // What the call sees goes on behind it.
            phase.apply(Status(PAUSED));
            assert_eq!(phase, missing(paused("A")));
            phase.apply(Cancel);
            assert_eq!(phase, P::Settled(paused("A")));
        }
    }

    #[test]
    fn a_late_list_does_not_take_back_what_was_chosen() {
        let mut phase = listed(1, Shown::Nothing);
        phase.apply(Event::List(2));
        assert_eq!(phase, listed(2, Shown::Nothing));
        phase.apply(Open(7, source("B")));
        let chosen = || opening((7, "B", 2), Shown::Nothing);
        assert_eq!(phase, chosen());
        for late in [Event::List(3), Open(8, source("C")), Choose] {
            phase.apply(late);
            assert_eq!(phase, chosen());
        }
        // Nothing can be chosen before there is a list, or without a picker.
        for mut phase in [asked(Shown::Nothing), P::default(), CLOSED] {
            let before = format!("{phase:?}");
            phase.apply(Open(8, source("C")));
            phase.apply(Submit);
            assert_eq!(format!("{phase:?}"), before);
        }
    }

    #[test]
    fn the_others_see_what_was_shared_until_the_next_source_is_on() {
        let picking = |shown| Phase::Picking(Picker::Asked, shown);
        for (phase, seen) in [
            (Phase::Settled(Shown::Nothing), OnAir::No),
            (Phase::Settled(live("A")), OnAir::Live),
            (Phase::Settled(paused("A")), OnAir::Paused),
            (Phase::Failed(paused("A")), OnAir::Paused),
            (Phase::Gone(Loss::Source), OnAir::No),
            (picking(live("A")), OnAir::Live),
            (picking(paused("A")), OnAir::Paused),
            (Phase::Sent(source("B"), Shown::Nothing), OnAir::No),
            (Phase::Sent(source("B"), paused("A")), OnAir::Paused),
            (Phase::Opening(source("B"), live("A")), OnAir::Live),
            (Phase::Opening(source("B"), paused("A")), OnAir::Paused),
            (Phase::Stopping, OnAir::No),
        ] {
            let controls = controls(phase);
            assert_eq!(controls.on_air(), seen, "{:?}", controls.state());
        }
    }

    #[test]
    fn stop_ends_only_a_share_that_can_send() {
        let shared = [
            Phase::Settled(live("A")),
            Phase::Settled(paused("A")),
            Phase::Failed(live("A")),
            Phase::Picking(Picker::Asked, paused("A")),
            Phase::Sent(source("B"), Shown::Nothing),
            Phase::Opening(source("B"), Shown::Nothing),
            Phase::Opening(source("B"), live("A")),
        ];
        for phase in shared {
            let mut controls = controls(phase);
            assert!(controls.active());
            assert!(matches!(controls.stop(), Some(VoiceCommand::StopShare)));
            assert!(matches!(controls.phase, Phase::Stopping));
            assert!(controls.stop().is_none());
        }
        for phase in [
            Phase::default(),
            Phase::Picking(Picker::Asked, Shown::Nothing),
            Phase::Failed(Shown::Nothing),
            Phase::Gone(Loss::Connection),
        ] {
            let mut controls = controls(phase);
            assert!(!controls.active());
            assert!(controls.stop().is_none());
        }
    }

    #[test]
    fn pausing_needs_a_picture_that_is_on() {
        let asks = |phase, pause| controls(phase).pause(pause).is_some();
        assert!(asks(Phase::Settled(live("A")), true));
        assert!(!asks(Phase::Settled(live("A")), false));
        assert!(asks(Phase::Settled(paused("A")), false));
        assert!(asks(Phase::Failed(live("A")), true));
        assert!(!asks(Phase::Opening(source("B"), live("A")), true));
        assert!(!asks(Phase::default(), true));
    }

    #[test]
    fn the_page_tells_what_the_call_sees() {
        let picking = |shown| Phase::Picking(Picker::Asked, shown);
        for (phase, state, name) in [
            (Phase::default(), Share::Off, None),
            (Phase::Failed(Shown::Nothing), Share::Failed, None),
            (Phase::Gone(Loss::Source), Share::Gone(Loss::Source), None),
            (
                Phase::Gone(Loss::Connection),
                Share::Gone(Loss::Connection),
                None,
            ),
            (picking(Shown::Nothing), Share::Choosing, None),
            // The share goes on behind an open picker.
            (picking(live("A")), Share::Live, Some("A")),
            (picking(paused("A")), Share::Paused, Some("A")),
            (
                Phase::Sent(source("B"), Shown::Nothing),
                Share::Starting,
                Some("B"),
            ),
            (
                Phase::Opening(source("B"), live("A")),
                Share::Changing,
                Some("B"),
            ),
            (Phase::Failed(live("A")), Share::Live, Some("A")),
            (Phase::Settled(paused("A")), Share::Paused, Some("A")),
            (Phase::Stopping, Share::Stopping, None),
        ] {
            let controls = controls(phase);
            assert_eq!((controls.state(), controls.source()), (state, name));
        }
    }

    fn picture() -> VideoFrame {
        VideoFrame {
            width: 2,
            height: 1,
            data: vec![255; 8].into(),
        }
    }

    fn draw(ctx: &egui::Context, controls: &mut Controls) {
        let mut output = ctx.run_ui(Default::default(), |ui| controls.refresh(ui.ctx()));
        output.textures_delta.clear();
    }

    #[test]
    fn what_goes_to_the_others_is_shown_to_the_one_who_shares_it() {
        let ctx = egui::Context::default();
        let (answer, mut controls) = waiting(Shown::Nothing);
        assert!(controls.drive(&ctx, None).is_none(), "it is not open yet");
        let pattern = SyntheticSource {
            width: 64,
            height: 36,
            frame_rate: 5,
        };
        let _ = answer.send(Ok(SourceConfig::Synthetic(pattern)));
        let Some(VoiceCommand::Share { source, .. }) = controls.drive(&ctx, None) else {
            panic!("it opened")
        };
        let SourceConfig::Previewed(shared, frames) = *source else {
            panic!("its owner would not see it")
        };
        assert!(matches!(*shared, SourceConfig::Synthetic(_)));
        assert!(controls.picture().is_none(), "nothing has arrived");
        for status in [S::Starting, LIVE] {
            controls.update(status);
            frames.put(picture());
            draw(&ctx, &mut controls);
            assert!(controls.picture().is_some(), "{:?}", controls.state());
        }
    }

    #[test]
    fn the_preview_is_of_what_the_others_see_and_only_then_of_what_comes_next() {
        for (phase, name) in [
            (P::default(), None),
            (P::Settled(live("A")), Some("A")),
            (P::Failed(live("A")), Some("A")),
            (asked(live("A")), Some("A")),
            (asked(Shown::Nothing), None),
            (P::Sent(source("B"), Shown::Nothing), Some("B")),
            (P::Sent(source("B"), live("A")), Some("A")),
            (P::Opening(source("B"), live("A")), Some("A")),
            (P::Opening(source("B"), Shown::Nothing), Some("B")),
            (CLOSED, None),
            (P::Stopping, None),
        ] {
            let mut phase = phase;
            let moving = phase.moving().map(|source| source.name.clone());
            assert_eq!(moving.flatten().as_deref(), name, "{phase:?}");
        }
    }

    #[test]
    fn the_preview_stands_still_while_the_share_is_paused() {
        let ctx = egui::Context::default();
        let shared = source("A");
        let frames = shared.frames.clone();
        let mut controls = controls(Phase::Settled(Shown::Paused(shared)));
        // It was paused before the first picture was drawn.
        frames.put(picture());
        draw(&ctx, &mut controls);
        assert!(controls.picture().is_some());
        frames.put(picture());
        draw(&ctx, &mut controls);
        let waits = || frames.is_unread();
        assert!(waits(), "the others see the picture from before");
        controls.update(LIVE);
        draw(&ctx, &mut controls);
        assert!(!waits());
    }

    #[test]
    fn a_first_share_goes_from_the_choice_to_live_and_away() {
        let mut phase = P::default();
        let mut then = |event, expected| {
            phase.apply(event);
            assert_eq!(phase, expected);
        };
        then(Choose, asked(Shown::Nothing));
        for list in [1, 2] {
            then(Event::List(list), listed(list, Shown::Nothing));
        }
        then(Open(1, source("A")), opening((1, "A", 2), Shown::Nothing));
        then(Submit, Phase::Sent(source("A"), Shown::Nothing));
        for _ in 0..2 {
            then(
                Status(S::Starting),
                Phase::Opening(source("A"), Shown::Nothing),
            );
        }
        then(Status(LIVE), Phase::Settled(live("A")));
        then(Status(PAUSED), Phase::Settled(paused("A")));
        then(Status(LIVE), Phase::Settled(live("A")));
        then(Stop, Phase::Stopping);
        // Too late to matter.
        then(Status(LIVE), Phase::Stopping);
        then(Notice(ShareNotice::SourceGone), Phase::Stopping);
        then(Status(S::Stopping), Phase::Stopping);
        then(Status(S::Idle), Phase::default());
    }

    #[test]
    fn another_choice_keeps_the_share_on_until_the_next_source_takes_over() {
        let mut phase = P::Settled(live("A"));
        let mut then = |event, expected| {
            phase.apply(event);
            assert_eq!(phase, expected);
        };
        then(Choose, asked(live("A")));
        then(Cancel, Phase::Settled(live("A")));
        then(Choose, asked(live("A")));
        // A pause from just before the picker opened is answered now.
        then(Status(PAUSED), asked(paused("A")));
        then(Event::List(1), listed(1, paused("A")));
        then(Open(2, source("B")), opening((2, "B", 1), paused("A")));
        then(Submit, Phase::Sent(source("B"), paused("A")));
        // The answer to an earlier resume is not the next source.
        then(Status(LIVE), Phase::Sent(source("B"), live("A")));
        then(Status(CHANGING), Phase::Opening(source("B"), live("A")));
        then(Status(CHANGING), Phase::Opening(source("B"), live("A")));
        then(Status(LIVE), Phase::Settled(live("B")));
        // The next one does not open.
        then(Choose, asked(live("B")));
        then(Event::List(2), listed(2, live("B")));
        then(Open(3, source("C")), opening((3, "C", 2), live("B")));
        then(Submit, Phase::Sent(source("C"), live("B")));
        then(Status(CHANGING), Phase::Opening(source("C"), live("B")));
        then(Notice(ShareNotice::NotChanged), Phase::Failed(live("B")));
        then(Status(LIVE), Phase::Failed(live("B")));
        then(Status(PAUSED), Phase::Settled(paused("B")));
        // Another codec starts over, so the call sees nothing in between.
        let mut phase = P::Sent(source("B"), live("A"));
        phase.apply(Status(S::Starting));
        assert_eq!(phase, Phase::Opening(source("B"), Shown::Nothing));
    }

    #[test]
    fn a_source_that_is_gone_ends_the_share_and_says_so() {
        for phase in [
            P::Settled(live("A")),
            P::Settled(paused("A")),
            P::Failed(live("A")),
        ] {
            let mut phase = phase;
            phase.apply(Notice(ShareNotice::SourceGone));
            phase.apply(Status(S::Stopping));
            phase.apply(Status(S::Idle));
            assert_eq!(phase, CLOSED);
            phase.apply(Choose);
            assert_eq!(phase, asked(Shown::Nothing));
        }
        // It was about to be replaced, which now simply starts.
        let mut phase = asked(live("A"));
        phase.apply(Notice(ShareNotice::SourceGone));
        assert_eq!(phase, asked(Shown::Nothing));
        let mut phase = P::Sent(source("B"), live("A"));
        phase.apply(Notice(ShareNotice::SourceGone));
        phase.apply(Status(S::Stopping));
        assert_eq!(phase, Phase::Sent(source("B"), Shown::Nothing));
        phase.apply(Status(S::Starting));
        phase.apply(Status(LIVE));
        assert_eq!(phase, Phase::Settled(live("B")));
    }

    #[test]
    fn a_lost_connection_ends_the_share_and_says_so_until_that_is_read() {
        let picking = |shown| opening((1, "B", 1), shown);
        for (before, after) in [
            (P::Settled(live("A")), CUT_OFF),
            (P::Settled(paused("A")), CUT_OFF),
            (P::Failed(live("A")), CUT_OFF),
            (P::Sent(source("B"), Shown::Nothing), CUT_OFF),
            (P::Opening(source("B"), live("A")), CUT_OFF),
            (picking(live("A")), CUT_OFF),
            // Nobody saw anything yet, or was about to any more.
            (picking(Shown::Nothing), P::default()),
            (missing(Shown::Nothing), P::default()),
            (P::Stopping, P::default()),
            (P::default(), P::default()),
            // Something else is still to be read.
            (P::Failed(Shown::Nothing), P::Failed(Shown::Nothing)),
            (CLOSED, CLOSED),
            (CUT_OFF, CUT_OFF),
        ] {
            let mut phase = before;
            for _ in 0..2 {
                phase.apply(Interrupt);
                assert_eq!(phase, after);
            }
        }
        let mut phase = CUT_OFF;
        phase.apply(Choose);
        assert_eq!(phase, asked(Shown::Nothing));
    }

    #[test]
    fn nothing_that_was_chosen_outlives_the_connection() {
        let (answer, waiting) = waiting(live("A"));
        let mut controls = Controls {
            sound: Sound::wanting(Some(application())),
            profile: Some(CaptureProfile::Motion),
            encoding: ScreenEncoding::Vp8,
            ..waiting
        };
        controls.interrupted();
        assert!(answer.is_closed(), "its ticket");
        assert!(controls.drive(&egui::Context::default(), None).is_none());
        assert_eq!(controls.state(), Share::Gone(Loss::Connection));
        assert_eq!((controls.source(), controls.on_air()), (None, OnAir::No));
        assert!(controls.sound.selection().is_none());
        assert_eq!(controls.encoding, ScreenEncoding::Auto);
        assert_eq!(controls.profile, None);
    }

    #[test]
    fn a_share_can_fail_or_end_at_any_point() {
        for phase in [
            P::Sent(source("B"), live("A")),
            P::Opening(source("B"), Shown::Nothing),
            P::Settled(live("A")),
            P::Stopping,
        ] {
            let mut phase = phase;
            phase.apply(Status(S::Failed));
            assert_eq!(phase, Phase::Failed(Shown::Nothing));
            // The end of it is no news.
            phase.apply(Status(S::Idle));
            assert_eq!(phase, Phase::Failed(Shown::Nothing));
            phase.apply(Choose);
            assert_eq!(phase, asked(Shown::Nothing));
            phase.apply(Unavailable);
            assert_eq!(phase, Phase::Failed(Shown::Nothing));
        }
        // The worker ends it on its own.
        let mut phase = P::Settled(live("A"));
        phase.apply(Status(S::Stopping));
        assert_eq!(phase, Phase::Stopping);
        let mut phase = P::Opening(source("A"), Shown::Nothing);
        phase.apply(Status(S::Idle));
        assert_eq!(phase, Phase::default());
    }

    #[test]
    fn the_picker_says_what_a_choice_means_for_the_call() {
        use share_picker::Words;
        assert_eq!(
            view::words(&Shown::Nothing),
            Words::first("Choose what everyone in this call should see.")
        );
        for (shown, sentence) in [
            (
                live("Ridge loop"),
                "Ridge loop stays shared until you share something else.",
            ),
            (
                Shown::Live(Source::named(None)),
                "Your screen stays shared until you share something else.",
            ),
            (
                paused("Ridge loop"),
                "Your screen is paused. What you share next is shown right away.",
            ),
        ] {
            assert_eq!(view::words(&shown), Words::instead(sentence));
        }
    }

    #[test]
    fn giving_up_on_the_picker_retires_its_ticket() {
        for shown in [Shown::Nothing, live("A")] {
            for end in [Cancel, Unavailable, Missing(Gap::Desktop), Stop] {
                let ends = shown.any() || !matches!(end, Stop);
                let (tx, rx) = oneshot::channel();
                let mut phase = Phase::Picking(Picker::Listed(()), shown.clone());
                phase.apply(Open(rx, source("B")));
                phase.apply(end);
                assert_eq!(tx.send(()).is_err(), ends);
                phase.apply(Submit);
                assert_eq!(matches!(phase, Phase::Sent(..)), !ends);
            }
        }
    }
}
