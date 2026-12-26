//! Files in a conversation: the one that goes out with the next message, and those in the history
//! that somebody looks at, plays or saves. Voice messages and videos count as files. Progress,
//! credentials and contents are never written to the settings.
use super::{
    Answered, Filter, Page, State as ChatState, composer,
    pictures::{Seen, Shared, Small},
    view::{Here, cause},
    viewer::Viewer,
    words::line,
};
use crate::{
    dates,
    downloads::{self, Export, NotOpened},
    film::{Film, clock},
    groups::{explanation, screen_recorder::WithPicture},
    icons::{self, Icon},
    theme::{CARD_RADIUS, CONTROL_RADIUS},
    ui::{
        Button, IconButton, Size, Tone, keyed, menu_item, note, plain, saved_to, strong, text,
        thumbnail,
    },
    video_file,
};
use clarity_client::{
    clip::{ChosenFile, Clip, look_at},
    presence::{FILE_CAPTION, FileClient, MediaFile},
};
use clarity_protocol::{
    Attachment, ChannelMessage, FileKind, GroupError, Media, MediaKind, media_words,
};
use egui::{Rangef, Rect, Sense, Ui, UiBuilder, Vec2, pos2, vec2};
use std::{
    path::PathBuf,
    time::{Duration, Instant},
};
use tokio::{runtime::Handle, sync::oneshot};

#[cfg(any(test, debug_assertions))]
use super::demo::never;

#[path = "channel_file_io.rs"]
pub(super) mod io;
#[path = "channel_paste.rs"]
mod paste;
#[path = "transfer.rs"]
mod transfer;
#[path = "channel_video.rs"]
mod video;
#[path = "voice_message.rs"]
mod voice;
pub(super) use io::{Contents, Draft};
use transfer::Progress;
pub(super) use voice::Act;
#[cfg(any(test, debug_assertions))]
pub(super) use voice::posed_bars;

type Outcome<T> = Result<T, &'static str>;

/// Something that takes a while. It is Due until the next frame starts it, and Running until its
/// own answer is here. Dropping it stops it, so an answer nobody waits for changes nothing. Only
/// the user can close the system's file dialog.
pub(super) enum Work<T> {
    Due,
    Running(oneshot::Receiver<Outcome<T>>),
}

impl<T: Send + 'static> Work<T> {
    pub(super) fn start<F>(
        &mut self,
        ctx: &egui::Context,
        runtime: Option<&Handle>,
        job: impl FnOnce() -> Option<F>,
    ) where
        F: Future<Output = Outcome<T>> + Send + 'static,
    {
        if !matches!(self, Self::Due) {
            return;
        }
        let (mut tx, rx) = oneshot::channel();
        *self = Self::Running(rx);
        let ctx = ctx.clone();
        let Some((runtime, job)) = runtime.zip(job()) else {
            let _ = tx.send(Err("Can't reach the server. Try again."));
            return ctx.request_repaint();
        };
        runtime.spawn(async move {
            tokio::select! {
                biased;
                _ = tx.closed() => {}
                result = job => {
                    let _ = tx.send(result);
                    ctx.request_repaint();
                }
            }
        });
    }

    pub(super) fn poll(&mut self) -> Option<Outcome<T>> {
        let Self::Running(rx) = self else { return None };
        match rx.try_recv() {
            Ok(result) => Some(result),
            Err(oneshot::error::TryRecvError::Closed) => Some(Err("That was interrupted.")),
            Err(oneshot::error::TryRecvError::Empty) => None,
        }
    }
}

/// A file, the text of its message and what it answers. None of it changes from the first try to
/// the last, so trying again can't share it twice. Only an answer to something that is gone turns
/// into a message of its own.
pub(super) struct Parcel {
    file: Draft,
    pub caption: String,
    pub answers: Option<Answered>,
}

/// What somebody adds to a conversation beside text.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Add {
    File,
    Voice,
    Screen,
    /// The recording of the screen that waits in the message box, after another look at it.
    Review,
}

/// What a button at the file above the text did.
pub(super) enum Pressed {
    /// The file goes up again, or away with nothing to put back.
    Done,
    /// This goes back to the message box.
    Back(Box<Parcel>),
    /// Somebody wants to see the recording, and to send it from there.
    Review,
}

/// Which recordings the menu offers. Neither where the server takes none.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct Offers {
    pub voice: bool,
    pub screen: bool,
}

/// The file that goes out with the next message.
///
/// ```text
/// Idle | Refused  --"Attach a file"-->        Picking
/// Picking         --a file-->                 Reading
/// Picking         --the dialog is closed-->   Idle
/// Picking         --there is no dialog-->     Refused, which says why
/// Idle | Refused  --a file is dropped-->      Reading
/// Reading         --it can go-->              Chosen
/// Reading         --it can't-->               Refused, which says why
/// Idle | Refused  --paste in the message box--> Pasting
/// Pasting         --a picture-->              Chosen
/// Pasting         --nothing to attach-->      Idle
/// Pasting         --unreadable or too large--> Refused
/// Idle | Refused  --a recording begins-->     Recording, which keeps the place for it
/// Recording       --it is there-->            Chosen
/// Recording       --there will be none-->     Refused, which says why
/// Recording       --somebody discards it-->   Idle
/// Chosen          --"Review and send", for a recording of the screen--> Recording
/// Idle | Refused  --"Record a voice message"--> Voice, which opens the microphone
/// Voice           --"Stop", "Send", its red dot out of sight, ten minutes--> Chosen
/// Voice           --there is no file-->       Refused, which says why
/// Voice           --"Cancel", Esc, stopped before it began--> Idle
/// Chosen          --the message is sent-->    Sending, with its text and what it answers
/// Sending         --the server has it-->      Idle
/// Sending         --anything else-->          Failed. It answers nothing if that message is gone
/// Failed          --"Try again"-->            Sending
/// Reading | Pasting | Chosen | Sending | Failed  --removed-->  Idle, and its text goes back to the message box
/// Sending | Failed  --removed, and it is nowhere else-->  Chosen, and its text goes back as well
/// any             --no access-->              Idle
/// ```
///
/// Only the user sends it. What the conversation on screen does in the meantime changes nothing.
/// Nobody else has seen a recording of the screen. It goes out from the look at it, and no text takes
/// it along.
/// If the conversation goes away, a recording of the screen goes back to the recorder, see
/// [`Files::rescue`].
/// Each recording has a nonce, which its file gets. One that comes for another place than the one
/// that is kept changes nothing. Voice owns the recorder, so leaving it closes the microphone. A
/// voice message that is on its way goes back to Chosen when somebody stops it, because nobody has
/// it anywhere else.
#[derive(Default)]
enum Upload {
    #[default]
    Idle,
    Picking(Videos, Work<Option<PathBuf>>),
    /// A video takes a moment. Clarity finds out how long it is and makes its still.
    Reading(PathBuf, Videos, Work<Result<Draft, String>>),
    /// The clipboard is read once. Only this receiver can put the picture in this draft.
    Pasting(Work<Option<Draft>>),
    /// Something else records, and brings the file here.
    Recording(String),
    /// Records a voice message in this conversation.
    Voice {
        nonce: String,
        tape: voice::Tape,
        then: voice::Then,
        /// Somebody chose to record.
        since: Instant,
        /// The length and the levels that were shown last. They stay while the file is made.
        heard: (u32, Vec<u8>),
    },
    Chosen(Draft),
    Sending(Parcel, Progress, Work<Result<(), GroupError>>),
    Failed(Parcel, Refusal),
    Refused(String),
}

/// How many bytes a video may have. None where the server takes none.
type Videos = Option<u32>;

/// Why a file was not sent.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Refusal {
    Error(GroupError),
    /// What it answered changed or is gone. The next try answers nothing.
    AnswerGone,
}

impl Upload {
    fn pick(&mut self, videos: Videos) {
        if matches!(self, Self::Idle | Self::Refused(_)) {
            *self = Self::Picking(videos, Work::Due);
        }
    }

    fn picked(&mut self, result: Outcome<Option<PathBuf>>) {
        if let Self::Picking(videos, _) = *self {
            *self = match result {
                Ok(Some(path)) => Self::Reading(path, videos, Work::Due),
                Ok(None) => Self::Idle,
                Err(why) => Self::Refused(why.into()),
            };
        }
    }

    fn drop(&mut self, path: PathBuf, videos: Videos) {
        if matches!(self, Self::Idle | Self::Refused(_)) {
            *self = Self::Reading(path, videos, Work::Due);
        }
    }

    fn read(&mut self, result: Result<Draft, String>) {
        if matches!(self, Self::Reading(..)) {
            *self = match result {
                Ok(file) => Self::Chosen(file),
                Err(why) => Self::Refused(why),
            };
        }
    }

    fn paste(&mut self) {
        if matches!(self, Self::Idle | Self::Refused(_)) {
            *self = Self::Pasting(Work::Due);
        }
    }

    fn pasted(&mut self, result: Outcome<Option<Draft>>) {
        if matches!(self, Self::Pasting(_)) {
            *self = match result {
                Ok(Some(file)) => Self::Chosen(file),
                Ok(None) => Self::Idle,
                Err(why) => Self::Refused(why.into()),
            };
        }
    }

    /// Keeps the place for a recording. The nonce of the file it will be.
    fn record(&mut self) -> Option<String> {
        if !matches!(self, Self::Idle | Self::Refused(_)) {
            return None;
        }
        let nonce = uuid::Uuid::new_v4().to_string();
        *self = Self::Recording(nonce.clone());
        Some(nonce)
    }

    fn records(&self, nonce: &str) -> bool {
        matches!(self, Self::Recording(kept) if kept == nonce)
    }

    /// The recording of the screen that waits here goes back to where it can be seen, and its place
    /// is kept.
    fn review(&mut self) -> Option<(String, MediaFile)> {
        let film = match self {
            Self::Chosen(_) => self.film()?,
            _ => return None,
        };
        *self = Self::Recording(film.0.clone());
        Some(film)
    }

