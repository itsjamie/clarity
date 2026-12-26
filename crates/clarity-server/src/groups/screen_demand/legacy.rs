//! Older viewers use LiveKit's explicit video subscription as Watch/Stop.
//! Read those signals only on their own admitted socket. The forwarded
//! frames stay byte-for-byte intact, including fields unknown to this SDK.
use livekit_protocol::{self as lk, signal_request, signal_response};
use prost::Message;
use std::collections::BTreeMap;

pub(in crate::groups) enum LegacyEvent {
    Roster(Vec<lk::ParticipantInfo>),
    Subscription(lk::UpdateSubscription),
}

impl LegacyEvent {
    pub(in crate::groups) fn from_server(data: &[u8]) -> Option<Self> {
        match lk::SignalResponse::decode(data).ok()?.message? {
            signal_response::Message::Join(join) => Some(Self::Roster(join.other_participants)),
            signal_response::Message::Update(update) => Some(Self::Roster(update.participants)),
            _ => None,
        }
    }

    pub(in crate::groups) fn from_viewer(data: &[u8]) -> Option<Self> {
        match lk::SignalRequest::decode(data).ok()?.message? {
            signal_request::Message::Subscription(change) => Some(Self::Subscription(change)),
            _ => None,
        }
    }
}

/// The SFU announces an Available video. Only an explicit subscription
/// for this SID moves it to Watching. Unsubscribe returns to Available.
/// A replacement, unpublish or departure retires the old selection. Mute
/// keeps it. Audio subscriptions never authorize a screen upload.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Selection {
    Available,
    Watching,
}

struct Video {
    sid: String,
    screen: String,
    selection: Selection,
}

#[derive(Default)]
pub(in crate::groups) struct Screens(BTreeMap<String, Video>);

impl Screens {
    pub(in crate::groups) fn retire(&mut self, publisher: &str) {
        self.0.remove(publisher);
    }

    pub(in crate::groups) fn watching(&self, publisher: &str, id: &str) -> bool {
        self.0
            .get(publisher)
            .is_some_and(|video| video.screen == id && video.selection == Selection::Watching)
    }

    /// Return true only when a watch changes, so ordinary roster or audio
    /// updates don't cause another layout for everyone in the call.
    pub(in crate::groups) fn apply(&mut self, event: &LegacyEvent) -> bool {
        let mut changed = false;
        match event {
            LegacyEvent::Roster(people) => {
                for person in people {
                    let video = person
                        .tracks
                        .iter()
                        .find(|track| {
                            person.state() != lk::participant_info::State::Disconnected
                                && track.source() == lk::TrackSource::ScreenShare
                                && track.r#type() == lk::TrackType::Video
                                && !track.sid.is_empty()
                        })
                        .map(|track| {
                            // Native shares use the SFU SID. Browser shares have
                            // their own stable ID before an SFU sender exists.
                            let id = track
                                .name
                                .strip_prefix("clarity-screen-")
                                .or_else(|| track.name.strip_prefix("clarity-peer-"))
                                .unwrap_or(&track.sid);
                            Video {
                                sid: track.sid.clone(),
                                screen: format!("{}/{id}", person.identity),
                                selection: Selection::Available,
                            }
                        });
                    if let (Some(old), Some(next)) = (self.0.get(&person.identity), &video)
                        && old.sid == next.sid
                        && old.screen == next.screen
                    {
                        continue;
                    }
                    changed |= self
                        .0
                        .remove(&person.identity)
                        .is_some_and(|v| v.selection == Selection::Watching);
                    if let Some(video) = video {
                        self.0.insert(person.identity.clone(), video);
                    }
                }
            }
            LegacyEvent::Subscription(change) => {
                let next = if change.subscribe {
                    Selection::Watching
                } else {
                    Selection::Available
                };
                for sid in change.track_sids.iter().chain(
                    change
                        .participant_tracks
                        .iter()
                        .flat_map(|tracks| &tracks.track_sids),
                ) {
                    if let Some(video) = self.0.values_mut().find(|v| &v.sid == sid) {
                        changed |= video.selection != next;
                        video.selection = next;
                    }
                }
            }
        }
        changed
    }
}
