//! A group call has at most ten seats. Compute the whole plan before telling
//! either endpoint, so signals can only reach a link in the current plan.
use clarity_protocol::{
    CallScreen, MediaPreference, MediaRoute, PeerEvent, PeerLink, PeerMedia, PeerMember,
    PeerRequest, PeerSignal, PeerSource,
};
use std::{
    collections::{BTreeMap, BTreeSet},
    time::{Duration, Instant},
};

use super::screen_demand::{LegacyEvent, legacy};

use clarity_protocol::SCREEN_WATCH_LIMIT as WATCH_LIMIT;

/// Three distinct poor measurements take Clear through Once and Twice to
/// Limited. Good feedback clears immediately. Silence for over 12 seconds
/// ages out the evidence. A new link starts clear.
#[derive(Default, Clone, Copy, Debug, PartialEq, Eq)]
enum Pressure {
    #[default]
    Clear,
    Once(Instant),
    Twice(Instant),
    Limited(Instant),
}

impl Pressure {
    fn recent(self, now: Instant) -> bool {
        match self {
            Self::Clear => false,
            Self::Once(t) | Self::Twice(t) | Self::Limited(t) => {
                // Audio RTCP reports can be over seven seconds apart. Allow
                // one missed report and the two-second polling interval.
                now.saturating_duration_since(t) <= Duration::from_secs(12)
            }
        }
    }

    fn sample(self, now: Instant, limited: bool) -> Self {
        if !limited {
            return Self::Clear;
        }
        if !self.recent(now) {
            return Self::Once(now);
        }
        match self {
            Self::Once(t) | Self::Twice(t) | Self::Limited(t)
                if now.saturating_duration_since(t) < Duration::from_secs(1) =>
            {
                self
            }
            Self::Clear => Self::Once(now),
            Self::Once(_) => Self::Twice(now),
            Self::Twice(_) | Self::Limited(_) => Self::Limited(now),
        }
    }
}

#[derive(Default)]
struct Capable {
    preference: MediaPreference,
    media: PeerMedia,
    watching: BTreeMap<String, bool>,
}

/// Existing clients only exchange publications with LiveKit. New ones
/// announce availability even when nobody is receiving screen packets.
enum Member {
    Legacy(legacy::Screens),
    Capable(Capable),
}

/// One direction of one publication. Peer has a unique negotiation ID.
/// A preference from either side selects Requested. An older recipient
/// requires the publisher to opt in. Sustained upload pressure shared
/// by two paths moves those paths to Capacity, retaining healthy peers.
/// Capacity stays until one recipient remains or the publication ends.
/// Departure, stop or a new publication retires old IDs permanently.
#[derive(Clone)]
enum Path {
    Peer {
        id: String,
        started: Instant,
        pressure: Pressure,
    },
    Requested,
    Legacy,
    Capacity,
}

impl Path {
    fn route(&self) -> MediaRoute {
        match self {
            Self::Peer { id, .. } => MediaRoute::Peer { id: id.clone() },
            Self::Requested => MediaRoute::Requested,
            Self::Capacity => MediaRoute::Capacity,
            Self::Legacy => MediaRoute::Legacy,
        }
    }

    fn peer(now: Instant, next: &mut impl FnMut() -> String) -> Self {
        Self::Peer {
            id: next(),
            started: now,
            pressure: Pressure::Clear,
        }
    }

    fn matches(&self, link: &str) -> bool {
        matches!(self, Self::Peer { id, .. } if id == link)
    }
}

#[derive(Clone)]
struct Flow {
    publisher: String,
    subscriber: String,
    source: PeerSource,
    saving: bool,
    path: Path,
}

impl Flow {
    fn link(&self) -> PeerLink {
        PeerLink {
            publisher: self.publisher.clone(),
            subscriber: self.subscriber.clone(),
            source: self.source.clone(),
            saving: self.saving,
            route: self.path.route(),
        }
    }
    fn other(&self, from: &str) -> Option<&str> {
        if from == self.publisher {
            Some(&self.subscriber)
        } else if from == self.subscriber {
            Some(&self.publisher)
        } else {
            None
        }
    }
}