    /// The recording is there, or will never be, or nobody wants it any more.
    fn recorded(&mut self, nonce: &str, result: Outcome<Option<MediaFile>>) {
        if self.records(nonce) {
            *self = match result {
                Ok(Some(file)) => Self::Chosen(Draft {
                    nonce: nonce.to_owned(),
                    ..Draft::new(Contents::Media(file))
                }),
                Ok(None) => Self::Idle,
                Err(why) => Self::Refused(why.into()),
            };
        }
    }

    fn send(&mut self, caption: String, answers: Option<Answered>) {
        *self = match std::mem::take(self) {
            Self::Chosen(file) => {
                let parcel = Parcel {
                    file,
                    caption,
                    answers,
                };
                Self::Sending(parcel, Progress::default(), Work::Due)
            }
            other => other,
        };
    }

    fn again(&mut self) {
        *self = match std::mem::take(self) {
            Self::Failed(parcel, _) => Self::Sending(parcel, Progress::default(), Work::Due),
            other => other,
        };
    }

    /// True when the server has it.
    fn sent(&mut self, result: Result<(), GroupError>) -> bool {
        let stored = matches!(self, Self::Sending(..)) && result.is_ok();
        *self = match (std::mem::take(self), result) {
            (Self::Sending(..), Ok(())) => Self::Idle,
            (Self::Sending(mut parcel, ..), Err(error)) => {
                let answered = parcel.answers.take_if(|_| error == GroupError::NotFound);
                Self::Failed(
                    parcel,
                    match answered {
                        Some(_) => Refusal::AnswerGone,
                        None => Refusal::Error(error),
                    },
                )
            }
            (other, _) => other,
        };
        stored
    }

    /// What is on its way, or failed to get there.
    fn parcel(&self) -> Option<&Parcel> {
        match self {
            Self::Sending(parcel, ..) | Self::Failed(parcel, _) => Some(parcel),
            _ => None,
        }
    }

    /// Returns what would have gone out.
    fn remove(&mut self) -> Option<Parcel> {
        let parcel = match std::mem::take(self) {
            Self::Sending(parcel, ..) | Self::Failed(parcel, _) => parcel,
            _ => return None,
        };
        if parcel.file.unique {
            *self = Self::Chosen(parcel.file.clone());
        }
        Some(parcel)
    }

    /// A recording of the screen that the server does not have yet, and its nonce.
    fn film(&self) -> Option<(String, MediaFile)> {
        let own = self.file().filter(|file| file.unique)?;
        match &own.contents {
            Contents::Media(film) if film.kind == MediaKind::Video => {
                Some((own.nonce.clone(), film.clone()))
            }
            _ => None,
        }
    }

    /// A file that is here in full, whatever becomes of it.
    fn file(&self) -> Option<&Draft> {
        match self {
            Self::Chosen(file) => Some(file),
            other => other.parcel().map(|parcel| &parcel.file),
        }
    }
}

/// Getting one thing out of a file in the history. Going is over once its answer is here. Failed
/// says why, until the user asks again.
pub(super) enum Fetch<T> {
    Going(Work<T>),
    Done(T),
    Failed(&'static str),
}

impl<T: Send + 'static> Fetch<T> {
    pub(super) fn poll(&mut self) {
        if let Self::Going(work) = self
            && let Some(result) = work.poll()
        {
            *self = match result {
                Ok(done) => Self::Done(done),
                Err(why) => Self::Failed(why),
            };
        }
    }

    fn failure(&self) -> Option<&'static str> {
        match self {
            Self::Failed(why) => Some(why),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(super) enum Want {
    /// All of a voice message or a video, in memory.
    Play,
    Save,
    /// Saves a video and shows it in whatever plays videos on this computer.
    Open,
}

enum Job {
    Play(Fetch<Clip>),
    Save(Fetch<PathBuf>),
    /// With the file, if it was saved before.
    Open(Option<PathBuf>, Fetch<PathBuf>),
}

/// What came with a message.
#[derive(Clone, PartialEq, Eq)]
pub(super) enum Enclosed {
    File(Attachment),
    Media(Media),
}

impl Enclosed {
    /// None without a file, and for one that the server no longer has.
    pub(super) fn of(message: &ChannelMessage) -> Option<Self> {
        match (&message.attachment, &message.media) {
            (Some(file @ Attachment::Available { .. }), _) => Some(Self::File(file.clone())),
            (_, Some(media @ Media::Available { .. })) => Some(Self::Media(media.clone())),
            _ => None,
        }
    }

    /// It has a small picture, which comes by itself.
    pub(super) fn pictured(&self) -> bool {
        match self {
            Self::File(Attachment::Available { kind, .. }) => *kind != FileKind::Text,
            Self::Media(Media::Available { poster, .. }) => *poster,
            _ => false,
        }
    }

    /// Kilobytes, or up to 50 MB?
    fn large(&self) -> bool {
        matches!(self, Self::Media(_))
    }
}

/// What the user wants from the file of one message. There is one of each kind at most, and they
/// take turns with the server. Those that can be large have a line of their own, so that nothing
/// small waits for them.
///
/// The user, or a page without that file, ends it. So does a conversation without any page, because
/// then nothing vouches for the message.
struct Read {
    message: String,
    sent_at: u64,
    file: Enclosed,
    job: Job,
    progress: Progress,
}

impl Read {
    fn new(message: &ChannelMessage, file: Enclosed, want: Want) -> Self {
        Self {
            message: message.id.clone(),
            sent_at: message.sent_at,
            file,
            job: match want {
                Want::Play => Job::Play(Fetch::Going(Work::Due)),
                Want::Save => Job::Save(Fetch::Going(Work::Due)),
                Want::Open => Job::Open(None, Fetch::Going(Work::Due)),
            },
            progress: Progress::default(),
        }
    }

    fn want(&self) -> Want {
        match self.job {
            Job::Play(_) => Want::Play,
            Job::Save(_) => Want::Save,
            Job::Open(..) => Want::Open,
        }
    }

    fn is(&self, message: &str, want: Want) -> bool {
        self.message == message && self.want() == want
    }

    fn vouched(&self, page: &Page) -> bool {
        page.message(&self.message)
            .is_some_and(|message| Enclosed::of(message).as_ref() == Some(&self.file))
    }

    /// The page is what a search found. What loads can still play while somebody searches.
    fn apart(&self, page: &Page) -> bool {
        self.want() == Want::Play
            && matches!(page.filter, Filter::Matching(_))
            && page.message(&self.message).is_none()
    }

    fn going(&self) -> bool {
        matches!(
            self.job,
            Job::Play(Fetch::Going(_)) | Job::Save(Fetch::Going(_)) | Job::Open(_, Fetch::Going(_))
        )
    }

    fn running(&self) -> bool {
        matches!(
            self.job,
            Job::Play(Fetch::Going(Work::Running(_)))
                | Job::Save(Fetch::Going(Work::Running(_)))
                | Job::Open(_, Fetch::Going(Work::Running(_)))
        )
    }

    fn failure(&self) -> Option<&'static str> {
        match &self.job {
            Job::Play(fetch) => fetch.failure(),
            Job::Save(fetch) | Job::Open(_, fetch) => fetch.failure(),
        }
    }

    fn start(
        &mut self,
        ctx: &egui::Context,
        runtime: Option<&Handle>,
        client: impl Fn() -> Option<FileClient>,
    ) {
        let source = || {
            Some(Source {
                client: client()?,
                message: self.message.clone(),
                file: self.file.clone(),
                progress: self.progress.clone(),
                ctx: ctx.clone(),
            })
        };
        match &mut self.job {
            Job::Play(Fetch::Going(work)) => {
                work.start(ctx, runtime, || Some(load(source()?)));
            }
            Job::Save(Fetch::Going(work)) => {
                work.start(ctx, runtime, || Some(save(source()?)));
            }
            Job::Open(saved, Fetch::Going(work)) => {
                work.start(ctx, runtime, || Some(open(source()?, saved.take())));
            }
            _ => {}
        }
    }
}

/// A clip that is here and is to be played from this place on.
pub(super) struct Start {
    /// Its message, or the nonce of the draft.
    pub id: String,
    /// None for the draft.
    pub sent_at: Option<u64>,
    pub clip: Clip,
    pub at: Duration,
}

#[derive(Default)]
pub(super) struct Files {
    upload: Upload,
    paste_keys: paste::Keys,
    reads: Vec<Read>,
    /// To be played from the next frame on.
    start: Option<Start>,
    /// Where the one begins that loads.
    from: Duration,
    review: Option<voice::Review>,
    /// The frame that last had the recorder, and its red dot once the microphone is open.
    dot: Option<u64>,
    /// How the video of this message is shown, while its file is here.
    film: Option<(String, Film)>,
    /// In that frame, the keyboard was on something outside of the recorder.
    elsewhere: bool,
}

impl Files {
    #[cfg(test)]
    pub(super) fn caption(&self) -> Option<&str> {
        self.upload.parcel().map(|parcel| &*parcel.caption)
    }

    /// A file waits for the user, or is on its way.
    pub(super) fn busy(&self) -> bool {
        !matches!(self.upload, Upload::Idle | Upload::Refused(_))
    }

    /// Keep the caption in the box until the picture is ready to go with it.
    pub(super) fn pasting(&self) -> bool {
        matches!(self.upload, Upload::Pasting(_))
    }

    /// This goes out with the next message.
    pub(super) fn chosen(&self) -> Option<&Draft> {
        match &self.upload {
            Upload::Chosen(file) if self.upload.film().is_none() => Some(file),
            _ => None,
        }
    }

    /// Hands over the recording of the screen that waits here, to be seen again.
    pub(super) fn review(&mut self) -> Option<(String, MediaFile)> {
        self.upload.review()
    }

