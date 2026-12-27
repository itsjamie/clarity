//! The call this app is in: its state, everyone in it, and what is sent to
//! the voice worker. `call_model.rs` is what pages read of it, and
//! `call_view.rs` draws that.
use super::voice_setup::routes;
use crate::{notice::Notice, share_picker::Recent, theme::Palette, volume::Volume};
use clarity_client::{
    presence::PresenceConfig,
    voice::{
        RemoteMic, RemoteScreen, ShareNotice, VoiceCall, VoiceCommand, VoiceEnd, VoiceEvent,
        VoiceLine, VoicePeer, VoicePress, VoiceVolumes, WATCH_LIMIT,
    },
};
#[cfg(test)]
use clarity_identity::TalkKey;
use clarity_identity::{Audio, CaptureProfile};
use clarity_protocol::GroupSnapshot;
use std::{
    collections::VecDeque,
    time::{Duration, Instant},
};
use tokio::{runtime::Handle, sync::mpsc::error::TryRecvError};

#[path = "call_screen.rs"]
mod call_screen;
#[path = "call_stage.rs"]
mod call_stage;
#[path = "call_view.rs"]
mod call_view;
#[path = "call_model.rs"]
mod model;
#[path = "group_screens.rs"]
mod screens;
#[path = "group_share.rs"]
mod share;
#[path = "talk.rs"]
mod talk;

pub use call_view::call_buttons;
pub(in crate::groups) use call_view::{about_sound, follow, share_pill};
pub use model::{CallAct, CallModel, Caller, Mic, Screen, Watched};
#[cfg(any(test, debug_assertions))]
pub(in crate::groups) use share::Posed;
pub use share::{Loss, OnAir, Share};
pub use talk::PushToTalk;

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
    group: String,
    channel: String,
    port: Port,
    speakers: Speakers,
    peers: Vec<Peer>,
    audience: crate::audience::Subscribers,
    /// Your own, and Quiet unless your microphone is on.
    activity: Activity,
    share: share::Controls,
    talk: talk::Talk,
    /// The latest shortcut press, until the call can use or must drop it.
    press: Option<VoicePress>,
}

/// Whether the user can hear the call.
///
/// ```text
/// any    --gone or refusing-->            Gone
/// Gone   --the user has read it-->        Known
/// Known  --the user chose others-->       Gone, until these play
/// any    --these or others play again-->  Fine
/// ```
///
/// The worker tells a loss and its end once each, also when a lost connection
/// or another choice lies between them. No terminal state.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Speakers {
    #[default]
    Fine,
    Gone,
    /// Still gone, but nothing has to be said about it any more.
    Known,
}

impl Speakers {
    pub fn silent(self) -> bool {
        self != Self::Fine
    }

    fn read(self) -> Self {
        match self {
            Self::Gone => Self::Known,
            other => other,
        }
    }

    fn others_chosen(self) -> Self {
        match self {
            Self::Known => Self::Gone,
            other => other,
        }
    }
}

/// The voice worker behind a call.
pub(super) enum Port {
    Live {
        call: VoiceCall,
        /// The devices it was told to use.
        audio: Audio,
        /// For the pickers and shortcuts that belong to this call.
        runtime: Handle,
        ctx: egui::Context,
    },
    /// No server, device or media. The demo and tests put events in and look
    /// at what was sent. Nothing is answered by itself.
    #[cfg_attr(not(debug_assertions), allow(dead_code))]
    Demo {
        events: VecDeque<VoiceEvent>,
        sent: Vec<VoiceCommand>,
        audio: Audio,
        volumes: VoiceVolumes,
    },
}

impl Port {
    #[cfg(test)]
    pub(super) fn demo() -> Self {
        Self::demo_with(VoiceVolumes::default())
    }

    #[cfg(any(test, debug_assertions))]
    pub(super) fn demo_with(volumes: VoiceVolumes) -> Self {
        Self::Demo {
            events: VecDeque::new(),
            sent: Vec::new(),
            audio: Audio::default(),
            volumes,
        }
    }

    /// Returns what it used before, if that is something else.
    fn use_audio(&mut self, next: &Audio) -> Option<Audio> {
        let (Self::Live { audio, .. } | Self::Demo { audio, .. }) = self;
        if audio == next {
            return None;
        }
        let before = std::mem::replace(audio, next.clone());
        if let Self::Live { call, .. } = self {
            call.use_devices(routes(next));
        }
        Some(before)
    }

    fn audio(&self) -> &Audio {
        let (Self::Live { audio, .. } | Self::Demo { audio, .. }) = self;
        audio
    }

    fn next(&mut self) -> Result<VoiceEvent, TryRecvError> {
        match self {
            Self::Live { call, .. } => call.try_recv(),
            Self::Demo { events, .. } => events.pop_front().ok_or(TryRecvError::Empty),
        }
    }

    /// False when the worker is gone.
    fn send(&mut self, command: VoiceCommand) -> bool {
        match self {
            Self::Live { call, .. } => call.send(command),
            Self::Demo { sent, .. } => {
                sent.push(command);
                true
            }
        }
    }

    fn level(&self, peer: &VoicePeer) -> f64 {
        match self {
            Self::Live { call, .. } => call.level(peer),
            Self::Demo { volumes, .. } => f64::from(volumes.percent(&peer.code)) / 100.0,
        }
    }

    fn helper(&self) -> Option<(&Handle, &egui::Context)> {
        match self {
            Self::Live { runtime, ctx, .. } => Some((runtime, ctx)),
            Self::Demo { .. } => None,
        }
    }
}

/// When a call can use a shortcut press. Each key-down yields only one, so
/// losing it would leave the user talking into a muted microphone. Later
/// keeps it while an earlier press settles. Never drops it, so holding the
/// key cannot undo a deafen or a reconnection.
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

/// Quiet becomes Speaking for 200 ms from a confirmed speech sample, long
/// enough to bridge the 80 ms reports and short pauses between syllables.
/// Only a newer sample extends it. Interruptions enter Reset, which ignores
/// queued samples from before playback resumed. No terminal state.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Activity {
    #[default]
    Quiet,
    Reset(Instant),
    Speaking(Instant),
}

impl Activity {
    fn sample(&mut self, at: Instant) {
        let until = at + Duration::from_millis(200);
        match *self {
            Self::Reset(since) if at < since => {}
            Self::Speaking(deadline) if deadline >= until => {}
            _ => *self = Self::Speaking(until),
        }
    }

    fn remaining(self, now: Instant) -> Option<Duration> {
        match self {
            Self::Speaking(until) if until > now => Some(until - now),
            _ => None,
        }
    }
}

#[cfg(test)]
fn roster(previous: &[Peer], incoming: Vec<VoicePeer>) -> Vec<Peer> {
    mix_roster(previous, incoming, |_| 1.0)
}

// A new participant gets the saved slider for their friend code. Only the
// same participant can keep a local mute, an unfinished drag or activity.
fn mix_roster(
    previous: &[Peer],
    incoming: Vec<VoicePeer>,
    level: impl Fn(&VoicePeer) -> f64,
) -> Vec<Peer> {
    incoming
        .into_iter()
        .map(|member| {
            let prior = previous.iter().find(|p| p.member.same_participant(&member));
            let activity = match prior {
                Some(peer) if member.microphone == RemoteMic::Open => {
                    if peer.member.microphone == RemoteMic::Open {
                        peer.activity
                    } else {
                        Activity::Reset(Instant::now())
                    }
                }
                _ => Activity::Quiet,
            };
            let volume = prior.map_or_else(
                || {
                    let mut volume = Volume::default();
                    volume.restore(level(&member));
                    volume
                },
                |p| p.volume,
            );
            Peer {
                display: screens::Display::restore(prior, &member.screen),
                member,
                volume,
                activity,
            }
        })
        .collect()
}

/// Compare confirmed media rosters only after connection. The initial and
/// recovery rosters arrive before Connected and establish a silent baseline.
/// A watch toggle, pause, volume or codec statistics never add a screen.
#[cfg(windows)]
fn call_change(
    previous: &[Peer],
    next: &[VoicePeer],
) -> Option<crate::notification_sound::CallEvent> {
    use crate::notification_sound::CallEvent;
    fn video(peer: &VoicePeer) -> Option<&str> {
        match &peer.screen {
            RemoteScreen::None => None,
            RemoteScreen::Available { sid, .. } | RemoteScreen::Watching { sid, .. } => Some(sid),
        }
    }
    let prior = |who: &VoicePeer| previous.iter().find(|p| p.member.same_participant(who));
    if previous.iter().any(|p| {
        matches!(p.member.screen, RemoteScreen::Watching { .. })
            && !next
                .iter()
                .any(|n| n.same_participant(&p.member) && video(n) == video(&p.member))
    }) {
        return Some(CallEvent::ScreenEnded);
    }
    if next
        .iter()
        .any(|n| video(n).is_some() && prior(n).is_some_and(|p| video(&p.member) != video(n)))
    {
        return Some(CallEvent::Sharing);
    }
    if next.iter().any(|n| prior(n).is_none()) {
        return Some(CallEvent::Joined);
    }
    (next.len() < previous.len()).then_some(CallEvent::Left)
}

