use super::*;
use crate::audio_apps::{self, AudioApplication, DefaultAudioDecision, NoAudioReason};
use clarity_media::{
    ScreenSender, ScreenSource, ScreenTracks, SoundChange, SourceConfig, VideoCodecId,
};
use std::{future::Future, pin::Pin};

/// A group share may include one selected playback stream. Whole-system
/// audio would include the call itself. TestTone requires synthetic video.
pub enum ShareAudio {
    Off,
    Application(AudioApplication),
    TestTone,
}

/// The chosen sound cannot be captured any more.
#[derive(Debug)]
pub struct SoundGone;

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

/// What to capture, if the chosen app still plays.
fn checked_target(
    app: AudioApplication,
    snapshot: Option<Vec<AudioApplication>>,
) -> Option<String> {
    snapshot
        .is_some_and(|apps| apps.iter().any(|it| it.same_stream(&app)))
        .then(|| app.serial.to_string())
}

fn captures_a_screen(source: &SourceConfig) -> bool {
    match source {
        SourceConfig::Screen(_) => true,
        SourceConfig::Previewed(source, _) => captures_a_screen(source),
        SourceConfig::Synthetic(_) | SourceConfig::Idle => false,
    }
}

impl ShareAudio {
    /// The sound for a recording of this source, as [`Recorder::screen`](clarity_media::Recorder)
    /// wants it. Ask right before that, because an app can end at any time.
    pub async fn for_recording(
        self,
        source: &SourceConfig,
    ) -> std::result::Result<Option<String>, SoundGone> {
        self.target(source).await.map_err(|_| SoundGone)
    }

    async fn target(self, source: &SourceConfig) -> Result<Option<String>> {
        match (self, source) {
            (Self::Off, _) => Ok(None),
            (Self::TestTone, SourceConfig::Synthetic(_)) => Ok(Some("test-tone".into())),
            (Self::Application(app), source) if captures_a_screen(source) => {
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
    /// Another source is on its way to the people who watch. They have what
    /// they had, live or paused, until it is there.
    Changing(VideoCodecId),
    Stopping,
    Failed,
}

/// What a status alone does not say.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ShareNotice {
    /// The next source did not open. The share goes on as it was.
    NotChanged,
    /// The display, window or app is gone, and the share ends with it.
    SourceGone,
}

/// What somebody chose to share, and how.
pub(super) struct Request {
    pub(super) source: Box<SourceConfig>,
    pub(super) motion: bool,
    pub(super) audio: ShareAudio,
    pub(super) encoding: ScreenEncoding,
}

/// How a share is encoded, and what was asked for. A track keeps its codec.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Format {
    codec: VideoCodecId,
    asked: ScreenEncoding,
}

impl Format {
    /// Whether another source can go on the same track.
    fn fits(self, asked: ScreenEncoding) -> bool {
        asked == self.asked || asked == ScreenEncoding::Vp8 && self.codec == VideoCodecId::Vp8
    }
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
        let mut track = lk::AddTrackRequest {
            cid: cid.clone(),
            name: name.into(),
            r#type: kind.into(),
            source: source.into(),
            ..Default::default()
        };
        if kind == lk::TrackType::Video {
            // LiveKit maps subscriptions to advertised spatial layers.
            // Without one it reports OFF even when a viewer selects this
            // single-encoding track before the first packet.
            track.layers.push(lk::VideoLayer {
                quality: lk::VideoQuality::High.into(),
                ..Default::default()
            });
            track.simulcast_codecs = vec![lk::SimulcastCodec {
                cid: cid.clone(),
                codec: codec.id().into(),
                ..Default::default()
            }];
        } else {
            track.disable_red = true;
            // For clients that ask for stereo only where a track says so.
            let features = [
                lk::AudioTrackFeature::TfStereo,
                lk::AudioTrackFeature::TfNoDtx,
            ];
            track.audio_features = features.map(Into::into).to_vec();
        }
        Out::AddTrack(track)
    }
}

/// The sound of a share. Silent keeps the track of a source that had sound
/// for the next one that has.
#[derive(Debug, Default, PartialEq, Eq)]
enum Sound {
    #[default]
    None,
    Heard(String),
    Silent(String),
}

#[derive(Debug, PartialEq, Eq)]
pub(super) struct Tracks {
    format: Format,
    video: String,
    sound: Sound,
}

fn mute(sid: &str, muted: bool) -> Out {
    Out::Mute(lk::MuteTrackRequest {
        sid: sid.into(),
        muted,
    })
}

impl Tracks {
    fn has(&self, id: &str) -> bool {
        self.video == id
            || matches!(&self.sound, Sound::Heard(sid) | Sound::Silent(sid) if sid == id)
    }

