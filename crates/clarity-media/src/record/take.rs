//! What a recording does, and what it keeps.
use super::{Ended, Recorded, Recorder, Recording, RecordingProblem, bars::Meter};
use crate::clip::{ClipWriter, Full, MAX_FILE, OpusHead, Packet};
use std::{
    mem,
    sync::Arc,
    time::{Duration, Instant},
};

/// A device that has delivered nothing by then does not work.
const PATIENCE: Duration = Duration::from_secs(5);
/// Whatever was delivered has left the encoders by then, also on a computer that has too
/// much to do. Sound waits for its encoder for two seconds at most.
const REST: Duration = Duration::from_secs(3);
/// Sound counts from its arrival, and no system says how long that takes. A wireless
/// headset needs about 150 ms.
const LATE: Duration = Duration::from_millis(300);

/// The bytes that a recording of the screen may take for every second, which are about
/// 3 Mbit/s. Its encoder would take twice as many while everything on the screen moves.
const RATE: f64 = 390_000.0;
/// How far the file may be ahead of that. With it two minutes still fit into 50 MB.
const AHEAD: f64 = 4_000_000.0;
/// How coarse a picture is at best and at worst. VP9 calls that the quantizer.
const FINE: i32 = 20;
const COARSE: i32 = 63;

/// Each has an encoder of its own.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Track {
    Sound,
    Pictures,
}

/// Where sound and pictures come from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Source {
    Microphone,
    App,
    Screen,
}

/// What a recording is made of, and where it ends by itself.
pub(super) struct Plan {
    pub(super) tracks: Vec<Track>,
    pub(super) microphone: bool,
    /// Of its sound.
    pub(super) channels: usize,
    pub(super) longest: Duration,
    pub(super) largest: usize,
}

impl Plan {
    fn film(&self) -> bool {
        self.tracks.contains(&Track::Pictures)
    }

    pub(super) fn voice() -> Self {
        Self {
            tracks: vec![Track::Sound],
            microphone: true,
            channels: 1,
            longest: Recorder::LONGEST_VOICE,
            largest: MAX_FILE,
        }
    }

    pub(super) fn screen(sound: bool, microphone: bool, largest: usize) -> Self {
        let sound = (sound || microphone).then_some(Track::Sound);
        Self {
            tracks: [Track::Pictures].into_iter().chain(sound).collect(),
            microphone,
            channels: 2,
            longest: Recorder::LONGEST_SCREEN,
            largest,
        }
    }
}

/// One recording. A `Duration` is the running time of its pipeline. That one stands still
/// while a driver blocks the thread that opens the devices, so an `Instant` counts how long
/// somebody has waited for them.
///
/// - Loading: GStreamer loads its parts, which can take long the first time. No device is
///   open, and none opens once it was stopped.
/// - Opening: nothing is kept yet. The first sound of a voice message begins it. A
///   recording of the screen begins with its first picture, but not before the first
///   sound of its microphone is there. Otherwise the first words would be missing.
///   A picture can come later than the sound of its time. Then it begins the recording
///   right after the last sound that was let go, so that none is missing after that.
///   What has not begun after five seconds is refused, whatever the driver does.
/// - Running: everything is kept. The larger the file is for its length, the coarser its
///   pictures get, and where that is not enough some are left out. It ends when somebody
///   asks, when it is as long or as large as it may be, and when a source is lost. A
///   microphone that has delivered nothing for three seconds is lost too.
/// - Ending: only what comes from before that moment is kept. The words of a microphone
///   arrive after they were said, so with one the sound ends 300 ms later. A track is
///   complete once it has reached its end or has nothing more, and nobody waits long for
///   that.
/// - Writing: all of it is with the worker, which makes the file.
/// - Done: there is a file. Refused: there is a reason why not, which can also be that
///   nothing was in it when it ended. Both are terminal.
///
/// The first reason to end counts. An event that is not named with a state changes
/// nothing there, so what comes late cannot touch a finished file.
pub(super) enum Take {
    Loading(Plan),
    Opening {
        since: Instant,
        awaits: Awaits,
        /// The last sound that was let go.
        gone: Duration,
        plan: Plan,
    },
    Running(Reel),
    Ending {
        reel: Reel,
        ended: Ended,
    },
    Writing,
    Done(Recorded),
    Refused(RecordingProblem),
}

