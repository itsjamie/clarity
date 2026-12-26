//! Linux GlobalShortcuts. Each call owns a separate bus connection and binding.
use super::{Key, Stroke, VoicePress, VoiceRelease, voice_press};
use std::time::{Duration, Instant};

/// Waiting accepts one portal grant. Bound uses the same Idle, Holding and
/// AwaitRelease transitions as focused F8. Only a new activation may enqueue
/// a press. Duplicate activation, focus loss, a Clarity dialog or a minute
/// without key-up cancels it until deactivation. Closed is terminal, including late grants.
/// It remembers whether the key was down.
#[derive(Default)]
enum Binding {
    #[default]
    Waiting,
    Bound {
        trigger: String,
        key: Key<Hold>,
        focused: bool,
    },
    Closed {
        down: bool,
    },
}

struct Hold {
    _release: VoiceRelease,
    // Single-consumer mailbox, emptied by the first UI poll.
    pending: Option<VoicePress>,
    deadline: Instant,
}

impl Binding {
    fn grant(&mut self, trigger: String, focused: bool) {
        if matches!(self, Self::Waiting) {
            *self = Self::Bound {
                trigger,
                key: Key::Idle,
                focused,
            };
        }
    }

    fn activate(&mut self, now: Instant) {
        if let Self::Bound { key, .. } = self {
            if matches!(key, Key::Idle) {
                let (release, press) = voice_press();
                key.transition(Stroke::Press(Hold {
                    _release: release,
                    pending: Some(press),
                    deadline: now + Duration::from_secs(60),
                }));
            } else {
                key.transition(Stroke::Cancel);
            }
        }
    }

    fn release(&mut self) {
        if let Self::Bound { key, .. } = self {
            key.transition(Stroke::Release);
        }
    }

    fn cancel(&mut self) {
        if let Self::Bound { key, .. } = self {
            key.transition(Stroke::Cancel);
        }
    }

    fn expire(&mut self, now: Instant) {
        if let Self::Bound { key, .. } = self
            && matches!(key, Key::Holding(h) if h.deadline <= now)
        {
            key.transition(Stroke::Cancel);
        }
    }

    fn poll(&mut self, focus: bool, lost: bool, now: Instant) -> Result<Option<VoicePress>, ()> {
        self.expire(now);
        match self {
            Self::Closed { .. } => Err(()),
            Self::Waiting => Ok(None),
            Self::Bound { key, focused, .. } => {
                if *focused && (!focus || lost) {
                    key.transition(Stroke::Cancel);
                }
                *focused = focus;
                if let Key::Holding(h) = key {
                    return Ok(h.pending.take());
                }
                Ok(None)
            }
        }
    }

    fn is_down(&self) -> bool {
        match self {
            Self::Waiting => false,
            Self::Bound { key, .. } => !matches!(key, Key::Idle),
            Self::Closed { down } => *down,
        }
    }

    fn close(&mut self) {
        let down = self.is_down();
        *self = Self::Closed { down };
    }
}

#[cfg(target_os = "linux")]
pub use driver::GlobalTalk;

#[cfg(target_os = "linux")]
mod driver {
    use super::*;
    use ashpd::{
        desktop::global_shortcuts::{
            Activated, Deactivated, GlobalShortcuts, NewShortcut, Shortcut, ShortcutsChanged,
        },
        zbus,
    };
    use futures_util::StreamExt;
    use std::sync::{Arc, Mutex};

    const ID: &str = "push-to-talk";
    type Shared = Arc<Mutex<Binding>>;
    pub struct GlobalTalk {
        state: Shared,
        worker: tokio::task::JoinHandle<()>,
    }

    // Retire the mic permission even if the portal task unwinds while the
    // UI thread is stalled. Dropping its private connection ends the session.
    struct Listener(Shared, egui::Context);

    impl Drop for Listener {
        fn drop(&mut self) {
            self.0.lock().unwrap().close();
            self.1.request_repaint();
        }
    }

    impl GlobalTalk {
        pub const LABEL: &str = "Use a shortcut in every app";
        pub const ABOUT: &str = "Such as in a game. It lets go after 60 seconds.";
        pub const REFUSED: &str =
            "Your system gave none, so F8 works only while Clarity Share is in front.";

        pub fn start(ctx: egui::Context, rt: &tokio::runtime::Handle) -> Result<Self, String> {
            let state = Shared::default();
            let listener = Listener(state.clone(), ctx);
            let worker = rt.spawn(async move {
                let _ = listen(&listener.0, &listener.1).await;
            });
            Ok(Self { state, worker })
        }

