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
use std::time::{Duration, Instant};

use clarity_client::presenter::{
    PresenterCommand as SessionCommand, PresenterEnd, PresenterError, PresenterSession,
    PresenterSessionConfig, PresenterUpdate,
};
use clarity_client::rooms::{RoomError, RoomOptions, create_room, server_endpoints};
use clarity_client::signaling::SignalingState;
use clarity_client::{
    AudioCapture, CaptureError, CaptureRequest, CaptureStream, ConnectionState, FrameSink,
    SourceConfig, SyntheticSource, VideoCodecId,
};
use clarity_identity::{CaptureProfile, Settings};
use clarity_protocol::{RoomAccessPolicy, SharingState};
use secrecy::{ExposeSecret, SecretString};
use tokio::sync::mpsc::{UnboundedSender, unbounded_channel};
use url::Url;

use crate::host::{
    HostEffect, HostEnd, HostEvent, HostStage, PickFailure, PresenterView, Problem, Receipt,
    RoomSound,
};
use crate::icons::Icon;
use crate::left_room::LeftRoom;
use crate::notice::Notice;
use crate::share_check::Gap;
use crate::state::{ChatOrigin, JoinRequest, RoomCountdown, ViewerCard, push_chat_message};
use crate::ui::Motion;
#[cfg(windows)]
use crate::{notification_sound::Alert, quick_share::Awaits, state::UNREACHABLE};

/// The capture the presenter shares: the portal picker normally, a synthetic
/// pattern behind `CLARITY_PRESENT_SYNTHETIC` (dev/screenshot aid).
pub fn share_source() -> Source {
    if crate::development_env("CLARITY_PRESENT_SYNTHETIC").is_some() {
        Source::Pattern(TEST_PATTERN)
    } else {
        Source::Screen
    }
}

/// What a debug build shares that someone only tries out, see [`trial`](crate::trial).
pub const TEST_PATTERN: SyntheticSource = SyntheticSource {
    width: 1280,
    height: 720,
    frame_rate: 30,
};

/// What the presenter shares.
#[derive(Clone, Copy)]
pub enum Source {
    /// The real desktop portal picker (a monitor or window). Windows has no
    /// system picker: the app opens its own and shares through `Target`.
    Screen,
    /// A display or window chosen in the app's own source picker.
    #[cfg(windows)]
    Target {
        target: clarity_client::CaptureTarget,
        tone_map: bool,
    },
    /// A picture that is made here, to try everything without a real screen.
    Pattern(SyntheticSource),
}

/// How many people can watch a room of this app. Nothing in the app changes it.
pub const MOST_VIEWERS: u8 = 10;

/// Everything needed to open a room, gathered from settings and the create
/// modal, or to run one again.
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
    pub expires_in_seconds: u32,
    /// The name outgoing chat carries.
    pub display_name: Option<String>,
    /// Start sharing this the moment the room opens; `None` opens it idle.
    pub initial_source: Option<Source>,
    /// Run this room again, which is still open, instead of opening one.
    pub back_to: Option<LeftRoom>,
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
            expires_in_seconds: 2 * 60 * 60,
            display_name: None,
            initial_source: None,
            back_to: None,
        }
    }

    /// As it was opened, and with the settings of now.
    pub fn going_back(settings: &Settings, room: LeftRoom) -> Self {
        Self {
            server: room.server.clone(),
            profile: room.profile,
            audio_scope: room.audio_scope.clone(),
            access_policy: room.access_policy,
            back_to: Some(room),
            ..Self::from_settings(settings)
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
        starts: bool,
    },
    Sharing(SharingState),
    Audio(clarity_client::OutgoingAudio),
    Expiry(u64),
    Grace(Duration),
    Reconnecting(bool),
    JoinRequested(JoinRequest),
    ViewerJoined {
        peer_id: String,
        name: Option<String>,
        friend_code: Option<String>,
    },
    ViewerName {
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
    SourceApplied(SecretString),
    ShareFailed(Problem),
    CaptureLost(&'static str),
    /// A picker finished; the source is shared only if its ticket is still
    /// current.
    Picked {
        ticket: u64,
        label: String,
        result: Result<SourceConfig, PickFailure>,
    },
    Ended(HostEnd),
}

pub struct PresenterLink {
    /// Only this presence server may receive the room's presenter secret.
    pub server: Option<String>,
    incoming: Receiver<Event>,
    commands: UnboundedSender<SessionCommand>,
    /// For the picker tasks `share` spawns.
    runtime: tokio::runtime::Handle,
    forward: Sender<Event>,
    repaint: egui::Context,
    profile: CaptureProfile,
    pub audio_scope: AudioScope,
    pub access_policy: RoomAccessPolicy,
    /// This room was left before.
    back_to: Option<Box<LeftRoom>>,
    #[cfg(windows)]
    pub awaits: Awaits,
    #[cfg(windows)]
    pub notify_first_frame: bool,
    #[cfg(windows)]
    pub feedback: Option<(Alert, String)>,
    pub source_label: String,
    /// The self-preview sink the broadcast writes captured frames into.
    frames: FrameSink,
}

/// Who can join.
pub fn watchers(policy: RoomAccessPolicy) -> &'static str {
    match policy {
        RoomAccessPolicy::Public => "Anyone with the link",
        RoomAccessPolicy::ApprovalRequired => "Only people you let in",
        RoomAccessPolicy::FriendsOnly => "Only your friends",
    }
}

/// The same at a glance.
pub fn access(policy: RoomAccessPolicy) -> (Icon, &'static str) {
    match policy {
        RoomAccessPolicy::Public => (Icon::Link, "Anyone with the link"),
        RoomAccessPolicy::ApprovalRequired => (Icon::Shield, "You let people in"),
        RoomAccessPolicy::FriendsOnly => (Icon::Lock, "Friends only"),
    }
}

/// The same as a sentence, which ends where it stands.
pub fn audience(policy: RoomAccessPolicy) -> String {
    format!("{} can watch", watchers(policy))
}

/// What removing somebody does, and what it does not.
pub fn removal(policy: RoomAccessPolicy) -> &'static str {
    match policy {
        RoomAccessPolicy::Public => "They stop watching, but can come back with the invite link.",
        RoomAccessPolicy::ApprovalRequired => "They stop watching, and have to ask to come back.",
        RoomAccessPolicy::FriendsOnly => "They stop watching, but can join again.",
    }
}

impl PresenterLink {
    /// Copies the invite link, and the tray says what it leads to.
    #[cfg(windows)]
    pub fn copy(&mut self, view: &PresenterView) {
        let Some(open) = view.open().filter(|open| !open.closing) else {
            return;
        };
        let along = match view.sound.goes_along() {
            Some(true) => self.audio_scope.along(),
            Some(false) | None => String::new(),
        };
        let copied = crate::quick_share::copy_invite(&open.viewer_url);
        let audience = (!view.offline()).then(|| audience(self.access_policy));
        let what = (open.share.sharing(), &*along, &*self.source_label);
        let alert = if copied { Alert::Copied } else { Alert::Failed };
        self.feedback = Some((alert, copy_receipt(copied, audience.as_deref(), what)));
    }

