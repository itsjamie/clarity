use std::{
    collections::{HashMap, VecDeque},
    hash::{BuildHasher, RandomState},
    sync::{Arc, Mutex, mpsc},
    time::{Duration, Instant},
};

type Buckets = HashMap<String, VecDeque<Instant>>;
const SHARDS: usize = 16;

#[derive(Debug, Clone)]
pub struct RateLimitService {
    entries: Arc<[Mutex<Buckets>; SHARDS]>,
    shard_hash: RandomState,
    window: Duration,
    available_keys: Arc<tokio::sync::Semaphore>,
    // Dropping the last service closes the channel and wakes the cleanup thread.
    _lifetime: mpsc::Sender<()>,
}

impl RateLimitService {
    #[must_use]
    pub fn per_minute() -> Self {
        Self::with_key_limit(crate::limits::LimitConfig::default().rate_limit_keys)
    }

    pub fn with_key_limit(limit: usize) -> Self {
        let window = Duration::from_secs(60);
        let available_keys = Arc::new(tokio::sync::Semaphore::new(limit));
        let released = Arc::clone(&available_keys);
        let entries = Arc::new(std::array::from_fn(|_| Mutex::new(HashMap::new())));
        let buckets = Arc::clone(&entries);
        let (lifetime, shutdown) = mpsc::channel();
        std::thread::spawn(move || {
            while let Err(mpsc::RecvTimeoutError::Timeout) = shutdown.recv_timeout(window) {
                for shard in buckets.iter() {
                    if let Ok(mut entries) = shard.lock() {
                        let before = entries.len();
                        sweep(&mut entries, Instant::now(), window);
                        released.add_permits(before - entries.len());
                    }
                }
            }
        });
        Self {
            entries,
            shard_hash: RandomState::new(),
            available_keys,
            window,
            _lifetime: lifetime,
        }
    }

    pub fn check(&self, scope: &str, key: &str, limit: u32) -> bool {
        self.charge(scope, key, limit, 1)
    }

    /// Counts this many events at once, or none of them if that is too much.
    pub fn charge(&self, scope: &str, key: &str, limit: u32, events: u32) -> bool {
        let bucket_key = format!("{scope}:{key}");
        let Ok(mut entries) = self.shard(&bucket_key).lock() else {
            return false;
        };
        if limit == 0 {
            return false;
        }
        let bucket = match entries.entry(bucket_key) {
            std::collections::hash_map::Entry::Occupied(entry) => entry.into_mut(),
            std::collections::hash_map::Entry::Vacant(entry) => {
                // Only new keys contend across shards. Never evict a live
                // bucket, which would forgive its rolling-window charges.
                let Ok(permit) = self.available_keys.try_acquire() else {
                    return false;
                };
                permit.forget(); // The sweep releases one permit per removed key.
                entry.insert(VecDeque::new())
            }
        };
        admit(bucket, limit, events, Instant::now(), self.window)
    }

    /// Forgets the latest events of somebody who was charged for too many.
    pub fn give_back(&self, scope: &str, key: &str, events: u32) {
        let bucket_key = format!("{scope}:{key}");
        if let Ok(mut entries) = self.shard(&bucket_key).lock()
            && let Some(bucket) = entries.get_mut(&bucket_key)
        {
            bucket.truncate(bucket.len().saturating_sub(events as usize));
        }
    }

    fn shard(&self, bucket_key: &str) -> &Mutex<Buckets> {
        &self.entries[self.shard_hash.hash_one(bucket_key) as usize % SHARDS]
    }
}

fn sweep(entries: &mut Buckets, now: Instant, window: Duration) {
    entries.retain(|_, values| {
        values
            .back()
            .is_some_and(|last| now.duration_since(*last) < window)
    });
}

#[derive(Debug)]
pub struct SessionRateLimiter {
    events: VecDeque<Instant>,
    limit: u32,
    window: Duration,
}

