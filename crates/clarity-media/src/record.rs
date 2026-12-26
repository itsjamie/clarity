//! Records voice messages and the screen, into files that every browser plays.
//!
//! A thread of its own opens the devices, watches the limits and closes the
//! devices again, whatever the interface does meanwhile. The interface reads
//! [`Recorder::state`] whenever it draws.
mod arrival;
mod bars;
mod film;
mod mix;
mod pipeline;
mod take;

use crate::{SourceConfig, VoiceInput, teardown::spawn_teardown, timers::OnTime};
use pipeline::Devices;
use std::{
    sync::{Arc, Mutex, MutexGuard, mpsc},
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};
use take::{Plan, Reel, Source, Take, Track};

/// How often the thread looks at what happens. An end can wait this long.
const TICK: Duration = Duration::from_millis(20);

/// What a recorder does, and what it has made in the end.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Recording {
    /// The devices open. Nothing is recorded yet.
    Opening,
    Running {
        milliseconds: u32,
        /// How large the file is at most if it ends now.
        bytes: u32,
        /// How loud it was in every 100 ms so far, from 0 to 31.
        levels: Vec<u8>,
    },
    /// It is over, and the file gets its last words and pictures.
    Finishing,
    Done(Recorded),
    /// There is no file, for this reason.
    Refused(RecordingProblem),
}

#[derive(Clone, PartialEq, Eq)]
pub struct Recorded {
    /// WebM with Opus, and with VP9 if there are pictures.
    pub file: Arc<Vec<u8>>,
    pub milliseconds: u32,
    /// Width and height of the pictures.
    pub size: Option<(u16, u16)>,
    /// How loud it is over its length: up to 64 numbers from 0 to 31. Empty without sound.
    pub bars: Vec<u8>,
    pub ended: Ended,
}

/// Without what was said or shown, which is nobody's business in a log.
impl std::fmt::Debug for Recorded {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Recorded")
            .field("milliseconds", &self.milliseconds)
            .field("ended", &self.ended)
            .finish_non_exhaustive()
    }
}

/// Why a recording is over. Whatever the reason, the file is complete.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ended {
    Asked,
    /// It is as long as it may be.
    TimeLimit,
    /// It is as large as it may be.
    SizeLimit,
    /// The window or display is gone, the system took it back, or the app's sound failed.
    SourceClosed,
    /// The microphone was unplugged or failed, or it delivers nothing any more.
    MicrophoneLost,
}

/// Why nothing was recorded.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RecordingProblem {
    /// A part of GStreamer is missing.
    Runtime,
    /// It is not there, does not open or stays mute. Another program can hold it.
    Microphone,
    /// It cannot be captured or shows no picture. Or not even one fits into the file.
    Screen,
    /// The sound of the chosen app cannot be captured.
    AppSound,
    /// It was stopped before it began.
    Stopped,
}

impl From<Source> for RecordingProblem {
    fn from(source: Source) -> Self {
        match source {
            Source::Microphone => Self::Microphone,
            Source::App => Self::AppSound,
            Source::Screen => Self::Screen,
        }
    }
}

type Shared = Arc<Mutex<Take>>;

fn lock(take: &Shared) -> MutexGuard<'_, Take> {
    take.lock().expect("recording")
}

/// Records from the moment it exists. Dropping it closes the devices at once and
/// keeps nothing.
pub struct Recorder {
    take: Shared,
    /// Each message asks for the end. Without a sender nobody wants the file.
    stop: Option<mpsc::Sender<()>>,
    worker: Option<JoinHandle<()>>,
}

impl Recorder {
    pub const LONGEST_VOICE: Duration = Duration::from_secs(10 * 60);
    pub const LONGEST_SCREEN: Duration = Duration::from_secs(2 * 60);

    /// The first part of GStreamer that voice messages need and this computer lacks. The
    /// rest of the app does not depend on this. It loads all of them, but opens no device.
    /// The first time that can take a while, so ask where nobody waits.
    pub fn voice_gap() -> Option<String> {
        pipeline::voice_gap()
    }

    /// The same for recordings of the screen, with all that can be heard in them.
    pub fn screen_gap() -> Option<String> {
        pipeline::screen_gap()
    }

