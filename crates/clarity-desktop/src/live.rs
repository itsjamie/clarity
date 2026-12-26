//! Whether the server still tells who is here.

use std::time::{Duration, Instant};

/// Whether what a connection said about people still holds. Friends and groups have a connection
/// each, and each has one of these.
///
/// ```text
/// Unknown --the server tells-->         Known
/// Known   --the connection is lost-->   Doubted   nothing on the screen changes
/// Doubted --the server tells-->         Known
/// Doubted --still lost after a moment-->  Unknown   nobody knows who is here
/// ```
///
/// A lost connection is often back at once, and nobody has to learn about that. After a moment all
/// that tells about others goes away together, and the page says why. Not knowing is not the same
/// as offline. No terminal state.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Live {
    #[default]
    Unknown,
    Known,
    /// Lost since then.
    Doubted(Instant),
}

impl Live {
    /// How long a lost connection changes nothing.
    pub const MOMENT: Duration = Duration::from_millis(1500);

    /// Follows the connection. `told` says that the server tells who is here. Returns how long
    /// until this has to be called again although nothing happens.
    pub fn follow(&mut self, told: bool, now: Instant) -> Option<Duration> {
        *self = match *self {
            _ if told => Self::Known,
            Self::Known => Self::Doubted(now),
            Self::Doubted(since) if now >= since + Self::MOMENT => Self::Unknown,
            same => same,
        };
        match *self {
            Self::Doubted(since) => Some(since + Self::MOMENT - now),
            Self::Unknown | Self::Known => None,
        }
    }

    pub fn known(self) -> bool {
        self != Self::Unknown
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_loss_counts_only_after_a_moment_and_an_answer_at_once() {
        let start = Instant::now();
        let at = |millis| start + Duration::from_millis(millis);
        let mut live = Live::default();
        // Never known, so there is nothing to wait for.
        assert_eq!(live.follow(false, start), None);
        assert_eq!(live, Live::Unknown);
        assert_eq!(live.follow(true, start), None);
        assert_eq!(live, Live::Known);

        assert_eq!(live.follow(false, start), Some(Live::MOMENT));
        assert!(live.known());
        let left = Some(Duration::from_millis(1));
        assert_eq!(live.follow(false, at(1499)), left);
        // Back in time, and lost once more. The moment starts anew.
        assert_eq!(live.follow(true, at(1499)), None);
        assert_eq!(live, Live::Known);
        assert_eq!(live.follow(false, at(1500)), Some(Live::MOMENT));
        assert!(live.known());

        assert_eq!(live.follow(false, at(3000)), None);
        assert_eq!(live, Live::Unknown);
        assert_eq!(live.follow(false, at(9000)), None, "it stays unknown");
        assert_eq!(live.follow(true, at(9000)), None);
        assert_eq!(live, Live::Known);
    }
}
