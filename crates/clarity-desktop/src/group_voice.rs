//! Private voice controls stay above the scrolling management view.
use crate::theme::Palette;
use clarity_client::voice::{RemoteScreen, WATCH_LIMIT};
use clarity_client::{
    presence::PresenceConfig,
    voice::{
        RemoteMic, VoiceCall, VoiceCommand, VoiceEvent, VoiceInput, VoiceOutput, VoicePeer,
        VoicePress,
    },
};
use clarity_protocol::{GroupChannel, GroupSnapshot};
use std::time::{Duration, Instant};
use tokio::sync::mpsc::error::TryRecvError;
#[path = "group_screens.rs"]
mod screens;
#[path = "group_share.rs"]
mod share;
#[path = "talk.rs"]
mod talk;

/// The current call as the tray shows it. The ID belongs to one session, so
/// a menu opened for an earlier call can never act on a later one.
#[cfg(windows)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CallStatus {
    pub id: uuid::Uuid,
    pub microphone: Microphone,
    pub sharing: bool,
}

#[cfg(windows)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Microphone {
    Closed,
    Opening,
    Live,
}

/// The tray can only reduce what a call sends. It never opens a microphone.
#[cfg(windows)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CallAction {
    Mute,
    StopShare,
    Leave,
}

pub(super) struct Session {
    #[cfg(windows)]
    id: uuid::Uuid,
    group_id: String,
    channel_id: String,
    label: String,
    call: VoiceCall,
    peers: Vec<Peer>,
    share: share::Controls,
    runtime: tokio::runtime::Handle,
    talk: talk::Talk,
    /// The latest shortcut press, until the call can use or must drop it.
    press: Option<VoicePress>,
}

/// When a call can use a shortcut press. Each key-down yields only one, so
/// losing it would leave the user talking into a muted microphone. Later
/// keeps it while an earlier press or a starting share settles. Never
/// drops it, so holding the key cannot undo a deafen or a reconnection.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Timing {
    Now,
    Later,
    Never,
}

impl Timing {
    fn take<P>(self, press: &mut Option<P>) -> Option<P> {
        match self {
            Self::Now => press.take(),
            Self::Later => None,
            Self::Never => {
                *press = None;
                None
            }
        }
    }
}

struct Peer {
    member: VoicePeer,
    display: screens::Display,
    volume: Volume,
    activity: Activity,
}

/// Quiet becomes Speaking for 600 ms after confirmed post-gain speech.
/// A newer sample extends the deadline. Late samples cannot bring back
/// expired activity. Disconnect discards this participant incarnation.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Activity {
    #[default]
    Quiet,
    Speaking(Instant),
}

impl Activity {
    fn sample(&mut self, at: Instant) {
        let until = at + Duration::from_millis(600);
        if !matches!(*self, Self::Speaking(deadline) if deadline >= until) {
            *self = Self::Speaking(until);
        }
    }

    fn remaining(self, now: Instant) -> Option<Duration> {
        match self {
            Self::Speaking(until) if until > now => Some(until - now),
            _ => None,
        }
    }
}

// A new participant incarnation gets fresh local controls, even if it
// represents the same account as a participant who just left.
fn roster(previous: &[Peer], incoming: Vec<VoicePeer>) -> Vec<Peer> {
    incoming
        .into_iter()
        .map(|member| {
            let prior = previous.iter().find(|p| p.member.same_participant(&member));
            let activity = prior
                .filter(|p| {
                    p.member.microphone == member.microphone && member.microphone == RemoteMic::Open
                })
                .map_or(Activity::Quiet, |p| p.activity);
            Peer {
                display: screens::Display::restore(prior, &member.screen),
                member,
                volume: prior.map_or(Volume::Playing(100), |p| p.volume),
                activity,
            }
        })
        .collect()
}

/// Each microphone and each watched screen owns an independent volume.
/// Playing starts at 100 percent. Dragging previews the slider until
/// release. Set commits a change, mute sends zero and retains the last
/// selected percent. Unmute restores it. No terminal states. A departed
/// SID loses its settings when the next roster snapshot arrives. A screen
/// keeps its settings across audio-track changes but drops unfinished drags.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Volume {
    Playing(u16),
    Dragging(u16),
    Muted(u16),
}

impl Volume {
    fn percent(self) -> u16 {
        match self {
            Self::Playing(n) | Self::Dragging(n) | Self::Muted(n) => n,
        }
    }

    fn set(&mut self, value: u16, dragging: bool) -> Option<f64> {
        if matches!(self, Self::Muted(_)) {
            return None;
        }
        let value = value.min(200);
        if dragging {
            *self = Self::Dragging(value);
            return None;
        }
        *self = Self::Playing(value);
        Some(f64::from(value) / 100.0)
    }

    fn restore(&mut self, level: f64) {
        if level == 0.0 && matches!(self, Self::Muted(_)) {
            return;
        }
        *self = Self::Playing((level * 100.0).round() as u16);
    }

