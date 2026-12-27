//! Control socket for an admitted group call. The LiveKit room continues to
//! own presence and membership. Only selected routes can carry RTP.
use super::*;
use clarity_media::PeerOutputs;
use clarity_protocol::{MediaRoute, PeerEvent, PeerMedia, PeerRequest, PeerSignal, PeerSource};
use std::collections::{BTreeMap, BTreeSet};

mod link;
mod plan;
mod renewal;
use link::Link;
use plan::Plan;
use renewal::Renewal;

/// Current authorized paths for this call. A layout replaces the whole
/// snapshot. Idle has no publications in use, Peer only direct WebRTC,
/// Server only forwarded media, Mixed both. Legacy has no peer signaling.
/// OlderParticipant needs permission to exchange media with an older client.
/// Capacity marks automatic offload. Leaving discards the snapshot.
#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
pub enum VoiceRouting {
    #[default]
    Idle,
    Peer,
    Server {
        capacity: bool,
    },
    Mixed {
        capacity: bool,
    },
    OlderParticipant,
    Legacy,
}

pub(super) fn preference(server: bool) -> MediaPreference {
    if server {
        MediaPreference::Server
    } else {
        MediaPreference::Automatic
    }
}

async fn write(socket: &mut Socket, request: PeerRequest) -> Result<()> {
    let frame = serde_json::to_string(&request).map_err(|_| INVALID)?;
    timeout(WAIT, socket.send(Message::Text(frame.into())))
        .await
        .map_err(|_| LOST)?
        .map_err(|_| LOST)
}

async fn read(socket: &mut Socket) -> Result<PeerEvent> {
    loop {
        match socket.next().await.ok_or(LOST)?.map_err(|_| LOST)? {
            Message::Text(frame) => return serde_json::from_str(&frame).map_err(|_| INVALID),
            Message::Ping(_) | Message::Pong(_) => continue,
            _ => return Err(LOST),
        }
    }
}

pub(super) struct Pending {
    socket: Socket,
    identity: String,
}

impl Pending {
    pub async fn open(
        mut url: url::Url,
        origin: &str,
        ticket: String,
        preference: MediaPreference,
    ) -> Result<Self> {
        url.set_query(None);
        url.set_path("/api/v1/voice/peers");
        let mut req = url.as_str().into_client_request().map_err(|_| INVALID)?;
        req.headers_mut()
            .insert(ORIGIN, origin.parse().map_err(|_| INVALID)?);
        let (mut socket, _) = tokio_tungstenite::connect_async(req)
            .await
            .map_err(|_| LOST)?;
        write(&mut socket, PeerRequest::Hello { ticket, preference }).await?;
        let PeerEvent::Welcome { identity } = read(&mut socket).await? else {
            return Err(INVALID);
        };
        Ok(Self { socket, identity })
    }

    pub async fn start(
        mut self,
        local: &str,
        ice: IceConfiguration,
        refresh_at: Instant,
        test: bool,
    ) -> Result<PeerCall> {
        if self.identity != local {
            return Err(INVALID);
        }
        let PeerEvent::Layout {
            preference,
            members,
            legacy,
            links,
        } = read(&mut self.socket).await?
        else {
            return Err(INVALID);
        };
        let (tx, rx) = mpsc::unbounded_channel();
        Ok(PeerCall {
            socket: self.socket,
            identity: self.identity.clone(),
            ice,
            renewal: Renewal::Scheduled(refresh_at),
            test,
            plan: Plan::new(&self.identity, preference, members, legacy, links)?,
            people: BTreeMap::new(),
            last_audience: None,
            media: PeerMedia::default(),
            watching: BTreeMap::new(),
            outputs: None,
            links: BTreeMap::new(),
            tx,
            rx,
            subscribed: BTreeSet::new(),
            videos: BTreeMap::new(),
        })
    }
}

pub(super) enum Update {
    Remote(PeerEvent),
    Media(String, VoiceRxEvent),
    Signal(String, PeerSignal),
    Refreshed(Option<(IceConfiguration, Instant)>),
}

pub(super) async fn next(call: &mut PeerCall, groups: &GroupSession) -> Result<Update> {
    tokio::select! {
        entry = read(&mut call.socket) => entry.map(Update::Remote),
        entry = call.rx.recv() => entry.ok_or(LOST),
        fresh = call.renewal.next(groups) => fresh.map(Update::Refreshed),
    }
}

