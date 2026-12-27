//! The application's view state: the [`Mode`] (first run or the main
//! screens), the one [`Overlay`] above them, the one live room [`Session`],
//! what may start next ([`decide`], [`Starting`]), and the presence
//! connection's view.

use std::collections::{HashMap, VecDeque};
use std::time::{Duration, Instant};

use clarity_client::presence::PresenceState;
use clarity_client::presenter::PresenterCommand as PresenterSessionCommand;
use clarity_client::viewer::ViewerCommand as ViewerSessionCommand;
use clarity_identity::{ContactError, Identity};
use clarity_protocol::links::AppLink;
use clarity_protocol::{CHAT_MAX_TEXT_CHARACTERS, FriendPresence, HostedRoom, SharedName, code};

use crate::friends::refusal;
use crate::groups::{AccountSection, Shown};
use crate::host::{HostEffect, HostEvent, PresenterView};
use crate::icons::Icon;
use crate::left_room::{LeftRoom, LeftRooms};
use crate::live::Live;
use crate::names::Names;
use crate::notice::Doorbell;
use crate::pasted::Pasted;
use crate::placement::Move;
use crate::presenter::PresenterLink;
#[cfg(windows)]
use crate::quick_share::Awaits;
use crate::viewer::ViewerLink;
use crate::watch::ViewerView;

const MAX_CHAT_ENTRIES: usize = 200;

/// A local send starts Sent. A remote arrival starts Unread and becomes Read
/// when the focused, unobscured log reaches the latest message. Sent and Read
/// are terminal. Eviction and room replacement discard the status with its message.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ChatOrigin {
    Sent,
    Unread,
    Read,
}

impl ChatOrigin {
    fn observe(&mut self, focused: bool, at_bottom: bool) {
        if focused && at_bottom && *self == Self::Unread {
            *self = Self::Read;
        }
    }
}

#[test]
fn room_read_requires_visible_latest_and_preserves_authorship() {
    for origin in [ChatOrigin::Sent, ChatOrigin::Read, ChatOrigin::Unread] {
        let mut status = origin;
        status.observe(false, true);
        status.observe(true, false);
        assert_eq!(status, origin);
        status.observe(true, true);
        assert_eq!(
            status,
            if origin == ChatOrigin::Sent {
                origin
            } else {
                ChatOrigin::Read
            }
        );
    }
}

#[derive(Clone)]
pub struct ChatMessage {
    /// Counts up, and stays the same while older ones go away.
    pub number: usize,
    pub from: String,
    pub text: String,
    pub origin: ChatOrigin,
}

pub(crate) fn push_chat_message(
    messages: &mut Vec<ChatMessage>,
    from: String,
    text: String,
    origin: ChatOrigin,
) {
    let number = messages.last().map_or(0, |last| last.number + 1);
    if messages.len() >= MAX_CHAT_ENTRIES {
        messages.remove(0);
    }
    messages.push(ChatMessage {
        number,
        from,
        text,
        origin,
    });
}

/// The latest friend presence, as fed from the background presence connection.
/// Render code reads this; the connection (in `crate::presence`) writes it.
#[derive(Default)]
pub struct PresenceView {
    /// Friend code → their presence. Nothing is known about a friend who isn't
    /// here, such as all of them while nobody tells.
    pub friends: HashMap<String, FriendPresence>,
    /// Codes that added this identity and are waiting for it to add them back
    /// — incoming friend requests, as the server last reported them.
    pub requests: Vec<String>,
    /// The names those people chose, for those who have one.
    pub request_names: Vec<SharedName>,
    /// This identity's own code, echoed by the server after the handshake.
    pub self_code: Option<String>,
    pub link: PresenceLinkState,
    live: Live,
    /// Somebody chose "Try now". The app loop passes it on.
    pub hurry: bool,
}

impl PresenceView {
    /// Shows how the connection is doing, a lost one only after a moment.
    /// Returns how long until this has to be called again although nothing
    /// happens.
    pub fn follow(&mut self, state: PresenceState, now: Instant) -> Option<Duration> {
        let left = self.live.follow(state == PresenceState::Connected, now);
        if left.is_none() {
            self.show(PresenceLinkState::Running(state));
        }
        left
    }

    /// Whether the connection works right now. What [`Self::link`] shows can
    /// be a moment older.
    pub fn told(&self) -> bool {
        self.live == Live::Known
    }

    /// Without a connection nobody knows who is here.
    pub fn show(&mut self, link: PresenceLinkState) {
        self.link = link;
        if !link.connected() {
            self.friends.clear();
        }
    }
}

/// The presence connection, as the UI describes it.
///
/// ```text
/// Off           --identity exists-->      Running(Connecting) | InvalidServer
/// Running(_)    --client reports s-->     Running(s), a loss only after a moment, see [`Live`]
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

/// What about this identity was not saved, and why. The next save that works
/// clears it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum IdentityTrouble {
    Names(String),
    Replacement(String),
}

/// How a status banner reads: fine, in progress, or needing attention.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tone {
    Good,
    Pending,
    Bad,
}

/// The server doesn't answer, and the app goes on asking it. Every page says
/// it with these words.
pub const UNREACHABLE: &str = "Can't reach the server. Trying again…";

impl PresenceLinkState {
    pub fn connected(self) -> bool {
        self == PresenceLinkState::Running(PresenceState::Connected)
    }

    /// The first connection is on its way, so nothing is wrong yet.
    pub fn starting(self) -> bool {
        matches!(self, Self::Off | Self::Running(PresenceState::Connecting))
    }

    /// What is wrong, for a page that shows friends. None while nothing is.
    pub fn trouble(self) -> Option<(Tone, &'static str)> {
        (!self.connected() && !self.starting()).then(|| self.banner())
    }