    /// Tell the server that the share pauses or goes on, or what a change of
    /// source left. Viewers take muted sound beside a picture for no sound,
    /// so the sound comes back before the picture and goes after it.
    pub(super) fn mutes(&self, paused: bool) -> Vec<Out> {
        let mut requests = vec![mute(&self.video, paused)];
        match &self.sound {
            Sound::None => {}
            Sound::Heard(sid) => requests.push(mute(sid, paused)),
            Sound::Silent(sid) => requests.push(mute(sid, true)),
        }
        if !paused {
            requests.reverse();
        }
        requests
    }
}

/// A capture with its first packets and the offer that announces it.
pub(super) struct Prepared<T> {
    sender: T,
    format: Format,
    pending: Pending,
    offer: String,
}

/// Opening a source and its encoder can take many seconds. The call loop
/// polls this beside its other input. None means it did not open.
pub(super) type Job<T> = Pin<Box<dyn Future<Output = Option<T>> + Send>>;

/// The end of the job that a share waited for.
pub(super) enum Opened<T, S> {
    First(Option<Prepared<T>>),
    Next(Option<S>),
}

/// This app's screen in one call. `T` sends it and `S` is another source
/// for the same tracks.
///
/// ```text
/// Idle           --share-->                Waiting
/// Waiting        --publisher connected-->  Preparing
/// Preparing      --opened-->               Announcing
/// Preparing      --not opened-->           Idle, and the user can try again
/// Announcing     --tracks acknowledged-->  Offered
/// Offered        --answered-->             Live
/// Live           --pause-->                Paused, and back with resume
/// Live | Paused  --share, same codec-->    Changing
/// Changing       --opened-->               Live, or Announcing for a first sound
/// Changing       --not opened-->           what it was before
/// Live | Paused  --share, other codec-->   Removing, then Waiting
/// Live | Paused | Changing  --stop-->      Removing
/// Waiting        --stop-->                 Idle
/// Preparing      --stop-->                 Abandoned, until the job is done
/// Removing       --answered-->             Idle, or Waiting for the next share
/// ```
///
/// - Live, Paused and Changing keep their tracks, so people who watch go on
///   watching. A track keeps its codec, so another codec needs a new share.
/// - Changing leaves the share alone until the next source delivers. A lost
///   source counts again once it is back in Live or Paused. What opens is
///   shown, also when the share was paused.
/// - Announcing binds a track to its acknowledgement, and Offered waits for
///   the matching answer. Live releases media only for a matching video
///   subscription. The preview remains local while nobody watches.
/// - Only one offer is open at a time. A stop during it shuts the gates,
///   finishes the exchange and then sends the removal offer.
/// - A lost transport drops every source and never repeats the request.
#[derive(Default)]
pub(super) enum Share<T = ScreenSender, S = ScreenSource> {
    #[default]
    Idle,
    Waiting(Request),
    Preparing(Job<Prepared<T>>),
    Abandoned(Job<Prepared<T>>),
    Announcing {
        format: Format,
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
    Changing {
        sid: Tracks,
        track: Before<T>,
        next: Job<S>,
    },
    Removing {
        until: Instant,
        next: Option<Request>,
    },
}

/// What an open offer is for.
pub(super) enum Intent<T> {
    Publish(T),
    /// The picture is on already. Only its sound is new.
    AddSound(T),
    Cancel(T),
}

/// What people see while the next source opens.
pub(super) enum Before<T> {
    Live(T),
    Paused(T),
}

/// What a request to share needs beyond the state it left behind.
pub(super) enum Need<T> {
    Nothing,
    /// The share has to be removed before this can start.
    Removal(T, Request),
}

impl<T, S> Share<T, S> {
    pub(super) fn status(&self) -> ShareStatus {
        match self {
            Self::Idle => ShareStatus::Idle,
            Self::Waiting(_)
            | Self::Preparing(_)
            | Self::Announcing {
                track: Intent::Publish(_),
                ..
            }
            | Self::Offered {
                track: Intent::Publish(_),
                ..
            }
            | Self::Removing { next: Some(_), .. } => ShareStatus::Starting,
            Self::Live(sid, _) => ShareStatus::Live(sid.format.codec),
            Self::Paused(sid, _) => ShareStatus::Paused(sid.format.codec),
            Self::Changing { sid, .. }
            | Self::Offered {
                sid,
                track: Intent::AddSound(_),
                ..
            } => ShareStatus::Changing(sid.format.codec),
            Self::Announcing {
                format,
                track: Intent::AddSound(_),
                ..
            } => ShareStatus::Changing(format.codec),
            Self::Abandoned(_)
            | Self::Announcing {
                track: Intent::Cancel(_),
                ..
            }
            | Self::Offered {
                track: Intent::Cancel(_),
                ..
            }
            | Self::Removing { next: None, .. } => ShareStatus::Stopping,
        }
    }

