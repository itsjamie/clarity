//! The files of GIFs, on their way from the server and in memory.

use std::{
    collections::HashMap,
    sync::Arc,
    time::{Duration, Instant},
};

use tokio::{
    runtime::Handle,
    sync::oneshot::{self, error::TryRecvError},
};

use super::fetch::{Failure, Of, Way};

/// The server remembers for ten seconds that it could not get a GIF.
const AGAIN: Duration = Duration::from_secs(15);
/// It counts the last minute, so there is room for another one soon.
const SOON: Duration = Duration::from_secs(5);
/// How many are on their way at once.
const AT_ONCE: usize = 6;
/// How many bytes stay in memory for when they are wanted again.
const KEPT: usize = 64 * 1024 * 1024;
/// No more are loaded while what is on screen has this many.
const MOST: usize = 2 * KEPT;

/// One file from the server. `R` is the answer to come, and `B` its bytes.
///
/// ```text
/// Wanted  --it is its turn-->                         Going
/// Going   --the file is here-->                       Here
/// Going   --anything else-->                          Failed
/// Failed  --another pass | it is time | "Try again"-> Wanted
/// Here    --nobody can read it-->                     Failed, as gone
/// any     --nobody wants it any more-->               dropped, with its request. Here stays while
///                                                     there is room
/// ```
///
/// A GIF that is gone waits for the user or for another pass. All others are asked for again by
/// themselves. `trouble` says that this place shows that it failed, and goes on to show it until a
/// file is here or the user tries again. Too many at once, or a pass from before the server started
/// again, is nothing to show. What is Here stays when the pass changes. No state is terminal.
enum Load<R, B> {
    Wanted {
        trouble: bool,
    },
    Going {
        answer: R,
        /// What it was asked for with.
        pass: String,
        trouble: bool,
    },
    Here(B),
    Failed {
        why: Failure,
        pass: String,
        at: Instant,
        trouble: bool,
    },
}

/// What the place of a GIF gets to know about a file.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Look<B> {
    Waits,
    Here(B),
    Trouble,
    /// There is none.
    Gone,
}

impl<R, B: Clone> Load<R, B> {
    fn look(&self) -> Look<B> {
        match self {
            Self::Here(bytes) => Look::Here(bytes.clone()),
            Self::Failed {
                why: Failure::Gone, ..
            } => Look::Gone,
            Self::Wanted { trouble }
            | Self::Going { trouble, .. }
            | Self::Failed { trouble, .. } => match trouble {
                true => Look::Trouble,
                false => Look::Waits,
            },
        }
    }

    fn begin(&mut self, new: R, with: &str) {
        if let Self::Wanted { trouble } = *self {
            *self = Self::Going {
                answer: new,
                pass: with.into(),
                trouble,
            };
        }
    }

    fn answered(&mut self, answer: Result<B, Failure>, now: Instant) {
        let Self::Going { pass, trouble, .. } = self else {
            return;
        };
        *self = match answer {
            Ok(bytes) => Self::Here(bytes),
            Err(why) => Self::Failed {
                why,
                pass: std::mem::take(pass),
                at: now,
                trouble: *trouble || matches!(why, Failure::Gone | Failure::Unavailable),
            },
        };
    }

    /// Nobody can show what came.
    fn broken(&mut self, pass: &str, now: Instant) {
        if matches!(self, Self::Here(_)) {
            *self = Self::Failed {
                why: Failure::Gone,
                pass: pass.into(),
                at: now,
                trouble: true,
            };
        }
    }

    /// Returns when it is time for another try.
    fn wait(&mut self, current: &str, now: Instant) -> Option<Instant> {
        let Self::Failed {
            why,
            pass,
            at,
            trouble,
        } = self
        else {
            return None;
        };
        let next = match why {
            Failure::Gone => None,
            Failure::Refused | Failure::Busy => Some(*at + SOON),
            Failure::Unavailable => Some(*at + AGAIN),
        };
        if pass != current || next.is_some_and(|next| next <= now) {
            *self = Self::Wanted { trouble: *trouble };
            return None;
        }
        next
    }

    fn again(&mut self) {
        if !matches!(self, Self::Here(_)) {
            *self = Self::Wanted { trouble: false };
        }
    }
}

pub(super) type Bytes = Arc<[u8]>;
type Answer = oneshot::Receiver<Result<Vec<u8>, Failure>>;

struct Entry {
    load: Load<Answer, Bytes>,
    /// The last frame that wanted it, and when in it.
    frame: u64,
    turn: usize,
    /// It is on screen, and not only close to it.
    seen: bool,
}