    /// Records a voice message from this microphone, through the cleanup that was
    /// chosen for calls, and never from another one. Echoes stay in it: only a call
    /// knows what the speakers play.
    pub fn voice(input: VoiceInput) -> Self {
        Self::start(Plan::voice(), move |take| pipeline::voice(&input, take))
    }

    /// Records what a call can share: a display, a window or the test pattern, and with
    /// it the sound that [`VoicePublisher::start_screen`](crate::VoicePublisher::start_screen)
    /// takes. As before a share, check that it still belongs to the chosen app. A
    /// microphone is mixed in if there is one. The file has at most `largest` bytes, and
    /// never more than 50 MB.
    ///
    /// [`SourceConfig::Previewed`] gives small pictures of it, as in a call.
    pub fn screen(
        source: SourceConfig,
        sound: Option<String>,
        microphone: Option<VoiceInput>,
        largest: usize,
    ) -> Self {
        let plan = Plan::screen(sound.is_some(), microphone.is_some(), largest);
        Self::start(plan, move |take| {
            pipeline::screen(source, sound.as_deref(), microphone.as_ref(), take)
        })
    }

    fn start(
        plan: Plan,
        open: impl FnOnce(&Shared) -> Result<Devices, RecordingProblem> + Send + 'static,
    ) -> Self {
        let (stop, stops) = mpsc::channel();
        let take = Arc::new(Mutex::new(Take::Loading(plan)));
        let shared = take.clone();
        let worker = thread::Builder::new()
            .name("recorder".into())
            .spawn(move || {
                let devices = open(&shared).and_then(|devices| {
                    devices.start(&shared)?;
                    Ok(devices)
                });
                match devices {
                    Ok(devices) => work(devices, &shared, &stops),
                    Err(problem) => lock(&shared).refuse(problem),
                }
            });
        if worker.is_err() {
            lock(&take).refuse(RecordingProblem::Runtime);
        }
        Self {
            take,
            stop: Some(stop),
            worker: worker.ok(),
        }
    }

    pub fn state(&self) -> Recording {
        let mut take = lock(&self.take);
        // A driver can keep the thread, which could not say so then.
        take.waits(Instant::now());
        take.shown()
    }

    /// Ends the recording and keeps everything up to now. The file is there a moment
    /// later. A microphone delivers what was just said with a delay, so 300 ms more of
    /// its sound belong to it. If it has not begun yet, it never does.
    pub fn stop(&self) {
        self.cancel_opening();
        if let Some(stop) = &self.stop {
            let _ = stop.send(());
        }
    }

    /// The thread may be with a driver, so it opens nothing more once that is done.
    fn cancel_opening(&self) {
        lock(&self.take).refuse(RecordingProblem::Stopped);
    }
}

impl Drop for Recorder {
    fn drop(&mut self) {
        self.cancel_opening();
        self.stop = None;
        if let Some(worker) = self.worker.take() {
            spawn_teardown("recorder", move || drop(worker.join()));
        }
    }
}

/// The devices close last, because some take long for it and the file is there at once.
fn work(mut devices: Devices, take: &Shared, stops: &mpsc::Receiver<()>) {
    let _on_time = OnTime::new();
    if let Some((reel, ended)) = record(&mut devices, take, stops) {
        let recorded = reel.recorded(ended);
        lock(take).written(recorded);
    }
}

/// None if there is nothing to make a file of.
fn record(
    devices: &mut Devices,
    take: &Shared,
    stops: &mpsc::Receiver<()>,
) -> Option<(Reel, Ended)> {
    loop {
        let stop = stops.recv_timeout(TICK);
        let closed = devices.closed();
        let now = pipeline::now(&devices.pipeline);
        let mut take = lock(take);
        take.waits(Instant::now());
        if closed {
            take.dry(Track::Pictures, now);
        }
        match stop {
            Ok(()) => take.stop(now),
            Err(mpsc::RecvTimeoutError::Timeout) => take.tick(now),
            Err(mpsc::RecvTimeoutError::Disconnected) => return None,
        }
        if let Take::Refused(_) = *take {
            return None;
        }
        if let Some(reel) = take.wrap() {
            return Some(reel);
        }
    }
}

#[cfg(test)]
mod tests;
