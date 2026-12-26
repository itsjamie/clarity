//! Watch a browser screen before its first LiveKit publication exists.
//! A native publisher still uses its LiveKit video subscription directly.
use super::{
    INVALID, LOST, Message, ORIGIN, RemoteScreen, Result, Roster, Socket, VoicePeer, WAIT, lk,
};
use clarity_protocol::{CallScreen, ScreenEvent, ScreenOffer, ScreenRequest};
use futures_util::{SinkExt, StreamExt};
use std::collections::BTreeMap;
use tokio::time::timeout;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;

pub(super) struct Control {
    pub(super) identity: String,
    socket: Socket,
}

impl Control {
    pub(super) async fn open(mut url: url::Url, origin: &str, ticket: String) -> Result<Self> {
        url.set_path("/api/v1/voice/screens");
        url.set_query(None);
        let mut req = url.as_str().into_client_request().map_err(|_| INVALID)?;
        req.headers_mut()
            .insert(ORIGIN, origin.parse().map_err(|_| INVALID)?);
        timeout(WAIT, async {
            let (mut socket, _) = tokio_tungstenite::connect_async(req)
                .await
                .map_err(|_| LOST)?;
            write(&mut socket, ScreenRequest::Hello { ticket }).await?;
            let ScreenEvent::Welcome { identity } = read(&mut socket).await? else {
                return Err(INVALID);
            };
            Ok(Self { identity, socket })
        })
        .await
        .map_err(|_| LOST)?
    }

    pub(super) async fn update(control: &mut Option<Self>) -> Result<Vec<ScreenOffer>> {
        let Some(control) = control else {
            return std::future::pending().await;
        };
        match read(&mut control.socket).await? {
            ScreenEvent::Update { screens, .. } => Ok(screens),
            ScreenEvent::Welcome { .. } => Err(INVALID),
        }
    }

    pub(super) async fn select(&mut self, roster: &Roster) -> Result<()> {
        write(
            &mut self.socket,
            ScreenRequest::Select {
                ids: roster.selected_offers(),
            },
        )
        .await
    }
}

async fn write(socket: &mut Socket, request: ScreenRequest) -> Result<()> {
    let text = serde_json::to_string(&request).map_err(|_| INVALID)?;
    timeout(
        std::time::Duration::from_secs(3),
        socket.send(Message::Text(text.into())),
    )
    .await
    .map_err(|_| LOST)?
    .map_err(|_| LOST)
}

async fn read(socket: &mut Socket) -> Result<ScreenEvent> {
    loop {
        match socket.next().await {
            Some(Ok(Message::Text(data))) => {
                return serde_json::from_str(&data).map_err(|_| INVALID);
            }
            Some(Ok(Message::Ping(_) | Message::Pong(_))) => continue,
            _ => return Err(LOST),
        }
    }
}

/// In older calls only LiveKit announces screens. With control, the
/// catalog joins two snapshots in either order, by voice identity and
/// share ID. The Watch slot follows this logical ID. Only the matching
/// physical publication can receive a subscription or quality request.
/// Withdrawal retires the slot, and leaving discards the catalog.
#[derive(Default)]
pub(super) enum Catalog {
    #[default]
    Legacy,
    Current {
        offers: Vec<ScreenOffer>,
        people: BTreeMap<String, Publications>,
    },
}

pub(super) struct Publications {
    identity: String,
    tracks: Vec<lk::TrackInfo>,
}

impl Catalog {
    pub(super) fn current() -> Self {
        Self::Current {
            offers: Vec::new(),
            people: BTreeMap::new(),
        }
    }

    pub(super) fn leave(&mut self, sid: &str) {
        if let Self::Current { people, .. } = self {
            people.remove(sid);
        }
    }

    pub(super) fn update(
        &mut self,
        p: &lk::ParticipantInfo,
        previous: Option<&VoicePeer>,
        code: &str,
    ) -> RemoteScreen {
        let Self::Current { offers, people } = self else {
            return RemoteScreen::update(previous, code, &p.tracks);
        };
        let tracks = p
            .tracks
            .iter()
            .filter(|t| {
                matches!(
                    t.source(),
                    lk::TrackSource::ScreenShare | lk::TrackSource::ScreenShareAudio
                )
            })
            .cloned()
            .collect();
        let publications = Publications {
            identity: p.identity.clone(),
            tracks,
        };
        let screen = publications.screen(offers, previous, code);
        people.insert(p.sid.clone(), publications);
        screen
    }

    pub(super) fn video<'a>(&'a self, id: &'a str) -> Option<&'a str> {
        let Some((publisher, source)) = id.split_once('/') else {
            return Some(id);
        };
        let Self::Current { people, .. } = self else {
            return None;
        };
        let person = people.values().find(|p| p.identity == publisher)?;
        person
            .tracks
            .iter()
            .find(|t| {
                t.source() == lk::TrackSource::ScreenShare
                    && t.r#type() == lk::TrackType::Video
                    && t.name.strip_prefix("clarity-screen-") == Some(source)
                    && !t.sid.is_empty()
                    && t.sid.len() <= 128
            })
            .map(|t| t.sid.as_str())
    }
}