/// Each admission adds a single immutable identity. Requests update only
/// that member. Leaving removes its subscriptions and publications. Empty
/// rooms are discarded. I/O belongs to the socket owner.
#[derive(Default)]
pub(super) struct Routes {
    members: BTreeMap<String, Member>,
    flows: Vec<Flow>,
}

/// Aggregate the current plan at scrape time. A link is one delivery, a
/// source one upload even with several recipients. These are neither byte
/// counters nor proof that ICE succeeded. No identifiers leave the room.
#[derive(Debug, Default, PartialEq, Eq)]
pub(super) struct RouteCounts {
    pub peer_microphones: u64,
    pub peer_screens: u64,
    pub requested: u64,
    pub capacity: u64,
    pub sfu_microphones: u64,
    pub sfu_screens: u64,
    pub legacy_seats: u64,
}

pub(super) enum Effect {
    None,
    Layout,
    To(String, PeerEvent),
}

impl Routes {
    pub(super) fn count_into(&self, totals: &mut RouteCounts) {
        totals.legacy_seats += self
            .members
            .values()
            .filter(|m| matches!(m, Member::Legacy(_)))
            .count() as u64;
        let mut microphones = BTreeSet::new();
        let mut screens = BTreeSet::new();
        for flow in &self.flows {
            match flow.path {
                Path::Peer { .. } => {
                    match flow.source {
                        PeerSource::Microphone => totals.peer_microphones += 1,
                        PeerSource::Screen { .. } => totals.peer_screens += 1,
                    }
                    continue;
                }
                Path::Requested | Path::Legacy => totals.requested += 1,
                Path::Capacity => totals.capacity += 1,
            }
            match &flow.source {
                PeerSource::Microphone => microphones.insert(&flow.publisher),
                PeerSource::Screen { id, .. } => screens.insert(id),
            };
        }
        totals.sfu_microphones += microphones.len() as u64;
        totals.sfu_screens += screens.len() as u64;
    }

    pub(super) fn join(&mut self, id: &str, preference: Option<MediaPreference>) {
        self.members.insert(
            id.into(),
            match preference {
                Some(preference) => Member::Capable(Capable {
                    preference,
                    ..Default::default()
                }),
                None => Member::Legacy(Default::default()),
            },
        );
    }

    pub(super) fn leave(&mut self, id: &str) {
        self.members.remove(id);
    }

    pub(super) fn legacy(&mut self, who: &str, event: &LegacyEvent) -> bool {
        let Some(Member::Legacy(screens)) = self.members.get_mut(who) else {
            return false;
        };
        screens.apply(event)
    }

    pub(super) fn layout(&self, id: &str) -> Option<PeerEvent> {
        let Member::Capable(local) = self.members.get(id)? else {
            return None;
        };
        let members = self
            .members
            .iter()
            .filter_map(|(identity, member)| {
                let Member::Capable(peer) = member else {
                    return None;
                };
                Some(PeerMember {
                    identity: identity.clone(),
                    media: peer.media.clone(),
                })
            })
            .collect();
        let links = self
            .flows
            .iter()
            .filter(|flow| flow.other(id).is_some())
            .map(Flow::link)
            .collect();
        let legacy = self
            .members
            .iter()
            .filter(|(_, member)| matches!(member, Member::Legacy(_)))
            .map(|(id, _)| id.clone())
            .collect();
        Some(PeerEvent::Layout {
            preference: local.preference,
            members,
            legacy,
            links,
        })
    }

    fn screens(&self) -> Vec<String> {
        self.members
            .values()
            .filter_map(|member| {
                let Member::Capable(peer) = member else {
                    return None;
                };
                peer.media.screen.id().map(String::from)
            })
            .collect()
    }

