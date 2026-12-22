use super::*;
use crate::audio_apps::{self, AudioApplication, DefaultAudioDecision, NoAudioReason};
use clarity_media::{ScreenSender, SourceConfig, VideoCodecId};
use std::{future::Future, pin::Pin};

/// A group share may include one selected playback stream. Whole-system
/// audio would include the call itself. TestTone requires synthetic video.
pub enum ShareAudio {
    Off,
    Application(AudioApplication),
    TestTone,
}

/// Discover streams eligible for group sharing. This inspects the local
/// audio graph synchronously. None means discovery was unavailable.
pub fn share_applications() -> Option<Vec<AudioApplication>> {
    #[cfg(windows)]
    if !crate::supports_process_loopback() {
        return None;
    }
    let executable = std::env::current_exe().ok()?;
    let name = executable.file_name().and_then(|n| n.to_str())?;
    let mut excluded = audio_apps::default_excluded();
    // On Windows the exclusion also checks every descendant of a
    // candidate process, so an ancestor of this call is ineligible.
    excluded.extend(["clarity".to_owned(), name.to_owned()]);
    match audio_apps::default_audio_exclusion(&excluded) {
        DefaultAudioDecision::Share(mut apps) => {
            apps.retain(|app| {
                app.serial != 0 && app.binary.as_ref().is_some_and(|b| !b.is_empty())
            });
            Some(apps)
        }
        DefaultAudioDecision::NoAudio(NoAudioReason::GraphUnreadable(_)) => None,
        DefaultAudioDecision::NoAudio(_) => Some(Vec::new()),
    }
}

/// The serial and program identify a stream. Its label can change, for
/// example when a player starts the next song.
fn checked_target(
    app: AudioApplication,
    snapshot: Option<Vec<AudioApplication>>,
) -> Option<String> {
    snapshot
        .is_some_and(|apps| {
            apps.iter()
                .any(|a| a.serial == app.serial && a.binary == app.binary)
        })
        .then(|| app.serial.to_string())
}

