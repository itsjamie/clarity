//! What is said outside the window, for whoever isn't looking at it. Only fixed text crosses the
//! desktop notification boundary.

use std::time::{Duration, Instant};

use eframe::egui;

/// What a notice is about. It names nobody, because others may see the desktop, too.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Notice {
    /// Something new in a group or a direct conversation.
    Messages,
    /// Somebody asks to come into the user's room.
    Request,
    /// The display or window that was shared in a room or a call is gone.
    SourceGone,
    /// Others saw the screen, and now they don't, although nobody stopped it: the room or the call
    /// ended, or the connection to the call was lost.
    ShareEnded,
    /// A recording of the screen ended by itself.
    Recorded,
    /// One ended, and there is nothing of it.
    NotRecorded,
}

impl Notice {
    pub(crate) const fn words(self) -> &'static str {
        match self {
            Self::Messages => "You have new messages. Open Clarity Share to read them.",
            Self::Request => "Somebody wants to join your room. Open Clarity Share to answer.",
            Self::SourceGone => "What you shared was closed. Nobody sees your screen now.",
            Self::ShareEnded => {
                "Sharing ended. Nobody sees your screen now. Open Clarity Share to see why."
            }
            Self::Recorded => "Your screen recording ended. Open Clarity Share to look at it.",
            Self::NotRecorded => "Your screen wasn't recorded. Open Clarity Share to see why.",
        }
    }

    #[cfg(target_os = "linux")]
    pub(crate) async fn send(
        self,
    ) -> Result<Result<(), ashpd::Error>, tokio::time::error::Elapsed> {
        use ashpd::desktop::notification::{Notification, NotificationProxy};
        // The next one of a kind takes the place of the one before it.
        let id = match self {
            Self::Messages => "clarity-groups",
            Self::Request => "clarity-room",
            Self::SourceGone | Self::ShareEnded => "clarity-share",
            Self::Recorded | Self::NotRecorded => "clarity-recording",
        };
        tokio::time::timeout(Duration::from_secs(5), async {
            let proxy = NotificationProxy::new().await?;
            let notification = Notification::new(crate::APP).body(self.words());
            proxy.add_notification(id, notification).await
        })
        .await
    }
}

/// Whether the user has the window in front of them, so that nothing needs to be said outside it.
pub(crate) fn in_front(ctx: &egui::Context) -> bool {
    ctx.input(|i| {
        i.raw.focused
            && i.viewport().focused != Some(false)
            && i.viewport().visible() != Some(false)
    })
}

/// Rings outside the window when somebody asks to come into the user's room: once, until the user
/// has the window in front of them. That shows on every page who asks.
///
/// - `Quiet`, the start. Whoever asks next makes it ring, which leads to `Rang`.
/// - `Rang` for this room at that time. Somebody has been asking ever since. Others who ask, too,
///   don't ring again. When all of them are gone it is `Alone`.
/// - `Alone`: nobody asks any more. The next one makes it ring, but not sooner than [`Self::AGAIN`]
///   after the last time, so that nobody can keep a computer ringing by asking over and over.
///
/// The window in front of the user and another room lead back to `Quiet`. No state is terminal.
#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) enum Doorbell {
    #[default]
    Quiet,
    Rang {
        room: String,
        at: Instant,
    },
    Alone {
        room: String,
        at: Instant,
    },
}

impl Doorbell {
    pub(crate) const AGAIN: Duration = Duration::from_secs(60);

    /// `asking` is how many people ask to come into `room` right now, and `seen` whether the user
    /// has the window in front of them. True when it rings.
    pub(crate) fn observe(&mut self, room: &str, asking: usize, seen: bool, now: Instant) -> bool {
        let (room, at, all_along) = match std::mem::take(self) {
            _ if seen => return false,
            Self::Rang { room: of, at } if of == room => (of, at, true),
            Self::Alone { room: of, at } if of == room => (of, at, false),
            _ if asking == 0 => return false,
            _ => {
                let room = room.to_owned();
                *self = Self::Rang { room, at: now };
                return true;
            }
        };
        let rings = asking > 0 && !all_along && now >= at + Self::AGAIN;
        *self = match asking {
            0 => Self::Alone { room, at },
            _ if rings => Self::Rang { room, at: now },
            _ => Self::Rang { room, at },
        };
        rings
    }
}

#[cfg(target_os = "linux")]
#[tokio::test]
#[ignore = "requires the private desktop in scripts/test-linux-notice.sh"]
async fn private_group_notice_reaches_desktop_portal() {
    assert_eq!(std::env::var("CLARITY_NOTICE_TEST").as_deref(), Ok("1"));
    Notice::Messages.send().await.unwrap().unwrap();
}

#[cfg(test)]
mod tests {
    use super::*;

    const AWAY: bool = false;
    const SEEN: bool = true;

    #[test]
    fn the_bell_rings_once_for_everybody_who_asks_while_the_window_is_away() {
        let mut bell = Doorbell::default();
        let now = Instant::now();
        assert!(!bell.observe("a", 0, AWAY, now), "nobody asks");
        assert_eq!(bell, Doorbell::Quiet);
        assert!(bell.observe("a", 1, AWAY, now));
        let much_later = now + Doorbell::AGAIN * 10;
        for (asking, at) in [(1, now), (2, now), (3, much_later), (1, much_later)] {
            assert!(
                !bell.observe("a", asking, AWAY, at),
                "{asking} after {at:?}"
            );
        }
    }

    #[test]
    fn whoever_looks_at_the_window_needs_no_bell_and_hears_the_next_one() {
        let mut bell = Doorbell::default();
        let now = Instant::now();
        assert!(!bell.observe("a", 1, SEEN, now));
        assert_eq!(bell, Doorbell::Quiet);
        // The window goes away while somebody still asks.
        assert!(bell.observe("a", 1, AWAY, now));
        assert!(!bell.observe("a", 1, SEEN, now));
        assert!(!bell.observe("a", 0, AWAY, now), "answered");
        assert!(bell.observe("a", 1, AWAY, now), "somebody else");
    }

    #[test]
    fn asking_over_and_over_rings_at_most_once_a_minute() {
        let mut bell = Doorbell::default();
        let start = Instant::now();
        let mut rings = Vec::new();
        for second in 0..150 {
            let now = start + Duration::from_secs(second);
            if bell.observe("a", usize::from(second % 2 == 0), AWAY, now) {
                rings.push(second);
            }
        }
        assert_eq!(rings, [0, 60, 120]);
        // Whoever comes after a while without anybody rings right away.
        let now = start + Duration::from_secs(400);
        assert!(!bell.observe("a", 0, AWAY, now));
        assert!(bell.observe("a", 1, AWAY, now));
    }

    #[test]
    fn another_room_has_its_own_bell() {
        let mut bell = Doorbell::default();
        let now = Instant::now();
        assert!(bell.observe("a", 1, AWAY, now));
        assert!(bell.observe("b", 1, AWAY, now));
        assert!(!bell.observe("c", 0, AWAY, now));
        assert_eq!(bell, Doorbell::Quiet);
    }
}
