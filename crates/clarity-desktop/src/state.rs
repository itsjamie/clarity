//! The application's view state: the [`Mode`] (first run or the main
//! screens), the one [`Overlay`] above them, the one live [`Session`], and
//! the presence connection's view.

use std::collections::{HashMap, VecDeque};
use std::time::{Duration, Instant};

use clarity_client::presence::PresenceState;
use clarity_client::presenter::PresenterCommand as PresenterSessionCommand;
use clarity_client::viewer::ViewerCommand as ViewerSessionCommand;
use clarity_protocol::{CHAT_MAX_TEXT_CHARACTERS, FriendPresence, HostedRoom};

use crate::host::{HostEffect, HostEvent, PresenterView};
use crate::presenter::PresenterLink;
use crate::viewer::ViewerLink;
use crate::watch::ViewerView;

const MAX_CHAT_ENTRIES: usize = 200;

/// One room chat message. `own` is true for messages this user sent.
#[derive(Clone)]
pub struct ChatMessage {
    pub from: String,
    pub text: String,
    pub own: bool,
}

pub(crate) fn push_chat_message(messages: &mut Vec<ChatMessage>, message: ChatMessage) {
    if messages.len() >= MAX_CHAT_ENTRIES {
        messages.remove(0);
    }
    messages.push(message);
}

/// The latest friend presence, as fed from the background presence connection.
/// Render code reads this; the connection (in `crate::presence`) writes it.
#[derive(Default)]
pub struct PresenceView {
    /// Friend code → their presence. Absent means never-seen (treat as offline).
    pub friends: HashMap<String, FriendPresence>,
    /// Codes that added this identity and are waiting for it to add them back
    /// — incoming friend requests, as the server last reported them.
    pub requests: Vec<String>,
    /// This identity's own code, echoed by the server after the handshake.
    pub self_code: Option<String>,
    pub link: PresenceLinkState,
}

impl PresenceView {
    /// Friends currently hosting a room (live or idle), as (code, room).
    pub fn live(&self) -> impl Iterator<Item = (&String, &HostedRoom)> {
        self.friends
            .iter()
            .filter_map(|(code, friend)| friend.hosting.as_ref().map(|room| (code, room)))
    }
}

/// The presence connection, as the UI describes it.
///
/// ```text
/// Off           --identity exists-->      Running(Connecting) | InvalidServer
/// Running(_)    --client reports s-->     Running(s)
/// any           --server or key changed--> restarted as from Off
/// any           --identity removed-->      Off
/// ```
///
/// `InvalidServer` is not retried until the binding changes; `Running(Failed)`
/// is the client's own terminal state (the server refused this identity or
/// protocol), also left until the binding changes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PresenceLinkState {
    /// Not started: no identity yet, or a screenshot run (no network).
    #[default]
    Off,
    /// The configured server address can't be used for presence.
    InvalidServer,
    /// Started; the connection's own state.
    Running(PresenceState),
}

/// How a status banner reads: fine, in progress, or needing attention.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tone {
    Good,
    Pending,
    Bad,
}

impl PresenceLinkState {
    pub fn connected(self) -> bool {
        self == PresenceLinkState::Running(PresenceState::Connected)
    }

    /// The Settings banner: one sentence per state, never claiming more
    /// than is known.
    pub fn banner(self) -> (Tone, &'static str) {
        match self {
            PresenceLinkState::Running(PresenceState::Connected) => {
                (Tone::Good, "Connected to your server.")
            }
            PresenceLinkState::Running(PresenceState::Connecting) => {
                (Tone::Pending, "Connecting to your server…")
            }
            PresenceLinkState::Running(PresenceState::Reconnecting) => (
                Tone::Pending,
                "Lost the connection to your server. Reconnecting…",
            ),
            PresenceLinkState::Running(PresenceState::Failed) => (
                Tone::Bad,
                "Your server refused the connection. Check the address, or update Clarity.",
            ),
            PresenceLinkState::Running(PresenceState::Closed) => {
                (Tone::Pending, "Disconnected from your server.")
            }
            PresenceLinkState::InvalidServer => (
                Tone::Bad,
                "That server address isn't valid. Use an http:// or https:// address.",
            ),
            PresenceLinkState::Off => (Tone::Pending, "Not connected yet."),
        }
    }
}

/// One viewer of the local presenter's room, and their live send-side stats.
#[derive(Default, Clone)]
pub struct ViewerCard {
    pub name: String,
    pub connected: bool,
    pub bitrate_kbps: Option<u32>,
    pub round_trip_ms: Option<f64>,
    pub packets_lost: Option<i64>,
    /// Cumulative packets sent to this viewer, the denominator for loss %.
    pub packets_sent: Option<u64>,
    pub audio_target_kbps: Option<u32>,
    pub target_kbps: u32,
    /// The codec encoding this viewer's stream ("AV1", "VP8").
    pub codec: Option<String>,
}

/// A rolling window of bitrate samples for the diagnostics sparkline. Stats
/// arrive roughly once a second; samples closer together than half that
/// overwrite the newest entry instead of piling up (the presenter records once
/// per per-viewer stats event).
#[derive(Default)]
pub struct BitrateHistory {
    samples: VecDeque<(Instant, u32)>,
}