/// What has to come next for a recording to begin.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Awaits {
    Sound,
    Microphone,
    Picture,
}

/// What an encoder says about its packet.
pub(super) enum Encoded {
    Sound(OpusHead),
    Picture { size: (u16, u16), key: bool },
}

impl Encoded {
    fn track(&self) -> Track {
        match self {
            Self::Sound(_) => Track::Sound,
            Self::Picture { .. } => Track::Pictures,
        }
    }
}

/// What there is so far.
pub(super) struct Reel {
    from: Duration,
    /// The ones that are not complete, and where each ends: as late as is allowed, until
    /// the end is known.
    tracks: Vec<(Track, Duration)>,
    /// The time of the last sound from its microphone, if it has one.
    heard: Option<Duration>,
    /// Of the pictures that are in the file.
    size: Option<(u16, u16)>,
    writer: ClipWriter,
    meter: Meter,
    plan: Plan,
}

impl Reel {
    fn new(plan: Plan, from: Duration) -> Self {
        let latest = from + plan.longest;
        Self {
            from,
            tracks: plan.tracks.iter().map(|track| (*track, latest)).collect(),
            heard: plan.microphone.then_some(from),
            size: None,
            writer: ClipWriter::new(plan.largest),
            meter: Meter::new(plan.channels),
            plan,
        }
    }

    /// Where this track ends. None if it is complete.
    fn until(&self, track: Track) -> Option<Duration> {
        let mut tracks = self.tracks.iter();
        tracks.find_map(|(this, until)| (*this == track).then_some(*until))
    }

    fn takes(&self, track: Track, at: Duration) -> bool {
        self.until(track).is_some_and(|until| at < until)
    }

    /// Its microphone has not delivered anything for too long.
    fn silent(&self, now: Duration) -> bool {
        self.heard.is_some_and(|heard| now >= heard + REST)
    }

    /// How coarse the picture of this moment has to be. None if the file has no room for
    /// one.
    fn coarse(&self, at: Duration) -> Option<i32> {
        let share = at.saturating_sub(self.from).as_secs_f64() * RATE;
        let ahead = ((self.writer.size() as f64 - share) / AHEAD).max(0.0);
        (ahead <= 1.0).then(|| FINE + (f64::from(COARSE - FINE) * ahead) as i32)
    }

    fn keep(&mut self, encoded: Encoded, packet: Packet) -> Result<(), Full> {
        match encoded {
            Encoded::Sound(head) => self.writer.sound(&head, packet),
            Encoded::Picture { size, key } => {
                self.writer.picture(size, key, packet)?;
                self.size.get_or_insert(size);
                Ok(())
            }
        }
    }

    /// The file, or why there is nothing to make one of. A film needs a picture.
    pub(super) fn recorded(self, ended: Ended) -> Result<Recorded, RecordingProblem> {
        let milliseconds = milliseconds(self.writer.length());
        let shows = self.size.is_some() || !self.plan.film();
        let file = self.writer.finish().filter(|_| shows);
        Ok(Recorded {
            file: Arc::new(file.ok_or(nothing(ended))?),
            milliseconds,
            size: self.size,
            bars: self.meter.bars(),
            ended,
        })
    }
}

/// Why nothing was recorded, by the reason that it ended for.
fn nothing(ended: Ended) -> RecordingProblem {
    match ended {
        Ended::Asked => RecordingProblem::Stopped,
        Ended::MicrophoneLost => RecordingProblem::Microphone,
        Ended::TimeLimit | Ended::SizeLimit | Ended::SourceClosed => RecordingProblem::Screen,
    }
}

/// To the nearest one, and nothing lasts none.
fn milliseconds(time: Duration) -> u32 {
    ((time + Duration::from_micros(500)).as_millis() as u32).max(1)
}

impl Take {
    /// The next step opens the devices. False if nobody wants that any more.
    pub(super) fn opens(&mut self, now: Instant) -> bool {
        *self = match mem::replace(self, Self::Writing) {
            Self::Loading(plan) => Self::Opening {
                since: now,
                awaits: match (plan.film(), plan.microphone) {
                    (false, _) => Awaits::Sound,
                    (true, true) => Awaits::Microphone,
                    (true, false) => Awaits::Picture,
                },
                gone: Duration::ZERO,
                plan,
            },
            other => other,
        };
        matches!(self, Self::Opening { .. })
    }

