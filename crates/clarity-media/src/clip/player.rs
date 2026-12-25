//! Plays voice messages and videos from memory.
//!
//! Every packet goes straight into a decoder of its own kind, so no demuxer of GStreamer sees a
//! file. Sound and picture have a pipeline each. What the speakers play says where the clip is,
//! and the pictures follow that. Without sound a clock does.
//!
//! One thread does all of it. It looks at the [`Machine`], and makes what is there fit it.
use crate::{Clip, FrameSink, VoiceOutput, teardown::spawn_teardown, timers::OnTime};
use gstreamer as gst;
use std::{
    ops::ControlFlow,
    sync::{Arc, Mutex, MutexGuard, mpsc},
    thread,
    time::{Duration, Instant},
};

mod pictures;
mod run;
mod sound;
mod speakers;
mod state;
mod still;
#[cfg(test)]
mod tests;

use pictures::Pictures;
use sound::Sound;
use speakers::{Device, Speakers};
use state::{Machine, State, Then};
pub use state::{PlayerProblem, PlayerState, Speed};
pub(super) use still::still;

/// Speakers that play nothing by then don't work.
const LIMIT: Duration = Duration::from_secs(5);
/// How long after speakers failed they are not tried again.
const RETRY: Duration = Duration::from_secs(2);
/// How often what is heard is compared with the clock, and the speakers with the settings.
const CHECK: Duration = Duration::from_millis(200);
/// How often a sound that begins is looked at.
const SOON: Duration = Duration::from_millis(5);

/// Plays one [`Clip`]. It starts paused, and does nothing before it is asked to.
///
/// Every call returns at once. A player that is paused, has ended or failed uses no processor
/// time and no speakers. While it is paused it keeps the decoder of its pictures, so drop one
/// that nobody sees. Dropping it ends its threads in the background, see
/// [`drain_teardowns`](crate::drain_teardowns).
pub struct Player {
    shared: Arc<Shared>,
    worker: Option<thread::JoinHandle<()>>,
}

struct Shared {
    present: Mutex<Present>,
    wake: Wake,
    changed: Box<dyn Fn() + Send + Sync>,
}

/// What the thread and everybody else agree on.
struct Present {
    machine: Machine,
    output: VoiceOutput,
    volume: f64,
    muted: bool,
}

/// Wakes the thread that plays. However often, it looks once.
#[derive(Clone)]
struct Wake(mpsc::SyncSender<()>);

impl Wake {
    fn new() -> (Self, mpsc::Receiver<()>) {
        let (wake, woken) = mpsc::sync_channel(1);
        (Self(wake), woken)
    }

    fn wake(&self) {
        let _ = self.0.try_send(());
    }
}

/// The first element of GStreamer that this clip cannot be played without and that is not
/// installed. A video can be played without its sound.
pub(super) fn missing(clip: &Clip) -> Option<&'static str> {
    let pictures = clip.pictures().map(|track| track.codec.decoder());
    let sound = clip.sound().filter(|_| pictures.is_none());
    let sound = sound.map(|track| [track.codec.decoder(), "scaletempo"]);
    let mut needed = pictures.into_iter().chain(sound.into_iter().flatten());
    needed.find(|element| gst::ElementFactory::find(element).is_none())
}

impl Player {
    /// The pictures go to `frames`. Whenever [`state`](Self::state) says something else, `changed`
    /// runs, on this thread or another one. It must not wait for anything.
    pub fn new(
        clip: Clip,
        output: VoiceOutput,
        frames: FrameSink,
        changed: impl Fn() + Send + Sync + 'static,
    ) -> Self {
        let (worker, woken) = Worker::new(clip, output, frames, changed);
        let shared = worker.shared.clone();
        let thread = thread::Builder::new().name("clip-player".into());
        let worker = thread.spawn(move || worker.work(&woken));
        Self {
            shared,
            worker: worker
                .inspect_err(|error| tracing::warn!(%error, "a player has no thread"))
                .ok(),
        }
    }