pub(super) struct PeerCall {
    socket: Socket,
    identity: String,
    ice: IceConfiguration,
    renewal: Renewal,
    test: bool,
    plan: Plan,
    people: BTreeMap<String, lk::ParticipantInfo>,
    last_audience: Option<ScreenAudience>,
    media: PeerMedia,
    watching: BTreeMap<String, bool>,
    outputs: Option<PeerOutputs>,
    links: BTreeMap<String, Link>,
    tx: mpsc::UnboundedSender<Update>,
    rx: mpsc::UnboundedReceiver<Update>,
    subscribed: BTreeSet<String>,
    videos: BTreeMap<String, (String, bool)>,
}

impl PeerCall {
    pub fn bind(
        &mut self,
        media: &VoicePublisher,
        ice: IceConfiguration,
        refresh_at: Instant,
    ) -> Result<()> {
        self.outputs = Some(media.peer_outputs().map_err(|_| Failure::Audio)?);
        self.renewal = Renewal::Scheduled(refresh_at);
        self.ice = ice;
        Ok(())
    }

    pub async fn prefer(&mut self, server: bool) -> Result<()> {
        write(
            &mut self.socket,
            PeerRequest::Prefer {
                preference: preference(server),
            },
        )
        .await
    }

    pub fn update(&mut self, roster: &mut Roster, changes: Vec<lk::ParticipantInfo>) {
        for info in changes {
            if info.identity == self.identity || info.identity.is_empty() {
                continue;
            }
            if info.state() == lk::participant_info::State::Disconnected {
                if self
                    .people
                    .get(&info.identity)
                    .is_some_and(|p| p.sid == info.sid)
                {
                    self.people.remove(&info.identity);
                    roster.peers.remove(&info.sid);
                }
            } else if (self.people.len() < 128 || self.people.contains_key(&info.identity))
                && let Some(prior) = self.people.insert(info.identity.clone(), info)
                && self.people[&prior.identity].sid != prior.sid
            {
                roster.peers.remove(&prior.sid);
            }
        }
        self.project(roster);
    }

    fn project(&self, roster: &mut Roster) {
        roster.update(self.people.values().map(|p| self.plan.project(p)).collect());
    }

    pub fn report(&self, events: &Events<impl Fn()>) {
        events.playback.lock().expect("voice playback").routing =
            self.plan.routing(&self.people, &self.subscribed);
    }

    /// True only when the layout changed and the call must reconcile its media.
    pub async fn handle(
        &mut self,
        update: Update,
        roster: &mut Roster,
        events: &Events<impl Fn()>,
    ) -> Result<bool> {
        match update {
            Update::Refreshed(settings) => {
                self.renewal.apply(&mut self.ice, settings, Instant::now())
            }
            Update::Remote(PeerEvent::Welcome { .. }) => return Err(INVALID),
            Update::Remote(PeerEvent::Layout {
                preference,
                members,
                legacy,
                links,
            }) => {
                self.plan = Plan::new(&self.identity, preference, members, legacy, links)?;
                self.project(roster);
                self.report(events);
                events.emit(VoiceEvent::Roster(roster.snapshot()));
                return Ok(true);
            }
            Update::Remote(PeerEvent::Signal { link, signal }) => {
                if let Some(peer) = self.links.get_mut(&link) {
                    peer.receive(signal);
                }
            }
            Update::Signal(link, signal) => {
                if self.links.get(&link).and_then(Link::transport).is_some() {
                    write(&mut self.socket, PeerRequest::Signal { link, signal }).await?;
                }
            }
            Update::Media(id, event) => {
                if let Some(link) = self.links.get_mut(&id) {
                    let peer = self
                        .people
                        .get(&link.publisher)
                        .and_then(|p| roster.peer(&p.sid));
                    if let Some(message) = link.event(event, peer) {
                        events.emit(message);
                    }
                }
            }
        }
        Ok(false)
    }