impl ShareAudio {
    async fn target(self, source: &SourceConfig) -> Result<Option<String>> {
        match (self, source) {
            (Self::Off, _) => Ok(None),
            (Self::TestTone, SourceConfig::Synthetic(_)) => Ok(Some("test-tone".into())),
            (Self::Application(app), SourceConfig::Screen(_)) => {
                // Admission and publisher ICE can outlive a process. Check
                // the selection again immediately before opening capture.
                let check =
                    tokio::task::spawn_blocking(move || checked_target(app, share_applications()));
                let target = timeout(Duration::from_secs(3), check)
                    .await
                    .ok()
                    .and_then(|result| result.ok())
                    .flatten()
                    .ok_or(INVALID)?;
                Ok(Some(target))
            }
            _ => Err(INVALID),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ShareStatus {
    Idle,
    Starting,
    Live(VideoCodecId),
    Paused(VideoCodecId),
    Stopping,
    Failed,
}

/// Announce video first. Its acknowledgement either completes registration
/// or supplies the video SID to retain while announcing sound. Only the
/// current CID advances either step. The pair shares a single SDP offer.
pub(super) enum Pending {
    Video { cid: String, sound: Option<String> },
    Sound { cid: String, video: String },
}

impl Pending {
    fn request(&self, codec: VideoCodecId) -> Out {
        let (cid, name, kind, source) = match self {
            Self::Video { cid, .. } => (
                cid,
                "screen",
                lk::TrackType::Video,
                lk::TrackSource::ScreenShare,
            ),
            Self::Sound { cid, .. } => (
                cid,
                "screen-audio",
                lk::TrackType::Audio,
                lk::TrackSource::ScreenShareAudio,
            ),
        };
        Out::AddTrack(lk::AddTrackRequest {
            cid: cid.clone(),
            name: name.into(),
            r#type: kind.into(),
            source: source.into(),
            disable_red: kind == lk::TrackType::Audio,
            simulcast_codecs: if kind == lk::TrackType::Video {
                vec![lk::SimulcastCodec {
                    cid: cid.clone(),
                    codec: codec.id().into(),
                    ..Default::default()
                }]
            } else {
                Vec::new()
            },
            ..Default::default()
        })
    }
}

#[derive(Debug, PartialEq, Eq)]
pub(super) struct Tracks {
    codec: VideoCodecId,
    video: String,
    sound: Option<String>,
}

impl Tracks {
    pub(super) fn ids(&self) -> impl Iterator<Item = &str> {
        std::iter::once(self.video.as_str()).chain(self.sound.as_deref())
    }
}

/// A capture with its first packets and the offer that announces it.
pub(super) struct Prepared<T> {
    sender: T,
    codec: VideoCodecId,
    pending: Pending,
    offer: String,
}

/// Opening a source and its encoder can take many seconds. The call loop
/// polls this beside its other input. None means the capture failed.
pub(super) type Job<T> = Pin<Box<dyn Future<Output = Option<Prepared<T>>> + Send>>;

/// A user choice waits for publisher ICE. Preparing opens the capture while
/// the call keeps running. It enters Announcing, or Idle if the capture
/// failed. A stop meanwhile takes effect once the capture settles.
/// Announcing binds the SDP track
/// ID to its SFU acknowledgement. Offered waits for the matching answer.
/// Only entry into Live releases the buffered first RTP packets.
/// Live and Paused retain the same track. A stop while negotiating gates
/// media and finishes that exchange before sending the removal offer.
/// Removing waits for its answer. Failure before announcement allows retry.
/// Transport retirement drops every source and never repeats the request.
#[derive(Default)]
pub(super) enum Share<T = ScreenSender> {
    #[default]
    Idle,
    Waiting(Box<SourceConfig>, bool, ShareAudio, ScreenEncoding),
    Preparing(Intent<Job<T>>),
    Announcing {
        codec: VideoCodecId,
        pending: Pending,
        offer: String,
        track: Intent<T>,
        until: Instant,
    },
    Offered {
        sid: Tracks,
        track: Intent<T>,
        until: Instant,
    },
    Live(Tracks, T),
    Paused(Tracks, T),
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
            | Self::Preparing(Intent::Publish(_))
            | Self::Announcing {
                track: Intent::Publish(_),
                ..
            }
            | Self::Offered {
                track: Intent::Publish(_),
                ..
            } => ShareStatus::Starting,
            Self::Live(ids, _) => ShareStatus::Live(ids.codec),
            Self::Paused(ids, _) => ShareStatus::Paused(ids.codec),
            _ => ShareStatus::Stopping,
        }
    }

    pub(super) fn owns(&self, id: &str) -> bool {
        matches!(self, Self::Live(sid, _) | Self::Paused(sid, _) | Self::Offered { sid, .. } if sid.ids().any(|value| value == id))
            || matches!(self, Self::Announcing { pending: Pending::Sound {video,..}, .. } if video == id)
    }

    pub(super) fn expired(&self, now: Instant) -> bool {
        matches!(self, Self::Announcing { until, .. } | Self::Offered { until, .. } | Self::Removing { until } if now >= *until)
    }

    /// Resolve once the capture settles. Safe to drop and call again.
    pub(super) async fn prepared(&mut self) -> Option<Prepared<T>> {
        match self {
            Self::Preparing(Intent::Publish(job) | Intent::Cancel(job)) => job.await,
            _ => std::future::pending().await,
        }
    }

    /// Announce a capture that opened. A cancelled one is announced too, so
    /// its offer finishes before the removal offer.
    pub(super) fn settled(
        &mut self,
        result: Option<Prepared<T>>,
        now: Instant,
    ) -> Result<(Option<Out>, ShareStatus)> {
        let Self::Preparing(intent) = std::mem::take(self) else {
            return Err(INVALID);
        };
        let Some(Prepared {
            sender,
            codec,
            pending,
            offer,
        }) = result
        else {
            let status = match intent {
                Intent::Publish(_) => ShareStatus::Failed,
                Intent::Cancel(_) => ShareStatus::Idle,
            };
            return Ok((None, status));
        };
        let request = pending.request(codec);
        *self = Self::Announcing {
            codec,
            pending,
            offer,
            track: match intent {
                Intent::Publish(_) => Intent::Publish(sender),
                Intent::Cancel(_) => Intent::Cancel(sender),
            },
            until: now + WAIT,
        };
        Ok((Some(request), self.status()))
    }

    pub(super) fn published(&mut self, id: &str, sid: String) -> Result<Out> {
        let Self::Announcing { pending, codec, .. } = self else {
            return Err(INVALID);
        };
        if sid.is_empty() {
            return Err(INVALID);
        }
        let tracks = match pending {
            Pending::Video { cid, sound } if cid == id => {
                if let Some(cid) = sound.take() {
                    *pending = Pending::Sound { cid, video: sid };
                    return Ok(pending.request(*codec));
                }
                Tracks {
                    codec: *codec,
                    video: sid,
                    sound: None,
                }
            }
            Pending::Sound { cid, video } if cid == id && video != &sid => Tracks {
                codec: *codec,
                video: std::mem::take(video),
                sound: Some(sid),
            },
            _ => return Err(INVALID),
        };
        let Self::Announcing {
            offer,
            track,
            until,
            ..
        } = std::mem::take(self)
        else {
            unreachable!()
        };
        *self = Self::Offered {
            sid: tracks,
            track,
            until,
        };
        Ok(offer_packet(offer))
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

    pub(super) fn pause(&mut self, paused: bool) -> Option<(&Tracks, &T)> {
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
            Self::Preparing(Intent::Publish(job)) => Self::Preparing(Intent::Cancel(job)),
            Self::Announcing {
                pending,
                codec,
                offer,
                track: Intent::Publish(tx),
                until,
            } => Self::Announcing {
                pending,
                codec,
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

    pub(super) fn start(&mut self, publisher: &Arc<VoicePublisher>) -> Result<ShareStatus> {
        let Self::Waiting(source, motion, audio, encoding) = std::mem::take(self) else {
            return Err(INVALID);
        };
        let publisher = publisher.clone();
        *self = Self::Preparing(Intent::Publish(Box::pin(async move {
            let encoder = encoding.prepare(motion).await.ok()?;
            let audio = audio.target(&source).await.ok()?;
            let with_sound = audio.is_some();
            let (sender, offer) = publisher.start_screen(*source, audio, encoder).await.ok()?;
            let track = |prefix: &str| {
                offer
                    .lines()
                    .filter_map(|line| line.split_once(prefix))
                    .filter_map(|(_, id)| id.split_whitespace().next())
                    .next_back()
                    .map(str::to_owned)
            };
            let sound = if with_sound {
                Some(track("msid:clarity-sound ")?)
            } else {
                None
            };
            Some(Prepared {
                codec: sender.codec(),
                pending: Pending::Video {
                    cid: track("msid:clarity-screen ")?,
                    sound,
                },
                sender,
                offer,
            })
        })));
        Ok(self.status())
    }

    pub(super) async fn announce(
        &mut self,
        socket: &mut Socket,
        result: Option<Prepared<ScreenSender>>,
    ) -> Result<ShareStatus> {
        let (request, status) = self.settled(result, Instant::now())?;
        if let Self::Announcing {
            track: Intent::Cancel(tx),
            ..
        } = self
        {
            tx.pause(true);
        }
        if let Some(request) = request {
            send(socket, request).await?;
        }
        Ok(status)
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

fn offer_packet(sdp: String) -> Out {
    Out::Offer(lk::SessionDescription {
        r#type: "offer".into(),
        sdp,
        ..Default::default()
    })
}

pub(super) async fn send_offer(socket: &mut Socket, sdp: String) -> Result<()> {
    send(socket, offer_packet(sdp)).await
}

#[cfg(test)]
mod tests {
    use super::*;

    fn application() -> AudioApplication {
        AudioApplication {
            serial: 42,
            binary: Some("media".into()),
            label: "Music".into(),
        }
    }

    #[tokio::test]
    async fn synthetic_capture_never_opens_real_application_audio() {
        let source = SourceConfig::Synthetic(crate::SyntheticSource {
            width: 640,
            height: 360,
            frame_rate: 15,
        });
        assert_eq!(ShareAudio::Off.target(&source).await.unwrap(), None);
        assert!(
            ShareAudio::Application(application())
                .target(&source)
                .await
                .is_err()
        );
        assert_eq!(
            ShareAudio::TestTone
                .target(&source)
                .await
                .unwrap()
                .as_deref(),
            Some("test-tone")
        );
        assert!(
            ShareAudio::TestTone
                .target(&SourceConfig::Idle)
                .await
                .is_err()
        );
    }

    #[test]
    fn vanished_or_reassigned_stream_prevents_submission() {
        assert!(checked_target(application(), None).is_none());
        assert!(checked_target(application(), Some(vec![])).is_none());
        let mut different = application();
        different.binary = Some("other".into());
        assert!(checked_target(application(), Some(vec![different])).is_none());
        assert_eq!(
            checked_target(application(), Some(vec![application()])).unwrap(),
            "42"
        );
    }

    #[test]
    fn a_renamed_stream_can_still_be_shared() {
        let mut renamed = application();
        renamed.label = "Next song".into();
        assert_eq!(
            checked_target(application(), Some(vec![renamed])).as_deref(),
            Some("42")
        );
    }

    fn announcing(until: Instant) -> Share<u8> {
        Share::Announcing {
            codec: VideoCodecId::Vp8,
            pending: Pending::Video {
                cid: "current".into(),
                sound: None,
            },
            offer: "sdp".into(),
            track: Intent::Publish(7),
            until,
        }
    }

    #[test]
    fn cancel_before_ice_discards_the_source() {
        let mut share = Share::<u8>::Waiting(
            Box::new(SourceConfig::Idle),
            false,
            ShareAudio::Off,
            ScreenEncoding::Auto,
        );
        assert_eq!(share.status(), ShareStatus::Starting);
        assert_eq!(share.cancel(), None);
        assert_eq!(share.status(), ShareStatus::Idle);
        assert!(share.answered().is_err());
        assert_eq!(share.pause(true), None);
    }

    fn preparing(job: Job<u8>) -> Share<u8> {
        Share::Preparing(Intent::Publish(job))
    }

    fn opened() -> Option<Prepared<u8>> {
        Some(Prepared {
            sender: 7,
            codec: VideoCodecId::Vp8,
            pending: Pending::Video {
                cid: "current".into(),
                sound: None,
            },
            offer: "sdp".into(),
        })
    }

    #[tokio::test]
    async fn a_slow_capture_leaves_the_call_free_and_can_be_polled_again() {
        let (open, ready) = tokio::sync::oneshot::channel::<()>();
        let mut share = preparing(Box::pin(async move {
            ready.await.ok()?;
            opened()
        }));
        // Another input wins the first poll without losing the capture.
        tokio::select! {
            biased;
            _ = share.prepared() => panic!("the capture is still opening"),
            _ = std::future::ready(()) => {}
        }
        assert_eq!(share.status(), ShareStatus::Starting);
        assert!(share.answered().is_err());
        assert_eq!(share.pause(true), None);
        open.send(()).unwrap();
        let result = share.prepared().await;
        let now = Instant::now();
        let (request, status) = share.settled(result, now).unwrap();
        assert!(matches!(request, Some(Out::AddTrack(track)) if track.cid == "current"));
        assert_eq!(status, ShareStatus::Starting);
        assert!(!share.expired(now));
        assert!(share.expired(now + WAIT));
        assert!(share.settled(None, now).is_err());
        assert!(
            tokio::time::timeout(Duration::from_millis(10), Share::<u8>::Idle.prepared())
                .await
                .is_err()
        );
    }

    #[test]
    fn a_capture_that_fails_to_open_returns_to_idle() {
        for (cancel, expected) in [(false, ShareStatus::Failed), (true, ShareStatus::Idle)] {
            let mut share = preparing(Box::pin(std::future::pending()));
            if cancel {
                assert_eq!(share.cancel(), None);
            }
            let (request, status) = share.settled(None, Instant::now()).unwrap();
            assert!(request.is_none());
            assert_eq!(status, expected);
            assert!(matches!(share, Share::Idle));
        }
    }

    #[test]
    fn stopping_while_the_capture_opens_finishes_its_offer_silently() {
        let mut share = preparing(Box::pin(std::future::pending()));
        assert_eq!(share.cancel(), None);
        assert_eq!(share.status(), ShareStatus::Stopping);
        assert_eq!(share.cancel(), None);
        assert_eq!(share.status(), ShareStatus::Stopping);
        let (request, status) = share.settled(opened(), Instant::now()).unwrap();
        assert!(request.is_some());
        assert_eq!(status, ShareStatus::Stopping);
        share.published("current", "sid".into()).unwrap();
        assert_eq!(share.answered().unwrap(), Some(7));
    }

    #[test]
    fn only_a_matching_ack_and_answer_make_a_share_live() {
        let until = Instant::now() + WAIT;
        let mut share = announcing(until);
        assert!(!share.expired(Instant::now()));
        assert!(share.expired(until));
        assert!(share.published("old", "sid".into()).is_err());
        assert!(share.published("current", String::new()).is_err());
        assert!(
            matches!(share.published("current", "sid".into()).unwrap(), Out::Offer(packet) if packet.sdp == "sdp")
        );
        assert!(share.expired(until));
        assert_eq!(share.status(), ShareStatus::Starting);
        assert_eq!(share.answered().unwrap(), None);
        assert_eq!(share.status(), ShareStatus::Live(VideoCodecId::Vp8));
        assert!(share.owns("sid"));
        assert!(!share.owns("old"));
        assert!(!share.expired(until));
        assert_eq!(
            share.pause(true),
            Some((
                &Tracks {
                    codec: VideoCodecId::Vp8,
                    video: "sid".into(),
                    sound: None
                },
                &7
            ))
        );
        assert_eq!(share.status(), ShareStatus::Paused(VideoCodecId::Vp8));
        assert_eq!(share.pause(true), None);
        assert_eq!(
            share.pause(false),
            Some((
                &Tracks {
                    codec: VideoCodecId::Vp8,
                    video: "sid".into(),
                    sound: None
                },
                &7
            ))
        );
        assert_eq!(share.status(), ShareStatus::Live(VideoCodecId::Vp8));
        assert_eq!(share.cancel(), Some(7));
    }

    #[test]
    fn screen_sound_requires_both_acknowledgements_for_one_offer() {
        for cancel in [false, true] {
            let until = Instant::now() + WAIT;
            let mut share = Share::Announcing {
                codec: VideoCodecId::Vp8,
                pending: Pending::Video {
                    cid: "v".into(),
                    sound: Some("a".into()),
                },
                offer: "combined".into(),
                track: Intent::Publish(7),
                until,
            };
            assert!(share.published("a", "early".into()).is_err());
            let Out::AddTrack(sound) = share.published("v", "video".into()).unwrap() else {
                panic!("sound must be announced before SDP");
            };
            assert_eq!(sound.cid, "a");
            assert_eq!(sound.source(), lk::TrackSource::ScreenShareAudio);
            assert_eq!(sound.r#type(), lk::TrackType::Audio);
            assert!(share.owns("video"));
            assert!(share.expired(until));
            assert!(share.published("v", "video".into()).is_err());
            assert!(share.published("a", "video".into()).is_err());
            if cancel {
                assert_eq!(share.cancel(), None);
            }
            assert!(
                matches!(share.published("a", "audio".into()).unwrap(), Out::Offer(packet) if packet.sdp == "combined")
            );
            assert!(share.owns("audio"));
            if cancel {
                assert_eq!(share.status(), ShareStatus::Stopping);
                assert_eq!(share.answered().unwrap(), Some(7));
            } else {
                assert_eq!(share.answered().unwrap(), None);
                for paused in [true, false] {
                    let (tracks, _) = share.pause(paused).unwrap();
                    assert_eq!(tracks.ids().collect::<Vec<_>>(), ["video", "audio"]);
                }
                assert_eq!(share.cancel(), Some(7));
            }
        }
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