    /// Takes a file from outside like one that was chosen.
    pub(super) fn drop(&mut self, here: Here, path: PathBuf) {
        self.upload.drop(path, here.videos());
    }

    /// Why there is no room for another file.
    pub(super) fn full(&self) -> Option<&'static str> {
        match self.upload {
            Upload::Idle | Upload::Refused(_) => None,
            Upload::Recording(_) => Some("Finish your recording first"),
            _ => Some("Send or remove your file first"),
        }
    }

    /// The same, if it has this nonce.
    pub(super) fn chose(&self, nonce: &str) -> bool {
        self.chosen().is_some_and(|file| file.nonce == nonce)
    }

    /// The message goes out with this text, and the chosen file with it.
    pub(super) fn send(&mut self, caption: String, answers: Option<Answered>) {
        self.upload.send(caption, answers);
    }

    /// Keeps the place for a recording that begins now. None while there is a file already.
    pub(super) fn record(&mut self) -> Option<String> {
        self.upload.record()
    }

    /// The place for the recording with this nonce is still kept.
    pub(super) fn records(&self, nonce: &str) -> bool {
        self.upload.records(nonce)
    }

    /// The recording with this nonce goes where its place was kept: a file, nothing because
    /// somebody discarded it, or why there is none.
    pub(super) fn recorded(&mut self, nonce: &str, result: Outcome<Option<MediaFile>>) {
        self.upload.recorded(nonce, result);
    }

    /// A recording of the screen goes there, with the picture that the message box shows of it.
    pub(super) fn recorded_screen(&mut self, nonce: &str, (file, picture): WithPicture) {
        self.recorded(nonce, Ok(Some(file)));
        if let Upload::Chosen(file) = &mut self.upload
            && file.nonce == nonce
        {
            (file.picture, file.unique) = (picture, true);
        }
    }

    /// The conversation goes away. A recording of the screen that the server does not have yet does
    /// not go with it. Returns its nonce, too.
    pub(super) fn rescue(&mut self) -> Option<(String, MediaFile)> {
        let rescued = self.upload.film()?;
        self.upload = Upload::Idle;
        Some(rescued)
    }

    /// Takes the answers. True when the server has a new file.
    pub(super) fn poll(&mut self, chat: &ChatState) -> bool {
        match (chat, chat.page()) {
            (ChatState::Denied(_), _) => *self = Self::default(),
            (_, Some(page)) => self
                .reads
                .retain(|read| read.vouched(page) || read.apart(page)),
            _ => self.reads.clear(),
        }
        for read in &mut self.reads {
            match &mut read.job {
                Job::Play(fetch @ Fetch::Going(_)) => {
                    fetch.poll();
                    if let Fetch::Done(clip) = fetch {
                        self.start = Some(Start {
                            id: read.message.clone(),
                            sent_at: Some(read.sent_at),
                            clip: clip.clone(),
                            at: self.from,
                        });
                    }
                }
                Job::Play(_) => {}
                Job::Save(fetch) | Job::Open(_, fetch) => fetch.poll(),
            }
        }
        let here = self.video_here();
        let shown = self.film.as_ref().map(|(of, _)| &**of);
        if here != shown {
            self.film = None;
        }
        match &mut self.upload {
            Upload::Picking(_, work) => {
                if let Some(result) = work.poll() {
                    self.upload.picked(result);
                }
                false
            }
            Upload::Reading(.., work) => {
                if let Some(result) = work.poll() {
                    self.upload
                        .read(result.unwrap_or_else(|why| Err(why.into())));
                }
                false
            }
            Upload::Pasting(work) => {
                if let Some(result) = work.poll() {
                    self.upload.pasted(result);
                }
                false
            }
            Upload::Sending(.., work) => match work.poll() {
                Some(result) => self
                    .upload
                    .sent(result.unwrap_or(Err(GroupError::Unavailable))),
                None => false,
            },
            _ => false,
        }
    }

    pub(super) fn start(
        &mut self,
        ctx: &egui::Context,
        runtime: Option<&Handle>,
        client: impl Fn() -> Option<FileClient>,
    ) {
        self.drive_review(ctx, runtime);
        match &mut self.upload {
            Upload::Picking(videos, work) => {
                let picked = io::pick(videos.is_some());
                let picked =
                    async move { picked.await.map_err(|()| "Can't open the file window.") };
                work.start(ctx, runtime, || Some(picked));
            }
            Upload::Reading(path, videos, work) => {
                let file = read(ctx.clone(), path.clone(), *videos);
                work.start(ctx, runtime, || Some(async { Ok(file.await) }));
            }
            Upload::Pasting(work) => {
                work.start(ctx, runtime, || Some(paste::read(ctx.clone())));
            }
            Upload::Sending(parcel, progress, work) => {
                let moved = progress.teller(ctx, parcel.file.size());
                work.start(ctx, runtime, || Some(upload(client()?, parcel, moved)));
            }
            _ => {}
        }
        for large in [false, true] {
            let mut line = self
                .reads
                .iter_mut()
                .filter(|read| read.file.large() == large && read.going());
            // The first one that runs, or is about to.
            if let Some(next) = line.next() {
                next.start(ctx, runtime, &client);
            }
        }
    }

    /// How many transfers go on now.
    pub(super) fn moving(&self) -> usize {
        let sends = matches!(self.upload, Upload::Sending(.., Work::Running(_)));
        usize::from(sends) + self.reads.iter().filter(|read| read.running()).count()
    }

    /// Puts the file of this message into the Downloads folder.
    pub(super) fn save(&mut self, message: &ChannelMessage) {
        self.ask(message, Want::Save);
    }

    /// What became of the last download of this message's file.
    pub(super) fn saving(&self, message: &str) -> Option<&Fetch<PathBuf>> {
        let mut own = self.reads.iter().filter(|read| read.message == message);
        own.find_map(|read| match &read.job {
            Job::Save(copy) => Some(copy),
            _ => None,
        })
    }

    /// Loads what the message came with and plays it, in place of whatever plays or loads.
    pub(super) fn play(&mut self, here: Here, message: &ChannelMessage) {
        self.play_from(here, message, Duration::ZERO);
    }

    /// The same from another place than the start. One that was played before goes on where it was.
    /// Nothing plays into a recording.
    fn play_from(&mut self, here: Here, message: &ChannelMessage, at: Duration) {
        if self.hears() {
            return;
        }
        self.from = at;
        self.stop_loads();
        if Enclosed::of(message).is_some_and(|file| file.is_video()) {
            self.drop_other_videos(&message.id);
        }
        if here.playing.play(&message.id) {
            return;
        }
        match self.clip(message) {
            Some(clip) => {
                self.start = Some(Start {
                    id: message.id.clone(),
                    sent_at: Some(message.sent_at),
                    clip: clip.clone(),
                    at,
                });
            }
            None => self.ask(message, Want::Play),
        }
    }

    /// Another conversation is on screen. What only loads would start to play there, and nobody
    /// sees a video any more.
    pub(super) fn leave(&mut self) {
        self.paste_keys = paste::Keys::Ready;
        self.leave_voice();
        self.reads
            .retain(|read| read.want() != Want::Play || !read.file.is_video());
        self.stop_loads();
    }

    /// Nothing starts to play any more that nobody hears yet.
    fn stop_loads(&mut self) {
        let loads = |read: &Read| read.want() == Want::Play && read.going();
        self.reads.retain(|read| !loads(read));
        self.start = None;
    }

    /// What [`Files::play`] wants to be played now.
    pub(super) fn take_start(&mut self) -> Option<Start> {
        self.start.take()
    }

    /// A voice message or a video that is here.
    fn clip(&self, message: &ChannelMessage) -> Option<&Clip> {
        match &self.read(message, Want::Play)?.job {
            Job::Play(Fetch::Done(clip)) => Some(clip),
            _ => None,
        }
    }

    pub(super) fn ask(&mut self, message: &ChannelMessage, want: Want) {
        let before = self.saved(message).map(PathBuf::from);
        self.forget(message, want);
        if let Some(file) = Enclosed::of(message) {
            let mut read = Read::new(message, file, want);
            if let Job::Open(saved, _) = &mut read.job {
                *saved = before;
            }
            self.reads.push(read);
        }
    }

    pub(super) fn forget(&mut self, message: &ChannelMessage, want: Want) {
        self.reads.retain(|read| !read.is(&message.id, want));
    }

    fn read(&self, message: &ChannelMessage, want: Want) -> Option<&Read> {
        self.reads.iter().find(|read| read.is(&message.id, want))
    }

    /// The button beside the text. Where only a file can be added, it asks for one at once.
    /// Otherwise it has a menu. Whoever calls this records.
    pub(super) fn add(&mut self, ui: &mut Ui, here: Here, side: f32) -> Option<Add> {
        let Offers { voice, screen } = here.offers;
        let menu = voice || screen;
        let label = match menu {
            true => "Attach or record",
            false => "Attach a file",
        };
        let button = IconButton::new(Icon::Plus, label).size(side);
        let button = button.enabled(!self.busy()).show(ui, here.pal);
        let mut add = (!menu && button.clicked()).then_some(Add::File);
        if menu {
            let entries = [
                (true, Icon::Attach, "Attach a file", Add::File),
                (voice, Icon::Mic, "Record a voice message", Add::Voice),
                (screen, Icon::ShareScreen, "Record your screen", Add::Screen),
            ];
            crate::ui::menu(ui, here.pal, &button, |ui| {
                for (_, icon, label, what) in entries.into_iter().filter(|(on, ..)| *on) {
                    if menu_item(ui, here.pal, Some(icon), label).clicked() {
                        add = Some(what);
                    }
                }
            });
        }
        if add == Some(Add::File) {
            self.upload.pick(here.videos());
        }
        add
    }

