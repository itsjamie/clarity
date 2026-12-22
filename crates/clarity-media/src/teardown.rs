//! Background teardown threads and the exit-time drain that waits for them.
//!
//! Dismantling a connection or pipeline can stall for seconds (bounded ICE
//! settling, encoder session destruction), so [`Broadcast`](crate::Broadcast)
//! and [`Playback`](crate::Playback) run it on detached threads and their
//! `close`/`remove_viewer`/drop return promptly. The one place that must wait
//! is process exit: the NVIDIA driver's exit handlers deadlock against an
//! NVENC/NVDEC session being destroyed on another thread, so a process that
//! tears media down and then exits calls [`drain_teardowns`] in between.

use std::sync::{Arc, Mutex, OnceLock};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

fn registry() -> &'static Mutex<Vec<JoinHandle<()>>> {
    static REGISTRY: OnceLock<Mutex<Vec<JoinHandle<()>>>> = OnceLock::new();
    REGISTRY.get_or_init(|| Mutex::new(Vec::new()))
}

/// Runs `work` on a detached background thread, registered so
/// [`drain_teardowns`] can wait for it.
pub(crate) fn spawn_teardown(name: &str, work: impl FnOnce() + Send + 'static) {
    start(registry(), work, |run| {
        std::thread::Builder::new().name(name.to_owned()).spawn(run)
    })
    .unwrap_or_else(|error| tracing::warn!(%error, name, "a teardown thread could not start"));
}

fn start<W: FnOnce() + Send + 'static>(
    registry: &Mutex<Vec<JoinHandle<()>>>,
    work: W,
    spawn: impl FnOnce(Box<dyn FnOnce() + Send>) -> std::io::Result<JoinHandle<()>>,
) -> std::io::Result<()> {
    // A thread that cannot start drops its closure inside `spawn`. Dropping
    // media can enqueue more cleanup, which needs the registry. Keep the work
    // alive here until the lock is gone.
    let work = Arc::new(Mutex::new(Some(work)));
    let child = work.clone();
    // Publish the handle before a concurrent drain can observe an empty
    // registry. The child may itself enqueue decoder cleanup.
    let mut workers = registry.lock().expect("teardown lock");
    let handle = spawn(Box::new(move || {
        let work = child.lock().expect("teardown work").take();
        if let Some(work) = work {
            work();
        }
    }))?;
    workers.retain(|entry| !entry.is_finished());
    workers.push(handle);
    Ok(())
}

/// Waits, bounded by `limit`, until every media teardown currently running in
/// the background has finished; `true` when all of them did. Call before
/// process exit: teardown mid-flight in the NVIDIA driver deadlocks against
/// the driver's own exit handlers. Stragglers that outlive the limit remain
/// registered for a later drain.
pub fn drain_teardowns(limit: Duration) -> bool {
    drain(registry(), limit, std::thread::sleep)
}

fn drain(
    registry: &Mutex<Vec<JoinHandle<()>>>,
    limit: Duration,
    mut wait: impl FnMut(Duration),
) -> bool {
    let start = Instant::now();
    loop {
        // Leave running workers visible to other callers. A subscription
        // worker can release its last decoder and register more work.
        let finished: Vec<_> = {
            let mut workers = registry.lock().expect("teardown lock");
            if workers.is_empty() {
                return true;
            }
            workers
                .extract_if(.., |entry| entry.is_finished())
                .collect()
        };
        if finished.is_empty() {
            let remaining = limit.saturating_sub(start.elapsed());
            if remaining.is_zero() {
                return false;
            }
            wait(remaining.min(Duration::from_millis(25)));
        }
        for handle in finished {
            let _ = handle.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;

    #[test]
    fn work_that_cannot_start_may_enqueue_more_cleanup_as_it_drops() {
        struct Media(&'static Mutex<Vec<JoinHandle<()>>>);
        impl Drop for Media {
            fn drop(&mut self) {
                let handle = std::thread::spawn(|| {});
                self.0
                    .try_lock()
                    .expect("registry is free while media drops")
                    .push(handle);
            }
        }
        let workers: &'static Mutex<Vec<JoinHandle<()>>> = Box::leak(Box::default());
        let media = Media(workers);
        let work = move || drop(media);
        assert!(
            start(
                workers,
                work,
                |_| Err(std::io::ErrorKind::WouldBlock.into())
            )
            .is_err()
        );
        assert_eq!(workers.lock().unwrap().len(), 1);
        assert!(drain(workers, Duration::from_secs(2), std::thread::sleep));
    }

    #[test]
    fn a_drain_includes_follow_up_workers_and_keeps_them_visible_after_timeout() {
        let (release, blocked) = mpsc::channel();
        let workers = Mutex::new(vec![std::thread::spawn(move || blocked.recv().unwrap())]);
        let (finish, child) = mpsc::channel();
        let mut child = Some(child);
        let drained = drain(&workers, Duration::from_millis(100), |delay| {
            if let Some(child) = child.take() {
                assert!(!drain(&workers, Duration::ZERO, |_| unreachable!()));
                workers
                    .lock()
                    .unwrap()
                    .push(std::thread::spawn(move || child.recv().unwrap()));
                release.send(()).unwrap();
            }
            std::thread::sleep(delay);
        });
        assert!(!drained);
        assert!(!drain(&workers, Duration::ZERO, |_| unreachable!()));
        finish.send(()).unwrap();
        assert!(drain(&workers, Duration::from_secs(2), std::thread::sleep));
    }
}