    fn toggle(&mut self) -> f64 {
        match *self {
            Self::Muted(n) => {
                *self = Self::Playing(n);
                f64::from(n) / 100.0
            }
            Self::Playing(n) | Self::Dragging(n) => {
                *self = Self::Muted(n);
                0.0
            }
        }
    }
}

impl Peer {
    fn status(&self, listening: bool, now: Instant) -> (&'static str, Option<Duration>) {
        if self.member.microphone == RemoteMic::Silent {
            return ("Muted", None);
        }
        if listening
            && !matches!(self.volume, Volume::Muted(_))
            && self.volume.percent() > 0
            && let Some(left) = self.activity.remaining(now)
        {
            return ("Speaking", Some(left));
        }
        ("Mic on", None)
    }

    fn controls(&mut self, ui: &mut egui::Ui, listening: bool) -> Option<VoiceCommand> {
        let muted = matches!(self.volume, Volume::Muted(_));
        let mut value = self.volume.percent();
        ui.monospace(&self.member.code);
        let (label, speaking) = self.status(listening, Instant::now());
        if let Some(left) = speaking {
            ui.ctx().request_repaint_after(left);
        }
        // Reserve space so a changing label never shifts the slider under the pointer.
        ui.add_sized([72.0, 18.0], egui::Label::new(label));
        let response = ui.add_enabled(
            !muted,
            egui::Slider::new(&mut value, 0..=200).show_value(false),
        );
        ui.label(format!("{value}%"));
        let level = if ui
            .button(if muted {
                "Unmute for me"
            } else {
                "Mute for me"
            })
            .clicked()
        {
            self.volume.toggle()
        } else if response.changed() || matches!(self.volume, Volume::Dragging(_)) {
            self.volume.set(value, response.dragged())?
        } else {
            return None;
        };
        Some(VoiceCommand::Volume {
            peer: self.member.clone(),
            level,
        })
    }
}

pub(super) type Panel = Call<Session>;

/// Idle, AudioUnavailable and Ended accept a new session into Joining.
/// Connected starts Muted. An explicit click or authorized key press enters Opening. A
/// publication acknowledgement enters Live. Mute from Live, or from Opening
/// to cancel an unmute, waits in
/// Muting until acknowledged. The worker says Muted once per open period,
/// so a key release that beats a mute request answers it, and no second
/// answer can cancel a later Opening. InputFailed allows listening and retry.
/// Deafen moves Muted, Live or InputFailed through Deafening to Deafened.
/// Undeafen waits in Restoring for Listening and always returns Muted.
/// Transport loss enters Recovering. Only a fresh connection can restore
/// Muted or Deafened. Audio loss retires the session in AudioUnavailable
/// until dismissal or a new muted join. Other failure, denial or loss
/// of the voice destination in a roster enters Ended even while joining.
/// Leave always returns to Idle. Sidebar and inline Join/Switch share the same
/// destination checks. Switching detaches the current session before joining
/// a different channel. A deafened switch restores Deafened. Each session owns
/// its receiver, so late events cannot affect a later join. No terminal states.
#[derive(Default)]
pub(super) enum Call<T> {
    #[default]
    Idle,
    Joining(T),
    Recovering(T),
    Muted(T),
    Opening(T),
    Live(T),
    Muting(T),
    Deafening(T),
    Deafened(T),
    Restoring(T),
    InputFailed(T),
    AudioUnavailable,
    Ended,
}

enum Action<T> {
    Join(T),
    Press(VoicePress),
    Unmute,
    Mute,
    Deafen,
    Undeafen,
    Event(VoiceEvent),
    Leave,
}

impl<T> Call<T> {
    pub(super) fn can_join(&self) -> bool {
        matches!(self, Self::Idle | Self::AudioUnavailable | Self::Ended)
    }

    fn session(&mut self) -> Option<&mut T> {
        match self {
            Self::Idle | Self::AudioUnavailable | Self::Ended => None,
            Self::Joining(s)
            | Self::Recovering(s)
            | Self::Muted(s)
            | Self::Opening(s)
            | Self::Live(s)
            | Self::Muting(s)
            | Self::Deafening(s)
            | Self::Deafened(s)
            | Self::Restoring(s)
            | Self::InputFailed(s) => Some(s),
        }
    }