impl SessionRateLimiter {
    #[must_use]
    pub fn per_minute(limit: u32) -> Self {
        Self {
            events: VecDeque::new(),
            limit,
            window: Duration::from_secs(60),
        }
    }

    pub fn check(&mut self) -> bool {
        admit(&mut self.events, self.limit, 1, Instant::now(), self.window)
    }
}

// Use elapsed time so an instant near the clock origin cannot underflow
// when the process starts within one window of boot.
fn admit(
    events: &mut VecDeque<Instant>,
    limit: u32,
    more: u32,
    now: Instant,
    window: Duration,
) -> bool {
    while events
        .front()
        .is_some_and(|at| now.duration_since(*at) >= window)
    {
        events.pop_front();
    }
    let more = more as usize;
    if events.len() + more > limit as usize {
        return false;
    }
    events.extend(std::iter::repeat_n(now, more));
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn key_capacity_is_global_and_preserves_existing_windows() {
        let limiter = RateLimitService::with_key_limit(1);
        assert!(!limiter.check("deny", "user", 0));
        assert!(limiter.check("room", "source", 2));
        assert!(!limiter.clone().check("room", "other", 2));
        assert!(!limiter.check("auth", "source", 2));
        assert!(limiter.check("room", "source", 2));
        assert!(!limiter.check("room", "source", 2));
    }

    #[test]
    fn rejected_requests_do_not_extend_the_window() {
        let start = Instant::now();
        let window = Duration::from_secs(60);
        let mut events = VecDeque::new();
        assert!(admit(&mut events, 1, 1, start, window));
        assert!(!admit(&mut events, 1, 1, start + window / 2, window));
        assert!(admit(&mut events, 1, 1, start + window, window));
        assert!(!admit(&mut events, 0, 1, start + window * 2, window));
    }

    #[test]
    fn several_events_count_together_or_not_at_all() {
        let limiter = RateLimitService::per_minute();
        assert!(!limiter.charge("bytes", "source", 10, 11));
        assert!(limiter.charge("bytes", "source", 10, 8));
        assert!(!limiter.charge("bytes", "source", 10, 3));
        limiter.give_back("bytes", "source", 5);
        assert!(limiter.charge("bytes", "source", 10, 7));
        assert!(!limiter.check("bytes", "source", 10));
        // Nobody gets more than they were charged for.
        limiter.give_back("bytes", "source", 99);
        limiter.give_back("bytes", "other", 1);
        for source in ["source", "other"] {
            assert!(limiter.charge("bytes", source, 10, 10));
            assert!(!limiter.check("bytes", source, 10));
        }
    }

    #[test]
    fn sweep_expires_idle_buckets_and_preserves_recent_requests() {
        let start = Instant::now();
        let window = Duration::from_secs(60);
        let mut buckets = HashMap::from([
            ("idle".into(), VecDeque::from([start])),
            (
                "active".into(),
                VecDeque::from([start, start + Duration::from_secs(1)]),
            ),
        ]);
        sweep(&mut buckets, start + window, window);
        assert!(!buckets.contains_key("idle"));
        assert_eq!(buckets["active"].len(), 2);
    }

    #[test]
    fn concurrent_clones_enforce_one_limit_for_the_same_key() {
        let limiter = RateLimitService::per_minute();
        let accepted = std::thread::scope(|scope| {
            let workers: Vec<_> = (0..4)
                .map(|_| {
                    let limiter = limiter.clone();
                    scope.spawn(move || {
                        (0..32)
                            .filter(|_| limiter.check("room", "shared", 10))
                            .count()
                    })
                })
                .collect();
            workers
                .into_iter()
                .map(|worker| worker.join().unwrap())
                .sum::<usize>()
        });
        assert_eq!(accepted, 10);
    }

    #[test]
    fn rejects_requests_after_the_limit() {
        let limiter = RateLimitService::per_minute();
        assert!(limiter.check("room", "source", 2));
        assert!(limiter.check("room", "source", 2));
        assert!(!limiter.check("room", "source", 2));
        assert!(limiter.check("room", "other", 2));
    }
}