    pub async fn reconcile(
        &mut self,
        socket: &mut Socket,
        receiver: &VoiceReceiver,
        roster: &Roster,
        call: &Call<Box<Sender>>,
        screen: clarity_protocol::CallScreen,
        events: &Events<impl Fn()>,
    ) -> Result<()> {
        let media = PeerMedia {
            microphone: matches!(call, Call::Sending(sender) if matches!(sender.state, Publication::Active { .. })),
            screen,
        };
        let audience = self
            .plan
            .audience(&self.identity, &media.screen, &self.people);
        if audience != self.last_audience {
            self.last_audience = audience.clone();
            if let Some(snapshot) = audience {
                events.emit(VoiceEvent::Audience(snapshot));
            }
        }
        let watching = self.plan.watching(roster);
        let wanted = self.plan.wanted(&self.identity, &media, &watching);
        let mut direct = BTreeMap::new();
        let mut forward = Vec::new();
        for link in wanted {
            if let MediaRoute::Peer { id } = &link.route {
                direct.insert(id.clone(), link);
            } else if link.publisher == self.identity && !forward.contains(&link.source) {
                forward.push(link.source.clone());
            }
        }
        self.links.retain(|id, _| direct.contains_key(id));
        if let Some(outputs) = &self.outputs {
            outputs.forward(&forward);
        }
        for (id, link) in direct {
            if !self.links.contains_key(&id) {
                let started = Link::start(self, receiver, &id, link);
                self.links.insert(id, started);
            }
        }
        {
            let playback = events.playback.lock().expect("voice playback");
            for link in self.links.values() {
                let Some(transport) = link.transport() else {
                    continue;
                };
                let peer = self
                    .people
                    .get(&link.publisher)
                    .and_then(|p| roster.peer(&p.sid));
                let level = peer.map_or(1.0, |peer| playback.level(peer));
                let display = match (&link.source, peer.map(|p| &p.screen)) {
                    (
                        PeerSource::Screen { id, .. },
                        Some(RemoteScreen::Watching {
                            sid,
                            frames,
                            volume,
                            paused: false,
                            ..
                        }),
                    ) if sid == id => Some((id.as_str(), frames.clone(), *volume)),
                    _ => None,
                };
                transport.playback(
                    peer.is_none()
                        || playback.hearing == Hearing::Deafened
                        || matches!(call, Call::Joining(_)),
                    level,
                    display,
                );
            }
        }
        if media != self.media {
            self.media = media;
            write(
                &mut self.socket,
                PeerRequest::Publish {
                    media: self.media.clone(),
                },
            )
            .await?;
        }
        for id in self
            .watching
            .keys()
            .filter(|id| !watching.contains_key(*id))
        {
            write(&mut self.socket, PeerRequest::Stop { id: id.clone() }).await?;
        }
        for (id, &saving) in &watching {
            if self.watching.get(id) != Some(&saving) {
                write(
                    &mut self.socket,
                    PeerRequest::Watch {
                        id: id.clone(),
                        saving,
                    },
                )
                .await?;
            }
        }
        self.watching = watching;
        self.subscribe(socket, receiver, roster).await?;
        self.report(events);
        Ok(())
    }

    async fn subscribe(
        &mut self,
        socket: &mut Socket,
        receiver: &VoiceReceiver,
        roster: &Roster,
    ) -> Result<()> {
        let routes = self.plan.forwarded(&self.people, roster);
        receiver.set_audio_routes(routes.microphones, routes.sounds);
        receiver.set_screens(routes.screens);
        for (peer, _) in roster.peers.values() {
            if let RemoteScreen::Watching {
                paused: true,
                frames,
                ..
            } = &peer.screen
            {
                frames.clear();
            }
        }
        subscriptions(
            socket,
            self.subscribed
                .difference(&routes.subscriptions)
                .cloned()
                .collect(),
            false,
        )
        .await?;
        subscriptions(
            socket,
            routes
                .subscriptions
                .difference(&self.subscribed)
                .cloned()
                .collect(),
            true,
        )
        .await?;
        for (sid, choice) in &routes.videos {
            if self.videos.get(sid) != Some(choice) {
                let quality = if choice.1 {
                    ScreenQuality::Saving
                } else {
                    ScreenQuality::Auto
                };
                send(socket, quality.request(sid.clone())).await?;
            }
        }
        self.subscribed = routes.subscriptions;
        self.videos = routes.videos;
        Ok(())
    }

    pub fn hearing_screen(&self, track: &str) -> bool {
        self.subscribed.contains(track)
            && self.people.values().any(|info| {
                info.tracks
                    .iter()
                    .any(|t| t.sid == track && t.source() == lk::TrackSource::ScreenShareAudio)
            })
    }

    pub async fn sample(
        &mut self,
        speech: &mut bool,
        readings: &mut Vec<(String, ScreenStats)>,
    ) -> Result<()> {
        for (id, _) in readings.iter_mut() {
            if let Some((screen, _)) = self.videos.get(id) {
                id.clone_from(screen);
            }
        }
        for (id, link) in &mut self.links {
            if link.tick(Instant::now()) {
                write(&mut self.socket, PeerRequest::Retry { link: id.clone() }).await?;
            } else if let Some(transport) = link.transport() {
                let (lost, samples) = transport.screen_stats();
                *speech |= lost;
                readings.extend(samples);
                if let Some(limited) = transport.upload_limited() {
                    write(
                        &mut self.socket,
                        PeerRequest::Feedback {
                            link: id.clone(),
                            limited,
                        },
                    )
                    .await?;
                }
            }
        }
        Ok(())
    }
}