    fn transition(&mut self, action: Action<T>) -> Option<VoiceCommand> {
        use Action::*;
        use VoiceEvent as E;
        let mut command = None;
        *self = match (std::mem::take(self), action) {
            (_, Leave) => Self::Idle,
            (Self::Idle | Self::AudioUnavailable | Self::Ended, Join(s)) => Self::Joining(s),
            (Self::Joining(s) | Self::Recovering(s), Event(E::Connected)) => Self::Muted(s),
            (Self::Joining(s) | Self::Recovering(s), Event(E::RestoredDeafened)) => {
                Self::Deafened(s)
            }
            (
                Self::Muted(s)
                | Self::Opening(s)
                | Self::Live(s)
                | Self::Muting(s)
                | Self::Deafening(s)
                | Self::Deafened(s)
                | Self::Restoring(s)
                | Self::InputFailed(s),
                Event(E::Recovering),
            ) => Self::Recovering(s),
            (Self::Muted(s) | Self::InputFailed(s), Press(press)) if press.is_held() => {
                command = Some(VoiceCommand::Hold(press));
                Self::Opening(s)
            }
            (Self::Muted(s) | Self::InputFailed(s), Unmute) => {
                command = Some(VoiceCommand::Unmute);
                Self::Opening(s)
            }
            (Self::Opening(s), Event(E::Publishing)) => Self::Live(s),
            (Self::Muted(s) | Self::Live(s) | Self::InputFailed(s), Deafen) => {
                command = Some(VoiceCommand::Deafen(true));
                Self::Deafening(s)
            }
            (Self::Deafening(s), Event(E::Deafened)) => Self::Deafened(s),
            (Self::Deafened(s), Undeafen) => {
                command = Some(VoiceCommand::Deafen(false));
                Self::Restoring(s)
            }
            (Self::Restoring(s), Event(E::Listening)) => Self::Muted(s),
            (Self::Opening(s) | Self::Live(s), Mute) => {
                command = Some(VoiceCommand::Mute);
                Self::Muting(s)
            }
            (Self::Muting(s) | Self::Live(s) | Self::Opening(s), Event(E::Muted)) => Self::Muted(s),
            (Self::Opening(s) | Self::Live(s) | Self::Muting(s), Event(E::InputFailed)) => {
                Self::InputFailed(s)
            }
            (state, Event(E::AudioUnavailable)) if !state.can_join() => Self::AudioUnavailable,
            (state, Event(E::Ended)) if !state.can_join() => Self::Ended,
            (state, _) => state,
        };
        command
    }

    fn press_timing(&self, sharing: bool) -> Timing {
        match self {
            Self::Muted(_) | Self::InputFailed(_) if !sharing => Timing::Now,
            Self::Muted(_)
            | Self::InputFailed(_)
            | Self::Opening(_)
            | Self::Live(_)
            | Self::Muting(_) => Timing::Later,
            _ => Timing::Never,
        }
    }

    #[cfg(windows)]
    fn microphone(&self) -> Microphone {
        match self {
            // Muting stays live until the worker confirms it.
            Self::Live(_) | Self::Muting(_) => Microphone::Live,
            Self::Opening(_) => Microphone::Opening,
            _ => Microphone::Closed,
        }
    }

    fn detach(&mut self) -> Option<T> {
        match std::mem::take(self) {
            Self::Idle | Self::Ended | Self::AudioUnavailable => None,
            Self::Joining(s)
            | Self::Recovering(s)
            | Self::Muted(s)
            | Self::Opening(s)
            | Self::Live(s)
            | Self::Muting(s)
            | Self::Deafening(s)
            | Self::Deafened(s)
            | Self::Restoring(s)
            | Self::InputFailed(s) => Some(s),
        }
    }

    pub(super) fn leave(&mut self) {
        self.transition(Action::Leave);
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Destination {
    Join,
    Current,
    Switch,
}

impl Destination {
    fn for_channel(current: Option<(&str, &str)>, target: (&str, &str)) -> Self {
        match current {
            None => Self::Join,
            Some(active) if active == target => Self::Current,
            Some(_) => Self::Switch,
        }
    }
    pub(super) fn label(self) -> &'static str {
        match self {
            Self::Join => "Join voice",
            Self::Current => "Current voice channel",
            Self::Switch => "Switch voice",
        }
    }
}

impl Panel {
    #[cfg(windows)]
    pub(super) fn status(&mut self) -> Option<CallStatus> {
        let microphone = self.microphone();
        self.session().map(|session| CallStatus {
            id: session.id,
            microphone,
            sharing: session.share.active(),
        })
    }

    /// Apply a tray choice through the same transitions as the panel buttons.
    #[cfg(windows)]
    pub(super) fn control(&mut self, action: CallAction) {
        let command = match action {
            CallAction::Leave => return self.leave(),
            CallAction::Mute => self.transition(Action::Mute),
            CallAction::StopShare => self.session().and_then(|s| s.share.stop()),
        };
        if let Some(command) = command
            && !self.session().expect("active call").call.send(command)
        {
            self.transition(Action::Event(VoiceEvent::Ended));
        }
    }

    pub(super) fn reconcile(&mut self, groups: &[GroupSnapshot]) {
        if let Some(session) = self.session()
            && !voice_available(groups, &session.group_id, &session.channel_id)
        {
            self.transition(Action::Event(VoiceEvent::Ended));
        }
    }