    /// Somebody still waits for it to begin.
    pub(super) fn waits(&mut self, now: Instant) {
        if let Self::Opening { since, awaits, .. } = self
            && now.duration_since(*since) >= PATIENCE
        {
            let problem = match awaits {
                Awaits::Sound | Awaits::Microphone => RecordingProblem::Microphone,
                Awaits::Picture => RecordingProblem::Screen,
            };
            self.refuse(problem);
        }
    }

    /// The microphone delivered the sound of this time.
    pub(super) fn microphone(&mut self, at: Duration) {
        match self {
            Self::Opening {
                awaits: awaits @ Awaits::Microphone,
                ..
            } => *awaits = Awaits::Picture,
            Self::Running(reel) | Self::Ending { reel, .. } => reel.heard = Some(at),
            _ => {}
        }
    }

    /// A picture is about to be encoded. Says how coarse it gets, or None if it is left
    /// out.
    pub(super) fn picture(&mut self, at: Duration) -> Option<i32> {
        if self.begin(Awaits::Picture, at) {
            return Some(FINE);
        }
        let coarse = match self {
            Self::Running(reel) if at >= reel.from => reel.coarse(at),
            Self::Ending { reel, .. } if reel.takes(Track::Pictures, at) => {
                reel.coarse(at).or(Some(COARSE))
            }
            _ => None,
        };
        if coarse.is_none() {
            // The encoder holds nothing back, so all pictures before it are there.
            self.complete(|track| track == Track::Pictures);
        }
        coarse
    }

    /// Sound is about to be encoded. False if it is left out.
    pub(super) fn sound(&mut self, at: Duration, pcm: &[u8]) -> bool {
        self.begin(Awaits::Sound, at);
        let reel = match self {
            Self::Opening { gone, .. } => {
                *gone = at;
                return false;
            }
            Self::Running(reel) | Self::Ending { reel, .. } if at >= reel.from => reel,
            _ => return false,
        };
        // Sound from after the end still pushes the rest out of the encoder.
        if reel.takes(Track::Sound, at) {
            reel.meter.hear(pcm);
        }
        true
    }

    /// Something came out of an encoder.
    pub(super) fn packet(&mut self, encoded: Encoded, mut packet: Packet) {
        let (Self::Running(reel) | Self::Ending { reel, .. }) = self else {
            return;
        };
        let track = encoded.track();
        let Some(until) = reel.until(track) else {
            return;
        };
        let at = packet.at.max(reel.from);
        let reached = at + packet.length >= until;
        packet.at = at;
        packet.length = packet.length.min(until.saturating_sub(at));
        if at < until && reel.keep(encoded, packet) == Err(Full) {
            self.end(at, Ended::SizeLimit);
            self.complete(|_| true);
        } else if reached {
            self.complete(|this| this == track);
        }
    }

    /// An encoder has nothing more, because its source is over.
    pub(super) fn dry(&mut self, track: Track, now: Duration) {
        let source = match track {
            Track::Sound => Source::Microphone,
            Track::Pictures => Source::Screen,
        };
        self.lost(source, now);
        self.complete(|this| this == track);
    }

    /// A source does not open, or is gone.
    pub(super) fn lost(&mut self, source: Source, now: Duration) {
        self.refuse(source.into());
        let ended = match source {
            Source::Microphone => Ended::MicrophoneLost,
            Source::App | Source::Screen => Ended::SourceClosed,
        };
        self.end(now, ended);
    }

    /// Somebody asks for the end.
    pub(super) fn stop(&mut self, now: Duration) {
        self.refuse(RecordingProblem::Stopped);
        self.end(now, Ended::Asked);
    }

    /// Time has passed.
    pub(super) fn tick(&mut self, now: Duration) {
        match self {
            Self::Running(reel) if reel.silent(now) => self.lost(Source::Microphone, now),
            Self::Running(reel) if now >= reel.from + reel.plan.longest => {
                self.end(now, Ended::TimeLimit);
            }
            // The mixer of a film goes on without a microphone.
            Self::Ending { reel, .. } if reel.silent(now) && !reel.plan.film() => {
                reel.tracks.clear();
            }
            Self::Ending { reel, .. } => reel.tracks.retain(|(_, until)| now < *until + REST),
            _ => {}
        }
    }

