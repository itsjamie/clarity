//! Background teardown threads and the exit-time drain that waits for them.
//!
//! Dismantling a connection or pipeline can stall for seconds (bounded ICE
//! settling, encoder session destruction), so [`Broadcast`](crate::Broadcast)
//! and [`Playback`](crate::Playback) run it on detached threads and their
//! `close`/`remove_viewer`/drop return promptly. The one place that must wait
//! is process exit: the NVIDIA driver's exit handlers deadlock against an
//! NVENC/NVDEC session being destroyed on another thread, so a process that
//! tears media down and then exits calls [`drain_teardowns`] in between.

use std::sync::{Mutex, OnceLock};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

fn registry() -> &'static Mutex<Vec<JoinHandle<()>>> {
    static REGISTRY: OnceLock<Mutex<Vec<JoinHandle<()>>>> = OnceLock::new();
    REGISTRY.get_or_init(|| Mutex::new(Vec::new()))
}

/// Runs `work` on a detached background thread, registered so
/// [`drain_teardowns`] can wait for it.
pub(crate) fn spawn_teardown(name: &str, work: impl FnOnce() + Send + 'static) {
    // Publish the handle before a concurrent drain can observe an empty
    // registry. The child may itself enqueue decoder cleanup.
    let mut registry = registry().lock().expect("teardown lock");
    match std::thread::Builder::new()
        .name(name.to_owned())
        .spawn(work)
    {
        Ok(handle) => {
            registry.retain(|entry| !entry.is_finished());
            registry.push(handle);
        }
        Err(error) => tracing::warn!(%error, name, "a teardown thread could not start"),
    }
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