impl Peer {
    fn audible(&self, listening: bool) -> bool {
        // A slider drag only previews the new level. The mixer applies it on release.
        listening
            && self.member.microphone == RemoteMic::Open
            && !matches!(self.volume, Volume::Muted(_) | Volume::Playing(0))
    }

    /// How long this person still counts as speaking, for someone who listens.
    fn speaking(&self, listening: bool, now: Instant) -> Option<Duration> {
        self.audible(listening)
            .then(|| self.activity.remaining(now))
            .flatten()
    }

    fn mic(&self, listening: bool, now: Instant) -> Mic {
        match self.member.microphone {
            RemoteMic::Silent => Mic::Muted,
            RemoteMic::Open if self.speaking(listening, now).is_some() => Mic::Speaking,
            RemoteMic::Open => Mic::On,
        }
    }
}

pub(super) type Panel = Call<Session>;

/// Where a call is, see [`Call`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Phase {
    Joining,
    /// The connection is lost and being rebuilt. The microphone is off.
    Reconnecting,
    /// The same for somebody who was talking.
    Interrupted,
    Muted,
    /// Muted since the connection came back, although they were talking. They may not know yet.
    Returned,
    /// The microphone is starting.
    Opening,
    Live,
    /// The microphone counts as on until this is confirmed.
    Muting,
    Deafening,
    /// No sound in either direction.
    Deafened,
    /// Sound is coming back. The microphone stays off.
    Restoring,
    /// The microphone does not work. Listening does.
    MicFailed,
}

impl Phase {
    /// What [`Phase::label`] says when there is nothing to know.
    pub const CONNECTED: &'static str = "Connected";

    /// What to know about the call on any page, in a few words: how the
    /// connection is, or that nobody hears you although you may think so.
    pub fn label(self) -> &'static str {
        match self {
            Self::Joining => "Joining…",
            Self::Reconnecting | Self::Interrupted => "Reconnecting…",
            Self::Returned => "You're back, and muted",
            Self::MicFailed => "Microphone not working",
            _ => Self::CONNECTED,
        }
    }

    pub fn connected(self) -> bool {
        !matches!(self, Self::Joining | Self::Reconnecting | Self::Interrupted)
    }

    /// Others may hear you.
    pub fn mic_on(self) -> bool {
        matches!(self, Self::Live | Self::Muting)
    }

    pub fn deafened(self) -> bool {
        matches!(self, Self::Deafening | Self::Deafened | Self::Restoring)
    }

    /// Holding the talk key can open the microphone.
    fn takes_keys(self) -> bool {
        self.connected() && !self.deafened()
    }

    /// Ready to open the microphone.
    fn closed(self) -> bool {
        matches!(self, Self::Muted | Self::Returned | Self::MicFailed)
    }

    /// Nothing is changing, so a shared screen can start.
    fn stable(self) -> bool {
        self.closed() || matches!(self, Self::Live | Self::Deafened)
    }
}

/// The call this app is in, or how the last one ended.
///
/// ```text
/// Idle | AudioUnavailable | Ended  --join-->          Joining
/// Joining | Reconnecting  --connected-->              Muted
/// Interrupted             --connected-->              Returned
/// Joining | Reconnecting | Interrupted  --connected, was deafened--> Deafened
/// Opening | Live | Returned  --connection lost-->     Interrupted
/// any other connected phase  --connection lost-->     Reconnecting
/// Muted | Returned | MicFailed  --unmute | key held-->  Opening
/// Opening                 --publishing-->             Live
/// Opening | Live          --mute-->                   Muting
/// Opening | Live | Muting --muted-->                  Muted
/// Returned | MicFailed    --mute-->                   Muted, for somebody who has read why
/// MicFailed               --another microphone chosen--> Muted, because nobody has tried that one
/// Interrupted             --mute-->                   Reconnecting
/// Opening | Live | Muting --microphone failed-->      MicFailed
/// Muted | Returned | MicFailed  --publishing-->       the same, and it is closed again
/// Muted | Returned | Live | MicFailed  --deafen-->    Deafening
/// Deafening               --deafened-->               Deafened
/// Deafened                --undeafen-->               Restoring
/// Restoring               --listening-->              Muted
/// In                      --the sound engine failed-->  AudioUnavailable
/// In                      --denied, lost or the channel is gone-->  Ended
/// any                     --leave | dismiss-->        Idle
/// ```
///
/// - Joining and reconnecting always end muted or deafened. Only a click or
///   an authorized key press opens the microphone.
/// - Whoever was talking when the connection was lost comes back to Returned,
///   which says so until they unmute, mute or deafen. A held key is let go of
///   before the connection is reported lost, so it never leads there.
/// - Mute from Opening takes an unmute back. The worker answers each request to
///   open the microphone once, with Live, Muted or MicFailed, and ends each
///   open period once. So a key release that beats a mute request answers it,
///   and nothing is left that could cancel a later Opening.
/// - Whoever reads that they are muted is muted. A microphone that opens
///   although nobody waits for it is closed again.
/// - Switching channels detaches the session before the next one joins, so
///   the user is never in two. A deafened switch stays deafened.
/// - Losing the microphone or the speakers never ends a call. MicFailed and
///   [`Speakers`] say so, and the user can go on or choose others.
/// - Each session owns its receiver, so late events cannot affect a later
///   call. No terminal state.
/// - Ended keeps the reason the worker gave. A worker that is gone without
///   one was lost, and a channel that is gone took the place back.
#[derive(Default)]
pub(super) enum Call<T> {
    #[default]
    Idle,
    In(Phase, T),
    AudioUnavailable,
    Ended(VoiceEnd),
}

enum Action<T> {
    Join(T),
    Press(VoicePress),
    Unmute,
    Mute,
    Deafen,
    Undeafen,
    /// The user chose another microphone, not only other processing.
    OtherMicrophone,
    Event(VoiceEvent),
    Leave,
}

impl<T> Call<T> {
    pub(super) fn can_join(&self) -> bool {
        self.active().is_none()
    }

    fn active(&self) -> Option<(Phase, &T)> {
        match self {
            Self::In(phase, session) => Some((*phase, session)),
            _ => None,
        }
    }

    fn session(&mut self) -> Option<&mut T> {
        match self {
            Self::In(_, session) => Some(session),
            _ => None,
        }
    }

    fn transition(&mut self, action: Action<T>) -> Option<VoiceCommand> {
        use Action::*;
        use Phase as P;
        use VoiceEvent as E;
        let (phase, session, action) = match (std::mem::take(self), action) {
            (_, Leave) => return None,
            (Self::In(phase, session), action) => (phase, session, action),
            (_, Join(session)) => {
                *self = Self::In(P::Joining, session);
                return None;
            }
            (state, _) => {
                *self = state;
                return None;
            }
        };
        let mut command = None;
        let next = match (phase, action) {
            (_, Event(E::AudioUnavailable)) => {
                *self = Self::AudioUnavailable;
                return None;
            }
            (_, Event(E::Ended(end))) => {
                *self = Self::Ended(end);
                return None;
            }
            (P::Joining | P::Reconnecting, Event(E::Connected)) => P::Muted,
            (P::Interrupted, Event(E::Connected)) => P::Returned,
            (P::Joining | P::Reconnecting | P::Interrupted, Event(E::RestoredDeafened)) => {
                P::Deafened
            }
            (P::Opening | P::Live | P::Returned, Event(E::Recovering)) => P::Interrupted,
            (phase, Event(E::Recovering)) if phase.connected() => P::Reconnecting,
            (phase, Press(press)) if phase.closed() && press.is_held() => {
                command = Some(VoiceCommand::Hold(press));
                P::Opening
            }
            (phase, Unmute) if phase.closed() => {
                command = Some(VoiceCommand::Unmute);
                P::Opening
            }
            (P::Opening, Event(E::Publishing)) => P::Live,
            (phase, Event(E::Publishing)) if phase.closed() => {
                command = Some(VoiceCommand::Mute);
                phase
            }
            (P::Muted | P::Returned | P::Live | P::MicFailed, Deafen) => {
                command = Some(VoiceCommand::Deafen(true));
                P::Deafening
            }
            (P::Deafening, Event(E::Deafened)) => P::Deafened,
            (P::Deafened, Undeafen) => {
                command = Some(VoiceCommand::Deafen(false));
                P::Restoring
            }
            (P::Restoring, Event(E::Listening)) => P::Muted,
            (P::Opening | P::Live, Mute) => {
                command = Some(VoiceCommand::Mute);
                P::Muting
            }
            (P::Returned | P::MicFailed, Mute) | (P::MicFailed, OtherMicrophone) => P::Muted,
            (P::Interrupted, Mute) => P::Reconnecting,
            (P::Muting | P::Live | P::Opening, Event(E::Muted)) => P::Muted,
            (P::Opening | P::Live | P::Muting, Event(E::InputFailed)) => P::MicFailed,
            (phase, _) => phase,
        };
        *self = Self::In(next, session);
        command
    }

