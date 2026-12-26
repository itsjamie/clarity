//! The voice proxy already sees the watch and stop requests for each
//! published track. Only the screen owner can ask for these snapshots.
use clarity_protocol::ScreenAudience;
use livekit_protocol::{
    self as lk, signal_request::Message as Out, signal_response::Message as In,
};
use prost::Message as _;
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use tokio::sync::watch;

#[cfg(test)]
#[path = "screen_audience_test.rs"]
mod tests;

/// Idle until the SFU acknowledges a screen video. Publishing starts with
/// nobody watching. Only another seat in the same media room can subscribe
/// to that exact video. Stop, failed subscription or departure removes it.
/// Audio, duplicates and pause do nothing. Unpublishing returns to Idle.
/// A new track replaces all viewers. Dropping the publisher is terminal.
#[derive(Clone, Default, PartialEq, Eq)]
pub(super) enum Publication {
    #[default]
    Idle,
    Publishing(ScreenAudience),
}

impl Publication {
    fn publish(&mut self, video: String) -> bool {
        if video.is_empty() || matches!(self, Self::Publishing(screen) if screen.video == video) {
            return false;
        }
        *self = Self::Publishing(ScreenAudience {
            video,
            viewers: Vec::new(),
        });
        true
    }

    fn retire(&mut self, video: &str) -> bool {
        if matches!(self, Self::Publishing(screen) if screen.video == video) {
            *self = Self::Idle;
            return true;
        }
        false
    }

    fn watch(&mut self, viewer: &str, subscribe: bool, matches: impl FnOnce(&str) -> bool) -> bool {
        let Self::Publishing(screen) = self else {
            return false;
        };
        if !matches(&screen.video) {
            return false;
        }
        match (
            subscribe,
            screen
                .viewers
                .binary_search_by(|id| id.as_str().cmp(viewer)),
        ) {
            (true, Err(i)) => screen.viewers.insert(i, viewer.to_owned()),
            (false, Ok(i)) => {
                screen.viewers.remove(i);
            }
            _ => return false,
        }
        true
    }
}

/// IDs come only from the upstream Join, never from a client or a display name.
#[derive(Clone, Eq, Hash, PartialEq)]
struct Seat {
    room: String,
    sid: String,
}

#[derive(Clone, Default)]
pub(in crate::groups) struct Audiences(Arc<Mutex<HashMap<Seat, watch::Sender<Publication>>>>);

/// One connection waits for the trusted Join, then stays bound to that
/// room and participant. No later Join can replace them. Leaving drops
/// both directions. Only opt-in connections register a publisher.
enum Binding {
    Waiting,
    Joined(Seat),
}

impl Binding {
    fn join(&mut self, join: lk::JoinResponse) -> Option<Seat> {
        let Self::Waiting = self else { return None };
        let room = join.room?.sid;
        let sid = join.participant?.sid;
        if room.is_empty() || sid.is_empty() {
            return None;
        }
        let seat = Seat { room, sid };
        *self = Self::Joined(seat.clone());
        Some(seat)
    }
}

pub(super) struct Feed {
    all: Audiences,
    reports: bool,
    binding: Binding,
    own: watch::Sender<Publication>,
}

impl Audiences {
    pub(super) fn open(&self, reports: bool) -> (Feed, watch::Receiver<Publication>) {
        let (own, receiver) = watch::channel(Publication::Idle);
        let feed = Feed {
            all: self.clone(),
            binding: Binding::Waiting,
            reports,
            own,
        };
        (feed, receiver)
    }
}

impl Feed {
    fn other_screens(&self, subscribe: bool, matches: impl Fn(&str) -> bool) {
        let Binding::Joined(me) = &self.binding else {
            return;
        };
        let publishers = self.all.0.lock().expect("screen audiences");
        for (who, tx) in publishers.iter() {
            if who.room == me.room && who.sid != me.sid {
                tx.send_if_modified(|video| video.watch(&me.sid, subscribe, &matches));
            }
        }
    }

    pub(super) fn observe_viewer(&self, data: &[u8]) {
        if let Some(Out::Subscription(change)) =
            lk::SignalRequest::decode(data).ok().and_then(|s| s.message)
        {
            self.other_screens(change.subscribe, |video| {
                change
                    .track_sids
                    .iter()
                    .chain(change.participant_tracks.iter().flat_map(|p| &p.track_sids))
                    .any(|id| id == video)
            });
        }
    }

    pub(super) fn observe_server(&mut self, data: &[u8]) {
        let Some(message) = lk::SignalResponse::decode(data)
            .ok()
            .and_then(|s| s.message)
        else {
            return;
        };
        match message {
            In::Join(join) => {
                if let Some(seat) = self.binding.join(join)
                    && self.reports
                {
                    self.all
                        .0
                        .lock()
                        .expect("screen audiences")
                        .insert(seat, self.own.clone());
                }
            }
            In::TrackPublished(track)
                if self.reports && matches!(self.binding, Binding::Joined(_)) =>
            {
                if let Some(info) = track.track
                    && info.source() == lk::TrackSource::ScreenShare
                    && info.r#type() == lk::TrackType::Video
                {
                    self.own.send_if_modified(|p| p.publish(info.sid));
                }
            }
            In::TrackUnpublished(track) => {
                self.own.send_if_modified(|p| p.retire(&track.track_sid));
            }
            In::SubscriptionResponse(reply) if reply.err != 0 => {
                self.other_screens(false, |id| id == reply.track_sid);
            }
            _ => {}
        }
    }
}

impl Drop for Feed {
    fn drop(&mut self) {
        if let Binding::Joined(seat) = &self.binding {
            let mut all = self.all.0.lock().expect("screen audiences");
            if all.get(seat).is_some_and(|tx| tx.same_channel(&self.own)) {
                all.remove(seat);
            }
            drop(all);
            self.other_screens(false, |_| true);
        }
    }
}