    pub(super) fn joined_roster(
        &mut self,
        ui: &mut egui::Ui,
        contacts: &clarity_identity::Contacts,
    ) -> bool {
        let local = match self {
            Self::Live(_) => "Mic on",
            Self::Opening(_) => "Starting microphone",
            Self::Muting(_) | Self::Deafening(_) => "Muting",
            Self::Muted(_) | Self::Deafened(_) | Self::Restoring(_) | Self::InputFailed(_) => {
                "Muted"
            }
            _ => return false,
        };
        let listening = !matches!(
            self,
            Self::Deafening(_) | Self::Deafened(_) | Self::Restoring(_)
        );
        let session = self.session().expect("connected session");
        ui.label(format!("You  -  {local}{}", session.share.label()));
        for peer in &session.peers {
            let name = contacts
                .name_of(&peer.member.code)
                .unwrap_or(&peer.member.code);
            let (status, speaking) = peer.status(listening, Instant::now());
            let screen =
                screens::status(&peer.member.screen).map_or(String::new(), |s| format!(" · {s}"));
            if let Some(left) = speaking {
                ui.ctx().request_repaint_after(left);
                ui.strong(format!("{name}  -  {status}{screen}"));
            } else {
                ui.label(format!("{name}  -  {status}{screen}"));
            }
        }
        true
    }

    pub(super) fn destination(
        &mut self,
        group: &GroupSnapshot,
        channel: &GroupChannel,
    ) -> Destination {
        Destination::for_channel(
            self.session()
                .map(|s| (s.group_id.as_str(), s.channel_id.as_str())),
            (&group.id, &channel.id),
        )
    }

    pub(super) fn join(
        &mut self,
        ctx: &egui::Context,
        (rt, line): (
            &tokio::runtime::Handle,
            &mut clarity_client::voice::VoiceLine,
        ),
        config: PresenceConfig,
        primary: Option<[u8; 32]>,
        (group, channel): (&GroupSnapshot, &GroupChannel),
        (input, output): (VoiceInput, VoiceOutput),
    ) {
        if self.destination(group, channel) == Destination::Current {
            return;
        }
        let previous = self.detach().map(|session| session.call);
        let wake = ctx.clone();
        let call = VoiceCall::join_on(
            (rt, line),
            config,
            primary,
            (group.id.clone(), channel.id.clone()),
            (input, output),
            previous,
            move || wake.request_repaint(),
        );
        self.transition(Action::Join(Session {
            #[cfg(windows)]
            id: uuid::Uuid::new_v4(),
            group_id: group.id.clone(),
            channel_id: channel.id.clone(),
            label: format!("{} · {}", group.name, channel.name),
            call,
            peers: Vec::new(),
            share: share::Controls::default(),
            runtime: rt.clone(),
            talk: talk::Talk::default(),
            press: None,
        }));
        ctx.request_repaint();
    }

    pub(super) fn logic(&mut self, ctx: &egui::Context, allowed: bool) {
        while let Some(session) = self.session() {
            let event = match session.call.try_recv() {
                Ok(VoiceEvent::Recovering) => {
                    session.talk.interrupt();
                    session.share = share::Controls::default();
                    for peer in &mut session.peers {
                        peer.member.screen = RemoteScreen::None;
                        peer.display = screens::Display::restore(None, &peer.member.screen);
                        peer.volume.restore(session.call.level(&peer.member));
                    }
                    VoiceEvent::Recovering
                }
                Ok(VoiceEvent::Sharing(status)) => {
                    session.share.update(status);
                    continue;
                }
                Ok(VoiceEvent::Roster(peers)) => {
                    session.peers = roster(&session.peers, peers);
                    continue;
                }
                Ok(VoiceEvent::Speech { peer, at }) => {
                    if let Some(row) = session.peers.iter_mut().find(|row| {
                        row.member.same_participant(&peer)
                            && row.member.microphone == RemoteMic::Open
                            && peer.microphone == RemoteMic::Open
                    }) {
                        row.activity.sample(at);
                    }
                    continue;
                }
                Ok(event) => event,
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => VoiceEvent::Ended,
            };
            self.transition(Action::Event(event));
        }
        let Some(session) = self.session() else {
            return;
        };
        if let Some(press) = session.talk.poll(ctx, allowed) {
            session.press = Some(press);
        }
        let sharing = session.share.starting();
        let timing = if allowed {
            self.press_timing(sharing)
        } else {
            Timing::Never
        };
        if let Some(press) = timing.take(&mut self.session().expect("active call").press)
            && let Some(command) = self.transition(Action::Press(press))
            && !self.session().expect("active call").call.send(command)
        {
            self.transition(Action::Event(VoiceEvent::Ended));
        }
    }

