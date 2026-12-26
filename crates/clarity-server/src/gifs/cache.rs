//! What the provider answered, in memory only.

use super::fetch::Failure;
use futures_util::{
    FutureExt,
    future::{BoxFuture, Shared, WeakShared},
};
use std::{
    collections::{BTreeMap, HashMap},
    future::ready,
    sync::{Arc, Mutex, MutexGuard},
    time::Duration,
};
use tokio::time::Instant;

pub(super) type Answer<T> = Result<T, Failure>;
/// An answer, and how long the provider took for it.
type Timed<T> = (Answer<T>, Duration);
type Request<T> = Shared<BoxFuture<'static, Timed<T>>>;

/// How long a failure stands before the provider is asked again.
const PAUSE: Duration = Duration::from_secs(10);
/// One slow moment of the provider must not slow everybody down for a day.
const LONGEST_WAIT: Duration = Duration::from_secs(2);

/// Something that people asked for. What has no slot is unknown.
///
/// States
/// - `Asking`: one request is under way, and everybody who asks joins it. The
///   slot does not keep the request alive: it ends when the last asker goes
///   away, and then the thing is unknown again.
/// - `Known`: the answer, or why there is none, and how long the provider took
///   for it. It becomes unknown when its time is over, or when others need its
///   room and it was used least recently.
///
/// Events
/// - `look`: somebody asks. This counts as a use.
/// - `begin`: a request for something unknown starts.
/// - `finish`: that request has its answer.
///
/// Invariants
/// - There is at most one living request for a thing, so its answer is never
///   out of date.
/// - All that is known together takes at most `most`.
enum Slot<T> {
    Asking(WeakShared<BoxFuture<'static, Timed<T>>>),
    Known {
        answer: Answer<T>,
        took: Duration,
        until: Instant,
        used: u64,
    },
}

enum Look<T> {
    Unknown,
    Asking(Request<T>),
    Known(Timed<T>),
}

struct Slots<T> {
    slots: HashMap<String, Slot<T>>,
    /// Keys of what is known, by last use.
    order: BTreeMap<u64, String>,
    uses: u64,
    size: usize,
    most: usize,
    measure: fn(&Answer<T>) -> usize,
    keep: Duration,
}

impl<T: Clone> Slots<T> {
    fn look(&mut self, key: &str, now: Instant) -> Look<T> {
        match self.slots.get_mut(key) {
            Some(Slot::Asking(request)) => request.upgrade().map_or(Look::Unknown, Look::Asking),
            Some(Slot::Known {
                answer,
                took,
                until,
                used,
            }) if now < *until => {
                self.order.remove(used);
                self.uses += 1;
                *used = self.uses;
                self.order.insert(self.uses, key.to_owned());
                Look::Known((answer.clone(), *took))
            }
            _ => Look::Unknown,
        }
    }

    fn begin(&mut self, key: String, request: &Request<T>) {
        self.forget(&key);
        // Requests that ended without an answer have left their slots behind.
        self.slots.retain(|_, slot| match slot {
            Slot::Asking(request) => request.upgrade().is_some(),
            Slot::Known { .. } => true,
        });
        if let Some(request) = request.downgrade() {
            self.slots.insert(key, Slot::Asking(request));
        }
    }

    fn finish(&mut self, key: String, (answer, took): Timed<T>, now: Instant) {
        self.size += (self.measure)(&answer);
        self.uses += 1;
        self.order.insert(self.uses, key.clone());
        let lasts = matches!(answer, Ok(_) | Err(Failure::TooLarge));
        let slot = Slot::Known {
            until: now + if lasts { self.keep } else { PAUSE },
            answer,
            took,
            used: self.uses,
        };
        self.slots.insert(key, slot);
        while self.size > self.most
            && let Some(oldest) = self.order.values().next().cloned()
        {
            self.forget(&oldest);
        }
    }

    fn forget(&mut self, key: &str) {
        if let Some(Slot::Known { answer, used, .. }) = self.slots.remove(key) {
            self.order.remove(&used);
            self.size -= (self.measure)(&answer);
        }
    }
}

pub(super) struct Cache<T>(Arc<Mutex<Slots<T>>>);

impl<T: Clone + Send + Sync + 'static> Cache<T> {
    /// Keeps answers for `keep`, and no more than `most` of what `measure`
    /// counts.
    pub fn new(most: usize, measure: fn(&Answer<T>) -> usize, keep: Duration) -> Self {
        Self(Arc::new(Mutex::new(Slots {
            slots: HashMap::new(),
            order: BTreeMap::new(),
            uses: 0,
            size: 0,
            most,
            measure,
            keep,
        })))
    }

