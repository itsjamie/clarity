use super::*;
use clarity_media::{ScreenSender, SourceConfig};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ShareStatus {
    Idle,
    Starting,
    Live,
    Paused,
    Stopping,
    Failed,
}

/// A user choice waits for publisher ICE. Announcing binds the SDP track
/// ID to its SFU acknowledgement. Offered waits for the matching answer.
/// Live and Paused retain the same track. A stop while negotiating gates
/// media and finishes that exchange before sending the removal offer.
/// Removing waits for its answer. Failure before announcement allows retry.
/// Transport retirement drops every source and never repeats the request.
#[derive(Default)]
pub(super) enum Share<T = ScreenSender> {
    #[default]
    Idle,
    Waiting(Box<SourceConfig>, bool),
    Announcing {
        cid: String,
        offer: String,
        track: Intent<T>,
        until: Instant,
    },
    Offered {
        sid: String,
        track: Intent<T>,
        until: Instant,
    },
    Live(String, T),
    Paused(String, T),
    Removing {
        until: Instant,
    },
}

pub(super) enum Intent<T> {
    Publish(T),
    Cancel(T),
}

impl<T> Share<T> {
    pub(super) fn status(&self) -> ShareStatus {
        match self {
            Self::Idle => ShareStatus::Idle,
            Self::Waiting(..)
            | Self::Announcing {
                track: Intent::Publish(_),
                ..
            }
            | Self::Offered {
                track: Intent::Publish(_),
                ..
            } => ShareStatus::Starting,
            Self::Live(..) => ShareStatus::Live,
            Self::Paused(..) => ShareStatus::Paused,
            _ => ShareStatus::Stopping,
        }
    }

    pub(super) fn owns(&self, id: &str) -> bool {
        matches!(self, Self::Live(sid, _) | Self::Paused(sid, _) | Self::Offered { sid, .. } if sid == id)
    }

    pub(super) fn expired(&self, now: Instant) -> bool {
        matches!(self,Self::Announcing{until,..}|Self::Offered{until,..}|Self::Removing{until} if now>=*until)
    }

    pub(super) fn published(&mut self, id: &str, sid: String) -> Result<String> {
        if !matches!(self,Self::Announcing{cid,..} if cid==id) || sid.is_empty() {
            return Err(INVALID);
        }
        let Self::Announcing {
            offer,
            track,
            until,
            ..
        } = std::mem::take(self)
        else {
            unreachable!()
        };
        *self = Self::Offered { sid, track, until };
        Ok(offer)
    }

    pub(super) fn answered(&mut self) -> Result<Option<T>> {
        match std::mem::take(self) {
            Self::Offered {
                sid,
                track: Intent::Publish(tx),
                ..
            } => *self = Self::Live(sid, tx),
            Self::Offered {
                track: Intent::Cancel(tx),
                ..
            } => return Ok(Some(tx)),
            Self::Removing { .. } => {}
            other => {
                *self = other;
                return Err(INVALID);
            }
        }
        Ok(None)
    }

    pub(super) fn pause(&mut self, paused: bool) -> Option<(&str, &T)> {
        *self = match (std::mem::take(self), paused) {
            (Self::Live(sid, tx), true) => Self::Paused(sid, tx),
            (Self::Paused(sid, tx), false) => Self::Live(sid, tx),
            (other, _) => {
                *self = other;
                return None;
            }
        };
        match self {
            Self::Paused(sid, tx) | Self::Live(sid, tx) => Some((sid, tx)),
            _ => unreachable!(),
        }
    }

    fn cancel(&mut self) -> Option<T> {
        *self = match std::mem::take(self) {
            Self::Waiting(..) => Self::Idle,
            Self::Announcing {
                cid,
                offer,
                track: Intent::Publish(tx),
                until,
            } => Self::Announcing {
                cid,
                offer,
                track: Intent::Cancel(tx),
                until,
            },
            Self::Offered {
                sid,
                track: Intent::Publish(tx),
                until,
            } => Self::Offered {
                sid,
                track: Intent::Cancel(tx),
                until,
            },
            Self::Paused(_, tx) | Self::Live(_, tx) => return Some(tx),
            state => state,
        };
        None
    }
}

impl Share {
    pub(super) fn lost(&self) -> bool {
        matches!(self, Self::Live(_,tx)|Self::Paused(_,tx) if tx.lost())
    }