    fn press_timing(&self) -> Timing {
        match self.active().map(|(phase, _)| phase) {
            Some(phase) if phase.closed() => Timing::Now,
            Some(Phase::Opening | Phase::Live | Phase::Muting) => Timing::Later,
            _ => Timing::Never,
        }
    }

    #[cfg(windows)]
    fn microphone(&self) -> Microphone {
        match self.active() {
            // Muting stays live until the worker confirms it.
            Some((phase, _)) if phase.mic_on() => Microphone::Live,
            Some((Phase::Opening, _)) => Microphone::Opening,
            _ => Microphone::Closed,
        }
    }

    fn detach(&mut self) -> Option<T> {
        match std::mem::take(self) {
            Self::In(_, session) => Some(session),
            _ => None,
        }
    }

    pub(super) fn leave(&mut self) {
        self.transition(Action::Leave);
    }
}

impl Panel {
    #[cfg(windows)]
    pub(super) fn accepts_sound(
        &self,
        id: uuid::Uuid,
        event: crate::notification_sound::CallEvent,
    ) -> bool {
        self.active().is_some_and(|(phase, session)| {
            session.id == id
                && phase.connected()
                && !phase.deafened()
                && (!matches!(event, crate::notification_sound::CallEvent::Viewer(_))
                    || session.share.on_air() == OnAir::Live)
        })
    }

    #[cfg(windows)]
    pub(super) fn status(&self) -> Option<CallStatus> {
        let (_, session) = self.active()?;
        Some(CallStatus {
            id: session.id,
            microphone: self.microphone(),
            sharing: session.share.active(),
        })
    }

    /// Apply a tray choice through the same transitions as the call buttons.
    #[cfg(windows)]
    pub(super) fn control(&mut self, action: CallAction) {
        self.act(match action {
            CallAction::Leave => CallAct::Leave,
            CallAction::Mute => CallAct::Mute,
            CallAction::StopShare => CallAct::StopShare,
        });
    }

    /// The group and channel of the call.
    pub(super) fn place(&self) -> Option<(&str, &str)> {
        let (_, session) = self.active()?;
        Some((&session.group, &session.channel))
    }

    pub(super) fn routing(&self) -> Option<(bool, clarity_client::voice::VoiceRouting)> {
        let (phase, session) = self.active()?;
        if !phase.connected() {
            return None;
        }
        match &session.port {
            Port::Live { call, .. } => Some(call.routing()),
            Port::Demo { sent, .. } => Some((
                sent.iter()
                    .rev()
                    .find_map(|command| match command {
                        VoiceCommand::Server(server) => Some(*server),
                        _ => None,
                    })
                    .unwrap_or(false),
                clarity_client::voice::VoiceRouting::Idle,
            )),
        }
    }

    /// This app captures a screen for the call, or is about to.
    pub(super) fn sharing(&self) -> bool {
        self.active().is_some_and(|(_, s)| s.share.active())
    }

    /// The call ends with its channel. Says how a share ended with it.
    pub(super) fn reconcile(&mut self, groups: &[GroupSnapshot]) -> Option<Notice> {
        let (group, channel) = self.place()?;
        if voice_available(groups, group, channel) {
            return None;
        }
        self.hear(VoiceEvent::Ended(VoiceEnd::Removed))
    }

    /// Joins this channel, muted, and leaves any other first. `connect` gets
    /// the call that ends, so its worker makes way for the next one.
    pub(super) fn join(
        &mut self,
        (group, channel): (&str, &str),
        connect: impl FnOnce(Option<VoiceCall>) -> Port,
    ) {
        if self.place() == Some((group, channel)) {
            return;
        }
        let previous = match self.detach().map(|session| session.port) {
            Some(Port::Live { call, .. }) => Some(call),
            _ => None,
        };
        let port = connect(previous);
        let mut talk = talk::Talk::default();
        talk.choose(port.audio().push_to_talk, port.helper());
        self.transition(Action::Join(Session {
            #[cfg(windows)]
            id: uuid::Uuid::new_v4(),
            group: group.to_owned(),
            channel: channel.to_owned(),
            port,
            speakers: Speakers::default(),
            peers: Vec::new(),
            audience: Default::default(),
            activity: Activity::Quiet,
            share: share::Controls::default(),
            talk,
            press: None,
        }));
    }

    /// The call follows the settings while it goes on.
    pub(super) fn use_audio(&mut self, audio: &Audio) {
        let Some(session) = self.session() else {
            return;
        };
        let Some(before) = session.port.use_audio(audio) else {
            return;
        };
        if before.speakers != audio.speakers {
            session.speakers = session.speakers.others_chosen();
        }
        let mut command = None;
        if before.push_to_talk != audio.push_to_talk {
            let by_click = !session.talk.enabled();
            session
                .talk
                .choose(audio.push_to_talk, session.port.helper());
            if by_click {
                // From now on the key opens the microphone, and nothing else.
                command = self.transition(Action::Mute);
            }
        }
        if before.microphone != audio.microphone {
            self.transition(Action::OtherMicrophone);
        }
        self.send(command);
    }

    /// What the call uses, or what one would.
    pub(super) fn audio(&self) -> Audio {
        self.active()
            .map_or_else(Audio::default, |(_, session)| session.port.audio().clone())
    }

    /// What the talk key does now. Off without a call.
    pub(super) fn push_to_talk(&self) -> PushToTalk {
        self.active()
            .map_or_else(PushToTalk::default, |(_, session)| session.talk.state())
    }

    /// The share picker, while it is open. It starts with what the settings
    /// say a picture is good for.
    pub(super) fn sheet(
        &mut self,
        ctx: &egui::Context,
        pal: &Palette,
        usual: CaptureProfile,
        recent: &mut Recent,
    ) {
        if let Some(session) = self.session() {
            let helper = session.port.helper();
            session.share.sheet(ctx, pal, helper, usual, recent);
        }
    }

    /// Applies what the worker and the pickers sent, and the talk key.
    /// Without `keys` a key press counts as released. Says how the share
    /// ended, if nobody here stopped it.
    pub(super) fn drive(
        &mut self,
        ctx: &egui::Context,
        keys: bool,
        _intents: &mut Vec<super::Intent>,
    ) -> Option<Notice> {
        let mut over = None;
        while let Some(session) = self.session() {
            let event = match session.port.next() {
                Ok(event) => event,
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => VoiceEvent::Ended(VoiceEnd::Lost),
            };
            let _audience = session.audience.observe(&event);
            #[cfg(windows)]
            let sound = {
                use crate::notification_sound::CallEvent;
                let change = match &event {
                    VoiceEvent::Roster(next) => call_change(&session.peers, next),
                    VoiceEvent::Audience(_) => _audience.map(CallEvent::Viewer),
                    // Announce an early subscription only when the share becomes live.
                    VoiceEvent::Sharing(clarity_client::voice::ShareStatus::Live(_))
                        if session.share.state() == Share::Starting
                            && session.audience.ids().is_some_and(|ids| !ids.is_empty()) =>
                    {
                        Some(CallEvent::Viewer(crate::audience::AudienceChange::Started))
                    }
                    _ => None,
                };
                change.map(|change| (session.id, change))
            };
            over = self.hear(event).or(over);
            #[cfg(windows)]
            if let Some((id, change)) = sound
                && self.accepts_sound(id, change)
            {
                _intents.push(super::Intent::CallSound(id, change));
            }
        }
        let Self::In(phase, session) = self else {
            return over;
        };
        if !phase.mic_on() {
            session.activity = Activity::Quiet;
        }
        let now = Instant::now();
        let listening = session.listening(*phase);
        let others = session.peers.iter();
        if let Some(left) = others
            .filter_map(|peer| peer.speaking(listening, now))
            .chain(session.activity.remaining(now))
            .min()
        {
            ctx.request_repaint_after(left);
        }
        let share = session.share.drive(ctx, session.port.helper());
        // Whoever presses it too early has to let go first, and is told so.
        let keys = keys && phase.takes_keys();
        if let Some(press) = session.talk.poll(ctx, keys) {
            session.press = Some(press);
        }
        self.send(share);
        self.use_press(keys);
        over
    }

    /// The call sees a screen of this computer.
    fn on_air(&self) -> bool {
        self.active()
            .is_some_and(|(_, session)| session.share.on_air() != OnAir::No)
    }

    /// Something that nobody chose here. Says how the share ended with it.
    fn hear(&mut self, event: VoiceEvent) -> Option<Notice> {
        let how = match event {
            VoiceEvent::ShareNotice(ShareNotice::SourceGone) => Notice::SourceGone,
            _ => Notice::ShareEnded,
        };
        let before = self.on_air();
        self.apply(event);
        (before && !self.on_air()).then_some(how)
    }

