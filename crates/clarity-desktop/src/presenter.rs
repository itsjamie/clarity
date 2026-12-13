//! The local presenter session for the GUI: create a room, host it (idle or
//! sharing), and surface progress, join requests, and per-viewer stats onto
//! the egui thread.
//!
//! [`PresenterLink`] owns one async task that runs the whole lifecycle. Events
//! are forwarded through a plain channel (with a repaint) and drained into
//! [`PresenterView`] by the render loop, through the machine in `crate::host`.
//! Session commands flow the other way through
//! [`command`](PresenterLink::command). Dropping the link detaches from the
//! room without closing it; only an explicit
//! [`PresenterCommand::CloseRoom`](SessionCommand::CloseRoom) ends the room
//! for everyone.

use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};

use clarity_client::presenter::{
    PresenterCommand as SessionCommand, PresenterEnd, PresenterSession, PresenterSessionConfig,
    PresenterUpdate,
};
use clarity_client::rooms::{RoomOptions, create_room, server_endpoints};
use clarity_client::signaling::SignalingState;
use clarity_client::{
    AudioCapture, CaptureRequest, CaptureStream, ConnectionState, FrameSink, SourceConfig,
    SyntheticSource, VideoCodecId,
};
use clarity_identity::{CaptureProfile, Settings};
use clarity_protocol::{RoomAccessPolicy, SharingState};
use secrecy::SecretString;
use tokio::sync::mpsc::{UnboundedSender, unbounded_channel};
use url::Url;

use crate::host::{HostEffect, HostEnd, HostEvent, PresenterView};
use crate::state::{ChatMessage, JoinRequest, RoomCountdown, ViewerCard, push_chat_message};

/// The capture the presenter shares: the portal picker normally, a synthetic
/// pattern behind `CLARITY_PRESENT_SYNTHETIC` (dev/screenshot aid).
pub fn share_source() -> Source {
    if std::env::var_os("CLARITY_PRESENT_SYNTHETIC").is_some() {
        Source::Synthetic
    } else {
        Source::Screen
    }
}

/// What the presenter shares.
#[derive(Clone, Copy)]
pub enum Source {
    /// The real desktop portal picker (a monitor or window). Windows has no
    /// system picker: the app opens its own and shares through `Target`.
    Screen,
    /// A display or window chosen in the app's own source picker.
    #[cfg(windows)]
    Target(clarity_client::CaptureTarget),
    /// A local test pattern, for verifying the pipeline without the picker.
    Synthetic,
}

/// Everything needed to open a room, gathered from settings and the create
/// modal.
pub struct PresenterConfig {
    pub server: String,
    pub profile: CaptureProfile,
    /// The largest frame (width, height) fed to the encoders, from the
    /// Settings "Max capture" choice.
    pub max_capture: (u32, u32),
    pub audio_scope: AudioScope,
    pub force_relay: bool,
    /// Ranked codec preference from Settings, parsed to engine ids; empty
    /// means the engine's default order.
    pub video_codecs: Vec<VideoCodecId>,
    pub access_policy: RoomAccessPolicy,
    /// Friend codes admitted to a friends-only room; ignored otherwise.
    pub allowed_friend_codes: Vec<String>,
    /// Admit every join request without asking ("Ask me first" turns this
    /// off, surfacing each request in the room UI).
    pub auto_approve: bool,
    pub expires_in_seconds: u32,
    /// The name outgoing chat carries.
    pub display_name: Option<String>,
    /// Start sharing this the moment the room opens; `None` opens it idle.
    pub initial_source: Option<Source>,
}

impl PresenterConfig {
    /// Builds the settings-derived half of a config; access policy and expiry
    /// come from the create modal.
    pub fn from_settings(settings: &Settings) -> Self {
        Self {
            server: settings.signaling_server.clone(),
            profile: settings.capture_profile,
            max_capture: settings.max_capture_dimensions(),
            audio_scope: AudioScope::from_setting(settings.include_system_audio),
            force_relay: settings.always_relay,
            video_codecs: settings
                .codec_ranking
                .iter()
                .filter_map(|id| VideoCodecId::parse(id))
                .collect(),
            access_policy: RoomAccessPolicy::Public,
            allowed_friend_codes: Vec::new(),
            auto_approve: true,
            expires_in_seconds: 2 * 60 * 60,
            display_name: None,
            initial_source: None,
        }
    }
}