    /// The file above the text it goes out with. Says what a button there did.
    pub(super) fn strip(&mut self, ui: &mut Ui, here: Here) -> Option<Pressed> {
        // A voice message has a row of its own.
        if self.has_voice() {
            return None;
        }
        let failed = match &self.upload {
            Upload::Failed(parcel, why) => Some(cause(why.words(&parcel.file))),
            _ => None,
        };
        // Named before every try.
        let asks = failed.is_some() || matches!(self.upload, Upload::Chosen(_));
        // It left the message box, so this is where the user finds it.
        let said = self.upload.parcel();
        let said = said.map(|parcel| line(&here, &parcel.caption));
        let said = said.filter(|said| !said.is_empty());
        let said = said.map(|said| format!("With “{said}”"));
        let reviews = matches!(self.upload, Upload::Chosen(_)) && self.upload.film().is_some();
        let act = match failed {
            Some(_) => Some("Try again"),
            // There is one look at a time.
            None => (reviews && !here.filming).then_some("Review and send"),
        };
        let act = act.map(|label| Button::neutral(label).size(Size::Compact));
        let (lead, words, remove) = match &self.upload {
            // A recording shows itself.
            Upload::Idle | Upload::Recording(_) | Upload::Voice { .. } => return None,
            // Only the dialog can end this, so there is no button.
            Upload::Picking(..) => (
                composer::Lead::Busy,
                "Choose a file in the window that opened, or close it".to_owned(),
                None,
            ),
            Upload::Reading(path, ..) => (
                composer::Lead::Busy,
                format!("Getting {} ready…", io::name(path)),
                Some("Remove file"),
            ),
            Upload::Pasting(_) => (
                composer::Lead::Busy,
                "Getting your picture ready…".to_owned(),
                Some("Remove file"),
            ),
            Upload::Chosen(file) => (
                match &file.picture {
                    Some(picture) => composer::Lead::Picture(picture),
                    None => composer::Lead::Icon(file.icon(), here.pal.text_muted),
                },
                format!("{}, {}", file.called(), file.about()),
                Some("Remove file"),
            ),
            Upload::Sending(parcel, progress, _) => (
                composer::Lead::Busy,
                progress.after(&format!("Sending {}…", parcel.file.called())),
                Some("Stop sending"),
            ),
            Upload::Failed(parcel, _) => (
                composer::Lead::Icon(Icon::Warning, here.pal.red),
                format!("{} wasn't sent", parcel.file.called()),
                // What is nowhere else stays in the message box.
                Some(match parcel.file.unique {
                    true => "Stop sending",
                    false => "Remove file",
                }),
            ),
            Upload::Refused(why) => (
                composer::Lead::Icon(Icon::Warning, here.pal.red),
                why.clone(),
                Some("Dismiss"),
            ),
        };
        let mut room = if remove.is_some() {
            composer::SMALL
        } else {
            0.0
        };
        if let Some(act) = &act {
            room += act.natural(ui) + 4.0;
        }
        let strip = composer::Strip {
            lead,
            words: &words,
            why: failed,
            said: said.as_deref(),
            more: asks.then(|| audience(here.group.direct.is_some())),
            room,
        };
        let (acted, removed) = strip.show(ui, here, |ui| {
            let acted = act.is_some_and(|act| act.show(ui, here.pal).clicked());
            let removed = remove.is_some_and(|label| {
                let button = IconButton::new(Icon::Close, label).size(composer::SMALL);
                button.show(ui, here.pal).clicked()
            });
            (acted, removed)
        });
        if acted && reviews {
            return Some(Pressed::Review);
        }
        if acted {
            self.upload.again();
            return Some(Pressed::Done);
        }
        removed.then(|| match self.upload.remove() {
            Some(parcel) => Pressed::Back(parcel.into()),
            None => Pressed::Done,
        })
    }

    /// The file of a message in the history, below its text. What is seen of its picture, and wanted
    /// of it, goes into `seen`.
    pub(super) fn show(
        &mut self,
        ui: &mut Ui,
        here: Here,
        message: &ChannelMessage,
        seen: &mut Seen,
    ) {
        let Some(file) = Enclosed::of(message) else {
            if message.attachment.is_some() || message.media.is_some() {
                let gone = "The file is gone. Files are kept for up to 7 days.";
                ui.add(plain(text(gone, 12.5, here.pal.text_dim)));
            }
            return;
        };
        let (Enclosed::File(Attachment::Available {
            name,
            size: bytes,
            expires_at,
            ..
        })
        | Enclosed::Media(Media::Available {
            name,
            size: bytes,
            expires_at,
            ..
        })) = &file
        else {
            return;
        };
        ui.add_space(if wordless(message) { 4.0 } else { 8.0 });
        let mut about = size(*bytes as usize);
        if let Some(until) = until(*expires_at) {
            about += &format!(", until {until}");
        }
        let top = ui.cursor().top();
        let shared = || Shared {
            at: here.at(),
            id: message.id.clone(),
            file: file.clone(),
        };
        let undrawn = match &file {
            Enclosed::Media(Media::Available {
                kind: MediaKind::Voice,
                ..
            }) => {
                self.voice_card(ui, here, message);
                None
            }
            Enclosed::Media(_) => {
                self.video(ui, here, message, &file, &about);
                None
            }
            Enclosed::File(_) if file.pictured() => {
                self.picture(ui, here, message, (&shared, name, &about), seen)
            }
            Enclosed::File(_) => {
                self.card(ui, here, message, (Icon::File, name, &about), false);
                None
            }
        };
        /// How far from the screen a picture begins to load.
        const NEAR: f32 = 400.0;
        let view = ui.clip_rect().y_range().expand(NEAR);
        if file.pictured() && view.intersects(Rangef::new(top, ui.cursor().top())) {
            seen.near.push(shared());
        }
        if file.is_video() {
            // The line below it says the rest.
            return;
        }
        let own = self.reads.iter().filter(|read| read.message == message.id);
        for why in undrawn.into_iter().chain(own.filter_map(Read::failure)) {
            ui.add_space(4.0);
            note(ui, here.pal, Tone::Error, why);
        }
        if let Some(path) = self.saved(message) {
            ui.add_space(4.0);
            saved_to(ui, here.pal, &path.display().to_string());
        }
    }

    /// A picture, which opens large, or its place while it loads. One that did not load has a card
    /// instead, and this returns why if somebody had asked for it.
    fn picture(
        &mut self,
        ui: &mut Ui,
        here: Here,
        message: &ChannelMessage,
        (shared, name, about): (&dyn Fn() -> Shared, &str, &str),
        seen: &mut Seen,
    ) -> Option<&'static str> {
        if let Some(Small::Failed { asked, error: why }) = here.pictures.get(&message.id) {
            if self.card(ui, here, message, (Icon::Image, name, about), true) {
                seen.ask = Some(shared());
            }
            return asked.then_some(match why {
                GroupError::Invalid => UNSHOWN,
                why => fetch_error(*why),
            });
        }
        let picture = here.pictures.shown(&message.id);
        let own = here.pictures.size(&message.id);
        let button = |ui: &mut Ui| thumbnail(ui, here.pal, picture, own, name);
        if keyed(ui, "picture", button).clicked() {
            seen.open = Some(Viewer::new(shared(), name, about.to_owned()));
        }
        None
    }

    /// Loads the file to play or to save it, or stops that.
    fn button(&mut self, ui: &mut Ui, here: Here, message: &ChannelMessage, want: Want, side: f32) {
        let going = self.read(message, want).is_some_and(Read::going);
        let (icon, label) = match (want, going) {
            (Want::Play | Want::Open, false) => (Icon::Play, "Play"),
            (Want::Play | Want::Open, true) => (Icon::Close, "Stop loading"),
            (Want::Save, false) => (Icon::Download, "Download"),
            (Want::Save, true) => (Icon::Close, "Stop download"),
        };
        let button = IconButton::new(icon, label).size(side);
        if keyed(ui, want, |ui| button.show(ui, here.pal)).clicked() {
            match going {
                true => self.forget(message, want),
                false => self.ask(message, want),
            }
        }
    }

    /// The name of a file and what to do with it. True when somebody wants to see the picture
    /// that it `hides`.
    fn card(
        &mut self,
        ui: &mut Ui,
        here: Here,
        message: &ChannelMessage,
        (icon, name, about): (Icon, &str, &str),
        hides: bool,
    ) -> bool {
        const WIDTH: f32 = 360.0;
        const HEIGHT: f32 = 56.0;
        const PAD: f32 = 10.0;
        const SQUARE: f32 = 36.0;
        const SIDE: f32 = 32.0;
        let pal = here.pal;
        let size = vec2(ui.available_width().min(WIDTH), HEIGHT);
        let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
        let edge = egui::Stroke::new(1.0, pal.border_soft);
        let inside = egui::StrokeKind::Inside;
        ui.painter().rect(rect, CARD_RADIUS, pal.card, edge, inside);
        let square = Rect::from_center_size(
            pos2(rect.left() + PAD + SQUARE / 2.0, rect.center().y),
            Vec2::splat(SQUARE),
        );
        ui.painter().rect_filled(square, CONTROL_RADIUS, pal.raised);
        let middle = Rect::from_center_size(square.center(), Vec2::splat(18.0));
        icons::paint(ui, icon, middle, pal.text_muted);
        let mut own = self.reads.iter().filter(|read| read.message == message.id);
        let going = own.find(|read| read.going());
        let going = going.map(|read| read.progress.after("Loading…"));
        let end = rect.right() - PAD + 2.0;
        let start = end - if hides { 2.0 * SIDE } else { SIDE };
        let words = Rect::from_min_max(
            pos2(square.right() + PAD, rect.top() + 9.0),
            pos2(start - 6.0, rect.bottom()),
        );
        let mut words = ui.new_child(UiBuilder::new().max_rect(words));
        words.spacing_mut().item_spacing.y = 2.0;
        words.add(plain(strong(name, 13.5, pal.text_bright)).truncate());
        let about = going.as_deref().unwrap_or(about);
        words.add(plain(text(about, 12.0, pal.text_muted)).truncate());
        let buttons = Rect::from_min_max(pos2(start, rect.top()), pos2(end, rect.bottom()));
        let mut buttons = side_by_side(ui, buttons);
        let look = hides && {
            let eye = IconButton::new(Icon::Eye, "Show image").size(SIDE);
            keyed(&mut buttons, "look", |ui| eye.show(ui, pal)).clicked()
        };
        self.button(&mut buttons, here, message, Want::Save, SIDE);
        look
    }
}

