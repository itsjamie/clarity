//! Sounds for Windows notices and in-app activity. Only the app, which knows
//! whether the room, call and preferences still match, starts the player.
use crate::{
    audience::AudienceChange,
    groups::Groups,
    host::{RoomSound, Share},
    notice::Notice,
    presenter::AudioScope,
    state::{AppState, Session},
};
use clarity_client::{
    FrameSink,
    clip::{Clip, Player, PlayerState},
};
use clarity_identity::{GroupAlerts, NotificationSounds, Settings, SoundDevice};
use clarity_protocol::SharingState;
use std::time::{Duration, Instant};
use tokio::sync::oneshot::{self, error::TryRecvError};
use windows::UI::Notifications::{
    NotificationSetting, ToastNotificationManager, ToastNotificationMode,
};
use windows_sys::Win32::UI::Shell::{
    QUERY_USER_NOTIFICATION_STATE, QUNS_ACCEPTS_NOTIFICATIONS, SHQueryUserNotificationState,
};

/// No names, message text or links go to the player.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Alert {
    Notice(Notice),
    FriendLive,
    Joined,
    Left,
    FirstFrame,
    Copied,
    Failed,
    RoomViewer(AudienceChange),
    Call(uuid::Uuid, CallEvent),
    Preview(Cue),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum CallEvent {
    Joined,
    Left,
    Sharing,
    ScreenEnded,
    Viewer(AudienceChange),
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Cue {
    #[default]
    Message,
    Request,
    Arrival,
    Departure,
    Watch,
    Unwatch,
    Live,
    Ready,
    Attention,
}

impl Alert {
    fn cue(self) -> Cue {
        match self {
            Self::Notice(Notice::Messages | Notice::RoomChat) => Cue::Message,
            Self::Notice(Notice::Request) => Cue::Request,
            Self::Joined | Self::Call(_, CallEvent::Joined) => Cue::Arrival,
            Self::Left | Self::Call(_, CallEvent::Left) => Cue::Departure,
            Self::FriendLive | Self::Call(_, CallEvent::Sharing) => Cue::Live,
            Self::FirstFrame => Cue::Watch,
            Self::RoomViewer(change) | Self::Call(_, CallEvent::Viewer(change)) => match change {
                AudienceChange::Started => Cue::Watch,
                AudienceChange::Stopped => Cue::Unwatch,
            },
            Self::Call(_, CallEvent::ScreenEnded) => Cue::Unwatch,
            Self::Copied | Self::Notice(Notice::Recorded) => Cue::Ready,
            Self::Failed
            | Self::Notice(Notice::SourceGone | Notice::ShareEnded | Notice::NotRecorded) => {
                Cue::Attention
            }
            Self::Preview(cue) => cue,
        }
    }

    fn preview(self) -> bool {
        matches!(self, Self::Preview(_))
    }

    /// A confirmation or a call arrival should not mask a viewer clicking
    /// Watch, a request to join or a lost share. Never replace a preview.
    fn takes_priority_over(self, earlier: Self) -> bool {
        !self.preview()
            && !earlier.preview()
            && matches!(
                self.cue(),
                Cue::Watch | Cue::Unwatch | Cue::Request | Cue::Attention
            )
            && matches!(
                earlier.cue(),
                Cue::Message | Cue::Ready | Cue::Live | Cue::Arrival | Cue::Departure
            )
            && !matches!((earlier, self), (Self::Joined, Self::FirstFrame))
    }

    /// Recheck the category while Windows or the clip reader is busy.
    pub(crate) fn wanted(self, settings: &Settings) -> bool {
        let rules = &settings.notification_rules;
        match self {
            Self::Notice(Notice::Messages | Notice::RoomChat) => {
                settings.group_alerts == GroupAlerts::Enabled
                    && rules.message_sound
                    && (self != Self::Notice(Notice::RoomChat) || rules.room_chat)
            }
            Self::Notice(Notice::Request) => settings.notify_requests,
            Self::FriendLive => settings.notify_favorites,
            Self::Joined | Self::Left => settings.notify_viewers,
            Self::FirstFrame => settings.notify_first_frame && rules.audience,
            Self::RoomViewer(_) | Self::Call(_, CallEvent::Viewer(_)) => rules.audience,
            Self::Call(_, CallEvent::Joined | CallEvent::Left) => rules.call_members,
            Self::Call(_, CallEvent::Sharing | CallEvent::ScreenEnded) => rules.shared_screens,
            Self::Notice(_) | Self::Copied | Self::Failed | Self::Preview(_) => true,
        }
    }
}

impl Cue {
    pub const CHOICES: [(Self, &'static str); 9] = [
        (Self::Message, "Message"),
        (Self::Request, "Room request"),
        (Self::Arrival, "Join"),
        (Self::Departure, "Leave"),
        (Self::Watch, "Viewer joined"),
        (Self::Unwatch, "Viewer left"),
        (Self::Live, "Sharing started"),
        (Self::Ready, "Confirmation"),
        (Self::Attention, "Interruption"),
    ];

    fn read(self) -> Option<Clip> {
        let bytes: &[u8] = match self {
            Self::Message => include_bytes!("../assets/sounds/message.webm"),
            Self::Request => include_bytes!("../assets/sounds/request.webm"),
            Self::Arrival => include_bytes!("../assets/sounds/arrival.webm"),
            Self::Departure => include_bytes!("../assets/sounds/departure.webm"),
            Self::Watch => include_bytes!("../assets/sounds/watch.webm"),
            Self::Unwatch => include_bytes!("../assets/sounds/unwatch.webm"),
            Self::Live => include_bytes!("../assets/sounds/live.webm"),
            Self::Ready => include_bytes!("../assets/sounds/ready.webm"),
            Self::Attention => include_bytes!("../assets/sounds/attention.webm"),
        };
        Clip::read(bytes.to_vec()).ok()
    }
}

/// The tray may have a menu open. A sound that late would be misleading.
const FRESH: Duration = Duration::from_secs(1);
/// A first explicit preview can include GStreamer's initial plugin scan.
const PREVIEW_LOAD: Duration = Duration::from_secs(10);
const BETWEEN: Duration = Duration::from_secs(2);
// Even a player that fails early should not trigger a burst of attempts.
const SEPARATION: Duration = Duration::from_millis(650);

/// A ticket is private to the notice that asked for it. Losing the receiver
/// retires it, even if a later notice asks for the very same sound.
pub(crate) struct Request {
    alert: Alert,
    reply: oneshot::Sender<Clip>,
}

impl Request {
    /// The tray reports whether Windows accepted the visual notice. Preview
    /// is an explicit playback command and has no associated notification.
    pub fn delivered(self, accepted: bool, ctx: &egui::Context) {
        if self.reply.is_closed() {
            return;
        }
        if !accepted {
            drop(self);
            ctx.request_repaint();
            return;
        }
        // Initializing GStreamer or waiting for a plugin scan must never
        // hold up the menu, particularly Mute and Stop sharing.
        let wake = ctx.clone();
        let worker = std::thread::Builder::new().name("notification-sound".into());
        if worker
            .spawn(move || {
                let Request { reply, alert } = self;
                if (alert.preview() || windows_allows_sound())
                    && !reply.is_closed()
                    && let Some(clip) = alert.cue().read()
                {
                    let _ = reply.send(clip);
                } else {
                    drop(reply);
                }
                wake.request_repaint();
            })
            .is_err()
        {
            ctx.request_repaint();
        }
    }
}

fn windows_allows_sound() -> bool {
    let mut state = 0;
    // SAFETY: the Shell writes one notification state into this local.
    let result = unsafe { SHQueryUserNotificationState(&mut state) };
    if result != 0 {
        return false;
    }
    // Older Windows versions have no NotificationMode. An unpackaged
    // executable may have a tray icon but no app-specific toast notifier.
    let mode = ToastNotificationManager::GetDefault().and_then(|user| user.NotificationMode());
    let setting = ToastNotificationManager::CreateToastNotifier().and_then(|app| app.Setting());
    permitted(
        state,
        mode.map_err(|e| e.code()),
        setting.map_err(|e| e.code()),
    )
}

fn permitted(
    state: QUERY_USER_NOTIFICATION_STATE,
    mode: Result<ToastNotificationMode, windows::core::HRESULT>,
    setting: Result<NotificationSetting, windows::core::HRESULT>,
) -> bool {
    // The API being unavailable differs from Windows denying permission.
    fn allows<T: PartialEq>(reply: Result<T, windows::core::HRESULT>, enabled: T) -> bool {
        match reply {
            Ok(value) => value == enabled,
            Err(error) => error.0 != windows_sys::Win32::Foundation::E_ACCESSDENIED,
        }
    }
    state == QUNS_ACCEPTS_NOTIFICATIONS
        && allows(mode, ToastNotificationMode::Unrestricted)
        && allows(setting, NotificationSetting::Enabled)
}

/// Never feed a cue to someone recording or sharing the entire output mix.
pub(crate) fn quiet(state: &AppState, groups: &Groups) -> Option<&'static str> {
    if state.store.settings.notification_sounds == NotificationSounds::Off {
        return Some("Alerts and Quick Share are silent.");
    }
    if let Some(why) = groups.quiet_for_notifications() {
        return Some(why);
    }
    match &state.session {
        Session::Watching { view, .. } if !view.ended() && view.volume.silent() => {
            Some("Silent while the room is muted.")
        }
        Session::Hosting { link, view }
            if link.audio_scope == AudioScope::All
                && view.sound != RoomSound::Off
                && view.open().is_some_and(|open| {
                    open.share.sharing() == SharingState::Live
                        || matches!(open.share, Share::Starting { .. })
                }) =>
        {
            Some("Silent while you share all computer sound.")
        }
        _ => None,
    }
}

/// One sound at a time for this device, with no backlog.
///
/// * Silent at first and whenever output is suppressed. Listening makes it Ready.
/// * Ready accepts one alert, entering Waiting with its own reply channel.
/// * Waiting accepts only that reply within FRESH for automatic alerts or
///   PREVIEW_LOAD for an explicit preview. A clip starts Playing. A refused
///   or expired automatic alert returns to Ready.
/// * Playing protects the whole sound, including its release. When an automatic
///   player ends or fails, Cooling keeps the rest of the two-second interval.
///   Both return to Ready at the deadline, even if the player stalls.
/// * An important alert can replace a lower priority request while Waiting,
///   or during Cooling after SEPARATION. Other bursts are dropped, never queued.
/// * A preview returns to Ready as soon as it ends. A timeout, missing clip
///   or failed preview leads to PreviewFailed, which accepts a retry or any
///   other alert just like Ready. Changing the preview selection cancels
///   a pending preview or clears its error. Automatic alerts never show errors.
/// * Muting retires the reply or player immediately. Choosing other speakers
///   retires the old player. Replacing a room retires its sounds, leaving
///   unrelated alerts alone. No terminal state.
#[derive(Default)]
pub(crate) enum Sounds<P = Player> {
    #[default]
    Silent,
    Ready,
    PreviewFailed,
    Waiting {
        alert: Alert,
        until: Instant,
        answer: oneshot::Receiver<Clip>,
    },
    Playing {
        alert: Alert,
        until: Instant,
        speakers: Option<SoundDevice>,
        player: P,
    },
    Cooling {
        alert: Alert,
        until: Instant,
        speakers: Option<SoundDevice>,
    },
}

impl<P> Sounds<P> {
    fn active(&self) -> Option<(Alert, Instant)> {
        match self {
            Self::Waiting { alert, until, .. }
            | Self::Playing { alert, until, .. }
            | Self::Cooling { alert, until, .. } => Some((*alert, *until)),
            Self::Silent | Self::Ready | Self::PreviewFailed => None,
        }
    }

    pub fn busy(&self) -> bool {
        self.active().is_some()
    }

    fn failed(alert: Alert) -> Self {
        match alert {
            Alert::Preview(_) => Self::PreviewFailed,
            _ => Self::Ready,
        }
    }

    fn expire(&mut self, now: Instant) {
        if let Some((alert, until)) = self.active()
            && now >= until
        {
            *self = Self::failed(alert);
        }
    }

    /// A message ticket is intentionally anonymous. A change of scope
    /// invalidates a pending ticket without retaining channel identifiers.
    pub fn messages_changed(&mut self) {
        if matches!(
            self,
            Self::Waiting {
                alert: Alert::Notice(Notice::Messages),
                ..
            }
        ) {
            *self = Self::Ready;
        }
    }

    pub fn preview_changed(&mut self) {
        if matches!(
            self,
            Self::Waiting {
                alert: Alert::Preview(_),
                ..
            } | Self::PreviewFailed
        ) {
            *self = Self::Ready;
        }
    }

    pub fn room_changed(&mut self) {
        if let Some((alert, _)) = self.active()
            && matches!(
                alert,
                Alert::RoomViewer(_)
                    | Alert::Joined
                    | Alert::Left
                    | Alert::FirstFrame
                    | Alert::Copied
                    | Alert::Failed
                    | Alert::Notice(
                        Notice::Request
                            | Notice::RoomChat
                            | Notice::SourceGone
                            | Notice::ShareEnded
                    )
            )
        {
            *self = Self::Ready;
        }
    }

    fn follow(&mut self, quiet: bool, settings: &Settings, now: Instant) {
        self.expire(now);
        match self {
            _ if quiet => *self = Self::Silent,
            Self::Silent => *self = Self::Ready,
            Self::Playing { speakers, .. } | Self::Cooling { speakers, .. }
                if *speakers != settings.audio.speakers =>
            {
                *self = Self::Ready;
            }
            _ if self
                .active()
                .is_some_and(|(alert, _)| !alert.wanted(settings)) =>
            {
                *self = Self::Ready;
            }
            _ => {}
        }
    }

    pub fn request(&mut self, alert: Alert, now: Instant) -> Option<Request> {
        self.expire(now);
        match self {
            Self::Ready | Self::PreviewFailed => {}
            Self::Waiting { alert: earlier, .. } if alert.takes_priority_over(*earlier) => {}
            Self::Cooling {
                alert: earlier,
                until,
                ..
            } if now + (BETWEEN - SEPARATION) >= *until && alert.takes_priority_over(*earlier) => {}
            _ => return None,
        }
        let (reply, answer) = oneshot::channel();
        *self = Self::Waiting {
            alert,
            until: now + if alert.preview() { PREVIEW_LOAD } else { FRESH },
            answer,
        };
        Some(Request { alert, reply })
    }

    fn answered(&mut self, result: Option<P>, settings: &Settings, now: Instant) {
        if let Self::Waiting { alert, .. } = *self {
            *self = match result {
                Some(player) => Self::Playing {
                    alert,
                    until: now + BETWEEN,
                    speakers: settings.audio.speakers.clone(),
                    player,
                },
                None => Self::failed(alert),
            };
        }
    }

    fn playback_result(&mut self, result: PlayerState) {
        let Self::Playing {
            alert,
            until,
            speakers,
            ..
        } = self
        else {
            return;
        };
        *self = match result {
            PlayerState::Ended if alert.preview() => Self::Ready,
            PlayerState::Failed(_) if alert.preview() => Self::PreviewFailed,
            PlayerState::Ended | PlayerState::Failed(_) => Self::Cooling {
                alert: *alert,
                until: *until,
                speakers: speakers.take(),
            },
            _ => return,
        };
    }
}

/// A notice can report the end of a recording or share on the same frame
/// that playing a sound becomes safe again.
pub(crate) fn sync(state: &mut AppState, groups: &Groups) {
    let now = Instant::now();
    let silent = quiet(state, groups).is_some();
    let sounds = &mut state.tray.sounds;
    if let Sounds::Playing { player, .. } = sounds {
        let result = player.state();
        sounds.playback_result(result);
    }
    let settings = &state.store.settings;
    sounds.follow(silent, settings, now);
    if let Some((Alert::Call(id, event), _)) = sounds.active()
        && !groups.call_alerts(id, event, settings)
    {
        *sounds = Sounds::Ready;
    }
}

pub(crate) fn preview(state: &mut AppState, groups: &Groups, ctx: &egui::Context) {
    play(state, groups, ctx, Alert::Preview(state.settings.preview));
}

/// An in-app change is visible in the room or the call itself. It needs no
/// tray balloon and still observes Windows quiet time.
pub(crate) fn play(state: &mut AppState, groups: &Groups, ctx: &egui::Context, alert: Alert) {
    sync(state, groups);
    if !alert.wanted(&state.store.settings)
        || matches!(alert, Alert::Call(id, change) if !groups.call_alerts(id, change, &state.store.settings))
    {
        return;
    }
    if let Some(request) = state.tray.sounds.request(alert, Instant::now()) {
        request.delivered(true, ctx);
    }
}

/// Run after the tray menu, including Pause. Only the current receiver
/// can start a player, and its output is chosen at that moment.
pub(crate) fn drive(state: &mut AppState, groups: &Groups, ctx: &egui::Context) {
    sync(state, groups);
    let now = Instant::now();
    let settings = &state.store.settings;
    let sounds = &mut state.tray.sounds;
    if let Sounds::Waiting {
        alert,
        answer,
        until,
    } = sounds
    {
        let result = match answer.try_recv() {
            Ok(clip) => {
                let output = Groups::notification_output(&settings.audio);
                let wake = alert.preview().then(|| ctx.clone());
                let player = Player::new(clip, output, FrameSink::default(), move || {
                    if let Some(ctx) = &wake {
                        ctx.request_repaint();
                    }
                });
                let gain = match settings.notification_sounds {
                    NotificationSounds::Off => 0.0,
                    NotificationSounds::Soft => 0.5,
                    NotificationSounds::Normal => 1.0,
                };
                player.set_volume(gain);
                player.play();
                Some(player)
            }
            Err(TryRecvError::Empty) => {
                ctx.request_repaint_after(until.saturating_duration_since(now));
                return;
            }
            Err(TryRecvError::Closed) => None,
        };
        sounds.answered(result, settings, now);
    }
    if let Some((_, until)) = sounds.active() {
        ctx.request_repaint_after(until.saturating_duration_since(now));
    }
}

#[cfg(test)]
#[path = "notification_sound_test.rs"]
mod tests;
