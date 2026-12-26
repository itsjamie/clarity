//! Waits end on time here without asking. The Windows version says why that is
//! not so everywhere.

/// Whatever captures, sends or plays media keeps one of these.
pub(crate) struct OnTime(());

impl OnTime {
    pub(crate) fn new() -> Self {
        Self(())
    }
}
