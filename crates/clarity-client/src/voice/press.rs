//! A one-use permission for one key press or unmute in one native voice call.
use super::{Arc, Mutex, VoicePublisher, Weak, oneshot};

/// Pending can bind once when the worker is ready to open the gain.
/// Key up, foreground change or dropping either half retires it, even
/// before the command is processed. Retired is terminal. The second
/// half cannot mute a later press which reuses the same publisher.
#[derive(Default)]
enum Press<T> {
    #[default]
    Pending,
    Bound(T),
    Retired,
}

impl<T> Press<T> {
    fn bind(&mut self, value: T) -> bool {
        if !matches!(self, Self::Pending) {
            return false;
        }
        *self = Self::Bound(value);
        true
    }

    fn retire(&mut self) -> Option<T> {
        match std::mem::replace(self, Self::Retired) {
            Self::Bound(value) => Some(value),
            _ => None,
        }
    }
}

type Shared = Arc<Mutex<Press<Weak<VoicePublisher>>>>;

/// Kept by the shortcut listener for exactly as long as the key is down, or
/// by the call from an unmute until the next mute.
/// Dropping this handle cuts gain without waiting on the async worker.
pub struct VoiceRelease {
    shared: Shared,
    _release: oneshot::Sender<()>,
}

/// Transfer this half to the call. It cannot be cloned or rearmed.
pub struct VoicePress {
    shared: Shared,
    released: oneshot::Receiver<()>,
}

pub fn voice_press() -> (VoiceRelease, VoicePress) {
    let shared = Shared::default();
    let (tx, rx) = oneshot::channel();
    (
        VoiceRelease {
            shared: shared.clone(),
            _release: tx,
        },
        VoicePress {
            shared,
            released: rx,
        },
    )
}

impl Drop for VoiceRelease {
    fn drop(&mut self) {
        let mut press = self.shared.lock().expect("voice press");
        if let Some(media) = press.retire().and_then(|weak| weak.upgrade()) {
            media.silence();
        }
    }
}

impl Drop for VoicePress {
    fn drop(&mut self) {
        self.shared.lock().expect("voice press").retire();
    }
}

impl VoicePress {
    pub fn is_held(&self) -> bool {
        !matches!(*self.shared.lock().expect("voice press"), Press::Retired)
    }
}

/// Held observes one physical key or one unmute, which a mute releases. So
/// a mute wins even while the worker is still opening the device.
/// Cancelled keeps a pending negotiation silent until its answer arrives.
/// Failed does the same because the microphone was lost meanwhile. Each of the
/// two is told to the person once, when the negotiation is done.
/// Dormant reserves a silent sender for screen-only negotiation.
/// Queued remembers a microphone request made while one of those is still
/// negotiating. The sender settles silent, then applies it if still allowed.
pub(super) enum Transmission {
    Held(VoicePress),
    Cancelled,
    Failed,
    Dormant,
    Queued(Box<Transmission>),
}
impl Transmission {
    /// The microphone was lost before the negotiation was done. A request that
    /// was cancelled stays so, and one that waits opens the microphone itself.
    pub(super) fn fail(&mut self) {
        if matches!(self, Self::Held(_)) {
            *self = Self::Failed;
        }
    }
    /// Remember a request the pending negotiation cannot carry out yet. A
    /// negotiation that already opens the microphone needs no second one, but
    /// one whose own key is up will not open it.
    pub(super) fn queue(&mut self, next: Self) -> bool {
        if self.allowed() {
            return false;
        }
        *self = Self::Queued(Box::new(next));
        true
    }
    pub(super) fn allowed(&self) -> bool {
        match self {
            Self::Held(press) => press.is_held(),
            Self::Cancelled | Self::Failed | Self::Dormant | Self::Queued(_) => false,
        }
    }
    /// Somebody waits to be heard, at once or when the negotiation is done.
    pub(super) fn waits(&self) -> bool {
        match self {
            Self::Queued(next) => next.allowed(),
            mode => mode.allowed(),
        }
    }
    pub(super) async fn released(&mut self) {
        let held = match self {
            Self::Queued(next) => &mut **next,
            mode => mode,
        };
        if let Self::Held(press) = held {
            let _ = (&mut press.released).await;
        } else {
            std::future::pending::<()>().await;
        }
    }
    pub(super) fn open(&self, media: &Arc<VoicePublisher>) -> bool {
        match self {
            Self::Held(press) => {
                // Serialize the final gain write with release. Device setup,
                // signaling and other potentially blocking work stay outside.
                let mut guard = press.shared.lock().expect("voice press");
                if !guard.bind(Arc::downgrade(media)) {
                    return false;
                }
                media.open_gain()
            }
            Self::Cancelled | Self::Failed | Self::Dormant | Self::Queued(_) => false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn a_press_only_controls_its_own_publication() {
        let mut press = Press::default();
        assert!(press.bind(3));
        assert!(!press.bind(4));
        assert_eq!(press.retire(), Some(3));
        assert_eq!(press.retire(), None);
        assert!(!press.bind(5));
        let mut stale = Press::default();
        assert_eq!(stale.retire(), None);
        assert!(!stale.bind(6));
    }

    #[tokio::test]
    async fn release_before_delivery_cannot_authorize_capture() {
        let (release, press) = voice_press();
        let mut mode = Transmission::Held(press);
        assert!(mode.allowed());
        drop(release);
        assert!(!mode.allowed());
        mode.released().await;
        assert!(!Transmission::Cancelled.allowed());
    }

    #[test]
    fn a_lost_microphone_fails_only_the_request_that_opened_it() {
        let held = || Transmission::Held(voice_press().1);
        let mut open = held();
        open.fail();
        assert!(matches!(open, Transmission::Failed));
        let mut waiting = Transmission::Cancelled;
        assert!(waiting.queue(held()));
        waiting.fail();
        assert!(matches!(waiting, Transmission::Queued(_)));
        let mut cancelled = Transmission::Cancelled;
        cancelled.fail();
        assert!(matches!(cancelled, Transmission::Cancelled));
        let mut dormant = Transmission::Dormant;
        dormant.fail();
        assert!(matches!(dormant, Transmission::Dormant));
    }

    #[tokio::test]
    async fn a_microphone_request_waits_for_a_silent_sender_to_settle() {
        for mut mode in [
            Transmission::Dormant,
            Transmission::Cancelled,
            Transmission::Failed,
        ] {
            let (_first, press) = voice_press();
            assert!(mode.queue(Transmission::Held(press)));
            assert!(!mode.allowed());
            // The latest request wins, and releasing the key still ends it.
            let (release, press) = voice_press();
            assert!(mode.queue(Transmission::Held(press)));
            let Transmission::Queued(next) = &mode else {
                panic!("request was dropped");
            };
            assert!(next.allowed());
            drop(release);
            mode.released().await;
            let Transmission::Queued(next) = &mode else {
                panic!("request was dropped");
            };
            assert!(!next.allowed());
        }
        let (held, press) = voice_press();
        let mut open = Transmission::Held(press);
        let (_second, press) = voice_press();
        assert!(!open.queue(Transmission::Held(press)));
        assert!(open.allowed());
        // Release and press again before the first release is processed.
        drop(held);
        let (_third, press) = voice_press();
        assert!(open.queue(Transmission::Held(press)));
        assert!(matches!(&open, Transmission::Queued(next) if next.allowed()));
    }
}