    /// Says that a press of Quick Share worked, once others can join and it is known what they
    /// hear. That is measured at once, unless this computer doesn't answer.
    #[cfg(windows)]
    fn answer_press(&mut self, ctx: &egui::Context, view: &PresenterView) {
        let Awaits::Sound(since) = self.awaits else {
            return;
        };
        if view.offline() {
            return;
        }
        let left = Awaits::MOMENT.saturating_sub(since.elapsed());
        if view.sound.goes_along().is_none() && !left.is_zero() {
            ctx.request_repaint_after(left);
            return;
        }
        self.awaits = Awaits::Nothing;
        self.copy(view);
    }

    /// Whoever waits for a press of Quick Share hears why it takes longer.
    #[cfg(windows)]
    fn press_delayed(&mut self, words: &str) {
        if self.awaits != Awaits::Nothing {
            self.feedback = Some((Alert::Failed, words.to_owned()));
        }
    }

    /// Or why nothing comes of it.
    #[cfg(windows)]
    fn press_failed(&mut self, words: &str) {
        self.press_delayed(words);
        self.awaits = Awaits::Nothing;
    }

    /// The way back into this room once the link is gone, while the server keeps it open.
    pub fn way_back(&self, view: &PresenterView, now: Instant) -> Option<LeftRoom> {
        let Some(open) = view.open() else {
            // The server has not let this app back in, so nothing has changed there.
            let same = self.back_to.as_deref().filter(|_| view.running())?;
            return (same.closes_at > now).then(|| same.clone());
        };
        Some(LeftRoom {
            server: self.server.clone()?,
            room_id: open.room_id.clone(),
            viewer_url: open.viewer_url.clone(),
            presenter_secret: open.presenter_secret.clone(),
            access_policy: self.access_policy,
            audio_scope: self.audio_scope.clone(),
            silenced: view.sound == RoomSound::Off,
            profile: self.profile,
            closes_at: view.stays_until(now)?,
        })
    }

    /// Starts the presenter lifecycle on the given runtime. Always returns a
    /// link; failures (bad server, room refused) arrive as an `Ended` status
    /// through [`pump`](Self::pump).
    pub fn start(
        runtime: &tokio::runtime::Handle,
        ctx: &egui::Context,
        config: PresenterConfig,
    ) -> Self {
        let (link, commands_rx) = Self::channels(runtime, ctx, config.profile);
        let link = Self {
            server: Some(config.server.clone()),
            audio_scope: config.audio_scope.clone(),
            access_policy: config.access_policy,
            back_to: config.back_to.clone().map(Box::new),
            ..link
        };
        let forward = link.forward.clone();
        let repaint = ctx.clone();
        runtime.spawn(run(
            config,
            commands_rx,
            link.frames.clone(),
            move |event| {
                let _ = forward.send(event);
                repaint.request_repaint();
            },
        ));
        link
    }

    /// A link to no session, for demo screenshots: commands go nowhere and
    /// no events arrive.
    #[cfg(any(test, debug_assertions))]
    pub fn detached(
        runtime: &tokio::runtime::Handle,
        ctx: &egui::Context,
        profile: CaptureProfile,
    ) -> Self {
        Self::channels(runtime, ctx, profile).0
    }

    #[cfg(test)]
    pub(crate) fn test_channels(
        runtime: &tokio::runtime::Handle,
        ctx: &egui::Context,
        profile: CaptureProfile,
    ) -> (Self, tokio::sync::mpsc::UnboundedReceiver<SessionCommand>) {
        Self::channels(runtime, ctx, profile)
    }

    /// The session behind it ends like this.
    #[cfg(all(test, windows))]
    pub(crate) fn test_end(&self, end: HostEnd) {
        let _ = self.forward.send(Event::Ended(end));
    }