/// Who can open what is sent here.
pub(in crate::groups) fn audience(direct: bool) -> &'static str {
    match direct {
        true => "Shared for up to 7 days. You both and whoever runs the server can open it.",
        false => {
            "Shared for up to 7 days. Current and future members and whoever runs the server can \
             open it."
        }
    }
}

/// The place for the buttons of a file.
fn side_by_side(ui: &mut Ui, place: Rect) -> Ui {
    let row = egui::Layout::left_to_right(egui::Align::Center);
    let mut buttons = ui.new_child(UiBuilder::new().max_rect(place).layout(row));
    buttons.spacing_mut().item_spacing.x = 0.0;
    buttons
}

/// Files in every state, for pictures and tests. None of them ever starts anything.
#[cfg(any(test, debug_assertions))]
impl Files {
    fn posed(name: &str, pose: impl FnOnce(Draft) -> Upload) -> Self {
        let file = Draft::new(Contents::File {
            name: name.into(),
            bytes: vec![0; 640 * 1024].into(),
        });
        Self {
            upload: pose(file),
            ..Files::default()
        }
    }

    /// What the file window does once somebody has chosen this one.
    #[cfg(all(test, windows))]
    pub(super) fn choose(&mut self, path: &std::path::Path) {
        self.upload.pick(None);
        self.upload.picked(Ok(Some(path.into())));
        self.upload.read(io::read(path).map_err(|()| unfit(None)));
    }

    /// It was just chosen.
    pub(super) fn with_file(name: &str) -> Self {
        Self::posed(name, Upload::Chosen)
    }

    /// A video that was just chosen, or is still being read.
    pub(super) fn with_video(ctx: &egui::Context, read: bool) -> Self {
        let size = [640, 360];
        let picture = crate::demo_pictures::picture(size[0] as u32, size[1] as u32);
        let picture = egui::ColorImage::from_rgba_unmultiplied(size, &picture);
        let video = MediaFile {
            kind: MediaKind::Video,
            name: "Lake.webm".into(),
            bytes: vec![0; 24 << 20].into(),
            milliseconds: 65_000,
            sides: Some((1280, 720)),
            waveform: None,
            still: None,
        };
        let video = Draft {
            picture: Some(ctx.load_texture("demo still", picture, Default::default())),
            ..Draft::new(Contents::Media(video))
        };
        Self {
            upload: match read {
                true => Upload::Chosen(video),
                false => Upload::Reading("Lake.webm".into(), None, Work::Running(never())),
            },
            ..Files::default()
        }
    }

    pub(super) fn sending(name: &str, caption: &str) -> Self {
        Self::posed(name, |file| {
            let parcel = Parcel {
                file,
                caption: caption.into(),
                answers: None,
            };
            Upload::Sending(parcel, Progress::at(42), Work::Running(never()))
        })
    }

    pub(super) fn failed(name: &str, caption: &str) -> Self {
        let mut files = Self::sending(name, caption);
        files.upload.sent(Err(GroupError::Unavailable));
        files
    }

    pub(super) fn refused() -> Self {
        Self::posed("", |_| Upload::Refused(unfit(None)))
    }

    /// One is on its way to the Downloads folder, one is there, and one could not be saved.
    pub(super) fn saves(messages: &[ChannelMessage]) -> Self {
        let saved = "C:/Users/Mara/Downloads/clarity-6f1d9f0e-52c4-4a0b-9c1e-7d1f3b8a2c55.png";
        let copies = [
            Fetch::Going(Work::Running(never())),
            Fetch::Done(saved.into()),
            Fetch::Failed(error(GroupError::Unavailable)),
        ];
        let mut files = Self::default();
        for (message, copy) in messages.iter().zip(copies) {
            files.save(message);
            files.reads.last_mut().expect("just asked").job = Job::Save(copy);
        }
        files
    }
}

pub(super) const UNSHOWN: &str = "This image can't be shown. Download it instead.";

/// The text of a message that is only a file. Nobody typed it, so it is not shown.
pub(super) fn words_of_file(message: &ChannelMessage) -> Option<String> {
    match (&message.media, &message.attachment) {
        (
            Some(Media::Available {
                kind, milliseconds, ..
            }),
            _,
        ) => Some(media_words(*kind, *milliseconds)),
        (_, Some(_)) => Some(FILE_CAPTION.to_owned()),
        _ => None,
    }
}

/// Whether the text of a message says nothing that its file does not say.
pub(super) fn wordless(message: &ChannelMessage) -> bool {
    words_of_file(message).is_some_and(|words| words == message.body)
}

impl Draft {
    fn icon(&self) -> Icon {
        match &self.contents {
            Contents::File { name, .. } if name.to_ascii_lowercase().ends_with(".txt") => {
                Icon::File
            }
            Contents::File { .. } => Icon::Image,
            Contents::Media(file) => match file.kind {
                MediaKind::Voice => Icon::Mic,
                MediaKind::Video => Icon::Video,
            },
        }
    }

    /// Its name, or for a voice message, which nobody gave one, what it is.
    fn called(&self) -> String {
        match &self.contents {
            Contents::Media(file) if file.kind == MediaKind::Voice => {
                media_words(file.kind, file.milliseconds)
            }
            _ => self.name().to_owned(),
        }
    }

    fn about(&self) -> String {
        let bytes = size(self.size());
        match &self.contents {
            Contents::Media(file) if file.kind == MediaKind::Video => {
                let length = Duration::from_millis(file.milliseconds.into());
                format!("{}, {bytes}", clock(length))
            }
            _ => bytes,
        }
    }
}

fn size(bytes: usize) -> String {
    match bytes.div_ceil(1024) {
        kb @ ..1000 => format!("{kb} KB"),
        _ => format!("{:.1} MB", bytes as f64 / (1024.0 * 1024.0)),
    }
}

/// "December 29", or with the time when that is soon.
fn until(expires_at: u64) -> Option<String> {
    let at = dates::local(expires_at)?;
    match (at.date() - dates::now().date()).whole_days() {
        ..2 => dates::moment(expires_at),
        _ => Some(format!("{} {}", at.month(), at.day())),
    }
}

impl Refusal {
    fn words(self, file: &Draft) -> &'static str {
        let media = matches!(file.contents, Contents::Media(_));
        match self {
            Self::AnswerGone => {
                "The message you're answering changed or is gone. Try again to send this without \
                 it."
            }
            Self::Error(GroupError::Invalid) if media => "The server doesn't take this file.",
            Self::Error(why) => error(why),
        }
    }
}

pub(super) fn error(reason: GroupError) -> &'static str {
    match reason {
        GroupError::Invalid => "The server can't read this file. Try another one.",
        GroupError::Forbidden | GroupError::NotFound => "It isn't there any more.",
        GroupError::LimitReached => "The server has no room for it right now.",
        GroupError::RateLimited => "Too many files at once. Try again in a minute.",
        GroupError::Busy | GroupError::AccountFull | GroupError::ServerFull => explanation(reason),
        _ => "The connection was interrupted. Try again.",
    }
}

/// The same for a file that somebody wants to have. The server says LimitReached while it is busy.
pub(super) fn fetch_error(reason: GroupError) -> &'static str {
    error(match reason {
        GroupError::LimitReached => GroupError::Busy,
        reason => reason,
    })
}

const UNPLAYABLE: &str = "This can't be played here. Download it instead.";

fn unfit(videos: Videos) -> String {
    let small = "Choose a PNG, JPEG or TXT file up to 4 MB";
    match videos {
        None => format!("{small}."),
        Some(most) => {
            let most = most / MB;
            format!("{small}, or an MP4, MOV or WebM video up to {most} MB.")
        }
    }
}

const MB: u32 = 1024 * 1024;

const UNREADABLE: &str = "This video can't be read. Choose another one.";

/// Gets a file ready to be sent, or says why it can't be.
async fn read(ctx: egui::Context, path: PathBuf, videos: Videos) -> Result<Draft, String> {
    let Some(most) = videos.filter(|_| video_file::is_video(&path)) else {
        let file = aside(move || io::read(&path)).await;
        return file.and_then(Result::ok).ok_or_else(|| unfit(videos));
    };
    let file = path.clone();
    // Nobody waits for a pipe, whatever it is called.
    let about = aside(move || file.metadata().ok().filter(|about| about.is_file())).await;
    let large = about.flatten().ok_or(UNREADABLE)?.len();
    if large > u64::from(most) {
        let (large, most) = (large.div_ceil(MB.into()), most / MB);
        return Err(format!(
            "This video is {large} MB. Choose one up to {most} MB."
        ));
    }
    let facts = look_at(ChosenFile::Path(path.clone())).await.ok();
    let video = aside(move || {
        let facts = facts?;
        let stem = path.file_stem()?.to_string_lossy();
        let name = io::shared_name(&stem, video_file::ending(&path, facts.kind)?);
        let picture = facts.still.as_ref().map(video_file::image);
        Some((video_file::chosen(&facts, name)?, picture))
    });
    let video = video.await.flatten();
    let (video, picture) = video.ok_or(UNREADABLE)?;
    let options = egui::TextureOptions::LINEAR;
    Ok(Draft {
        picture: picture.map(|it| ctx.load_texture("chosen video", it, options)),
        ..Draft::new(Contents::Media(video))
    })
}