impl Publications {
    fn screen(
        &self,
        offers: &[ScreenOffer],
        previous: Option<&VoicePeer>,
        code: &str,
    ) -> RemoteScreen {
        if let Some(offer) = offers.iter().find(|o| o.publisher == self.identity) {
            let (id, sound, paused) = match &offer.screen {
                CallScreen::Off => return RemoteScreen::None,
                CallScreen::Live { id, sound } => (id, *sound, false),
                CallScreen::Paused { id, sound } => (id, *sound, true),
            };
            let key = format!("{}/{id}", self.identity);
            let audio = self
                .tracks
                .iter()
                .find(|t| {
                    sound
                        && t.source() == lk::TrackSource::ScreenShareAudio
                        && t.r#type() == lk::TrackType::Audio
                        && !t.sid.is_empty()
                        && t.sid.len() <= 128
                })
                .map(|t| t.sid.clone());
            return RemoteScreen::advertised(previous, code, &key, paused, audio);
        }
        // A browser publication may still be winding down after Stop.
        if self
            .tracks
            .iter()
            .any(|t| t.name.starts_with("clarity-screen-"))
        {
            return RemoteScreen::None;
        }
        RemoteScreen::update(previous, code, &self.tracks)
    }
}

impl Roster {
    pub(super) fn offers(&mut self, screens: Vec<ScreenOffer>) {
        let Catalog::Current { people, offers } = &mut self.catalog else {
            return;
        };
        *offers = screens;
        for (sid, (peer, _)) in &mut self.peers {
            if let Some(person) = people.get(sid) {
                peer.screen = person.screen(offers, Some(peer), &peer.code);
            }
        }
    }

    fn selected_offers(&self) -> Vec<String> {
        self.peers
            .values()
            .filter_map(|(peer, _)| match &peer.screen {
                RemoteScreen::Watching { sid, .. } if sid.contains('/') => Some(sid.clone()),
                _ => None,
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::voice::ScreenQuality;

    fn person(marker: &str) -> lk::ParticipantInfo {
        lk::ParticipantInfo {
            sid: "PA_1".into(),
            identity: "seat".into(),
            name: "clr-ABCD-EFGH".into(),
            tracks: vec![lk::TrackInfo {
                sid: "TR_a".into(),
                name: format!("clarity-screen-{marker}"),
                source: lk::TrackSource::ScreenShare.into(),
                r#type: lk::TrackType::Video.into(),
                ..Default::default()
            }],
            ..Default::default()
        }
    }

    fn offer(id: &str, paused: bool) -> Vec<ScreenOffer> {
        let id = id.to_owned();
        vec![ScreenOffer {
            publisher: "seat".into(),
            screen: if paused {
                CallScreen::Paused { id, sound: false }
            } else {
                CallScreen::Live { id, sound: false }
            },
        }]
    }

    fn room() -> Roster {
        Roster {
            local: "self".into(),
            catalog: Catalog::current(),
            peers: BTreeMap::new(),
        }
    }

    #[test]
    fn watch_precedes_publication_and_only_the_matching_track_takes_over() {
        let mut roster = room();
        roster.offers(offer("abc", false));
        roster.update(vec![person("old")]);
        let target = roster.peer("PA_1").unwrap().clone();
        assert_eq!(roster.watch(&target, true).as_deref(), Some("seat/abc"));
        assert_eq!(roster.selected_offers(), ["seat/abc"]);
        assert!(roster.screen_tracks().is_empty());
        assert!(roster.screens().is_empty());
        let slot = roster.peer("PA_1").unwrap().clone();
        roster.update(vec![person("abc")]);
        assert_eq!(roster.screen_tracks(), ["TR_a"]);
        assert_eq!(roster.screens()[0].1, "TR_a");
        assert_eq!(
            roster.quality(&slot, true),
            Some(ScreenQuality::Saving.request("TR_a".into()))
        );
        roster.offers(offer("abc", true));
        assert_eq!(roster.selected_offers(), ["seat/abc"]);
        assert!(roster.screen_tracks().is_empty());
        roster.offers(offer("abc", false));
        assert_eq!(
            roster.restored_layers(&[]),
            [ScreenQuality::Saving.request("TR_a".into())]
        );
        assert!(roster.watch(&slot, false).is_some());
        assert!(roster.selected_offers().is_empty());
        assert!(roster.watch(&target, true).is_some());
        roster.offers(offer("next", false));
        assert!(roster.selected_offers().is_empty());
        assert!(roster.watch(&target, true).is_none());
        roster.offers(Vec::new());
        assert!(matches!(
            roster.peer("PA_1").unwrap().screen,
            RemoteScreen::None
        ));
    }

    #[test]
    fn delayed_publication_and_departure_do_not_recreate_a_withdrawn_offer() {
        let mut roster = room();
        roster.update(vec![person("abc")]);
        assert!(matches!(
            roster.peer("PA_1").unwrap().screen,
            RemoteScreen::None
        ));
        roster.offers(offer("abc", false));
        let target = roster.peer("PA_1").unwrap().clone();
        assert!(roster.watch(&target, true).is_some());
        let mut leaving = person("abc");
        leaving.state = lk::participant_info::State::Disconnected.into();
        roster.update(vec![leaving]);
        assert!(roster.catalog.video("seat/abc").is_none());
        assert!(roster.selected_offers().is_empty());
        roster.offers(Vec::new());
        roster.update(vec![person("abc")]);
        assert!(matches!(
            roster.peer("PA_1").unwrap().screen,
            RemoteScreen::None
        ));
        let mut native = person("");
        native.tracks[0].name = "native".into();
        roster.update(vec![native]);
        let target = roster.peer("PA_1").unwrap().clone();
        assert_eq!(roster.watch(&target, true).as_deref(), Some("TR_a"));
        assert!(roster.selected_offers().is_empty());
        assert_eq!(roster.screen_tracks(), ["TR_a"]);
    }
}