    fn channels(
        runtime: &tokio::runtime::Handle,
        ctx: &egui::Context,
        profile: CaptureProfile,
    ) -> (Self, tokio::sync::mpsc::UnboundedReceiver<SessionCommand>) {
        let (forward, incoming) = channel();
        let (commands, receiver) = unbounded_channel();
        (
            Self {
                server: None,
                incoming,
                commands,
                runtime: runtime.clone(),
                forward,
                repaint: ctx.clone(),
                profile,
                audio_scope: AudioScope::Off,
                access_policy: RoomAccessPolicy::Public,
                back_to: None,
                #[cfg(windows)]
                notify_first_frame: true,
                #[cfg(windows)]
                feedback: None,
                source_label: String::new(),
                #[cfg(windows)]
                awaits: Awaits::Nothing,
                frames: FrameSink::default(),
            },
            receiver,
        )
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
    pub fn share(&self, source: Source, ticket: u64, label: String) {
        let forward = self.forward.clone();
        let repaint = self.repaint.clone();
        let profile = self.profile;
        self.runtime.spawn(async move {
            let result = open_source(source, profile).await;
            let _ = forward.send(Event::Picked {
                ticket,
                label,
                result,
            });
            repaint.request_repaint();
        });
    }

    /// Drains presenter events into `view` and uploads the newest captured
    /// frame as the self-preview texture. Cheap to call every frame. Says how
    /// the share ended, if nobody here stopped it.
    pub fn pump(&mut self, ctx: &egui::Context, view: &mut PresenterView) -> Option<Notice> {
        #[cfg(windows)]
        const NOT_SHARED: &str = "Quick Share couldn't start. Open Clarity Share to try again.";
        let mut over = None;
        while let Ok(event) = self.incoming.try_recv() {
            match event {
                Event::Opened {
                    room_id,
                    viewer_url,
                    presenter_secret,
                    starts,
                } => {
                    view.on(HostEvent::Opened {
                        room_id,
                        viewer_url,
                        presenter_secret,
                        starts,
                    });
                }
                Event::Audio(reading) => {
                    #[cfg(windows)]
                    let reading = if self.audio_scope == AudioScope::Unsupported {
                        clarity_client::OutgoingAudio::Unavailable(
                            AudioScope::NO_SINGLE_APPS.into(),
                        )
                    } else {
                        reading
                    };
                    if view.sharing() == Some(SharingState::Live) {
                        view.sound.measured(reading);
                    }
                }
                Event::SourceApplied(label) => self.source_label = label.expose_secret().to_owned(),
                Event::Sharing(sharing) => {
                    if sharing == SharingState::Idle {
                        self.source_label.clear();
                        // A frame of what just ended must not start the next share.
                        self.frames.clear();
                    }
                    view.pointer.clear();
                    view.on(HostEvent::Sharing(sharing));
                    #[cfg(windows)]
                    {
                        self.awaits = self.awaits.sharing(sharing, Instant::now());
                    }
                }
                Event::Expiry(seconds) => {
                    if view.open().is_some() {
                        view.countdown = Some(RoomCountdown {
                            seconds,
                            at: Instant::now(),
                        });
                    }
                }
                Event::Grace(grace) => view.grace = Some(grace),
                Event::Reconnecting(reconnecting) => {
                    #[cfg(windows)]
                    if reconnecting && !view.offline() {
                        self.press_delayed(UNREACHABLE);
                    }
                    let lost = reconnecting.then(Instant::now);
                    view.on(HostEvent::Reconnecting(lost));
                }
                Event::JoinRequested(request) => {
                    view.on(HostEvent::JoinRequested(request));
                }
                Event::ViewerJoined {
                    peer_id,
                    name,
                    friend_code,
                } => {
                    view.on(HostEvent::RequestGone(peer_id.clone()));
                    let card = view.viewers.entry(peer_id).or_default();
                    card.name = name.unwrap_or_else(|| "Guest".to_owned());
                    card.friend_code = friend_code;
                }
                Event::ViewerName { peer_id, name } => {
                    if let Some(card) = view.viewers.get_mut(&peer_id) {
                        card.name = name.unwrap_or_else(|| "Guest".to_owned());
                    }
                }
                Event::ViewerLeft { peer_id } => {
                    view.on(HostEvent::RequestGone(peer_id.clone()));
                    view.viewers.remove(&peer_id);
                }
                Event::ViewerConnection { peer_id, connected } => {
                    if let Some(card) = view.viewers.get_mut(&peer_id) {
                        card.connected = connected;
                    }
                }
                Event::ViewerStats(peer_id, stats) => {
                    let Some(card) = view.viewers.get_mut(&peer_id) else {
                        continue;
                    };
                    let name = std::mem::take(&mut card.name);
                    let connected = card.connected;
                    *card = ViewerCard {
                        name: if name.is_empty() {
                            "Guest".to_owned()
                        } else {
                            name
                        },
                        friend_code: card.friend_code.take(),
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
                    let Some(viewer) = view.viewers.get_mut(&peer_id) else {
                        continue;
                    };
                    let name = viewer.name.clone();
                    let now = Instant::now();
                    match signal {
                        StageSignal::Point { x, y }
                            if view.pointer.point(now, name.clone(), x, y) =>
                        {
                            self.command(SessionCommand::Marker(StageSignal::Marker {
                                name,
                                x,
                                y,
                            }));
                            ctx.request_repaint_after(Duration::from_secs(2));
                        }
                        StageSignal::FirstFrame => {
                            viewer.connected = true;
                            if !view.receipt.confirm(&peer_id, now) {
                                continue;
                            }
                            // The header says it for a while, and then goes back.
                            ctx.request_repaint_after(Receipt::NEWS);
                            #[cfg(windows)]
                            {
                                self.feedback = self.feedback.take().or_else(|| {
                                    self.notify_first_frame.then(|| {
                                        (
                                            Alert::FirstFrame,
                                            "A viewer can see your screen.".to_owned(),
                                        )
                                    })
                                });
                            }
                        }
                        _ => {}
                    }
                }
                Event::Chat { sender, text } => {
                    push_chat_message(&mut view.messages, sender, text, ChatOrigin::Unread);
                }
                Event::CaptureLost(message) => {
                    view.on(HostEvent::CaptureLost(message));
                    over = Some(Notice::SourceGone);
                }
                Event::ShareFailed(problem) => {
                    #[cfg(windows)]
                    self.press_failed(NOT_SHARED);
                    view.on(HostEvent::ShareFailed(problem));
                }
                Event::Picked {
                    ticket,
                    label,
                    result,
                } => {
                    let (outcome, source) = match result {
                        Ok(source) => (Ok(()), Some(source)),
                        Err(reason) => (Err(reason), None),
                    };
                    #[cfg(windows)]
                    if outcome.is_err() {
                        self.press_failed(NOT_SHARED);
                    }
                    let effect = view.on(HostEvent::Picked {
                        ticket,
                        result: outcome,
                    });
                    if effect == HostEffect::StartShare
                        && let Some(source) = source
                    {
                        self.command(SessionCommand::StartReviewedShare(
                            source,
                            SecretString::from(label),
                        ));
                    }
                    // Otherwise a stale pick's source drops here, releasing
                    // the capture without ever sharing it.
                }
                Event::Ended(end) => {
                    if matches!(view.stage(), HostStage::Live { .. } | HostStage::Paused) {
                        over = Some(Notice::ShareEnded);
                    }
                    #[cfg(windows)]
                    {
                        self.awaits = self.awaits.sharing(SharingState::Idle, Instant::now());
                        self.press_failed(match view.open() {
                            Some(_) => NOT_SHARED,
                            None => "Quick Share couldn't open a room. Check your connection.",
                        });
                    }
                    view.on(HostEvent::Ended(end));
                }
            }
        }

        #[cfg(windows)]
        self.answer_press(ctx, view);

        if !view.takes_frames() {
            self.frames.clear();
        } else if view.pixels().is_none() {
            // The room is live from the first frame on, whatever page is open.
            self.refresh(ctx, &mut view.picture);
        }
        over
    }

    /// Takes the newest frame, and the next one draws the app again. Call it
    /// when the preview is drawn: while nobody looks at it, nothing has to be.
    pub fn refresh(&self, ctx: &egui::Context, picture: &mut Motion) {
        picture.refresh(ctx, &self.frames);
    }
}

async fn run(
    config: PresenterConfig,
    commands: tokio::sync::mpsc::UnboundedReceiver<SessionCommand>,
    preview_frames: FrameSink,
    emit: impl Fn(Event),
) {
    let invalid =
        || HostEnd::Failed("The server address isn't valid. Check it in Settings.".into());
    let Ok(server) = Url::parse(&config.server) else {
        emit(Event::Ended(invalid()));
        return;
    };

    let created = config.back_to.is_none();
    let (room_id, viewer_url, presenter_secret) = match config.back_to {
        Some(room) => (room.room_id, room.viewer_url, room.presenter_secret),
        None => match create_room(
            &server,
            RoomOptions {
                maximum_viewers: MOST_VIEWERS,
                expires_in_seconds: config.expires_in_seconds,
                access_policy: config.access_policy,
                allowed_friend_codes: config.allowed_friend_codes,
            },
        )
        .await
        {
            Ok(room) => (room.room_id, room.viewer_url, room.presenter_secret.into()),
            Err(error) => {
                eprintln!("clarity: the room was not created: {error}");
                emit(Event::Ended(match error {
                    RoomError::InvalidServer => invalid(),
                    RoomError::Unreachable(_) => HostEnd::CreateFailed(
                        "Can't reach the server. Check your connection, then try again.".into(),
                    ),
                    RoomError::Declined(answer) => {
                        HostEnd::CreateFailed(format!("The server answered: {answer}"))
                    }
                }));
                return;
            }
        },
    };
    let Ok(endpoints) = server_endpoints(&server) else {
        emit(Event::Ended(invalid()));
        return;
    };
    // Only the server knows whether a room that was left is still there. It
    // says so when it lets this app in.
    let mut opens = Some(Event::Opened {
        room_id: room_id.clone(),
        viewer_url,
        presenter_secret: presenter_secret.clone(),
        starts: config.initial_source.is_some(),
    });
    if created && let Some(opened) = opens.take() {
        emit(opened);
    }

    // A dev/screenshot aid may share immediately; the normal flow opens idle
    // and shares from the room UI.
    let source = match config.initial_source {
        Some(kind) => match open_source(kind, config.profile).await {
            Ok(source) => Some(source),
            Err(PickFailure::Cancelled) => None,
            Err(PickFailure::Failed(problem)) => {
                emit(Event::ShareFailed(problem));
                None
            }
        },
        None => None,
    };

    let (audio, audio_filter) = config.audio_scope.capture();
    let (updates, mut updates_rx) = tokio::sync::mpsc::unbounded_channel::<PresenterUpdate>();
    let session = PresenterSession::start(
        PresenterSessionConfig {
            room_id,
            presenter_secret,
            signaling_url: endpoints.signaling_url,
            origin: endpoints.origin,
            source,
            audio,
            audio_filter,
            video_codecs: config.video_codecs.clone(),
            frame_rate: config.profile.fps(),
            capture_ceiling: Some(config.max_capture),
            bitrate_kbps: bitrate_for(config.profile),
            adaptive: true,
            force_relay: config.force_relay,
            preview_frames: Some(preview_frames),
            display_name: config.display_name,
            // Whoever may come in without a question does.
            auto_approve: config.access_policy != RoomAccessPolicy::ApprovalRequired,
        },
        updates,
        commands,
    );

    let session = tokio::spawn(session.run());
    while let Some(update) = updates_rx.recv().await {
        if let PresenterUpdate::Signaling(SignalingState::Connected) = update
            && let Some(opened) = opens.take()
        {
            emit(opened);
        }
        forward_update(update, &emit);
    }
    let end = match session.await {
        Ok(Ok(PresenterEnd::RoomClosed)) => HostEnd::Closed,
        Ok(Ok(PresenterEnd::CloseUnconfirmed)) => HostEnd::CloseUnconfirmed,
        Ok(Ok(PresenterEnd::RoomExpired)) => HostEnd::Expired,
        // The link is gone, so nobody is told.
        Ok(Ok(PresenterEnd::Left)) => return,
        Ok(Err(error)) => {
            eprintln!("clarity: the hosted room failed: {error}");
            match error {
                PresenterError::SignalingEnded => HostEnd::Failed(
                    "The connection to the server was lost and didn't come back.".into(),
                ),
                // It was closed while this app was away.
                PresenterError::AuthenticationFailed(_) if opens.is_some() => HostEnd::Closed,
                // The server knew the secret before.
                PresenterError::AuthenticationFailed(_) => HostEnd::Lost,
                PresenterError::BroadcastStart(error) => {
                    HostEnd::Failed(format!("Sharing isn't possible on this computer: {error}."))
                }
                PresenterError::Broadcast(_) => {
                    HostEnd::Failed("Sharing stopped working on this computer.".into())
                }
            }
        }
        Err(_) => HostEnd::Failed("Something went wrong in Clarity Share.".to_owned()),
    };
    emit(Event::Ended(end));
}

fn forward_update(update: PresenterUpdate, emit: &impl Fn(Event)) {
    match update {
        PresenterUpdate::Signaling(state) => {
            if let Some(lost) = state.server_lost() {
                emit(Event::Reconnecting(lost));
            }
        }
        PresenterUpdate::Audio(reading) => emit(Event::Audio(reading)),
        PresenterUpdate::SourceApplied(label) => emit(Event::SourceApplied(label)),
        PresenterUpdate::SharingState(state) => emit(Event::Sharing(state)),
        PresenterUpdate::RoomExpiry { expires_in_seconds } => {
            emit(Event::Expiry(expires_in_seconds));
        }
        PresenterUpdate::Grace(grace) => emit(Event::Grace(grace)),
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
            friend_code,
        } => emit(Event::ViewerJoined {
            peer_id,
            name: display_name,
            friend_code,
        }),
        PresenterUpdate::ViewerName {
            peer_id,
            display_name,
        } => emit(Event::ViewerName {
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
            emit(Event::ShareFailed(Problem::refused(message)));
        }
    }
}

/// Audio policy fixed when a room opens. The picker describes this same policy.
/// Filtered follows eligible applications as they start or stop. Off and
/// Unsupported both send video only. All explicitly includes the output mix.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AudioScope {
    Off,
    Filtered,
    #[cfg(windows)]
    Unsupported,
    #[cfg(windows)]
    All,
    #[cfg(windows)]
    Application(String),
}

impl AudioScope {
    /// Why nothing goes along, although it was wanted.
    #[cfg(windows)]
    pub const NO_SINGLE_APPS: &str =
        "This version of Windows can't share the sound of single apps.";

