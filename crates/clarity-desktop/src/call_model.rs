//! The call as pages draw it, and what they can ask of it. A real voice
//! connection fills it, or the demo does. Drawing cannot tell which.
use super::{OnAir, Panel, Peer, Phase, Share, Speakers, screens, talk::PushToTalk};
use crate::{icons::Icon, placement::Placement, volume::Volume};
use clarity_client::voice::{ScreenStats, WATCH_LIMIT};
use clarity_protocol::GroupSnapshot;
use std::time::Instant;

/// The call the user is in. Take a new one every frame, it is cheap.
#[derive(Clone)]
pub struct CallModel {
    pub group: String,
    pub channel: String,
    pub group_name: String,
    pub channel_name: String,
    pub phase: Phase,
    /// The others heard you speak a moment ago.
    pub speaking: bool,
    /// Everyone else, in the order of the group as in the sidebar. It holds
    /// while people speak, mute and share.
    pub people: Vec<Caller>,
    /// Your own screen, as you handle it.
    pub share: Share,
    /// And as the others see it.
    pub on_air: OnAir,
    /// Participant IDs watching our screen. None until the server reports.
    pub audience: Option<Vec<String>>,
    /// What it shows or is about to, such as "Display 1". None when the
    /// picker of the desktop chose it, which does not say.
    pub source: Option<String>,
    /// The app whose sound goes along, while it plays.
    pub sound: Option<String>,
    /// How it looks to the others, or will at first. None until the first
    /// picture arrives.
    pub preview: Option<egui::TextureHandle>,
    /// Something else could not take over, so this is still on.
    pub kept: bool,
    pub talk: PushToTalk,
    /// Whether you can hear the call.
    pub speakers: Speakers,
}

/// Somebody else in the call.
#[derive(Clone)]
pub struct Caller {
    /// This stay in the call. Somebody who comes back has a new one.
    pub id: String,
    /// The friend code. Ask `Names` what to call them.
    pub code: String,
    pub mic: Mic,
    /// How loud this person is for you alone.
    pub volume: Volume,
    pub screen: Screen,
}

/// What somebody's microphone does. Never Speaking while you are deafened or
/// have muted them, because you do not hear it. You are Speaking when the
/// others can hear it, which tells you that your microphone works.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mic {
    /// Hears nobody, and nobody hears them. Only known about yourself.
    Deafened,
    Muted,
    On,
    Speaking,
}

impl Mic {
    pub fn label(self) -> &'static str {
        match self {
            Self::Deafened => "Deafened",
            Self::Muted => "Muted",
            Self::On => "Mic on",
            Self::Speaking => "Speaking",
        }
    }

    /// The mark beside a name. A microphone that is on needs none.
    pub fn icon(self) -> Option<Icon> {
        match self {
            Self::Deafened => Some(Icon::HeadphonesOff),
            Self::Muted => Some(Icon::MicOff),
            Self::On | Self::Speaking => None,
        }
    }
}

/// A screen somebody else shares. Nobody watches one without asking for it.
#[derive(Clone)]
pub enum Screen {
    None,
    Offered { paused: bool },
    Watched(Watched),
}

impl Screen {
    /// Whether you watch it or not.
    pub fn on_air(&self) -> OnAir {
        match self {
            Self::None => OnAir::No,
            Self::Offered { paused: true } | Self::Watched(Watched { paused: true, .. }) => {
                OnAir::Paused
            }
            Self::Offered { .. } | Self::Watched(_) => OnAir::Live,
        }
    }
}

#[derive(Clone)]
pub struct Watched {
    /// Changes when the picture or its sound comes from somewhere new. Give
    /// it to sliders as their id, so a drag cannot carry over.
    pub stream: egui::Id,
    pub chosen: Instant,
    pub paused: bool,
    pub placement: Placement,
    /// None until the first picture arrives, and while paused.
    pub picture: Option<egui::TextureHandle>,
    /// How wide the picture is for its height, also while there is none.
    pub ratio: f32,
    /// None when the screen has no sound.
    pub sound: Option<Volume>,
    /// The user asked for a smaller picture.
    pub saving: bool,
    /// Why it is smaller than asked for, in one phrase.
    pub reduced: Option<&'static str>,
    /// The picture got stuck and is being asked for again.
    pub restarting: bool,
    pub stats: Option<ScreenStats>,
}

/// What a page can ask of the call. `id` is [`Caller::id`]. Anything that no
/// longer applies does nothing.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CallAct {
    Server(bool),
    Unmute,
    Mute,
    Deafen,
    Undeafen,
    Leave,
    /// 0 to 200 percent. It is sent when the drag ends.
    Volume {
        id: String,
        percent: u16,
        dragging: bool,
    },
    /// Mute somebody for you alone, or undo it.
    MutePerson(String),
    Watch(String),
    StopWatching(String),
    /// Let a watched screen fill the display, or end that.
    FullScreen(String),
    /// Move a watched screen to a window of its own.
    PopOut(String),
    /// Open a compact, initially pinned window for just this person.
    PictureInPicture(String),
    /// And back to the stage.
    BringBack(String),
    /// Keep that window above all others, or stop doing so.
    KeepOnTop(String),
    /// Ask for a smaller picture, or the best one.
    SaveBandwidth {
        id: String,
        save: bool,
    },
    /// 0 to 100 percent.
    ScreenVolume {
        id: String,
        percent: u16,
        dragging: bool,
    },
    MuteScreen(String),
    /// Opens the picker, see `Groups::layers`.
    ShareScreen,
    PauseShare,
    ResumeShare,
    /// Opens the picker for something else. What is shared stays on.
    ChangeShare,
    StopShare,
    /// The user has read how the last try to share ended.
    DismissShare,
    /// The user has read that the speakers don't work.
    DismissSpeakers,
    /// Opens the settings for microphone and speakers.
    AudioSettings,
}