/// Events from the presenter task (and its picker tasks) to the UI.
enum Event {
    Stage {
        peer_id: String,
        signal: clarity_protocol::StageSignal,
    },
    Opened {
        room_id: String,
        viewer_url: String,
        presenter_secret: SecretString,
    },
    Sharing(SharingState),
    Audio(clarity_client::OutgoingAudio),
    Expiry(u64),
    Reconnecting(bool),
    JoinRequested(JoinRequest),
    ViewerJoined {
        peer_id: String,
        name: Option<String>,
    },
    ViewerLeft {
        peer_id: String,
    },
    ViewerConnection {
        peer_id: String,
        connected: bool,
    },
    ViewerStats(String, ViewerCard),
    Chat {
        sender: String,
        text: String,
    },
    ShareFailed(String),
    CaptureLost(&'static str),
    /// A picker finished; the source is shared only if its ticket is still
    /// current.
    Picked {
        ticket: u64,
        result: Result<SourceConfig, String>,
    },
    Ended(HostEnd),
}

pub struct PresenterLink {
    incoming: Receiver<Event>,
    commands: UnboundedSender<SessionCommand>,
    /// For the picker tasks `share` spawns.
    runtime: tokio::runtime::Handle,
    forward: Sender<Event>,
    repaint: egui::Context,
    profile: CaptureProfile,
    #[cfg(windows)]
    pub audio_scope: AudioScope,
    #[cfg(windows)]
    pub copy_on_live: bool,
    #[cfg(windows)]
    pub notify_first_frame: bool,
    #[cfg(windows)]
    pub feedback: Option<String>,
    #[cfg(windows)]
    pub source_label: String,
    /// The self-preview sink the broadcast writes captured frames into.
    frames: FrameSink,
    /// The reused preview texture; kept so frames update in place.
    texture: Option<egui::TextureHandle>,
    last_size: Option<(u32, u32)>,
}

impl PresenterLink {
    #[cfg(windows)]
    pub fn copy(&mut self, url: &str, sharing: Option<SharingState>) {
        let prefix = match sharing {
            Some(SharingState::Live) if !self.source_label.is_empty() => {
                format!("Sharing {}", self.source_label)
            }
            Some(SharingState::Live) => "Sharing".into(),
            Some(SharingState::Paused) => "Paused".into(),
            _ => "Room open".into(),
        };
        let status = if crate::quick_share::copy_invite(url).is_ok() {
            "Link copied"
        } else {
            "Copy invite again"
        };
        self.feedback = Some(format!("{prefix} · {status}"));
    }

    /// Starts the presenter lifecycle on the given runtime. Always returns a
    /// link; failures (bad server, room refused) arrive as an `Ended` status
    /// through [`pump`](Self::pump).
    pub fn start(
        runtime: &tokio::runtime::Handle,
        ctx: &egui::Context,
        config: PresenterConfig,
    ) -> Self {
        let (forward, incoming) = channel();
        let (commands, commands_rx) = unbounded_channel();
        let frames: FrameSink = Arc::new(Mutex::new(None));
        let profile = config.profile;
        #[cfg(windows)]
        let audio_scope = config.audio_scope;
        let emit = {
            let forward = forward.clone();
            let repaint = ctx.clone();
            move |event: Event| {
                let _ = forward.send(event);
                repaint.request_repaint();
            }
        };
        runtime.spawn(run(config, commands_rx, frames.clone(), emit));
        Self {
            incoming,
            commands,
            runtime: runtime.clone(),
            forward,
            repaint: ctx.clone(),
            profile,
            #[cfg(windows)]
            audio_scope,
            #[cfg(windows)]
            notify_first_frame: true,
            #[cfg(windows)]
            feedback: None,
            #[cfg(windows)]
            source_label: String::new(),
            #[cfg(windows)]
            copy_on_live: false,
            frames,
            texture: None,
            last_size: None,
        }
    }

    /// A link to no session, for demo screenshots: commands go nowhere and
    /// no events arrive.
    pub fn detached(
        runtime: &tokio::runtime::Handle,
        ctx: &egui::Context,
        profile: CaptureProfile,
    ) -> Self {
        let (forward, incoming) = channel();
        let (commands, _) = unbounded_channel();
        Self {
            incoming,
            commands,
            runtime: runtime.clone(),
            forward,
            repaint: ctx.clone(),
            profile,
            #[cfg(windows)]
            audio_scope: AudioScope::Off,
            #[cfg(windows)]
            notify_first_frame: true,
            #[cfg(windows)]
            feedback: None,
            #[cfg(windows)]
            source_label: String::new(),
            #[cfg(windows)]
            copy_on_live: false,
            frames: Arc::new(Mutex::new(None)),
            texture: None,
            last_size: None,
        }
    }

