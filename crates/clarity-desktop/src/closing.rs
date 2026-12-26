//! Closing the window is not the same as quitting. With its icon in the
//! system tray, Clarity goes on without a window, so that messages and calls
//! still reach the user. Quitting asks first when it would end something.

/// The words for quitting in the tray menu and in the search.
pub const QUIT: &str = "Quit Clarity Share";

/// Whether the app is on its way out. The close button, Alt+F4 and "Close
/// window" in the taskbar all ask the same way.
///
/// ```text
/// Stays  --close, may go on in the tray-->  Stays   the window hides
/// Stays  --close, may not-->                Stays   asks to quit, see `state::decide`
/// Stays  --quit, nothing is in the way-->   Leaves  the window is told to close
/// Leaves --close-->                         Leaves  the window goes, and the app with it
/// ```
///
/// Only `Leaves` lets the window go, so a slip never ends a call or a room.
/// Terminal state: `Leaves`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Exit {
    #[default]
    Stays,
    Leaves,
}

/// What a request to close the window does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Close {
    /// Go on in the system tray. Only Windows has the way back from there.
    #[cfg_attr(not(windows), allow(dead_code))]
    Hide,
    AskToQuit,
    Go,
}

impl Exit {
    /// `goes_on` when the user wants that and there is a way back.
    pub fn close(self, goes_on: bool) -> Close {
        match self {
            Self::Leaves => Close::Go,
            Self::Stays if goes_on => Close::Hide,
            Self::Stays => Close::AskToQuit,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_quitting_lets_the_window_go() {
        assert_eq!(Exit::default(), Exit::Stays);
        assert_eq!(Exit::Stays.close(true), Close::Hide);
        assert_eq!(Exit::Stays.close(false), Close::AskToQuit);
        // Whatever the setting says by then.
        assert_eq!(Exit::Leaves.close(true), Close::Go);
        assert_eq!(Exit::Leaves.close(false), Close::Go);
    }

    #[test]
    fn quitting_names_the_app() {
        assert_eq!(QUIT, format!("Quit {}", crate::APP));
    }
}