    pub(super) fn rebuild(&mut self, now: Instant, mut next: impl FnMut() -> String) {
        let available = self.screens();
        for member in self.members.values_mut() {
            if let Member::Capable(peer) = member {
                peer.watching.retain(|id, _| available.contains(id));
            }
        }
        let prior = std::mem::take(&mut self.flows);
        for (publisher, member) in &self.members {
            let Member::Capable(sender) = member else {
                continue;
            };
            let mut sources = Vec::new();
            if sender.media.microphone {
                sources.push(PeerSource::Microphone);
            }
            if let CallScreen::Live { id, sound } = &sender.media.screen {
                sources.push(PeerSource::Screen {
                    id: id.clone(),
                    sound: *sound,
                });
            }
            for source in sources {
                let start = self.flows.len();
                for (subscriber, peer) in &self.members {
                    if publisher == subscriber {
                        continue;
                    }
                    let (saving, path) = match peer {
                        Member::Legacy(_) if sender.preference != MediaPreference::Server => {
                            continue;
                        }
                        Member::Legacy(screens) => {
                            if let PeerSource::Screen { id, .. } = &source
                                && !screens.watching(publisher, id)
                            {
                                continue;
                            }
                            (false, Path::Legacy)
                        }
                        Member::Capable(receiver) => {
                            let saving = match &source {
                                PeerSource::Microphone => false,
                                PeerSource::Screen { id, .. } => {
                                    let Some(saving) = receiver.watching.get(id) else {
                                        continue;
                                    };
                                    *saving
                                }
                            };
                            let path = if sender.preference == MediaPreference::Server
                                || receiver.preference == MediaPreference::Server
                            {
                                Path::Requested
                            } else {
                                prior
                                    .iter()
                                    .find(|flow| {
                                        flow.publisher == *publisher
                                            && flow.subscriber == *subscriber
                                            && flow.source == source
                                            && matches!(
                                                flow.path,
                                                Path::Peer { .. } | Path::Capacity
                                            )
                                    })
                                    .map_or_else(
                                        || Path::peer(now, &mut next),
                                        |flow| flow.path.clone(),
                                    )
                            };
                            (saving, path)
                        }
                    };
                    self.flows.push(Flow {
                        publisher: publisher.clone(),
                        subscriber: subscriber.clone(),
                        source: source.clone(),
                        saving,
                        path,
                    });
                }
                let audience = &mut self.flows[start..];
                // A single SFU upload for just one listener saves no upload.
                // Keep at least two recipients on it, or release it entirely.
                let sharing = audience
                    .iter()
                    .filter(|flow| !matches!(flow.path, Path::Peer { .. }))
                    .count();
                if sharing < 2 {
                    for flow in audience {
                        if matches!(flow.path, Path::Capacity) {
                            flow.path = Path::peer(now, &mut next);
                        }
                    }
                }
            }
        }
    }