    /// Sends a command to the running session. Silently dropped once the
    /// session has ended.
    pub fn command(&self, command: SessionCommand) {
        let _ = self.commands.send(command);
    }

    pub fn chat(&self, text: String) {
        self.command(SessionCommand::Chat(text));
    }

    /// Opens the capture picker for the pick `ticket` names — both the first
    /// share and a mid-stream source change, since the session swaps the
    /// capture head either way. The result comes back through
    /// [`pump`](Self::pump), which shares it only if that pick is still
    /// current; a stale or failed pick leaves the broadcast as it was.
    pub fn share(&self, source: Source, ticket: u64) {
        let forward = self.forward.clone();
        let repaint = self.repaint.clone();
        let profile = self.profile;
        self.runtime.spawn(async move {
            let result = open_source(source, profile).await;
            let _ = forward.send(Event::Picked { ticket, result });
            repaint.request_repaint();
        });
    }

    /// Drains presenter events into `view` and uploads the newest captured
    /// frame as the self-preview texture. Cheap to call every frame.
    pub fn pump(&mut self, ctx: &egui::Context, view: &mut PresenterView) {
        while let Ok(event) = self.incoming.try_recv() {
            match event {
                Event::Opened {
                    room_id,
                    viewer_url,
                    presenter_secret,
                } => {
                    view.on(HostEvent::Opened {
                        room_id,
                        viewer_url,
                        presenter_secret,
                    });
                }
                Event::Audio(reading) => {
                    #[cfg(windows)]
                    let reading = if self.audio_scope == AudioScope::Unsupported {
                        clarity_client::OutgoingAudio::Unavailable(
                            "This Windows build cannot isolate application audio.".into(),
                        )
                    } else {
                        reading
                    };
                    if view.sharing() == Some(SharingState::Live) {
                        view.audio = Some(reading);
                    }
                }
                Event::Sharing(sharing) => {
                    view.pointer.clear();
                    view.on(HostEvent::Sharing(sharing));
                    #[cfg(windows)]
                    if sharing == SharingState::Live
                        && std::mem::take(&mut self.copy_on_live)
                        && let Some(open) = view.open()
                        && !open.closing
                    {
                        self.copy(&open.viewer_url, Some(sharing));
                    }
                }
                Event::Expiry(seconds) => {
                    if view.open().is_some() {
                        view.countdown = Some(RoomCountdown {
                            seconds,
                            at: std::time::Instant::now(),
                        });
                    }
                }
                Event::Reconnecting(reconnecting) => {
                    view.on(HostEvent::Reconnecting(reconnecting));
                }
                Event::JoinRequested(request) => {
                    view.on(HostEvent::JoinRequested(request));
                }
                Event::ViewerJoined { peer_id, name } => {
                    view.on(HostEvent::RequestGone(peer_id.clone()));
                    let card = view.viewers.entry(peer_id).or_default();
                    card.name = name.unwrap_or_else(|| "Guest".to_owned());
                    card.connected = true;
                }
                Event::ViewerLeft { peer_id } => {
                    view.on(HostEvent::RequestGone(peer_id.clone()));
                    view.viewers.remove(&peer_id);
                }
                Event::ViewerConnection { peer_id, connected } => {
                    view.viewers.entry(peer_id).or_default().connected = connected;
                }
                Event::ViewerStats(peer_id, stats) => {
                    let card = view.viewers.entry(peer_id).or_default();
                    let name = std::mem::take(&mut card.name);
                    let connected = card.connected;
                    *card = ViewerCard {
                        name: if name.is_empty() {
                            "Guest".to_owned()
                        } else {
                            name
                        },
                        connected,
                        ..stats
                    };
                    let total: u32 = view
                        .viewers
                        .values()
                        .filter_map(|viewer| viewer.bitrate_kbps)
                        .sum();
                    view.bitrate_history.record(total);
                }
                Event::Stage { peer_id, signal } => {
                    use clarity_protocol::StageSignal;
                    if view.sharing() != Some(SharingState::Live) {
                        continue;
                    }
                    let Some(viewer) = view.viewers.get(&peer_id) else {
                        continue;
                    };
                    let name = viewer.name.clone();
                    match signal {
                        StageSignal::Point { x, y }
                            if view.pointer.point(
                                std::time::Instant::now(),
                                name.clone(),
                                x,
                                y,
                            ) =>
                        {
                            self.command(SessionCommand::Marker(StageSignal::Marker {
                                name,
                                x,
                                y,
                            }));
                            ctx.request_repaint_after(std::time::Duration::from_secs(2));
                        }
                        StageSignal::FirstFrame if view.receipt.confirm() => {
                            #[cfg(windows)]
                            {
                                self.feedback = self.feedback.take().or_else(|| {
                                    self.notify_first_frame
                                        .then(|| format!("{name} received your video"))
                                });
                            }
                            #[cfg(not(windows))]
                            {
                                view.notice = Some(format!("{name} received your video"));
                            }
                        }
                        _ => {}
                    }
                }
                Event::Chat { sender, text } => push_chat_message(
                    &mut view.messages,
                    ChatMessage {
                        from: sender,
                        text,
                        own: false,
                    },
                ),
                Event::CaptureLost(message) => {
                    view.on(HostEvent::CaptureLost(message));
                }
                Event::ShareFailed(message) => {
                    #[cfg(windows)]
                    {
                        if std::mem::take(&mut self.copy_on_live) {
                            self.feedback =
                                Some("Quick Share failed. Open Clarity to choose a source.".into());
                        }
                    }
                    view.on(HostEvent::ShareFailed(message));
                }
                Event::Picked { ticket, result } => {
                    let (outcome, source) = match result {
                        Ok(source) => (Ok(()), Some(source)),
                        Err(reason) => (Err(reason), None),
                    };
                    let effect = view.on(HostEvent::Picked {
                        ticket,
                        result: outcome,
                    });
                    if effect == HostEffect::StartShare
                        && let Some(source) = source
                    {
                        self.command(SessionCommand::StartShare(source));
                    }
                    // Otherwise a stale pick's source drops here, releasing
                    // the capture without ever sharing it.
                }
                Event::Ended(end) => {
                    view.on(HostEvent::Ended(end));
                }
            }
        }

        let frame = self.frames.lock().expect("frame lock").take();
        if let Some(frame) = frame {
            let size = [frame.width as usize, frame.height as usize];
            let image = egui::ColorImage::from_rgba_unmultiplied(size, &frame.data);
            let dims = (frame.width, frame.height);
            match &mut self.texture {
                Some(texture) if self.last_size == Some(dims) => {
                    texture.set(image, egui::TextureOptions::LINEAR);
                }
                _ => {
                    self.texture = Some(ctx.load_texture(
                        "presenter-preview",
                        image,
                        egui::TextureOptions::LINEAR,
                    ));
                }
            }
            self.last_size = Some(dims);
            view.frame_size = Some(dims);
            view.texture = self.texture.clone();
        }

        // Preview frames arrive off the pipeline without touching egui, so keep
        // the render loop running while sharing; otherwise the self-preview only
        // refreshes on the occasional viewer-stats event and looks choppy.
        if view.sharing() == Some(SharingState::Live) {
            ctx.request_repaint();
        }
    }
}

async fn run(
    config: PresenterConfig,
    commands: tokio::sync::mpsc::UnboundedReceiver<SessionCommand>,
    preview_frames: FrameSink,
    emit: impl Fn(Event),
) {
    let Ok(server) = Url::parse(&config.server) else {
        emit(Event::Ended(HostEnd::Failed(
            "The signaling server URL is not valid.".to_owned(),
        )));
        return;
    };

    let room = match create_room(
        &server,
        RoomOptions {
            maximum_viewers: 10,
            expires_in_seconds: config.expires_in_seconds,
            access_policy: config.access_policy,
            allowed_friend_codes: config.allowed_friend_codes.clone(),
        },
    )
    .await
    {
        Ok(room) => room,
        Err(error) => {
            emit(Event::Ended(HostEnd::Failed(format!(
                "Could not create the room: {error}"
            ))));
            return;
        }
    };
    let Ok(endpoints) = server_endpoints(&server) else {
        emit(Event::Ended(HostEnd::Failed(
            "The signaling server URL is not valid.".to_owned(),
        )));
        return;
    };
    let presenter_secret = SecretString::from(room.presenter_secret);
    emit(Event::Opened {
        room_id: room.room_id.clone(),
        viewer_url: room.viewer_url.clone(),
        presenter_secret: presenter_secret.clone(),
    });

    // A dev/screenshot aid may share immediately; the normal flow opens idle
    // and shares from the room UI.
    let source = match config.initial_source {
        Some(kind) => match open_source(kind, config.profile).await {
            Ok(source) => Some(source),
            Err(reason) => {
                emit(Event::ShareFailed(reason));
                None
            }
        },
        None => None,
    };

    let (audio, audio_exclude) = config.audio_scope.capture();
    let (updates, mut updates_rx) = tokio::sync::mpsc::unbounded_channel::<PresenterUpdate>();
    let session = PresenterSession::start(
        PresenterSessionConfig {
            room_id: room.room_id,
            presenter_secret,
            signaling_url: endpoints.signaling_url,
            origin: endpoints.origin,
            source,
            audio,
            audio_exclude,
            video_codecs: config.video_codecs.clone(),
            frame_rate: config.profile.fps(),
            capture_ceiling: Some(config.max_capture),
            bitrate_kbps: bitrate_for(config.profile),
            adaptive: true,
            force_relay: config.force_relay,
            preview_frames: Some(preview_frames),
            display_name: config.display_name,
            auto_approve: config.auto_approve,
        },
        updates,
        commands,
    );

    let session = tokio::spawn(session.run());
    while let Some(update) = updates_rx.recv().await {
        forward_update(update, &emit);
    }
    let end = match session.await {
        Ok(Ok(PresenterEnd::RoomClosed)) => HostEnd::Closed,
        Ok(Ok(PresenterEnd::CloseUnconfirmed)) => HostEnd::CloseUnconfirmed,
        Ok(Ok(PresenterEnd::RoomExpired)) => HostEnd::Expired,
        Ok(Ok(PresenterEnd::Left)) => HostEnd::Left,
        Ok(Err(error)) => HostEnd::Failed(format!("The room ended: {error}")),
        Err(_) => HostEnd::Failed("The room task ended unexpectedly.".to_owned()),
    };
    emit(Event::Ended(end));
}

fn forward_update(update: PresenterUpdate, emit: &impl Fn(Event)) {
    match update {
        PresenterUpdate::Signaling(state) => {
            emit(Event::Reconnecting(state == SignalingState::Reconnecting));
        }
        PresenterUpdate::Audio(reading) => emit(Event::Audio(reading)),
        PresenterUpdate::SharingState(state) => emit(Event::Sharing(state)),
        PresenterUpdate::RoomExpiry { expires_in_seconds } => {
            emit(Event::Expiry(expires_in_seconds));
        }
        PresenterUpdate::JoinRequested {
            peer_id,
            display_name,
            friend_code,
        } => emit(Event::JoinRequested(JoinRequest {
            peer_id,
            name: display_name,
            friend_code,
        })),
        PresenterUpdate::ViewerJoined {
            peer_id,
            display_name,
        } => emit(Event::ViewerJoined {
            peer_id,
            name: display_name,
        }),
        PresenterUpdate::ViewerLeft { peer_id } => emit(Event::ViewerLeft { peer_id }),
        PresenterUpdate::ViewerConnection { peer_id, state } => emit(Event::ViewerConnection {
            peer_id,
            connected: state == ConnectionState::Connected,
        }),
        PresenterUpdate::ViewerStats { peer_id, stats } => emit(Event::ViewerStats(
            peer_id,
            ViewerCard {
                connected: true,
                bitrate_kbps: stats.bitrate_kbps,
                round_trip_ms: stats.round_trip_ms,
                packets_lost: stats.packets_lost,
                packets_sent: stats.packets_sent,
                audio_target_kbps: stats.audio_target_kbps,
                target_kbps: stats.target_kbps,
                codec: stats.codec,
                ..ViewerCard::default()
            },
        )),
        PresenterUpdate::Stage { peer_id, signal } => emit(Event::Stage { peer_id, signal }),
        PresenterUpdate::Chat { sender, text, .. } => emit(Event::Chat { sender, text }),
        PresenterUpdate::CaptureLost { message } => emit(Event::CaptureLost(message)),
        PresenterUpdate::ShareFailed { message } => {
            emit(Event::ShareFailed(format!("Sharing failed: {message}")));
        }
    }
}

/// Audio policy fixed when a room opens. The picker describes this same policy.
/// Filtered follows eligible applications as they start or stop. Off and
/// Unsupported both send video only. All explicitly includes the output mix.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AudioScope {
    Off,
    Filtered,
    #[cfg(windows)]
    Unsupported,
    #[cfg(windows)]
    All,
}