    /// Whether a room with this never has any sound.
    pub fn silent(&self) -> bool {
        match self {
            Self::Off => true,
            #[cfg(windows)]
            Self::Unsupported => true,
            _ => false,
        }
    }

    /// What a room shares while sound is on in Settings.
    pub fn about_setting() -> &'static str {
        #[cfg(windows)]
        if Self::from_setting(true) == Self::Unsupported {
            return Self::NO_SINGLE_APPS;
        }
        "What your apps play, whatever you share. Never Discord, and never your microphone."
    }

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

    pub(crate) fn capture(
        &self,
    ) -> (
        AudioCapture,
        Option<clarity_client::audio_apps::AudioFilter>,
    ) {
        use clarity_client::audio_apps::AudioFilter;
        match self {
            _ if crate::trial() => (AudioCapture::Disabled, None),
            Self::Off => (AudioCapture::Disabled, None),
            #[cfg(windows)]
            Self::Unsupported => (AudioCapture::Disabled, None),
            #[cfg(windows)]
            Self::All => (AudioCapture::SystemMix, None),
            #[cfg(windows)]
            Self::Application(name) => (
                AudioCapture::Streams { targets: vec![] },
                Some(AudioFilter::Application(name.clone())),
            ),
            Self::Filtered => (
                AudioCapture::Streams { targets: vec![] },
                Some(AudioFilter::Except(
                    clarity_client::audio_apps::default_excluded(),
                )),
            ),
        }
    }