#[derive(Default)]
pub(super) struct Loads {
    files: HashMap<(String, Of), Entry>,
    /// Counts the frames, and what each of them wanted.
    frame: u64,
    turn: usize,
}

impl Loads {
    /// Asks for a file in every frame that needs it.
    pub fn want(&mut self, name: &str, of: Of, seen: bool) -> Look<Bytes> {
        self.turn += 1;
        let frame = self.frame;
        let entry = self.files.entry((name.into(), of));
        let entry = entry.or_insert_with(|| Entry {
            load: Load::Wanted { trouble: false },
            frame,
            turn: 0,
            seen,
        });
        // The same GIF can have more than one place.
        entry.seen = seen || entry.seen && entry.frame == frame;
        (entry.frame, entry.turn) = (frame, self.turn);
        entry.load.look()
    }

    /// Whether somebody asked for the whole file in vain.
    pub fn gone(&self, name: &str) -> bool {
        let entry = self.files.get(&(name.to_owned(), Of::File));
        entry.is_some_and(|entry| entry.load.look() == Look::Gone)
    }

    pub fn again(&mut self, name: &str) {
        for (_, entry) in self.files.iter_mut().filter(|it| it.0.0 == name) {
            entry.load.again();
        }
    }

    pub fn broken(&mut self, name: &str, of: Of, pass: &str) {
        if let Some(entry) = self.files.get_mut(&(name.into(), of)) {
            entry.load.broken(pass, Instant::now());
        }
    }

    /// Without a file there is none.
    #[cfg(any(test, debug_assertions))]
    pub fn pose(&mut self, name: &str, of: Of, file: Option<Vec<u8>>) {
        let load = match file {
            Some(bytes) => Load::Here(bytes.into()),
            None => Load::Failed {
                why: Failure::Gone,
                pass: super::DEMO.into(),
                at: Instant::now(),
                trouble: true,
            },
        };
        let entry = Entry {
            load,
            frame: u64::MAX,
            turn: 0,
            seen: false,
        };
        self.files.insert((name.into(), of), entry);
    }

    /// Before each frame: takes the answers, and asks for what the last frame wanted.
    pub fn drive(&mut self, ctx: &egui::Context, runtime: Option<&Handle>, way: &Way) {
        let (last, now) = (self.frame, Instant::now());
        (self.frame, self.turn) = (last + 1, 0);
        // A request ends with its receiver.
        self.files
            .retain(|_, entry| entry.frame >= last || matches!(entry.load, Load::Here(_)));
        let mut going = 0;
        for entry in self.files.values_mut() {
            if let Load::Going { answer, .. } = &mut entry.load {
                let answer = match answer.try_recv() {
                    Ok(answer) => answer.map(Bytes::from),
                    Err(TryRecvError::Closed) => Err(Failure::Unavailable),
                    Err(TryRecvError::Empty) => {
                        going += 1;
                        continue;
                    }
                };
                entry.load.answered(answer, now);
            }
            if let Some(next) = entry.load.wait(&way.pass, now) {
                ctx.request_repaint_after(next - now);
            }
        }
        let room = self.make_room(last);
        let Some(runtime) = runtime.filter(|_| room && !way.pass.is_empty()) else {
            return;
        };
        let waits = |entry: &Entry| matches!(entry.load, Load::Wanted { .. });
        let mut next: Vec<_> = self.files.iter_mut().filter(|it| waits(it.1)).collect();
        next.sort_by_key(|(_, entry)| (!entry.seen, entry.turn));
        for ((name, of), entry) in next.into_iter().take(AT_ONCE.saturating_sub(going)) {
            let (mut send, answer) = oneshot::channel();
            entry.load.begin(answer, &way.pass);
            let (ctx, picture) = (ctx.clone(), way.clone().picture(name.clone(), *of));
            runtime.spawn(async move {
                tokio::select! {
                    biased;
                    () = send.closed() => {}
                    answer = picture => {
                        let _ = send.send(answer);
                        ctx.request_repaint();
                    }
                }
            });
        }
    }