    pub(super) fn controls(&mut self, ui: &mut egui::Ui, pal: &Palette) {
        let (status, button) = match self {
            Self::Idle => return,
            Self::AudioUnavailable | Self::Ended => {
                let message = if matches!(self, Self::AudioUnavailable) {
                    "Voice stopped. Use Find devices to check your microphone and speakers, then rejoin muted."
                } else {
                    "Voice ended or could not start. The channel may be full, or this account may be in voice on another device. Refresh Groups to check access, then try again."
                };
                ui.horizontal_wrapped(|ui| {
                    ui.colored_label(pal.amber, message);
                    if ui.button("Dismiss").clicked() {
                        self.leave();
                    }
                });
                return;
            }
            Self::Recovering(_) => ("Reconnecting voice with microphone muted...", None),
            Self::Joining(_) => ("Joining voice…", None),
            Self::Muted(_) => (
                "Microphone muted",
                Some(("Unmute microphone", Action::Unmute)),
            ),
            Self::Opening(_) => ("Starting microphone…", Some(("Cancel", Action::Mute))),
            Self::Live(_) => ("Microphone on", Some(("Mute microphone", Action::Mute))),
            Self::Muting(_) => ("Muting microphone…", None),
            Self::Deafening(_) => ("Silencing voice and microphone…", None),
            Self::Deafened(_) => (
                "Deafened · Microphone muted",
                Some(("Undeafen", Action::Undeafen)),
            ),
            Self::Restoring(_) => ("Restoring voice playback…", None),
            Self::InputFailed(_) => (
                "Microphone unavailable. Listening only.",
                Some(("Retry microphone", Action::Unmute)),
            ),
        };
        egui::Frame::NONE
            .fill(pal.card)
            .inner_margin(egui::Margin::symmetric(22, 12))
            .show(ui, |ui| {
                ui.set_min_width(ui.available_width());
                ui.spacing_mut().item_spacing = egui::vec2(10.0, 8.0);
                ui.spacing_mut().interact_size.y = 30.0;
                let selectable = matches!(self, Self::Muted(_) | Self::InputFailed(_));
                let pending = matches!(self, Self::Joining(_) | Self::Recovering(_));
                let session = self.session().expect("active call");
                let talk = &mut session.talk;
                let label = session.label.clone();
                let button = button.filter(|(_, action)| {
                    (!talk.enabled() || matches!(action, Action::Undeafen))
                        && !(session.share.starting() && matches!(action, Action::Unmute))
                });
                ui.horizontal_wrapped(|ui| {
                    ui.label(crate::ui::heading(label, 16.0, pal.text_bright));
                    ui.label(crate::ui::text(
                        status,
                        14.0,
                        if pending { pal.amber } else { pal.text },
                    ));
                    let action = button
                        .and_then(|(label, action)| ui.button(label).clicked().then_some(action));
                    let action =
                        if matches!(self, Self::Muted(_) | Self::Live(_) | Self::InputFailed(_))
                            && ui.button("Deafen").clicked()
                        {
                            Some(Action::Deafen)
                        } else {
                            action
                        };
                    if let Some(action) = action
                        && let Some(command) = self.transition(action)
                        && !self.session().expect("pending command").call.send(command)
                    {
                        self.transition(Action::Event(VoiceEvent::Ended));
                    }
                    if ui
                        .button(crate::ui::strong("Leave voice", 14.0, pal.red))
                        .clicked()
                    {
                        self.leave();
                    }
                });
                if pending {
                    return;
                }
                if let Some(session) = self.session()
                    && (selectable || session.talk.enabled())
                {
                    session.talk.controls(ui, &session.runtime);
                }
                let listening = !matches!(
                    self,
                    Self::Deafening(_) | Self::Deafened(_) | Self::Restoring(_)
                );
                let stable = matches!(
                    self,
                    Self::Live(_) | Self::Muted(_) | Self::InputFailed(_) | Self::Deafened(_)
                );
                if let Some(session) = self.session()
                    && let Some(command) = session.share.show(ui, &session.runtime, stable)
                    && !session.call.send(command)
                {
                    self.transition(Action::Event(VoiceEvent::Ended));
                    return;
                }
                if let Some(session) = self.session()
                    && !session.peers.is_empty()
                {
                    let Some(watching) = screens::gallery(ui, &mut session.peers, |command| {
                        session.call.send(command)
                    }) else {
                        self.transition(Action::Event(VoiceEvent::Ended));
                        return;
                    };
                    let sent = egui::ScrollArea::vertical()
                        .id_salt("voice-participants")
                        .max_height(128.0)
                        .show(ui, |ui| {
                            for peer in &mut session.peers {
                                let request = ui
                                    .push_id(peer.member.sid.clone(), |ui| {
                                        ui.horizontal_wrapped(|ui| {
                                            let volume = peer.controls(ui, listening);
                                            screens::controls(
                                                ui,
                                                &peer.member,
                                                watching < WATCH_LIMIT,
                                            )
                                            .or(volume)
                                        })
                                        .inner
                                    })
                                    .inner;
                                if let Some(command) = request
                                    && !session.call.send(command)
                                {
                                    return false;
                                }
                            }
                            true
                        })
                        .inner;
                    if !sent {
                        self.transition(Action::Event(VoiceEvent::Ended));
                    }
                }
                ui.small("Leaving Groups ends voice. The voice server can access audio and video.");
            });
    }
}

fn voice_available(groups: &[GroupSnapshot], group: &str, channel: &str) -> bool {
    groups.iter().any(|g| {
        g.id == group
            && g.voice_enabled == Some(true)
            && g.channels
                .iter()
                .any(|c| c.id == channel && c.kind == clarity_protocol::ChannelKind::Voice)
    })
}

#[cfg(test)]
mod tests {
    use super::{Action::*, *};
    use VoiceEvent as E;

