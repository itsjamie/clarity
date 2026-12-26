//! The setup flow. Pure: the window and the attempt's thread do the work.

use tokio::sync::mpsc::UnboundedReceiver;

/// What the running attempt is doing. The numbers are bytes.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Step {
    /// The check every start runs, shown only when it takes longer than a moment.
    Starting,
    /// Total bytes written across the parts of one file. A full restart resets it.
    Downloading(u64),
    /// The connection is gone. The download goes on when it is back.
    Reconnecting(u64),
    Installing(u64),
    Checking,
    /// A checked runtime is starting the app.
    Opening,
}

/// Why Clarity cannot start yet.
#[derive(Debug)]
pub enum Problem {
    /// Nothing is installed: the ordinary first start.
    Missing,
    /// The chosen file is not part of a runtime Clarity can use.
    NotRuntime,
    /// A copy was found, but the media check failed.
    Unusable(String),
    /// The same for the copy that Clarity installed.
    OwnCopy(String),
    /// Another setup is running.
    Busy,
    /// Smart App Control or another Windows policy refused to load it.
    Blocked(String),
    /// The server could not be reached, or stayed away for a long time.
    Offline(String),
    /// The server no longer offers this installer, or refused to send it.
    Unavailable(String),
    /// The file is not the one Clarity Share expects. It was never run.
    Damaged,
    NoSpace {
        needed: u64,
        free: u64,
    },
    /// GStreamer's own installer failed.
    Installer(String),
    /// The runtime works, but the desktop app did not start.
    App(String),
}

impl Problem {
    /// One or two sentences: what happened and what to do.
    pub fn message(&self) -> String {
        match self {
            Self::Missing => "Clarity Share uses GStreamer, free and open source software, to play and share sound and video. It only needs to be installed once.".into(),
            Self::NotRuntime => "Clarity Share needs GStreamer 1.28 or newer, built for MSVC x86_64. The folder you chose doesn’t hold one.".into(),
            Self::Unusable(_) => "The copy on this PC doesn’t work with Clarity Share, which can install its own without changing that one.".into(),
            Self::OwnCopy(_) => "GStreamer is installed, but the sound and video check didn’t pass. Check again, or install it again if that doesn’t help.".into(),
            Self::Busy => "Clarity Share is being set up in another window. When that’s done, check again here.".into(),
            Self::Blocked(_) => "Smart App Control is probably on. It stops programs that aren’t signed, and GStreamer’s files aren’t. You can still use Clarity Share in your browser.".into(),
            Self::Offline(_) => "Clarity Share couldn’t reach GStreamer’s website. Check your internet connection and try again.".into(),
            Self::Unavailable(_) => "GStreamer’s website didn’t offer the download. Try again later, or install GStreamer yourself.".into(),
            Self::Damaged => "The downloaded file wasn’t the one Clarity Share expects. It was deleted without being opened.".into(),
            Self::NoSpace { needed, free } => format!(
                "There isn’t enough free space. Setup needs {}, and this drive has {}.",
                size(*needed),
                size(*free)
            ),
            Self::Installer(_) => "GStreamer couldn’t be installed. Try again, or install it yourself.".into(),
            Self::App(_) => "GStreamer is ready, but Clarity Share closed while it was opening.".into(),
        }
    }

    /// Technical text for a bug report. Nobody needs it to continue.
    pub fn detail(&self) -> Option<&str> {
        match self {
            Self::Unusable(text)
            | Self::OwnCopy(text)
            | Self::Blocked(text)
            | Self::Offline(text)
            | Self::Unavailable(text)
            | Self::Installer(text)
            | Self::App(text) => Some(text),
            Self::Missing
            | Self::NotRuntime
            | Self::Busy
            | Self::Damaged
            | Self::NoSpace { .. } => None,
        }
    }
}

/// Bytes as people read them: "541 MB", "1.6 GB".
pub fn size(bytes: u64) -> String {
    let mb = bytes as f64 / 1e6;
    if mb < 1000. {
        format!("{mb:.0} MB")
    } else {
        format!("{:.1} GB", mb / 1000.)
    }
}

/// Why the window is asking.
#[derive(Debug)]
pub enum Reason {
    Needs(Problem),
    /// The person stopped an attempt.
    Cancelled,
}

/// The reply channel of one attempt. Dropping it tells the attempt's thread to
/// stop, end the programs it started and delete what it had not finished.
pub type Attempt = UnboundedReceiver<Event>;

pub enum Event {
    Start(Step, Attempt),
    Step(Step),
    Failed(Problem),
    Cancel,
    Launched,
}

/// Gets Clarity from "GStreamer may be missing" to "the app is running".
///
/// - `Choose` waits for the person to start a download or pick an installed copy.
/// - `Working` runs one attempt, which ends by starting the app. It owns that
///   attempt's only reply channel, so progress and results of an earlier attempt
///   can never reach a later one.
/// - `Launched` is terminal.
///
/// | State | Event | Next |
/// | --- | --- | --- |
/// | Choose | Start | Working |
/// | Working | Step | Working with the new step |
/// | Working | Failed | Choose(Needs) |
/// | Working | Launched | Launched |
/// | Working(Downloading, Reconnecting, Installing or Checking) | Cancel | Choose(Cancelled), and the attempt stops |
///
/// Every other pair changes nothing. Closing the window drops the state, which
/// stops a running attempt the same way. A stopped attempt leaves no download and no
/// part of a copy. A copy that was complete when its check was stopped stays, so
/// trying again needs no second download.
pub enum Setup {
    Choose(Reason),
    Working(Step, Attempt),
    Launched,
}

