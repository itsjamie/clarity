//! Project the authorized media plan onto the existing roster. A screen
//! has one stable watch, even if its LiveKit track is removed and recreated.
use super::*;
use clarity_media::FrameSink;

#[cfg(test)]
mod tests;
use clarity_protocol::{CallScreen, PeerLink, PeerMember, PeerSource};

#[derive(Default)]
pub(super) struct Plan {
    pub members: Vec<PeerMember>,
    preference: MediaPreference,
    legacy: Vec<String>,
    pub links: Vec<PeerLink>,
}

#[derive(Default)]
pub(super) struct Forwarded {
    pub subscriptions: BTreeSet<String>,
    pub videos: BTreeMap<String, (String, bool)>,
    pub microphones: Vec<(String, String)>,
    pub sounds: Vec<(String, String, u16)>,
    pub screens: Vec<(String, String, FrameSink)>,
}

fn virtual_track(id: &str, source: lk::TrackSource, muted: bool) -> lk::TrackInfo {
    let kind = if source == lk::TrackSource::ScreenShare {
        lk::TrackType::Video
    } else {
        lk::TrackType::Audio
    };
    lk::TrackInfo {
        sid: id.into(),
        source: source.into(),
        r#type: kind.into(),
        muted,
        ..Default::default()
    }
}

impl Plan {
    pub fn new(
        me: &str,
        preference: MediaPreference,
        members: Vec<PeerMember>,
        legacy: Vec<String>,
        links: Vec<PeerLink>,
    ) -> Result<Self> {
        if !members.iter().any(|member| member.identity == me)
            || links
                .iter()
                .any(|link| (link.publisher == me) == (link.subscriber == me))
        {
            return Err(INVALID);
        }
        Ok(Self {
            preference,
            members,
            legacy,
            links,
        })
    }

    pub fn routing(
        &self,
        people: &BTreeMap<String, lk::ParticipantInfo>,
        subscriptions: &BTreeSet<String>,
    ) -> VoiceRouting {
        if !self.legacy.is_empty() && self.preference == MediaPreference::Automatic {
            return VoiceRouting::OlderParticipant;
        }
        let peer = self
            .links
            .iter()
            .any(|link| matches!(link.route, MediaRoute::Peer { .. }));
        let server = self
            .links
            .iter()
            .any(|link| !matches!(link.route, MediaRoute::Peer { .. }))
            || self
                .legacy
                .iter()
                .filter_map(|id| people.get(id))
                .any(|person| {
                    person
                        .tracks
                        .iter()
                        .any(|track| !track.muted && subscriptions.contains(&track.sid))
                });
        let capacity = self
            .links
            .iter()
            .any(|link| link.route == MediaRoute::Capacity);
        match (peer, server) {
            (false, false) => VoiceRouting::Idle,
            (true, false) => VoiceRouting::Peer,
            (true, true) => VoiceRouting::Mixed { capacity },
            (false, true) => VoiceRouting::Server { capacity },
        }
    }

    fn media(&self, identity: &str) -> Option<&PeerMedia> {
        self.members
            .iter()
            .find(|m| m.identity == identity)
            .map(|m| &m.media)
    }

    fn allows_legacy(&self, identity: &str) -> bool {
        self.preference == MediaPreference::Server && self.legacy.iter().any(|old| old == identity)
    }

    pub fn project(&self, participant: &lk::ParticipantInfo) -> lk::ParticipantInfo {
        let mut view = participant.clone();
        let Some(media) = self.media(&participant.identity) else {
            if !self.allows_legacy(&participant.identity) {
                view.tracks.clear();
            }
            return view;
        };
        view.tracks.clear();
        if media.microphone {
            view.tracks.push(virtual_track(
                "microphone",
                lk::TrackSource::Microphone,
                false,
            ));
        }
        if let CallScreen::Paused { id, sound } | CallScreen::Live { id, sound } = &media.screen {
            let paused = matches!(media.screen, CallScreen::Paused { .. });
            view.tracks
                .push(virtual_track(id, lk::TrackSource::ScreenShare, paused));
            if *sound {
                view.tracks.push(virtual_track(
                    &format!("{id}/sound"),
                    lk::TrackSource::ScreenShareAudio,
                    paused,
                ));
            }
        }
        view
    }