    pub(super) fn handle(&mut self, who: &str, request: PeerRequest, now: Instant) -> Effect {
        let Some(Member::Capable(member)) = self.members.get_mut(who) else {
            return Effect::None;
        };
        match request {
            PeerRequest::Hello { .. } => return Effect::None,
            PeerRequest::Prefer { preference } => {
                if member.preference == preference {
                    return Effect::None;
                }
                member.preference = preference;
            }
            PeerRequest::Publish { mut media } => {
                if let CallScreen::Live { id, .. } | CallScreen::Paused { id, .. } =
                    &mut media.screen
                {
                    if id.is_empty()
                        || id.len() > 64
                        || !id
                            .bytes()
                            .all(|b| b.is_ascii_alphanumeric() || b"_-".contains(&b))
                    {
                        return Effect::None;
                    }
                    // Two senders cannot impersonate one another's selected screen.
                    *id = format!("{who}/{id}");
                }
                if member.media == media {
                    return Effect::None;
                }
                let retire = member.media.screen.id().is_some()
                    && member.media.screen.id() != media.screen.id();
                member.media = media;
                if retire {
                    for viewer in self.members.values_mut() {
                        if let Member::Legacy(screens) = viewer {
                            screens.retire(who);
                        }
                    }
                }
            }
            PeerRequest::Watch { id, saving } => {
                if member.media.screen.id() == Some(&id)
                    || (member.watching.len() >= WATCH_LIMIT && !member.watching.contains_key(&id))
                    || member.watching.get(&id) == Some(&saving)
                {
                    return Effect::None;
                }
                if !self.screens().contains(&id) {
                    return Effect::None;
                }
                let Some(Member::Capable(member)) = self.members.get_mut(who) else {
                    return Effect::None;
                };
                member.watching.insert(id, saving);
            }
            PeerRequest::Stop { id } => {
                if member.watching.remove(&id).is_none() {
                    return Effect::None;
                }
            }
            PeerRequest::Signal { link, signal } => {
                let Some(flow) = self.flows.iter().find(|flow| flow.path.matches(&link)) else {
                    return Effect::None;
                };
                let Some(to) = flow.other(who) else {
                    return Effect::None;
                };
                let valid = match &signal {
                    PeerSignal::Offer { sdp } => {
                        flow.publisher == who && valid_sdp(&flow.source, sdp)
                    }
                    PeerSignal::Answer { sdp } => {
                        flow.subscriber == who && valid_sdp(&flow.source, sdp)
                    }
                    PeerSignal::Candidate { line, value } => {
                        flow.source.media_lines().get(*line as usize).is_some()
                            && value.len() <= 2048
                            && value.starts_with("candidate:")
                            && !value.contains(['\r', '\n', '\0'])
                    }
                };
                return if valid {
                    Effect::To(to.into(), PeerEvent::Signal { link, signal })
                } else {
                    Effect::None
                };
            }
            PeerRequest::Feedback { link, limited } => {
                return self.feedback(who, &link, limited, now);
            }
            PeerRequest::Retry { link } => {
                let before = self.flows.len();
                self.flows.retain(|flow| !(flow.other(who).is_some()
                    && matches!(&flow.path, Path::Peer { id, started, .. }
                        if id == &link && now.saturating_duration_since(*started) >= Duration::from_secs(2))));
                if before == self.flows.len() {
                    return Effect::None;
                }
            }
        }
        Effect::Layout
    }

    fn feedback(&mut self, who: &str, link: &str, limited: bool, now: Instant) -> Effect {
        let Some(flow) = self
            .flows
            .iter_mut()
            .find(|flow| flow.publisher == who && flow.path.matches(link))
        else {
            return Effect::None;
        };
        let Path::Peer { pressure, .. } = &mut flow.path else {
            return Effect::None;
        };
        *pressure = pressure.sample(now, limited);
        if !matches!(pressure, Pressure::Limited(_)) {
            return Effect::None;
        }
        let source = flow.source.clone();
        let affected = |f: &Flow| {
            f.publisher == who
                && f.source == source
                && matches!(f.path, Path::Peer { pressure: p @ Pressure::Limited(_), .. } if p.recent(now))
        };
        if self.flows.iter().filter(|f| affected(f)).count() < 2 {
            return Effect::None;
        }
        for flow in &mut self.flows {
            if affected(flow) {
                flow.path = Path::Capacity;
            }
        }
        Effect::Layout
    }
}

fn valid_sdp(source: &PeerSource, sdp: &str) -> bool {
    if sdp.len() > 48 * 1024 || sdp.contains('\0') || sdp.lines().next() != Some("v=0") {
        return false;
    }
    sdp.lines()
        .filter_map(|line| line.strip_prefix("m="))
        .map(|line| line.split_ascii_whitespace().next().unwrap_or_default())
        .eq(source.media_lines().iter().copied())
}

#[cfg(test)]
mod tests;