    fn apply(&mut self, event: VoiceEvent) {
        let Self::In(phase, session) = self else {
            return;
        };
        match event {
            VoiceEvent::Audience(_) => {} // Observed together with the connection events in drive.
            VoiceEvent::Sharing(status) => session.share.update(status),
            VoiceEvent::ShareNotice(notice) => session.share.notice(notice),
            VoiceEvent::SpeakersGone => session.speakers = Speakers::Gone,
            VoiceEvent::SpeakersBack => {
                if session.speakers.silent() {
                    session.reset_speakers(Instant::now());
                }
                session.speakers = Speakers::Fine;
            }
            VoiceEvent::Roster(peers) => {
                session.peers = mix_roster(&session.peers, peers, |peer| session.port.level(peer));
            }
            VoiceEvent::Speech { peer, at } => {
                let listening = session.listening(*phase);
                if let Some(row) = session.peers.iter_mut().find(|row| {
                    row.member.same_participant(&peer)
                        && row.audible(listening)
                        && peer.microphone == RemoteMic::Open
                }) {
                    row.activity.sample(at);
                }
            }
            VoiceEvent::OwnSpeech { at } if phase.mic_on() => session.activity.sample(at),
            event => {
                if (event == VoiceEvent::Listening && *phase == Phase::Restoring)
                    || (event == VoiceEvent::Connected
                        && matches!(phase, Phase::Reconnecting | Phase::Interrupted))
                {
                    session.reset_speakers(Instant::now());
                }
                if event == VoiceEvent::Publishing && *phase == Phase::Opening {
                    session.activity = Activity::Reset(Instant::now());
                }
                if event == VoiceEvent::Recovering {
                    let by_key = session.talk.enabled();
                    session.interrupted();
                    if by_key {
                        self.transition(Action::Event(VoiceEvent::Muted));
                    }
                }
                let command = self.transition(Action::Event(event));
                self.send(command);
            }
        }
    }

    fn use_press(&mut self, keys: bool) {
        let timing = if keys {
            self.press_timing()
        } else {
            Timing::Never
        };
        if let Some(press) = self
            .session()
            .and_then(|session| timing.take(&mut session.press))
        {
            let command = self.transition(Action::Press(press));
            self.send(command);
        }
    }

    /// Only an accepted microphone slider change updates the saved mix.
    pub(super) fn act(&mut self, act: CallAct) -> Option<(String, u16)> {
        let slider = matches!(act, CallAct::Volume { .. });
        let command = match act {
            CallAct::Leave => {
                self.leave();
                return None;
            }
            CallAct::Unmute => self.transition(Action::Unmute),
            CallAct::Mute => self.transition(Action::Mute),
            CallAct::Deafen => self.transition(Action::Deafen),
            CallAct::Undeafen => self.transition(Action::Undeafen),
            act => match self {
                Self::In(phase, session) => session.act(act, *phase),
                _ => None,
            },
        };
        let saved = match &command {
            Some(VoiceCommand::Volume { peer, level }) if slider => {
                Some((peer.code.clone(), (level * 100.0).round() as u16))
            }
            _ => None,
        };
        self.send(command);
        saved
    }

    /// Mutes a microphone that is open or about to be, for as long as this is called.
    pub(super) fn hush(&mut self) {
        if let Some((Phase::Opening | Phase::Live | Phase::Interrupted, _)) = self.active() {
            self.act(CallAct::Mute);
        }
    }

    /// A call whose worker is gone has ended.
    fn send(&mut self, command: Option<VoiceCommand>) {
        if let Some(command) = command
            && let Some(session) = self.session()
            && !session.port.send(command)
        {
            self.transition(Action::Event(VoiceEvent::Ended(VoiceEnd::Lost)));
        }
    }
}

impl Session {
    fn listening(&self, phase: Phase) -> bool {
        phase.connected() && !phase.deafened() && !self.speakers.silent()
    }

    fn reset_speakers(&mut self, now: Instant) {
        for peer in &mut self.peers {
            peer.activity = Activity::Reset(now);
        }
    }

    /// Everything that belonged to the lost connection goes.
    fn interrupted(&mut self) {
        self.talk.interrupt();
        self.share.interrupted();
        self.activity = Activity::Quiet;
        for peer in &mut self.peers {
            peer.member.screen = RemoteScreen::None;
            peer.display = screens::Display::restore(None, &peer.member.screen);
            peer.volume.restore(self.port.level(&peer.member));
            peer.activity = Activity::Quiet;
        }
    }

    fn act(&mut self, act: CallAct, phase: Phase) -> Option<VoiceCommand> {
        let peers = &mut self.peers;
        match act {
            CallAct::Server(server) => {
                return phase.connected().then_some(VoiceCommand::Server(server));
            }
            CallAct::Volume {
                id,
                percent,
                dragging,
            } => {
                let peer = find(peers, &id)?;
                let level = peer.volume.set(percent, dragging)?;
                if level == 0.0 || matches!(peer.activity, Activity::Reset(_)) {
                    peer.activity = Activity::Reset(Instant::now());
                }
                return Some(peer.level(level));
            }
            CallAct::MutePerson(id) => {
                let peer = find(peers, &id)?;
                let level = peer.volume.toggle();
                peer.activity = Activity::Reset(Instant::now());
                return Some(peer.level(level));
            }
            CallAct::Watch(id) => {
                let watched = |peer: &&Peer| screens::watching(&peer.member.screen);
                if peers.iter().filter(watched).count() >= WATCH_LIMIT {
                    return None;
                }
                return find(peers, &id)?.watch(true);
            }
            CallAct::StopWatching(id) => return find(peers, &id)?.watch(false),
            CallAct::FullScreen(id) => screens::full_screen(peers, &id),
            CallAct::PopOut(id) => find(peers, &id)?.pop_out(),
            CallAct::PictureInPicture(id) => screens::picture_in_picture(peers, &id),
            CallAct::BringBack(id) => find(peers, &id)?.bring_back(),
            CallAct::KeepOnTop(id) => find(peers, &id)?.keep_on_top(),
            CallAct::SaveBandwidth { id, save } => return find(peers, &id)?.save(save),
            CallAct::ScreenVolume {
                id,
                percent,
                dragging,
            } => return find(peers, &id)?.screen_volume(percent, dragging),
            CallAct::MuteScreen(id) => return find(peers, &id)?.mute_screen(),
            CallAct::ShareScreen if phase.stable() => self.share.choose(),
            CallAct::ChangeShare => self.share.choose(),
            CallAct::PauseShare => return self.share.pause(true),
            CallAct::ResumeShare => return self.share.pause(false),
            CallAct::StopShare => return self.share.stop(),
            CallAct::DismissShare => self.share.dismiss(),
            CallAct::DismissSpeakers => self.speakers = self.speakers.read(),
            CallAct::ShareScreen
            | CallAct::AudioSettings
            | CallAct::Unmute
            | CallAct::Mute
            | CallAct::Deafen
            | CallAct::Undeafen
            | CallAct::Leave => {}
        }
        None
    }
}

fn find<'a>(peers: &'a mut [Peer], id: &str) -> Option<&'a mut Peer> {
    peers.iter_mut().find(|peer| peer.member.sid == id)
}

impl Peer {
    fn level(&self, level: f64) -> VoiceCommand {
        VoiceCommand::Volume {
            peer: self.member.clone(),
            level,
        }
    }
}

/// How to reach a voice server, for [`connect`].
pub(super) struct Dial<'a> {
    pub(super) ctx: &'a egui::Context,
    pub(super) runtime: &'a Handle,
    pub(super) line: &'a mut VoiceLine,
    pub(super) config: PresenceConfig,
    pub(super) primary: Option<[u8; 32]>,
    pub(super) audio: &'a Audio,
}

/// Starts the worker for a call in this channel.
pub(super) fn connect(
    dial: Dial,
    (group, channel): (&str, &str),
    previous: Option<VoiceCall>,
) -> Port {
    let wake = dial.ctx.clone();
    let call = VoiceCall::join_on(
        (dial.runtime, dial.line),
        dial.config,
        dial.primary,
        (group.to_owned(), channel.to_owned()),
        routes(dial.audio),
        previous,
        move || wake.request_repaint(),
    );
    Port::Live {
        call,
        audio: dial.audio.clone(),
        runtime: dial.runtime.clone(),
        ctx: dial.ctx.clone(),
    }
}

/// A call without a server, for the demo and tests.
#[cfg(any(test, debug_assertions))]
impl Panel {
    /// What the worker says, in this order, and what follows from it.
    pub(super) fn says(&mut self, ctx: &egui::Context, events: Vec<VoiceEvent>) {
        self.queue(events);
        self.drive(ctx, false, &mut Vec::new());
    }

