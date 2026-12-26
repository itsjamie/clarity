//! What happens when the window ends by a fault instead of by its owner.
//!
//! What draws it can't go on once the graphics driver was replaced or has given up, and Clarity
//! would be gone without a word. So a new copy opens in its place and says on Home what happened.
use std::{
    ffi::OsString,
    process::Command,
    time::{Duration, Instant},
};

/// What the next copy is started with, and how often in a row.
const AGAIN: &str = "--again=";
/// A copy that ran for so long had no trouble at its start.
const WELL: Duration = Duration::from_secs(60);

/// How many copies in a row ended by a fault before this one.
///
/// ```text
/// somebody opens Clarity                    0
/// n --a fault in the first minute-->        n + 1, in the next copy
/// MOST --a fault in the first minute-->     over, and it is said why nothing opens
/// any --a fault later-->                    1, in the next copy
/// any --the window can't open at all-->     like a fault, but 0 is over at once
/// ```
///
/// A driver that is being replaced is gone for some seconds. So every next copy waits longer
/// before it opens its window.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Faults(u32);

impl Faults {
    const MOST: u32 = 5;

    /// As the copy before this one told it.
    pub fn told(args: impl IntoIterator<Item = OsString>) -> Self {
        let mut told = args.into_iter().filter_map(|arg| {
            let count: u32 = arg.to_str()?.strip_prefix(AGAIN)?.parse().ok()?;
            Some(Self(count.min(Self::MOST)))
        });
        told.next().unwrap_or_default()
    }

    /// This copy opened in the place of another one.
    pub fn any(self) -> bool {
        self != Self::default()
    }

    /// 1, 2, 4, 8 and 16 seconds.
    fn pause(self) -> Duration {
        match self.0 {
            0 => Duration::ZERO,
            count => Duration::from_secs(1 << (count - 1)),
        }
    }

    /// What the next copy is told when this one ran for so long.
    fn next(self, ran: Duration) -> Option<Self> {
        let in_a_row = if ran < WELL { self.0 } else { 0 };
        (in_a_row < Self::MOST).then_some(Self(in_a_row + 1))
    }
}

/// How the window ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum End {
    /// Its owner quit, or Windows did.
    Quit,
    Fault,
    /// There never was one.
    NoWindow,
}

/// This copy, from the start of its window.
pub struct Run {
    faults: Faults,
    since: Instant,
}

impl Run {
    /// Waits as long as `faults` ask for.
    pub fn new(faults: Faults) -> Self {
        std::thread::sleep(faults.pause());
        Self {
            faults,
            since: Instant::now(),
        }
    }

    /// Opens the next copy after a fault. Call it once that one can run.
    pub fn over(self, end: End) {
        let next = match end {
            End::Quit => return,
            End::NoWindow if !self.faults.any() => None,
            End::NoWindow | End::Fault => self.faults.next(self.since.elapsed()),
        };
        let opened = next.is_some_and(|faults| {
            let count = faults.0;
            std::env::current_exe()
                .and_then(|clarity| Command::new(clarity).arg(format!("{AGAIN}{count}")).spawn())
                .inspect_err(|error| eprintln!("clarity: no other copy opened: {error}"))
                .is_ok()
        });
        if !opened {
            say(GIVEN_UP);
        }
    }
}

const GIVEN_UP: &str = "Clarity Share can't open its window. Restart your computer, then open \
                        Clarity Share again.";

/// Without a window of its own.
#[cfg(windows)]
fn say(words: &str) {
    use windows_sys::Win32::UI::WindowsAndMessaging::{MB_ICONWARNING, MB_OK, MessageBoxW};
    let wide = |text: &str| -> Vec<u16> { text.encode_utf16().chain([0]).collect() };
    let (words, title) = (wide(words), wide(crate::APP));
    // SAFETY: both texts end with a zero and live through the call.
    unsafe {
        MessageBoxW(
            std::ptr::null_mut(),
            words.as_ptr(),
            title.as_ptr(),
            MB_OK | MB_ICONWARNING,
        );
    }
}

#[cfg(not(windows))]
fn say(words: &str) {
    eprintln!("clarity: {words}");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_window_that_ends_by_a_fault_comes_back_a_few_times_in_a_row() {
        let (soon, late) = (Duration::from_secs(5), WELL);
        let mut faults = Faults::default();
        assert!(!faults.any());
        let mut waited = Duration::ZERO;
        for count in 1..=Faults::MOST {
            faults = faults.next(soon).expect("another try");
            assert_eq!(faults, Faults(count));
            assert!(faults.any() && faults.pause() > waited);
            waited = faults.pause();
        }
        assert_eq!(faults.next(soon), None, "it would never stop");
        // This one had worked for a while.
        assert_eq!(faults.next(late), Some(Faults(1)));
        assert_eq!(Faults::default().next(late), Some(Faults(1)));
    }

    #[test]
    fn the_next_copy_hears_how_often_it_happened() {
        let told = |args: &[&str]| Faults::told(args.iter().map(OsString::from));
        assert_eq!(told(&["clarity-gui.exe"]), Faults(0));
        assert_eq!(told(&["clarity-gui.exe", "--again=2"]), Faults(2));
        for odd in ["--again", "--again=", "--again=-1", "--again=two"] {
            assert_eq!(told(&["clarity-gui.exe", odd]), Faults(0), "{odd}");
        }
        // Nothing waits for hours.
        assert_eq!(told(&["--again=4000000000"]), Faults(Faults::MOST));
        assert_eq!(Faults(Faults::MOST).pause(), Duration::from_secs(16));
    }
}