    /// Lets go of what nobody has wanted for the longest time. False while what is on screen alone is
    /// too much.
    fn make_room(&mut self, last: u64) -> bool {
        let size = |entry: &Entry| match &entry.load {
            Load::Here(bytes) => bytes.len(),
            _ => 0,
        };
        let mut all: usize = self.files.values().map(size).sum();
        while all > KEPT {
            let idle = self.files.iter().filter(|it| it.1.frame < last);
            let Some((oldest, entry)) = idle.min_by_key(|it| it.1.frame) else {
                break;
            };
            all -= size(entry);
            let oldest = oldest.clone();
            self.files.remove(&oldest);
        }
        all <= MOST
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    type One = Load<u8, &'static str>;
    const NEW: One = Load::Wanted { trouble: false };

    /// Asked for with the pass "one", and refused for this reason.
    fn failed(why: Failure, now: Instant) -> One {
        let mut load = NEW;
        load.begin(1, "one");
        load.answered(Err(why), now);
        load
    }

    fn waits(load: &One) -> bool {
        matches!(load, Load::Wanted { .. })
    }

    #[test]
    fn a_file_is_asked_for_once_and_stays() {
        let now = Instant::now();
        let mut load = NEW;
        assert_eq!(load.look(), Look::Waits);
        load.begin(1, "one");
        load.begin(2, "one");
        assert!(matches!(load, Load::Going { answer: 1, .. }));
        assert_eq!(load.look(), Look::Waits);
        load.answered(Ok("cat"), now);
        assert_eq!(load.look(), Look::Here("cat"));
        // Neither a late answer nor a new pass or another try takes it away.
        load.answered(Err(Failure::Gone), now);
        assert_eq!(load.wait("two", now + AGAIN), None);
        load.again();
        assert_eq!(load.look(), Look::Here("cat"));
    }

    #[test]
    fn one_that_is_gone_waits_for_the_user_or_another_pass() {
        let now = Instant::now();
        let mut load = failed(Failure::Gone, now);
        assert_eq!(load.look(), Look::Gone);
        assert_eq!(load.wait("one", now + 100 * AGAIN), None);
        assert_eq!(load.look(), Look::Gone);
        load.again();
        assert_eq!(load.look(), Look::Waits);
        let mut load = failed(Failure::Gone, now);
        load.wait("two", now);
        assert!(waits(&load));
        // The box stays until it is known to be better.
        assert_eq!(load.look(), Look::Trouble);
        load.begin(1, "two");
        assert_eq!(load.look(), Look::Trouble);
    }

    #[test]
    fn what_is_only_too_much_or_lost_for_now_is_asked_for_again_by_itself() {
        let now = Instant::now();
        for (why, after, look) in [
            (Failure::Busy, SOON, Look::Waits),
            (Failure::Refused, SOON, Look::Waits),
            (Failure::Unavailable, AGAIN, Look::Trouble),
        ] {
            let mut load = failed(why, now);
            assert_eq!(load.look(), look, "{why:?}");
            let early = now + after - Duration::from_millis(1);
            assert_eq!(load.wait("one", early), Some(now + after));
            assert!(!waits(&load));
            load.wait("one", now + after);
            assert!(waits(&load) && load.look() == look, "{why:?}");
        }
    }

    #[test]
    fn a_new_pass_counts_at_once() {
        let now = Instant::now();
        let mut load = failed(Failure::Refused, now);
        load.wait("two", now);
        assert!(waits(&load));
    }

    #[test]
    fn a_file_that_nobody_can_read_is_as_good_as_gone() {
        let now = Instant::now();
        let mut load = NEW;
        load.broken("one", now);
        assert!(waits(&load), "there is none yet");
        load.begin(1, "one");
        load.answered(Ok("cat"), now);
        load.broken("one", now);
        assert_eq!(load.look(), Look::Gone);
        assert_eq!(load.wait("one", now + 100 * AGAIN), None);
        load.again();
        assert!(waits(&load));
    }

    #[test]
    fn what_nobody_wanted_for_the_longest_time_makes_room() {
        let ctx = egui::Context::default();
        let mut loads = Loads::default();
        let drive = |loads: &mut Loads| loads.drive(&ctx, None, &Way::default());
        let has = |loads: &Loads, name: &str| loads.files.contains_key(&(name.into(), Of::File));
        for name in ["one", "two", "three"] {
            loads.pose(name, Of::File, Some(vec![0; KEPT / 2]));
            loads.want(name, Of::File, true);
            drive(&mut loads);
        }
        drive(&mut loads);
        assert!(!has(&loads, "one") && has(&loads, "two") && has(&loads, "three"));
        // What is on screen stays in any case.
        loads.pose("four", Of::File, Some(vec![0; KEPT]));
        for _ in 0..3 {
            loads.want("three", Of::File, true);
            loads.want("four", Of::File, true);
            drive(&mut loads);
        }
        assert!(!has(&loads, "two") && has(&loads, "three") && has(&loads, "four"));
        // One that has no file yet is forgotten at once.
        loads.want("five", Of::File, true);
        drive(&mut loads);
        assert!(has(&loads, "five"));
        drive(&mut loads);
        assert!(!has(&loads, "five"));
    }
}
