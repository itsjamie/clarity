//! Runs attempts on their own threads.

use super::{
    install, runtime,
    setup::{Attempt, Event, Problem, Step},
};
use std::{
    path::PathBuf,
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};
use tokio::sync::mpsc::{UnboundedSender, unbounded_channel};

pub enum Task {
    /// Look for a runtime that is already here.
    Start,
    /// Use the runtime in this folder.
    Use(PathBuf),
    /// Get Clarity's own copy.
    Install,
    /// The same, in place of the copy that is there.
    Reinstall,
}

/// Threads of the attempts so far. An attempt that lost its channel still needs
/// a moment to end the installer and delete its files.
#[derive(Default)]
pub struct Workers(Vec<JoinHandle<()>>);

impl Workers {
    pub fn start(&mut self, task: Task) -> (Step, Attempt) {
        let (tx, rx) = unbounded_channel();
        let step = match task {
            Task::Start => Step::Starting,
            Task::Use(_) => Step::Checking,
            Task::Install | Task::Reinstall => Step::Downloading(0),
        };
        self.0.retain(|worker| !worker.is_finished());
        self.0.push(thread::spawn(move || {
            let end = match run(task, &tx) {
                Ok(()) => Event::Launched,
                Err(problem) => Event::Failed(problem),
            };
            let _ = tx.send(end);
        }));
        (step, rx)
    }

    /// Waits for stopped attempts to clean up before the process ends.
    pub fn finish(self, limit: Duration) {
        let until = Instant::now() + limit;
        while Instant::now() < until && self.0.iter().any(|worker| !worker.is_finished()) {
            thread::sleep(Duration::from_millis(20));
        }
    }
}

fn run(task: Task, tx: &UnboundedSender<Event>) -> Result<(), Problem> {
    let stopped = || tx.is_closed();
    let (root, chosen) = match task {
        Task::Start => (runtime::check(runtime::candidates(), &stopped)?, false),
        Task::Use(root) => (
            runtime::check(vec![root], &stopped).map_err(|problem| match problem {
                Problem::Missing => Problem::NotRuntime,
                other => other,
            })?,
            true,
        ),
        Task::Install => (install::install(false, tx)?, false),
        Task::Reinstall => (install::install(true, tx)?, false),
    };
    // Setup was closed: do not open an app nobody is waiting for.
    if tx.send(Event::Step(Step::Opening)).is_err() {
        return Ok(());
    }
    if chosen {
        // Without this file the next start still finds the shared folders and
        // Clarity's own copy, so failing to write it must not stop the app.
        let _ = runtime::remember_choice(&root);
    }
    runtime::launch(&root)?;
    install::clean();
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_wrong_choice_is_explained_and_does_not_open_the_app() {
        let dir = tempfile::tempdir().unwrap();
        let mut workers = Workers::default();
        let (step, mut rx) = workers.start(Task::Use(dir.path().to_owned()));
        assert_eq!(step, Step::Checking);
        assert!(matches!(
            rx.blocking_recv(),
            Some(Event::Failed(Problem::NotRuntime))
        ));
        workers.finish(Duration::from_secs(5));
    }
}