impl AudioScope {
    pub fn from_setting(include: bool) -> Self {
        if !include {
            return Self::Off;
        }
        #[cfg(windows)]
        if !clarity_client::supports_process_loopback() {
            return Self::Unsupported;
        }
        Self::Filtered
    }

    fn capture(self) -> (AudioCapture, Option<Vec<String>>) {
        match self {
            Self::Off => (AudioCapture::Disabled, None),
            #[cfg(windows)]
            Self::Unsupported => (AudioCapture::Disabled, None),
            #[cfg(windows)]
            Self::All => (AudioCapture::SystemMix, None),
            Self::Filtered => (
                AudioCapture::Streams { targets: vec![] },
                Some(clarity_client::audio_apps::default_excluded()),
            ),
        }
    }

    #[cfg(windows)]
    pub fn picker_description(self) -> String {
        use clarity_client::audio_apps::{
            DefaultAudioDecision, NoAudioReason, default_audio_exclusion, default_excluded,
        };
        match self {
            Self::Off => "Video only. Audio is off for this room.".into(),
            Self::Unsupported => {
                "Video only. This Windows build cannot isolate application audio.".into()
            }
            Self::All => "All system audio, including calls and notifications.".into(),
            Self::Filtered => {
                let excluded = default_excluded();
                let current = match default_audio_exclusion(&excluded) {
                    DefaultAudioDecision::Share(apps) => {
                        let mut names: Vec<_> = apps.iter().map(|app| app.display_name()).collect();
                        names.sort();
                        names.dedup();
                        format!("Current audio sources: {}.", names.join(", "))
                    }
                    DefaultAudioDecision::NoAudio(NoAudioReason::GraphUnreadable(_)) => {
                        "Current audio sources unavailable.".into()
                    }
                    DefaultAudioDecision::NoAudio(_) => {
                        "No eligible application is playing audio.".into()
                    }
                };
                format!(
                    "{current} New audio sources join automatically. Excluded: {}.",
                    excluded.join(", ")
                )
            }
        }
    }
}