    pub(super) async fn start(
        &mut self,
        socket: &mut Socket,
        publisher: &VoicePublisher,
    ) -> Result<ShareStatus> {
        let Self::Waiting(source, motion) = std::mem::take(self) else {
            return Err(INVALID);
        };
        let Ok((tx, offer)) = publisher.start_screen(*source, motion).await else {
            return Ok(ShareStatus::Failed);
        };
        let cid = offer
            .lines()
            .filter_map(|line| line.split_once("msid:clarity-screen "))
            .filter_map(|(_, id)| id.split_whitespace().next())
            .next_back()
            .ok_or("missing screen track")?
            .to_owned();
        send(
            socket,
            Out::AddTrack(lk::AddTrackRequest {
                cid: cid.clone(),
                name: "screen".into(),
                r#type: lk::TrackType::Video.into(),
                source: lk::TrackSource::ScreenShare.into(),
                ..Default::default()
            }),
        )
        .await?;
        *self = Self::Announcing {
            cid,
            offer,
            track: Intent::Publish(tx),
            until: Instant::now() + WAIT,
        };
        Ok(self.status())
    }

    pub(super) async fn remove(
        &mut self,
        socket: &mut Socket,
        publisher: &VoicePublisher,
        tx: ScreenSender,
    ) -> Result<()> {
        tx.pause(true);
        let sdp = publisher.remove_screen(tx).await.map_err(|_| LOST)?;
        *self = Self::Removing {
            until: Instant::now() + WAIT,
        };
        send_offer(socket, sdp).await
    }

    pub(super) async fn stop(
        &mut self,
        socket: &mut Socket,
        call: &mut Call<Box<Sender>>,
    ) -> Result<()> {
        if let Some(tx) = self.cancel() {
            self.remove(socket, &call.sender()?.media, tx).await?;
        } else if let Self::Announcing {
            track: Intent::Cancel(tx),
            ..
        }
        | Self::Offered {
            track: Intent::Cancel(tx),
            ..
        } = self
        {
            tx.pause(true);
        }
        Ok(())
    }
}

pub(super) async fn send_offer(socket: &mut Socket, sdp: String) -> Result<()> {
    send(
        socket,
        Out::Offer(lk::SessionDescription {
            r#type: "offer".into(),
            sdp,
            ..Default::default()
        }),
    )
    .await
}

#[cfg(test)]
mod tests {
    use super::*;

    fn announcing(until: Instant) -> Share<u8> {
        Share::Announcing {
            cid: "current".into(),
            offer: "sdp".into(),
            track: Intent::Publish(7),
            until,
        }
    }

    #[test]
    fn cancel_before_ice_discards_the_source() {
        let mut share = Share::<u8>::Waiting(Box::new(SourceConfig::Idle), false);
        assert_eq!(share.status(), ShareStatus::Starting);
        assert_eq!(share.cancel(), None);
        assert_eq!(share.status(), ShareStatus::Idle);
        assert!(share.answered().is_err());
        assert_eq!(share.pause(true), None);
    }

    #[test]
    fn only_a_matching_ack_and_answer_make_a_share_live() {
        let until = Instant::now() + WAIT;
        let mut share = announcing(until);
        assert!(!share.expired(Instant::now()));
        assert!(share.expired(until));
        assert!(share.published("old", "sid".into()).is_err());
        assert!(share.published("current", String::new()).is_err());
        assert_eq!(share.published("current", "sid".into()).unwrap(), "sdp");
        assert!(share.expired(until));
        assert_eq!(share.status(), ShareStatus::Starting);
        assert_eq!(share.answered().unwrap(), None);
        assert_eq!(share.status(), ShareStatus::Live);
        assert!(share.owns("sid"));
        assert!(!share.owns("old"));
        assert!(!share.expired(until));
        assert_eq!(share.pause(true), Some(("sid", &7)));
        assert_eq!(share.status(), ShareStatus::Paused);
        assert_eq!(share.pause(true), None);
        assert_eq!(share.pause(false), Some(("sid", &7)));
        assert_eq!(share.status(), ShareStatus::Live);
        assert_eq!(share.cancel(), Some(7));
    }

    #[test]
    fn stop_during_negotiation_never_flashes_live() {
        for early in [true, false] {
            let until = Instant::now();
            let mut share = announcing(until);
            if early {
                assert_eq!(share.cancel(), None);
                assert_eq!(share.status(), ShareStatus::Stopping);
            }
            share.published("current", "sid".into()).unwrap();
            assert_eq!(share.cancel(), None);
            assert_eq!(share.status(), ShareStatus::Stopping);
            assert_eq!(share.answered().unwrap(), Some(7));
            share = Share::Removing { until };
            assert!(share.expired(until));
            assert_eq!(share.status(), ShareStatus::Stopping);
            assert_eq!(share.answered().unwrap(), None);
            assert_eq!(share.status(), ShareStatus::Idle);
        }
    }
}