impl BitrateHistory {
    /// The design's sparkline spans the last minute.
    pub const WINDOW: Duration = Duration::from_secs(60);

    pub fn record(&mut self, kbps: u32) {
        self.record_at(Instant::now(), kbps);
    }

    /// Records a sample at an explicit instant (seeding, tests).
    pub fn record_at(&mut self, at: Instant, kbps: u32) {
        match self.samples.back_mut() {
            Some(last) if at.duration_since(last.0) < Duration::from_millis(500) => {
                last.1 = kbps;
            }
            _ => self.samples.push_back((at, kbps)),
        }
        while let Some(front) = self.samples.front() {
            if at.duration_since(front.0) > Self::WINDOW {
                self.samples.pop_front();
            } else {
                break;
            }
        }
    }

    pub fn samples(&self) -> &VecDeque<(Instant, u32)> {
        &self.samples
    }
}

/// A viewer waiting at the door of an approval-required room.
#[derive(Clone)]
pub struct JoinRequest {
    pub peer_id: String,
    pub name: Option<String>,
    pub friend_code: Option<String>,
}

/// The room's remaining life: server-clock seconds at the moment they were
/// reported, so the UI can render a live countdown between snapshots.
#[derive(Clone, Copy)]
pub struct RoomCountdown {
    pub seconds: u64,
    pub at: Instant,
}

impl RoomCountdown {
    pub fn remaining_seconds(&self) -> u64 {
        self.seconds.saturating_sub(self.at.elapsed().as_secs())
    }

    /// "3h 12m left" / "12m left", per the design's header meta.
    pub fn label(&self) -> String {
        let minutes = self.remaining_seconds() / 60;
        if minutes >= 60 {
            format!("{}h {:02}m left", minutes / 60, minutes % 60)
        } else {
            format!("{minutes}m left")
        }
    }
}

/// The one live session, if any: hosting a room or watching one.
///
/// ```text
/// None                --open-->            Hosting
/// None                --join-->            Watching
/// Watching            --open-->            Hosting       the viewer leaves first
/// Watching            --join other room--> Watching      the viewer leaves first
/// Watching            --join same room-->  unchanged     the Room is shown
/// Hosting (ended)     --open | join-->     Hosting | Watching   the ended room is dismissed
/// Hosting (running)   --open | join-->     refused       `Overlay::Busy` says why
/// Hosting | Watching  --leave | dismiss--> None
/// ```
///
/// Dropping a link is how its session leaves: a presenter detaches (the room
/// stays open and resumable on the server) and a viewer leaves the room.
/// Holding each link with its view in one variant means neither outlives the
/// other and two sessions can never run at once. [`decide`] is the policy.
pub enum Session {
    None,
    Hosting {
        link: PresenterLink,
        view: PresenterView,
    },
    Watching {
        link: ViewerLink,
        view: ViewerView,
    },
}

/// The running session, summarized for [`decide`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Role<'a> {
    None,
    /// `running` until the hosted room ends.
    Hosting {
        running: bool,
    },
    Watching {
        url: &'a str,
        ended: bool,
    },
}

/// A request to start a session.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Start<'a> {
    Open,
    Join(&'a str),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Decision {
    /// Start it, replacing whatever session is there.
    Proceed,
    /// Already watching this room: just show it.
    Show,
    /// A hosted room is still running; starting would abandon it.
    Refuse,
}

/// Whether `start` may replace the session `role` describes. A hosted room
/// that is still running is never replaced: joining or opening another would
/// silently strand its viewers, so the user is told to close it first.
pub fn decide(role: Role, start: Start) -> Decision {
    match (role, start) {
        (Role::Hosting { running: true }, _) => Decision::Refuse,
        (Role::Watching { url, ended: false }, Start::Join(target)) if same_room(url, target) => {
            Decision::Show
        }
        _ => Decision::Proceed,
    }
}

/// Two viewer URLs name the same room.
fn same_room(a: &str, b: &str) -> bool {
    let room = |url: &str| {
        clarity_client::invite::parse_invitation(url.trim())
            .ok()
            .map(|invitation| invitation.room_id)
    };
    match (room(a), room(b)) {
        (Some(a), Some(b)) => a == b,
        _ => a.trim() == b.trim(),
    }
}

impl Session {
    pub fn role(&self) -> Role<'_> {
        match self {
            Session::None => Role::None,
            Session::Hosting { view, .. } => Role::Hosting {
                running: view.running(),
            },
            Session::Watching { view, .. } => Role::Watching {
                url: &view.url,
                ended: view.ended(),
            },
        }
    }

    pub fn is_none(&self) -> bool {
        matches!(self, Session::None)
    }

    pub fn hosting(&self) -> Option<&PresenterView> {
        match self {
            Session::Hosting { view, .. } => Some(view),
            _ => None,
        }
    }

    pub fn watching(&self) -> Option<&ViewerView> {
        match self {
            Session::Watching { view, .. } => Some(view),
            _ => None,
        }
    }

    pub fn watching_mut(&mut self) -> Option<&mut ViewerView> {
        match self {
            Session::Watching { view, .. } => Some(view),
            _ => None,
        }
    }

    /// The session's chat log, for whichever room is shown.
    pub fn messages(&self) -> &[ChatMessage] {
        match self {
            Session::None => &[],
            Session::Hosting { view, .. } => &view.messages,
            Session::Watching { view, .. } => &view.messages,
        }
    }

    /// Chat typed now reaches the room.
    pub fn can_chat(&self) -> bool {
        match self {
            Session::None => false,
            Session::Hosting { view, .. } => view.can_chat(),
            Session::Watching { view, .. } => view.can_chat(),
        }
    }
}