    /// What to do while nothing plays.
    pub fn play_something(&self) -> &'static str {
        #[cfg(windows)]
        if let Self::Application(_) = self {
            return "Nothing yet. Play something in the app you chose.";
        }
        "Nothing yet. Play something in an app to share it."
    }

    /// What to do about a share without sound.
    pub fn what_helps(&self) -> &'static str {
        #[cfg(windows)]
        if *self == Self::Unsupported {
            return Self::NO_SINGLE_APPS;
        }
        "Change the source to add it."
    }

    /// Says that sound goes along, to whoever shares without a look at the picker. Empty when none
    /// does.
    #[cfg(windows)]
    pub fn along(&self) -> String {
        match self {
            Self::Off | Self::Unsupported => String::new(),
            Self::Filtered => "Sound from your apps goes along, except Discord.".into(),
            Self::All => "All sound on this computer goes along, calls too.".into(),
            Self::Application(name) => format!("Sound from {name} goes along."),
        }
    }

    #[cfg(windows)]
    pub fn picker_description(self) -> String {
        use clarity_client::audio_apps::{
            DefaultAudioDecision, NoAudioReason, default_audio_exclusion, default_excluded,
        };
        match self {
            // Nor does it look at what plays on this computer.
            _ if crate::trial() => "No sound. This build only shares a test pattern.".into(),
            Self::Off => "No sound. It's off for this room.".into(),
            Self::Unsupported => {
                "No sound. This version of Windows can't share it for single apps.".into()
            }
            Self::Application(name) => {
                format!("Sound from {name} and what it starts. Never from Discord.")
            }
            Self::All => "All sound on this computer, including calls and notifications.".into(),
            Self::Filtered => {
                let excluded = default_excluded();
                let heard = match default_audio_exclusion(&excluded) {
                    DefaultAudioDecision::Share(apps) => {
                        let mut names: Vec<_> = apps.iter().map(|app| app.display_name()).collect();
                        names.sort();
                        names.dedup();
                        format!("{}, and apps that play something later", names.join(", "))
                    }
                    DefaultAudioDecision::NoAudio(NoAudioReason::GraphUnreadable(_)) => {
                        "your apps".into()
                    }
                    DefaultAudioDecision::NoAudio(_) => {
                        "apps as soon as they play something".into()
                    }
                };
                let never: Vec<_> = excluded
                    .iter()
                    .map(|app| crate::host::capitalized(app))
                    .collect();
                format!("Sound from {heard}. Never from {}.", never.join(" or "))
            }
        }
    }
}

/// What the tray says about an invite link: who can watch, and then what they get, with its sound
/// and its name. A long name may be cut, so it comes last. Without an `audience` the server is out
/// of reach, and nobody can join.
#[cfg(windows)]
fn copy_receipt(
    copied: bool,
    audience: Option<&str>,
    (sharing, sound, source): (SharingState, &str, &str),
) -> String {
    let link = if copied {
        "Invite link copied"
    } else {
        "The invite link couldn't be copied. Copy it in the room"
    };
    let Some(audience) = audience else {
        return format!("{link}. {UNREACHABLE}");
    };
    let stop = "Use the tray icon to stop";
    let what = match source {
        "" => "your screen",
        named => named,
    };
    let state = match sharing {
        SharingState::Live => format!("{sound} {stop}. You're sharing {what}."),
        SharingState::Paused => format!("{stop}. Sharing is paused."),
        SharingState::Idle => "Nothing is shared yet.".to_owned(),
    };
    format!("{link}. {audience}. {}", state.trim_start())
}

async fn open_source(source: Source, profile: CaptureProfile) -> Result<SourceConfig, PickFailure> {
    let pattern = |pattern| {
        SourceConfig::Synthetic(SyntheticSource {
            frame_rate: profile.fps(),
            ..pattern
        })
    };
    match source {
        Source::Pattern(chosen) => Ok(pattern(chosen)),
        // Whatever asked for it, such as the shortcut from another app.
        _ if crate::trial() => Ok(pattern(TEST_PATTERN)),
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
        Source::Target { target, tone_map } => CaptureStream::open(CaptureRequest {
            show_cursor: true,
            target: Some(target),
            ..Default::default()
        })
        .await
        .map(|stream| SourceConfig::Screen(stream.with_hdr_tone_mapping(tone_map)))
        // The only failure here is a target that is gone, and it says so.
        .map_err(|error| match error {
            CaptureError::Failed(gone) => PickFailure::Failed(Problem::plain(&gone)),
            other => failed(other),
        }),
    }
}

async fn open_screen(request: CaptureRequest) -> Result<SourceConfig, PickFailure> {
    CaptureStream::open(request)
        .await
        .map(SourceConfig::Screen)
        .map_err(failed)
}

