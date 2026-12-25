//! The media runtime comes from the system's own packages.

use crate::RuntimeProblem;

/// Says where GStreamer is. Call it first thing in `main`.
pub fn use_runtime() -> Result<(), RuntimeProblem> {
    Ok(())
}

/// No policy here keeps apps from the packages that are installed.
pub(crate) fn is_blocked(_element: &str, _file: &str) -> bool {
    false
}