/// A session the app loop must start: it owns the runtime, window and
/// context the links need.
pub enum SessionStart {
    /// Create a room from the create modal's choices and host it, idle.
    Open,
    /// Join the room at this viewer URL.
    Join(String),
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Screen {
    Home,
    Room,
    Friends,
    Groups,
    Settings,
}

/// Where the app is: the first-run welcome, until an identity exists, then
/// the main screens.
///
/// ```text
/// FirstRun --identity created--> Main { Home }
/// FirstRun --creation failed-->  FirstRun { error }
/// Main     --go-->               Main { screen }
/// ```
///
/// Nothing else is reachable during the first run: navigation, overlays and
/// shortcuts all require `Main`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Mode {
    FirstRun { error: Option<String> },
    Main { screen: Screen },
}

/// What the attempt refused by [`Overlay::Busy`] was.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Attempt {
    Create,
    Join,
}

/// The one layer above the screen, if any. Opening one replaces the last, so
/// overlays never stack.
///
/// ```text
/// None | Palette  --⌘K-->                  Palette
/// None | Palette  --⌘N / create-->         Create, or Busy(Create) while hosting
/// None | Palette  --join by link-->        Join, or Busy(Join) while hosting
/// any             --join a hosted room while hosting--> Busy(Join)
/// None            --share (Windows)-->     SourcePicker
/// SourcePicker    --dismissed-->           None, and the pick is cancelled
/// SourcePicker    --pick ends elsewhere--> None                (Stop, Close, the room ending)
/// any             --Esc | scrim | ×-->     None
/// ```
///
/// While a modal (anything but `Palette`) is open the global shortcuts are
/// inert; the palette is a launcher they may replace. Esc closes the overlay
/// before it touches anything beneath.
#[derive(Clone, Debug, PartialEq)]
pub enum Overlay {
    None,
    Palette {
        query: String,
    },
    /// The create-room modal and its last validation error.
    Create {
        error: Option<String>,
    },
    /// The join-by-link modal: the typed link and its last parse error.
    Join {
        draft: String,
        error: Option<String>,
    },
    /// Starting a session was refused because a hosted room is running.
    Busy(Attempt),
    /// The app's own source picker, listing what can be shared (Windows,
    /// where "Share my screen" has no system dialog to open). Open only while
    /// the hosted room's share is picking. Opening or refreshing snapshots the
    /// targets and the audio description for that room's fixed audio policy.
    #[cfg(windows)]
    SourcePicker(crate::source_picker::SourcePicker),
}

impl Overlay {
    pub fn is_none(&self) -> bool {
        matches!(self, Overlay::None)
    }

    /// Global shortcuts act only with nothing modal open.
    pub fn allows_shortcuts(&self) -> bool {
        matches!(self, Overlay::None | Overlay::Palette { .. })
    }

    /// Closes the source picker once no pick is in progress, so a pick can
    /// never start sharing behind whatever replaced it.
    pub fn reconcile(&mut self, picking: bool) {
        #[cfg(windows)]
        if matches!(self, Overlay::SourcePicker(_)) && !picking {
            *self = Overlay::None;
        }
        #[cfg(not(windows))]
        let _ = picking;
    }
}

/// Global shortcuts (⌘K, ⌘N, ⌘⇧A, ⌘,) act in the main screens with no modal
/// open.
pub fn shortcuts_allowed(mode: &Mode, overlay: &Overlay) -> bool {
    matches!(mode, Mode::Main { .. }) && overlay.allows_shortcuts()
}

/// What one press of Esc closes: the topmost layer only.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EscapeTarget {
    Overlay,
    NameEditor,
    Theatre,
    Nothing,
}

pub fn escape_target(overlay: &Overlay, name_edit_open: bool, theatre: bool) -> EscapeTarget {
    if !overlay.is_none() {
        EscapeTarget::Overlay
    } else if name_edit_open {
        EscapeTarget::NameEditor
    } else if theatre {
        EscapeTarget::Theatre
    } else {
        EscapeTarget::Nothing
    }
}

/// The room's right-panel tab, matching the design's Chat / Diagnostics tabs.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum RoomTab {
    Chat,
    Diagnostics,
}

/// How the stage fits the video: aspect-fit (letterbox), cover (crop to fill),
/// or native 1:1. Drives the stage's Fit / Fill / 1:1 control.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum StageFit {
    Fit,
    Fill,
    Native(u16, u16),
}

pub use clarity_identity::RoomAccess;

/// How long a new room lives — the create modal's "Room expires in" dropdown.
#[derive(Clone, Copy, PartialEq, Eq)]
#[allow(clippy::enum_variant_names)]
pub enum RoomExpiry {
    TwoHours,
    FourHours,
    EightHours,
}

impl RoomExpiry {
    pub const ALL: [RoomExpiry; 3] = [
        RoomExpiry::TwoHours,
        RoomExpiry::FourHours,
        RoomExpiry::EightHours,
    ];