fn failed(error: CaptureError) -> PickFailure {
    match error {
        CaptureError::Cancelled => PickFailure::Cancelled,
        CaptureError::Unavailable => PickFailure::Failed(Problem::gap(&Gap::Desktop)),
        other => PickFailure::Failed(Problem::refused(other.to_string())),
    }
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
#[path = "presenter_controls_test.rs"]
mod controls_test;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_frame_from_before_the_stop_never_starts_the_next_share() {
        let runtime = tokio::runtime::Runtime::new().expect("a runtime");
        let ctx = egui::Context::default();
        let profile = CaptureProfile::default();
        let (mut link, _told) = PresenterLink::channels(runtime.handle(), &ctx, profile);
        let mut view = PresenterView::creating(12_000);
        link.receive(opened());
        link.receive(Event::Sharing(SharingState::Live));
        link.show(2);
        link.pump(&ctx, &mut view);
        assert_eq!(view.pixels(), Some((2, 2)));
        link.receive(Event::Sharing(SharingState::Idle));
        link.pump(&ctx, &mut view);
        // One that was still on its way.
        link.show(2);
        link.pump(&ctx, &mut view);
        assert_eq!(view.pixels(), None);
        // A window in the background handles all of it at once.
        link.receive(Event::Sharing(SharingState::Live));
        link.receive(Event::Sharing(SharingState::Idle));
        link.show(2);
        link.receive(Event::Sharing(SharingState::Live));
        link.pump(&ctx, &mut view);
        assert_eq!(view.pixels(), None);
        link.show(4);
        link.pump(&ctx, &mut view);
        assert_eq!(view.pixels(), Some((4, 4)));
    }

    fn opened() -> Event {
        Event::Opened {
            room_id: "ROOM1234".into(),
            viewer_url: "https://one.example/r/ROOM1234#k".into(),
            presenter_secret: SecretString::from("secret"),
            starts: false,
        }
    }

    #[test]
    fn the_app_hears_once_that_what_was_shared_is_gone() {
        let runtime = tokio::runtime::Runtime::new().expect("a runtime");
        let ctx = egui::Context::default();
        let (mut link, _told) =
            PresenterLink::channels(runtime.handle(), &ctx, CaptureProfile::Text);
        let mut view = PresenterView::creating(12_000);
        link.receive(opened());
        link.receive(Event::Sharing(SharingState::Live));
        assert_eq!(link.pump(&ctx, &mut view), None);
        link.receive(Event::Sharing(SharingState::Idle));
        assert_eq!(link.pump(&ctx, &mut view), None, "somebody stopped it");
        link.receive(Event::CaptureLost("The shared window closed."));
        assert_eq!(link.pump(&ctx, &mut view), Some(Notice::SourceGone));
        assert_eq!(link.pump(&ctx, &mut view), None);
    }

    #[test]
    fn the_app_hears_once_that_a_share_ended_with_its_room() {
        let runtime = tokio::runtime::Runtime::new().expect("a runtime");
        let ctx = egui::Context::default();
        let ends = |sharing, closing: bool| {
            let (mut link, _told) =
                PresenterLink::channels(runtime.handle(), &ctx, CaptureProfile::Text);
            let mut view = PresenterView::creating(12_000);
            link.receive(opened());
            link.receive(Event::Sharing(sharing));
            assert_eq!(link.pump(&ctx, &mut view), None);
            if closing {
                view.on(HostEvent::Close);
            }
            link.receive(Event::Ended(HostEnd::Expired));
            let over = link.pump(&ctx, &mut view);
            assert_eq!(link.pump(&ctx, &mut view), None);
            over
        };
        for sharing in [SharingState::Live, SharingState::Paused] {
            assert_eq!(ends(sharing, false), Some(Notice::ShareEnded));
            assert_eq!(ends(sharing, true), None, "somebody closed it");
        }
        assert_eq!(ends(SharingState::Idle, false), None, "nobody saw anything");
    }

    /// A link whose press of Quick Share is still at work.
    #[cfg(windows)]
    fn pressed(
        runtime: &tokio::runtime::Runtime,
        ctx: &egui::Context,
    ) -> (
        PresenterLink,
        tokio::sync::mpsc::UnboundedReceiver<SessionCommand>,
        PresenterView,
    ) {
        let (mut link, told) = PresenterLink::channels(runtime.handle(), ctx, CaptureProfile::Text);
        link.awaits = Awaits::Share;
        link.audio_scope = AudioScope::Filtered;
        (link, told, PresenterView::creating(12_000))
    }

    /// Nobody looks at the window then, so the tray says how it went.
    #[cfg(windows)]
    #[test]
    fn quick_share_says_when_it_shares_and_when_it_cannot() {
        const NO_ROOM: &str = "Quick Share couldn't open a room. Check your connection.";
        const NOT_SHARED: &str = "Quick Share couldn't start. Open Clarity Share to try again.";
        let runtime = tokio::runtime::Runtime::new().expect("a runtime");
        let ctx = egui::Context::default();
        let ended = || Event::Ended(HostEnd::CreateFailed("No answer.".into()));
        let failed = || Event::ShareFailed(Problem::plain("The display is gone."));
        let gone = || Event::Picked {
            ticket: 1,
            label: "Display 1".into(),
            result: Err(PickFailure::Failed(Problem::plain("The display is gone."))),
        };
        for (events, words) in [
            (vec![ended()], NO_ROOM),
            (vec![opened(), ended()], NOT_SHARED),
            (vec![opened(), failed()], NOT_SHARED),
            (vec![opened(), gone()], NOT_SHARED),
        ] {
            let (mut link, _told, mut view) = pressed(&runtime, &ctx);
            events.into_iter().for_each(|event| link.receive(event));
            link.pump(&ctx, &mut view);
            assert_eq!(link.feedback.take(), Some((Alert::Failed, words.into())));
            // Whatever fails in the window later is told there.
            link.receive(failed());
            link.pump(&ctx, &mut view);
            assert_eq!(link.feedback, None);
        }

        // Once others saw it, one notice says that they don't any more.
        let (mut link, _told, mut view) = pressed(&runtime, &ctx);
        for event in [opened(), Event::Sharing(SharingState::Live), ended()] {
            link.receive(event);
        }
        assert_eq!(link.pump(&ctx, &mut view), Some(Notice::ShareEnded));
        assert_eq!(link.feedback, None);

        // In a room that is open already.
        let (mut link, mut told, mut view) = pressed(&runtime, &ctx);
        link.receive(opened());
        link.pump(&ctx, &mut view);
        let HostEffect::Pick(ticket) = view.on(HostEvent::Share) else {
            panic!("nothing is shared yet")
        };
        link.receive(Event::Picked {
            ticket,
            label: "Display 1".into(),
            result: Ok(SourceConfig::Idle),
        });
        link.pump(&ctx, &mut view);
        assert!(matches!(
            told.try_recv(),
            Ok(SessionCommand::StartReviewedShare(..))
        ));
        assert_eq!(link.feedback, None, "it is not on yet");
        link.receive(Event::SourceApplied(SecretString::from("Display 1")));
        link.receive(Event::Sharing(SharingState::Live));
        link.pump(&ctx, &mut view);
        assert_eq!(link.feedback, None, "nobody knows what the others hear");
        link.receive(plays(&["Halo"], 0));
        link.pump(&ctx, &mut view);
        const LINK: &str = "Invite link copied. Anyone with the link can watch.";
        const SHARED: &str = "Use the tray icon to stop. You're sharing Display 1.";
        let along = "Sound from your apps goes along, except Discord.";
        let words = format!("{LINK} {along} {SHARED}");
        assert_eq!(link.feedback.take(), Some((Alert::Copied, words)));
        // The next press says what is true by then.
        link.receive(plays(&[], 1));
        link.pump(&ctx, &mut view);
        assert_eq!(link.feedback, None, "one press, one notice");
        link.copy(&view);
        let silent = Some((Alert::Copied, format!("{LINK} {SHARED}")));
        assert_eq!(link.feedback.take(), silent, "what plays can't be shared");
        view.sound = RoomSound::Off;
        link.copy(&view);
        assert_eq!(link.feedback.take(), silent);
        view.on(HostEvent::Close);
        link.copy(&view);
        assert_eq!(link.feedback, None, "the link leads nowhere any more");
    }

    #[cfg(windows)]
    fn plays(apps: &[&str], missing: usize) -> Event {
        Event::Audio(clarity_client::OutgoingAudio::Applications {
            sources: apps.iter().map(|app| app.to_string()).collect(),
            missing,
            dbfs: -30,
        })
    }

    #[cfg(windows)]
    #[test]
    fn the_notice_of_quick_share_promises_no_sound_that_nobody_hears() {
        const SHARED: &str = "Invite link copied. Anyone with the link can watch. \
                              Use the tray icon to stop. You're sharing your screen.";
        let runtime = tokio::runtime::Runtime::new().expect("a runtime");
        let ctx = egui::Context::default();
        let shares = || {
            let (mut link, told, mut view) = pressed(&runtime, &ctx);
            link.receive(opened());
            link.receive(Event::Sharing(SharingState::Live));
            link.pump(&ctx, &mut view);
            assert_eq!(link.feedback, None);
            (link, told, view)
        };
        let (mut link, _told, mut view) = shares();
        let none = clarity_client::OutgoingAudio::Unavailable("no sound device".into());
        link.receive(Event::Audio(none));
        link.pump(&ctx, &mut view);
        assert_eq!(link.feedback, Some((Alert::Copied, SHARED.into())));

        // This computer doesn't say what plays.
        let (mut link, _told, mut view) = shares();
        let moment = Instant::now().checked_sub(Awaits::MOMENT);
        link.awaits = Awaits::Sound(moment.expect("this computer runs for longer"));
        link.pump(&ctx, &mut view);
        assert_eq!(link.feedback, Some((Alert::Copied, SHARED.into())));
    }

    #[cfg(windows)]
    #[test]
    fn quick_share_says_that_it_worked_only_once_others_can_join() {
        let runtime = tokio::runtime::Runtime::new().expect("a runtime");
        let ctx = egui::Context::default();
        let (mut link, _told, mut view) = pressed(&runtime, &ctx);
        let mut hears = |link: &mut PresenterLink, event| {
            link.receive(event);
            link.pump(&ctx, &mut view);
            link.feedback.take()
        };
        assert_eq!(hears(&mut link, opened()), None);
        let lost = hears(&mut link, Event::Reconnecting(true));
        assert_eq!(lost, Some((Alert::Failed, UNREACHABLE.into())));
        let again = hears(&mut link, Event::Reconnecting(true));
        assert_eq!(again, None, "it is still away");
        for event in [Event::Sharing(SharingState::Live), plays(&["Halo"], 0)] {
            assert_eq!(hears(&mut link, event), None);
        }
        let (alert, shared) = hears(&mut link, Event::Reconnecting(false)).expect("a notice");
        assert_eq!(alert, Alert::Copied);
        assert!(shared.starts_with("Invite link copied. Anyone with the link can watch."));

        // Whoever wants the link gets it, and hears that it leads nowhere yet.
        let lost = hears(&mut link, Event::Reconnecting(true));
        assert_eq!(lost, None, "that press was answered");
        link.copy(&view);
        let words = format!("Invite link copied. {UNREACHABLE}");
        assert_eq!(link.feedback, Some((Alert::Copied, words)));
    }

    #[test]
    fn a_room_that_was_left_runs_again_as_it_was_with_the_settings_of_now() {
        let runtime = tokio::runtime::Runtime::new().expect("a runtime");
        let ctx = egui::Context::default();
        let (mut link, _told) =
            PresenterLink::channels(runtime.handle(), &ctx, CaptureProfile::Motion);
        link.server = Some("https://one.example".into());
        link.access_policy = RoomAccessPolicy::ApprovalRequired;
        let mut view = PresenterView::creating(12_000);
        link.receive(opened());
        link.pump(&ctx, &mut view);
        let now = Instant::now();
        let left = link.way_back(&view, now);
        assert_eq!(left, None, "the server has not said how long it waits");
        link.receive(Event::Grace(Duration::from_secs(60)));
        link.pump(&ctx, &mut view);
        let left = link.way_back(&view, now).expect("a way back");
        assert_eq!(left.closes_at, now + Duration::from_secs(60));
        assert!(!left.silenced);
        view.sound.switch();
        let left = link.way_back(&view, now).expect("a way back");
        assert!(left.silenced, "its sound stays off");

        // Another server since then, and the address of this computer stays private.
        let settings = Settings {
            signaling_server: "https://two.example".into(),
            always_relay: true,
            ..Settings::default()
        };
        let config = PresenterConfig::going_back(&settings, left.clone());
        assert_eq!(config.server, "https://one.example");
        assert_eq!(config.profile, CaptureProfile::Motion);
        assert_eq!(config.audio_scope, AudioScope::Off);
        assert_eq!(config.access_policy, RoomAccessPolicy::ApprovalRequired);
        assert!(config.force_relay && config.initial_source.is_none());
        assert_eq!(config.back_to.as_ref(), Some(&left));

        view.on(HostEvent::Close);
        assert_eq!(link.way_back(&view, now), None, "it closes");

        // Going back can be given up before the server has answered.
        let closes_at = left.closes_at;
        link.back_to = Some(Box::new(left));
        let mut view = PresenterView::creating(12_000);
        let still = link.way_back(&view, now).expect("still a way back");
        assert_eq!(still.closes_at, closes_at);
        assert_eq!(link.way_back(&view, closes_at), None, "its time is over");
        view.on(HostEvent::Ended(HostEnd::Closed));
        assert_eq!(link.way_back(&view, now), None, "it was closed");
    }

    /// Stands in for a server that creates rooms and lets nobody into them.
    fn server_that_lets_nobody_in() -> String {
        use std::io::{Read, Write};
        let door = std::net::TcpListener::bind("127.0.0.1:0").expect("a port");
        let address = door.local_addr().expect("an address");
        let room = serde_json::to_string(&clarity_protocol::CreateRoomResponse {
            protocol_version: clarity_protocol::PROTOCOL_VERSION,
            room_id: "ROOM1234".into(),
            presenter_secret: "secret".into(),
            presenter_path: "/present/ROOM1234".into(),
            viewer_url: format!("http://{address}/r/ROOM1234#k"),
            expires_at: "2030-01-01T00:00:00Z".into(),
            maximum_viewers: MOST_VIEWERS,
            access_policy: RoomAccessPolicy::Public,
        })
        .expect("a room");
        std::thread::spawn(move || {
            for mut visitor in door.incoming().flatten() {
                let mut request = Vec::new();
                let _ = visitor.set_read_timeout(Some(Duration::from_millis(50)));
                // Until nothing more comes. What stays unread would cut the answer off.
                let _ = visitor.read_to_end(&mut request);
                if request.starts_with(b"POST") {
                    let length = room.len();
                    let _ = write!(
                        visitor,
                        "HTTP/1.1 201 Created\r\ncontent-type: application/json\r\n\
                         content-length: {length}\r\nconnection: close\r\n\r\n{room}"
                    );
                }
            }
        });
        format!("http://{address}")
    }

    /// Nobody knows whether a room that was left is still there. One that was just made is, and
    /// says at once that what it is for is on its way.
    #[test]
    fn a_room_that_was_left_opens_only_once_the_server_lets_this_app_in() {
        let runtime = tokio::runtime::Runtime::new().expect("a runtime");
        let ctx = egui::Context::default();
        let settings = Settings {
            signaling_server: server_that_lets_nobody_in(),
            include_system_audio: false,
            ..Settings::default()
        };
        let asked = |config| {
            let mut link = PresenterLink::start(runtime.handle(), &ctx, config);
            let mut view = PresenterView::creating(12_000);
            let patience = Instant::now() + Duration::from_secs(20);
            while !view.offline() {
                assert!(Instant::now() < patience, "nobody asked the server");
                std::thread::sleep(Duration::from_millis(10));
                link.pump(&ctx, &mut view);
            }
            view
        };
        let left = LeftRoom {
            server: settings.signaling_server.clone(),
            ..crate::room::demo::left_room()
        };
        let view = asked(PresenterConfig::going_back(&settings, left));
        assert_eq!(view.stage(), HostStage::Opening);
        let view = asked(PresenterConfig {
            initial_source: Some(Source::Pattern(TEST_PATTERN)),
            ..PresenterConfig::from_settings(&settings)
        });
        assert_eq!(view.stage(), HostStage::Starting);
    }

    #[cfg(windows)]
    #[test]
    fn the_first_frame_notice_carries_one_sound_only_when_enabled() {
        let runtime = tokio::runtime::Runtime::new().expect("a runtime");
        let ctx = egui::Context::default();
        for enabled in [true, false] {
            let (mut link, _told) =
                PresenterLink::channels(runtime.handle(), &ctx, CaptureProfile::Text);
            link.notify_first_frame = enabled;
            let mut view = PresenterView::creating(12_000);
            link.receive(opened());
            link.receive(Event::Sharing(SharingState::Live));
            link.receive(Event::ViewerJoined {
                peer_id: "p1".into(),
                name: Some("Mara".into()),
                friend_code: None,
            });
            for first in [true, false] {
                link.receive(Event::Stage {
                    peer_id: "p1".into(),
                    signal: clarity_protocol::StageSignal::FirstFrame,
                });
                link.pump(&ctx, &mut view);
                let expected = (enabled && first)
                    .then(|| (Alert::FirstFrame, "A viewer can see your screen.".into()));
                assert_eq!(link.feedback.take(), expected);
            }
        }
    }

    #[test]
    fn a_departed_viewer_cannot_return_through_a_late_name_connection_or_measurement() {
        let runtime = tokio::runtime::Runtime::new().unwrap();
        let ctx = egui::Context::default();
        let (mut link, _told) =
            PresenterLink::channels(runtime.handle(), &ctx, CaptureProfile::Text);
        let mut view = PresenterView::creating(12_000);
        link.receive(opened());
        link.receive(Event::ViewerJoined {
            peer_id: "p".into(),
            name: None,
            friend_code: None,
        });
        link.pump(&ctx, &mut view);
        assert!(!view.viewers["p"].connected);
        let rename = || Event::ViewerName {
            peer_id: "p".into(),
            name: Some("New name".into()),
        };
        let connection = |connected| Event::ViewerConnection {
            peer_id: "p".into(),
            connected,
        };
        link.receive(rename());
        link.receive(connection(true));
        link.pump(&ctx, &mut view);
        assert!(view.viewers["p"].connected);
        assert_eq!(view.viewers["p"].name, "New name");
        link.receive(connection(false));
        link.pump(&ctx, &mut view);
        assert!(!view.viewers["p"].connected);
        link.receive(Event::ViewerLeft {
            peer_id: "p".into(),
        });
        link.receive(connection(true));
        link.receive(rename());
        link.receive(Event::ViewerStats("p".into(), ViewerCard::default()));
        link.receive(Event::Stage {
            peer_id: "p".into(),
            signal: clarity_protocol::StageSignal::FirstFrame,
        });
        link.pump(&ctx, &mut view);
        assert!(view.viewers.is_empty());
    }

    #[test]
    fn measurements_never_change_who_someone_is() {
        let runtime = tokio::runtime::Runtime::new().expect("a runtime");
        let ctx = egui::Context::default();
        let profile = CaptureProfile::default();
        let (mut link, _told) = PresenterLink::channels(runtime.handle(), &ctx, profile);
        let mut view = PresenterView::creating(12_000);
        let code = Some("clr-9QF2-X1LM".to_owned());
        link.receive(Event::ViewerJoined {
            peer_id: "p1".into(),
            name: Some("Mara".into()),
            friend_code: code.clone(),
        });
        link.receive(Event::ViewerConnection {
            peer_id: "p1".into(),
            connected: true,
        });
        let sample = ViewerCard {
            bitrate_kbps: Some(2_000),
            ..Default::default()
        };
        link.receive(Event::ViewerStats("p1".into(), sample));
        link.pump(&ctx, &mut view);
        let card = &view.viewers["p1"];
        assert_eq!((card.name.as_str(), &card.friend_code), ("Mara", &code));
        assert_eq!((card.connected, card.bitrate_kbps), (true, Some(2_000)));
    }

    impl PresenterLink {
        fn receive(&self, event: Event) {
            self.forward.send(event).expect("the link listens");
        }

        fn show(&self, size: u32) {
            self.frames.put(crate::viewer::test_frame(size));
        }
    }
}