fn upload<M: Fn(usize) + Send + Sync>(
    client: FileClient,
    parcel: &Parcel,
    moved: M,
) -> impl Future<Output = Outcome<Result<(), GroupError>>> + Send + use<M> {
    let Draft {
        nonce, contents, ..
    } = parcel.file.clone();
    let caption = parcel.caption.clone();
    let answers = parcel.answers.as_ref().map(|it| it.target.clone());
    async move {
        let said = |else_say: String| match caption.is_empty() {
            true => else_say,
            false => caption,
        };
        Ok(match &contents {
            Contents::File { name, bytes } => {
                let body = said(FILE_CAPTION.to_owned());
                client.upload(name, bytes, &body, &nonce, &moved).await
            }
            Contents::Media(file) => {
                let body = said(media_words(file.kind, file.milliseconds));
                let sent = client.upload_media(file, &body, answers, &nonce, &moved);
                sent.await
            }
        })
    }
}

/// Where the file of a message comes from.
struct Source {
    client: FileClient,
    message: String,
    file: Enclosed,
    progress: Progress,
    ctx: egui::Context,
}

impl Source {
    async fn whole(&self) -> Outcome<Vec<u8>> {
        let (client, id) = (&self.client, &self.message);
        let bytes = match &self.file {
            Enclosed::File(file @ Attachment::Available { size, .. }) => {
                let moved = self.progress.teller(&self.ctx, *size as usize);
                client.fetch(id, file, false, &moved).await
            }
            Enclosed::Media(media @ Media::Available { size, .. }) => {
                let moved = self.progress.teller(&self.ctx, *size as usize);
                client.fetch_media(id, media, false, &moved).await
            }
            _ => Err(GroupError::NotFound),
        };
        bytes.map_err(fetch_error)
    }
}

/// Runs what takes a moment where nobody waits for it.
async fn aside<T: Send + 'static>(run: impl FnOnce() -> T + Send + 'static) -> Option<T> {
    tokio::task::spawn_blocking(run).await.ok()
}

async fn load(source: Source) -> Outcome<Clip> {
    let bytes = source.whole().await?;
    let clip = aside(move || Clip::read(bytes)).await.and_then(Result::ok);
    clip.ok_or(UNPLAYABLE)
}

async fn save(source: Source) -> Outcome<PathBuf> {
    let bytes = source.whole().await?;
    let export = match source.file {
        Enclosed::File(Attachment::Available { kind, .. }) => Export::Attachment(kind),
        Enclosed::Media(Media::Available { name, .. }) => Export::Media(name),
        _ => return Err("The file is gone."),
    };
    aside(move || crate::downloads::save(export, &bytes))
        .await
        .and_then(Result::ok)
        .ok_or("Can't save the file. Check your Downloads folder.")
}

async fn open(source: Source, saved: Option<PathBuf>) -> Outcome<PathBuf> {
    let path = match saved.filter(|path| path.is_file()) {
        Some(path) => path,
        None => save(source).await?,
    };
    let video = path.clone();
    let opened = aside(move || downloads::open(&video)).await;
    let opened = opened.unwrap_or(Err(NotOpened::NoApp));
    opened.map(|()| path).map_err(not_opened)
}

fn not_opened(why: NotOpened) -> &'static str {
    match why {
        NotOpened::NoVideo => "It isn't a video, so it was only saved in Downloads.",
        NotOpened::NoApp => "No app opened it. It's in your Downloads folder.",
    }
}

#[cfg(test)]
mod tests {
    use super::super::{
        pictures::{At, Pictures},
        tests::{archived, counts, open, page, with_here, with_pictures},
    };
    use super::*;
    use crate::ui::testing::Bench;
    use egui::Key;
    use std::sync::Arc;

    fn draft() -> Draft {
        Draft {
            nonce: "test".into(),
            picture: None,
            unique: false,
            contents: Contents::File {
                name: "notes.txt".into(),
                bytes: Arc::from(&b"abc"[..]),
            },
        }
    }

    const OFFLINE: Refusal = Refusal::Error(GroupError::Unavailable);

    fn parcel() -> Parcel {
        Parcel {
            file: draft(),
            caption: "look".into(),
            answers: None,
        }
    }

    fn image() -> Attachment {
        Attachment::Available {
            kind: FileKind::Png,
            name: "a.png".into(),
            size: 128,
            expires_at: 123,
        }
    }

    fn texture() -> egui::TextureHandle {
        let image = egui::ColorImage::filled([2, 2], egui::Color32::BLUE);
        egui::Context::default().load_texture("test", image, Default::default())
    }

    /// The file of a message on screen, and what somebody did with it.
    struct Row {
        files: Files,
        pictures: Pictures,
        seen: Seen,
    }

    /// A message with this file, that far down in the window.
    fn row(kind: FileKind, above: f32) -> (Bench<Row>, Shared) {
        let mut file = image();
        if let Attachment::Available { kind: own, .. } = &mut file {
            *own = kind;
        }
        let mut chat = open();
        let mut message = page(&mut chat).messages.remove(0);
        message.attachment = Some(file.clone());
        let groups = counts(0);
        let shared = Shared {
            at: At {
                group: groups[0].id.clone(),
                channel: groups[0].channels[0].id.clone(),
            },
            id: message.id.clone(),
            file: Enclosed::File(file),
        };
        let row = Row {
            files: Files::default(),
            pictures: Pictures::default(),
            seen: Seen::default(),
        };
        let bench = Bench::new(row, move |ui, row| {
            ui.add_space(above);
            row.seen.near.clear();
            with_pictures(&groups[0], &row.pictures, |here| {
                row.files.show(ui, here, &message, &mut row.seen);
            });
        });
        (bench, shared)
    }

    #[test]
    fn file_review_names_the_audience_and_expiry_before_send_and_retry() {
        for direct in [true, false] {
            for (upload, button) in [
                (Upload::Chosen(draft()), "Remove file"),
                (Upload::Failed(parcel(), OFFLINE), "Try again"),
            ] {
                let files = Files {
                    upload,
                    ..Files::default()
                };
                let groups = if direct { archived(0) } else { counts(0) };
                let bench = Bench::new(files, move |ui, files| {
                    with_here(&groups[0], |here| {
                        assert!(files.strip(ui, here).is_none());
                    });
                });
                let names = bench.names();
                let notice = names
                    .iter()
                    .position(|name| {
                        name.contains("7 days") && name.contains("whoever runs the server")
                    })
                    .unwrap();
                assert_eq!(names[notice].contains("You both"), direct);
                assert_eq!(names[notice].contains("future members"), !direct);
                assert!(names[notice + 1..].contains(&button), "{names:?}");
            }
        }
    }

    #[test]
    fn only_explicit_send_and_retry_can_upload_the_exact_selection() {
        let mut upload = Upload::Idle;
        upload.send("early".into(), None);
        assert!(matches!(upload, Upload::Idle));
        upload.pick(None);
        // Nothing but the dialog ends this.
        upload.pick(None);
        upload.send("early".into(), None);
        assert!(matches!(upload, Upload::Picking(..)));
        upload.picked(Ok(None));
        assert!(matches!(upload, Upload::Idle));
        upload.pick(None);
        upload.picked(Err("too large"));
        assert!(matches!(&upload, Upload::Refused(why) if why == "too large"));
        upload.pick(None);
        upload.picked(Ok(Some("notes.txt".into())));
        // Nothing goes out before it was read.
        upload.send("early".into(), None);
        assert!(matches!(upload, Upload::Reading(..)));
        upload.read(Ok(draft()));
        assert!(matches!(upload, Upload::Chosen(_)));
        // The one that was chosen stays until it is removed.
        upload.pick(None);
        assert!(matches!(upload, Upload::Chosen(_)));
        upload.send("look".into(), None);
        for _ in 0..2 {
            assert!(matches!(&upload, Upload::Sending(parcel, _, Work::Due)
                if parcel.caption == "look" && parcel.file.nonce == "test"));
            upload.send("twice".into(), None);
            assert!(!upload.sent(Err(GroupError::Unavailable)));
            assert!(
                matches!(&upload, Upload::Failed(parcel, why) if *why == OFFLINE
                && parcel.caption == "look" && parcel.file.nonce == "test")
            );
            upload.again();
        }
        assert!(upload.sent(Ok(())));
        assert!(matches!(upload, Upload::Idle));
        // An answer that nobody waits for.
        assert!(!upload.sent(Ok(())));
        upload.picked(Ok(Some("notes.txt".into())));
        upload.read(Ok(draft()));
        assert!(matches!(upload, Upload::Idle));
    }

    #[test]
    fn a_dropped_file_is_read_like_a_chosen_one() {
        for mut upload in [Upload::Idle, Upload::Refused("too large".into())] {
            upload.drop("notes.txt".into(), None);
            assert!(matches!(&upload, Upload::Reading(path, ..) if path.ends_with("notes.txt")));
            // Another one, and one from the file window, have to wait.
            upload.drop("map.png".into(), None);
            upload.pick(None);
            assert!(matches!(&upload, Upload::Reading(path, ..) if path.ends_with("notes.txt")));
            upload.read(Err("too large".into()));
            assert!(matches!(&upload, Upload::Refused(why) if why == "too large"));
            upload.drop("map.png".into(), None);
            assert!(upload.remove().is_none());
            upload.read(Ok(draft()));
            assert!(matches!(upload, Upload::Idle));
        }
        for mut upload in [Upload::Chosen(draft()), Upload::Failed(parcel(), OFFLINE)] {
            upload.drop("map.png".into(), None);
            assert!(!matches!(upload, Upload::Reading(..)));
        }
    }