    pub fn label(self) -> &'static str {
        match self {
            RoomExpiry::TwoHours => "2 hours",
            RoomExpiry::FourHours => "4 hours",
            RoomExpiry::EightHours => "8 hours",
        }
    }

    pub fn seconds(self) -> u32 {
        match self {
            RoomExpiry::TwoHours => 2 * 60 * 60,
            RoomExpiry::FourHours => 4 * 60 * 60,
            RoomExpiry::EightHours => 8 * 60 * 60,
        }
    }
}

pub struct AppState {
    pub codecs: crate::screens::CodecScan,
    #[cfg(windows)]
    pub tray: crate::tray::Tray,
    pub mode: Mode,
    pub overlay: Overlay,
    /// The room's right-panel tab and the stage's fit mode.
    pub room_tab: RoomTab,
    pub stage_fit: StageFit,
    /// Theatre mode hides the app sidebar and the room's right panel for a
    /// full-width stage.
    pub theatre: bool,
    /// Whether the floating theatre chat window is shown.
    pub theatre_chat_open: bool,
    /// Where the floating chat was last dragged; `None` uses the default spot.
    pub theatre_chat_pos: Option<egui::Pos2>,
    /// Create-room modal form: capture profile (Motion vs Text), who can join,
    /// and how long the room lives. Kept across openings.
    pub new_room_motion: bool,
    #[cfg(windows)]
    pub room_audio: crate::presenter::AudioScope,
    #[cfg(windows)]
    pub sound_check: crate::sound_check::SoundCheck,
    #[cfg(windows)]
    pub audio_choices: Vec<String>,
    #[cfg(windows)]
    pub recent_sources: Vec<clarity_client::CaptureSource>,
    #[cfg(windows)]
    pub quick_error: Option<String>,
    #[cfg(windows)]
    pub quick_hotkey: crate::quick_share::Hotkey,
    #[cfg(windows)]
    pub stop_hotkey: crate::quick_share::Hotkey,
    #[cfg(windows)]
    pub startup: crate::startup::Startup,
    pub new_room_access: RoomAccess,
    pub new_room_expiry: RoomExpiry,
    /// Draft text for the room chat input.
    pub chat_draft: String,
    /// The viewer control bar's volume state. The effective volume
    /// (`muted` → 0) is sent to the session on change.
    pub viewer_volume: f32,
    pub viewer_muted: bool,
    /// The control bar's inline "Set name" editor.
    pub name_edit_open: bool,
    pub name_edit_draft: String,
    /// Where the last diagnostics export landed (or why it failed), shown
    /// under the export button. Cleared when the session changes.
    pub report_note: Option<String>,

    /// Device-local identity, contacts, and settings.
    pub store: clarity_identity::Store,
    pub alert_save: Result<(), clarity_identity::StoreError>,
    /// Editable copies of the identity's names, bound to the Settings and
    /// Onboarding inputs and written back on change.
    pub name_draft: String,
    pub device_draft: String,
    /// The Clarity server URL, bound to the first-run and Settings inputs.
    /// Settings commits it when the field loses focus or the screen changes,
    /// so the presence link restarts once per edit rather than per keystroke.
    pub server_draft: String,
    /// The Friends "add by code" inputs.
    pub friend_code_draft: String,
    pub friend_name_draft: String,
    /// Last add-a-friend error, shown until the next attempt.
    pub friend_error: Option<String>,

    /// Live friend presence, written each frame from the presence connection.
    pub presence_view: PresenceView,
    /// The one live session.
    pub session: Session,
    /// A session start requested by the UI, performed by the app loop.
    pub pending_start: Option<SessionStart>,
}

impl AppState {
    /// One projection for Home, the sidebar and the command palette. Borrow
    /// contact names and invite links until the user actually joins.
    pub fn hosted_rooms(&self) -> impl Iterator<Item = (&str, &HostedRoom)> {
        [true, false].into_iter().flat_map(move |pinned| {
            self.presence_view
                .live()
                .filter(move |(code, _)| self.store.settings.favorites.contains(code) == pinned)
                .map(|(code, room)| (self.store.contacts.name_of(code).unwrap_or(code), room))
        })
    }