#[cfg(all(test, windows))]
mod audio_tests {
    use super::*;

    #[test]
    fn the_tray_says_who_can_watch_whatever_is_shared() {
        let audience = "Anyone with the link can watch";
        let words = |copied, what| copy_receipt(copied, Some(audience), what);
        assert_eq!(
            words(true, (SharingState::Live, "", "Display 1")),
            "Invite link copied. Anyone with the link can watch. Use the tray icon to stop. \
             You're sharing Display 1."
        );
        let sound = AudioScope::Filtered.along();
        assert_eq!(
            words(true, (SharingState::Live, &sound, "")),
            "Invite link copied. Anyone with the link can watch. Sound from your apps goes along, \
             except Discord. Use the tray icon to stop. You're sharing your screen."
        );
        assert_eq!(
            words(true, (SharingState::Idle, &sound, "")),
            "Invite link copied. Anyone with the link can watch. Nothing is shared yet."
        );
        let failed = words(false, (SharingState::Paused, &sound, ""));
        assert!(failed.starts_with("The invite link couldn't be copied. Copy it in the room."));
        assert!(failed.contains(audience));
    }

    #[test]
    fn only_explicit_full_mix_includes_call_audio() {
        for scope in [AudioScope::Off, AudioScope::Unsupported] {
            assert!(matches!(scope.capture(), (AudioCapture::Disabled, None)));
            assert!(scope.picker_description().contains("No sound"));
        }
        let (capture, excluded) = AudioScope::Filtered.capture();
        assert!(matches!(capture, AudioCapture::Streams { targets } if targets.is_empty()));
        assert_eq!(
            excluded,
            Some(clarity_client::audio_apps::AudioFilter::Except(
                clarity_client::audio_apps::default_excluded()
            ))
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