    pub fn state(&self) -> PlayerState {
        self.shared.present().machine.public()
    }

    /// What is heard and seen right now. While it waits, the place that it waits for.
    pub fn place(&self) -> Duration {
        self.shared.present().machine.place(Instant::now())
    }

    /// Goes on, or starts over where nothing is left to play.
    pub fn play(&self) {
        self.shared.ask(|present| present.machine.play());
    }

    pub fn pause(&self) {
        self.shared
            .ask(|present| present.machine.pause(Instant::now()));
    }

    /// Goes to a place, and shows the picture there also while it is paused. Call it as often as
    /// somebody moves the bar: only the last place counts. A clip that plays goes on there, even if
    /// it came to its end a moment ago because of the bar.
    pub fn seek(&self, to: Duration) {
        self.shared
            .ask(|present| present.machine.seek(to, Instant::now()));
    }

    pub fn speed(&self) -> Speed {
        self.shared.present().machine.speed()
    }

    pub fn set_speed(&self, speed: Speed) {
        self.shared
            .ask(|present| present.machine.set_speed(speed, Instant::now()));
    }

    /// Zero is silence, and one is as loud as the clip is.
    pub fn set_volume(&self, volume: f64) {
        if volume.is_finite() {
            self.shared
                .ask(|present| present.volume = volume.clamp(0.0, 1.0));
        }
    }

    pub fn set_muted(&self, muted: bool) {
        self.shared.ask(|present| present.muted = muted);
    }

    /// Plays through these from now on. Always pass on what the settings say, or a call cannot
    /// tell that it plays through the same speakers.
    pub fn use_output(&self, output: VoiceOutput) {
        self.shared.ask(|present| present.output = output);
    }
}

impl Drop for Player {
    fn drop(&mut self) {
        // Whoever drops it does not want to hear about it.
        self.shared.present().machine.close();
        self.shared.wake.wake();
        if let Some(worker) = self.worker.take() {
            spawn_teardown("clip-player", move || drop(worker.join()));
        }
    }
}

impl Shared {
    fn present(&self) -> MutexGuard<'_, Present> {
        self.present.lock().expect("player")
    }

    /// Changes something, and tells the owner if that leads to another state.
    fn change(&self, change: impl FnOnce(&mut Present)) {
        let mut present = self.present();
        let before = present.machine.public();
        change(&mut present);
        let after = present.machine.public();
        drop(present);
        if after != before {
            (self.changed)();
        }
    }

    fn ask(&self, change: impl FnOnce(&mut Present)) {
        self.change(change);
        self.wake.wake();
    }

    fn output(&self) -> VoiceOutput {
        self.present().output.clone()
    }

    fn gain(&self) -> f64 {
        let present = self.present();
        if present.muted { 0.0 } else { present.volume }
    }
}

/// How a player is heard.
///
/// - `Closed` while it does not play. A pause, the end and a failure always lead back here.
/// - `Open` from the moment it is about to play. They stay open when it goes on somewhere else.
/// - `Lost`: they failed, or there is nothing to hear. It tries another output at once, and the
///   same one when it starts somewhere after [`RETRY`].
enum Hearing {
    Closed,
    Open(Speakers),
    Lost { output: VoiceOutput, since: Instant },
}

impl Hearing {
    /// Whether sound for this output still goes the right way.
    fn fits(&self, output: &VoiceOutput) -> bool {
        match self {
            Self::Closed => false,
            Self::Open(speakers) => speakers.lead_to(output),
            Self::Lost { output: lost, .. } => lost == output,
        }
    }

    fn is_worth_a_try(&self) -> bool {
        matches!(self, Self::Lost { since, .. } if since.elapsed() > RETRY)
    }
}

struct Worker {
    shared: Arc<Shared>,
    clip: Clip,
    frames: FrameSink,
    pictures: Option<Pictures>,
    hearing: Hearing,
    sound: Option<Sound>,
    on_time: Option<OnTime>,
}