async fn open_source(source: Source, profile: CaptureProfile) -> Result<SourceConfig, String> {
    match source {
        Source::Synthetic => Ok(SourceConfig::Synthetic(SyntheticSource {
            width: 1280,
            height: 720,
            frame_rate: profile.fps(),
        })),
        Source::Screen => {
            open_screen(CaptureRequest {
                show_cursor: true,
                restore_token: None,
                remember: false,
                #[cfg(windows)]
                target: None,
            })
            .await
        }
        #[cfg(windows)]
        Source::Target(target) => {
            open_screen(CaptureRequest {
                show_cursor: true,
                target: Some(target),
                ..Default::default()
            })
            .await
        }
    }
}

async fn open_screen(request: CaptureRequest) -> Result<SourceConfig, String> {
    CaptureStream::open(request)
        .await
        .map(SourceConfig::Screen)
        .map_err(|error| format!("Screen capture did not start: {error}"))
}

/// The adaptive bitrate ceiling per profile. Generous headroom so high-detail
/// screen content (small text at high resolution) stays crisp; the congestion
/// estimator scales the actual rate down when the link cannot sustain it, so
/// the ceiling only needs to be safe, not conservative. Sized against what a
/// browser spends on a comparable share: crisp 1440p-class text wants around
/// 0.1 bit per pixel, which 6 Mbps does not reach. The connect-time burst is
/// capped separately (see `start_video_kbps`), so a high ceiling does not
/// flood a constrained link on join.
pub fn bitrate_for(profile: CaptureProfile) -> u32 {
    match profile {
        CaptureProfile::Text => 12_000,
        CaptureProfile::Motion => 18_000,
    }
}

#[cfg(all(test, windows))]
mod audio_tests {
    use super::*;

    #[test]
    fn only_explicit_full_mix_includes_call_audio() {
        for scope in [AudioScope::Off, AudioScope::Unsupported] {
            assert!(matches!(scope.capture(), (AudioCapture::Disabled, None)));
            assert!(scope.picker_description().contains("Video only"));
        }
        let (capture, excluded) = AudioScope::Filtered.capture();
        assert!(matches!(capture, AudioCapture::Streams { targets } if targets.is_empty()));
        assert_eq!(
            excluded,
            Some(clarity_client::audio_apps::default_excluded())
        );
        assert!(matches!(
            AudioScope::All.capture(),
            (AudioCapture::SystemMix, None)
        ));
        assert!(
            AudioScope::All
                .picker_description()
                .contains("including calls")
        );
    }
}