    /// The same, for the next time that the call is driven.
    pub(super) fn queue(&mut self, events: Vec<VoiceEvent>) {
        if let Some(Session {
            port: Port::Demo { events: queue, .. },
            ..
        }) = self.session()
        {
            queue.extend(events);
        }
    }

    /// Everything that was sent to the worker so far.
    #[cfg(test)]
    pub(super) fn sent(&mut self) -> Vec<VoiceCommand> {
        match self.session().map(|session| &mut session.port) {
            Some(Port::Demo { sent, .. }) => std::mem::take(sent),
            _ => vec![],
        }
    }

    /// Your own screen or its picker, without a real one.
    pub(super) fn pose_share(&mut self, posed: Posed) {
        if let Some(session) = self.session() {
            session.share.pose(posed);
        }
    }
}

pub(super) fn voice_available(groups: &[GroupSnapshot], group: &str, channel: &str) -> bool {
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
        let mut call = Call::In(Phase::Joining, 1);
        call.transition(Event(E::Ended(VoiceEnd::Full)));
        call.transition(Event(E::Connected));
        call.transition(Event(E::Ended(VoiceEnd::Lost)));
        assert!(matches!(call, Call::Ended(VoiceEnd::Full)));
    }

    #[cfg(windows)]
    #[test]
    fn the_tray_reports_an_open_microphone_until_mute_is_confirmed() {
        let mut call = Call::In(Phase::Joining, 1);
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
        let mut call = Call::In(Phase::Muted, 1);
        assert_eq!(call.press_timing(), Timing::Now);
        let (first, press) = clarity_client::voice::voice_press();
        assert!(call.transition(Press(press)).is_some());
        drop(first);
        let (second, press) = clarity_client::voice::voice_press();
        let mut waiting = Some(press);
        for event in [E::Publishing, E::Muted] {
            assert!(call.press_timing().take(&mut waiting).is_none());
            call.transition(Event(event));
        }
        let press = call.press_timing().take(&mut waiting).unwrap();
        assert!(press.is_held());
        assert!(matches!(
            call.transition(Press(press)),
            Some(VoiceCommand::Hold(_))
        ));
        drop(second);
    }

    #[test]
    fn speaking_does_not_wait_for_a_screen_that_starts() {
        let ctx = egui::Context::default();
        let mut call = Panel::default();
        call.join(("friends", "lounge"), |_| Port::demo());
        call.says(&ctx, vec![E::Connected]);
        call.pose_share(Posed::Picking(vec![]));
        let picture = crate::demo_pictures::frame((2, 2), crate::demo_pictures::picture);
        call.pose_share(Posed::Opening(
            crate::share_picker::DEMO_WINDOW,
            Some(picture),
        ));
        call.says(&ctx, vec![]);
        assert!(matches!(call.sent()[..], [VoiceCommand::Share { .. }]));
        let model = call.model(&[]).unwrap();
        assert_eq!(model.share, Share::Starting);
        assert_eq!(model.mic(), Some(CallAct::Unmute));
        let (_held, press) = clarity_client::voice::voice_press();
        call.session().unwrap().press = Some(press);
        call.use_press(true);
        assert!(matches!(call.sent()[..], [VoiceCommand::Hold(_)]));
        assert!(matches!(call, Call::In(Phase::Opening, _)));
    }

    #[test]
    fn deafening_or_reconnecting_drops_a_waiting_press() {
        for call in [
            Call::In(Phase::Joining, 1),
            Call::In(Phase::Reconnecting, 1),
            Call::In(Phase::Interrupted, 1),
            Call::In(Phase::Deafening, 1),
            Call::In(Phase::Deafened, 1),
            Call::In(Phase::Restoring, 1),
        ] {
            let mut waiting = Some(2);
            assert_eq!(call.press_timing().take(&mut waiting), None);
            assert_eq!(waiting, None);
        }
    }

    const EVERY_PHASE: [Phase; 12] = [
        Phase::Joining,
        Phase::Reconnecting,
        Phase::Interrupted,
        Phase::Muted,
        Phase::Returned,
        Phase::Opening,
        Phase::Live,
        Phase::Muting,
        Phase::Deafening,
        Phase::Deafened,
        Phase::Restoring,
        Phase::MicFailed,
    ];

    #[test]
    fn switching_compares_both_group_and_channel_ids() {
        let demo = |previous: Option<VoiceCall>| {
            assert!(previous.is_none(), "a demo has no worker to retire");
            Port::demo()
        };
        let mut call = Panel::default();
        call.join(("friends", "lounge"), demo);
        assert_eq!(call.place(), Some(("friends", "lounge")));
        call.transition(Event(E::Connected));
        call.join(("friends", "lounge"), |_| panic!("already in this call"));
        assert!(matches!(call, Call::In(Phase::Muted, _)));
        for next in [("friends", "study"), ("another", "study")] {
            call.join(next, demo);
            assert_eq!(call.place(), Some(next));
            assert!(matches!(call, Call::In(Phase::Joining, _)));
        }
    }

    #[test]
    fn switching_retires_every_active_phase_before_a_new_muted_join() {
        for phase in EVERY_PHASE {
            let mut call = Call::In(phase, 1);
            assert_eq!(call.detach(), Some(1));
            assert!(matches!(call, Call::Idle));
            call.transition(Join(2));
            assert!(call.transition(Unmute).is_none());
            call.transition(Event(E::Connected));
            assert!(matches!(call, Call::In(Phase::Muted, 2)));
        }
        for mut call in [
            Call::Idle,
            Call::AudioUnavailable,
            Call::Ended(VoiceEnd::Lost),
        ] {
            assert_eq!(call.detach(), None);
            call.transition(Join(3));
            call.transition(Event(E::RestoredDeafened));
            assert!(matches!(call, Call::In(Phase::Deafened, 3)));
            assert!(call.transition(Unmute).is_none());
        }
    }

    #[test]
    fn an_unmute_can_be_cancelled_while_the_microphone_starts() {
        let mut call = Call::In(Phase::Opening, 1);
        assert!(matches!(call.transition(Mute), Some(VoiceCommand::Mute)));
        assert!(matches!(call, Call::In(Phase::Muting, 1)));
        // The microphone may have opened just before the request arrived.
        call.transition(Event(E::Publishing));
        assert!(matches!(call, Call::In(Phase::Muting, 1)));
        call.transition(Event(E::Muted));
        assert!(matches!(call, Call::In(Phase::Muted, 1)));
    }

    #[test]
    fn device_loss_retires_the_session_and_rejoin_is_muted() {
        for phase in EVERY_PHASE {
            let mut call = Call::In(phase, 1);
            call.transition(Event(E::AudioUnavailable));
            assert!(call.session().is_none());
            assert!(call.transition(Unmute).is_none());
            call.transition(Event(E::Connected));
            call.transition(Event(E::Publishing));
            assert!(matches!(call, Call::AudioUnavailable));
            call.transition(Join(2));
            call.transition(Event(E::Connected));
            assert!(matches!(call, Call::In(Phase::Muted, 2)));
        }
        let mut call = Call::<()>::AudioUnavailable;
        call.transition(Leave);
        assert!(matches!(call, Call::Idle));
    }

    #[test]
    fn interrupted_calls_only_resume_muted_and_a_cancelled_retry_cannot_return() {
        use Phase as P;
        for (phase, lost, back) in [
            (P::Muted, P::Reconnecting, P::Muted),
            (P::Returned, P::Interrupted, P::Returned),
            (P::Opening, P::Interrupted, P::Returned),
            (P::Live, P::Interrupted, P::Returned),
            (P::Muting, P::Reconnecting, P::Muted),
            (P::Deafening, P::Reconnecting, P::Muted),
            (P::Deafened, P::Reconnecting, P::Muted),
            (P::Restoring, P::Reconnecting, P::Muted),
            (P::MicFailed, P::Reconnecting, P::Muted),
        ] {
            let mut call = Call::In(phase, 1);
            let is = |call: &Call<i32>| call.active().map(|(phase, _)| phase);
            call.transition(Event(E::Recovering));
            assert!(call.transition(Unmute).is_none());
            call.transition(Event(E::Publishing));
            call.transition(Event(E::Recovering));
            assert_eq!(is(&call), Some(lost), "after {phase:?}");
            assert!(call.transition(Event(E::Connected)).is_none());
            assert_eq!(is(&call), Some(back), "after {phase:?}");
            assert!(!back.mic_on() && back.closed());
        }
        let mut call = Call::In(Phase::Reconnecting, 2);
        call.transition(Event(E::RestoredDeafened));
        assert!(matches!(call, Call::In(Phase::Deafened, 2)));
        call.transition(Event(E::Recovering));
        call.leave();
        call.transition(Event(E::Connected));
        assert!(matches!(call, Call::Idle));
        let mut call = Call::In(Phase::Reconnecting, 3);
        call.transition(Event(E::Ended(VoiceEnd::Lost)));
        assert!(matches!(call, Call::Ended(VoiceEnd::Lost)));
    }

    #[test]
    fn whoever_was_talking_is_told_that_they_came_back_muted_until_they_act() {
        let back = || {
            let mut call = Call::In(Phase::Live, 1);
            call.transition(Event(E::Recovering));
            call.transition(Event(E::Connected));
            assert!(matches!(call, Call::In(Phase::Returned, 1)));
            // What else the worker says does not take it away.
            for event in [E::Connected, E::Listening, E::Muted, E::Publishing] {
                call.transition(Event(event));
                assert!(matches!(call, Call::In(Phase::Returned, 1)));
            }
            call
        };
        let mut call = back();
        assert!(matches!(
            call.transition(Unmute),
            Some(VoiceCommand::Unmute)
        ));
        assert!(matches!(call, Call::In(Phase::Opening, 1)));
        let mut call = back();
        assert!(call.transition(Mute).is_none(), "it is muted already");
        assert!(matches!(call, Call::In(Phase::Muted, 1)));
        let mut call = back();
        assert!(matches!(
            call.transition(Deafen),
            Some(VoiceCommand::Deafen(true))
        ));
        let mut call = back();
        assert!(call.transition(Leave).is_none());
        assert!(matches!(call, Call::Idle));
    }

    #[test]
    fn muting_during_a_lost_connection_leaves_nothing_to_tell() {
        let mut call = Call::In(Phase::Live, 1);
        call.transition(Event(E::Recovering));
        assert!(call.transition(Mute).is_none(), "there is no worker for it");
        assert!(matches!(call, Call::In(Phase::Reconnecting, 1)));
        call.transition(Event(E::Connected));
        assert!(matches!(call, Call::In(Phase::Muted, 1)));
    }

    #[test]
    fn a_microphone_that_opens_uninvited_is_closed_again() {
        for phase in EVERY_PHASE {
            let mut call = Call::In(phase, 1);
            let closes = call.transition(Event(E::Publishing));
            assert_eq!(
                matches!(closes, Some(VoiceCommand::Mute)),
                matches!(phase, Phase::Muted | Phase::Returned | Phase::MicFailed)
            );
            let expected = match phase {
                Phase::Opening => Phase::Live,
                other => other,
            };
            assert_eq!(call.active(), Some((expected, &1)));
        }
        let (ctx, mut call) = talking();
        call.act(CallAct::Mute);
        call.says(&ctx, vec![E::Muted]);
        call.sent();
        call.says(&ctx, vec![E::Publishing]);
        assert!(matches!(call.sent()[..], [VoiceCommand::Mute]));
        assert_eq!(phase(&call), Phase::Muted);
    }

    #[test]
    fn another_microphone_takes_only_the_failure_of_the_last_one_away() {
        for phase in EVERY_PHASE {
            let mut call = Call::In(phase, 1);
            assert!(call.transition(OtherMicrophone).is_none());
            let expected = match phase {
                Phase::MicFailed => Phase::Muted,
                other => other,
            };
            assert_eq!(call.active(), Some((expected, &1)));
        }
    }

    #[test]
    fn silent_speakers_are_worth_saying_until_that_was_read_and_again_for_others() {
        use Speakers::*;
        for (state, read, others) in [
            (Fine, Fine, Fine),
            (Gone, Known, Gone),
            (Known, Known, Gone),
        ] {
            assert_eq!(state.read(), read);
            assert_eq!(state.others_chosen(), others);
            assert_eq!(state.silent(), state != Fine);
        }
    }

    #[test]
    fn devices_chosen_during_a_call_make_what_was_said_about_the_last_ones_old() {
        let (ctx, mut call) = talking();
        let now = |call: &Panel| {
            let (phase, session) = call.active().unwrap();
            (phase, session.speakers)
        };
        call.says(&ctx, vec![E::InputFailed, E::SpeakersGone]);
        assert_eq!(now(&call), (Phase::MicFailed, Speakers::Gone));
        call.act(CallAct::DismissSpeakers);
        assert_eq!(now(&call), (Phase::MicFailed, Speakers::Known));
        let headset = || {
            Some(clarity_identity::SoundDevice {
                id: "headset".into(),
                name: "Headset".into(),
            })
        };
        let mut audio = Audio {
            noise_suppression: false,
            ..Audio::default()
        };
        call.use_audio(&audio);
        assert_eq!(now(&call), (Phase::MicFailed, Speakers::Known));
        audio.microphone = headset();
        call.use_audio(&audio);
        assert_eq!(now(&call), (Phase::Muted, Speakers::Known));
        audio.speakers = headset();
        call.use_audio(&audio);
        assert_eq!(now(&call), (Phase::Muted, Speakers::Gone));
        // The same ones again change nothing.
        call.act(CallAct::DismissSpeakers);
        call.use_audio(&audio);
        assert_eq!(now(&call), (Phase::Muted, Speakers::Known));
        call.says(&ctx, vec![E::SpeakersBack]);
        assert_eq!(now(&call), (Phase::Muted, Speakers::Fine));
        assert!(call.sent().is_empty(), "and nothing opens a microphone");
    }

    #[test]
    fn a_dismissed_microphone_failure_is_an_ordinary_mute() {
        let mut call = Call::In(Phase::MicFailed, 1);
        assert!(call.transition(Mute).is_none());
        assert!(matches!(call, Call::In(Phase::Muted, 1)));
    }

    /// In a call, connected and talking.
    fn talking() -> (egui::Context, Panel) {
        let ctx = egui::Context::default();
        let mut call = Panel::default();
        call.join(("friends", "lounge"), |_| Port::demo());
        call.says(&ctx, vec![E::Connected]);
        call.act(CallAct::Unmute);
        call.says(&ctx, vec![E::Publishing]);
        assert_eq!(call.sent().len(), 1);
        (ctx, call)
    }

    fn phase(call: &Panel) -> Phase {
        call.active().expect("in a call").0
    }

    /// The call sorts people its own way, and another one after a reconnection.
    #[test]
    fn people_have_the_order_of_the_group_whoever_reports_them_first() {
        let (ctx, mut call) = talking();
        let mut group = super::super::channel_notifications::tests::group();
        group.id = "friends".into();
        let member = group.members[0].clone();
        group.members = ["mara", "dan", "priya"]
            .map(|code| clarity_protocol::GroupMember {
                code: code.into(),
                ..member.clone()
            })
            .into();
        let peer = |code: &str| VoicePeer {
            screen: RemoteScreen::None,
            sid: code.into(),
            code: code.into(),
            microphone: RemoteMic::Open,
        };
        for reported in [
            ["new", "priya", "mara", "dan"],
            ["dan", "mara", "new", "priya"],
        ] {
            call.says(&ctx, vec![E::Roster(reported.map(peer).into())]);
            let model = call.model(&[group.clone()]).expect("in a call");
            let codes: Vec<_> = model.people.iter().map(|who| who.code.as_str()).collect();
            assert_eq!(codes, ["mara", "dan", "priya", "new"]);
        }
    }

    fn talk(push_to_talk: TalkKey) -> Audio {
        Audio {
            push_to_talk,
            ..Audio::default()
        }
    }

    #[test]
    fn push_to_talk_can_be_switched_on_while_talking_and_mutes_by_itself() {
        let (ctx, mut call) = talking();
        call.use_audio(&talk(TalkKey::InApp));
        assert!(matches!(call.sent()[..], [VoiceCommand::Mute]));
        assert_eq!(phase(&call), Phase::Muting);
        call.says(&ctx, vec![E::Muted]);
        assert_eq!(phase(&call), Phase::Muted);
        assert!(call.push_to_talk() == PushToTalk::InApp { stuck: false });
        // Neither another place where the key works nor switching it off
        // opens or closes anything.
        for choice in [TalkKey::Anywhere, TalkKey::Off] {
            call.use_audio(&talk(choice));
            assert!(call.sent().is_empty());
            assert_eq!(phase(&call), Phase::Muted);
        }
        assert!(call.push_to_talk() == PushToTalk::Off);
    }

    #[test]
    fn a_call_joined_with_push_to_talk_starts_muted_and_opens_with_the_key() {
        let ctx = egui::Context::default();
        let mut call = Panel::default();
        call.join(("friends", "lounge"), |_| {
            let mut port = Port::demo();
            port.use_audio(&talk(TalkKey::InApp));
            port
        });
        let frame = |call: &mut Panel, down: Option<bool>| {
            let mut input = egui::RawInput::default();
            input.events.extend(down.map(|pressed| egui::Event::Key {
                key: egui::Key::F8,
                physical_key: None,
                pressed,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            }));
            let mut output = ctx.run_ui(input, |ui| {
                call.drive(ui.ctx(), true, &mut Vec::new());
            });
            output.textures_delta.clear();
            call.sent()
        };
        // Held before anybody can hear it, so the user has to let go first.
        assert!(frame(&mut call, Some(true)).is_empty());
        assert_eq!(phase(&call), Phase::Joining);
        call.says(&ctx, vec![E::Connected]);
        assert_eq!(phase(&call), Phase::Muted);
        assert!(frame(&mut call, None).is_empty());
        assert!(call.push_to_talk() == PushToTalk::InApp { stuck: true });
        assert!(frame(&mut call, Some(false)).is_empty());
        assert!(call.push_to_talk() == PushToTalk::InApp { stuck: false });
        let sent = frame(&mut call, Some(true));
        assert!(matches!(sent[..], [VoiceCommand::Hold(_)]));
        assert_eq!(phase(&call), Phase::Opening);
    }

    #[test]
    fn a_key_pressed_while_nobody_can_hear_it_has_to_come_up_first() {
        for (phase, takes) in [
            (Phase::Joining, false),
            (Phase::Reconnecting, false),
            (Phase::Interrupted, false),
            (Phase::Deafening, false),
            (Phase::Deafened, false),
            (Phase::Restoring, false),
            (Phase::Muted, true),
            (Phase::Returned, true),
            (Phase::Opening, true),
            (Phase::Live, true),
            (Phase::Muting, true),
            (Phase::MicFailed, true),
        ] {
            assert_eq!(phase.takes_keys(), takes, "{phase:?}");
        }
    }

    #[test]
    fn a_share_that_nobody_stopped_is_told_once_with_how_it_ended() {
        use ShareNotice::{NotChanged, SourceGone};
        use clarity_client::{VideoCodecId, voice::ShareStatus};
        let sharing = || {
            let (ctx, mut call) = talking();
            call.pose_share(super::super::demo::shared());
            (ctx, call)
        };
        let paused = || E::Sharing(ShareStatus::Paused(VideoCodecId::Av1));
        for (events, how) in [
            (vec![E::ShareNotice(SourceGone)], Some(Notice::SourceGone)),
            (
                vec![paused(), E::ShareNotice(SourceGone)],
                Some(Notice::SourceGone),
            ),
            (vec![E::Recovering], Some(Notice::ShareEnded)),
            (
                vec![E::Recovering, E::Ended(VoiceEnd::Lost)],
                Some(Notice::ShareEnded),
            ),
            (vec![E::AudioUnavailable], Some(Notice::ShareEnded)),
            (
                vec![E::Sharing(ShareStatus::Failed)],
                Some(Notice::ShareEnded),
            ),
            (vec![E::ShareNotice(NotChanged), paused(), E::Muted], None),
        ] {
            let (ctx, mut call) = sharing();
            call.queue(events);
            assert_eq!(call.drive(&ctx, false, &mut Vec::new()), how);
            assert_eq!(call.drive(&ctx, false, &mut Vec::new()), None, "once");
        }

        // Behind the picker, and with the channel.
        let (ctx, mut call) = sharing();
        call.pose_share(Posed::Empty);
        call.queue(vec![E::ShareNotice(SourceGone)]);
        assert_eq!(
            call.drive(&ctx, false, &mut Vec::new()),
            Some(Notice::SourceGone)
        );
        let (_, mut call) = sharing();
        assert_eq!(call.reconcile(&[]), Some(Notice::ShareEnded));
        assert_eq!(call.reconcile(&[]), None);

        // Whoever ends it here knows that, and others saw nothing.
        for act in [CallAct::StopShare, CallAct::Leave] {
            let (ctx, mut call) = sharing();
            call.act(act);
            call.queue(vec![E::Sharing(ShareStatus::Idle), E::Recovering]);
            assert_eq!(call.drive(&ctx, false, &mut Vec::new()), None);
        }
        let (ctx, mut call) = talking();
        call.queue(vec![E::ShareNotice(SourceGone), E::Recovering]);
        assert_eq!(call.drive(&ctx, false, &mut Vec::new()), None);
    }

    #[test]
    fn a_key_that_was_held_when_the_connection_was_lost_leaves_nothing_to_tell() {
        let (ctx, mut call) = talking();
        call.says(&ctx, vec![E::Recovering]);
        assert_eq!(phase(&call), Phase::Interrupted);
        let (ctx, mut call) = talking();
        call.session().unwrap().talk.choose(TalkKey::InApp, None);
        call.says(&ctx, vec![E::Recovering]);
        assert_eq!(phase(&call), Phase::Reconnecting);
        call.says(&ctx, vec![E::Connected]);
        assert_eq!(phase(&call), Phase::Muted);
    }

    #[test]
    fn a_hold_requires_a_live_key_and_an_available_microphone() {
        use clarity_client::voice::voice_press;
        let mut call = Call::In(Phase::Muted, 1);
        let (release, press) = voice_press();
        drop(release);
        assert!(call.transition(Press(press)).is_none());
        assert!(matches!(call, Call::In(Phase::Muted, 1)));
        let (release, press) = voice_press();
        assert!(matches!(
            call.transition(Press(press)),
            Some(VoiceCommand::Hold(_))
        ));
        assert!(matches!(call, Call::In(Phase::Opening, 1)));
        drop(release);
        call.transition(Event(E::Muted));
        call.transition(Event(E::Publishing));
        assert!(matches!(call, Call::In(Phase::Muted, 1)));
        let (_release, press) = voice_press();
        call.transition(Deafen);
        assert!(call.transition(Press(press)).is_none());
        assert!(matches!(call, Call::In(Phase::Deafening, 1)));
    }

    #[test]
    fn deafen_suppresses_microphone_actions_and_restores_listen_only() {
        for mut call in [
            Call::In(Phase::Live, 1),
            Call::In(Phase::Muted, 1),
            Call::In(Phase::MicFailed, 1),
        ] {
            assert!(matches!(
                call.transition(Deafen),
                Some(VoiceCommand::Deafen(true))
            ));
            call.transition(Event(E::Muted));
            assert!(matches!(call, Call::In(Phase::Deafening, 1)));
            assert!(call.transition(Undeafen).is_none());
            call.transition(Event(E::Deafened));
            assert!(matches!(call, Call::In(Phase::Deafened, 1)));
            assert!(call.transition(Unmute).is_none());
            assert!(matches!(
                call.transition(Undeafen),
                Some(VoiceCommand::Deafen(false))
            ));
            assert!(matches!(call, Call::In(Phase::Restoring, 1)));
            assert!(call.transition(Event(E::Listening)).is_none());
            assert!(matches!(call, Call::In(Phase::Muted, 1)));
        }
    }

    #[test]
    fn activity_expires_from_sample_time_and_old_reports_cannot_shorten_it() {
        let now = Instant::now();
        let mut activity = Activity::Quiet;
        assert_eq!(activity.remaining(now), None);
        activity.sample(now);
        activity.sample(now + Duration::from_millis(80));
        activity.sample(now);
        assert_eq!(
            activity.remaining(now + Duration::from_millis(200)),
            Some(Duration::from_millis(80))
        );
        assert_eq!(activity.remaining(now + Duration::from_millis(280)), None);
        let resumed = now + Duration::from_millis(300);
        activity = Activity::Reset(resumed);
        activity.sample(resumed - Duration::from_millis(1));
        assert_eq!(activity.remaining(resumed), None);
        activity.sample(resumed);
        assert_eq!(
            activity.remaining(resumed),
            Some(Duration::from_millis(200))
        );
    }

    #[test]
    fn the_green_ring_follows_only_current_audible_voices_and_never_returns_on_unmute() {
        let (ctx, mut call) = talking();
        let peer = |sid: &str| VoicePeer {
            sid: sid.into(),
            code: sid.into(),
            microphone: RemoteMic::Open,
            screen: RemoteScreen::None,
        };
        let speak = |sid, at| E::Speech {
            peer: peer(sid),
            at,
        };
        let mics = |call: &Panel| {
            let model = call.model(&[]).unwrap();
            [model.people[0].mic, model.people[1].mic]
        };
        let old = Instant::now();
        let quiet = [Mic::On, Mic::On];
        let first = [Mic::Speaking, Mic::On];
        let second = [Mic::On, Mic::Speaking];
        call.says(
            &ctx,
            vec![E::Roster(vec![peer("a"), peer("b")]), speak("a", old)],
        );
        assert_eq!(mics(&call), first);
        call.act(CallAct::MutePerson("a".into()));
        call.says(&ctx, vec![speak("a", old), speak("b", old)]);
        assert_eq!(mics(&call), second);
        call.act(CallAct::MutePerson("a".into()));
        call.says(&ctx, vec![speak("a", old)]);
        assert_eq!(mics(&call), second);
        call.act(CallAct::Deafen);
        call.says(&ctx, vec![E::Deafened, speak("b", Instant::now())]);
        assert_eq!(mics(&call), quiet);
        call.act(CallAct::Undeafen);
        call.says(&ctx, vec![E::Listening, speak("b", old)]);
        assert_eq!(mics(&call), quiet);
        call.says(&ctx, vec![speak("a", Instant::now())]);
        assert_eq!(mics(&call), first);
        let set = |percent, dragging| CallAct::Volume {
            id: "a".into(),
            percent,
            dragging,
        };
        call.act(set(0, true));
        assert_eq!(mics(&call), first, "still audible during the preview");
        call.act(set(0, false));
        assert_eq!(mics(&call), quiet);
        let silenced = Instant::now();
        call.says(&ctx, vec![speak("a", Instant::now())]);
        call.act(set(80, false));
        call.says(&ctx, vec![speak("a", silenced)]);
        assert_eq!(mics(&call), quiet);
        call.says(&ctx, vec![speak("a", Instant::now()), E::SpeakersGone]);
        assert_eq!(mics(&call), quiet);
        call.act(CallAct::DismissSpeakers);
        call.says(&ctx, vec![speak("a", Instant::now()), E::SpeakersBack]);
        assert_eq!(mics(&call), quiet);
        call.says(&ctx, vec![speak("b", Instant::now())]);
        assert_eq!(mics(&call), second);
        call.says(
            &ctx,
            vec![
                E::Recovering,
                speak("b", Instant::now()),
                E::Connected,
                speak("b", old),
            ],
        );
        assert_eq!(mics(&call), quiet);
    }

    #[test]
    fn you_speak_only_while_your_microphone_is_on() {
        let ctx = egui::Context::default();
        let mut call = Panel::default();
        call.join(("g", "c"), |_| Port::demo());
        let yours = |call: &Panel| call.model(&[]).unwrap().your_mic();
        let speech = || E::OwnSpeech {
            at: Instant::now() + Duration::from_secs(60),
        };
        call.says(&ctx, vec![E::Connected, speech()]);
        assert_eq!(yours(&call), Mic::Muted);
        call.act(CallAct::Unmute);
        call.says(&ctx, vec![E::Publishing]);
        assert_eq!(yours(&call), Mic::On, "nobody heard what was said before");
        call.says(&ctx, vec![speech()]);
        assert_eq!(yours(&call), Mic::Speaking);
        call.act(CallAct::Mute);
        call.says(&ctx, vec![E::Muted]);
        assert_eq!(yours(&call), Mic::Muted);
        let muted = Instant::now();
        call.act(CallAct::Unmute);
        call.says(&ctx, vec![E::Publishing, E::OwnSpeech { at: muted }]);
        assert_eq!(yours(&call), Mic::On, "it was said before the mute");
        call.says(&ctx, vec![speech(), E::Recovering, E::Connected]);
        call.act(CallAct::Unmute);
        call.says(&ctx, vec![E::Publishing]);
        assert_eq!(yours(&call), Mic::On, "it was said before the interruption");
        let past = Instant::now().checked_sub(Duration::from_secs(1)).unwrap();
        call.says(&ctx, vec![E::OwnSpeech { at: past }]);
        assert_eq!(yours(&call), Mic::On, "it is over");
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
        assert_eq!(rows[0].mic(true, now), Mic::Speaking);
        assert_eq!(rows[0].mic(false, now), Mic::On);
        peer.microphone = RemoteMic::Silent;
        rows = roster(&rows, vec![peer.clone()]);
        assert_eq!(rows[0].mic(true, now), Mic::Muted);
        assert_eq!(rows[0].volume, Volume::Playing(45));
        peer.microphone = RemoteMic::Open;
        rows = roster(&rows, vec![peer]);
        rows[0].activity.sample(now);
        assert_eq!(rows[0].mic(true, now), Mic::On);
        assert_eq!(rows[0].volume, Volume::Playing(45));
    }

    #[cfg(windows)]
    #[test]
    fn call_notification_sounds_follow_live_changes_only() {
        use crate::{audience::AudienceChange::*, notification_sound::CallEvent::*};
        let ctx = egui::Context::default();
        let mut call = Panel::default();
        call.join(("friends", "lounge"), |_| Port::demo());
        let id = call.status().unwrap().id;
        let peer = |who: &str, screen| VoicePeer {
            screen,
            sid: who.into(),
            code: who.into(),
            microphone: RemoteMic::Open,
        };
        let member = |who| E::Roster(vec![peer(who, RemoteScreen::None)]);
        let shares = |paused| {
            E::Roster(vec![peer(
                "b",
                RemoteScreen::Available {
                    sid: "screen".into(),
                    paused,
                    audio: None,
                },
            )])
        };
        let watch = |viewers| {
            E::Audience(clarity_client::voice::ScreenAudience {
                video: "mine".into(),
                viewers,
            })
        };
        let drive = |call: &mut Panel, events, expected| {
            let mut intents = Vec::new();
            call.queue(events);
            call.drive(&ctx, false, &mut intents);
            let changes: Vec<_> = intents
                .into_iter()
                .map(|intent| {
                    let super::super::Intent::CallSound(active, change) = intent else {
                        panic!()
                    };
                    assert_eq!(active, id);
                    change
                })
                .collect();
            assert_eq!(changes, expected);
        };
        drive(
            &mut call,
            vec![member("a"), E::Connected, member("a")],
            vec![],
        );
        drive(&mut call, vec![member("b")], vec![Joined]);
        drive(
            &mut call,
            vec![shares(false), shares(true), shares(false)],
            vec![Sharing],
        );
        // A subscription update may arrive before the UI shows the live share.
        let Posed::Live(label, _, picture) = super::super::demo::shared() else {
            unreachable!()
        };
        call.pose_share(Posed::Picking(vec![]));
        call.pose_share(Posed::Opening(label, Some(picture)));
        drive(&mut call, vec![], vec![]);
        assert!(!call.accepts_sound(id, Viewer(Started)));
        let live = || {
            E::Sharing(clarity_client::voice::ShareStatus::Live(
                clarity_client::VideoCodecId::Vp8,
            ))
        };
        // A stale answer cannot announce the new share ahead of Starting.
        drive(&mut call, vec![watch(vec!["a".into()]), live()], vec![]);
        drive(
            &mut call,
            vec![
                E::Sharing(clarity_client::voice::ShareStatus::Starting),
                watch(vec!["a".into()]),
            ],
            vec![],
        );
        drive(&mut call, vec![live(), live()], vec![Viewer(Started)]);
        assert!(call.accepts_sound(id, Viewer(Started)));
        assert!(!call.accepts_sound(uuid::Uuid::new_v4(), Viewer(Started)));
        drive(&mut call, vec![watch(vec![])], vec![Viewer(Stopped)]);
        drive(
            &mut call,
            vec![
                watch(vec![]),
                watch(vec!["b".into()]),
                watch(vec!["b".into()]),
            ],
            vec![Viewer(Started)],
        );
        drive(
            &mut call,
            vec![watch(vec![]), E::Roster(vec![])],
            vec![Viewer(Stopped), Left],
        );
        drive(
            &mut call,
            vec![E::Recovering, member("c"), E::Connected, member("c")],
            vec![],
        );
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
        assert!(matches!(call, Call::In(Phase::Muted, 1)));
        call.transition(Event(E::Publishing));
        assert!(matches!(call, Call::In(Phase::Muted, 1)));
        assert!(matches!(
            call.transition(Unmute),
            Some(VoiceCommand::Unmute)
        ));
        assert!(matches!(call, Call::In(Phase::Opening, 1)));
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
        assert!(matches!(call, Call::In(Phase::Live, 1)));
        assert!(matches!(call.transition(Mute), Some(VoiceCommand::Mute)));
        assert!(matches!(call, Call::In(Phase::Muting, 1)));
        assert!(call.transition(Unmute).is_none());
        call.transition(Event(E::Muted));
        assert!(matches!(call, Call::In(Phase::Muted, 1)));
    }

    #[test]
    fn device_failure_requires_explicit_retry_and_forced_mute_stops_live_indication() {
        for mut call in [
            Call::In(Phase::Opening, 1),
            Call::In(Phase::Live, 1),
            Call::In(Phase::Muting, 1),
        ] {
            call.transition(Event(E::InputFailed));
            assert!(matches!(call, Call::In(Phase::MicFailed, 1)));
            assert!(matches!(
                call.transition(Unmute),
                Some(VoiceCommand::Unmute)
            ));
            assert!(matches!(call, Call::In(Phase::Opening, 1)));
        }
        for mut call in [Call::In(Phase::Opening, 1), Call::In(Phase::Live, 1)] {
            call.transition(Event(E::Muted));
            assert!(matches!(call, Call::In(Phase::Muted, 1)));
        }
    }

    #[test]
    fn leaving_or_losing_voice_retires_the_event_stream_before_rejoin() {
        for action in [Leave, Event(E::Ended(VoiceEnd::Lost))] {
            let (tx, rx) = tokio::sync::oneshot::channel::<()>();
            let mut call = Call::In(Phase::Joining, rx);
            call.transition(action);
            assert!(tx.is_closed());
            assert!(call.can_join());
            call.transition(Join(tokio::sync::oneshot::channel().1));
            assert!(matches!(call, Call::In(Phase::Joining, _)));
            call.leave();
            assert!(matches!(call, Call::Idle));
        }
    }
}