    /// The answer for `key`: from memory, from the request that is under way,
    /// or else from `request`. It never comes sooner than the provider gave
    /// it, or people could measure what others have looked at.
    pub async fn get(
        &self,
        key: String,
        request: impl Future<Output = Timed<T>> + Send + 'static,
    ) -> Answer<T> {
        let asked = Instant::now();
        let request = {
            let mut slots = lock(&self.0);
            match slots.look(&key, asked) {
                Look::Known(known) => ready(known).boxed().shared(),
                Look::Asking(request) => request,
                Look::Unknown => {
                    let (cache, name) = (self.0.clone(), key.clone());
                    let request = async move {
                        let answer = request.await;
                        lock(&cache).finish(name, answer.clone(), Instant::now());
                        answer
                    };
                    let request = request.boxed().shared();
                    slots.begin(key, &request);
                    request
                }
            }
        };
        let (answer, took) = request.await;
        let early = took.min(LONGEST_WAIT).saturating_sub(asked.elapsed());
        if !early.is_zero() {
            tokio::time::sleep(early).await;
        }
        answer
    }

    pub fn size(&self) -> usize {
        lock(&self.0).size
    }
}

fn lock<T>(slots: &Mutex<Slots<T>>) -> MutexGuard<'_, Slots<T>> {
    slots.lock().expect("GIF cache")
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};
    use tokio::{sync::oneshot, task::JoinHandle};

    const KEEP: Duration = Duration::from_secs(60);

    /// Holds up to three answers.
    fn slots() -> Slots<u8> {
        let cache = Cache::new(3, |_| 1, KEEP);
        Arc::into_inner(cache.0).unwrap().into_inner().unwrap()
    }

    fn request() -> Request<u8> {
        std::future::pending().boxed().shared()
    }

    fn finish(slots: &mut Slots<u8>, key: &str, answer: Answer<u8>, now: Instant) {
        slots.finish(key.into(), (answer, Duration::ZERO), now);
    }

    fn known(slots: &mut Slots<u8>, key: &str, now: Instant) -> Option<Answer<u8>> {
        match slots.look(key, now) {
            Look::Known((answer, _)) => Some(answer),
            Look::Unknown => None,
            Look::Asking(_) => panic!("{key} is on its way"),
        }
    }

    #[test]
    fn an_answer_is_asked_for_once_and_stands_for_its_time() {
        let (mut slots, now) = (slots(), Instant::now());
        assert_eq!(known(&mut slots, "a", now), None);
        let first = request();
        slots.begin("a".into(), &first);
        let Look::Asking(second) = slots.look("a", now) else {
            panic!("a second request")
        };
        assert!(second.ptr_eq(&first));
        finish(&mut slots, "a", Ok(1), now);
        let end = now + KEEP;
        let last = end - Duration::from_millis(1);
        assert_eq!(known(&mut slots, "a", last), Some(Ok(1)));
        assert_eq!(known(&mut slots, "a", end), None);
        slots.begin("a".into(), &first);
        assert_eq!(slots.size, 0);
        finish(&mut slots, "a", Ok(2), end);
        assert_eq!(known(&mut slots, "a", end), Some(Ok(2)));
        assert_eq!(slots.size, 1);
    }

    #[test]
    fn a_failure_stands_for_a_few_seconds() {
        for failure in [Failure::Busy, Failure::Missing, Failure::Unavailable] {
            let (mut slots, now) = (slots(), Instant::now());
            slots.begin("a".into(), &request());
            finish(&mut slots, "a", Err(failure), now);
            let last = now + PAUSE - Duration::from_millis(1);
            assert_eq!(known(&mut slots, "a", last), Some(Err(failure)));
            assert_eq!(known(&mut slots, "a", now + PAUSE), None);
        }
    }

    #[test]
    fn what_is_too_large_stays_so_as_long_as_an_answer_stands() {
        let (mut slots, now) = (slots(), Instant::now());
        let too_large = Err(Failure::TooLarge);
        finish(&mut slots, "a", too_large, now);
        let last = now + KEEP - Duration::from_millis(1);
        assert_eq!(known(&mut slots, "a", last), Some(too_large));
        assert_eq!(known(&mut slots, "a", now + KEEP), None);
    }

    #[test]
    fn a_request_that_nobody_waits_for_leaves_nothing_behind() {
        let (mut slots, now) = (slots(), Instant::now());
        let waited_for = request();
        slots.begin("a".into(), &waited_for);
        slots.begin("b".into(), &request());
        assert_eq!(known(&mut slots, "b", now), None);
        slots.begin("c".into(), &request());
        assert!(!slots.slots.contains_key("b"));
        assert!(matches!(slots.look("a", now), Look::Asking(_)));
    }

    #[test]
    fn what_was_used_least_recently_makes_room() {
        let (mut slots, now) = (slots(), Instant::now());
        let waited_for = request();
        slots.begin("asked first".into(), &waited_for);
        for (key, answer) in [("a", Ok(1)), ("b", Ok(2)), ("c", Err(Failure::Missing))] {
            finish(&mut slots, key, answer, now);
        }
        assert_eq!(known(&mut slots, "a", now), Some(Ok(1)));
        finish(&mut slots, "d", Ok(4), now);
        assert_eq!(known(&mut slots, "b", now), None);
        finish(&mut slots, "e", Ok(5), now);
        assert_eq!(known(&mut slots, "c", now), None);
        for (key, answer) in [("a", 1), ("d", 4), ("e", 5)] {
            assert_eq!(known(&mut slots, key, now), Some(Ok(answer)));
        }
        assert_eq!((slots.size, slots.order.len()), (3, 3));
        assert!(matches!(slots.look("asked first", now), Look::Asking(_)));
    }

    #[tokio::test]
    async fn everybody_who_asks_gets_the_answer_of_one_request() {
        let cache = Cache::new(3, |_| 1, KEEP);
        let requests = Arc::new(AtomicUsize::new(0));
        let ask = || {
            let requests = requests.clone();
            cache.get("a".into(), async move {
                tokio::task::yield_now().await;
                (Ok(requests.fetch_add(1, Relaxed)), Duration::ZERO)
            })
        };
        assert_eq!(tokio::join!(ask(), ask(), ask()), (Ok(0), Ok(0), Ok(0)));
        assert_eq!(ask().await, Ok(0));
        assert_eq!(requests.load(Relaxed), 1);
        assert_eq!(cache.size(), 1);
    }

    #[tokio::test(start_paused = true)]
    async fn the_time_does_not_tell_what_others_have_asked_for() {
        let cache = Cache::new(9, |_| 1, KEEP);
        let ask = async |key: &str, answer: Answer<u8>, millis: u64| {
            let took = Duration::from_millis(millis);
            let request = async move {
                tokio::time::sleep(took).await;
                (answer, took)
            };
            let asked = Instant::now();
            assert_eq!(cache.get(key.into(), request).await, answer);
            asked.elapsed().as_millis()
        };
        for (key, answer) in [("a", Ok(1)), ("b", Err(Failure::Missing))] {
            assert_eq!(ask(key, answer, 300).await, 300);
            // The second time it comes from memory.
            assert_eq!(ask(key, answer, 300).await, 300);
        }
        let during = async {
            tokio::time::sleep(Duration::from_millis(100)).await;
            ask("c", Ok(3), 300).await
        };
        assert_eq!(tokio::join!(ask("c", Ok(3), 300), during), (300, 300));
        // But one slow moment does not slow down everybody after it.
        assert_eq!(ask("d", Ok(4), 9000).await, 9000);
        assert_eq!(ask("d", Ok(4), 9000).await, LONGEST_WAIT.as_millis());
    }

    /// Asks for one thing. The request ends when the sender answers.
    async fn ask(cache: &Arc<Cache<u8>>) -> (oneshot::Sender<u8>, JoinHandle<Answer<u8>>) {
        let (sender, answer) = oneshot::channel();
        let request = async {
            let answer = answer.await.map_err(|_| Failure::Unavailable);
            (answer, Duration::ZERO)
        };
        let cache = cache.clone();
        let asker = tokio::spawn(async move { cache.get("a".into(), request).await });
        tokio::task::yield_now().await;
        (sender, asker)
    }

    #[tokio::test]
    async fn the_others_get_the_answer_when_the_first_asker_goes_away() {
        let cache = Arc::new(Cache::new(3, |_| 1, KEEP));
        let (answer, first) = ask(&cache).await;
        let (_, second) = ask(&cache).await;
        first.abort();
        assert!(first.await.unwrap_err().is_cancelled());
        answer.send(7).unwrap();
        assert_eq!(second.await.unwrap(), Ok(7));
    }

    #[tokio::test]
    async fn a_request_ends_when_the_last_asker_goes_away() {
        let cache = Arc::new(Cache::new(3, |_| 1, KEEP));
        let (mut answer, first) = ask(&cache).await;
        let (_, second) = ask(&cache).await;
        first.abort();
        second.abort();
        answer.closed().await;
        let (answer, third) = ask(&cache).await;
        answer.send(7).unwrap();
        assert_eq!(third.await.unwrap(), Ok(7));
    }
}