    /// Builds the initial state from persisted data. First run — no identity —
    /// opens on onboarding; otherwise home.
    pub fn new(store: clarity_identity::Store) -> Self {
        let mode = if store.identity.is_some() {
            Mode::Main {
                screen: Screen::Home,
            }
        } else {
            Mode::FirstRun { error: None }
        };
        let (name_draft, device_draft) = match &store.identity {
            Some(identity) => (
                identity.display_name().to_owned(),
                identity.device_name().to_owned(),
            ),
            None => (String::new(), default_device_name()),
        };
        let server_draft = initial_server(
            &store.settings.signaling_server,
            store.identity.is_none(),
            option_env!("CLARITY_ONBOARDING_SERVER"),
        );
        Self {
            mode,
            overlay: Overlay::None,
            room_tab: RoomTab::Chat,
            stage_fit: StageFit::Fit,
            theatre: false,
            theatre_chat_open: true,
            theatre_chat_pos: None,
            new_room_motion: false,
            #[cfg(windows)]
            room_audio: crate::presenter::AudioScope::Off,
            #[cfg(windows)]
            sound_check: Default::default(),
            #[cfg(windows)]
            audio_choices: Vec::new(),
            #[cfg(windows)]
            recent_sources: Vec::new(),
            #[cfg(windows)]
            quick_error: None,
            #[cfg(windows)]
            quick_hotkey: crate::quick_share::Hotkey::Off,
            #[cfg(windows)]
            stop_hotkey: crate::quick_share::Hotkey::Off,
            #[cfg(windows)]
            startup: crate::startup::Startup::Unknown,
            codecs: crate::screens::CodecScan::Idle,
            #[cfg(windows)]
            tray: crate::tray::Tray::default(),
            new_room_access: store.settings.room_access,
            new_room_expiry: RoomExpiry::TwoHours,
            chat_draft: String::new(),
            viewer_volume: 1.0,
            viewer_muted: false,
            name_edit_open: false,
            name_edit_draft: String::new(),
            report_note: None,
            store,
            alert_save: Ok(()),
            name_draft,
            device_draft,
            server_draft,
            friend_code_draft: String::new(),
            friend_name_draft: String::new(),
            friend_error: None,
            presence_view: PresenceView::default(),
            session: Session::None,
            pending_start: None,
        }
    }

    /// The name chat carries for messages this user sends.
    pub fn own_display_name(&self) -> String {
        self.store
            .identity
            .as_ref()
            .map(|identity| identity.display_name().to_owned())
            .unwrap_or_else(|| "You".to_owned())
    }

    /// Sends a chat message to the session's room and echoes it locally.
    /// No-op unless the room can receive it, so nothing shows as sent that
    /// goes nowhere.
    pub fn send_chat(&mut self, text: String) {
        let text = text.trim().to_owned();
        if text.is_empty() || text.chars().count() > CHAT_MAX_TEXT_CHARACTERS {
            return;
        }
        if !self.session.can_chat() {
            return;
        }
        let message = ChatMessage {
            from: self.own_display_name(),
            text: text.clone(),
            own: true,
        };
        match &mut self.session {
            Session::Hosting { link, view } => {
                push_chat_message(&mut view.messages, message);
                link.chat(text);
            }
            Session::Watching { link, view } => {
                push_chat_message(&mut view.messages, message);
                link.chat(text);
            }
            Session::None => {}
        }
    }

    /// Replaces the session, dropping (and so leaving) the old one.
    pub fn set_session(&mut self, session: Session) {
        self.stage_fit = StageFit::Fit;
        self.session = session;
        self.report_note = None;
    }

    /// Leaves the session — detaching from a hosted room (it stays open on
    /// the server) or leaving a watched one — or dismisses an ended one.
    pub fn leave_session(&mut self) {
        self.set_session(Session::None);
        self.go(Screen::Home);
    }

    /// Joins the room at `viewer_url` and shows it, unless a hosted room is
    /// running (then [`Overlay::Busy`] explains).
    pub fn join_room(&mut self, viewer_url: String) {
        match decide(self.session.role(), Start::Join(&viewer_url)) {
            Decision::Refuse => self.set_overlay(Overlay::Busy(Attempt::Join)),
            Decision::Show => self.go(Screen::Room),
            Decision::Proceed => {
                self.pending_start = Some(SessionStart::Join(viewer_url));
                self.go(Screen::Room);
            }
        }
    }

    /// Opens an idle room and shows it. The app loop creates the session;
    /// sharing starts later with [`start_share`](Self::start_share).
    pub fn open_room(&mut self) {
        if decide(self.session.role(), Start::Open) == Decision::Refuse {
            self.set_overlay(Overlay::Busy(Attempt::Create));
            return;
        }
        self.pending_start = Some(SessionStart::Open);
        self.go(Screen::Room);
    }

    /// Applies a share control to the hosted room and performs its effect.
    /// A no-op unless hosting; the machine ignores controls its phase does
    /// not offer.
    fn host(&mut self, event: HostEvent) {
        let Session::Hosting { link, view } = &mut self.session else {
            return;
        };
        let command = match view.on(event) {
            HostEffect::Pick(ticket) => {
                let source = crate::presenter::share_source();
                // Windows has no system picker: the app lists displays and
                // windows itself, and the choice returns via `share_target`.
                #[cfg(windows)]
                if matches!(source, crate::presenter::Source::Screen) {
                    self.overlay = Overlay::SourcePicker(crate::source_picker::SourcePicker::open(
                        link.audio_scope.clone(),
                    ));
                    return;
                }
                link.share(source, ticket);
                return;
            }
            HostEffect::StopShare => PresenterSessionCommand::StopShare,
            HostEffect::PauseShare => PresenterSessionCommand::PauseShare,
            HostEffect::ResumeShare => PresenterSessionCommand::ResumeShare,
            HostEffect::CloseRoom => PresenterSessionCommand::CloseRoom,
            // Picker results arrive through the link, which handles these.
            HostEffect::None | HostEffect::StartShare | HostEffect::Discard => return,
        };
        link.command(command);
    }

    /// "Share my screen": opens the picker; the choice starts sharing.
    pub fn start_share(&mut self) {
        self.host(HostEvent::Share);
    }

    /// "Change source": opens the picker again; the choice swaps the capture.
    pub fn change_source(&mut self) {
        self.host(HostEvent::Share);
    }