    #[tokio::test]
    async fn a_file_that_cannot_go_says_what_can() {
        const MOST: u32 = 50 * MB;
        let folder = std::env::temp_dir().join(format!("clarity-files-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir(&folder).unwrap();
        let read = async |name: &str, bytes: &[u8], length: Option<u64>, videos| {
            let path = folder.join(name);
            let mut file = std::fs::File::create(&path).unwrap();
            std::io::Write::write_all(&mut file, bytes).unwrap();
            if let Some(length) = length {
                file.set_len(length).unwrap();
            }
            drop(file);
            super::read(egui::Context::default(), path, videos).await
        };
        let clip = include_bytes!("../../clarity-media/src/clip/fixtures/chromium-vp9.webm");
        let small = "Choose a PNG, JPEG or TXT file up to 4 MB";
        // Without videos on the server a video is a file like any other.
        for (name, videos, says) in [
            ("a.webm", None, format!("{small}.")),
            (
                "a.exe",
                Some(MOST),
                format!("{small}, or an MP4, MOV or WebM video up to 50 MB."),
            ),
        ] {
            assert_eq!(read(name, clip, None, videos).await.err(), Some(says));
        }
        let large = read("a.mp4", b"", Some(u64::from(MOST) + 1), Some(MOST)).await;
        let says = "This video is 51 MB. Choose one up to 50 MB.";
        assert_eq!(large.err().as_deref(), Some(says));
        let broken = read("a.mp4", b"MZ, not a video", None, Some(MOST)).await;
        assert_eq!(broken.err().as_deref(), Some(UNREADABLE));
        let inside = folder.join("b.mp4");
        std::fs::create_dir(&inside).unwrap();
        let directory = super::read(egui::Context::default(), inside, Some(MOST)).await;
        assert_eq!(directory.err().as_deref(), Some(UNREADABLE));
        // It goes with a name that the server takes and a picture for the strip.
        let video = read("Lake 10.30 é!.MP4", clip, None, Some(MOST)).await;
        let video = video.unwrap();
        assert_eq!(video.name(), "Lake 10_30 é_.webm");
        assert!(video.picture.is_some());
        assert!(video.about().starts_with("0:0"), "{}", video.about());
        assert_eq!(
            read("a.txt", b"abc", None, Some(MOST))
                .await
                .unwrap()
                .size(),
            3
        );
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn the_text_of_a_file_stays_in_view_until_the_file_is_there() {
        for (caption, shown) in [("look\n at this", Some("With “look at this”")), ("", None)] {
            for files in [
                Files::sending("map.png", caption),
                Files::failed("map.png", caption),
            ] {
                let groups = counts(0);
                let bench = Bench::new(files, move |ui, files| {
                    with_here(&groups[0], |here| {
                        files.strip(ui, here);
                    });
                });
                let names = bench.names();
                let with = names.iter().find(|name| name.starts_with("With"));
                assert_eq!(with.copied(), shown, "{names:?}");
            }
        }
    }

    #[test]
    fn a_file_that_was_not_sent_says_why_right_below_its_name() {
        let groups = counts(0);
        let bench = Bench::new(Files::failed("map.png", "look"), move |ui, files| {
            with_here(&groups[0], |here| {
                files.strip(ui, here);
            });
        });
        let why = ["map.png wasn't sent", "The connection was interrupted."];
        assert_eq!(bench.spoken(), why);
        assert_eq!(bench.names()[..3], [why[0], why[1], "With “look”"]);
    }

    #[test]
    fn a_picture_shows_by_itself_and_opens_large() {
        let (mut bench, shared) = row(FileKind::Png, 0.0);
        // It has its place before it is there.
        assert!(!bench.has("Show image") && !bench.has("Download"));
        let empty = bench.get("Open a.png").rect.size();
        assert_eq!(empty, vec2(320.0, 213.0));
        bench.focus("Open a.png");
        bench.state.pictures.put(&shared, Ok(texture()));
        bench.step(vec![]);
        assert_eq!(bench.focused(), "Open a.png");
        assert!(bench.state.seen.open.is_none());
        bench.key(Key::Enter);
        let opened = bench.state.seen.open.take();
        assert!(opened.is_some_and(|viewer| *viewer.shared() == shared));
    }

    #[test]
    fn a_picture_that_does_not_load_says_why_and_can_be_tried_again_or_saved() {
        let (mut bench, shared) = row(FileKind::Jpeg, 0.0);
        let failed = Err(GroupError::Unavailable);
        bench.state.pictures.put(&shared, failed);
        bench.step(vec![]);
        assert!(!bench.has("Open a.png") && bench.has(error(GroupError::Unavailable)));
        bench.click("Show image");
        assert!(bench.state.seen.ask.take().is_some_and(|own| own == shared));
        bench.click("Download");
        let saving = bench.state.files.saving(&shared.id);
        assert!(matches!(saving, Some(Fetch::Going(Work::Due))));
    }

    #[test]
    fn only_a_picture_near_the_screen_is_to_load() {
        // The window is 700 high.
        for (kind, above, near) in [
            (FileKind::Png, 0.0, true),
            (FileKind::Png, 1_000.0, true),
            (FileKind::Png, 1_200.0, false),
            (FileKind::Text, 1.0, false),
        ] {
            let (bench, shared) = row(kind, above);
            let seen = &bench.state.seen.near;
            assert_eq!(seen.contains(&shared), near, "at {above}");
        }
    }

    #[test]
    fn the_button_of_a_download_keeps_the_focus_while_the_file_comes() {
        let (mut bench, _) = row(FileKind::Text, 0.0);
        bench.focus("Download");
        for next in ["Stop download", "Download"] {
            bench.key(Key::Enter);
            for _ in 0..3 {
                bench.step(vec![]);
            }
            assert_eq!(bench.focused(), next);
        }
    }

    #[test]
    fn a_file_that_is_taken_out_gives_its_text_back() {
        for mut upload in [
            Upload::Sending(parcel(), Progress::default(), Work::Due),
            Upload::Failed(parcel(), OFFLINE),
        ] {
            assert_eq!(upload.remove().unwrap().caption, "look");
            assert!(matches!(upload, Upload::Idle));
        }
        assert!(Upload::Chosen(draft()).remove().is_none());
    }

    #[test]
    fn a_recording_that_is_nowhere_else_waits_again_when_its_upload_is_stopped() {
        let recording = || Parcel {
            file: Draft {
                unique: true,
                ..draft()
            },
            ..parcel()
        };
        for mut upload in [
            Upload::Sending(recording(), Progress::default(), Work::Due),
            Upload::Failed(recording(), OFFLINE),
        ] {
            assert_eq!(upload.remove().unwrap().caption, "look");
            assert!(matches!(&upload, Upload::Chosen(file) if file.nonce == "test"));
            assert!(upload.remove().is_none());
            assert!(matches!(upload, Upload::Idle));
        }
    }

    #[test]
    fn only_a_recording_of_the_screen_is_seen_again_and_keeps_its_place() {
        let film = |kind, unique| Draft {
            unique,
            contents: Contents::Media(MediaFile { kind, ..voice(3) }),
            ..draft()
        };
        let mut upload = Upload::Chosen(film(MediaKind::Video, true));
        let (nonce, again) = upload.review().unwrap();
        assert_eq!((&*nonce, again.kind), ("test", MediaKind::Video));
        assert!(upload.records("test") && upload.review().is_none());
        upload.recorded("test", Ok(Some(again)));
        assert!(matches!(&upload, Upload::Chosen(file) if file.nonce == "test"));
        for other in [
            film(MediaKind::Voice, true),
            film(MediaKind::Video, false),
            draft(),
        ] {
            let mut upload = Upload::Chosen(other);
            assert!(upload.review().is_none() && matches!(upload, Upload::Chosen(_)));
        }
        // It is on its way already.
        let parcel = Parcel {
            file: film(MediaKind::Video, true),
            ..parcel()
        };
        let mut upload = Upload::Failed(parcel, OFFLINE);
        assert!(upload.review().is_none() && matches!(upload, Upload::Failed(..)));
    }

    #[test]
    fn a_busy_or_full_server_is_not_called_an_interruption() {
        use GroupError::{AccountFull, Busy, ServerFull, Unavailable};
        let words = [Unavailable, Busy, AccountFull, ServerFull].map(error);
        let different = std::collections::HashSet::from(words);
        assert_eq!(different.len(), words.len());
        assert_eq!(fetch_error(GroupError::LimitReached), error(Busy));
    }

    #[test]
    fn closing_and_reopening_a_picker_retires_the_old_receiver() {
        let chat = open();
        let (old, rx) = oneshot::channel();
        let mut files = Files {
            upload: Upload::Picking(None, Work::Running(rx)),
            ..Files::default()
        };
        files.upload.remove();
        let (new, rx) = oneshot::channel();
        files.upload = Upload::Picking(None, Work::Running(rx));
        assert!(old.send(Ok(Some("notes.txt".into()))).is_err());
        files.poll(&chat.state);
        assert!(matches!(files.upload, Upload::Picking(..)));
        drop(new);
        files.poll(&chat.state);
        assert!(matches!(files.upload, Upload::Refused(_)));
    }

    #[test]
    fn a_failed_history_read_keeps_uploads_but_denial_retires_them() {
        let retry = ChatState::Retry {
            request: super::super::Request::Read(None),
            error: GroupError::RateLimited,
            page: None,
            again: super::super::Again::WhenAsked,
        };
        let (tx, rx) = oneshot::channel();
        let (save, saving) = oneshot::channel();
        let mut files = Files {
            upload: Upload::Sending(parcel(), Progress::default(), Work::Running(rx)),
            reads: vec![Read {
                message: "old".into(),
                sent_at: 42,
                file: Enclosed::File(image()),
                job: Job::Save(Fetch::Going(Work::Running(saving))),
                progress: Progress::default(),
            }],
            ..Files::default()
        };
        files.poll(&retry);
        assert!(save.is_closed() && files.reads.is_empty());
        assert!(tx.send(Ok(Err(GroupError::Unavailable))).is_ok());
        assert!(!files.poll(&retry));
        assert!(matches!(&files.upload, Upload::Failed(kept, _) if kept.caption == "look"));
        files.upload.again();
        let (tx, rx) = oneshot::channel();
        files.upload = Upload::Sending(parcel(), Progress::default(), Work::Running(rx));
        files.poll(&ChatState::Denied(GroupError::Forbidden));
        assert!(tx.is_closed());
        assert!(matches!(files.upload, Upload::Idle));
    }

    #[test]
    fn archives_allow_downloads_but_expiry_retires_them() {
        let mut chat = open();
        chat.access = super::super::Access::Archive;
        let message = &mut page(&mut chat).messages[0];
        message.attachment = Some(image());
        let message = message.clone();
        let mut files = Files::default();
        files.ask(&message, Want::Save);
        // Asking again starts over instead of doing it twice.
        files.save(&message);
        assert_eq!(files.reads.len(), 1);
        let (tx, rx) = oneshot::channel();
        files.reads[0].job = Job::Save(Fetch::Going(Work::Running(rx)));
        tx.send(Ok("saved.png".into())).unwrap();
        files.poll(&chat.state);
        assert!(
            matches!(files.saving(&message.id), Some(Fetch::Done(path)) if path.ends_with("saved.png"))
        );
        let (tx, rx) = oneshot::channel();
        files.save(&message);
        files.reads[0].job = Job::Save(Fetch::Going(Work::Running(rx)));
        page(&mut chat).messages[0].attachment = Some(Attachment::Expired);
        files.poll(&chat.state);
        assert!(tx.is_closed() && files.reads.is_empty());
        files.save(&page(&mut chat).messages[0]);
        assert!(files.reads.is_empty());
    }

    #[test]
    fn files_are_fetched_one_after_the_other() {
        let mut chat = open();
        let mut message = page(&mut chat).messages[0].clone();
        message.attachment = Some(image());
        let mut other = message.clone();
        other.id = "other".into();
        let mut files = Files::default();
        files.ask(&message, Want::Save);
        files.ask(&other, Want::Save);
        page(&mut chat).messages = vec![message, other];
        assert_eq!(files.moving(), 0);
        let ctx = egui::Context::default();
        // Without a server the first one fails, and then it is the turn of the next.
        for left in [1, 0] {
            files.start(&ctx, None, || None);
            files.start(&ctx, None, || None);
            assert_eq!(files.moving(), 1);
            files.poll(&chat.state);
            assert_eq!(files.reads.iter().filter(|read| read.going()).count(), left);
        }
        assert!(files.reads.iter().all(|read| read.failure().is_some()));
    }

    fn voice(size: usize) -> MediaFile {
        MediaFile {
            kind: MediaKind::Voice,
            name: "Voice message.webm".into(),
            bytes: Arc::new(vec![1; size]),
            milliseconds: 12_000,
            sides: None,
            waveform: Some(vec![3, 9]),
            still: None,
        }
    }

    fn answered() -> Answered {
        Answered {
            target: clarity_protocol::ReplyTarget {
                id: "old".into(),
                revision: 1,
            },
            author: "test".into(),
            body: "hello".into(),
            sent_at: 1,
        }
    }

    #[test]
    fn a_recording_comes_only_to_the_place_that_was_kept_for_it() {
        let mut upload = Upload::Refused("too large".into());
        let first = upload.record().unwrap();
        assert!(upload.record().is_none());
        upload.pick(None);
        assert!(upload.records(&first));
        upload.recorded("another", Ok(Some(voice(3))));
        assert!(upload.records(&first));
        upload.recorded(&first, Ok(None));
        assert!(matches!(upload, Upload::Idle));
        // It was discarded, and there is another one by now.
        let second = upload.record().unwrap();
        assert_ne!(first, second);
        upload.recorded(&first, Ok(Some(voice(3))));
        assert!(upload.records(&second));
        upload.recorded(&second, Ok(Some(voice(3))));
        assert!(matches!(&upload, Upload::Chosen(file) if file.nonce == second));
        assert!(upload.record().is_none());
        upload.remove();
        let third = upload.record().unwrap();
        upload.recorded(&third, Err("no microphone"));
        assert!(matches!(&upload, Upload::Refused(why) if why == "no microphone"));
    }

    #[test]
    fn what_answered_a_message_that_is_gone_goes_out_without_it() {
        let mut upload = Upload::Idle;
        let nonce = upload.record().unwrap();
        upload.recorded(&nonce, Ok(Some(voice(3))));
        upload.send(String::new(), Some(answered()));
        assert!(!upload.sent(Err(GroupError::Unavailable)));
        // It still answers it, because nobody said that it is gone.
        assert!(upload.parcel().unwrap().answers.is_some());
        upload.again();
        assert!(!upload.sent(Err(GroupError::NotFound)));
        assert!(
            matches!(&upload, Upload::Failed(parcel, Refusal::AnswerGone)
            if parcel.answers.is_none() && parcel.file.nonce == nonce)
        );
        upload.again();
        // Without an answer it means the conversation itself.
        assert!(!upload.sent(Err(GroupError::NotFound)));
        let gone = Refusal::Error(GroupError::NotFound);
        assert!(matches!(&upload, Upload::Failed(_, why) if *why == gone));
    }

    #[test]
    fn a_small_file_does_not_wait_for_a_video() {
        let chat = open();
        let mut film = chat.state.page().unwrap().messages[0].clone();
        film.media = Some(Media::Available {
            kind: MediaKind::Video,
            name: "lake.mp4".into(),
            size: 40 << 20,
            milliseconds: 65_000,
            width: Some(1920),
            height: Some(1080),
            waveform: None,
            poster: true,
            expires_at: 123,
        });
        let mut other = film.clone();
        other.id = "other".into();
        let mut small = chat.state.page().unwrap().messages[0].clone();
        small.id = "small".into();
        small.attachment = Some(image());
        let mut files = Files::default();
        files.ask(&film, Want::Save);
        files.ask(&other, Want::Play);
        files.save(&small);
        for _ in 0..2 {
            files.start(&egui::Context::default(), None, || None);
        }
        let running: Vec<_> = files.reads.iter().map(Read::running).collect();
        assert_eq!(running, [true, false, true]);
    }

    #[test]
    fn the_button_beside_the_text_has_a_menu_only_for_what_can_be_recorded() {
        for (offers, entries) in [
            (Offers::default(), None),
            (
                Offers {
                    voice: true,
                    screen: false,
                },
                Some(&["Attach a file", "Record a voice message"][..]),
            ),
            (
                Offers {
                    voice: true,
                    screen: true,
                },
                Some(
                    &[
                        "Attach a file",
                        "Record a voice message",
                        "Record your screen",
                    ][..],
                ),
            ),
        ] {
            let groups = counts(0);
            let state = (Files::default(), None);
            let mut bench = Bench::new(state, move |ui, (files, added)| {
                with_here(&groups[0], |here| {
                    let here = Here { offers, ..here };
                    *added = files.add(ui, here, 32.0).or(*added);
                });
            });
            let Some(entries) = entries else {
                bench.click("Attach a file");
                assert_eq!(bench.state.1, Some(Add::File));
                assert!(matches!(bench.state.0.upload, Upload::Picking(..)));
                continue;
            };
            bench.click("Attach or record");
            for entry in entries {
                assert!(bench.has(entry), "{entry} in {:?}", bench.names());
            }
            assert_eq!(bench.has("Record your screen"), offers.screen);
            bench.click("Record a voice message");
            assert_eq!(bench.state.1, Some(Add::Voice));
            assert!(matches!(bench.state.0.upload, Upload::Idle));
        }
    }

    #[test]
    fn a_message_that_is_only_a_file_has_no_words_of_its_own() {
        let mut message = open().state.page().unwrap().messages[0].clone();
        message.body = "Voice message (0:12)".into();
        assert!(!wordless(&message));
        message.media = Some(Media::Available {
            kind: MediaKind::Voice,
            name: "a.webm".into(),
            size: 3,
            milliseconds: 12_000,
            width: None,
            height: None,
            waveform: None,
            poster: false,
            expires_at: 123,
        });
        assert!(wordless(&message));
        message.body = "Voice message (0:13)".into();
        assert!(!wordless(&message));
        message.media = None;
        message.attachment = Some(image());
        message.body = FILE_CAPTION.into();
        assert!(wordless(&message));
    }

    #[test]
    fn sizes_read_like_people_say_them() {
        assert_eq!(size(1), "1 KB");
        assert_eq!(size(2050), "3 KB");
        assert_eq!(size(4 * 1024 * 1024), "4.0 MB");
    }

    /// #general, with a voice message in it.
    fn spoken() -> (super::super::Conversation, ChannelMessage) {
        let mut chat = open();
        let message = &mut page(&mut chat).messages[0];
        message.media = Some(Media::Available {
            kind: MediaKind::Voice,
            name: "Voice message.webm".into(),
            size: 5,
            milliseconds: 12_000,
            width: None,
            height: None,
            waveform: None,
            poster: false,
            expires_at: 1,
        });
        let message = message.clone();
        (chat, message)
    }

    #[test]
    fn what_loads_to_be_played_does_not_sound_into_a_recording() {
        let ctx = egui::Context::default();
        let (chat, message) = spoken();
        for (arrives_first, saves) in [(false, true), (true, false)] {
            let mut files = Files::default();
            let (clip, loads) = oneshot::channel();
            files.ask(&message, Want::Play);
            files.reads[0].job = Job::Play(Fetch::Going(Work::Running(loads)));
            if saves {
                files.ask(&message, Want::Save);
            }
            let file = include_bytes!("../../clarity-media/src/clip/fixtures/chromium-opus.webm");
            let mut clip = Some((clip, Clip::read(file.to_vec()).unwrap()));
            if arrives_first {
                let (tx, clip) = clip.take().unwrap();
                assert!(tx.send(Ok(clip)).is_ok());
                files.poll(&chat.state);
            }
            files.voice(&ctx);
            if let Some((tx, clip)) = clip {
                let _ = tx.send(Ok(clip));
            }
            files.poll(&chat.state);
            assert!(files.hears() && files.take_start().is_none());
            // A download makes no sound.
            assert_eq!(files.saving(&message.id).is_some(), saves);
        }
    }
}