    #[test]
    fn roster_requires_the_original_voice_destination_and_enabled_service() {
        let mut groups = [super::super::channel_notifications::tests::group()];
        groups[0].voice_enabled = Some(true);
        assert!(!voice_available(&groups, "g", "c"));
        groups[0].channels[0].kind = clarity_protocol::ChannelKind::Voice;
        assert!(voice_available(&groups, "g", "c"));
        assert!(!voice_available(&groups, "other", "c"));
        assert!(!voice_available(&groups, "g", "other"));
        for enabled in [Some(false), None] {
            groups[0].voice_enabled = enabled;
            assert!(!voice_available(&groups, "g", "c"));
        }
        let mut call = Call::Joining(1);
        call.transition(Event(E::Ended));
        call.transition(Event(E::Connected));
        assert!(matches!(call, Call::Ended));
    }

    #[cfg(windows)]
    #[test]
    fn the_tray_reports_an_open_microphone_until_mute_is_confirmed() {
        let mut call = Call::Joining(1);
        assert_eq!(call.microphone(), Microphone::Closed);
        call.transition(Event(E::Connected));
        call.transition(Unmute);
        assert_eq!(call.microphone(), Microphone::Opening);
        call.transition(Event(E::Publishing));
        assert_eq!(call.microphone(), Microphone::Live);
        call.transition(Mute);
        assert_eq!(call.microphone(), Microphone::Live);
        call.transition(Event(E::Muted));
        assert_eq!(call.microphone(), Microphone::Closed);
    }

    #[test]
    fn a_quick_second_press_waits_for_the_microphone_to_settle() {
        let mut call = Call::Muted(1);
        assert_eq!(call.press_timing(false), Timing::Now);
        // A starting share briefly owns the publisher.
        assert_eq!(call.press_timing(true), Timing::Later);
        let (first, press) = clarity_client::voice::voice_press();
        assert!(call.transition(Press(press)).is_some());
        drop(first);
        let (second, press) = clarity_client::voice::voice_press();
        let mut waiting = Some(press);
        for event in [E::Publishing, E::Muted] {
            assert!(call.press_timing(false).take(&mut waiting).is_none());
            call.transition(Event(event));
        }
        let press = call.press_timing(false).take(&mut waiting).unwrap();
        assert!(press.is_held());
        assert!(matches!(
            call.transition(Press(press)),
            Some(VoiceCommand::Hold(_))
        ));
        drop(second);
    }

    #[test]
    fn deafening_or_reconnecting_drops_a_waiting_press() {
        for call in [
            Call::Joining(1),
            Call::Recovering(1),
            Call::Deafening(1),
            Call::Deafened(1),
            Call::Restoring(1),
        ] {
            let mut waiting = Some(2);
            assert_eq!(call.press_timing(false).take(&mut waiting), None);
            assert_eq!(waiting, None);
        }
    }

    #[test]
    fn switching_compares_both_group_and_channel_ids() {
        let current = ("friends", "lounge");
        assert!(Destination::for_channel(None, current) == Destination::Join);
        assert!(Destination::for_channel(Some(current), current) == Destination::Current);
        for next in [("friends", "study"), ("another", "lounge")] {
            assert!(Destination::for_channel(Some(current), next) == Destination::Switch);
        }
    }

    #[test]
    fn switching_retires_every_active_phase_before_a_new_muted_join() {
        for mut call in [
            Call::Joining(1),
            Call::Recovering(1),
            Call::Muted(1),
            Call::Opening(1),
            Call::Live(1),
            Call::Muting(1),
            Call::Deafening(1),
            Call::Deafened(1),
            Call::Restoring(1),
            Call::InputFailed(1),
        ] {
            assert_eq!(call.detach(), Some(1));
            assert!(matches!(call, Call::Idle));
            call.transition(Join(2));
            assert!(call.transition(Unmute).is_none());
            call.transition(Event(E::Connected));
            assert!(matches!(call, Call::Muted(2)));
        }
        for mut call in [Call::Idle, Call::AudioUnavailable, Call::Ended] {
            assert_eq!(call.detach(), None);
            call.transition(Join(3));
            call.transition(Event(E::RestoredDeafened));
            assert!(matches!(call, Call::Deafened(3)));
            assert!(call.transition(Unmute).is_none());
        }
    }

    #[test]
    fn an_unmute_can_be_cancelled_while_the_microphone_starts() {
        let mut call = Call::Opening(1);
        assert!(matches!(call.transition(Mute), Some(VoiceCommand::Mute)));
        assert!(matches!(call, Call::Muting(1)));
        // The microphone may have opened just before the request arrived.
        call.transition(Event(E::Publishing));
        assert!(matches!(call, Call::Muting(1)));
        call.transition(Event(E::Muted));
        assert!(matches!(call, Call::Muted(1)));
    }