    pub fn pause_share(&mut self) {
        self.host(HostEvent::Pause);
    }

    pub fn resume_share(&mut self) {
        self.host(HostEvent::Resume);
    }

    /// Stops the share (or abandons a pick), keeping the room open.
    pub fn stop_share(&mut self) {
        self.host(HostEvent::Stop);
    }

    /// Ends the room for everyone.
    pub fn close_room(&mut self) {
        self.host(HostEvent::Close);
    }

    /// Re-lists the source picker's displays and windows.
    #[cfg(windows)]
    pub fn refresh_source_picker(&mut self) {
        if let (Overlay::SourcePicker(picker), Session::Hosting { link, .. }) =
            (&mut self.overlay, &self.session)
        {
            *picker = crate::source_picker::SourcePicker::open(link.audio_scope.clone());
        }
    }

    /// Closes the picker and shares its choice, if the pick is still current.
    #[cfg(windows)]
    pub fn share_target(&mut self, target: clarity_client::CaptureTarget) {
        self.overlay = Overlay::None;
        if let Session::Hosting { link, view } = &mut self.session
            && let Some(ticket) = view.picking_ticket()
        {
            view.pointer.clear();
            link.source_label.clear();
            link.share(
                crate::presenter::Source::Target {
                    target,
                    tone_map: self.store.settings.hdr_tone_mapping,
                },
                ticket,
            );
        }
    }

    /// Answers a pending join request and removes it from the queue.
    pub fn answer_request(&mut self, peer_id: String, admit: bool) {
        let Session::Hosting { link, view } = &mut self.session else {
            return;
        };
        view.on(HostEvent::RequestGone(peer_id.clone()));
        link.command(if admit {
            PresenterSessionCommand::ApproveViewer(peer_id)
        } else {
            PresenterSessionCommand::RejectViewer(peer_id)
        });
    }

    /// Sends a command to the watched room's session; dropped when not
    /// watching.
    pub fn watch_command(&self, command: ViewerSessionCommand) {
        if let Session::Watching { link, .. } = &self.session {
            link.command(command);
        }
    }

    /// Keeps the overlay consistent with the session: the source picker
    /// closes once its pick has ended elsewhere.
    pub fn reconcile_overlay(&mut self) {
        let picking = self
            .session
            .hosting()
            .is_some_and(|view| view.picking_ticket().is_some());
        self.overlay.reconcile(picking);
    }
}

/// The hostname, as a friendly default for a new identity's device name.
/// Windows names it `COMPUTERNAME`.
fn default_device_name() -> String {
    ["HOSTNAME", "COMPUTERNAME"]
        .into_iter()
        .find_map(|name| std::env::var(name).ok().filter(|h| !h.is_empty()))
        .unwrap_or_else(|| "This device".to_owned())
}

impl AppState {
    /// The main screen shown, or `None` during the first run.
    pub fn screen(&self) -> Option<Screen> {
        match self.mode {
            Mode::Main { screen } => Some(screen),
            Mode::FirstRun { .. } => None,
        }
    }

    pub fn on_screen(&self, screen: Screen) -> bool {
        self.screen() == Some(screen)
    }

    /// Theatre only applies inside the room.
    pub fn theatre_active(&self) -> bool {
        self.theatre && self.on_screen(Screen::Room)
    }

    /// The sidebar is present everywhere except theatre mode and the first-run
    /// onboarding screen, which is a full-bleed welcome with no room context.
    pub fn shows_sidebar(&self) -> bool {
        !self.theatre_active() && matches!(self.mode, Mode::Main { .. })
    }

    pub fn set_group_alerts(&mut self, mode: clarity_identity::GroupAlerts) {
        self.store.settings.group_alerts = mode;
        self.alert_save = self.store.persist_settings();
    }

    /// Shows a main screen, closing any overlay. Ignored during the first run.
    pub fn go(&mut self, screen: Screen) {
        if let Mode::Main { screen: current } = &mut self.mode {
            *current = screen;
            self.close_overlay();
            self.commit_server_draft();
        }
    }

    /// Leaves the first run for Home, once an identity exists.
    pub fn finish_first_run(&mut self) {
        self.mode = Mode::Main {
            screen: Screen::Home,
        };
    }

    /// Writes the Settings server field back, if it changed. The presence
    /// link notices the new address and reconnects.
    pub fn commit_server_draft(&mut self) {
        if !matches!(self.mode, Mode::Main { .. }) {
            return;
        }
        let server = self.server_draft.trim();
        if !server.is_empty() && server != self.store.settings.signaling_server {
            self.store.settings.signaling_server = server.to_owned();
            let _ = self.store.persist_settings();
        }
        self.server_draft = self.store.settings.signaling_server.clone();
    }

    /// Replaces the overlay. Dismissing the source picker this way cancels
    /// its pick.
    pub fn set_overlay(&mut self, next: Overlay) {
        if matches!(self.mode, Mode::FirstRun { .. }) {
            return;
        }
        #[cfg(windows)]
        if matches!(self.overlay, Overlay::SourcePicker(_))
            && !matches!(next, Overlay::SourcePicker(_))
        {
            self.overlay = Overlay::None;
            self.host(HostEvent::CancelPick);
        }
        #[cfg(windows)]
        if !matches!(next, Overlay::Create { .. }) {
            self.sound_check = Default::default();
        }
        self.overlay = next;
    }