    /// It cannot begin, for this reason.
    pub(super) fn refuse(&mut self, problem: RecordingProblem) {
        if matches!(self, Self::Loading(_) | Self::Opening { .. }) {
            *self = Self::Refused(problem);
        }
    }

    /// Everything that was recorded, once it is all there.
    pub(super) fn wrap(&mut self) -> Option<(Reel, Ended)> {
        match mem::replace(self, Self::Writing) {
            Self::Ending { reel, ended } if reel.tracks.is_empty() => Some((reel, ended)),
            other => {
                *self = other;
                None
            }
        }
    }

    /// The file is made, or there was nothing to make one of.
    pub(super) fn written(&mut self, recorded: Result<Recorded, RecordingProblem>) {
        if matches!(self, Self::Writing) {
            *self = recorded.map_or_else(Self::Refused, Self::Done);
        }
    }

    pub(super) fn shown(&self) -> Recording {
        match self {
            Self::Loading(_) | Self::Opening { .. } => Recording::Opening,
            Self::Running(reel) => Recording::Running {
                milliseconds: milliseconds(reel.writer.length()),
                bytes: reel.writer.size() as u32,
                levels: reel.meter.levels().to_vec(),
            },
            Self::Ending { .. } | Self::Writing => Recording::Finishing,
            Self::Done(recorded) => Recording::Done(recorded.clone()),
            Self::Refused(problem) => Recording::Refused(*problem),
        }
    }

    /// True if this begins it.
    fn begin(&mut self, with: Awaits, at: Duration) -> bool {
        match mem::replace(self, Self::Writing) {
            Self::Opening {
                awaits, gone, plan, ..
            } if awaits == with => {
                *self = Self::Running(Reel::new(plan, at.max(gone)));
                true
            }
            other => {
                *self = other;
                false
            }
        }
    }

    fn end(&mut self, until: Duration, ended: Ended) {
        *self = match mem::replace(self, Self::Writing) {
            Self::Running(mut reel) => {
                let late = reel.heard.map_or(Duration::ZERO, |_| LATE);
                for (track, end) in &mut reel.tracks {
                    *end = (*end).min(match track {
                        Track::Sound => until + late,
                        Track::Pictures => until,
                    });
                }
                Self::Ending { reel, ended }
            }
            other => other,
        };
    }