    /// The Settings banner: one sentence per state, never claiming more
    /// than is known.
    pub fn banner(self) -> (Tone, &'static str) {
        match self {
            PresenceLinkState::Running(PresenceState::Connected) => {
                (Tone::Good, "Connected to the server.")
            }
            PresenceLinkState::Running(PresenceState::Connecting) => {
                (Tone::Pending, "Connecting to the server…")
            }
            PresenceLinkState::Running(PresenceState::Reconnecting) => (Tone::Pending, UNREACHABLE),
            PresenceLinkState::Running(PresenceState::Failed) => (
                Tone::Bad,
                "The server refused the connection. Check the address, or update Clarity Share.",
            ),
            PresenceLinkState::Running(PresenceState::Closed) => {
                (Tone::Pending, "Disconnected from the server.")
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
    /// As they call themselves.
    pub name: String,
    /// The server vouches for it. Guests have none.
    pub friend_code: Option<String>,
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

    /// The end of its last minute: now, or the last sample when none will come after it.
    pub fn until(&self, goes_on: bool) -> Instant {
        let last = self.samples.back().filter(|_| !goes_on);
        last.map_or_else(Instant::now, |(at, _)| *at)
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

    pub fn end(&self) -> Instant {
        self.at + Duration::from_secs(self.seconds)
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

/// The one live room, if any: hosting it or watching it.
///
/// ```text
/// None                --open-->            Hosting
/// None                --join-->            Watching
/// Watching            --open-->            Hosting       the viewer leaves first
/// Watching            --join other room--> Watching      the viewer leaves first
/// Hosting | Watching  --join same room-->  unchanged     the Room is shown
/// Hosting (ended)     --open | join-->     Hosting | Watching   the ended room is dismissed
/// Hosting (running)   --open-->            refused       `Overlay::Busy` says why
/// Hosting (running)   --join other room--> refused       the same
/// Hosting | Watching  --leave | dismiss--> None
/// ```
///
/// Dropping a link is how its session leaves: a presenter detaches (the room
/// stays open on the server for a while, see `left_room`) and a viewer leaves
/// the room.
/// Holding each link with its view in one variant means neither outlives the
/// other and two sessions can never run at once. A room and a group call
/// exclude each other too. [`decide`] is the policy.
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

/// The room this app is in, summarized for [`decide`], with the link to it. A
/// room that ended is `None`, even while its reason is still on screen.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Role<'a> {
    None,
    /// There is no link until the server has opened the room.
    Hosting(Option<&'a str>),
    Watching(&'a str),
}

/// The group call this app is in, summarized for [`decide`]. A call that
/// ended is `None`, even while its reason is still on screen.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CallRole<'a> {
    None,
    In {
        group: &'a str,
        channel: &'a str,
        sharing: bool,
    },
}

/// Something that wants to start, or the end of the app, which has to ask
/// about the same things.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Start<'a> {
    Open,
    Join(&'a str),
    Call {
        group: &'a str,
        channel: &'a str,
    },
    /// With a recording that nobody else has.
    Quit {
        recording: bool,
    },
}

/// What stands in the way of a start, and so what the user is asked to leave.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Leaving {
    /// The group call.
    Call,
    /// The screen shared in the group call, which moving to another channel ends.
    Share,
    /// The room this app hosts. It closes for everyone.
    HostedRoom,
    WatchedRoom,
    /// A voice message or a recording of the screen that the server does not have. Only quitting
    /// ends it.
    Recording,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Decision {
    /// Start it, replacing whatever is there.
    Proceed,
    /// Already there: just show it.
    Show,
    /// A hosted room is still running; starting would abandon it.
    Refuse,
    /// Something the user would miss ends. Ask first.
    Ask(Leaving),
}

/// May `start` begin now? This is the only place that answers.
///
/// - Joining the room or the call that the user is in shows it.
/// - A hosted room that is still running is never replaced by another room:
///   that would silently strand its viewers, so the user is told to close it
///   first. A call may follow it once the user agrees to close it.
/// - A room and a call never run together. Both use the user's sound and
///   screen. Starting one while in the other asks first.
/// - Moving from one voice channel to another ends a shared screen, so that
///   asks too. Without a shared screen it just moves.
/// - Quitting asks before it ends a call, or a room for everyone in it, and
///   before a recording is lost. Only watching a room is nothing to ask about.
pub fn decide(role: Role, call: CallRole, start: Start) -> Decision {
    match (role, call, start) {
        (_, _, Start::Quit { recording: true }) => Decision::Ask(Leaving::Recording),
        (
            _,
            CallRole::In { group, channel, .. },
            Start::Call {
                group: to,
                channel: next,
            },
        ) if (group, channel) == (to, next) => Decision::Show,
        (Role::Hosting(Some(url)) | Role::Watching(url), _, Start::Join(target))
            if same_room(url, target) =>
        {
            Decision::Show
        }
        (Role::Hosting(_), _, Start::Call { .. } | Start::Quit { .. }) => {
            Decision::Ask(Leaving::HostedRoom)
        }
        (Role::Hosting(_), _, _) => Decision::Refuse,
        (Role::Watching(_), _, Start::Call { .. }) => Decision::Ask(Leaving::WatchedRoom),
        (_, CallRole::In { .. }, Start::Open | Start::Join(_) | Start::Quit { .. }) => {
            Decision::Ask(Leaving::Call)
        }
        (_, CallRole::In { sharing: true, .. }, Start::Call { .. }) => {
            Decision::Ask(Leaving::Share)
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
            Session::Hosting { view, .. } if view.running() => Role::Hosting(self.address()),
            Session::Watching { view, .. } if !view.ended() => Role::Watching(&view.url),
            _ => Role::None,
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

    /// The link to the room. A hosted one has it only while it is open.
    pub fn address(&self) -> Option<&str> {
        match self {
            Session::None => None,
            Session::Hosting { view, .. } => view.open().map(|open| open.viewer_url.as_str()),
            Session::Watching { view, .. } => Some(&view.url),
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

    pub fn chat_label(&self) -> String {
        match self
            .messages()
            .iter()
            .filter(|m| m.origin == ChatOrigin::Unread)
            .count()
        {
            0 => "Chat".into(),
            n @ 1..=99 => format!("Chat ({n})"),
            _ => "Chat (99+)".into(),
        }
    }

    pub fn observe_log(&mut self, focused: bool, at_bottom: bool) {
        let messages = match self {
            Session::None => return,
            Session::Hosting { view, .. } => &mut view.messages,
            Session::Watching { view, .. } => &mut view.messages,
        };
        for message in messages {
            message.origin.observe(focused, at_bottom);
        }
    }

    /// Whether the picture was on its way to anyone in the last minute, or in the last one before
    /// the room ended.
    pub fn measured(&self) -> bool {
        let history = match self {
            Session::None => return false,
            Session::Hosting { view, .. } => &view.bitrate_history,
            Session::Watching { view, .. } => &view.bitrate_history,
        };
        !history.samples().is_empty()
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

/// Something the interface asked to start. The app loop performs it: it owns
/// the runtime, window and context the links need. It holds what the user
/// typed or chose, so a question in between never costs them that.
#[derive(Clone, Debug, PartialEq)]
pub enum SessionStart {
    /// Create a room from the create dialog's choices and host it, idle.
    Open,
    /// Host this one again, idle.
    Back(LeftRoom),
    /// Join the room at this viewer URL.
    Join(String),
    /// Quick Share: open a link-access room sharing this source at once.
    #[cfg(windows)]
    Quick {
        target: clarity_client::CaptureTarget,
        label: String,
    },
    /// Join this voice channel, muted.
    Call { group: String, channel: String },
    /// Close the window for good, see [`Exit`](crate::closing::Exit).
    Quit,
    /// Quit through the same leave questions, then install and reopen.
    #[cfg(any(windows, test))]
    Update,
}

impl SessionStart {
    pub fn quits(&self) -> bool {
        matches!(self.as_start(false), Start::Quit { .. })
    }

    fn as_start(&self, recording: bool) -> Start<'_> {
        match self {
            Self::Open | Self::Back(_) => Start::Open,
            #[cfg(windows)]
            Self::Quick { .. } => Start::Open,
            Self::Join(url) => Start::Join(url),
            Self::Call { group, channel } => Start::Call { group, channel },
            Self::Quit => Start::Quit { recording },
            #[cfg(any(windows, test))]
            Self::Update => Start::Quit { recording },
        }
    }

    fn attempt(&self) -> Attempt {
        match self {
            Self::Join(_) => Attempt::Join,
            _ => Attempt::Create,
        }
    }
}

/// The start in progress. Every entry point goes through here: Home, the
/// sidebar, the palette, the Create and Join dialogs, a friend's Join, the
/// Quick Share shortcut, the tray and voice channels. So do quitting and
/// restarting for an update. Only a confirmed Update carries that intent
/// to the app loop. Cancelling the question drops it like any other start.
///
/// ```text
/// any              --ask s-->                       Asked(s)        the latest request wins
/// Asked(s)         --step, nothing in the way-->    Nothing         start s
/// Asked(s)         --step, already there-->         Nothing         show it
/// Asked(s)         --step, hosting-->               Nothing         `Overlay::Busy`
/// Asked(s)         --step, l in the way-->          Nothing         `Overlay::Leave { l, s }`
/// Overlay::Leave   --agree-->                       Agreed(l, s)
/// Agreed(l, s)     --step, l still there-->         Agreed(l, s)    leave l
/// Agreed(l, s)     --step, l gone-->                Nothing         start s
/// Agreed(l, s)     --step, m in the way-->          Nothing         ask about m
/// ```
///
/// Agreeing covers exactly the thing the user was asked about, never what
/// came later. Closing a hosted room takes a round trip, so Agreed waits and
/// tells it to leave again until it has. Joining a call replaces the previous
/// call and its shared screen in one move, so Agreed(Share) starts at once.
/// No terminal state.
#[derive(Debug, Default, PartialEq)]
pub enum Starting {
    #[default]
    Nothing,
    Asked(SessionStart),
    Agreed(Leaving, SessionStart),
}

/// What the app loop must do for a [`Starting`].
#[derive(Debug, PartialEq)]
pub enum Step {
    Nothing,
    Start(SessionStart),
    Show(SessionStart),
    Refuse(Attempt),
    Ask(Leaving, SessionStart),
    /// Leave this, then step again.
    Leave(Leaving),
}

impl Starting {
    /// Only a toast looks before it asks, and Windows alone shows them.
    #[cfg(any(windows, test))]
    pub fn is_none(&self) -> bool {
        *self == Self::Nothing
    }

    /// `recording` says that there is one that nobody else has.
    pub fn step(&mut self, role: Role, call: CallRole, recording: bool) -> Step {
        let (start, agreed) = match std::mem::take(self) {
            Self::Nothing => return Step::Nothing,
            Self::Asked(start) => (start, None),
            Self::Agreed(leaving, start) => (start, Some(leaving)),
        };
        match decide(role, call, start.as_start(recording)) {
            Decision::Proceed => Step::Start(start),
            Decision::Show => Step::Show(start),
            Decision::Refuse => Step::Refuse(start.attempt()),
            Decision::Ask(leaving) if agreed != Some(leaving) => Step::Ask(leaving, start),
            Decision::Ask(Leaving::Share) => Step::Start(start),
            Decision::Ask(leaving) => {
                *self = Self::Agreed(leaving, start);
                Step::Leave(leaving)
            }
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Screen {
    Home,
    Room,
    Friends,
    Groups,
    Settings,
}

/// Where leaving a room goes. Entering the Room from the groups screen
/// remembers Conversation. Groups keep their place, so that is all there is
/// to know. Leaving the room uses it once. Going to Home or Friends resets
/// it to Home, and so does losing the place, such as with another account or
/// server. No terminal state.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum RoomReturn {
    #[default]
    Home,
    Conversation,
}

impl RoomReturn {
    pub fn label(self) -> &'static str {
        match self {
            Self::Home => "Back to Home",
            Self::Conversation => "Back to conversation",
        }
    }

    /// A look at Settings or a conversation during a room changes nothing.
    fn visit(&mut self, from: Screen, to: Screen) {
        *self = match (from, to) {
            (Screen::Groups, Screen::Room) => Self::Conversation,
            (Screen::Home | Screen::Friends, Screen::Room)
            | (_, Screen::Home | Screen::Friends) => Self::Home,
            _ => *self,
        };
    }

    fn leave(&mut self) -> Screen {
        match std::mem::take(self) {
            Self::Home => Screen::Home,
            Self::Conversation => Screen::Groups,
        }
    }
}

/// One page of the app's settings.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SettingsSection {
    #[default]
    Profile,
    Privacy,
    Devices,
    Recovery,
    VoiceAudio,
    ScreenSharing,
    #[cfg(windows)]
    QuickShare,
    Video,
    Appearance,
    Notifications,
    Server,
    #[cfg(windows)]
    Startup,
    About,
}

impl SettingsSection {
    /// The sidebar lists every section in this order, below these headings.
    pub const GROUPS: [(&'static str, &'static [Self]); 3] = [
        (
            "You",
            &[Self::Profile, Self::Privacy, Self::Devices, Self::Recovery],
        ),
        (
            "Calls and sharing",
            &[
                Self::VoiceAudio,
                Self::ScreenSharing,
                #[cfg(windows)]
                Self::QuickShare,
                Self::Video,
            ],
        ),
        (
            "This device",
            &[
                Self::Appearance,
                Self::Notifications,
                Self::Server,
                #[cfg(windows)]
                Self::Startup,
                Self::About,
            ],
        ),
    ];

    pub fn all() -> impl Iterator<Item = Self> {
        Self::GROUPS
            .into_iter()
            .flat_map(|(_, sections)| sections.iter().copied())
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Profile => "Profile",
            Self::Appearance => "Appearance",
            Self::Notifications => "Notifications",
            Self::VoiceAudio => "Voice and audio",
            Self::ScreenSharing => "Screen sharing",
            #[cfg(windows)]
            Self::QuickShare => "Quick Share",
            Self::Privacy => "Privacy",
            Self::Devices => "Linked devices",
            Self::Recovery => "Account recovery",
            Self::Video => "Video",
            Self::Server => "Server and network",
            #[cfg(windows)]
            Self::Startup => "Startup and window",
            Self::About => "About",
        }
    }

    pub fn icon(self) -> Icon {
        match self {
            Self::Profile => Icon::Person,
            Self::Privacy => Icon::Lock,
            Self::Devices => Icon::Device,
            Self::Recovery => Icon::Key,
            Self::VoiceAudio => Icon::Mic,
            Self::ScreenSharing => Icon::ShareScreen,
            #[cfg(windows)]
            Self::QuickShare => Icon::Bolt,
            Self::Video => Icon::Video,
            Self::Appearance => Icon::Image,
            Self::Notifications => Icon::Bell,
            Self::Server => Icon::Server,
            #[cfg(windows)]
            Self::Startup => Icon::Window,
            Self::About => Icon::Info,
        }
    }

    /// The section a scene token names, such as `linked-devices`.
    #[cfg(any(test, debug_assertions))]
    fn from_token(token: &str) -> Option<Self> {
        Self::all().find(|section| section.label().to_lowercase().replace(' ', "-") == token)
    }
}

/// The section shown, remembered while the app runs, and the screen Settings
/// was opened from. Back and Esc return there once. No terminal state.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SettingsPlace {
    pub section: SettingsSection,
    #[cfg(windows)]
    pub(crate) preview: crate::notification_sound::Cue,
    back: Screen,
    /// The address under Server and network. Another section drops what was
    /// typed there.
    pub address: crate::settings::ServerAddress,
}

impl Default for SettingsPlace {
    fn default() -> Self {
        Self {
            section: SettingsSection::default(),
            #[cfg(windows)]
            preview: Default::default(),
            back: Screen::Home,
            address: Default::default(),
        }
    }
}

/// Where the app is: the first run, one short step at a time, then the main
/// screens.
///
/// ```text
/// FirstRun(Name) --a name-->                   FirstRun(Code)
/// FirstRun(Name) --a name and a link-->        Main { Home }, and the link opens
/// FirstRun(Name) --only the link of a device-->  FirstRun(Name), and the link opens over it
/// FirstRun(Name) --that device brings a name-->  Main { Home }
/// FirstRun(Name) --refused-->                  FirstRun(Name) with what was wrong
/// FirstRun(Name) --something typed-->          FirstRun(Name) without it
/// FirstRun(Code) --go on-->                    Main { Home }
/// Main           --go-->                       Main { screen }
/// ```
///
/// It starts at Name until there is an identity whose owner was asked for a
/// name, else in Main: whoever closes the app at Code has seen all there is,
/// and finds the code again beside their name. Whoever came with a link wants
/// to get there, so it skips Code. Linking needs an identity before it knows a
/// name, and it can fail. Then Name is still there, also after a restart.
/// Nothing else is reachable during the first run: navigation, overlays and
/// shortcuts all require `Main`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Mode {
    FirstRun(FirstRun),
    Main { screen: Screen },
}

/// The steps of the first run, see [`Mode`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FirstRun {
    /// Asks what others should call this person, and for the link they were
    /// sent or a server.
    Name { wrong: Option<Wrong> },
    /// Shows the friend code of the new identity.
    Code,
}

impl FirstRun {
    pub const START: Self = Self::Name { wrong: None };

    /// What was wrong may be right now.
    pub fn typed(&mut self) {
        if let Self::Name { wrong } = self {
            *wrong = None;
        }
    }

    pub fn refuse(&mut self, why: Wrong) {
        if let Self::Name { wrong } = self {
            *wrong = Some(why);
        }
    }
}

/// Why the first step did not go on. Each stands next to what it is about.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Wrong {
    Name(&'static str),
    Link(&'static str),
    /// This computer could not keep the profile.
    Profile(String),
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
/// None | Palette  --join with a link or code--> Join
/// Join            --it leads to a page-->  None, and that page opens
/// any             --a link of another server--> Elsewhere
/// Elsewhere       --open in browser-->     None
/// Elsewhere       --use its server-->      None, and Settings has its address filled in
/// any             --join a room while hosting--> Busy(Join)
/// any             --a start needs l to end--> Leave { l, back: the Create or Join dialog }
/// Leave           --leave and continue-->  None, and the start is agreed to
/// Leave           --stay | Esc | scrim-->  back, with everything typed into it
/// Leave           --l ends by itself-->    back
/// None            --share (Windows)-->     SourcePicker
/// None            --review identity-->     ReplaceIdentity for the displayed public key
/// ReplaceIdentity --confirm-->             None, replace only the reviewed identity
/// None            --name a friend-->       RenameFriend
/// None            --remove a friend-->     RemoveFriend
/// RenameFriend    --save-->                None, and the friend has the new name
/// RemoveFriend    --confirm-->             None, and the friend is gone
/// SourcePicker    --dismissed-->           None, and the pick is cancelled
/// SourcePicker    --pick ends elsewhere--> None                (Stop, Close, the room ending)
/// other           --Esc | scrim | ×-->     None
/// any             --another screen-->      None
/// ```
///
/// While a modal (anything but `Palette`) is open the global shortcuts are
/// inert; the palette is a launcher they may replace. Only moving between
/// conversations waits until it is closed. Esc closes the overlay before it
/// touches anything beneath.
#[derive(Debug, PartialEq)]
pub enum Overlay {
    None,
    /// Editing marks the first result. Arrow keys and a moving pointer mark
    /// another. The mark stays with its row while the list changes. If that
    /// is gone, or before there was one, the first row has it. Clearing
    /// returns to the empty search. Cancel and Esc close the overlay.
    Palette {
        selected: Option<crate::palette::RowId>,
        query: String,
    },
    /// The create-room modal. What stands in its way follows from the choices.
    Create,
    /// Asks for a link or a code. It is `wrong` once it could not be read,
    /// until it changes.
    Join {
        draft: String,
        wrong: bool,
    },
    /// A link into a group or for a device of another server.
    Elsewhere(AppLink),
    /// Starting a session was refused because a hosted room is running.
    Busy(Attempt),
    /// Starting `then` ends something the user is in. `back` is the dialog
    /// the question came from.
    Leave {
        leaving: Leaving,
        then: SessionStart,
        back: Option<Box<Overlay>>,
    },
    ReplaceIdentity {
        public_key: [u8; 32],
    },
    /// A name for a friend that only this person sees.
    RenameFriend {
        code: String,
        draft: String,
    },
    /// Asks before a friend is removed.
    RemoveFriend {
        code: String,
    },
    /// What the hosted room can share (Windows, which has no dialog for that
    /// itself). Open only while that room's share is picking.
    #[cfg(windows)]
    SourcePicker(crate::source_picker::SourcePicker),
}

impl Overlay {
    /// Consume the confirmation once, including a stale one.
    pub fn confirm_replacement(&mut self, current: [u8; 32]) -> bool {
        let Self::ReplaceIdentity { public_key } = *self else {
            return false;
        };
        *self = Self::None;
        current == public_key
    }

    pub fn is_none(&self) -> bool {
        matches!(self, Overlay::None)
    }

    /// Global shortcuts act only with nothing modal open.
    pub fn allows_shortcuts(&self) -> bool {
        matches!(self, Overlay::None | Overlay::Palette { .. })
    }

    /// Closes the source picker once no pick is in progress, so a pick can
    /// never start sharing behind whatever replaced it. Withdraws a question
    /// that no longer has anything to ask about.
    pub fn reconcile(&mut self, picking: bool, role: Role, call: CallRole, recording: bool) {
        #[cfg(windows)]
        if matches!(self, Overlay::SourcePicker(_)) && !picking {
            *self = Overlay::None;
        }
        #[cfg(not(windows))]
        let _ = picking;
        if let Overlay::Leave { leaving, then, .. } = self
            && decide(role, call, then.as_start(recording)) != Decision::Ask(*leaving)
        {
            *self = self.beneath();
        }
    }

    /// What closing the top-most thing leads to: from a question to the dialog
    /// it came from, and from anything else to nothing.
    fn beneath(&mut self) -> Self {
        match self {
            Self::Leave { back, .. } => back.take().map_or(Self::None, |back| *back),
            _ => Self::None,
        }
    }

    /// The question before `leaving` ends, over whatever dialog wants `then`.
    fn ask(&mut self, leaving: Leaving, then: SessionStart) -> Self {
        let dialog = matches!(self, Self::Create | Self::Join { .. });
        let back = dialog.then(|| Box::new(std::mem::replace(self, Self::None)));
        Self::Leave {
            leaving,
            then,
            back,
        }
    }
}

/// Global shortcuts act in the main screens with no modal open.
pub fn shortcuts_allowed(mode: &Mode, overlay: &Overlay) -> bool {
    matches!(mode, Mode::Main { .. }) && overlay.allows_shortcuts()
}

/// What one press of Esc closes: the topmost layer only. Menus, popovers and
/// sheets of the UI kit take the key before this is asked, and so does the
/// room's panel while it lies over the stage.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EscapeTarget {
    Overlay,
    /// The picture of a room that has the window to itself.
    Alone,
    /// The server address that is being changed.
    Address,
    Settings,
    /// Nothing here. The groups screen may have something of its own open.
    Nothing,
}

pub fn escape_target(
    overlay: &Overlay,
    alone: bool,
    address: bool,
    settings: bool,
) -> EscapeTarget {
    if !overlay.is_none() {
        EscapeTarget::Overlay
    } else if alone {
        EscapeTarget::Alone
    } else if address {
        EscapeTarget::Address
    } else if settings {
        EscapeTarget::Settings
    } else {
        EscapeTarget::Nothing
    }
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

/// How long a new room lives, "Closes after" in the Create dialog.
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
    pub codecs: crate::settings::CodecScan,
    #[cfg(any(windows, test))]
    pub updates: crate::updates::Updates,
    #[cfg(windows)]
    pub tray: crate::tray::Tray,
    pub mode: Mode,
    pub overlay: Overlay,
    pub exit: crate::closing::Exit,
    /// What the Room screen remembers about its panel, bar and dialogs.
    pub room: crate::room::RoomUi,
    pub stage_fit: StageFit,
    /// What the create dialog asks for: what the picture is good for, its
    /// sound, who can join, and how long the room lives. It starts with what
    /// was chosen the last time.
    pub new_room_profile: clarity_identity::CaptureProfile,
    #[cfg(windows)]
    pub room_audio: crate::presenter::AudioScope,
    #[cfg(windows)]
    pub sound_check: crate::sound_check::SoundCheck,
    #[cfg(windows)]
    pub audio_choices: Vec<String>,
    /// What was shared last, in rooms and calls.
    pub recent: crate::share_picker::Recent,
    /// Why the shortcut shared nothing the last time, until its page closes.
    #[cfg(windows)]
    pub quick_error: Option<String>,
    /// What the display is called that Quick Share uses, read when its page
    /// opens. None when it isn't connected or no display is chosen.
    #[cfg(windows)]
    pub quick_display: Option<String>,
    #[cfg(windows)]
    pub quick_hotkey: crate::quick_share::Hotkey,
    #[cfg(windows)]
    pub stop_hotkey: crate::quick_share::Hotkey,
    #[cfg(windows)]
    pub startup: crate::startup::Startup,
    pub new_room_access: RoomAccess,
    pub new_room_expiry: RoomExpiry,

    /// Device-local identity, contacts, and settings.
    pub store: clarity_identity::Store,
    /// Whether the last change of a setting was saved, and the last one of a
    /// friend. It counts until the app quits either way, and the pages say
    /// when it would be lost then, see [`Self::unsaved`].
    pub settings_save: Result<(), clarity_identity::StoreError>,
    pub contacts_save: Result<(), clarity_identity::StoreError>,
    /// Editable copies of the identity's names, bound to the fields under
    /// Profile and in the first run. Profile saves them when a field loses
    /// focus or the page closes, see `commit_names`.
    pub name_draft: String,
    pub device_draft: String,
    pub identity_trouble: Option<IdentityTrouble>,
    /// This copy opened because the one before it ended by a fault. Until the
    /// user has read it on Home.
    pub came_back: bool,
    /// The link or the server address typed in the first run. A link lets
    /// somebody in, so it is gone with that.
    pub link_draft: String,
    /// What was pasted, while its server is not in use yet. It lets somebody
    /// in, so it is never saved, and ends with the app.
    waiting: Option<Pasted>,
    /// The Friends "add by code" inputs.
    pub friend_code_draft: String,
    pub friend_name_draft: String,
    pub friend_form: FriendForm,
    pub home_unread: crate::home::UnreadList,

    /// Live friend presence, written each frame from the presence connection.
    pub presence_view: PresenceView,
    /// The one live session.
    pub session: Session,
    pub left_rooms: LeftRooms,
    pub doorbell: Doorbell,
    /// What the interface asked to start, performed by the app loop.
    pub starting: Starting,
    pub room_return: RoomReturn,
    pub settings: SettingsPlace,
    /// Where the cursor goes as soon as that field is drawn.
    cursor: Option<CursorTo>,
}

/// What became of the last code in the form on the Friends page.
///
/// ```text
/// any     --send-->           Refused | Asked
/// Refused | Asked --another code, or another page--> Open
/// ```
#[derive(Debug, PartialEq, Eq)]
pub enum FriendForm {
    Open,
    /// Why nobody was added.
    Refused(&'static str),
    /// Somebody with this code was.
    Asked(String),
}

/// A field on another page that a button or a shortcut leads to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CursorTo {
    FriendCode,
    DisplayName,
}

impl AppState {
    /// Whether somebody came here to fill in this field. Asked once.
    pub fn takes_cursor(&mut self, field: CursorTo) -> bool {
        self.cursor.take_if(|to| *to == field).is_some()
    }

    /// Whether the user pinned this friend. Pinned friends lead every list.
    pub fn pinned(&self, code: &str) -> bool {
        let pins = &self.store.settings.favorites;
        pins.iter().any(|pin| pin == code)
    }

    pub fn toggle_pin(&mut self, code: &str) {
        let pinned = self.pinned(code);
        let pins = &mut self.store.settings.favorites;
        match pinned {
            true => pins.retain(|pin| pin != code),
            false => pins.push(code.to_owned()),
        }
        self.save_settings();
    }

    /// Takes a friend off the list, or takes back a request.
    ///
    /// The other side still has you, which looks exactly like a new request
    /// from them. That would bring back at once who was just removed, so it
    /// counts as ignored.
    pub fn remove_friend(&mut self, code: &str) {
        self.store.contacts.remove(code);
        self.save_contacts();
        let settings = &mut self.store.settings;
        settings.favorites.retain(|pin| pin != code);
        if !settings.dismissed_requests.iter().any(|gone| gone == code) {
            settings.dismissed_requests.push(code.to_owned());
        }
        self.save_settings();
    }

    /// The Friends page, ready for a friend code.
    pub fn open_friend_form(&mut self) {
        self.cursor = Some(CursorTo::FriendCode);
        self.go(Screen::Friends);
    }

    /// Friends' open rooms with the name of whose they are, those of pinned
    /// friends first. Home, the sidebar and the palette all list them from
    /// here. Links stay borrowed until the user actually joins.
    pub fn hosted_rooms<'a>(
        &'a self,
        names: Names<'a>,
    ) -> impl Iterator<Item = (&'a str, &'a HostedRoom)> {
        let friends = &self.presence_view.friends;
        [true, false].into_iter().flat_map(move |pinned| {
            let contacts = self.store.contacts.iter();
            contacts
                .filter(move |contact| self.pinned(&contact.code) == pinned)
                .filter_map(move |contact| {
                    let room = friends.get(&contact.code)?.hosting.as_ref()?;
                    Some((names.of(&contact.code), room))
                })
        })
    }

    /// This user is in that room already.
    pub fn watches(&self, room: &HostedRoom) -> bool {
        let start = Start::Join(&room.viewer_url);
        decide(self.session.role(), CallRole::None, start) == Decision::Show
    }

    /// What the button of a room says. Where you are there is nothing to join.
    pub fn way_in(&self, room: &HostedRoom) -> &'static str {
        match self.watches(room) {
            true => "Open",
            false => "Join",
        }
    }

    /// Codes of people who added this identity and wait for an answer.
    pub fn friend_requests(&self) -> impl Iterator<Item = &str> {
        self.presence_view
            .requests
            .iter()
            .filter(|code| self.store.contacts.name_of(code).is_none())
            .filter(|code| !self.store.settings.dismissed_requests.contains(code))
            .map(String::as_str)
    }

    /// Who asks to come into your room. Nobody without an open one.
    pub fn at_the_door(&self) -> &[JoinRequest] {
        let open = self.session.hosting().and_then(PresenterView::open);
        open.filter(|room| !room.closing)
            .map_or(&[], |room| &room.requests)
    }

    /// Whether to say outside the window now that somebody asks to come into
    /// your room.
    pub fn door_rings(&mut self, in_front: bool, now: Instant) -> bool {
        let seen = in_front || !self.store.settings.notify_requests;
        let asking = self.at_the_door().len();
        let Some(room) = self.session.hosting().and_then(PresenterView::open) else {
            self.doorbell = Doorbell::default();
            return false;
        };
        self.doorbell.observe(&room.room_id, asking, seen, now) && !self.room.alerts.muted()
    }

    /// Adds somebody by code, without a nickname. That sends a friend
    /// request, or accepts theirs.
    pub fn add_friend(&mut self, code: &str) {
        let _ = self.add_friend_as(code, "");
    }

    /// Adds somebody by code, with a nickname if there is one.
    pub fn add_friend_as(&mut self, code: &str, nickname: &str) -> Result<(), ContactError> {
        let own = self.store.identity.as_ref().map(Identity::friend_code);
        // A contact named by its code shows the name that person shares.
        let nickname = nickname.trim();
        let name = if nickname.is_empty() { code } else { nickname };
        let contacts = &mut self.store.contacts;
        contacts.add(code, name, &own.unwrap_or_default())?;
        // Whoever asked already said who they are.
        let asked = &self.presence_view.request_names;
        if let Some(known) = asked.iter().find(|known| known.code == code) {
            contacts.learn_name(code, &known.name);
        }
        self.save_contacts();
        Ok(())
    }

    /// Adds whom the form on the Friends page names. What is refused stays in it.
    pub fn send_friend_form(&mut self) {
        let code = self.friend_code_draft.clone();
        let nickname = self.friend_name_draft.clone();
        self.friend_form = match self.add_friend_as(&code, &nickname) {
            Ok(()) => {
                self.friend_code_draft.clear();
                self.friend_name_draft.clear();
                FriendForm::Asked(code::normalize(&code).unwrap_or(code))
            }
            Err(error) => FriendForm::Refused(refusal(&error)),
        };
    }

    /// Gives a friend another name, which nobody else sees. An empty one
    /// brings back the name they chose.
    pub fn rename_friend(&mut self, code: &str, name: &str) {
        let name = name.trim();
        let name = if name.is_empty() { code } else { name };
        self.store.contacts.rename(code, name);
        self.save_contacts();
    }

    /// Asks for another name for a friend. One that is only their code is no
    /// name to start from.
    pub fn open_rename(&mut self, code: &str) {
        let name = self.store.contacts.name_of(code).unwrap_or_default();
        let named = clarity_protocol::code::normalize(name).as_deref() != Some(code);
        self.set_overlay(Overlay::RenameFriend {
            code: code.to_owned(),
            draft: if named {
                name.to_owned()
            } else {
                String::new()
            },
        });
    }

    /// Builds the initial state from persisted data. First run — no identity —
    /// opens on onboarding; otherwise home.
    pub fn new(mut store: clarity_identity::Store) -> Self {
        let settings_save = match crate::settings::keep_only_the_server(&mut store.settings) {
            true => store.persist_settings(),
            false => Ok(()),
        };
        let mode = if store.identity.is_some() && !store.settings.first_run {
            Mode::Main {
                screen: Screen::Home,
            }
        } else {
            Mode::FirstRun(FirstRun::START)
        };
        let mut state = Self {
            mode,
            overlay: Overlay::None,
            exit: Default::default(),
            room: Default::default(),
            stage_fit: StageFit::Fit,
            new_room_profile: store.settings.capture_profile,
            #[cfg(windows)]
            room_audio: crate::presenter::AudioScope::Off,
            #[cfg(windows)]
            sound_check: Default::default(),
            #[cfg(windows)]
            audio_choices: Vec::new(),
            recent: Default::default(),
            #[cfg(windows)]
            quick_error: None,
            #[cfg(windows)]
            quick_display: None,
            #[cfg(windows)]
            quick_hotkey: crate::quick_share::Hotkey::Off,
            #[cfg(windows)]
            stop_hotkey: crate::quick_share::Hotkey::Off,
            #[cfg(windows)]
            startup: crate::startup::Startup::Stale(None),
            codecs: crate::settings::CodecScan::Idle,
            #[cfg(any(windows, test))]
            updates: crate::updates::Updates::new(),
            #[cfg(windows)]
            tray: crate::tray::Tray::default(),
            new_room_access: store.settings.room_access,
            new_room_expiry: RoomExpiry::TwoHours,
            store,
            settings_save,
            contacts_save: Ok(()),
            name_draft: String::new(),
            device_draft: String::new(),
            identity_trouble: None,
            came_back: false,
            link_draft: String::new(),
            waiting: None,
            friend_code_draft: String::new(),
            friend_name_draft: String::new(),
            friend_form: FriendForm::Open,
            home_unread: Default::default(),
            presence_view: PresenceView::default(),
            session: Session::None,
            left_rooms: LeftRooms::default(),
            doorbell: Doorbell::default(),
            starting: Starting::Nothing,
            room_return: RoomReturn::Home,
            settings: SettingsPlace::default(),
            cursor: None,
        };
        state.reset_names();
        state
    }

    /// The name chat carries for messages this user sends.
    pub fn own_display_name(&self) -> String {
        self.store
            .identity
            .as_ref()
            .map(|identity| identity.display_name().to_owned())
            .unwrap_or_else(|| "You".to_owned())
    }

    /// The same, unless this user goes by another name in this room.
    pub fn name_in_room(&self) -> String {
        let own = || self.own_display_name();
        self.room.name.clone().unwrap_or_else(own)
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
        let from = self.name_in_room();
        match &mut self.session {
            Session::Hosting { link, view } => {
                push_chat_message(&mut view.messages, from, text.clone(), ChatOrigin::Sent);
                link.chat(text);
            }
            Session::Watching { link, view } => {
                push_chat_message(&mut view.messages, from, text.clone(), ChatOrigin::Sent);
                link.chat(text);
            }
            Session::None => {}
        }
    }

    /// Joining the room of the last session again, such as after the connection was lost, keeps whose
    /// room it is, how loud it was, the message that was being written, and the name this user goes
    /// by there, which is returned. Without it the presenter would now read the name of the profile.
    pub fn return_to(&self, room: &mut ViewerView) -> Option<String> {
        let last = self.session.watching()?;
        if last.room_code.is_none() || last.room_code != room.room_code {
            return None;
        }
        room.presenter = last.presenter.clone();
        room.volume = last.volume;
        room.chat_draft = last.chat_draft.clone();
        self.room.name.clone()
    }

    /// Replaces the session, dropping (and so leaving) the old one.
    pub fn set_session(&mut self, session: Session) {
        #[cfg(windows)]
        self.tray.sounds.room_changed();
        self.stage_fit = StageFit::Fit;
        self.session = session;
        self.room.restart();
    }

    /// Leaves the session, or dismisses an ended one. A room that this app
    /// hosts stays open for a while, and Home leads back to it.
    pub fn leave_session(&mut self) {
        let now = Instant::now();
        let left = match &self.session {
            Session::Hosting { link, view } => link.way_back(view, now),
            Session::Watching { .. } | Session::None => None,
        };
        self.set_session(Session::None);
        let destination = match left {
            Some(room) => {
                self.left_rooms.add(room, now);
                Screen::Home
            }
            None => self.room_return.leave(),
        };
        self.go(destination);
    }

    /// Asks to host a room again that was left.
    pub fn go_back(&mut self, room: LeftRoom) {
        self.starting = Starting::Asked(SessionStart::Back(room));
    }

    /// Asks to join the room at `viewer_url`. Nothing changes on screen until
    /// it starts, so a dialog keeps what was typed (see [`Starting`]).
    pub fn join_room(&mut self, viewer_url: String) {
        self.starting = Starting::Asked(SessionStart::Join(viewer_url));
    }

    /// The button of a link in a message. A room is joined, and an invitation
    /// shows its group first.
    pub fn go_to(&mut self, url: String) {
        let Some(link) = AppLink::parse(&url) else {
            return self.join_room(url);
        };
        match Pasted::link(link, &self.store.settings.signaling_server) {
            // The chat of a room can be on any server.
            Pasted::Elsewhere(link) => self.set_overlay(Overlay::Elsewhere(link)),
            here => self.waiting = Some(here),
        }
    }

    /// Asks to open an idle room. Sharing starts later with
    /// [`start_share`](Self::start_share).
    pub fn open_room(&mut self) {
        self.starting = Starting::Asked(SessionStart::Open);
    }

    /// Asks to join a voice channel, muted, or to show it when already there.
    pub fn join_call(&mut self, group: String, channel: String) {
        self.starting = Starting::Asked(SessionStart::Call { group, channel });
    }

    /// Asks to quit. That starts nothing, but it ends what a start would.
    pub fn quit(&mut self) {
        self.starting = Starting::Asked(SessionStart::Quit);
    }

    /// Whether the hosted room has to close before what the user agreed to
    /// goes on. Quitting doesn't wait for a server that is away: without its
    /// presenter the room ends there by itself.
    pub fn waits_for_room(&self) -> bool {
        let quits = matches!(&self.starting, Starting::Agreed(_, start) if start.quits());
        let room = self.session.hosting();
        !quits || room.is_some_and(|room| room.open().is_some() && !room.offline())
    }

    /// Hides the window. A notice says what goes on without it, and the first
    /// time that Clarity itself does.
    #[cfg(windows)]
    pub fn hide_in_tray(&mut self, ctx: &egui::Context) {
        let told = std::mem::replace(&mut self.store.settings.told_keeps_running, true);
        if !told {
            self.save_settings();
        }
        self.tray.hide(ctx, !told);
    }

    /// Shares `target` at once, in the room that is open, or asks to open one
    /// for it.
    #[cfg(windows)]
    pub fn quick_share(&mut self, target: clarity_client::CaptureTarget, label: String) {
        if let Session::Hosting { link, view } = &mut self.session
            && let HostEffect::Pick(ticket) = view.on(HostEvent::Share)
        {
            let tone_map = self.store.settings.hdr_tone_mapping;
            let source = crate::presenter::Source::Target { target, tone_map };
            link.awaits = Awaits::Share;
            link.share(source, ticket, label);
            return;
        }
        self.starting = Starting::Asked(SessionStart::Quick { target, label });
    }

    /// Asks the user before `leaving` ends. The dialog the start came from
    /// waits underneath.
    pub fn ask_to_leave(&mut self, leaving: Leaving, then: SessionStart) {
        let next = self.overlay.ask(leaving, then);
        self.set_overlay(next);
    }

    /// "Leave and continue": the start goes ahead once the thing is gone.
    pub fn agree_to_leave(&mut self) {
        if let Overlay::Leave { leaving, then, .. } = &self.overlay {
            self.starting = Starting::Agreed(*leaving, then.clone());
            self.set_overlay(Overlay::None);
        }
    }

    /// Applies a share control to the hosted room and performs its effect.
    /// A no-op unless hosting; the machine ignores controls its phase does
    /// not offer.
    fn host(&mut self, event: HostEvent) {
        let Session::Hosting { link, view } = &mut self.session else {
            return;
        };
        #[cfg(windows)]
        if !matches!(event, HostEvent::Pause | HostEvent::Resume) {
            // What somebody decides in the window takes the place of Quick Share.
            link.awaits = Awaits::Nothing;
        }
        let command = match view.on(event) {
            HostEffect::Pick(ticket) => {
                let source = crate::presenter::share_source();
                // Windows has no system picker: the app lists displays and
                // windows itself, and the choice returns via `share`.
                #[cfg(windows)]
                if matches!(source, crate::presenter::Source::Screen) {
                    let picker = crate::source_picker::SourcePicker::new(link.access_policy);
                    self.overlay = Overlay::SourcePicker(picker);
                    return;
                }
                let name = match source {
                    crate::presenter::Source::Pattern(_) => "Test pattern",
                    // The desktop's own picker does not say what was chosen.
                    _ => "",
                };
                link.share(source, ticket, name.to_owned());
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

    /// "Share screen" and "Change source": opens the picker. The choice starts
    /// sharing, or takes over from what is shared.
    pub fn start_share(&mut self) {
        self.host(HostEvent::Share);
    }

    pub fn pause_share(&mut self) {
        self.host(HostEvent::Pause);
    }

    pub fn resume_share(&mut self) {
        self.host(HostEvent::Resume);
    }

    /// "Share sound". Nobody hears anything of the room from now on, or again.
    pub fn switch_sound(&mut self) {
        if let Session::Hosting { link, view } = &mut self.session {
            let on = view.sound.switch();
            link.command(PresenterSessionCommand::HoldAudio(!on));
        }
    }

    /// Stops the share (or abandons a pick), keeping the room open.
    pub fn stop_share(&mut self) {
        self.host(HostEvent::Stop);
    }

    /// Ends the room for everyone.
    pub fn close_room(&mut self) {
        self.host(HostEvent::Close);
    }

    /// Closes the picker and shares its choice, if the pick is still current.
    #[cfg(windows)]
    pub fn share(&mut self, source: crate::presenter::Source, name: String) {
        self.overlay = Overlay::None;
        if let Session::Hosting { link, view } = &mut self.session
            && let Some(ticket) = view.picking_ticket()
        {
            view.pointer.clear();
            link.share(source, ticket, name);
        }
    }

    /// Answers a pending join request and removes it from the queue.
    pub fn answer_request(&mut self, peer_id: String, admit: bool) {
        let Session::Hosting { link, view } = &mut self.session else {
            return;
        };
        if !view.open().is_some_and(|room| {
            !room.closing
                && room.reconnecting.is_none()
                && room
                    .requests
                    .iter()
                    .any(|request| request.peer_id == peer_id)
        }) {
            return;
        }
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

    /// Keeps the overlay consistent with the room and the call: the source
    /// picker closes once its pick has ended elsewhere, and a question closes
    /// once its subject has.
    pub fn reconcile_overlay(&mut self, call: CallRole, recording: bool) {
        let picking = self
            .session
            .hosting()
            .is_some_and(|view| view.picking_ticket().is_some());
        let role = self.session.role();
        self.overlay.reconcile(picking, role, call, recording);
    }
}

/// What this device is called under Linked devices, here and on the others.
pub fn device_name(identity: &Identity) -> String {
    chosen_device_name(identity).unwrap_or_else(|| KIND_OF_DEVICE.to_owned())
}

/// What its owner recognizes a device by that has no name yet.
pub const KIND_OF_DEVICE: &str = match cfg!(windows) {
    true => "Windows computer",
    false => "Linux computer",
};

/// The name that somebody gave this device in the settings.
fn chosen_device_name(identity: &Identity) -> Option<String> {
    let network = ["HOSTNAME", "COMPUTERNAME"].map(|name| std::env::var(name).ok());
    chosen_name(identity.device_name(), &network)
}

/// Clarity Share used to fill in the name that the computer has in its network.
/// Nobody chose that one for this, and it may tell whose computer it is.
fn chosen_name(saved: &str, network: &[Option<String>]) -> Option<String> {
    let filled_in = network.iter().flatten().any(|name| name == saved) || saved == "This device";
    let name = clarity_protocol::profile::shareable(saved);
    (!filled_in && !name.is_empty()).then_some(name)
}

impl AppState {
    /// The main screen shown, or `None` during the first run.
    pub fn screen(&self) -> Option<Screen> {
        match self.mode {
            Mode::Main { screen } => Some(screen),
            Mode::FirstRun(_) => None,
        }
    }

    pub fn on_screen(&self, screen: Screen) -> bool {
        self.screen() == Some(screen)
    }

    /// Which page of the groups is on screen. The others give up what they
    /// hold, such as a recovery code.
    pub fn groups_shown(&self) -> Shown {
        match (self.screen(), self.settings.section) {
            (Some(Screen::Groups), _) => Shown::Groups,
            (Some(Screen::Settings), SettingsSection::Privacy) => {
                Shown::Account(AccountSection::Blocks)
            }
            (Some(Screen::Settings), SettingsSection::Devices) => {
                Shown::Account(AccountSection::Devices)
            }
            (Some(Screen::Settings), SettingsSection::Recovery) => {
                Shown::Account(AccountSection::Recovery)
            }
            (Some(Screen::Settings), SettingsSection::VoiceAudio) => Shown::Audio,
            _ => Shown::Elsewhere,
        }
    }

    /// The picture of the room has the window of the app to itself.
    pub fn room_alone(&self) -> bool {
        self.room.placement.alone() && self.on_screen(Screen::Room)
    }

    /// The sidebar is present everywhere except beside such a picture and in
    /// the first run, which is a full-bleed welcome with no room context.
    pub fn shows_sidebar(&self) -> bool {
        !self.room_alone() && matches!(self.mode, Mode::Main { .. })
    }

    /// Saves the settings after a change.
    pub fn save_settings(&mut self) {
        self.settings_save = self.store.persist_settings();
    }

    /// Saves the friends after a change.
    pub fn save_contacts(&mut self) {
        self.contacts_save = self.store.persist_contacts();
    }

    /// The last change would be gone after a restart.
    pub fn unsaved(&self) -> bool {
        self.settings_save.is_err() || self.contacts_save.is_err()
    }

    pub fn set_group_alerts(&mut self, mode: clarity_identity::GroupAlerts) {
        self.store.settings.group_alerts = mode;
        self.save_settings();
    }

    /// Shows a main screen, closing any overlay. Ignored during the first run.
    pub fn go(&mut self, screen: Screen) {
        if let Mode::Main { screen: current } = &mut self.mode {
            let from = std::mem::replace(current, screen);
            self.room_return.visit(from, screen);
            if from != screen {
                self.friend_form = FriendForm::Open;
                self.home_unread = Default::default();
            }
            if screen == Screen::Settings && from != Screen::Settings {
                self.settings.back = from;
            }
            self.set_overlay(Overlay::None);
            self.leave_section();
            if screen == Screen::Settings {
                self.enter_section();
            }
        }
    }

    /// The open section of Settings closes, or no section was open.
    fn leave_section(&mut self) {
        self.settings.address = Default::default();
        #[cfg(windows)]
        {
            self.quick_error = None;
        }
        self.commit_names();
        // A name that can't be used is not kept. One that couldn't be saved is.
        if !self.names_unsaved() {
            self.reset_names();
        }
    }

    /// The names typed under Profile couldn't be saved.
    fn names_unsaved(&self) -> bool {
        matches!(self.identity_trouble, Some(IdentityTrouble::Names(_)))
    }

    /// The fields under Profile show the names in use.
    fn reset_names(&mut self) {
        if let Some(identity) = &self.store.identity {
            self.name_draft = identity.display_name().to_owned();
            self.device_draft = chosen_device_name(identity).unwrap_or_default();
        }
    }

    /// Reads again what may have changed since this section was last open.
    fn enter_section(&mut self) {
        match self.settings.section {
            SettingsSection::Video => self.codecs.reopen(),
            #[cfg(windows)]
            SettingsSection::Startup => self.startup.reopen(),
            #[cfg(windows)]
            SettingsSection::QuickShare => {
                let choice = &self.store.settings.quick_source;
                self.quick_display = crate::quick_share::display_name(choice);
            }
            _ => {}
        }
    }

    /// Shows one section of Settings.
    pub fn open_settings(&mut self, section: SettingsSection) {
        self.settings.section = section;
        self.go(Screen::Settings);
    }

    /// Back to where Settings was opened from.
    pub fn close_settings(&mut self) {
        let back = std::mem::replace(&mut self.settings.back, Screen::Home);
        self.go(match back {
            Screen::Room if self.session.is_none() => Screen::Home,
            screen => screen,
        });
    }

    /// The server of whoever enters none in the first run: the one that this
    /// build came with, or one that was in use here before.
    pub fn known_server(&self) -> Option<String> {
        let saved = &self.store.settings.signaling_server;
        known_server(saved, option_env!("CLARITY_ONBOARDING_SERVER"))
    }

    /// The identity exists now. Whoever came with a link goes where it leads,
    /// and everybody else sees their friend code. Without a name the first run
    /// goes on, see [`Mode`].
    pub fn introduced(&mut self, link: Option<Pasted>) {
        self.link_draft.clear();
        self.waiting = link;
        if self.store.settings.first_run {
            self.mode = Mode::FirstRun(FirstRun::START);
        } else if self.waiting.is_some() {
            self.finish_first_run();
        } else {
            self.mode = Mode::FirstRun(FirstRun::Code);
        }
    }

    /// Leaves the first run for Home, once an identity exists.
    pub fn finish_first_run(&mut self) {
        if self.store.identity.is_some() {
            self.reset_names();
            self.mode = Mode::Main {
                screen: Screen::Home,
            };
        }
    }

    /// Moves to another server. The connections notice it by themselves.
    pub fn connect_to(&mut self, server: String) {
        self.store.settings.signaling_server = server;
        self.save_settings();
    }

    /// The name typed under Profile as groups see it, or what is wrong with it.
    /// The one in use is always right. So is none, and people then see the
    /// friend code.
    pub fn typed_name(&self) -> Result<String, &'static str> {
        use clarity_protocol::profile;
        let typed = self.name_draft.trim();
        let saved = self.store.identity.as_ref().map(|i| i.display_name());
        if saved == Some(typed) {
            return Ok(typed.to_owned());
        }
        if typed.chars().count() > profile::MAX_PROFILE_NAME_CHARS {
            return Err("Use at most 40 characters.");
        }
        let name = profile::shareable(typed);
        // Of what has letters, only a code is left out as a whole.
        match name.is_empty() && typed.contains(char::is_alphanumeric) {
            true => Err("A friend code can't be a name."),
            false => Ok(name),
        }
    }

    /// Saves the names typed under Profile, if they changed and can be used.
    /// The fields then show them as they were saved.
    pub fn commit_names(&mut self) {
        let Some(mut identity) = self.store.identity.clone() else {
            return;
        };
        let typed = self.typed_name();
        let right = typed.is_ok();
        let name = typed.unwrap_or_else(|_| identity.display_name().to_owned());
        let device = clarity_protocol::profile::shareable(&self.device_draft);
        let old_device = chosen_device_name(&identity).unwrap_or_default();
        let renamed = name != identity.display_name();
        if renamed || device != old_device {
            identity.set_display_name(name);
            identity.set_device_name(device);
            let saved = self.store.save_identity(identity);
            self.identity_trouble = saved.err().map(|e| IdentityTrouble::Names(e.to_string()));
            if renamed {
                // The field for it says so.
                self.knows_name_shows();
            }
        } else if self.names_unsaved() {
            // The old names are typed again, so nothing is left to save.
            self.identity_trouble = None;
        }
        if right && !self.names_unsaved() {
            self.reset_names();
        }
    }

    /// The name that others see by now, while its owner may still think that
    /// it stays on this device.
    pub fn name_to_explain(&self) -> Option<String> {
        if self.store.settings.told_name_shows {
            return None;
        }
        let identity = self.store.identity.as_ref()?;
        let name = clarity_protocol::profile::shareable(identity.display_name());
        (!name.is_empty()).then_some(name)
    }

    /// The user knows by now that others see the display name.
    pub fn knows_name_shows(&mut self) {
        if !std::mem::replace(&mut self.store.settings.told_name_shows, true) {
            self.save_settings();
        }
    }

    /// The profile, ready for another display name.
    pub fn open_name_field(&mut self) {
        self.cursor = Some(CursorTo::DisplayName);
        self.open_settings(SettingsSection::Profile);
    }

    /// Takes over the name of the device whose groups this one uses now, unless
    /// it has one. It is the same person.
    pub fn go_by(&mut self, name: &str) {
        let named = |state: &Self| !state.own_display_name().trim().is_empty();
        if named(self) {
            return;
        }
        self.name_draft = clarity_protocol::profile::shareable(name);
        self.commit_names();
        if self.store.settings.first_run && named(self) {
            self.store.settings.first_run = false;
            self.save_settings();
            self.finish_first_run();
        }
    }

    /// Replaces the overlay. Dismissing the source picker this way cancels
    /// its pick.
    pub fn set_overlay(&mut self, next: Overlay) {
        if matches!(self.mode, Mode::FirstRun(_)) {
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
        if !matches!(next, Overlay::Create) {
            self.sound_check = Default::default();
        }
        self.overlay = next;
    }

    /// Closes the top-most layer. A question returns to the dialog it came
    /// from.
    pub fn close_overlay(&mut self) {
        let next = self.overlay.beneath();
        self.set_overlay(next);
    }

    /// Opens the command palette with a fresh query.
    pub fn open_palette(&mut self) {
        self.set_overlay(Overlay::Palette {
            selected: None,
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
        self.new_room_access = self.usual_access();
        self.new_room_profile = self.store.settings.capture_profile;
        // A call is asked about when the choices are sent, not before them.
        let next = match decide(self.session.role(), CallRole::None, Start::Open) {
            Decision::Refuse => Overlay::Busy(Attempt::Create),
            _ => Overlay::Create,
        };
        self.set_overlay(next);
    }

    /// Who a new room lets in unless the user picks something else: whoever the
    /// last one did. Friends only would let nobody in as long as there are no
    /// friends, so then everybody has to ask. That does not change the setting.
    pub fn usual_access(&self) -> RoomAccess {
        match self.store.settings.room_access {
            RoomAccess::FriendsOnly if !self.has_friends() => RoomAccess::AskFirst,
            access => access,
        }
    }

    /// Somebody added this person back.
    pub fn has_friends(&self) -> bool {
        self.store.contacts.active().next().is_some()
    }

    /// Asks for a link or a code. Only the link of a room needs the own room
    /// closed, so whether that is in the way shows when it is joined.
    pub fn open_join(&mut self) {
        self.set_overlay(Overlay::Join {
            draft: String::new(),
            wrong: false,
        });
    }

    /// Settings, with the server of this link ready to be used. Nothing
    /// changes before the user says so there, and then the link is followed.
    pub fn use_server_of(&mut self, link: AppLink) {
        self.open_settings(SettingsSection::Server);
        self.settings.address.change(crate::pasted::origin(&link));
        self.waiting = Some(Pasted::Elsewhere(link));
    }

    /// Somebody opened this link outside of the app, such as in a browser. While
    /// the first run still asks for one, it is as if they had pasted it there.
    /// Otherwise it is what to follow.
    pub fn opened(&mut self, link: AppLink) -> Option<Pasted> {
        if let Mode::FirstRun(step) = &mut self.mode {
            if *step != FirstRun::Code {
                step.typed();
                self.link_draft = link.to_string();
                return None;
            }
            self.finish_first_run();
        }
        Some(Pasted::link(link, &self.store.settings.signaling_server))
    }

    /// The link that waited for its server, once that is the one in use. It
    /// waits no longer when the user keeps another one.
    pub fn link_to_follow(&mut self) -> Option<Pasted> {
        let link = match self.waiting.take()? {
            Pasted::Elsewhere(link) => Pasted::link(link, &self.store.settings.signaling_server),
            link => link,
        };
        if !matches!(link, Pasted::Elsewhere(_)) {
            return Some(link);
        }
        if self.on_screen(Screen::Settings) && self.settings.address.is_open() {
            self.waiting = Some(link);
        }
        None
    }

    /// One press of Esc: the topmost layer closes, and only that one. False
    /// when none of the layers here was open.
    pub fn escape(&mut self) -> bool {
        match escape_target(
            &self.overlay,
            self.room_alone(),
            self.on_screen(Screen::Settings) && self.settings.address.is_open(),
            self.on_screen(Screen::Settings),
        ) {
            EscapeTarget::Overlay => self.close_overlay(),
            EscapeTarget::Alone => self.room.place(Move::Back),
            EscapeTarget::Address => self.settings.address.close(),
            EscapeTarget::Settings => self.close_settings(),
            EscapeTarget::Nothing => return false,
        }
        true
    }

    /// Drives the state to a named scene, one token at a time, so a view can
    /// be rendered directly without clicking through the UI. False when the
    /// token names nothing here (group views have their own, see
    /// `Groups::demo_scene`).
    ///
    /// Screens: `home` `room` `friends` `groups` `settings` `onboarding`.
    /// Settings sections: their label in lower case with dashes, such as
    /// `voice-and-audio`. More states of them are in `settings::SCENES`.
    /// Overlays and variants: `palette` (and what is typed there, see
    /// `searched`), `create`, `join`, `busy` (the
    /// hosting refusal), `leave-call` (opening a room during a call),
    /// `left` (a room of yours is open without you),
    /// `quit` (during a call or while hosting),
    /// `replace-identity`, `motion` (a new room for games and video),
    /// `offline` (the server can't be reached), `picker` (the Windows source
    /// picker, listing made-up displays and windows). The room has its own
    /// tokens, see `RoomUi::apply_scene`.
    #[cfg(any(test, debug_assertions))]
    pub fn apply_scene(&mut self, token: &str) -> bool {
        let screen = |screen| Mode::Main { screen };
        match token {
            "home" => self.mode = screen(Screen::Home),
            "room" => self.mode = screen(Screen::Room),
            "friends" => self.mode = screen(Screen::Friends),
            "groups" => self.mode = screen(Screen::Groups),
            "settings" => self.mode = screen(Screen::Settings),
            "replace-identity" => {
                if let Some(identity) = &self.store.identity {
                    self.overlay = Overlay::ReplaceIdentity {
                        public_key: identity.public_key(),
                    };
                }
            }
            "onboarding" => {
                self.name_draft.clear();
                self.mode = Mode::FirstRun(FirstRun::START);
            }
            token if let Some(query) = searched(token) => {
                self.overlay = Overlay::Palette {
                    selected: None,
                    query: query.to_owned(),
                }
            }
            "create" => self.open_create(),
            "join" => {
                self.overlay = Overlay::Join {
                    draft: String::new(),
                    wrong: false,
                }
            }
            "busy" => self.overlay = Overlay::Busy(Attempt::Join),
            "leave-call" => self.ask_to_leave(Leaving::Call, SessionStart::Open),
            "left" => {
                let room = crate::room::demo::left_room();
                self.left_rooms.add(room, Instant::now());
            }
            "quit" => {
                let leaving = match self.session.hosting() {
                    Some(_) => Leaving::HostedRoom,
                    None => Leaving::Call,
                };
                self.ask_to_leave(leaving, SessionStart::Quit);
            }
            // Nobody asks the system for the key in the demo, so it is refused.
            "push-to-talk" | "push-to-talk-refused" => {
                use clarity_identity::TalkKey::{Anywhere, InApp};
                let choice = if token == "push-to-talk" {
                    InApp
                } else {
                    Anywhere
                };
                self.store.settings.audio.push_to_talk = choice;
            }
            "motion" => self.new_room_profile = clarity_identity::CaptureProfile::Motion,
            // The groups lose their own connection with the same token.
            "offline" => {
                let lost = PresenceLinkState::Running(PresenceState::Reconnecting);
                self.presence_view.show(lost);
            }
            #[cfg(windows)]
            "picker" => {
                self.overlay = Overlay::SourcePicker(crate::room::demo::source_picker());
            }
            other if self.on_screen(Screen::Room) && self.room.apply_scene(other) => {}
            other if crate::friends_demo::scene(self, other) => {}
            other => {
                let Some(section) = SettingsSection::from_token(other) else {
                    return crate::settings::demo_scene(self, other);
                };
                self.settings.section = section;
                self.mode = screen(Screen::Settings);
            }
        }
        true
    }
}

/// What is typed in the search in the scenes about it.
#[cfg(any(test, debug_assertions))]
fn searched(token: &str) -> Option<&'static str> {
    Some(match token {
        "palette" => "",
        "palette-found" => "ma",
        "palette-link" => "https://clarity.example/r/ROOMAAAA#key",
        "palette-broken-link" => "https://clarity.example/r/ROOMAAAA",
        "palette-code" => "0b6e746969f748158a8602d8347f951b",
        "palette-nothing" => "zebra",
        _ => return None,
    })
}

/// The server that was in use here, else the one that a packaged community
/// build suggests. The default is neither. It leads to this computer, where
/// only developers have a server.
fn known_server(saved: &str, suggested: Option<&str>) -> Option<String> {
    let default = clarity_identity::Settings::default().signaling_server;
    let saved = Some(saved).filter(|saved| *saved != default);
    [saved, suggested]
        .into_iter()
        .flatten()
        .find_map(crate::settings::server_address)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::groups::demo::Profile;
    use clarity_identity::LinkedAccount;

    #[test]
    fn the_last_minute_stands_still_once_the_room_has_ended() {
        let last = Instant::now() - Duration::from_secs(300);
        let mut history = BitrateHistory::default();
        history.record_at(last - Duration::from_secs(1), 2_000);
        history.record_at(last, 2_000);
        assert_eq!(history.until(false), last);
        assert!(history.until(true) > last);
    }

    #[test]
    fn room_return_is_single_use_and_remembers_only_a_conversation() {
        let mut route = RoomReturn::default();
        assert_eq!(route.leave(), Screen::Home);
        route.visit(Screen::Groups, Screen::Room);
        assert_eq!(route.label(), "Back to conversation");
        // Reading along or a look at Settings during the room is no detour.
        for (from, to) in [
            (Screen::Room, Screen::Settings),
            (Screen::Settings, Screen::Room),
            (Screen::Room, Screen::Groups),
        ] {
            route.visit(from, to);
            assert_eq!(route, RoomReturn::Conversation);
        }
        assert_eq!(route.leave(), Screen::Groups);
        assert_eq!(route.leave(), Screen::Home);
        for elsewhere in [Screen::Home, Screen::Friends] {
            route.visit(Screen::Groups, Screen::Room);
            route.visit(Screen::Room, elsewhere);
            route.visit(elsewhere, Screen::Room);
            assert_eq!(route.label(), "Back to Home");
        }
    }

    #[test]
    fn replacing_identity_requires_the_reviewed_key_and_a_fresh_confirmation() {
        let mut review = Overlay::ReplaceIdentity {
            public_key: [1; 32],
        };
        assert!(!review.allows_shortcuts());
        assert!(!review.confirm_replacement([2; 32]));
        assert_eq!(review, Overlay::None);
        assert!(!review.confirm_replacement([1; 32]));
        review = Overlay::ReplaceIdentity {
            public_key: [1; 32],
        };
        assert!(review.confirm_replacement([1; 32]));
        assert!(!review.confirm_replacement([1; 32]));
    }

    #[test]
    fn the_first_run_needs_no_server_where_one_was_in_use_or_came_with_the_app() {
        let suggested = Some("https://friends.example");
        let known = |saved: &str, suggested| known_server(saved, suggested);
        let used = "https://other.example";
        assert_eq!(known(used, suggested).as_deref(), Some(used));
        // Only a developer has a server on this computer.
        let default = clarity_identity::Settings::default().signaling_server;
        for none in ["", " ", &default] {
            assert_eq!(known(none, suggested).as_deref(), suggested, "{none:?}");
            assert_eq!(known(none, None), None, "{none:?}");
            assert_eq!(known(none, Some(" ")), None, "{none:?}");
        }
    }

    #[test]
    fn the_first_run_asks_for_a_name_and_shows_what_was_wrong_until_it_changes() {
        let mut step = FirstRun::START;
        let wrong = || Wrong::Name("Enter a name to continue.");
        step.refuse(wrong());
        let refused = FirstRun::Name {
            wrong: Some(wrong()),
        };
        assert_eq!(step, refused);
        step.typed();
        assert_eq!(step, FirstRun::START);
        // The profile exists now, so none of that applies any more.
        let mut last = FirstRun::Code;
        last.typed();
        last.refuse(wrong());
        assert_eq!(last, FirstRun::Code);
    }

    #[test]
    fn the_first_run_ends_with_the_friend_code_or_where_the_link_leads() {
        for link in [None, Some(Pasted::Group("code".into()))] {
            let mut state = app("first-run");
            state.mode = Mode::FirstRun(FirstRun::START);
            state.link_draft = "https://clarity.example/join#secret".into();
            state.introduced(link.clone());
            assert_eq!(state.link_draft, "", "it has been used");
            let code = Mode::FirstRun(FirstRun::Code);
            assert_eq!(state.mode == code, link.is_none());
            assert_eq!(state.on_screen(Screen::Home), link.is_some());
            assert_eq!(state.link_to_follow(), link);
            assert_eq!(state.link_to_follow(), None, "once");
        }
    }

    #[test]
    fn a_link_in_a_message_joins_a_room_and_only_shows_a_group() {
        let mut state = app("message-links");
        state.store.settings.signaling_server = "https://clarity.example".into();
        let room = "https://clarity.example/r/one#key";
        state.go_to(room.into());
        let join = SessionStart::Join(room.into());
        assert_eq!(state.starting, Starting::Asked(join));
        state.starting = Starting::Nothing;
        let code = "0b6e746969f748158a8602d8347f951b";
        state.go_to(format!("https://clarity.example/join#{code}"));
        assert_eq!(state.starting, Starting::Nothing);
        assert_eq!(state.link_to_follow(), Some(Pasted::Group(code.into())));
        // In the chat of a room on another server.
        state.go_to(format!("https://elsewhere.example/join#{code}"));
        assert!(matches!(state.overlay, Overlay::Elsewhere(_)));
        assert_eq!(state.link_to_follow(), None);
    }

    #[test]
    fn home_comes_after_the_first_run_only_with_a_profile() {
        let mut state = app("first-run");
        let identity = state.store.identity.take();
        state.mode = Mode::FirstRun(FirstRun::Code);
        state.finish_first_run();
        assert_eq!(state.mode, Mode::FirstRun(FirstRun::Code));
        state.store.identity = identity;
        state.finish_first_run();
        assert!(state.on_screen(Screen::Home));
    }

    #[test]
    fn an_address_from_an_older_version_loses_the_secret_of_its_link() {
        let whole = "https://clarity.example/r/one#secret";
        let Profile {
            mut store,
            folder: _folder,
        } = Profile::new("old-address");
        store.settings.signaling_server = whole.into();
        store.settings.linked_account = Some(LinkedAccount {
            recovered: false,
            server: whole.into(),
            device: "device".into(),
            account: "account".into(),
        });
        store.persist_settings().expect("a new file");
        let state = AppState::new(store);
        let saved = clarity_identity::Store::open_in(state.store.dir()).expect("the same profile");
        for settings in [&state.store.settings, &saved.settings] {
            assert_eq!(settings.signaling_server, "https://clarity.example");
            let linked = settings.linked_account.as_ref().expect("still in use");
            assert_eq!(linked.server, "https://clarity.example");
        }
    }

    #[test]
    fn a_device_goes_by_the_name_it_was_given_or_else_by_its_kind() {
        let network = [None, Some("DESKTOP-4F2K1".to_owned())];
        let chosen = |saved: &str| chosen_name(saved, &network);
        assert_eq!(chosen(" Laptop ").as_deref(), Some("Laptop"));
        for none in ["", " ", "This device", "DESKTOP-4F2K1", "clr-ABCD-EFGH"] {
            assert_eq!(chosen(none), None, "{none:?}");
        }
        let mut identity = Identity::create("Sam", "Laptop").expect("a new key");
        assert_eq!(device_name(&identity), "Laptop");
        identity.set_device_name("");
        assert_eq!(device_name(&identity), KIND_OF_DEVICE);
    }

    #[test]
    fn the_name_of_the_other_device_is_taken_only_where_there_is_none() {
        // The folder stays as long as the test needs it.
        let Profile {
            store,
            folder: _folder,
        } = Profile::new("go-by");
        let mut state = AppState::new(store);
        let name = |state: &AppState| {
            let identity = state.store.identity.as_ref().expect("a profile");
            identity.display_name().to_owned()
        };
        state.go_by("Mara");
        assert_eq!(name(&state), "Sam");
        state.name_draft.clear();
        state.commit_names();
        assert_eq!(name(&state), "");
        // It comes from a server, so it gets the same treatment as any other.
        for (theirs, taken) in [("", ""), ("clr-ABCD-EFGH", ""), (" Ma\u{202e}ra ", "Mara")] {
            state.go_by(theirs);
            assert_eq!(name(&state), taken, "{theirs:?}");
        }
        assert_eq!(state.name_draft, "Mara", "Settings shows it");
        let saved = clarity_identity::Store::open_in(state.store.dir()).expect("the same profile");
        assert_eq!(saved.identity.expect("saved").display_name(), "Mara");
    }

    /// The state of an app whose profile has gone, so nothing is saved.
    fn app(name: &str) -> AppState {
        AppState::new(Profile::new(name).store)
    }

    /// Adds friends, who all added this person back.
    fn befriend(state: &mut AppState, codes: &[&str]) {
        for code in codes {
            state.add_friend_as(code, "").unwrap();
            state.store.contacts.confirm(code);
        }
    }

    const MARA: &str = "clr-MARA-MARA";
    const DANI: &str = "clr-DANI-DANI";

    #[test]
    fn the_usual_access_lets_somebody_in_even_without_friends() {
        let mut state = app("access");
        state.store.settings.room_access = RoomAccess::FriendsOnly;
        assert_eq!(state.usual_access(), RoomAccess::AskFirst);
        // Somebody who has not answered yet could not join either.
        state.add_friend_as(MARA, "").unwrap();
        assert_eq!(state.usual_access(), RoomAccess::AskFirst);
        state.open_create();
        assert_eq!(state.new_room_access, RoomAccess::AskFirst);
        let kept = state.store.settings.room_access;
        assert_eq!(kept, RoomAccess::FriendsOnly, "it is what they chose");
        state.store.contacts.confirm(MARA);
        assert_eq!(state.usual_access(), RoomAccess::FriendsOnly);
        state.store.settings.room_access = RoomAccess::AnyoneWithLink;
        state.remove_friend(MARA);
        assert_eq!(state.usual_access(), RoomAccess::AnyoneWithLink);
    }

    #[test]
    fn a_friend_gets_a_name_loses_it_and_goes_with_their_pin() {
        let mut state = app("friend");
        state.add_friend_as(" clr-mara-mara ", " Captain ").unwrap();
        state.store.contacts.confirm(MARA);
        assert_eq!(state.store.contacts.name_of(MARA), Some("Captain"));
        let asks = |state: &mut AppState| {
            state.open_rename(MARA);
            assert!(!state.overlay.allows_shortcuts());
            let Overlay::RenameFriend { code, draft } = &state.overlay else {
                panic!("{:?}", state.overlay)
            };
            assert_eq!(code, MARA);
            draft.clone()
        };
        assert_eq!(asks(&mut state), "Captain");
        assert!(state.escape());
        assert_eq!(state.overlay, Overlay::None);
        // Without a name of yours, theirs shows. Here that is only a code, and
        // nobody wants to edit that.
        state.rename_friend(MARA, "  ");
        assert_eq!(state.store.contacts.name_of(MARA), Some(MARA));
        assert_eq!(asks(&mut state), "");
        state.toggle_pin(MARA);
        assert!(state.pinned(MARA));
        state.remove_friend(MARA);
        assert!(!state.pinned(MARA) && state.store.contacts.is_empty());
    }

    #[test]
    fn a_lost_connection_forgets_who_is_here_only_after_a_moment() {
        use PresenceState::{Connected, Connecting, Reconnecting};
        let start = Instant::now();
        let lost = PresenceLinkState::Running(Reconnecting);
        let mut view = PresenceView::default();
        assert_eq!(view.follow(Connected, start), None);
        let mara = FriendPresence {
            code: MARA.into(),
            online: true,
            hosting: None,
            name: None,
            last_seen_seconds_ago: None,
        };
        view.friends.insert(MARA.into(), mara);
        view.requests = vec![DANI.into()];
        assert_eq!(view.follow(Reconnecting, start), Some(Live::MOMENT));
        assert!(view.link.connected() && view.friends.contains_key(MARA));
        assert_eq!(view.follow(Reconnecting, start + Live::MOMENT), None);
        assert_eq!(view.link, lost);
        assert!(view.friends.is_empty());
        // Somebody asked, whoever is here now.
        assert_eq!(view.requests, [DANI]);

        // There was nothing to forget, so the first try says at once that it failed.
        let mut view = PresenceView::default();
        assert_eq!(view.follow(Connecting, start), None);
        assert_eq!(view.link.trouble(), None);
        assert_eq!(view.follow(Reconnecting, start), None);
        assert_eq!(view.link, lost);
        assert_eq!(view.link.trouble(), Some((Tone::Pending, UNREACHABLE)));
    }

    #[test]
    fn whoever_asked_to_be_a_friend_keeps_the_name_they_gave() {
        let mut state = app("asked");
        state.presence_view.requests = vec![MARA.into(), DANI.into()];
        state.presence_view.request_names = vec![SharedName {
            code: MARA.into(),
            name: "Captain".into(),
        }];
        state.add_friend(MARA);
        state.add_friend(DANI);
        let names = Names::new(&state.store.contacts, &[]);
        assert_eq!(names.of(MARA), "Captain");
        assert_eq!(names.of(DANI), DANI);
    }

    #[test]
    fn a_code_that_cannot_be_added_stays_in_the_form_and_says_why() {
        let mut state = app("refused");
        state.go(Screen::Friends);
        let own = state.store.identity.as_ref().expect("a profile");
        let refused = |error| FriendForm::Refused(refusal(&error));
        for (code, answer) in [
            ("clr-1234", refused(ContactError::InvalidCode)),
            (&own.friend_code(), refused(ContactError::IsSelf)),
            (" clr-mara-mara ", FriendForm::Asked(MARA.into())),
            (MARA, refused(ContactError::AlreadyAdded)),
        ] {
            let asked = matches!(answer, FriendForm::Asked(_));
            state.friend_code_draft = code.into();
            state.friend_name_draft = "Mara".into();
            state.send_friend_form();
            assert_eq!(state.friend_form, answer);
            let left = if asked { ["", ""] } else { [code, "Mara"] };
            assert_eq!([&state.friend_code_draft, &state.friend_name_draft], left);
        }
        assert_eq!(state.store.contacts.name_of(MARA), Some("Mara"));
        state.go(Screen::Home);
        assert_eq!(state.friend_form, FriendForm::Open);
    }

    #[test]
    fn open_rooms_come_in_the_order_you_added_friends_after_the_pinned_ones() {
        let mut state = app("rooms");
        let codes = [MARA, DANI, "clr-PRIY-PRIY", "clr-RENR-RENR"];
        befriend(&mut state, &codes);
        // Priya has no room.
        for code in [codes[3], codes[1], codes[0]] {
            let friend = FriendPresence {
                code: code.into(),
                online: true,
                hosting: Some(HostedRoom {
                    room_id: code.into(),
                    viewer_url: ROOM_A.into(),
                    viewer_count: 0,
                    sharing_state: clarity_protocol::SharingState::Idle,
                }),
                name: None,
                last_seen_seconds_ago: None,
            };
            state.presence_view.friends.insert(code.into(), friend);
        }
        let rooms = |state: &AppState| -> Vec<String> {
            let names = Names::new(&state.store.contacts, &[]);
            let rooms = state.hosted_rooms(names);
            rooms.map(|(_, room)| room.room_id.clone()).collect()
        };
        assert_eq!(rooms(&state), [codes[0], codes[1], codes[3]]);
        state.toggle_pin(codes[3]);
        assert_eq!(rooms(&state), [codes[3], codes[0], codes[1]]);
    }

    const ROOM_A: &str = "https://clarity.example/r/ROOMAAAA#key";
    const ROOM_B: &str = "https://clarity.example/r/ROOMBBBB#key";
    const HOSTING: Role = Role::Hosting(Some(ROOM_A));
    const WATCHING: Role = Role::Watching(ROOM_A);

    const LOUNGE: Start = Start::Call {
        group: "friends",
        channel: "lounge",
    };

    fn call(channel: &str, sharing: bool) -> CallRole<'_> {
        CallRole::In {
            group: "friends",
            channel,
            sharing,
        }
    }

    #[test]
    fn nothing_running_starts_anything() {
        for start in [Start::Open, Start::Join(ROOM_A), LOUNGE] {
            assert_eq!(decide(Role::None, CallRole::None, start), Decision::Proceed);
        }
    }

    #[test]
    fn joining_while_hosting_is_refused() {
        for role in [Role::Hosting(None), HOSTING] {
            // The join-by-link modal asks before a link is typed.
            for url in [ROOM_B, ""] {
                assert_eq!(
                    decide(role, CallRole::None, Start::Join(url)),
                    Decision::Refuse
                );
            }
        }
    }

    #[test]
    fn opening_while_hosting_is_refused() {
        assert_eq!(
            decide(HOSTING, CallRole::None, Start::Open),
            Decision::Refuse
        );
    }

    #[test]
    fn quitting_asks_only_before_it_ends_a_call_or_your_own_room() {
        let quit = |role, call| decide(role, call, Start::Quit { recording: false });
        for role in [Role::None, WATCHING] {
            assert_eq!(quit(role, CallRole::None), Decision::Proceed);
        }
        for role in [Role::Hosting(None), HOSTING] {
            assert_eq!(
                quit(role, CallRole::None),
                Decision::Ask(Leaving::HostedRoom)
            );
        }
        for sharing in [false, true] {
            assert_eq!(
                quit(Role::None, call("lounge", sharing)),
                Decision::Ask(Leaving::Call)
            );
        }
    }

    #[test]
    fn quitting_asks_first_about_a_recording_and_then_about_the_rest() {
        let mut starting = Starting::Asked(SessionStart::Quit);
        let call = call("lounge", false);
        let ask = |leaving| Step::Ask(leaving, SessionStart::Quit);
        assert_eq!(
            starting.step(Role::None, call, true),
            ask(Leaving::Recording)
        );
        starting = Starting::Agreed(Leaving::Recording, SessionStart::Quit);
        assert_eq!(
            starting.step(Role::None, call, true),
            Step::Leave(Leaving::Recording)
        );
        assert_eq!(starting.step(Role::None, call, false), ask(Leaving::Call));
        // Nothing else ends it, so nothing else asks.
        for role in [Role::None, WATCHING] {
            starting = Starting::Asked(SessionStart::Join(ROOM_B.into()));
            assert!(matches!(
                starting.step(role, CallRole::None, true),
                Step::Start(_)
            ));
        }
    }

    #[test]
    fn a_question_about_a_recording_goes_away_once_it_is_sent() {
        let mut overlay = Overlay::None.ask(Leaving::Recording, SessionStart::Quit);
        overlay.reconcile(false, Role::None, CallRole::None, true);
        assert!(!overlay.is_none());
        overlay.reconcile(false, Role::None, CallRole::None, false);
        assert!(overlay.is_none());
    }

    #[test]
    fn opening_while_watching_replaces_the_viewer() {
        assert_eq!(
            decide(WATCHING, CallRole::None, Start::Open),
            Decision::Proceed
        );
    }

    #[test]
    fn joining_the_room_that_one_is_in_only_shows_it() {
        for (role, another) in [(HOSTING, Decision::Refuse), (WATCHING, Decision::Proceed)] {
            let join = |url: &str| decide(role, CallRole::None, Start::Join(url));
            assert_eq!(join(ROOM_A), Decision::Show);
            assert_eq!(join(&format!(" {ROOM_A} ")), Decision::Show);
            assert_eq!(join(ROOM_B), another);
        }
    }

    #[test]
    fn a_room_and_a_call_never_replace_each_other_without_asking() {
        for start in [Start::Open, Start::Join(ROOM_A), Start::Join("")] {
            for sharing in [false, true] {
                assert_eq!(
                    decide(Role::None, call("lounge", sharing), start),
                    Decision::Ask(Leaving::Call)
                );
            }
        }
        assert_eq!(
            decide(HOSTING, CallRole::None, LOUNGE),
            Decision::Ask(Leaving::HostedRoom)
        );
        assert_eq!(
            decide(WATCHING, CallRole::None, LOUNGE),
            Decision::Ask(Leaving::WatchedRoom)
        );
    }

    #[test]
    fn moving_between_channels_asks_only_when_it_would_end_a_shared_screen() {
        let to_lounge = |call| decide(Role::None, call, LOUNGE);
        assert_eq!(to_lounge(call("lounge", false)), Decision::Show);
        assert_eq!(to_lounge(call("lounge", true)), Decision::Show);
        assert_eq!(to_lounge(call("study", false)), Decision::Proceed);
        assert_eq!(
            to_lounge(call("study", true)),
            Decision::Ask(Leaving::Share)
        );
        // The same channel ID in another group is another channel.
        let other = CallRole::In {
            group: "work",
            channel: "lounge",
            sharing: false,
        };
        assert_eq!(to_lounge(other), Decision::Proceed);
    }

    fn lounge() -> SessionStart {
        SessionStart::Call {
            group: "friends".into(),
            channel: "lounge".into(),
        }
    }

    #[test]
    fn a_start_runs_once_and_a_newer_request_replaces_it() {
        let mut starting = Starting::Asked(SessionStart::Open);
        assert_eq!(
            starting.step(Role::None, CallRole::None, false),
            Step::Start(SessionStart::Open)
        );
        assert_eq!(
            starting.step(Role::None, CallRole::None, false),
            Step::Nothing
        );
        starting = Starting::Asked(SessionStart::Join(ROOM_A.into()));
        assert_eq!(
            starting.step(WATCHING, CallRole::None, false),
            Step::Show(SessionStart::Join(ROOM_A.into()))
        );
        for (start, attempt) in [
            (SessionStart::Open, Attempt::Create),
            (
                SessionStart::Back(crate::room::demo::left_room()),
                Attempt::Create,
            ),
            (SessionStart::Join(ROOM_B.into()), Attempt::Join),
        ] {
            starting = Starting::Asked(start);
            assert_eq!(
                starting.step(HOSTING, CallRole::None, false),
                Step::Refuse(attempt)
            );
            assert!(starting.is_none());
        }
    }

    #[test]
    fn an_agreed_start_leaves_first_and_waits_until_it_has() {
        let mut starting = Starting::Asked(lounge());
        assert_eq!(
            starting.step(HOSTING, CallRole::None, false),
            Step::Ask(Leaving::HostedRoom, lounge())
        );
        assert!(starting.is_none(), "nothing happens until the user answers");
        starting = Starting::Agreed(Leaving::HostedRoom, lounge());
        // Closing takes a round trip, and a room still being created cannot
        // close yet, so it is told again.
        for _ in 0..3 {
            assert_eq!(
                starting.step(HOSTING, CallRole::None, false),
                Step::Leave(Leaving::HostedRoom)
            );
        }
        assert_eq!(
            starting.step(Role::None, CallRole::None, false),
            Step::Start(lounge())
        );
        assert!(starting.is_none());
    }

    #[test]
    fn agreeing_covers_only_what_was_asked_about() {
        let mut starting = Starting::Agreed(Leaving::WatchedRoom, lounge());
        // The watched room ended and a shared screen is in the way now.
        assert_eq!(
            starting.step(Role::None, call("study", true), false),
            Step::Ask(Leaving::Share, lounge())
        );
        // Joining replaces the old call and its share in one move.
        starting = Starting::Agreed(Leaving::Share, lounge());
        assert_eq!(
            starting.step(Role::None, call("study", true), false),
            Step::Start(lounge())
        );
    }

    #[test]
    fn a_question_keeps_the_dialog_under_it_with_what_was_typed() {
        let typed = || Overlay::Join {
            draft: ROOM_A.into(),
            wrong: false,
        };
        let join = || SessionStart::Join(ROOM_A.into());
        let in_call = call("lounge", false);
        let mut overlay = typed().ask(Leaving::Call, join());
        assert!(!overlay.allows_shortcuts());
        overlay.reconcile(false, Role::None, in_call, false);
        assert!(matches!(overlay, Overlay::Leave { .. }));
        assert_eq!(overlay.beneath(), typed());
        // The call ended by itself: there is nothing left to ask.
        overlay = typed().ask(Leaving::Call, join());
        overlay.reconcile(false, Role::None, CallRole::None, false);
        assert_eq!(overlay, typed());
        // Any other layer is replaced, not kept.
        for mut other in [Overlay::None, Overlay::Busy(Attempt::Join)] {
            let mut question = other.ask(Leaving::Call, SessionStart::Open);
            assert_eq!(question.beneath(), Overlay::None);
        }
    }

    #[test]
    fn every_settings_section_has_its_own_name_and_scene() {
        let mut seen = std::collections::HashSet::new();
        for section in SettingsSection::all() {
            let token = section.label().to_lowercase().replace(' ', "-");
            assert_eq!(SettingsSection::from_token(&token), Some(section));
            assert!(seen.insert(token));
        }
        assert_eq!(SettingsSection::from_token("groups"), None);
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
                selected: None,
                query: String::new()
            }
        ));
        assert!(!shortcuts_allowed(&main, &Overlay::Create));
        assert!(!shortcuts_allowed(
            &main,
            &Overlay::Join {
                draft: String::new(),
                wrong: false
            }
        ));
        assert!(!shortcuts_allowed(&main, &Overlay::Busy(Attempt::Join)));
        for step in [FirstRun::START, FirstRun::Code] {
            assert!(!shortcuts_allowed(&Mode::FirstRun(step), &Overlay::None));
        }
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
            selected: None,
            query: String::new(),
        };
        let none = &Overlay::None;
        for (layers, expected) in [
            ((&palette, true, true, true), EscapeTarget::Overlay),
            ((none, true, true, true), EscapeTarget::Alone),
            ((none, false, true, true), EscapeTarget::Address),
            ((none, false, false, true), EscapeTarget::Settings),
            ((none, false, false, false), EscapeTarget::Nothing),
        ] {
            let (overlay, alone, address, settings) = layers;
            assert_eq!(escape_target(overlay, alone, address, settings), expected);
        }
    }

    #[cfg(windows)]
    #[test]
    fn the_source_picker_closes_when_its_pick_ends() {
        let mut overlay = Overlay::SourcePicker(Default::default());
        overlay.reconcile(true, HOSTING, CallRole::None, false);
        assert!(matches!(overlay, Overlay::SourcePicker(_)));
        overlay.reconcile(false, HOSTING, CallRole::None, false);
        assert_eq!(overlay, Overlay::None);
    }

    #[test]
    fn only_the_page_on_screen_counts_as_shown_to_the_groups() {
        use AccountSection::*;
        let profile = crate::groups::demo::Profile::new("shown");
        let mut state = AppState::new(profile.store);
        for screen in [Screen::Home, Screen::Room, Screen::Friends] {
            state.settings.section = SettingsSection::Recovery;
            state.go(screen);
            assert_eq!(state.groups_shown(), Shown::Elsewhere);
        }
        state.go(Screen::Groups);
        assert_eq!(state.groups_shown(), Shown::Groups);
        for section in SettingsSection::all() {
            state.open_settings(section);
            let shown = match section {
                SettingsSection::Privacy => Shown::Account(Blocks),
                SettingsSection::Devices => Shown::Account(Devices),
                SettingsSection::Recovery => Shown::Account(Recovery),
                SettingsSection::VoiceAudio => Shown::Audio,
                _ => Shown::Elsewhere,
            };
            assert_eq!(state.groups_shown(), shown, "{section:?}");
        }
        // Nothing is on screen before there is a profile.
        for step in [FirstRun::START, FirstRun::Code] {
            state.mode = Mode::FirstRun(step);
            assert_eq!(state.groups_shown(), Shown::Elsewhere);
        }
    }

    #[test]
    fn reconcile_leaves_other_overlays_alone() {
        let mut overlay = Overlay::Create;
        overlay.reconcile(false, Role::None, CallRole::None, false);
        assert_eq!(overlay, Overlay::Create);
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