        pub fn poll(&self, ctx: &egui::Context, allowed: bool) -> Result<Option<VoicePress>, ()> {
            if self.worker.is_finished() {
                return Err(());
            }
            let (focused, lost) = ctx.input(|i| {
                (
                    i.raw.focused,
                    i.events.contains(&egui::Event::WindowFocused(false)),
                )
            });
            let mut state = self.state.lock().unwrap();
            if !allowed {
                state.cancel();
            }
            state.poll(focused, lost, Instant::now())
        }

        pub fn hint(&self) -> String {
            match &*self.state.lock().unwrap() {
                Binding::Waiting => "Choose a shortcut in the system dialog".into(),
                Binding::Bound {
                    trigger,
                    key: Key::AwaitRelease,
                    ..
                } => format!("Let go of {trigger} first"),
                Binding::Bound { trigger, .. } => format!("Hold {trigger} to talk"),
                Binding::Closed { .. } => "The shortcut stopped working".into(),
            }
        }

        pub fn is_down(&self) -> bool {
            self.state.lock().unwrap().is_down()
        }
    }

    impl Drop for GlobalTalk {
        fn drop(&mut self) {
            self.state.lock().unwrap().close();
            self.worker.abort();
        }
    }

    fn trigger(shortcuts: &[Shortcut]) -> Option<String> {
        shortcuts
            .iter()
            .find(|s| s.id() == ID)
            .map(|s| label(s.trigger_description()))
    }

    type Error = Box<dyn std::error::Error + Send + Sync>;
    async fn listen(state: &Shared, ctx: &egui::Context) -> Result<(), Error> {
        let bus = zbus::Connection::session().await?;
        let portal = GlobalShortcuts::with_connection(bus.clone()).await?;
        let session = portal.create_session(Default::default()).await?;
        let path: String = serde_json::from_value(serde_json::to_value(&session)?)?;
        let closed = session.receive_closed().await?;
        tokio::pin!(closed);
        // Use one ordered stream. Separate activation and release streams
        // could process a buffered release before its matching activation.
        let proxy = zbus::Proxy::new(
            &bus,
            "org.freedesktop.portal.Desktop",
            "/org/freedesktop/portal/desktop",
            "org.freedesktop.portal.GlobalShortcuts",
        )
        .await?;
        let mut owner = proxy.receive_owner_changed().await?;
        let setup = async {
            let existing = portal
                .list_shortcuts(&session, Default::default())
                .await?
                .response()?;
            if let Some(name) = trigger(existing.shortcuts()) {
                return Ok::<_, Error>(name);
            }
            let requested =
                NewShortcut::new(ID, "Hold to talk in Clarity Share").preferred_trigger("F8");
            let granted = portal
                .bind_shortcuts(&session, &[requested], None, Default::default())
                .await?
                .response()?;
            trigger(granted.shortcuts()).ok_or_else(|| "Shortcut unavailable".into())
        };
        let name = tokio::select! {
            _ = closed.next() => return Ok(()),
            _ = owner.next() => return Ok(()),
            result = tokio::time::timeout(Duration::from_secs(120), setup) => result??,
        };
        let mut signals = proxy.receive_all_signals().await?;
        let focused = ctx.input(|i| i.raw.focused);
        state.lock().unwrap().grant(name, focused);
        ctx.request_repaint();
        let mut timer = tokio::time::interval(Duration::from_millis(250));
        loop {
            let message = tokio::select! {
                biased;
                _ = closed.next() => break,
                _ = owner.next() => break,
                _ = timer.tick() => {
                    state.lock().unwrap().expire(Instant::now());
                    continue;
                }
                message = signals.next() => match message { Some(m) => m, None => break },
            };
            match message.header().member().map(|m| m.as_str()) {
                Some("Activated") => {
                    let event: Activated = message.body().deserialize()?;
                    if event.session_handle().as_str() != path || event.shortcut_id() != ID {
                        continue;
                    }
                    state.lock().unwrap().activate(Instant::now());
                }
                Some("Deactivated") => {
                    let event: Deactivated = message.body().deserialize()?;
                    if event.session_handle().as_str() != path || event.shortcut_id() != ID {
                        continue;
                    }
                    state.lock().unwrap().release();
                }
                Some("ShortcutsChanged") => {
                    let event: ShortcutsChanged = message.body().deserialize()?;
                    if event.session_handle().as_str() == path {
                        break;
                    }
                    continue;
                }
                _ => continue,
            }
            ctx.request_repaint();
        }
        Ok(())
    }
}

