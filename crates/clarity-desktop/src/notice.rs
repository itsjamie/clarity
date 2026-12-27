//! What is said outside the window, for whoever isn't looking at it. Only fixed text crosses the
//! desktop notification boundary.

use std::time::{Duration, Instant};

use crate::state::{ChatMessage, ChatOrigin};
use eframe::egui;

/// What a notice is about. It names nobody, because others may see the desktop, too.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Notice {
    /// Something new in a group or a direct conversation.
    Messages,
    /// A new unread post in the current temporary room.
    RoomChat,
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
            Self::RoomChat => "New message in your room. Open Clarity Share to read it.",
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
            Self::Messages | Self::RoomChat => "clarity-groups",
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

/// Notification policy for one visit to a room. A new visit starts in
/// Listening at message zero. In the foreground, Review gives the chat
/// one paint to mark new posts read. Still unread on the next frame, or
/// already in the background, they produce one alert. Sent posts never do.
/// Pausing messages advances the cursor silently. Muted suppresses all
/// automatic notices for this room until the user resumes at the current
/// end. Leaving discards this machine. No terminal state.
#[derive(Default, Debug, PartialEq, Eq)]
pub(crate) enum RoomAlerts {
    #[default]
    Listening,
    CaughtUp(usize),
    Review(usize),
    Muted,
}

impl RoomAlerts {
    pub fn muted(&self) -> bool {
        *self == Self::Muted
    }

    pub fn toggle(&mut self, messages: &[ChatMessage]) {
        *self = if self.muted() {
            Self::end(messages)
        } else {
            Self::Muted
        };
    }

    fn end(messages: &[ChatMessage]) -> Self {
        messages
            .last()
            .map_or(Self::Listening, |last| Self::CaughtUp(last.number + 1))
    }

    pub fn observe(&mut self, messages: &[ChatMessage], enabled: bool, focused: bool) -> bool {
        let from = match self {
            Self::Muted => return false,
            Self::Listening => 0,
            Self::CaughtUp(n) | Self::Review(n) => *n,
        };
        let new = enabled
            && messages
                .iter()
                .rev()
                .take_while(|m| m.number >= from)
                .any(|m| m.origin == ChatOrigin::Unread);
        if new && focused && !matches!(self, Self::Review(_)) {
            *self = Self::Review(from);
            return false;
        }
        *self = Self::end(messages);
        new
    }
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
    fn room_chat_only_announces_unread_incoming_posts_once_even_after_eviction() {
        let mut alerts = RoomAlerts::default();
        let post = |number, origin| ChatMessage {
            number,
            origin,
            from: "Guest".into(),
            text: String::new(),
        };
        let unread = |n| post(n, ChatOrigin::Unread);
        assert!(!alerts.observe(&[], true, SEEN));
        assert!(!alerts.observe(&[post(0, ChatOrigin::Sent)], true, AWAY));
        assert!(!alerts.observe(&[unread(1)], true, SEEN));
        assert_eq!(alerts, RoomAlerts::Review(1));
        assert!(!alerts.observe(&[post(1, ChatOrigin::Read)], true, SEEN));
        assert!(!alerts.observe(&[unread(2)], true, SEEN));
        assert!(alerts.observe(&[unread(2), unread(3)], true, SEEN));
        assert!(!alerts.observe(&[unread(3)], true, AWAY));
        assert!(alerts.observe(&[unread(100)], true, AWAY));
        assert!(!alerts.observe(&[unread(101)], true, SEEN));
        assert!(!alerts.observe(&[unread(101)], false, AWAY));
        assert!(!alerts.observe(&[unread(101)], true, AWAY));
        assert!(!alerts.observe(&[unread(102)], true, SEEN));
        alerts.toggle(&[unread(102)]);
        assert!(alerts.muted());
        assert!(!alerts.observe(&[unread(103)], true, AWAY));
        alerts.toggle(&[unread(103)]);
        assert!(!alerts.observe(&[unread(103)], true, AWAY));
        assert!(alerts.observe(&[unread(104)], true, AWAY));
    }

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