    /// Only these states carry a negotiated, unpaused video. A source
    /// change and the addition of sound keep the original video SID.
    pub(super) fn live_sender(&self) -> Option<&T> {
        match self {
            Self::Live(_, sender)
            | Self::Changing {
                track: Before::Live(sender),
                ..
            }
            | Self::Announcing {
                track: Intent::AddSound(sender),
                ..
            }
            | Self::Offered {
                track: Intent::AddSound(sender),
                ..
            } => Some(sender),
            _ => None,
        }
    }

    /// Keep the same watch while changing sources or adding sound. Pending
    /// first publications and retiring captures never authorize a sender.
    pub(super) fn peer_screen(&self) -> clarity_protocol::CallScreen {
        use clarity_protocol::CallScreen;
        let (tracks, paused) = match self {
            Self::Live(tracks, _) => (tracks, false),
            Self::Paused(tracks, _) => (tracks, true),
            Self::Changing { sid, track, .. } => (sid, matches!(track, Before::Paused(_))),
            Self::Announcing {
                pending: Pending::Sound { video, .. },
                track: Intent::AddSound(_),
                ..
            } => {
                return CallScreen::Live {
                    id: video.clone(),
                    sound: false,
                };
            }
            Self::Offered {
                sid,
                track: Intent::AddSound(_),
                ..
            } => (sid, false),
            _ => return CallScreen::Off,
        };
        let id = tracks.video.clone();
        let sound = matches!(tracks.sound, Sound::Heard(_));
        if paused {
            CallScreen::Paused { id, sound }
        } else {
            CallScreen::Live { id, sound }
        }
    }

    /// Subscription feedback can race the first SDP answer. Remember it
    /// for this video. Only live_sender() can release a legacy upload.
    pub(super) fn video_sid(&self) -> Option<&str> {
        match self {
            Self::Live(sid, _)
            | Self::Paused(sid, _)
            | Self::Changing { sid, .. }
            | Self::Offered {
                sid,
                track: Intent::Publish(_) | Intent::AddSound(_),
                ..
            } => Some(&sid.video),
            Self::Announcing {
                pending: Pending::Sound { video, .. },
                track: Intent::Publish(_) | Intent::AddSound(_),
                ..
            } => Some(video),
            _ => None,
        }
    }

    pub(super) fn owns(&self, id: &str) -> bool {
        match self {
            Self::Live(sid, _)
            | Self::Paused(sid, _)
            | Self::Changing { sid, .. }
            | Self::Offered { sid, .. } => sid.has(id),
            Self::Announcing {
                pending: Pending::Sound { video, .. },
                ..
            } => video == id,
            _ => false,
        }
    }

    pub(super) fn expired(&self, now: Instant) -> bool {
        matches!(self, Self::Announcing { until, .. } | Self::Offered { until, .. } | Self::Removing { until, .. } if now >= *until)
    }

    /// Resolve once the source that opens has settled. Safe to drop and call
    /// again.
    pub(super) async fn opened(&mut self) -> Opened<T, S> {
        match self {
            Self::Preparing(job) | Self::Abandoned(job) => Opened::First(job.await),
            Self::Changing { next, .. } => Opened::Next(next.await),
            _ => std::future::pending().await,
        }
    }

    /// Share this instead of what is shared now. `open` starts on it beside
    /// the share, which goes on. A share on its way out makes room first, and
    /// one that is still opening has its source already.
    pub(super) fn replace(
        &mut self,
        request: Request,
        open: impl FnOnce(&T, Request) -> Job<S>,
    ) -> Need<T> {
        let (sid, track) = match std::mem::take(self) {
            Self::Live(sid, tx) => (sid, Before::Live(tx)),
            Self::Paused(sid, tx) => (sid, Before::Paused(tx)),
            Self::Removing { until, .. } => {
                *self = Self::Removing {
                    until,
                    next: Some(request),
                };
                return Need::Nothing;
            }
            other => {
                *self = other;
                return Need::Nothing;
            }
        };
        let (Before::Live(tx) | Before::Paused(tx)) = &track;
        if sid.format.fits(request.encoding) {
            let next = open(tx, request);
            *self = Self::Changing { sid, track, next };
            return Need::Nothing;
        }
        let (Before::Live(tx) | Before::Paused(tx)) = track;
        Need::Removal(tx, request)
    }

    /// The next source did not open, so the share stays as it was.
    fn kept(&mut self) -> Result<()> {
        *self = match std::mem::take(self) {
            Self::Changing { sid, track, .. } => match track {
                Before::Live(tx) => Self::Live(sid, tx),
                Before::Paused(tx) => Self::Paused(sid, tx),
            },
            _ => return Err(INVALID),
        };
        Ok(())
    }