    #[test]
    fn device_loss_retires_the_session_and_rejoin_is_muted() {
        for mut call in [
            Call::Joining(1),
            Call::Recovering(1),
            Call::Muted(1),
            Call::Opening(1),
            Call::Live(1),
            Call::Muting(1),
            Call::Deafening(1),
            Call::Deafened(1),
            Call::Restoring(1),
            Call::InputFailed(1),
        ] {
            call.transition(Event(E::AudioUnavailable));
            assert!(call.session().is_none());
            assert!(call.transition(Unmute).is_none());
            call.transition(Event(E::Connected));
            call.transition(Event(E::Publishing));
            assert!(matches!(call, Call::AudioUnavailable));
            call.transition(Join(2));
            call.transition(Event(E::Connected));
            assert!(matches!(call, Call::Muted(2)));
        }
        let mut call = Call::<()>::AudioUnavailable;
        call.transition(Leave);
        assert!(matches!(call, Call::Idle));
    }

    #[test]
    fn reconnect_discards_uncommitted_slider_changes_and_retains_mute() {
        let mut volume = Volume::Dragging(155);
        volume.restore(0.57);
        assert_eq!(volume, Volume::Playing(57));
        volume.toggle();
        volume.restore(0.0);
        assert_eq!(volume, Volume::Muted(57));
    }

    #[test]
    fn interrupted_calls_only_resume_muted_and_a_cancelled_retry_cannot_return() {
        for mut call in [
            Call::Muted(1),
            Call::Opening(1),
            Call::Live(1),
            Call::Muting(1),
            Call::Deafening(1),
            Call::Deafened(1),
            Call::Restoring(1),
            Call::InputFailed(1),
        ] {
            call.transition(Event(E::Recovering));
            assert!(call.transition(Unmute).is_none());
            call.transition(Event(E::Publishing));
            call.transition(Event(E::Recovering));
            assert!(matches!(call, Call::Recovering(1)));
            call.transition(Event(E::Connected));
            assert!(matches!(call, Call::Muted(1)));
        }
        let mut call = Call::Recovering(2);
        call.transition(Event(E::RestoredDeafened));
        assert!(matches!(call, Call::Deafened(2)));
        call.transition(Event(E::Recovering));
        call.leave();
        call.transition(Event(E::Connected));
        assert!(matches!(call, Call::Idle));
        let mut call = Call::Recovering(3);
        call.transition(Event(E::Ended));
        assert!(matches!(call, Call::Ended));
    }

    #[test]
    fn a_hold_requires_a_live_key_and_an_available_microphone() {
        use clarity_client::voice::voice_press;
        let mut call = Call::Muted(1);
        let (release, press) = voice_press();
        drop(release);
        assert!(call.transition(Press(press)).is_none());
        assert!(matches!(call, Call::Muted(1)));
        let (release, press) = voice_press();
        assert!(matches!(
            call.transition(Press(press)),
            Some(VoiceCommand::Hold(_))
        ));
        assert!(matches!(call, Call::Opening(1)));
        drop(release);
        call.transition(Event(E::Muted));
        call.transition(Event(E::Publishing));
        assert!(matches!(call, Call::Muted(1)));
        let (_release, press) = voice_press();
        call.transition(Deafen);
        assert!(call.transition(Press(press)).is_none());
        assert!(matches!(call, Call::Deafening(1)));
    }

    #[test]
    fn deafen_suppresses_microphone_actions_and_restores_listen_only() {
        for mut call in [Call::Live(1), Call::Muted(1), Call::InputFailed(1)] {
            assert!(matches!(
                call.transition(Deafen),
                Some(VoiceCommand::Deafen(true))
            ));
            call.transition(Event(E::Muted));
            assert!(matches!(call, Call::Deafening(1)));
            assert!(call.transition(Undeafen).is_none());
            call.transition(Event(E::Deafened));
            assert!(matches!(call, Call::Deafened(1)));
            assert!(call.transition(Unmute).is_none());
            assert!(matches!(
                call.transition(Undeafen),
                Some(VoiceCommand::Deafen(false))
            ));
            assert!(matches!(call, Call::Restoring(1)));
            assert!(call.transition(Event(E::Listening)).is_none());
            assert!(matches!(call, Call::Muted(1)));
        }
    }

    #[test]
    fn volume_sends_once_on_release_and_mute_preserves_the_selected_level() {
        let mut volume = Volume::Playing(100);
        assert_eq!(volume.set(120, true), None);
        assert_eq!(volume.set(150, true), None);
        assert_eq!(volume.percent(), 150);
        assert_eq!(volume.set(150, false), Some(1.5));
        assert_eq!(volume.toggle(), 0.0);
        assert_eq!(volume.set(15, false), None);
        assert_eq!(volume.toggle(), 1.5);
        assert_eq!(volume.set(300, false), Some(2.0));
        assert_eq!(volume.set(0, false), Some(0.0));
        assert_eq!(volume.set(85, true), None);
        assert_eq!(volume.toggle(), 0.0);
        assert_eq!(volume.toggle(), 0.85);
    }

    #[test]
    fn activity_expires_from_capture_time_and_old_reports_cannot_shorten_it() {
        let now = Instant::now();
        let mut activity = Activity::Quiet;
        assert_eq!(activity.remaining(now), None);
        activity.sample(now);
        activity.sample(now + Duration::from_millis(250));
        activity.sample(now);
        assert_eq!(
            activity.remaining(now + Duration::from_millis(600)),
            Some(Duration::from_millis(250))
        );
        assert_eq!(activity.remaining(now + Duration::from_millis(850)), None);
    }

