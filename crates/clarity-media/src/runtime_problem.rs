/// Why a program cannot use GStreamer. Clarity's launcher reads the exit code,
/// because the two need different help: another copy of GStreamer solves the
/// first and can never solve the second.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum RuntimeProblem {
    /// Missing, incomplete, damaged or too old.
    #[error("{0}")]
    Unusable(String),
    /// A Windows policy such as Smart App Control refused one of its files.
    #[error("{0}")]
    Blocked(String),
}

impl RuntimeProblem {
    /// Windows' own number for a file that a policy refused to load.
    pub const BLOCKED: i32 = 4551;

    pub fn exit_code(&self) -> i32 {
        match self {
            Self::Unusable(_) => 1,
            Self::Blocked(_) => Self::BLOCKED,
        }
    }
}