    /// The next source is on the tracks. Returns what the server has to know.
    fn changed(&mut self, sound: SoundChange, now: Instant) -> Result<Vec<Out>> {
        let Self::Changing { mut sid, track, .. } = std::mem::take(self) else {
            return Err(INVALID);
        };
        let (Before::Live(tx) | Before::Paused(tx)) = track;
        sid.sound = match (sid.sound, sound) {
            (Sound::None, SoundChange::None) => Sound::None,
            (Sound::Heard(sid) | Sound::Silent(sid), SoundChange::Heard) => Sound::Heard(sid),
            (Sound::Heard(sid) | Sound::Silent(sid), SoundChange::Silent) => Sound::Silent(sid),
            (Sound::None, SoundChange::Added(offer)) => {
                let pending = Pending::Sound {
                    cid: track_of(&offer, "msid:clarity-sound ").ok_or(INVALID)?,
                    video: sid.video.clone(),
                };
                let requests = vec![mute(&sid.video, false), pending.request(sid.format.codec)];
                *self = Self::Announcing {
                    format: sid.format,
                    pending,
                    offer,
                    track: Intent::AddSound(tx),
                    until: now + WAIT,
                };
                return Ok(requests);
            }
            _ => return Err(INVALID),
        };
        let requests = sid.mutes(false);
        *self = Self::Live(sid, tx);
        Ok(requests)
    }

    /// Announce a capture that opened. An abandoned one is announced too, so
    /// its offer finishes before the removal offer.
    pub(super) fn settled(
        &mut self,
        result: Option<Prepared<T>>,
        now: Instant,
    ) -> Result<(Option<Out>, ShareStatus)> {
        let (intent, failed): (fn(T) -> Intent<T>, _) = match std::mem::take(self) {
            Self::Preparing(_) => (Intent::Publish, ShareStatus::Failed),
            Self::Abandoned(_) => (Intent::Cancel, ShareStatus::Idle),
            _ => return Err(INVALID),
        };
        let Some(Prepared {
            sender,
            format,
            pending,
            offer,
        }) = result
        else {
            return Ok((None, failed));
        };
        let request = pending.request(format.codec);
        *self = Self::Announcing {
            format,
            pending,
            offer,
            track: intent(sender),
            until: now + WAIT,
        };
        Ok((Some(request), self.status()))
    }