    pub fn close_overlay(&mut self) {
        if !self.overlay.is_none() {
            self.set_overlay(Overlay::None);
        }
    }

    /// Opens the command palette with a fresh query.
    pub fn open_palette(&mut self) {
        self.set_overlay(Overlay::Palette {
            query: String::new(),
        });
    }

    /// Opens the create-room modal over the current screen, or explains why
    /// a new room can't be opened yet.
    pub fn open_create(&mut self) {
        #[cfg(windows)]
        {
            self.sound_check = Default::default();
            self.room_audio = crate::presenter::AudioScope::from_setting(
                self.store.settings.include_system_audio,
            );
            self.audio_choices = if clarity_client::supports_process_loopback() {
                clarity_client::audio_apps::shareable_executables().unwrap_or_default()
            } else {
                Vec::new()
            };
        }
        let next = match decide(self.session.role(), Start::Open) {
            Decision::Refuse => Overlay::Busy(Attempt::Create),
            _ => Overlay::Create { error: None },
        };
        self.set_overlay(next);
    }

    /// Opens the join-by-link modal over the current screen, or explains why
    /// another room can't be joined yet.
    pub fn open_join(&mut self) {
        let next = match decide(self.session.role(), Start::Join("")) {
            Decision::Refuse => Overlay::Busy(Attempt::Join),
            _ => Overlay::Join {
                draft: String::new(),
                error: None,
            },
        };
        self.set_overlay(next);
    }

    /// One press of Esc: the topmost layer closes, and only that one.
    pub fn escape(&mut self) {
        match escape_target(&self.overlay, self.name_edit_open, self.theatre) {
            EscapeTarget::Overlay => self.close_overlay(),
            EscapeTarget::NameEditor => self.name_edit_open = false,
            EscapeTarget::Theatre => self.theatre = false,
            EscapeTarget::Nothing => {}
        }
    }

    /// Drives the state to a named scene so a section can be rendered directly,
    /// without clicking through the UI. The spec is a set of dot/comma/space
    /// separated tokens, applied in order; unknown tokens are ignored so a typo
    /// degrades to "close enough" rather than a crash.
    ///
    /// Screens: `home` `room` `friends` `settings` `onboarding`.
    /// Overlays and variants: `palette` (command palette), `create`, `join`,
    /// `busy` (the hosting-refusal modal), `theatre` (room, sidebar hidden),
    /// `motion` (new-room Motion profile), `picker` (the Windows source
    /// picker, listing the real displays and windows).
    pub fn apply_scene(&mut self, spec: &str) {
        for token in spec.split(['.', ',', ' ', ':']).filter(|t| !t.is_empty()) {
            let screen = |screen| Mode::Main { screen };
            match token.to_ascii_lowercase().as_str() {
                "home" => self.mode = screen(Screen::Home),
                "room" => self.mode = screen(Screen::Room),
                "friends" => self.mode = screen(Screen::Friends),
                "groups" => self.mode = screen(Screen::Groups),
                "settings" => self.mode = screen(Screen::Settings),
                "onboarding" => self.mode = Mode::FirstRun { error: None },
                "palette" => {
                    self.overlay = Overlay::Palette {
                        query: String::new(),
                    }
                }
                "create" => self.overlay = Overlay::Create { error: None },
                "join" => {
                    self.overlay = Overlay::Join {
                        draft: String::new(),
                        error: None,
                    }
                }
                "busy" => self.overlay = Overlay::Busy(Attempt::Join),
                "chat" => self.room_tab = RoomTab::Chat,
                "diagnostics" => self.room_tab = RoomTab::Diagnostics,
                "theatre" | "theater" => self.theatre = true,
                "motion" => self.new_room_motion = true,
                "text" => self.new_room_motion = false,
                #[cfg(windows)]
                "picker" => {
                    self.overlay = Overlay::SourcePicker(crate::source_picker::SourcePicker::open(
                        crate::presenter::AudioScope::from_setting(
                            self.store.settings.include_system_audio,
                        ),
                    ));
                }
                other => eprintln!("clarity: unknown scene token `{other}` ignored"),
            }
        }
    }
}