    pub fn watching(&self, roster: &Roster) -> BTreeMap<String, bool> {
        roster
            .peers
            .values()
            .filter_map(|(peer, _)| {
                let RemoteScreen::Watching { sid, quality, .. } = &peer.screen else {
                    return None;
                };
                self.members
                    .iter()
                    .any(|m| m.media.screen.id() == Some(sid.as_str()))
                    .then(|| (sid.clone(), *quality != ScreenQuality::Auto))
            })
            .collect()
    }

    /// Match the live local publication before reporting any viewers.
    /// Both direct and forwarded routes represent a watch. A missing or
    /// paused publication cannot establish an empty audience.
    pub fn audience(
        &self,
        me: &str,
        screen: &CallScreen,
        people: &BTreeMap<String, lk::ParticipantInfo>,
    ) -> Option<ScreenAudience> {
        let CallScreen::Live { id, .. } = screen else {
            return None;
        };
        let video = format!("{me}/{id}");
        if !matches!(&self.media(me)?.screen, CallScreen::Live { id, .. } if id == &video) {
            return None;
        }
        let mut viewers: Vec<_> = self
            .links
            .iter()
            .filter(|link| {
                link.publisher == me
                    && link.subscriber != me
                    && matches!(&link.source, PeerSource::Screen { id, .. } if id == &video)
            })
            .filter_map(|link| people.get(&link.subscriber).map(|who| who.sid.clone()))
            .collect();
        viewers.sort_unstable();
        viewers.dedup();
        Some(ScreenAudience {
            video: id.clone(),
            viewers,
        })
    }

    /// A delayed layout cannot revive a muted source or a discarded watch.
    pub fn wanted<'a>(
        &'a self,
        me: &str,
        media: &PeerMedia,
        watching: &BTreeMap<String, bool>,
    ) -> Vec<&'a PeerLink> {
        self.links.iter().filter(|link| {
            if link.publisher == me {
                match &link.source {
                    PeerSource::Microphone => media.microphone,
                    PeerSource::Screen { id, sound } => matches!(&media.screen,
                        CallScreen::Live { id: local, sound: current } if *id == format!("{me}/{local}") && sound == current),
                }
            } else {
                link.subscriber == me && match &link.source {
                    PeerSource::Microphone => true,
                    PeerSource::Screen { id, .. } => watching.contains_key(id),
                }
            }
        }).collect()
    }

    /// LiveKit SIDs are meaningful only on the LiveKit receiver. In a mixed
    /// room, direct tracks never acquire an extra forwarding subscription.
    pub fn forwarded(
        &self,
        people: &BTreeMap<String, lk::ParticipantInfo>,
        roster: &Roster,
    ) -> Forwarded {
        let mut routes = Forwarded::default();
        for (identity, info) in people {
            let Some(peer) = roster.peer(&info.sid) else {
                continue;
            };
            let legacy = self.allows_legacy(identity);
            let forwarded = |source: &PeerSource| {
                legacy
                    || self.links.iter().any(|link| {
                        link.publisher == *identity
                            && !matches!(link.route, MediaRoute::Peer { .. })
                            && link.source == *source
                    })
            };
            for track in &info.tracks {
                if track.sid.is_empty() || track.sid.len() > 128 {
                    continue;
                }
                if microphone(track) && forwarded(&PeerSource::Microphone) {
                    routes
                        .microphones
                        .push((info.sid.clone(), track.sid.clone()));
                } else if let RemoteScreen::Watching {
                    sid,
                    audio,
                    paused: false,
                    frames,
                    volume,
                    startup,
                    quality,
                    ..
                } = &peer.screen
                    && forwarded(&PeerSource::Screen {
                        id: sid.clone(),
                        sound: audio.is_some(),
                    })
                {
                    match track.source() {
                        lk::TrackSource::ScreenShare
                            if !startup.refreshing()
                                && track.r#type == i32::from(lk::TrackType::Video) =>
                        {
                            routes.screens.push((
                                info.sid.clone(),
                                track.sid.clone(),
                                frames.clone(),
                            ));
                            routes.videos.insert(
                                track.sid.clone(),
                                (sid.clone(), *quality != ScreenQuality::Auto),
                            );
                        }
                        lk::TrackSource::ScreenShareAudio
                            if audio.is_some()
                                && track.r#type == i32::from(lk::TrackType::Audio) =>
                        {
                            routes
                                .sounds
                                .push((info.sid.clone(), track.sid.clone(), *volume));
                        }
                        _ => continue,
                    }
                } else {
                    continue;
                }
                routes.subscriptions.insert(track.sid.clone());
            }
        }
        routes
    }
}