    pub(super) fn published(&mut self, id: &str, sid: String) -> Result<Out> {
        let Self::Announcing {
            pending, format, ..
        } = self
        else {
            return Err(INVALID);
        };
        if sid.is_empty() {
            return Err(INVALID);
        }
        let tracks = match pending {
            Pending::Video { cid, sound } if cid == id => {
                if let Some(cid) = sound.take() {
                    *pending = Pending::Sound { cid, video: sid };
                    return Ok(pending.request(format.codec));
                }
                Tracks {
                    format: *format,
                    video: sid,
                    sound: Sound::None,
                }
            }
            Pending::Sound { cid, video } if cid == id && video != &sid => Tracks {
                format: *format,
                video: std::mem::take(video),
                sound: Sound::Heard(sid),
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
                track: Intent::Publish(tx) | Intent::AddSound(tx),
                ..
            } => *self = Self::Live(sid, tx),
            Self::Offered {
                track: Intent::Cancel(tx),
                ..
            } => return Ok(Some(tx)),
            Self::Removing { next, .. } => *self = next.map_or(Self::Idle, Self::Waiting),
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
            Self::Preparing(job) => Self::Abandoned(job),
            Self::Announcing {
                pending,
                format,
                offer,
                track: Intent::Publish(tx) | Intent::AddSound(tx),
                until,
            } => Self::Announcing {
                pending,
                format,
                offer,
                track: Intent::Cancel(tx),
                until,
            },
            Self::Offered {
                sid,
                track: Intent::Publish(tx) | Intent::AddSound(tx),
                until,
            } => Self::Offered {
                sid,
                track: Intent::Cancel(tx),
                until,
            },
            Self::Removing { until, .. } => Self::Removing { until, next: None },
            Self::Paused(_, tx)
            | Self::Live(_, tx)
            | Self::Changing {
                track: Before::Live(tx) | Before::Paused(tx),
                ..
            } => return Some(tx),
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
        let Self::Waiting(request) = std::mem::take(self) else {
            return Err(INVALID);
        };
        let publisher = publisher.clone();
        *self = Self::Preparing(Box::pin(async move {
            let Request {
                source,
                motion,
                audio,
                encoding,
            } = request;
            let encoder = encoding.prepare(motion).await.ok()?;
            let audio = audio.target(&source).await.ok()?;
            let with_sound = audio.is_some();
            let (sender, offer) = publisher.start_screen(*source, audio, encoder).await.ok()?;
            let sound = if with_sound {
                Some(track_of(&offer, "msid:clarity-sound ")?)
            } else {
                None
            };
            Some(Prepared {
                format: Format {
                    codec: sender.codec(),
                    asked: encoding,
                },
                pending: Pending::Video {
                    cid: track_of(&offer, "msid:clarity-screen ")?,
                    sound,
                },
                sender,
                offer,
            })
        }));
        Ok(self.status())
    }

    /// Share something else. The people who watch have what they had until it
    /// can take over.
    pub(super) async fn another(
        &mut self,
        socket: &mut Socket,
        publisher: &Arc<VoicePublisher>,
        request: Request,
    ) -> Result<()> {
        let open =
            |tx: &ScreenSender, request| next_source(publisher.clone(), tx.tracks(), request);
        match self.replace(request, open) {
            Need::Nothing => Ok(()),
            Need::Removal(tx, next) => self.remove(socket, publisher, tx, Some(next)).await,
        }
    }

    /// The next source has settled. False when the one before it stays.
    pub(super) async fn change(
        &mut self,
        socket: &mut Socket,
        publisher: &VoicePublisher,
        opened: Option<ScreenSource>,
        watched: bool,
    ) -> Result<bool> {
        let Some(next) = opened else {
            self.kept()?;
            return Ok(false);
        };
        let Self::Changing {
            track: Before::Live(tx) | Before::Paused(tx),
            ..
        } = self
        else {
            return Err(INVALID);
        };
        let sound = publisher
            .change_screen(tx, next, watched)
            .await
            .map_err(|_| LOST)?;
        for request in self.changed(sound, Instant::now())? {
            send(socket, request).await?;
        }
        Ok(true)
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
        next: Option<Request>,
    ) -> Result<()> {
        tx.pause(true);
        let sdp = publisher.remove_screen(tx).await.map_err(|_| LOST)?;
        *self = Self::Removing {
            until: Instant::now() + WAIT,
            next,
        };
        send_offer(socket, sdp).await
    }

    pub(super) async fn stop(
        &mut self,
        socket: &mut Socket,
        call: &mut Call<Box<Sender>>,
    ) -> Result<()> {
        if let Some(tx) = self.cancel() {
            self.remove(socket, &call.sender()?.media, tx, None).await?;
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

fn next_source(
    publisher: Arc<VoicePublisher>,
    tracks: ScreenTracks,
    request: Request,
) -> Job<ScreenSource> {
    Box::pin(async move {
        let audio = request.audio.target(&request.source).await.ok()?;
        publisher
            .next_screen(*request.source, audio, request.motion, tracks)
            .await
            .ok()
    })
}

/// The ID of the track that an offer sends for this source.
fn track_of(offer: &str, source: &str) -> Option<String> {
    offer
        .lines()
        .filter_map(|line| line.split_once(source))
        .filter_map(|(_, id)| id.split_whitespace().next())
        .next_back()
        .map(str::to_owned)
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
        // A preview of it changes nothing.
        let previewed = SourceConfig::Previewed(Box::new(source), Default::default());
        for sound in [ShareAudio::Application(application()), ShareAudio::TestTone] {
            assert!(sound.target(&previewed).await.is_err());
        }
    }

    #[cfg(windows)]
    #[tokio::test]
    async fn a_screen_that_its_owner_looks_at_too_can_have_the_sound_of_an_app() {
        let request = crate::CaptureRequest::default();
        // The primary display is looked up here and not opened.
        let screen = crate::CaptureStream::open(request).await.unwrap();
        let screen = SourceConfig::Screen(screen);
        assert!(captures_a_screen(&screen));
        let previewed = SourceConfig::Previewed(Box::new(screen), Default::default());
        assert!(captures_a_screen(&previewed));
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

    /// Numbers stand for what sends a share and for the next source.
    type Numbered = Share<u8, u16>;

    fn request(encoding: ScreenEncoding) -> Request {
        Request {
            source: Box::new(SourceConfig::Idle),
            motion: false,
            audio: ShareAudio::Off,
            encoding,
        }
    }

    fn format(codec: VideoCodecId) -> Format {
        Format {
            codec,
            asked: ScreenEncoding::Auto,
        }
    }

    fn tracks(sound: Sound) -> Tracks {
        Tracks {
            format: format(VideoCodecId::Vp8),
            video: "sid".into(),
            sound,
        }
    }

    fn never<T: Send + 'static>() -> Job<T> {
        Box::pin(std::future::pending())
    }

    fn changing(track: Before<u8>, sound: Sound) -> Numbered {
        Share::Changing {
            sid: tracks(sound),
            track,
            next: never(),
        }
    }

    fn announcing(until: Instant) -> Numbered {
        Share::Announcing {
            format: format(VideoCodecId::Vp8),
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
        let mut share = Numbered::Waiting(request(ScreenEncoding::Auto));
        assert_eq!(share.status(), ShareStatus::Starting);
        assert_eq!(share.cancel(), None);
        assert_eq!(share.status(), ShareStatus::Idle);
        assert!(share.answered().is_err());
        assert_eq!(share.pause(true), None);
    }

    fn opened() -> Option<Prepared<u8>> {
        Some(Prepared {
            sender: 7,
            format: format(VideoCodecId::Vp8),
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
        let mut share = Numbered::Preparing(Box::pin(async move {
            ready.await.ok()?;
            opened()
        }));
        // Another input wins the first poll without losing the capture.
        tokio::select! {
            biased;
            _ = share.opened() => panic!("the capture is still opening"),
            _ = std::future::ready(()) => {}
        }
        assert_eq!(share.status(), ShareStatus::Starting);
        assert!(share.answered().is_err());
        assert_eq!(share.pause(true), None);
        open.send(()).unwrap();
        let Opened::First(result) = share.opened().await else {
            panic!("the first source of this share")
        };
        let now = Instant::now();
        let (request, status) = share.settled(result, now).unwrap();
        assert!(matches!(request, Some(Out::AddTrack(track)) if track.cid == "current"));
        assert_eq!(status, ShareStatus::Starting);
        assert!(!share.expired(now));
        assert!(share.expired(now + WAIT));
        assert!(share.settled(None, now).is_err());
        assert!(
            tokio::time::timeout(Duration::from_millis(10), Numbered::Idle.opened())
                .await
                .is_err()
        );
    }

    #[test]
    fn a_capture_that_fails_to_open_returns_to_idle() {
        for (cancel, expected) in [(false, ShareStatus::Failed), (true, ShareStatus::Idle)] {
            let mut share = Numbered::Preparing(never());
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
        let mut share = Numbered::Preparing(never());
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
        assert_eq!(share.video_sid(), None);
        assert!(!share.expired(Instant::now()));
        assert!(share.expired(until));
        assert!(share.published("old", "sid".into()).is_err());
        assert!(share.published("current", String::new()).is_err());
        assert!(
            matches!(share.published("current", "sid".into()).unwrap(), Out::Offer(packet) if packet.sdp == "sdp")
        );
        assert!(share.expired(until));
        assert_eq!(share.status(), ShareStatus::Starting);
        assert_eq!(share.video_sid(), Some("sid"));
        assert_eq!(share.live_sender(), None);
        assert_eq!(share.peer_screen(), clarity_protocol::CallScreen::Off);
        assert_eq!(share.answered().unwrap(), None);
        assert_eq!(share.status(), ShareStatus::Live(VideoCodecId::Vp8));
        assert!(share.owns("sid"));
        assert!(!share.owns("old"));
        assert!(!share.expired(until));
        assert_eq!(share.live_sender(), Some(&7));
        assert_eq!(
            share.peer_screen(),
            clarity_protocol::CallScreen::Live {
                id: "sid".into(),
                sound: false
            }
        );
        assert_eq!(share.pause(true), Some((&tracks(Sound::None), &7)));
        assert_eq!(share.live_sender(), None);
        assert_eq!(
            share.peer_screen(),
            clarity_protocol::CallScreen::Paused {
                id: "sid".into(),
                sound: false
            }
        );
        assert_eq!(share.video_sid(), Some("sid"));
        assert_eq!(share.status(), ShareStatus::Paused(VideoCodecId::Vp8));
        assert_eq!(share.pause(true), None);
        assert_eq!(share.pause(false), Some((&tracks(Sound::None), &7)));
        assert_eq!(share.status(), ShareStatus::Live(VideoCodecId::Vp8));
        assert_eq!(share.cancel(), Some(7));
        assert_eq!(share.video_sid(), None);
    }

    #[test]
    fn screen_sound_requires_both_acknowledgements_for_one_offer() {
        for cancel in [false, true] {
            let until = Instant::now() + WAIT;
            let mut share = Numbered::Announcing {
                format: format(VideoCodecId::Vp8),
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
            assert_eq!(share.video_sid(), Some("video"));
            assert_eq!(share.live_sender(), None);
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
                // Muted sound beside a picture means no sound to viewers.
                let (tracks, _) = share.pause(true).unwrap();
                assert_eq!(
                    tracks.mutes(true),
                    [mute("video", true), mute("audio", true)]
                );
                let (tracks, _) = share.pause(false).unwrap();
                assert_eq!(
                    tracks.mutes(false),
                    [mute("audio", false), mute("video", false)]
                );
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
            share = Share::Removing { until, next: None };
            assert!(share.expired(until));
            assert_eq!(share.status(), ShareStatus::Stopping);
            assert_eq!(share.answered().unwrap(), None);
            assert_eq!(share.status(), ShareStatus::Idle);
        }
    }

    #[tokio::test]
    async fn another_source_opens_beside_the_share_and_takes_over_its_tracks() {
        let was = [ShareStatus::Live, ShareStatus::Paused];
        for (paused, was) in [false, true].into_iter().zip(was) {
            let mut share = Numbered::Live(tracks(Sound::None), 7);
            share.pause(paused);
            assert_eq!(share.status(), was(VideoCodecId::Vp8));
            let need = share.replace(request(ScreenEncoding::Auto), |sender, _| {
                assert_eq!(*sender, 7);
                Box::pin(std::future::ready(Some(5)))
            });
            assert!(matches!(need, Need::Nothing));
            assert_eq!(share.status(), ShareStatus::Changing(VideoCodecId::Vp8));
            assert_eq!(share.live_sender(), (!paused).then_some(&7));
            assert!(share.owns("sid"));
            assert!(!share.expired(Instant::now() + WAIT));
            assert_eq!(share.pause(!paused), None);
            // One source opens at a time.
            let need = share.replace(request(ScreenEncoding::Auto), |_, _| {
                panic!("another one is opening")
            });
            assert!(matches!(need, Need::Nothing));
            assert!(matches!(share.opened().await, Opened::Next(Some(5))));
            // What the user picked is shown, also after a pause.
            let requests = share.changed(SoundChange::None, Instant::now()).unwrap();
            assert_eq!(requests, [mute("sid", false)]);
            assert_eq!(share.status(), ShareStatus::Live(VideoCodecId::Vp8));
            assert!(share.changed(SoundChange::None, Instant::now()).is_err());
        }
    }

    #[test]
    fn a_source_that_does_not_open_leaves_the_share_as_it_was() {
        let mut share = changing(Before::Live(7), Sound::None);
        share.kept().unwrap();
        assert_eq!(share.status(), ShareStatus::Live(VideoCodecId::Vp8));
        assert!(share.kept().is_err());
        let mut share = changing(Before::Paused(7), Sound::Heard("audio".into()));
        share.kept().unwrap();
        assert_eq!(share.status(), ShareStatus::Paused(VideoCodecId::Vp8));
        assert!(share.owns("audio"));
    }

    #[test]
    fn sound_goes_silent_and_comes_back_on_its_own_track() {
        let mut share = changing(Before::Live(7), Sound::Heard("audio".into()));
        let requests = share.changed(SoundChange::Silent, Instant::now()).unwrap();
        assert_eq!(requests, [mute("audio", true), mute("sid", false)]);
        assert!(share.owns("audio"));
        // Resuming must not announce sound that is not there.
        share.pause(true);
        let (sid, _) = share.pause(false).unwrap();
        assert_eq!(sid.mutes(false), [mute("audio", true), mute("sid", false)]);
        let mut share = changing(Before::Paused(7), Sound::Silent("audio".into()));
        let requests = share.changed(SoundChange::Heard, Instant::now()).unwrap();
        assert_eq!(requests, [mute("audio", false), mute("sid", false)]);
        assert_eq!(share.status(), ShareStatus::Live(VideoCodecId::Vp8));
    }

    #[test]
    fn a_screen_advertises_one_subscribable_layer_before_any_media_is_sent() {
        let picture = Pending::Video {
            cid: "v".into(),
            sound: None,
        };
        for codec in [VideoCodecId::Vp8, VideoCodecId::Av1] {
            let Out::AddTrack(video) = picture.request(codec) else {
                panic!("the picture needs a track");
            };
            assert_eq!(video.layers.len(), 1);
            assert_eq!(video.layers[0].quality(), lk::VideoQuality::High);
        }
    }

    #[test]
    fn the_sound_of_a_share_is_announced_in_stereo() {
        let sound = Pending::Sound {
            cid: "a".into(),
            video: "v".into(),
        };
        let Out::AddTrack(sound) = sound.request(VideoCodecId::Av1) else {
            panic!("the sound needs a track");
        };
        let mut features = sound.audio_features();
        assert!(features.any(|feature| feature == lk::AudioTrackFeature::TfStereo));
        assert!(sound.simulcast_codecs.is_empty());
        assert!(sound.layers.is_empty());
    }

    #[test]
    fn the_first_sound_of_a_share_is_offered_while_its_picture_stays_on() {
        for cancel in [false, true] {
            let now = Instant::now();
            let mut share = changing(Before::Paused(7), Sound::None);
            assert_eq!(share.video_sid(), Some("sid"));
            let offer = "a=ssrc:1 msid:clarity-sound tone\r\n";
            let requests = share.changed(SoundChange::Added(offer.into()), now);
            let requests = requests.unwrap();
            assert_eq!(requests[0], mute("sid", false));
            let Out::AddTrack(sound) = &requests[1] else {
                panic!("the sound needs a track");
            };
            assert_eq!((sound.cid.as_str(), requests.len()), ("tone", 2));
            assert_eq!(share.video_sid(), Some("sid"));
            assert_eq!(share.status(), ShareStatus::Changing(VideoCodecId::Vp8));
            assert!(share.owns("sid"));
            assert!(share.expired(now + WAIT));
            assert_eq!(share.pause(true), None);
            if cancel {
                assert_eq!(share.cancel(), None);
                assert_eq!(share.status(), ShareStatus::Stopping);
            }
            assert!(
                matches!(share.published("tone", "audio".into()).unwrap(), Out::Offer(packet) if packet.sdp == offer)
            );
            assert_eq!(share.video_sid(), (!cancel).then_some("sid"));
            assert_eq!(share.live_sender(), (!cancel).then_some(&7));
            if cancel {
                assert_eq!(share.answered().unwrap(), Some(7));
                continue;
            }
            assert_eq!(share.status(), ShareStatus::Changing(VideoCodecId::Vp8));
            assert_eq!(share.answered().unwrap(), None);
            assert_eq!(share.status(), ShareStatus::Live(VideoCodecId::Vp8));
            assert!(share.owns("sid") && share.owns("audio"));
        }
        let mut share = changing(Before::Live(7), Sound::None);
        let unnamed = SoundChange::Added("no sound here".into());
        assert!(share.changed(unnamed, Instant::now()).is_err());
    }

    #[test]
    fn stopping_a_change_gives_up_the_next_source_and_removes_the_share() {
        let (open, opening) = tokio::sync::oneshot::channel::<u16>();
        let mut share = Numbered::Changing {
            sid: tracks(Sound::None),
            track: Before::Live(7),
            next: Box::pin(async move { opening.await.ok() }),
        };
        assert_eq!(share.cancel(), Some(7));
        assert!(open.is_closed());
        assert_eq!(share.status(), ShareStatus::Idle);
    }

    #[test]
    fn a_track_keeps_its_codec_so_another_one_needs_a_new_share() {
        let live = |codec, asked| {
            let mut sid = tracks(Sound::None);
            sid.format = Format { codec, asked };
            Numbered::Live(sid, 7)
        };
        use ScreenEncoding::{Auto, Vp8};
        for (codec, asked, wanted) in [
            (VideoCodecId::Av1, Auto, Vp8),
            // Hardware may be free again.
            (VideoCodecId::Vp8, Vp8, Auto),
        ] {
            let mut share = live(codec, asked);
            let need = share.replace(request(wanted), |_, _| panic!("needs a new share"));
            let Need::Removal(7, next) = need else {
                panic!("the share goes first");
            };
            let until = Instant::now();
            share = Share::Removing {
                until,
                next: Some(next),
            };
            assert_eq!(share.status(), ShareStatus::Starting);
            assert!(share.expired(until));
            assert_eq!(share.answered().unwrap(), None);
            assert!(matches!(&share, Share::Waiting(next) if next.encoding == wanted));
        }
        for (codec, asked, wanted) in [
            (VideoCodecId::Av1, Auto, Auto),
            (VideoCodecId::Vp8, Auto, Auto),
            (VideoCodecId::Vp8, Auto, Vp8),
            (VideoCodecId::Vp8, Vp8, Vp8),
        ] {
            let mut share = live(codec, asked);
            let need = share.replace(request(wanted), |_, _| never());
            assert!(matches!(need, Need::Nothing));
            assert_eq!(share.status(), ShareStatus::Changing(codec));
        }
    }

    #[test]
    fn a_share_on_its_way_out_makes_room_for_the_next_one() {
        let ignored = |_: &u8, _| -> Job<u16> { panic!("nothing opens yet") };
        for stop in [false, true] {
            let mut share = Numbered::Removing {
                until: Instant::now(),
                next: None,
            };
            let need = share.replace(request(ScreenEncoding::Auto), ignored);
            assert!(matches!(need, Need::Nothing));
            assert_eq!(share.status(), ShareStatus::Starting);
            if stop {
                assert_eq!(share.cancel(), None);
                assert_eq!(share.status(), ShareStatus::Stopping);
            }
            assert_eq!(share.answered().unwrap(), None);
            assert_eq!(matches!(share, Share::Waiting(_)), !stop);
            assert_eq!(matches!(share, Share::Idle), stop);
        }
        // A share that is still starting has its source.
        let mut share = Numbered::Preparing(never());
        let need = share.replace(request(ScreenEncoding::Auto), ignored);
        assert!(matches!(need, Need::Nothing));
        assert!(matches!(share, Share::Preparing(_)));
    }
}