/// When to look again if nobody wakes the thread. None is never.
type Next = Option<Duration>;
const NOW: Next = Some(Duration::ZERO);

impl Worker {
    fn new(
        clip: Clip,
        output: VoiceOutput,
        frames: FrameSink,
        changed: impl Fn() + Send + Sync + 'static,
    ) -> (Self, mpsc::Receiver<()>) {
        let (wake, woken) = Wake::new();
        let shared = Shared {
            present: Mutex::new(Present {
                machine: Machine::new(clip.length()),
                output,
                volume: 1.0,
                muted: false,
            }),
            wake,
            changed: Box::new(changed),
        };
        let worker = Self {
            shared: Arc::new(shared),
            clip,
            frames,
            pictures: None,
            hearing: Hearing::Closed,
            sound: None,
            on_time: None,
        };
        (worker, woken)
    }

    fn work(mut self, woken: &mpsc::Receiver<()>) {
        while let ControlFlow::Continue(next) = self.look() {
            let _ = match next {
                Some(next) => woken.recv_timeout(next).is_ok(),
                None => woken.recv().is_ok(),
            };
        }
    }

    fn look(&mut self) -> ControlFlow<(), Next> {
        let state = self.shared.present().machine.state();
        let (turn, done) = match state {
            State::Closed => return ControlFlow::Break(()),
            State::Paused { .. } => {
                self.be_quiet();
                return ControlFlow::Continue(None);
            }
            State::Ended | State::AtEnd { .. } | State::Failed { .. } => {
                self.be_quiet();
                self.pictures = None;
                return ControlFlow::Continue(None);
            }
            State::Waiting { turn, at, then } => (turn, self.prepare(turn, at, then)),
            State::Playing { turn, .. } => (turn, self.go_on(turn)),
        };
        ControlFlow::Continue(done.unwrap_or_else(|why| {
            self.shared
                .change(|present| present.machine.fail(turn, why, Instant::now()));
            NOW
        }))
    }

    fn be_quiet(&mut self) {
        self.sound = None;
        self.hearing = Hearing::Closed;
        self.on_time = None;
    }

    fn prepare(&mut self, turn: u64, at: Duration, then: Then) -> Result<Next, PlayerProblem> {
        let old = self.sound.take_if(|sound| sound.turn != turn);
        if let (Some(_), Hearing::Open(speakers)) = (old, &self.hearing) {
            speakers.hush();
        }
        match then {
            Then::Pause => self.be_quiet(),
            Then::Play => {
                self.on_time.get_or_insert_with(OnTime::new);
                // It takes a while, so it goes on while the picture is decoded.
                self.open_speakers();
            }
        }
        if let Some(next) = self.prepare_picture(at)? {
            return Ok(next);
        }
        if then == Then::Pause {
            self.shared.change(|present| present.machine.shown(turn));
            return Ok(NOW);
        }
        let place = match self.listen(turn, at) {
            Ok(Some(place)) => place,
            Ok(None) => return Ok(Some(SOON)),
            Err(why) => {
                self.lose_sound(why)?;
                at
            }
        };
        self.shared
            .change(|present| present.machine.started(turn, place, Instant::now()));
        Ok(NOW)
    }

    fn open_speakers(&mut self) {
        let output = self.shared.output();
        if !self.hearing.fits(&output) || self.hearing.is_worth_a_try() {
            self.sound = None;
            self.hearing = Hearing::Closed;
            let sound = self.clip.sound();
            let speakers = sound.and_then(|_| Speakers::open(&output, &self.shared.wake));
            self.hearing = match speakers {
                Some(speakers) => Hearing::Open(speakers),
                None => Hearing::Lost {
                    output,
                    since: Instant::now(),
                },
            };
        }
        if let Hearing::Open(speakers) = &self.hearing {
            speakers.set_gain(self.shared.gain());
        }
    }

