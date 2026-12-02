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
    // Dropping the last service closes the channel and wakes the cleanup thread.
    _lifetime: mpsc::Sender<()>,
}

impl RateLimitService {
    #[must_use]
    pub fn per_minute() -> Self {
        let window = Duration::from_secs(60);
        let entries = Arc::new(std::array::from_fn(|_| Mutex::new(HashMap::new())));
        let buckets = Arc::clone(&entries);
        let (lifetime, shutdown) = mpsc::channel();
        std::thread::spawn(move || {
            while let Err(mpsc::RecvTimeoutError::Timeout) = shutdown.recv_timeout(window) {
                for shard in buckets.iter() {
                    if let Ok(mut entries) = shard.lock() {
                        sweep(&mut entries, Instant::now(), window);
                    }
                }
            }
        });
        Self {
            entries,
            shard_hash: RandomState::new(),
            window,
            _lifetime: lifetime,
        }
    }

    pub fn check(&self, scope: &str, key: &str, limit: u32) -> bool {
        let bucket_key = format!("{scope}:{key}");
        let shard = self.shard_hash.hash_one(&bucket_key) as usize % SHARDS;
        let Ok(mut entries) = self.entries[shard].lock() else {
            return false;
        };
        let now = Instant::now();
        let cutoff = now.checked_sub(self.window).unwrap_or(now);
        let bucket = entries.entry(bucket_key).or_default();
        while bucket.front().is_some_and(|timestamp| *timestamp <= cutoff) {
            bucket.pop_front();
        }
        if bucket.len() >= limit as usize {
            return false;
        }
        bucket.push_back(now);
        true
    }
}

fn sweep(entries: &mut HashMap<String, VecDeque<Instant>>, now: Instant, window: Duration) {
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
        let now = Instant::now();
        let cutoff = now.checked_sub(self.window).unwrap_or(now);
        while self
            .events
            .front()
            .is_some_and(|timestamp| *timestamp <= cutoff)
        {
            self.events.pop_front();
        }
        if self.events.len() >= self.limit as usize {
            return false;
        }
        self.events.push_back(now);
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