/// A packaged community build may suggest an address on the welcome form.
/// The user can edit it before continuing. Saved profiles always win.
fn initial_server(saved: &str, first_run: bool, suggested: Option<&str>) -> String {
    if first_run && saved == clarity_identity::Settings::default().signaling_server {
        suggested
            .filter(|value| !value.trim().is_empty())
            .unwrap_or(saved)
            .to_owned()
    } else {
        saved.to_owned()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn onboarding_suggestion_never_overrides_a_profile_or_custom_server() {
        let default = clarity_identity::Settings::default().signaling_server;
        let suggested = "https://friends.example";
        assert_eq!(initial_server(&default, true, Some(suggested)), suggested);
        assert_eq!(initial_server(&default, true, None), default);
        assert_eq!(initial_server(&default, false, Some(suggested)), default);
        assert_eq!(
            initial_server("https://other.example", true, Some(suggested)),
            "https://other.example"
        );
    }

    const ROOM_A: &str = "https://clarity.example/r/ROOMAAAA#key";
    const ROOM_B: &str = "https://clarity.example/r/ROOMBBBB#key";

    #[test]
    fn nothing_running_starts_anything() {
        assert_eq!(decide(Role::None, Start::Open), Decision::Proceed);
        assert_eq!(decide(Role::None, Start::Join(ROOM_A)), Decision::Proceed);
    }

    #[test]
    fn joining_while_hosting_is_refused() {
        let hosting = Role::Hosting { running: true };
        assert_eq!(decide(hosting, Start::Join(ROOM_A)), Decision::Refuse);
        // The join-by-link modal asks before a link is typed.
        assert_eq!(decide(hosting, Start::Join("")), Decision::Refuse);
    }

    #[test]
    fn opening_while_hosting_is_refused() {
        assert_eq!(
            decide(Role::Hosting { running: true }, Start::Open),
            Decision::Refuse
        );
    }

    #[test]
    fn an_ended_hosted_room_is_replaced() {
        let ended = Role::Hosting { running: false };
        assert_eq!(decide(ended, Start::Open), Decision::Proceed);
        assert_eq!(decide(ended, Start::Join(ROOM_A)), Decision::Proceed);
    }

    #[test]
    fn opening_while_watching_replaces_the_viewer() {
        let watching = Role::Watching {
            url: ROOM_A,
            ended: false,
        };
        assert_eq!(decide(watching, Start::Open), Decision::Proceed);
    }

    #[test]
    fn joining_the_watched_room_again_only_shows_it() {
        let watching = Role::Watching {
            url: ROOM_A,
            ended: false,
        };
        assert_eq!(decide(watching, Start::Join(ROOM_A)), Decision::Show);
        assert_eq!(
            decide(watching, Start::Join(&format!(" {ROOM_A} "))),
            Decision::Show
        );
        assert_eq!(decide(watching, Start::Join(ROOM_B)), Decision::Proceed);
        // An ended viewing session rejoins.
        let ended = Role::Watching {
            url: ROOM_A,
            ended: true,
        };
        assert_eq!(decide(ended, Start::Join(ROOM_A)), Decision::Proceed);
    }

    #[test]
    fn shortcuts_are_inert_under_a_modal_and_during_first_run() {
        let main = Mode::Main {
            screen: Screen::Home,
        };
        assert!(shortcuts_allowed(&main, &Overlay::None));
        assert!(shortcuts_allowed(
            &main,
            &Overlay::Palette {
                query: String::new()
            }
        ));
        assert!(!shortcuts_allowed(&main, &Overlay::Create { error: None }));
        assert!(!shortcuts_allowed(
            &main,
            &Overlay::Join {
                draft: String::new(),
                error: None
            }
        ));
        assert!(!shortcuts_allowed(&main, &Overlay::Busy(Attempt::Join)));
        assert!(!shortcuts_allowed(
            &Mode::FirstRun { error: None },
            &Overlay::None
        ));
    }

    #[cfg(windows)]
    #[test]
    fn shortcuts_are_inert_under_the_source_picker() {
        let main = Mode::Main {
            screen: Screen::Room,
        };
        assert!(!shortcuts_allowed(
            &main,
            &Overlay::SourcePicker(Default::default())
        ));
    }

    #[test]
    fn one_escape_closes_one_layer() {
        let palette = Overlay::Palette {
            query: String::new(),
        };
        assert_eq!(escape_target(&palette, true, true), EscapeTarget::Overlay);
        assert_eq!(
            escape_target(&Overlay::None, true, true),
            EscapeTarget::NameEditor
        );
        assert_eq!(
            escape_target(&Overlay::None, false, true),
            EscapeTarget::Theatre
        );
        assert_eq!(
            escape_target(&Overlay::None, false, false),
            EscapeTarget::Nothing
        );
    }

    #[cfg(windows)]
    #[test]
    fn the_source_picker_closes_when_its_pick_ends() {
        let mut overlay = Overlay::SourcePicker(Default::default());
        overlay.reconcile(true);
        assert!(matches!(overlay, Overlay::SourcePicker(_)));
        overlay.reconcile(false);
        assert_eq!(overlay, Overlay::None);
    }

    #[test]
    fn reconcile_leaves_other_overlays_alone() {
        let mut overlay = Overlay::Create { error: None };
        overlay.reconcile(false);
        assert_eq!(overlay, Overlay::Create { error: None });
    }

    #[test]
    fn presence_banner_tells_each_state_apart() {
        use PresenceLinkState::*;
        let states = [
            Off,
            InvalidServer,
            Running(PresenceState::Connecting),
            Running(PresenceState::Connected),
            Running(PresenceState::Reconnecting),
            Running(PresenceState::Closed),
            Running(PresenceState::Failed),
        ];
        let messages: std::collections::HashSet<&str> =
            states.iter().map(|state| state.banner().1).collect();
        assert_eq!(messages.len(), states.len());
        assert_eq!(Running(PresenceState::Connected).banner().0, Tone::Good);
        assert_eq!(InvalidServer.banner().0, Tone::Bad);
        assert_eq!(Running(PresenceState::Failed).banner().0, Tone::Bad);
        assert!(Running(PresenceState::Connected).connected());
        assert!(!Running(PresenceState::Reconnecting).connected());
    }
}