    /// Shows the picture at this place. Says when to look again if it is not there yet.
    fn prepare_picture(&mut self, at: Duration) -> Result<Option<Next>, PlayerProblem> {
        if self.clip.pictures().is_none() {
            return Ok(None);
        }
        loop {
            let pictures = match &mut self.pictures {
                Some(pictures) => pictures,
                none => {
                    let track = self.clip.pictures().expect("this clip has pictures");
                    let size = track.stretched.then_some(track.size);
                    none.insert(Pictures::new(&self.clip, size, at, &self.shared.wake)?)
                }
            };
            if pictures.lead_to(at) {
                let shown = pictures.reach(at, &self.frames)?;
                return Ok((!shown).then_some(None));
            }
            if let Some(next) = pictures.finish(&self.frames)? {
                return Ok(Some(Some(next)));
            }
            self.pictures = None;
        }
    }

    /// The place that is heard after the sound was started at this one, or none as long as
    /// nothing is heard. The error says why it never will be.
    fn listen(&mut self, turn: u64, at: Duration) -> Result<Option<Duration>, PlayerProblem> {
        let Hearing::Open(speakers) = &self.hearing else {
            return Err(PlayerProblem::NoSpeakers);
        };
        if at >= self.clip.length() {
            return Ok(Some(at));
        }
        let began = match speakers.device() {
            Device::Lost => return Err(PlayerProblem::NoSpeakers),
            Device::Opening => speakers.began,
            Device::Open => {
                let sound = match &mut self.sound {
                    Some(sound) => sound,
                    none => {
                        let speed = self.shared.present().machine.speed();
                        let wake = &self.shared.wake;
                        none.insert(Sound::new(&self.clip, turn, at, speed, speakers, wake)?)
                    }
                };
                if sound.run.is_broken() {
                    return Err(PlayerProblem::Damaged);
                }
                if let Some(place) = sound.heard(speakers) {
                    return Ok(Some(place));
                }
                sound.began
            }
        };
        if began.elapsed() < LIMIT {
            Ok(None)
        } else {
            Err(PlayerProblem::NoSpeakers)
        }
    }

    /// A video goes on in silence. Without pictures there is nothing left to play.
    fn lose_sound(&mut self, why: PlayerProblem) -> Result<(), PlayerProblem> {
        self.sound = None;
        self.hearing = Hearing::Lost {
            output: self.shared.output(),
            since: Instant::now(),
        };
        self.clip.pictures().map(|_| ()).ok_or(why)
    }

    fn go_on(&mut self, turn: u64) -> Result<Next, PlayerProblem> {
        // Another output was chosen, or a call came or went.
        if !self.hearing.fits(&self.shared.output()) {
            self.shared
                .change(|present| present.machine.renew(turn, Instant::now()));
            return Ok(NOW);
        }
        if let (Hearing::Open(speakers), Some(sound)) = (&self.hearing, &self.sound) {
            speakers.set_gain(self.shared.gain());
            if speakers.device() == Device::Lost {
                self.lose_sound(PlayerProblem::NoSpeakers)?;
            } else if sound.run.is_broken() {
                self.lose_sound(PlayerProblem::Damaged)?;
            } else if let Some(place) = sound.heard(speakers) {
                self.shared
                    .change(|present| present.machine.heard(turn, place, Instant::now()));
            }
        }
        self.shared
            .change(|present| present.machine.tick(Instant::now()));
        let (place, speed) = {
            let machine = &self.shared.present().machine;
            (machine.place(Instant::now()), machine.speed().factor())
        };
        let due = match &mut self.pictures {
            Some(pictures) => pictures.go_on(place, &self.frames)?,
            None => None,
        };
        let next = due.unwrap_or(Duration::MAX).min(self.clip.length());
        let left = next.saturating_sub(place).div_f64(speed);
        Ok(Some(left.min(CHECK)))
    }
}
