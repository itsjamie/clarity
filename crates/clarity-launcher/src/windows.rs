//! Clarity's entry point on Windows. It finds GStreamer and starts the desktop
//! app with it, and helps the person install it when it is missing.
//!
//! The app itself links to GStreamer, so Windows cannot even load it without one.

mod copies;
mod download;
mod install;
mod job;
mod runtime;
mod setup;
#[path = "../../clarity-desktop/src/theme.rs"]
#[allow(dead_code)] // The palette and fonts are shared; setup needs only some.
mod theme;
mod window;
mod worker;

use setup::{Event, Problem, Reason, Setup, Step};
use std::{
    cell::RefCell,
    env,
    ffi::OsString,
    rc::Rc,
    thread,
    time::{Duration, Instant},
};
use tokio::sync::mpsc::unbounded_channel;
use windows_sys::Win32::{
    System::Diagnostics::Debug::{SEM_FAILCRITICALERRORS, SEM_NOOPENFILEERRORBOX, SetErrorMode},
    UI::WindowsAndMessaging::{ASFW_ANY, AllowSetForegroundWindow},
};
use worker::{Task, Workers};

/// How long the check may take before a window says what is going on. GStreamer
/// needs several seconds once, to list its plugins.
const QUIET: Duration = Duration::from_millis(700);

/// Follows the startup check without a window. Returns the state to show, or
/// `Launched` when there is nothing to show.
fn quietly(mut state: Setup, limit: Option<Duration>) -> Setup {
    let started = Instant::now();
    while let Setup::Working(step, attempt) = &mut state {
        let opening = *step == Step::Opening;
        match attempt.try_recv() {
            Ok(event) => state.transition(event),
            // The app is on its way; its own window is next.
            Err(_) if !opening && limit.is_some_and(|limit| started.elapsed() > limit) => break,
            Err(_) => thread::sleep(Duration::from_millis(10)),
        }
    }
    state
}

/// What this start was asked for, for this program and for the app.
fn arguments() -> Vec<OsString> {
    counting(env::args_os().skip(1).collect())
}

/// Any web page can open a link of Clarity Share. So nothing that comes with one
/// counts as an option.
fn counting(all: Vec<OsString>) -> Vec<OsString> {
    const SCHEME: &str = "clarity-share:";
    let link = |arg: &&OsString| {
        let arg = arg.to_string_lossy();
        let start = arg.get(..SCHEME.len());
        start.is_some_and(|start| start.eq_ignore_ascii_case(SCHEME))
    };
    match all.iter().find(link) {
        Some(link) => vec![link.clone()],
        None => all,
    }
}

pub fn run() -> eframe::Result {
    // A program that cannot load a library ends with an error Clarity can explain.
    // Without this Windows shows its own message and the program waits behind it.
    // The programs started from here inherit the setting.
    // SAFETY: only sets flags of this process.
    unsafe { SetErrorMode(SEM_FAILCRITICALERRORS | SEM_NOOPENFILEERRORBOX) };
    let arguments = arguments();
    let argument = |name: &str| arguments.iter().any(|arg| arg == name);
    if argument("--check-runtime") {
        let found = runtime::check(runtime::candidates(), &|| false);
        std::process::exit(i32::from(found.is_err()));
    }
    // For release tests: the window's own installation, without the window.
    if argument("--install-runtime") {
        let (tx, _rx) = unbounded_channel();
        std::process::exit(match install::install(false, &tx) {
            Ok(_) => 0,
            Err(problem) => {
                eprintln!(
                    "{} {}",
                    problem.message(),
                    problem.detail().unwrap_or_default()
                );
                1
            }
        });
    }
    let background = argument("--background");
    if !background {
        // The person just opened Clarity, so its window may come to the front. Windows
        // gives that right to this process, and the app needs it, new or running.
        // SAFETY: a call without memory.
        unsafe { AllowSetForegroundWindow(ASFW_ANY) };
    }
    let workers = Rc::new(RefCell::new(Workers::default()));
    let state = if argument("--setup") {
        Setup::Choose(Reason::Needs(Problem::Missing))
    } else {
        let mut state = Setup::Choose(Reason::Needs(Problem::Missing));
        let (step, attempt) = workers.borrow_mut().start(Task::Start);
        state.transition(Event::Start(step, attempt));
        let state = quietly(state, (!background).then_some(QUIET));
        if background || matches!(state, Setup::Launched) {
            return Ok(());
        }
        state
    };
    let result = window::open(state, workers.clone());
    if result.is_err() {
        window::system_message(&Problem::Missing);
    }
    // Closing the window stopped a running attempt. Let it clean up.
    if let Ok(workers) = Rc::try_unwrap(workers) {
        workers.into_inner().finish(Duration::from_secs(10));
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_link_reaches_the_app_and_nothing_else_that_came_with_it_counts() {
        let list = |all: &[&str]| all.iter().map(OsString::from).collect::<Vec<_>>();
        for link in [
            "clarity-share:https://clarity.example/join#0123456789abcdef0123456789abcdef",
            "Clarity-Share:anything",
        ] {
            for with in [
                vec![link],
                vec![link, "--setup"],
                vec!["--install-runtime", link, "--background"],
            ] {
                assert_eq!(counting(list(&with)), list(&[link]), "{with:?}");
            }
        }
        for none in [vec![], vec!["--background"], vec!["--setup", "more"]] {
            assert_eq!(counting(list(&none)), list(&none));
        }
    }

    fn starting() -> (tokio::sync::mpsc::UnboundedSender<Event>, Setup) {
        let (tx, rx) = unbounded_channel();
        (tx, Setup::Working(Step::Starting, rx))
    }

    #[test]
    fn a_quick_start_never_shows_a_window() {
        let (tx, state) = starting();
        tx.send(Event::Step(Step::Opening)).unwrap();
        // The app takes longer to appear than the quiet time.
        let sender = thread::spawn(move || {
            thread::sleep(Duration::from_millis(80));
            tx.send(Event::Launched).unwrap();
        });
        assert!(matches!(
            quietly(state, Some(Duration::from_millis(20))),
            Setup::Launched
        ));
        sender.join().unwrap();
    }

    #[test]
    fn a_slow_check_hands_over_to_the_window_and_keeps_running() {
        let (tx, state) = starting();
        let mut state = quietly(state, Some(Duration::from_millis(20)));
        let Setup::Working(Step::Starting, attempt) = &mut state else {
            panic!("the check was dropped")
        };
        tx.send(Event::Launched).unwrap();
        assert!(matches!(attempt.try_recv(), Ok(Event::Launched)));
    }

    #[test]
    fn a_missing_runtime_asks_at_once() {
        let (tx, state) = starting();
        tx.send(Event::Failed(Problem::Missing)).unwrap();
        assert!(matches!(
            quietly(state, Some(Duration::from_secs(60))),
            Setup::Choose(Reason::Needs(Problem::Missing))
        ));
    }

    #[test]
    fn a_background_start_waits_without_a_limit() {
        let (tx, state) = starting();
        let sender = thread::spawn(move || {
            thread::sleep(Duration::from_millis(60));
            tx.send(Event::Failed(Problem::Missing)).unwrap();
        });
        assert!(matches!(quietly(state, None), Setup::Choose(_)));
        sender.join().unwrap();
    }
}