    fn complete(&mut self, which: impl Fn(Track) -> bool) {
        if let Self::Ending { reel, .. } = self {
            reel.tracks.retain(|(track, _)| !which(*track));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ms(time: u64) -> Duration {
        Duration::from_millis(time)
    }

    fn packet(at: u64, length: u64, bytes: usize) -> Packet {
        Packet {
            at: ms(at),
            length: ms(length),
            data: vec![0; bytes],
        }
    }

    impl Take {
        /// Its devices open.
        fn new(plan: Plan) -> Self {
            let mut take = Self::Loading(plan);
            assert!(take.opens(Instant::now()));
            take
        }

        /// 20 ms of sound, through the encoder and out of it again.
        fn speak(&mut self, at: u64) -> bool {
            let kept = self.sound(ms(at), &[0; 20 * 48 * 2]);
            if kept {
                self.spoken(at);
            }
            kept
        }

        fn spoken(&mut self, at: u64) {
            let head = OpusHead::read(b"OpusHead\x01\x01\x38\x01\x80\xbb\0\0\0\0\0");
            self.packet(Encoded::Sound(head.unwrap()), packet(at, 20, 80));
        }

        fn draw(&mut self, at: u64, bytes: usize) -> bool {
            self.draw_with(at, |_| bytes).is_some()
        }

        /// How coarse a picture was, whose encoder makes that many bytes of it.
        fn draw_with(&mut self, at: u64, bytes: impl Fn(i32) -> usize) -> Option<i32> {
            let coarse = self.picture(ms(at))?;
            let picture = Encoded::Picture {
                size: (640, 360),
                key: true,
            };
            self.packet(picture, packet(at, 33, bytes(coarse)));
            Some(coarse)
        }

        fn finished(&mut self) -> Recorded {
            let (reel, ended) = self.wrap().expect("all of it is there");
            assert_eq!(self.shown(), Recording::Finishing);
            self.written(reel.recorded(ended));
            match self.shown() {
                Recording::Done(recorded) => recorded,
                other => panic!("{other:?}"),
            }
        }
    }

    /// A voice message with 100 ms in it, which began after 40 ms.
    fn message() -> Take {
        let mut take = Take::new(Plan::voice());
        for at in [40, 60, 80, 100, 120] {
            assert!(take.speak(at));
        }
        take
    }

    /// A recording of the screen with 99 ms of pictures and 80 ms of sound.
    fn film() -> Take {
        let mut take = Take::new(Plan::screen(true, false, MAX_FILE));
        for at in [40, 73, 106] {
            assert!(take.draw(at, 1_000));
        }
        assert!(!take.speak(20), "that is from before the first picture");
        for at in [40, 60, 80, 100] {
            assert!(take.speak(at));
        }
        take
    }

    /// Every state but Opening, with nothing left to happen in the last three.
    fn later() -> Vec<Take> {
        let mut ending = film();
        ending.stop(ms(120));
        let mut done = message();
        done.stop(ms(140));
        assert!(done.wrap().is_none(), "its last sound is not there yet");
        done.speak(440);
        done.finished();
        let refused = Take::Refused(RecordingProblem::Screen);
        vec![film(), ending, Take::Writing, done, refused]
    }

    fn refused(take: &Take) -> Option<RecordingProblem> {
        match take {
            Take::Refused(problem) => Some(*problem),
            _ => None,
        }
    }

    #[test]
    fn a_voice_message_begins_with_its_first_sound() {
        let mut take = Take::new(Plan::voice());
        take.microphone(ms(10));
        assert!(!take.draw(10, 100), "it has no pictures");
        assert_eq!(take.shown(), Recording::Opening);
        let levels = vec![0];
        let (milliseconds, bytes) = match message().shown() {
            Recording::Running {
                milliseconds,
                bytes,
                levels: heard,
            } if heard == levels => (milliseconds, bytes),
            other => panic!("{other:?}"),
        };
        assert_eq!(milliseconds, 100);
        assert!((400..1_000).contains(&bytes), "{bytes}");
    }

    #[test]
    fn a_screen_begins_with_a_picture_once_its_microphone_delivers() {
        let mut take = Take::new(Plan::screen(true, true, MAX_FILE));
        assert!(!take.draw(10, 100) && !take.speak(10));
        take.microphone(ms(20));
        assert!(!take.speak(20), "sound does not begin it");
        assert_eq!(take.shown(), Recording::Opening);
        assert!(take.draw(43, 100));
        assert!(matches!(take, Take::Running(_)));

        let mut take = Take::new(Plan::screen(true, false, MAX_FILE));
        assert!(take.draw(10, 100), "there is no microphone to wait for");
        for mut take in later() {
            let shown = take.shown();
            take.microphone(ms(120));
            assert_eq!(take.shown(), shown);
        }
    }

    #[test]
    fn no_sound_is_missing_after_a_picture_that_came_late() {
        let mut take = Take::new(Plan::screen(true, false, MAX_FILE));
        for at in [80, 100, 120, 140] {
            assert!(!take.speak(at));
        }
        assert!(take.draw(100, 1_000), "it shows what there is at 140");
        assert!(!take.draw(133, 1_000), "the time of this one is gone");
        assert!(take.speak(160) && take.draw(167, 1_000) && take.speak(180));
        take.stop(ms(200));
        assert!(!take.draw(200, 1_000));
        take.speak(200);
        assert_eq!(take.finished().milliseconds, 60);
    }

    #[test]
    fn what_never_delivers_is_named_after_five_seconds() {
        let voice = Plan::voice;
        let film = || Plan::screen(false, true, MAX_FILE);
        for (plan, delivers, problem) in [
            (voice(), false, RecordingProblem::Microphone),
            (film(), false, RecordingProblem::Microphone),
            (film(), true, RecordingProblem::Screen),
        ] {
            let begun = Instant::now();
            let mut take = Take::Loading(plan);
            take.waits(begun + ms(60_000));
            assert!(take.opens(begun), "it may take long to load");
            if delivers {
                take.microphone(ms(10));
            }
            assert!(take.opens(begun + ms(4_000)), "this is only the next step");
            take.waits(begun + ms(4_999));
            assert_eq!(take.shown(), Recording::Opening);
            take.waits(begun + ms(5_000));
            assert_eq!(refused(&take), Some(problem));
        }
        for mut take in later() {
            let shown = take.shown();
            take.waits(Instant::now() + ms(60_000));
            assert_eq!(take.shown(), shown);
        }
    }

    #[test]
    fn nothing_opens_or_begins_after_it_was_stopped() {
        let loading = Take::Loading(Plan::voice());
        for mut take in [loading, Take::new(Plan::voice())] {
            take.refuse(RecordingProblem::Stopped);
            assert_eq!(refused(&take), Some(RecordingProblem::Stopped));
            assert!(!take.opens(Instant::now()) && !take.speak(40));
            assert_eq!(refused(&take), Some(RecordingProblem::Stopped));
        }
        for mut take in later() {
            let shown = take.shown();
            assert!(!take.opens(Instant::now()));
            assert_eq!(take.shown(), shown);
        }
    }

    #[test]
    fn nothing_is_recorded_when_it_ends_before_it_began() {
        for source in [Source::Microphone, Source::App, Source::Screen] {
            let mut take = Take::new(Plan::screen(true, true, MAX_FILE));
            take.lost(source, ms(10));
            assert_eq!(refused(&take), Some(source.into()));
        }
        let mut take = Take::new(Plan::voice());
        take.stop(ms(10));
        assert_eq!(refused(&take), Some(RecordingProblem::Stopped));
        let mut take = Take::new(Plan::voice());
        take.dry(Track::Sound, ms(10));
        assert_eq!(refused(&take), Some(RecordingProblem::Microphone));
        let mut take = Take::new(Plan::voice());
        take.refuse(RecordingProblem::Runtime);
        assert_eq!(refused(&take), Some(RecordingProblem::Runtime));
        take.refuse(RecordingProblem::Microphone);
        assert_eq!(refused(&take), Some(RecordingProblem::Runtime), "the first");
        for mut take in later() {
            let shown = take.shown();
            take.refuse(RecordingProblem::Runtime);
            assert_eq!(take.shown(), shown);
        }
    }

    #[test]
    fn only_what_comes_from_before_the_end_is_kept() {
        let mut take = film();
        take.stop(ms(125));
        assert_eq!(take.shown(), Recording::Finishing);
        assert!(take.draw(115, 1_000), "a picture that was on its way");
        assert!(take.wrap().is_none());
        assert!(!take.draw(139, 1_000), "the pictures are complete");
        assert!(take.wrap().is_none(), "the sound is not");
        assert!(take.speak(120), "half of it is from before the end");
        let film = take.finished();
        assert_eq!((film.ended, film.size), (Ended::Asked, Some((640, 360))));
        assert_eq!(
            film.milliseconds, 99,
            "the last picture was seen until then"
        );
        let four_pictures = 4_000 + 5 * 80..5_000;
        assert!(four_pictures.contains(&film.file.len()));
    }

    #[test]
    fn words_from_before_the_end_may_still_arrive() {
        let mut take = message();
        take.stop(ms(140));
        for at in (140..420).step_by(20) {
            assert!(take.wrap().is_none() && take.speak(at));
        }
        take.stop(ms(400));
        // An encoder needs more sound to give the last of it away.
        for at in [420, 440, 460] {
            assert!(take.sound(ms(at), &[0; 20 * 48 * 2]));
        }
        assert!(take.wrap().is_none());
        take.spoken(420);
        let message = take.finished();
        assert_eq!((message.ended, message.milliseconds), (Ended::Asked, 400));
        assert_eq!(message.bars, [0; 4], "nothing from after that counts");

        let mut take = Take::new(Plan::screen(false, true, MAX_FILE));
        take.microphone(ms(30));
        assert!(take.draw(40, 1_000) && take.speak(40));
        take.lost(Source::Screen, ms(60));
        assert!(!take.draw(73, 1_000), "its pictures end at once");
        for at in (60..360).step_by(20) {
            assert!(take.wrap().is_none() && take.speak(at));
        }
        assert_eq!(take.finished().milliseconds, 320);
    }

    #[test]
    fn a_microphone_that_falls_silent_is_lost() {
        let film = || Plan::screen(true, true, MAX_FILE);
        for plan in [Plan::voice(), film()] {
            let shows = plan.film();
            let mut take = Take::new(plan);
            take.microphone(ms(40));
            take.draw(40, 1_000);
            for at in (40..140).step_by(20) {
                assert!(take.speak(at));
                take.microphone(ms(at + 20));
            }
            take.tick(ms(3_139));
            assert!(matches!(take, Take::Running(_)));
            take.tick(ms(3_140));
            assert!(take.wrap().is_none());
            take.tick(ms(3_160));
            if shows {
                // The app is heard until the end.
                take.speak(3_100);
                assert!(!take.draw(3_140, 1_000) && take.wrap().is_none());
                take.speak(3_440);
            }
            let recorded = take.finished();
            assert_eq!(recorded.ended, Ended::MicrophoneLost);
            let length = if shows { 3_080 } else { 100 };
            assert_eq!(recorded.milliseconds, length);
        }
        // Nobody waits much longer for one that fell silent before somebody stopped.
        let mut take = message();
        take.microphone(ms(140));
        take.stop(ms(2_000));
        take.tick(ms(3_139));
        assert!(take.wrap().is_none());
        take.tick(ms(3_140));
        assert_eq!(take.finished().ended, Ended::Asked);
        // Without a microphone nothing is missing.
        let mut take = Take::new(Plan::screen(true, false, MAX_FILE));
        take.draw(40, 1_000);
        take.tick(ms(60_000));
        assert!(matches!(take, Take::Running(_)));
    }

    #[test]
    fn every_loss_ends_it_and_the_first_reason_counts() {
        for (source, reason) in [
            (Source::Microphone, Ended::MicrophoneLost),
            (Source::App, Ended::SourceClosed),
            (Source::Screen, Ended::SourceClosed),
        ] {
            let mut take = film();
            take.lost(source, ms(120));
            take.stop(ms(130));
            take.lost(Source::Microphone, ms(130));
            assert!(matches!(take, Take::Ending { ended, .. } if ended == reason));
        }
        let mut take = film();
        take.dry(Track::Pictures, ms(139));
        take.speak(120);
        assert_eq!(take.finished().ended, Ended::SourceClosed);
        let mut take = message();
        take.dry(Track::Sound, ms(150));
        assert_eq!(take.finished().ended, Ended::MicrophoneLost);
    }

    #[test]
    fn it_ends_when_it_is_as_long_as_it_may_be() {
        let mut take = Take::new(Plan {
            longest: ms(50),
            ..Plan::voice()
        });
        for at in [40, 60, 80, 100] {
            take.speak(at);
        }
        take.tick(ms(89));
        assert!(matches!(take, Take::Running(_)));
        take.tick(ms(110));
        assert!(take.wrap().is_none());
        take.speak(120);
        let message = take.finished();
        assert_eq!(message.ended, Ended::TimeLimit);
        assert_eq!(message.milliseconds, 50, "and not a moment longer");

        let film = Plan::screen(false, true, MAX_FILE);
        for (plan, minutes) in [(Plan::voice(), 10), (film, 2)] {
            let mut take = Take::new(plan);
            take.microphone(ms(20));
            take.draw(40, 1_000);
            take.speak(40);
            let (length, end) = (minutes * 60_000, minutes * 60_000 + 40);
            take.microphone(ms(end));
            take.tick(ms(end - 1));
            assert!(matches!(take, Take::Running(_)));
            take.tick(ms(end));
            take.draw(end, 1_000);
            take.speak(end - 20);
            take.speak(end);
            assert_eq!(
                take.finished().milliseconds,
                length as u32,
                "no words after it"
            );
        }
    }

    #[test]
    fn it_ends_before_the_file_is_too_large() {
        let mut take = Take::new(Plan::screen(true, false, 20_000));
        let kept = (0..60).filter(|n| take.draw(40 + n * 33, 1_000)).count();
        assert!((15..20).contains(&kept), "{kept}");
        let film = take.finished();
        assert_eq!(film.ended, Ended::SizeLimit);
        assert!((15_000..=20_000).contains(&film.file.len()));
    }

    #[test]
    fn nobody_waits_long_for_what_is_missing() {
        let mut take = film();
        take.stop(ms(120));
        take.tick(ms(119) + REST);
        assert!(take.wrap().is_none());
        take.tick(ms(120) + REST);
        assert_eq!(take.finished().ended, Ended::Asked);
    }

    #[test]
    fn pictures_get_coarser_while_the_file_is_too_large_for_its_length() {
        let mut take = Take::new(Plan::screen(false, false, MAX_FILE));
        // Text that scrolls has twice as many bytes as there is room for, but only half as
        // many when it is as coarse as it can be.
        let bytes = |coarse| {
            let coarse = f64::from(coarse - FINE) / f64::from(COARSE - FINE);
            (RATE / 30.0 * (2.0 - 1.5 * coarse)) as usize
        };
        let film = (0..3_600).map(|n| take.draw_with(n * 100 / 3, bytes));
        let film: Vec<_> = film.map(|kept| kept.expect("none is left out")).collect();
        assert_eq!(film[0], FINE);
        let settled = |coarse: &i32| (48..=49).contains(coarse);
        assert!(film[1_800..].iter().all(settled));
        let still = |time: u64| take.draw_with(120_000 + time, |_| 100);
        assert_eq!([1_000, 8_000].map(still), [Some(44), Some(FINE)]);
    }

    #[test]
    fn pictures_are_left_out_where_coarse_ones_are_too_large() {
        let mut take = Take::new(Plan::screen(false, false, MAX_FILE));
        // Ten times as much as there is room for, for two minutes.
        let bytes = (RATE / 3.0) as usize;
        let kept = (0..3_600).filter(|n| take.draw(n * 100 / 3, bytes));
        let kept: Vec<_> = kept.collect();
        let first = kept.iter().zip(0..).take_while(|(n, nth)| *n == nth);
        assert_eq!(first.count(), 35, "some may come at once");
        assert!((390..400).contains(&kept.len()), "{}", kept.len());
        assert!(
            matches!(take, Take::Running(_)),
            "two minutes fit into a file"
        );
        take.stop(ms(120_000));
        assert!(take.draw(119_999, bytes), "the last one is not left out");
    }

    #[test]
    fn a_film_without_a_picture_is_refused() {
        type End = fn(&mut Take);
        let too_large: End = |take| assert!(take.draw(73, 60_000));
        let ends: [(End, _); 4] = [
            (too_large, RecordingProblem::Screen),
            (
                |take| take.dry(Track::Pictures, ms(80)),
                RecordingProblem::Screen,
            ),
            (
                |take| take.lost(Source::Microphone, ms(80)),
                RecordingProblem::Microphone,
            ),
            (|take| take.stop(ms(80)), RecordingProblem::Stopped),
        ];
        for (end, problem) in ends {
            let mut take = Take::new(Plan::screen(true, true, 50_000));
            take.microphone(ms(20));
            // The encoder of the pictures still works on the first one.
            assert_eq!(take.picture(ms(40)), Some(FINE));
            assert!(take.speak(40) && take.speak(60));
            end(&mut take);
            take.tick(ms(10_000));
            let (reel, ended) = take.wrap().unwrap();
            take.written(reel.recorded(ended));
            assert_eq!(refused(&take), Some(problem));
        }
    }

    #[test]
    fn what_comes_late_changes_nothing() {
        for mut take in later().into_iter().skip(2) {
            let shown = take.shown();
            assert!(!take.draw(150, 1_000) && !take.speak(150));
            for source in [Source::Microphone, Source::App, Source::Screen] {
                take.lost(source, ms(150));
            }
            take.dry(Track::Sound, ms(150));
            take.stop(ms(150));
            take.tick(ms(700_000));
            assert!(take.wrap().is_none());
            assert_eq!(take.shown(), shown);
        }
        for mut take in later() {
            let shown = take.shown();
            if !matches!(take, Take::Writing) {
                take.written(Err(RecordingProblem::Runtime));
                assert_eq!(take.shown(), shown);
            }
        }
    }
}