/// Some desktops assign the key in their own settings and leave the
/// description empty. The shortcut is granted all the same.
#[cfg(any(test, target_os = "linux"))]
fn label(description: &str) -> String {
    match description.trim() {
        "" => "the shortcut set in your system settings".into(),
        name => name.to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_granted_shortcut_without_a_description_still_has_a_label() {
        assert_eq!(label(" F8 "), "F8");
        assert!(label(" ").contains("system settings"));
    }

    #[cfg(target_os = "linux")]
    #[tokio::test]
    #[ignore = "requires the private D-Bus service in scripts/test-shortcut-portal.py"]
    async fn private_portal_releases_held_presses_without_ui_polling() {
        use ashpd::zbus;
        let bus = zbus::Connection::session().await.unwrap();
        let control = zbus::Proxy::new(
            &bus,
            "org.clarity.TestShortcuts",
            "/org/freedesktop/portal/desktop",
            "org.clarity.TestShortcuts",
        )
        .await
        .unwrap();
        let control = &control;
        let step = |name: &'static str| async move {
            control.call::<_, _, ()>("Step", &name).await.unwrap();
        };
        let ctx = egui::Context::default();
        let mut output = ctx.run_ui(
            egui::RawInput {
                focused: false,
                ..Default::default()
            },
            |_| {},
        );
        output.textures_delta.clear();
        let start = || GlobalTalk::start(ctx.clone(), &tokio::runtime::Handle::current()).unwrap();
        let wait = || tokio::time::sleep(Duration::from_millis(10));
        tokio::time::timeout(Duration::from_secs(15), async {
            step("deny").await;
            let denied = start();
            while let Ok(press) = denied.poll(&ctx, true) {
                assert!(press.is_none());
                wait().await;
            }
            assert!(denied.poll(&ctx, true).is_err());
            drop(denied);
            for stop in ["changed", "closed", "owner"] {
                step("grant").await;
                let listener = start();
                while !listener.hint().contains("F9") {
                    assert!(listener.poll(&ctx, true).unwrap().is_none());
                    wait().await;
                }
                for action in ["release", stop] {
                    step("press").await;
                    let press = loop {
                        if let Some(press) = listener.poll(&ctx, true).unwrap() {
                            break press;
                        }
                        wait().await;
                    };
                    assert!(press.is_held());
                    step(action).await;
                    while press.is_held() {
                        wait().await;
                    }
                }
                assert!(listener.poll(&ctx, true).is_err());
            }
        })
        .await
        .expect("private shortcut portal did not retire a press");
    }

    #[test]
    fn a_dialog_cancels_a_hold_until_release_but_keeps_the_binding() {
        let now = Instant::now();
        let mut binding = Binding::default();
        binding.cancel();
        binding.grant("F8".into(), false);
        binding.activate(now);
        let press = binding.poll(false, false, now).unwrap().unwrap();
        binding.cancel();
        assert!(!press.is_held());
        binding.activate(now);
        assert!(binding.poll(false, false, now).unwrap().is_none());
        binding.release();
        // A press that arrives during the dialog is never delivered.
        binding.activate(now);
        binding.cancel();
        assert!(binding.poll(false, false, now).unwrap().is_none());
        binding.release();
        binding.activate(now);
        assert!(binding.poll(false, false, now).unwrap().is_some());
    }

    #[test]
    fn only_one_delivery_per_hold_and_close_retires_the_grant() {
        let now = Instant::now();
        let mut binding = Binding::default();
        binding.activate(now);
        assert!(binding.poll(true, false, now).unwrap().is_none());
        binding.grant("F8".into(), true);
        assert!(matches!(&binding, Binding::Bound {trigger, ..} if trigger == "F8"));
        binding.activate(now);
        binding.release();
        assert!(binding.poll(true, false, now).unwrap().is_none());
        binding.activate(now);
        let press = binding.poll(true, false, now).unwrap().unwrap();
        assert!(binding.poll(true, false, now).unwrap().is_none());
        binding.release();
        assert!(!press.is_held());
        binding.activate(now);
        let press = binding.poll(true, false, now).unwrap().unwrap();
        binding.close();
        assert!(!press.is_held());
        binding.grant("F9".into(), false);
        assert!(binding.poll(false, false, now).is_err());
    }

    #[test]
    fn focus_loss_repeat_and_timeout_require_release_before_background_use() {
        let now = Instant::now();
        let mut binding = Binding::default();
        binding.grant("F8".into(), true);
        binding.activate(now);
        let press = binding.poll(true, false, now).unwrap().unwrap();
        binding.poll(false, false, now).unwrap();
        assert!(!press.is_held());
        binding.activate(now);
        assert!(binding.poll(false, false, now).unwrap().is_none());
        binding.release();
        binding.activate(now);
        let press = binding.poll(false, false, now).unwrap().unwrap();
        binding.activate(now);
        assert!(!press.is_held());
        binding.release();
        binding.activate(now);
        let press = binding.poll(false, false, now).unwrap().unwrap();
        binding.expire(now + Duration::from_secs(60));
        assert!(!press.is_held());
        binding.activate(now);
        assert!(binding.poll(false, false, now).unwrap().is_none());
    }
}