impl Setup {
    pub fn transition(&mut self, event: Event) {
        match (&mut *self, event) {
            (Self::Choose(_), Event::Start(step, attempt)) => *self = Self::Working(step, attempt),
            (Self::Working(step, _), Event::Step(next)) => *step = next,
            (Self::Working(..), Event::Failed(problem)) => {
                *self = Self::Choose(Reason::Needs(problem))
            }
            (Self::Working(step, _), Event::Cancel) if step.stoppable() => {
                *self = Self::Choose(Reason::Cancelled)
            }
            (Self::Working(..), Event::Launched) => *self = Self::Launched,
            _ => {}
        }
    }
}

impl Step {
    /// The startup check has nothing to go back to, and an app that is opening
    /// can simply be closed.
    pub fn stoppable(self) -> bool {
        matches!(
            self,
            Self::Downloading(_) | Self::Reconnecting(_) | Self::Installing(_) | Self::Checking
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::sync::mpsc::unbounded_channel;

    fn choose() -> Setup {
        Setup::Choose(Reason::Needs(Problem::Missing))
    }

    fn working(step: Step) -> Setup {
        Setup::Working(step, unbounded_channel().1)
    }

    #[test]
    fn a_download_runs_to_a_started_app() {
        let mut state = choose();
        state.transition(Event::Start(Step::Downloading(0), unbounded_channel().1));
        for step in [
            Step::Downloading(27),
            Step::Reconnecting(27),
            Step::Downloading(28),
            Step::Installing(0),
            Step::Installing(9),
            Step::Checking,
            Step::Opening,
        ] {
            state.transition(Event::Step(step));
            assert!(matches!(&state, Setup::Working(now, _) if *now == step));
        }
        state.transition(Event::Launched);
        assert!(matches!(state, Setup::Launched));
    }

    #[test]
    fn a_failure_in_any_step_asks_what_to_do() {
        for step in [
            Step::Starting,
            Step::Downloading(1),
            Step::Reconnecting(1),
            Step::Installing(1),
            Step::Checking,
            Step::Opening,
        ] {
            let mut state = working(step);
            state.transition(Event::Failed(Problem::Damaged));
            assert!(matches!(
                state,
                Setup::Choose(Reason::Needs(Problem::Damaged))
            ));
        }
    }

    #[test]
    fn cancelling_closes_the_attempts_channel() {
        for step in [
            Step::Downloading(5),
            Step::Reconnecting(5),
            Step::Installing(5),
            Step::Checking,
        ] {
            let (tx, rx) = unbounded_channel();
            let mut state = Setup::Working(step, rx);
            state.transition(Event::Cancel);
            assert!(matches!(state, Setup::Choose(Reason::Cancelled)));
            assert!(tx.is_closed());
        }
    }

    #[test]
    fn the_startup_check_and_an_opening_app_cannot_be_cancelled() {
        for step in [Step::Starting, Step::Opening] {
            let mut state = working(step);
            state.transition(Event::Cancel);
            assert!(matches!(&state, Setup::Working(now, _) if *now == step));
        }
    }

    #[test]
    fn a_stopped_attempt_cannot_answer_for_the_next_one() {
        let (old, rx) = unbounded_channel();
        let mut state = choose();
        state.transition(Event::Start(Step::Downloading(0), rx));
        state.transition(Event::Cancel);
        state.transition(Event::Start(Step::Checking, unbounded_channel().1));
        assert!(old.send(Event::Launched).is_err());
        assert!(matches!(state, Setup::Working(Step::Checking, _)));
    }

    #[test]
    fn events_that_do_not_belong_to_a_state_change_nothing() {
        let mut state = choose();
        state.transition(Event::Step(Step::Checking));
        state.transition(Event::Failed(Problem::Damaged));
        state.transition(Event::Cancel);
        state.transition(Event::Launched);
        assert!(matches!(
            state,
            Setup::Choose(Reason::Needs(Problem::Missing))
        ));
        let mut state = Setup::Launched;
        state.transition(Event::Start(Step::Checking, unbounded_channel().1));
        state.transition(Event::Failed(Problem::Missing));
        assert!(matches!(state, Setup::Launched));
        let (tx, rx) = unbounded_channel();
        let mut state = working(Step::Checking);
        state.transition(Event::Start(Step::Downloading(0), rx));
        assert!(matches!(state, Setup::Working(Step::Checking, _)));
        assert!(tx.is_closed());
    }

    #[test]
    fn sizes_read_naturally() {
        assert_eq!(size(541_131_503), "541 MB");
        assert_eq!(size(1_640_000_000), "1.6 GB");
        assert_eq!(size(0), "0 MB");
    }
}