impl CallModel {
    /// Everyone here, with you.
    pub fn count(&self) -> usize {
        self.people.len() + 1
    }

    /// Your own microphone, told like the ones of the others.
    pub fn your_mic(&self) -> Mic {
        match self.phase {
            phase if phase.deafened() => Mic::Deafened,
            phase if phase.mic_on() && self.speaking => Mic::Speaking,
            phase if phase.mic_on() => Mic::On,
            _ => Mic::Muted,
        }
    }

    /// What the microphone button does now. None while something else
    /// decides: push to talk, a deafened call, or an answer on its way.
    pub fn mic(&self) -> Option<CallAct> {
        if self.talk != PushToTalk::Off {
            return None;
        }
        match self.phase {
            Phase::Muted | Phase::Returned | Phase::MicFailed => Some(CallAct::Unmute),
            // While it opens, this takes the click back.
            Phase::Opening | Phase::Live => Some(CallAct::Mute),
            _ => None,
        }
    }

    /// What the deafen button does now.
    pub fn deafen(&self) -> Option<CallAct> {
        match self.phase {
            Phase::Muted | Phase::Returned | Phase::Live | Phase::MicFailed => {
                Some(CallAct::Deafen)
            }
            Phase::Deafened => Some(CallAct::Undeafen),
            _ => None,
        }
    }

    /// The picker can open.
    pub fn may_share(&self) -> bool {
        self.phase.stable() && self.share.may_start()
    }

    /// There is room to watch one more screen.
    pub fn may_watch(&self) -> bool {
        self.watched().count() < WATCH_LIMIT
    }

    /// The watched screens, with who shares them, in the order they were
    /// chosen. So one more moves none.
    pub fn watched(&self) -> impl Iterator<Item = (&Caller, &Watched)> {
        let people = self.people.iter();
        let mut watched: Vec<_> = people
            .filter_map(|who| match &who.screen {
                Screen::Watched(screen) => Some((who, screen)),
                _ => None,
            })
            .collect();
        watched.sort_by_key(|(_, screen)| screen.chosen);
        watched.into_iter()
    }

    /// The one that fills the display.
    pub fn alone(&self) -> Option<(&Caller, &Watched)> {
        self.watched()
            .find(|(_, screen)| screen.placement == Placement::Full)
    }
}

impl Panel {
    pub(in crate::groups) fn model(&self, roster: &[GroupSnapshot]) -> Option<CallModel> {
        let (phase, session) = self.active()?;
        let group = roster.iter().find(|g| g.id == session.group);
        let channel = group.and_then(|g| g.channels.iter().find(|c| c.id == session.channel));
        let now = Instant::now();
        let people = session.peers.iter();
        let mut people: Vec<_> = people
            .map(|peer| peer.model(session.listening(phase), now))
            .collect();
        let members = group.map_or(&[][..], |g| &g.members);
        // Somebody the list does not know yet comes last.
        people.sort_by_key(|who| {
            let place = members.iter().position(|member| member.code == who.code);
            place.unwrap_or(usize::MAX)
        });
        Some(CallModel {
            group: session.group.clone(),
            channel: session.channel.clone(),
            group_name: group.map_or_else(String::new, |g| g.name.clone()),
            channel_name: channel.map_or_else(String::new, |c| c.name.clone()),
            phase,
            speaking: session.activity.remaining(now).is_some(),
            people,
            share: session.share.state(),
            on_air: session.share.on_air(),
            audience: session.audience.ids().map(<[String]>::to_vec),
            source: session.share.source().map(str::to_owned),
            sound: session.share.sound(),
            preview: session.share.picture().cloned(),
            kept: session.share.kept(),
            talk: session.talk.state(),
            speakers: session.speakers,
        })
    }
}

impl Peer {
    pub(super) fn model(&self, listening: bool, now: Instant) -> Caller {
        Caller {
            id: self.member.sid.clone(),
            code: self.member.code.clone(),
            mic: self.mic(listening, now),
            volume: self.volume,
            screen: screens::model(&self.display, &self.member.screen),
        }
    }
}

/// Calls for the tests of what draws them.
#[cfg(test)]
pub(super) mod testing {
    use super::*;

    /// The Lounge with these people. You are muted.
    pub fn call(people: Vec<Caller>) -> CallModel {
        CallModel {
            group: "crew".into(),
            channel: "lounge".into(),
            group_name: "Weekend crew".into(),
            channel_name: "Lounge".into(),
            phase: Phase::Muted,
            speaking: false,
            speakers: Speakers::Fine,
            people,
            share: Share::Off,
            on_air: OnAir::No,
            audience: None,
            source: None,
            sound: None,
            preview: None,
            kept: false,
            talk: PushToTalk::Off,
        }
    }

    /// Nobody knows this person, so their code is their name.
    pub fn person(code: &str, screen: Screen) -> Caller {
        Caller {
            id: format!("PA_{code}"),
            code: code.to_owned(),
            mic: Mic::On,
            volume: Volume::Playing(100),
            screen,
        }
    }

    pub const OFFERED: Screen = Screen::Offered { paused: false };

    /// A screen with sound that has not sent its first picture.
    pub fn watched(placement: Placement) -> Watched {
        Watched {
            stream: egui::Id::new("stream"),
            chosen: Instant::now(),
            paused: false,
            placement,
            picture: None,
            ratio: 16.0 / 9.0,
            sound: Some(Volume::Playing(80)),
            saving: false,
            reduced: None,
            restarting: false,
            stats: None,
        }
    }
}