    #[test]
    fn remote_mute_clears_speech_without_resetting_personal_volume() {
        let now = Instant::now();
        let mut peer = VoicePeer {
            screen: RemoteScreen::None,
            sid: "sid".into(),
            code: "friend".into(),
            microphone: RemoteMic::Open,
        };
        let mut rows = roster(&[], vec![peer.clone()]);
        rows[0].volume = Volume::Playing(45);
        rows[0].activity.sample(now);
        assert_eq!(rows[0].status(true, now).0, "Speaking");
        assert_eq!(rows[0].status(false, now).0, "Mic on");
        peer.microphone = RemoteMic::Silent;
        rows = roster(&rows, vec![peer.clone()]);
        assert_eq!(rows[0].status(true, now).0, "Muted");
        assert_eq!(rows[0].volume, Volume::Playing(45));
        peer.microphone = RemoteMic::Open;
        rows = roster(&rows, vec![peer]);
        assert_eq!(rows[0].status(true, now).0, "Mic on");
        assert_eq!(rows[0].volume, Volume::Playing(45));
    }

    #[test]
    fn roster_changes_keep_local_mix_only_for_the_same_participant() {
        let peer = |sid: &str, code: &str| VoicePeer {
            screen: RemoteScreen::None,
            sid: sid.into(),
            code: code.into(),
            microphone: RemoteMic::Open,
        };
        let mut initial = roster(&[], vec![peer("a", "alice"), peer("b", "bob")]);
        initial[0].volume = Volume::Muted(80);
        initial[0].activity.sample(Instant::now());
        initial[1].volume = Volume::Playing(160);
        let refreshed = roster(&initial, vec![peer("b", "bob"), peer("a", "alice")]);
        assert_eq!(refreshed[0].volume, Volume::Playing(160));
        assert_eq!(refreshed[1].volume, Volume::Muted(80));
        assert_eq!(refreshed[1].activity, initial[0].activity);
        let replaced = roster(&refreshed, vec![peer("a", "cara"), peer("c", "bob")]);
        assert!(
            replaced
                .iter()
                .all(|p| p.volume == Volume::Playing(100) && p.activity == Activity::Quiet)
        );
        assert!(roster(&replaced, vec![]).is_empty());
    }

    #[test]
    fn join_is_muted_and_microphone_changes_wait_for_acknowledgement() {
        let mut call = Call::default();
        assert!(call.can_join());
        assert!(call.transition(Join(1)).is_none());
        assert!(!call.can_join());
        assert!(call.transition(Unmute).is_none());
        call.transition(Event(E::Connected));
        assert!(matches!(call, Call::Muted(1)));
        call.transition(Event(E::Publishing));
        assert!(matches!(call, Call::Muted(1)));
        assert!(matches!(
            call.transition(Unmute),
            Some(VoiceCommand::Unmute)
        ));
        assert!(matches!(call, Call::Opening(1)));
        assert!(call.transition(Unmute).is_none());
        call.transition(Event(E::Publishing));
        call.transition(Event(E::Speech {
            peer: VoicePeer {
                screen: RemoteScreen::None,
                sid: "a".into(),
                code: "alice".into(),
                microphone: RemoteMic::Open,
            },
            at: Instant::now(),
        }));
        call.transition(Join(2));
        assert!(matches!(call, Call::Live(1)));
        assert!(matches!(call.transition(Mute), Some(VoiceCommand::Mute)));
        assert!(matches!(call, Call::Muting(1)));
        assert!(call.transition(Unmute).is_none());
        call.transition(Event(E::Muted));
        assert!(matches!(call, Call::Muted(1)));
    }

    #[test]
    fn device_failure_requires_explicit_retry_and_forced_mute_stops_live_indication() {
        for mut call in [Call::Opening(1), Call::Live(1), Call::Muting(1)] {
            call.transition(Event(E::InputFailed));
            assert!(matches!(call, Call::InputFailed(1)));
            assert!(matches!(
                call.transition(Unmute),
                Some(VoiceCommand::Unmute)
            ));
            assert!(matches!(call, Call::Opening(1)));
        }
        for mut call in [Call::Opening(1), Call::Live(1)] {
            call.transition(Event(E::Muted));
            assert!(matches!(call, Call::Muted(1)));
        }
    }

    #[test]
    fn leaving_or_losing_voice_retires_the_event_stream_before_rejoin() {
        for action in [Leave, Event(E::Ended)] {
            let (tx, rx) = tokio::sync::oneshot::channel::<()>();
            let mut call = Call::Joining(rx);
            call.transition(action);
            assert!(tx.is_closed());
            assert!(call.can_join());
            call.transition(Join(tokio::sync::oneshot::channel().1));
            assert!(matches!(call, Call::Joining(_)));
            call.leave();
            assert!(matches!(call, Call::Idle));
        }
    }
}
