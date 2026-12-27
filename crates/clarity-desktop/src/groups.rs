//! Private groups: the signed-in connection, the last confirmed roster,
//! where the user is, the conversations with their drafts, and the call.
//!
//! [`Groups::drive`] runs every frame from `App::logic`, whatever is on
//! screen, so calls, unread counts and drafts survive navigation. Everything
//! ends only when the server, the identity or the account changes. Drawing
//! reads what `drive` left behind and queues what the user chose. It never
//! talks to the server.
//!
//! # Read
//!
//! - [`Groups::roster`] is the last list the server confirmed, see [`Roster`].
//!   A running command or a lost connection never empties it. But without a
//!   connection nobody in it is online or in a call.
//! - [`Groups::connection`] says how current that is, and [`Groups::loaded`]
//!   whether there has been a list at all.
//! - [`Roster::names`] is what to call somebody. Never show a code where a
//!   name will do.
//! - [`Groups::tiles`], [`Groups::directs`], [`Groups::conversations`] and
//!   [`Groups::live_calls`] are the roster as the rail, the sidebars, Home
//!   and the palette list it.
//!
//! # Change something on the server
//!
//! - [`Groups::issue`] sends a command. They go out one at a time in the
//!   order they were chosen, and the same one is never queued twice.
//! - `Groups::ask_first` does the same after a sheet has asked, for what can't
//!   be undone. The words are in `group_question.rs`.
//! - [`Groups::task`] says how a command is doing. Show that beside the
//!   control that started it, or let [`Groups::show_task`] do it.
//!   [`Groups::retry`] sends a failed one again.
//! - The new roster is the only success signal. Nothing here is optimistic.
//!
//! # Go somewhere
//!
//! - [`Groups::place`] says what the groups screen shows, see [`Place`] and
//!   [`Pane`]. Home and the other screens leave it alone.
//! - [`Groups::open_group`], [`Groups::open_channel`],
//!   [`Groups::open_direct`], [`Groups::open_call`], [`Groups::open_add`] and
//!   [`Groups::open_group_settings`] move it. From another screen, follow
//!   them with `state.go(Screen::Groups)`.
//! - When the server takes a place away, one line explains it once.
//!   [`Groups::banners`] shows it on Home and the group pages, until it is
//!   dismissed or the user moves on.
//! - What concerns more than groups, such as joining a call, is an
//!   [`Intent`]. `App::logic` takes those and asks `state::decide`.
//!
//! # Draw
//!
//! - [`Groups::page`] draws the place and [`Groups::sidebar`] the column
//!   beside it. [`Groups::account_section`] and [`Groups::audio_settings`]
//!   are sections of the app's settings.
//! - [`Groups::layers`] draws what lies over any screen: the windows of
//!   screens you watch, the share picker and questions. Every screen calls it.
//!
//! # Conversations and drafts
//!
//! The open conversation follows the place. The ones left behind keep their
//! draft, reply, open edit, chosen file and page, per group and channel,
//! in memory only. See `channel_chat::Chats`. [`Groups::has_draft`] marks
//! them in a list.
//!
//! # The call
//!
//! [`Groups::call`] is all that drawing needs to know, see [`CallModel`].
//! [`Groups::call_act`] mutes, deafens, leaves and so on, and
//! [`call_buttons`] draws the buttons for that. [`Groups::call_end`] says how
//! a call ended that the user did not leave. Joining goes through
//! `state.join_call`, which asks before a room or a shared screen ends, and
//! then the app calls [`Groups::join_call`]. The model comes from a real call
//! or from the demo, and looks the same.
//!
//! # Private things
//!
//! Typed codes, new invitation and recovery codes, and the lists of blocked
//! people and devices belong to the page that asked for them, and are gone
//! when it closes. See `group_private.rs`.
//!
//! # A new demo scene
//!
//! Debug builds draw every page without a server. Add the data to
//! `group_demo.rs` and a token to [`Groups::demo_scene`], then list the
//! token in the render script.
use crate::{
    gifs::Gifs,
    live::Live,
    names::Names,
    notice::Notice,
    pasted::Pasted,
    share_picker::Recent,
    state::{CallRole, UNREACHABLE},
    theme::Palette,
    ui::{Button, Size, Tone, banner, keep_focus, keyed, note, sheet_open, spinner},
};
use clarity_client::{
    presence::{
        FileClient, GroupSession, PresenceConfig, SessionEnd, group_creator_key, group_public_key,
    },
    voice::VoiceEnd,
};
use clarity_identity::{Audio, LinkedAccount, Settings, Store, UsedInvitation};
use clarity_protocol::{
    ChannelKind, GroupCommand, GroupError, GroupReply, GroupSnapshot, links::AppLink,
};
use std::{
    collections::BTreeMap,
    rc::Rc,
    time::{Duration, Instant},
};
use tokio::{runtime::Handle, sync::oneshot};

#[path = "group_account.rs"]
mod account;
#[cfg(all(test, windows))]
#[path = "group_alert_fixture.rs"]
pub(crate) mod alert_fixture;
#[path = "group_alerts.rs"]
mod alerts;
#[path = "channel_chat.rs"]
mod channel_chat;
#[path = "channel_notifications.rs"]
mod channel_notifications;
#[cfg(any(test, debug_assertions))]
#[path = "group_demo.rs"]
pub mod demo;
#[path = "group_devices.rs"]
mod devices;
#[path = "direct.rs"]
mod direct;
#[path = "group_voice.rs"]
mod group_voice;
#[path = "group_invitation.rs"]
mod invitation;
#[path = "group_linking.rs"]
mod linking;
#[path = "group_lists.rs"]
mod lists;
#[path = "group_members.rs"]
mod members;
#[path = "group_new_channel.rs"]
mod new_channel;
#[path = "group_pages.rs"]
mod pages;
#[path = "group_place.rs"]
mod place;
#[path = "group_private.rs"]
mod private;
#[path = "group_profile.rs"]
mod profile;
#[path = "group_question.rs"]
mod question;
#[path = "group_requests.rs"]
mod requests;
#[path = "screen_recorder.rs"]
mod screen_recorder;
#[path = "group_settings.rs"]
mod settings;
#[path = "group_sidebar.rs"]
mod sidebar;
#[cfg(test)]
#[path = "groups_test.rs"]
mod tests;
#[path = "voice_setup.rs"]
mod voice_setup;

#[cfg(test)]
pub(crate) use channel_chat::demo::SCENES as CHAT_SCENES;
#[cfg(test)]
pub use group_voice::Share;
pub use group_voice::{CallAct, CallModel, OnAir, call_buttons};
#[cfg(windows)]
pub use group_voice::{CallAction, CallStatus, Microphone};
pub use lists::{BOTH_AGREE, Conversation, DirectRow, LiveCall, Messaging, Tile};
pub use place::{Pane, Place, Section};
pub use private::AccountSection;
pub use requests::{Task, worth_retrying};

use account::Account;
use invitation::Invitation;
use linking::Linking;
use new_channel::NewChannel;
use private::{Page, Private};
use question::Question;
use requests::{Ask, Link, Requests, Settled, Trouble};
use screen_recorder::ScreenRecorder;

fn group_config(store: &Store) -> Option<PresenceConfig> {
    let identity = store.identity.as_ref()?;
    let (url, origin) = crate::presence::presence_endpoint(&store.settings.signaling_server)?;
    let signer = identity.clone();
    Some(PresenceConfig {
        url: url.trim_end_matches("/presence").to_owned() + "/groups",
        origin,
        public_key: identity.public_key().to_vec(),
        sign: std::sync::Arc::new(move |data| signer.sign(data)),
    })
}

type Reply = Result<GroupReply, GroupError>;

/// The worker behind a [`Link`].
enum Socket {
    Live(GroupSession),
    /// No server. Nothing is answered by itself, so the demo can show a
    /// command in progress for as long as it takes, and tests answer by hand.
    #[cfg_attr(not(debug_assertions), allow(dead_code))]
    Demo(Vec<(GroupCommand, oneshot::Sender<Reply>)>),
    /// The worker has ended.
    #[cfg(test)]
    Closed(Trouble),
}

impl Socket {
    fn connect(ctx: &egui::Context, with: &Wire) -> Option<Self> {
        let (rt, config) = (with.runtime?, group_config(with.store)?);
        let ctx = ctx.clone();
        Some(Self::Live(GroupSession::start(
            rt,
            config,
            with.primary,
            move || ctx.request_repaint(),
        )))
    }

    fn submit(
        &mut self,
        command: GroupCommand,
        reply: oneshot::Sender<Reply>,
    ) -> Result<(), GroupError> {
        match self {
            Self::Live(session) => session.submit(command, reply),
            Self::Demo(log) => {
                log.push((command, reply));
                Ok(())
            }
            #[cfg(test)]
            Self::Closed(_) => Err(GroupError::Unavailable),
        }
    }

    /// Why the worker ended, once it has. All it sent has arrived by then.
    fn ended(&self) -> Option<Trouble> {
        match self {
            Self::Live(session) => session.ended().map(|end| match end {
                SessionEnd::NotEnabled => Trouble::NotEnabled,
                SessionEnd::Closed(_) => Trouble::Unreachable,
            }),
            Self::Demo(_) => None,
            #[cfg(test)]
            Self::Closed(why) => Some(*why),
        }
    }

    /// A push newer than the last reply. While a request runs it is only
    /// previewed, so the reply still counts as the later one.
    fn roster(&mut self, running: bool) -> Option<Vec<GroupSnapshot>> {
        match self {
            Self::Live(session) if running => session.pending_roster(),
            Self::Live(session) => session.take_roster(),
            _ => None,
        }
    }

    fn may_create(&self) -> bool {
        match self {
            Self::Live(session) => session.show_create_group(),
            _ => true,
        }
    }

    /// Whether the server links devices with a code.
    fn links(&self) -> bool {
        match self {
            Self::Live(session) => session.links(),
            _ => true,
        }
    }
}

/// What a connection needs. Without a runtime nothing connects.
struct Wire<'a> {
    store: &'a Store,
    runtime: Option<&'a Handle>,
    primary: Option<[u8; 32]>,
}

impl Wire<'_> {
    /// Moves the files of this channel.
    fn files(&self, group: &str, channel: &str) -> Option<FileClient> {
        Some(FileClient {
            config: group_config(self.store)?,
            primary: self.primary,
            group_id: group.to_owned(),
            channel_id: channel.to_owned(),
        })
    }
}

/// Whether a request can be sent now.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Reach {
    Up,
    /// Waiting for the next try, refused, or offline on purpose.
    Down,
    /// The server address in Settings can't be used.
    Nowhere,
}

impl Link<Socket> {
    /// Connects if it is time to.
    fn reach(&mut self, ctx: &egui::Context, wire: &Wire, asked: bool, now: Instant) -> Reach {
        if self.wanted(asked, now) {
            match Socket::connect(ctx, wire) {
                Some(socket) => self.connect(socket),
                None if wire.runtime.is_some() => self.unusable(),
                None => {}
            }
        }
        match self {
            Self::Up { .. } => Reach::Up,
            Self::Unusable => Reach::Nowhere,
            _ => Reach::Down,
        }
    }
}

/// The window is minimized or in the tray.
fn out_of_view(ctx: &egui::Context) -> bool {
    ctx.input(|i| i.viewport().visible()) == Some(false)
}

/// What was drawn in that frame is still on screen. A minimized window runs no
/// frames, so the number alone cannot tell.
fn still_drawn(ctx: &egui::Context, drawn: Option<u64>) -> bool {
    !out_of_view(ctx) && drawn.is_some_and(|frame| frame + 1 >= ctx.cumulative_frame_nr())
}

/// How current the roster is. Derived from the connection, never stored.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Connection {
    /// The first list is on its way.
    Connecting,
    /// The roster is what goes on right now. A connection that broke a moment
    /// ago still counts, see [`Live`].
    Ready,
    /// Can't reach the server, or it is back and the list still on its way. It
    /// keeps trying by itself.
    Retrying,
    /// The server has no groups. It keeps looking, so they appear by
    /// themselves once whoever runs the server turns them on.
    NotEnabled,
    /// The server does not let this device in. Only the user tries again.
    Refused,
    /// The server address in Settings can't be used.
    BadAddress,
}

/// The last confirmed list of groups and direct messages, and whose it is.
/// Cheap to clone, so a page can hold it and still call everything else on
/// [`Groups`] while it draws.
#[derive(Clone, Default)]
pub struct Roster {
    groups: Rc<[GroupSnapshot]>,
    me: Rc<str>,
}

impl std::ops::Deref for Roster {
    type Target = [GroupSnapshot];

    fn deref(&self) -> &[GroupSnapshot] {
        &self.groups
    }
}

impl Roster {
    pub fn group(&self, id: &str) -> Option<&GroupSnapshot> {
        self.iter().find(|group| group.id == id)
    }

    /// They show themselves as online in a group you share.
    pub fn online(&self, code: &str) -> bool {
        self.iter()
            .flat_map(|group| &group.members)
            .any(|member| member.code == code && members::visible_online(member))
    }

    /// What to call people, on every screen.
    pub fn names<'a>(&'a self, store: &'a Store) -> Names<'a> {
        let you = store.identity.as_ref().map_or("", |i| i.display_name());
        Names::new(&store.contacts, self).with_you(&self.me, you)
    }
}

/// What is on screen. A page that closes gives up what it holds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Shown {
    Groups,
    /// An account section of the app's settings.
    Account(AccountSection),
    /// The microphone and speaker settings.
    Audio,
    Elsewhere,
}

/// How the last call ended, when it was not the user who left.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CallEnd {
    pub reason: EndReason,
    /// The group and channel, while the call can be joined again.
    pub again: Option<(String, String)>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EndReason {
    /// The server or the network ended it, or it never started.
    Call(VoiceEnd),
    /// What plays and sends the sound of the call failed. A device that goes away
    /// doesn't lead here, see [`Speakers`] and [`Phase::MicFailed`].
    NoAudio,
}

impl EndReason {
    /// What happened, and what to do about it.
    pub fn explain(self) -> (&'static str, &'static str) {
        match self {
            Self::Call(VoiceEnd::Full) => ("This call is full", "Try again when someone leaves."),
            Self::Call(VoiceEnd::OtherDevice) => (
                "You're in a call on another device",
                "Leave it there first, then join here.",
            ),
            Self::Call(VoiceEnd::TooManyTries) => {
                ("Too many tries", "Wait a moment, then try again.")
            }
            Self::Call(VoiceEnd::Unavailable) => (
                "Calls aren't working right now",
                "Try again in a moment. If this keeps happening, ask whoever runs the server to \
                 check it.",
            ),
            Self::Call(VoiceEnd::ForwardingRequired) => (
                "This server needs forwarding",
                "Update the server for peer-to-peer calls or turn on Always relay through my server in Settings.",
            ),
            Self::Call(VoiceEnd::Refused) => (
                "You can't join this call",
                "Check with the group's owner whether you still have access.",
            ),
            Self::Call(VoiceEnd::NotConnected) => (
                "Couldn't connect to the call",
                "Your network may be blocking calls. Check your connection, then try again.",
            ),
            Self::Call(VoiceEnd::Lost) => (
                "The call was lost",
                "Check your connection, then join again.",
            ),
            Self::Call(VoiceEnd::Removed) => (
                "The call ended",
                "The channel is gone, or you no longer have access to it.",
            ),
            Self::NoAudio => (
                "The sound of the call stopped working",
                "Join again. If this keeps happening, try another microphone or other speakers.",
            ),
        }
    }

    /// There was a call. The others say why there is none.
    fn after_a_call(self) -> bool {
        matches!(
            self,
            Self::Call(VoiceEnd::Lost | VoiceEnd::Removed) | Self::NoAudio
        )
    }

    /// The button that joins once more. Nobody rejoins a call that never was.
    pub fn retry(self) -> &'static str {
        match self.after_a_call() {
            true => "Join again",
            false => "Try again",
        }
    }

    /// For a narrow place that leads to the explanation.
    pub fn brief(self) -> &'static str {
        match self.after_a_call() {
            true => "The call ended",
            false => "Couldn't join",
        }
    }
}

/// What the app tells the groups every frame.
pub struct Drive<'a> {
    pub store: &'a Store,
    /// None keeps everything offline, as the demo does.
    pub runtime: Option<&'a Handle>,
    pub shown: Shown,
    /// No dialog is open, so push to talk may act.
    pub keys: bool,
}

/// Something a page asks of the app, because it concerns more than groups.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Intent {
    /// Join this voice channel, or show it when already there.
    JoinCall { group: String, channel: String },
    /// The button of a link in a message, to a room or into a group.
    GoTo(String),
    /// Go where something leads that was pasted here and is no invitation.
    Follow(Pasted),
    /// Copy the link that was just made, as its button said.
    Copy(AppLink),
    /// Remember where an invitation led.
    UsedInvitation(UsedInvitation),
    /// Go by the name of the account that this device now uses, unless it has
    /// a name.
    TakeName(String),
    /// Show Settings > Linked devices.
    LinkedDevices,
    /// Ask for a link or a code.
    EnterCode,
    /// Show the microphone and speaker settings.
    AudioSettings,
    /// Use and remember these devices and this way to talk.
    UseAudio(Audio),
    /// Add this friend code to the contacts.
    AddFriend(String),
    /// Remember this about emoji on this device.
    Emoji(channel_chat::Keep),
    /// Mute a whole group locally while keeping each channel's server choice.
    MuteGroup { group: String, muted: bool },
    /// Say this outside the window.
    Tell(Notice),
    /// Show the groups. The right place in them is open already.
    Show,
    /// The call no longer sees this screen, although nobody stopped it. Tell
    /// whoever isn't looking.
    ShareOver(Notice),
    #[cfg(windows)]
    CallSound(uuid::Uuid, crate::notification_sound::CallEvent),
}

/// Names being typed. They hold nothing secret, so they survive navigation
/// until the server accepts the command that used them.
#[derive(Default)]
struct Forms {
    /// A group to create.
    group: String,
    /// Whoever joins or creates a group stays hidden from its members. The
    /// page asks, and starts with no.
    hidden: bool,
    /// In each group's settings. A field that is not open has no entry.
    names: BTreeMap<(String, Field), String>,
    /// The open name that the keyboard was in when it was drawn last, in its
    /// field or on a button beside it.
    typing: Option<Field>,
    focus: Focus,
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Field {
    /// The link or code of an invitation. `Private` keeps what is typed there.
    Invitation,
    /// The recovery code. `Private` keeps it too, the new one as well.
    Recovery,
    Group,
    NewChannel {
        voice: bool,
    },
    Channel(String),
}

/// Where the keyboard goes next.
///
/// ```text
/// any   --a field opens-->                             Into
/// any   --the server refuses the recovery code-->      Into
/// any   --a name the keyboard was in closes-->         Back
/// any   --the keyboard puts a new recovery code away-->  Back
/// any   --the user recovers an account-->              Back
/// Into  --the field is drawn and takes the cursor-->   Stay
/// Back  --the button is drawn and takes the focus-->   Stay
/// any   --the user goes to another page-->             Stay
/// ```
///
/// A name closes when the server took it, or when the user cancels. When
/// nothing here says where the keyboard goes and its control is gone, the
/// title of the page has it, see `starts_here`. No terminal state.
#[derive(Debug, Default, PartialEq, Eq)]
enum Focus {
    #[default]
    Stay,
    Into(Field),
    /// To the button that opens this field, or makes the code.
    Back(Field),
}

impl Focus {
    /// True once, when this is where it goes.
    fn take(&mut self, to: Self) -> bool {
        let here = *self == to;
        if here {
            *self = Self::Stay;
        }
        here
    }
}

impl Forms {
    /// The user is on another page now. Nothing there waits for the keyboard.
    fn arrived(&mut self) {
        self.typing = None;
        self.focus = Focus::Stay;
    }

    /// True once, for the field that just opened.
    fn opened(&mut self, field: &Field) -> bool {
        self.focus.take(Focus::Into(field.clone()))
    }

    /// True once, for the button of the field that just closed.
    fn returned(&mut self, field: &Field) -> bool {
        self.focus.take(Focus::Back(field.clone()))
    }

    /// Notes whether the keyboard is in this open name.
    fn drawn(&mut self, field: &Field, focused: bool) {
        if focused {
            self.typing = Some(field.clone());
        } else {
            self.typing.take_if(|typing| typing == field);
        }
    }

    /// What was typed is gone, and the keyboard goes back if it was in there.
    /// The field for a new channel is only emptied. It keeps the cursor.
    fn close(&mut self, key: &(String, Field)) {
        self.names.remove(key);
        if let Some(field) = self.typing.take_if(|typing| *typing == key.1) {
            self.focus = Focus::Back(field);
        }
    }

    /// Closes one name that is being changed in this section, first the one
    /// that the keyboard is in. False when none is.
    fn escape(&mut self, group: &str, section: Section) -> bool {
        let here = |(of, field): &&(String, Field)| {
            of == group
                && match field {
                    Field::Group => section == Section::Overview,
                    Field::Channel(_) => section == Section::Channels,
                    Field::Invitation | Field::Recovery | Field::NewChannel { .. } => false,
                }
        };
        let open = || self.names.keys().filter(here);
        let first = open().find(|(_, field)| self.typing.as_ref() == Some(field));
        let Some(key) = first.or_else(|| open().next()).cloned() else {
            return false;
        };
        self.close(&key);
        true
    }

    fn used(&mut self, command: &GroupCommand) {
        let (group, field, name) = match command {
            GroupCommand::Create { name } => {
                if self.group.trim() == name {
                    self.group.clear();
                }
                return;
            }
            GroupCommand::Rename { group_id, name } => (group_id, Field::Group, name),
            GroupCommand::CreateChannel {
                group_id,
                name,
                kind,
            } => {
                let voice = *kind == ChannelKind::Voice;
                (group_id, Field::NewChannel { voice }, name)
            }
            GroupCommand::RenameChannel {
                group_id,
                channel_id,
                name,
            } => (group_id, Field::Channel(channel_id.clone()), name),
            _ => return,
        };
        let key = (group.clone(), field);
        // Text typed since is a new entry.
        if self.names.get(&key).is_some_and(|text| text.trim() == name) {
            self.close(&key);
        }
    }

    /// Drops the fields of what no longer exists.
    fn reconcile(&mut self, groups: &[GroupSnapshot]) {
        self.names.retain(|(group, field), _| {
            groups.iter().any(|g| {
                g.id == *group
                    && match field {
                        Field::Channel(id) => g.channels.iter().any(|c| c.id == *id),
                        _ => true,
                    }
            })
        });
    }
}

/// Panels beside a page, shown or hidden by the user. None follows the width
/// of the window. Remembered while the app runs.
#[derive(Default)]
struct Panels {
    members: Option<bool>,
    call: Option<CallSide>,
}

/// What stands beside the call. One at a time, because screens need the room.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum CallSide {
    Nothing,
    Chat,
    Members,
}

/// See the top of this file.
#[derive(Default)]
pub struct Groups {
    /// The server and device everything here belongs to.
    owner: Option<(String, [u8; 32])>,
    account: Account,
    me: Rc<str>,
    link: Link<Socket>,
    requests: Requests,
    /// None until the server has answered once.
    roster: Option<Rc<[GroupSnapshot]>>,
    live: Live,
    /// What the server allows, as of its last answer.
    may_create: bool,
    links: bool,
    places: place::Places,
    /// Some while the place is an invitation.
    invitation: Option<Invitation>,
    linking: Linking,
    private: Private,
    question: Question,
    new_channel: NewChannel,
    forms: Forms,
    chats: channel_chat::Chats,
    gifs: Gifs,
    playing: channel_chat::Playing,
    recorder: ScreenRecorder,
    pictures: channel_chat::Pictures,
    /// The picture that somebody looks at.
    viewer: Option<channel_chat::Viewer>,
    voice: group_voice::Panel,
    voice_line: clarity_client::voice::VoiceLine,
    /// The group and channel of the last call, to offer it again.
    called: Option<(String, String)>,
    setup: voice_setup::Setup,
    profile: profile::Publisher,
    alerts: alerts::Monitor,
    panels: Panels,
    /// The groups screen was showing in the last frame.
    in_view: bool,
    /// From the settings.
    at_hand: channel_chat::AtHand,
    intents: Vec<Intent>,
}

/// Everything the app calls every frame, and what happens in it.
impl Groups {
    /// Connects, applies what arrived, sends what waits, and keeps the
    /// conversation and the call going.
    pub fn drive(&mut self, ctx: &egui::Context, with: Drive) {
        let now = Instant::now();
        if !self.bind(with.store) {
            return;
        }
        self.at_hand = channel_chat::AtHand::of(&with.store.settings);
        self.drive_linking(ctx, &with);
        self.private.show(self.private_page(with.shown));
        if with.shown != Shown::Audio {
            self.setup.stop_tests();
        }
        let in_view = with.shown == Shown::Groups;
        if !std::mem::replace(&mut self.in_view, in_view) && in_view {
            // Such as back from a room.
            self.take_cursor();
        } else if !in_view {
            self.new_channel = NewChannel::Closed;
        }
        self.receive(now);
        self.drive_invitation(ctx, &with);
        self.ask_for_missing();
        self.look_for_device(ctx, now);
        let wire = Wire {
            store: with.store,
            runtime: with.runtime,
            primary: self.account.primary(),
        };
        self.send(ctx, &wire, now);
        if let Some(left) = self.follow_connection(now) {
            ctx.request_repaint_after(left);
        }
        self.drive_recorder(ctx, &with);
        self.chats.drive(ctx, &wire, &mut self.playing, now);
        self.drive_pictures(ctx, &wire, now);
        self.drive_gifs(ctx, with.runtime, with.store.settings.play_gifs);
        self.setup.drive(ctx, with.runtime);
        self.voice.use_audio(&with.store.settings.audio);
        self.drive_call(ctx, with.keys);
        if let Some(rt) = with.runtime {
            self.profile.drive(ctx, with.store, rt, wire.primary);
        }
        // A request in flight wakes the app by itself, and a lost
        // connection has nothing to do before its next try.
        let wake = match self.link.is_up() {
            true => self.requests.wake(),
            false => self.link.wake(),
        };
        if let Some(wake) = wake {
            ctx.request_repaint_after(wake.saturating_duration_since(now));
        }
    }

    /// Pictures end with their messages, and wait while their conversation is out of view.
    fn drive_pictures(&mut self, ctx: &egui::Context, wire: &Wire, now: Instant) {
        self.pictures.keep(|own| self.chats.vouches(own));
        self.viewer
            .take_if(|viewer| !self.chats.vouches(viewer.shared()));
        if !self.chats.in_view(ctx) {
            self.pictures.on_screen(&[]);
            // Another page took the window. A hidden window still has its picture later.
            if !out_of_view(ctx) {
                self.viewer = None;
            }
        }
        // One place of the two that an account has stays free for the files of people.
        let free = self.link.is_up() && self.chats.moving() < 2;
        self.pictures.drive(ctx, wire.runtime, (free, now), |at| {
            wire.files(&at.group, &at.channel)
        });
        if let Some(viewer) = &mut self.viewer {
            let at = viewer.shared().at.clone();
            viewer.drive(ctx, wire.runtime, || wire.files(&at.group, &at.channel));
        }
    }

    /// Looks for new activity. True when the user should be told. The
    /// conversation they are reading never counts.
    pub fn check_alerts(&mut self, ctx: &egui::Context, store: &Store, rt: &Handle) -> bool {
        let reading = crate::notice::in_front(ctx)
            .then(|| self.chats.reading(ctx.cumulative_frame_nr()))
            .flatten();
        let primary = self.account.primary();
        let settings = &store.settings;
        self.alerts.poll(ctx, store, rt, primary, |group, channel| {
            reading != Some((group, channel))
                && !settings.notification_rules.muted(
                    &settings.signaling_server,
                    &self.me,
                    group,
                    None,
                )
        })
    }

    /// The server answered on another connection, so waiting any longer to
    /// try this one again makes no sense.
    pub fn server_is_back(&mut self) {
        self.link.hurry(Instant::now());
    }

    /// The window goes away, so a recorder must not hear any more, and nothing is left that could
    /// pause a voice message.
    pub fn out_of_sight(&mut self) {
        self.chats.stop_voice();
        self.playing.pause();
    }

    /// What the pages asked of the app since the last call.
    pub fn take_intents(&mut self) -> Vec<Intent> {
        std::mem::take(&mut self.intents)
    }

    /// Starts over for a new server or identity. False without an identity.
    fn bind(&mut self, store: &Store) -> bool {
        let server = &store.settings.signaling_server;
        let key = store.identity.as_ref().map(|i| i.public_key());
        let same = match (&self.owner, key) {
            (Some((owner, device)), Some(key)) => owner == server && *device == key,
            (None, None) => true,
            _ => false,
        };
        if !same {
            self.owner = key.map(|key| (server.clone(), key));
            self.retire(self.remembered(&store.settings).unwrap_or_default());
        }
        if !self.loaded()
            && let Some(choices) = store.settings.group_preferences.get(&*self.me)
        {
            self.voice_line.volumes.restore(&choices.volumes);
            if self.places.choices().is_empty()
                && let Some(channels) = choices.channels.get(server)
            {
                self.places.restore(channels);
            }
        }
        key.is_some()
    }

    /// Only a confirmed roster may update the choices in the local profile.
    pub fn remember_preferences(&self, settings: &mut Settings) -> bool {
        let Some((server, _)) = &self.owner else {
            return false;
        };
        if !self.loaded() {
            return false;
        }
        let channels = self.places.choices();
        let saved = settings.group_preferences.get(&*self.me);
        let volumes = self.voice_line.volumes.changes(saved.map(|p| &p.volumes));
        let same_channels = saved
            .and_then(|p| p.channels.get(server))
            .map_or(channels.is_empty(), |saved| saved == channels);
        if same_channels && volumes.is_none() {
            return false;
        }
        let prefs = settings
            .group_preferences
            .entry(self.me.to_string())
            .or_default();
        if !same_channels {
            prefs.channels.insert(server.clone(), channels.clone());
        }
        if let Some(volumes) = volumes {
            prefs.volumes = volumes;
        }
        true
    }

    /// The account of another device that this one used here when the app last
    /// ran.
    fn remembered(&self, settings: &Settings) -> Option<Account> {
        let (server, device) = self.owner.as_ref()?;
        let saved = settings.linked_account.as_ref()?;
        let ours = saved.server == *server && group_public_key(&saved.device) == Some(*device);
        let key = group_public_key(&saved.account).filter(|account| ours && account != device);
        Some(Account::Linked(key?).looked_after(saved.recovered))
    }

    fn code(&self) -> Rc<str> {
        self.account
            .primary()
            .or(self.owner.as_ref().map(|(_, device)| *device))
            .map_or_else(String::new, |key| clarity_protocol::code::encode(&key))
            .into()
    }

    /// Ends the connection, the call, every conversation and its draft.
    /// Audio devices belong to the computer, not the account.
    fn retire(&mut self, account: Account) {
        *self = Self {
            owner: self.owner.take(),
            account,
            voice_line: std::mem::take(&mut self.voice_line),
            setup: std::mem::take(&mut self.setup),
            panels: std::mem::take(&mut self.panels),
            ..Self::default()
        };
        self.me = self.code();
        // The subscriber teardown barrier spans accounts. Their personal mixes don't.
        self.voice_line.volumes = Default::default();
    }

    fn private_page(&self, shown: Shown) -> Page {
        match (shown, self.places.get()) {
            (Shown::Account(section), _) => Page::Account(section),
            (Shown::Groups, Some(Place::Add)) => Page::Add,
            (
                Shown::Groups,
                Some(Place::Group {
                    group,
                    pane:
                        Pane::Settings {
                            section: Section::Invitations,
                            ..
                        },
                }),
            ) => Page::Invitations(group.clone()),
            _ => Page::Other,
        }
    }

    /// Applies revocations and a lost connection before anything draws.
    fn receive(&mut self, now: Instant) {
        // Read this first. Everything an ended worker sent is already here.
        let ended = self.link.socket().and_then(|s| s.ended());
        if let Some(settled) = self.requests.poll(now) {
            self.settle(settled, now);
        }
        let running = self.requests.running();
        if let Some(groups) = self.link.socket().and_then(|s| s.roster(running)) {
            let own = self.requests.sent().cloned();
            self.confirm(groups, own.as_ref(), now);
        }
        if let Some(why) = ended {
            self.disconnected(why, now);
        }
    }

    fn disconnected(&mut self, why: Trouble, now: Instant) {
        self.link.closed(why, now);
        self.requests.lost(now);
        self.private.dismiss();
    }

    /// Forgets who is here when nobody has told for a moment. After that only a
    /// list tells, see [`Self::confirm`]. Returns how long it still takes.
    fn follow_connection(&mut self, now: Instant) -> Option<Duration> {
        let known = self.live.known();
        let told = known && self.link.trouble().is_none();
        let left = self.live.follow(told, now);
        if known
            && !self.live.known()
            && let Some(roster) = &self.roster
        {
            let mut groups = roster.to_vec();
            for member in groups.iter_mut().flat_map(|group| &mut group.members) {
                (member.online, member.voice_channel_id) = (false, None);
            }
            self.roster = Some(groups.into());
        }
        left
    }

    fn ask_for_missing(&mut self) {
        let error = self.task(|c| *c == GroupCommand::IssueDeviceLink).error();
        if let (Some(error), Some(sheet)) = (error, self.private.link_sheet()) {
            // It says so itself, until the user asks for another code.
            sheet.refused(error);
            self.requests.forget();
        }
        let member = direct::has_membership(&self.roster(), &self.me);
        let linked = matches!(self.account, Account::Linked(_));
        let missing = self.private.missing(member, linked);
        if let Some(ask) = missing.map(|command| self.ask(command, false))
            && self.requests.untried(&ask)
        {
            self.requests.ask(ask);
        }
    }

    /// A command of the page that is open now.
    fn ask(&self, command: GroupCommand, quiet: bool) -> Ask {
        Ask {
            command,
            ticket: self.private.ticket(),
            quiet,
        }
    }

    /// While a device can come in with a code, the list tells whether one did.
    fn look_for_device(&mut self, ctx: &egui::Context, now: Instant) {
        if !self.link.is_up() || out_of_view(ctx) {
            return;
        }
        let Some((due, next)) = self.private.link_sheet().and_then(|sheet| sheet.look(now)) else {
            return;
        };
        if due {
            self.requests.ask(self.ask(GroupCommand::ListDevices, true));
        }
        ctx.request_repaint_after(next);
    }

    fn send(&mut self, ctx: &egui::Context, wire: &Wire, now: Instant) {
        if !self.requests.ready(now) {
            return;
        }
        match self.link.reach(ctx, wire, self.requests.asked(), now) {
            Reach::Up => self.submit(now),
            Reach::Down => {}
            Reach::Nowhere => self.requests.unreachable(),
        }
    }

    fn submit(&mut self, now: Instant) {
        let Some(socket) = self.link.socket() else {
            return;
        };
        let (tx, rx) = oneshot::channel();
        let Some(command) = self.requests.start(now, rx) else {
            return;
        };
        if socket.submit(command, tx).is_err() {
            let why = socket.ended().unwrap_or(Trouble::Unreachable);
            self.disconnected(why, now);
        }
    }

    fn settle(&mut self, settled: Settled, now: Instant) {
        let (ask, reply) = match settled {
            Settled::Timed(reply) => (None, reply),
            Settled::Asked(ask, reply) => (Some(ask), reply),
        };
        // Any answer proves the connection, even a no.
        if !matches!(reply, Err(GroupError::Unavailable)) {
            if self.link.trouble().is_some() {
                // Messages have a connection of their own to the same server.
                self.chats.link.hurry(now);
            }
            self.link.answered();
        }
        if let (Some(ask), Err(error)) = (&ask, &reply) {
            self.not_joined(&ask.command, *error, now);
        }
        match (ask, reply) {
            (ask, Ok(reply)) => self.accept(ask, reply, now),
            // Only a refused list means lost access. The server can refuse
            // one command, and it closes the socket of a revoked device.
            (ask, Err(GroupError::Forbidden))
                if ask.as_ref().is_none_or(|a| a.command == GroupCommand::List) =>
            {
                self.refused();
            }
            // An answer, and nothing went wrong.
            (Some(ask), Err(GroupError::Forbidden)) if ask.command == GroupCommand::ListDevices => {
                self.account = self.account.looked_after(false);
                self.requests.forget();
                self.private.denied(ask.ticket);
            }
            // `requests` keeps it for the page that asked.
            (_, Err(_)) => {}
        }
    }

    fn accept(&mut self, ask: Option<Ask>, reply: GroupReply, now: Instant) {
        let command = ask.as_ref().map(|ask| &ask.command);
        if let Some(command) = command {
            self.forms.used(command);
            self.private.used(command);
        }
        if let Some(socket) = self.link.socket() {
            self.may_create = self.account == Account::Own && socket.may_create();
            self.links = socket.links();
        }
        match reply {
            GroupReply::Snapshot { groups } => {
                self.confirm(groups, command, now);
                if command == Some(&GroupCommand::List) {
                    self.private.dismiss();
                    self.chats.refresh_latest(now);
                }
            }
            GroupReply::InviteCreated { ref groups, .. } => {
                self.confirm(groups.clone(), command, now);
                self.keep(ask, reply);
                // Not once its page closed. Nobody expects it any more then.
                if let Some(link) = self.new_invitation() {
                    self.intents.push(Intent::Copy(link));
                }
            }
            GroupReply::Recovered { public_key } => match group_public_key(&public_key) {
                Some(key) => {
                    self.retire(Account::Recovered(key));
                    // The code is used up, so the page offers the next one.
                    self.forms.focus = Focus::Back(Field::Recovery);
                }
                None => self.requests.reject(ask, GroupError::Invalid),
            },
            GroupReply::Blocks { .. } => {
                // This answer has no roster, and hiding someone changes it.
                self.requests.read_soon(now);
                if let Some(GroupCommand::Block { code }) = command {
                    let roster = self.roster();
                    self.places.forget_direct(&roster, code);
                }
                self.keep(ask, reply);
            }
            GroupReply::Devices { .. } => {
                self.account = self.account.looked_after(true);
                self.keep(ask, reply);
            }
            GroupReply::RecoveryIssued { .. } => self.keep(ask, reply),
            GroupReply::DeviceLinkIssued { id, code, .. } => {
                let ticket = ask.map(|ask| ask.ticket);
                if let Some(origin) = self.origin()
                    && ticket == Some(self.private.ticket())
                    && let Some(sheet) = self.private.link_sheet()
                {
                    sheet.issued(id, code, origin, now);
                }
            }
            // Conversations and calls ask for these on their own connection, and
            // so does a device that uses the code of another one.
            GroupReply::Messages { .. }
            | GroupReply::VoiceJoined { .. }
            | GroupReply::VoiceRefreshed { .. }
            | GroupReply::DeviceLinked { .. } => {}
        }
    }

    /// The address of the server, as it stands in links.
    fn origin(&self) -> Option<String> {
        let (server, _) = self.owner.as_ref()?;
        crate::settings::server_address(server)
    }

    fn keep(&mut self, ask: Option<Ask>, reply: GroupReply) {
        if let Some(ask) = ask {
            self.private.accept(ask.ticket, reply);
        }
    }

    /// A roster from the server. Whatever lost access ends here, whether or
    /// not it is on screen. `own` is the user's command behind it, if any.
    fn confirm(&mut self, groups: Vec<GroupSnapshot>, own: Option<&GroupCommand>, now: Instant) {
        let created = matches!(own, Some(GroupCommand::Create { .. }));
        let code = self.code_in_use(own);
        let from = match created {
            true => Place::Add,
            false => Place::Invitation,
        };
        let asking = self.places.get() == Some(&from);
        // A place chosen before the first list, such as from an alert.
        let waiting = !self.loaded();
        let old = self.roster();
        let new: Rc<[GroupSnapshot]> = groups.into();
        self.roster = Some(new.clone());
        self.live.follow(true, now);
        self.profile.observe(&new, now);
        self.forms.reconcile(&new);
        self.private.reconcile(&new);
        let over = self.voice.reconcile(&new);
        self.intents.extend(over.map(Intent::ShareOver));
        self.places.reconcile(&old, &new, &self.me, own);
        let made = self.new_channel.reconcile(&old, &new, &self.me, own);
        self.chats.roster_changed(&old, &new, now);
        self.playing.reconcile(&old, &new);
        // Whoever waits at a message request comes to its conversation, too.
        match waiting || self.at_request(&old) {
            true => self.enter(&new),
            false => self.follow(),
        }
        if let Some(channel) = made {
            self.arrive(channel);
        }
        // An invitation says which group is behind it, unless the server is old.
        let offer = self.invitation.as_ref().and_then(|i| i.offer());
        let behind = offer.filter(|_| !created).map(|offer| offer.id.clone());
        let fresh = |g: &&GroupSnapshot| {
            g.direct.is_none()
                && !old.iter().any(|o| o.id == g.id)
                && behind.as_ref().is_none_or(|id| *id == g.id)
        };
        if (created || code.is_some())
            && !waiting
            && let Some(group) = new.iter().find(fresh)
        {
            if let Some(code) = code {
                self.led_into(&code, group);
            }
            if asking {
                self.open_group(&group.id);
            }
            if !self.forms.hidden {
                self.show_me(group, true);
            }
        }
    }

    /// The server does not let this device in any more. Nothing it showed
    /// may stay, and nothing that waits can succeed.
    fn refused(&mut self) {
        self.link.refuse();
        self.requests.refused();
        self.roster = None;
        self.live = Live::Unknown;
        self.private.dismiss();
        self.private.close_sheet();
        self.question = Question::None;
        self.new_channel = NewChannel::Closed;
        self.voice.leave();
        self.called = None;
        self.places = Default::default();
        self.chats = Default::default();
        self.playing = Default::default();
    }

    /// The conversation follows the place. Settings and the Add page have
    /// none, and leave the last one alone.
    fn follow(&mut self) {
        let roster = self.roster();
        let find = |id: &str| roster.iter().find(|g| g.id == id);
        let (group, channel) = match self.places.get() {
            Some(Place::Group {
                group,
                pane: Pane::Conversation(channel),
            }) => (group.clone(), channel.clone()),
            // Beside the call is the group's own conversation.
            Some(Place::Group {
                group,
                pane: Pane::Voice(id),
            }) if self.voice.place() == Some((group, id)) => {
                match find(group).and_then(|g| self.places.chat(g)) {
                    Some(channel) => (group.clone(), channel.id.clone()),
                    _ => return,
                }
            }
            Some(Place::Direct { group }) => match find(group).and_then(direct::channel) {
                Some(channel) => (group.clone(), channel.id.clone()),
                None => return,
            },
            _ => return,
        };
        self.chats
            .open(&group, &channel, channel_chat::Access::Writable);
    }
}

/// Reading.
impl Groups {
    /// The last confirmed list. Empty before the first one.
    pub fn roster(&self) -> Roster {
        Roster {
            groups: self.roster.clone().unwrap_or_default(),
            me: self.me.clone(),
        }
    }

    /// The server has answered since the last start over.
    pub fn loaded(&self) -> bool {
        self.roster.is_some()
    }

    pub fn connection(&self) -> Connection {
        match (&self.link, self.link.trouble()) {
            (Link::Unusable, _) => Connection::BadAddress,
            (_, Some(Trouble::Refused)) => Connection::Refused,
            (_, Some(Trouble::NotEnabled)) => Connection::NotEnabled,
            _ if self.live.known() => Connection::Ready,
            (_, Some(Trouble::Unreachable)) => Connection::Retrying,
            _ if self.loaded() => Connection::Retrying,
            _ => Connection::Connecting,
        }
    }

    /// The account to go on with after a restart. None is this device's own,
    /// also once the server doesn't let it into the other one any more.
    pub fn linked_account(&self) -> Option<LinkedAccount> {
        let (server, device) = self.owner.as_ref()?;
        let account = self.account.primary()?;
        (self.connection() != Connection::Refused).then(|| LinkedAccount {
            server: server.clone(),
            device: group_creator_key(*device),
            account: group_creator_key(account),
            recovered: matches!(self.account, Account::Recovered(_)),
        })
    }

    /// Why new messages may not raise a notification on this device although
    /// notifications are on.
    pub fn alert_trouble(&self) -> Option<&'static str> {
        // Without groups there is nothing to notify about.
        let groups = self.connection() != Connection::NotEnabled;
        groups.then(|| self.alerts.trouble()).flatten()
    }
}

/// Commands.
impl Groups {
    /// Sends a command, after the ones already chosen. One that gives up the
    /// place of the call leaves the call first. Otherwise the server would end
    /// it, and that looks like a failure.
    pub fn issue(&mut self, command: GroupCommand) {
        if self.ends_call(&command) {
            self.voice.leave();
        }
        self.requests.ask(self.ask(command, false));
    }

    /// Reads everything again now, connecting at once if need be.
    pub fn refresh(&mut self) {
        self.issue(GroupCommand::List);
    }

    /// How the last command `same` recognizes is doing.
    pub fn task(&self, same: impl Fn(&GroupCommand) -> bool) -> Task {
        self.requests.task(same)
    }

    /// Sends the failed command again, for the page that is open now.
    pub fn retry(&mut self) {
        if let Some(command) = self.requests.retry() {
            self.issue(command);
        }
    }

    /// Clears a failure the user has read.
    pub fn dismiss_failure(&mut self) {
        self.requests.forget();
    }

    /// Shows how a command is doing beside the control that started it:
    /// a spinner while it runs, and why it failed, with a retry when the
    /// server never decided.
    pub fn show_task(
        &mut self,
        ui: &mut egui::Ui,
        pal: &Palette,
        same: impl Fn(&GroupCommand) -> bool,
    ) {
        match self.task(same) {
            Task::Idle => {}
            Task::Running => spinner(ui, pal, 16.0),
            Task::Failed(error) => {
                ui.horizontal_wrapped(|ui| {
                    ui.vertical(|ui| {
                        // Level with the buttons, which are taller.
                        ui.add_space(6.0);
                        note(ui, pal, Tone::Error, explanation(error));
                    });
                    let button = |label| Button::ghost(label).size(Size::Compact);
                    if worth_retrying(error) && button("Try again").show(ui, pal).clicked() {
                        self.retry();
                    }
                    if button("Dismiss").show(ui, pal).clicked() {
                        self.dismiss_failure();
                    }
                });
            }
        }
    }

    /// Switches to a linked account, or back to this device's own with None.
    /// Ends the call and drops every draft.
    pub fn use_account(&mut self, primary: Option<[u8; 32]>) {
        self.retire(primary.map_or(Account::Own, Account::Linked));
    }
}

/// Places.
impl Groups {
    /// What the groups screen shows. None means Home.
    pub fn place(&self) -> Option<&Place> {
        self.places.get()
    }

    /// The conversations opened last, the latest first. The current one is
    /// among them.
    pub fn recent(&self) -> &[Place] {
        self.places.recent()
    }

    /// The group whose pages are open.
    pub fn open_group_id(&self) -> Option<&str> {
        match self.places.get() {
            Some(Place::Group { group, .. }) => Some(group),
            _ => None,
        }
    }

    /// Join or create a group. An invitation can be pasted at once.
    pub fn open_add(&mut self) {
        self.arrive(Place::Add);
        self.forms.focus = Focus::Into(Field::Invitation);
    }

    /// A group, on its last selected channel if still available.
    pub fn open_group(&mut self, id: &str) {
        let roster = self.roster();
        let pane = roster
            .iter()
            .find(|g| g.id == id)
            .map_or(Pane::Empty, |g| self.places.landing(g));
        self.arrive(Place::Group {
            group: id.to_owned(),
            pane,
        });
    }

    /// A text channel, or the conversation of a direct message.
    pub fn open_channel(&mut self, group: &str, channel: &str) {
        self.arrive(Place::Group {
            group: group.to_owned(),
            pane: Pane::Conversation(channel.to_owned()),
        });
    }

    /// A direct message: the request, the conversation, or its saved archive.
    pub fn open_direct(&mut self, id: &str) {
        self.arrive(Place::Direct {
            group: id.to_owned(),
        });
    }

    pub fn open_group_settings(&mut self, id: &str, section: Section) {
        // What failed on another page was read there.
        self.dismiss_failure();
        self.forms.arrived();
        let roster = self.roster();
        if let Some(group) = roster.iter().find(|g| g.id == id) {
            self.new_channel = NewChannel::Closed;
            self.places.open_settings(group, section);
            self.places.reconcile(&roster, &roster, &self.me, None);
        }
    }

    /// The link of the invitation that was just made on the page that is open.
    fn new_invitation(&self) -> Option<AppLink> {
        let private::Content::Invitations { fresh, .. } = &self.private.content else {
            return None;
        };
        Some(AppLink::Group {
            origin: self.origin()?,
            code: fresh.as_ref()?.code.clone(),
        })
    }

    /// An invitation the way a friend gets it. A server from before the links has
    /// an empty page for one, so there it is only the code.
    pub fn passed_on(&self, invitation: &AppLink) -> String {
        match invitation {
            AppLink::Group { code, .. } if !self.links => code.clone(),
            link => link.to_string(),
        }
    }

    /// Makes an invitation, copies its link and shows it in the group's
    /// settings.
    pub fn invite(&mut self, id: &str) {
        self.open_group_settings(id, Section::Invitations);
        // The new code belongs to this page, which draws only next frame.
        self.private.show(self.private_page(Shown::Groups));
        self.issue(GroupCommand::CreateInvite {
            group_id: id.to_owned(),
            ttl_seconds: private::Life::default().seconds(),
        });
    }

    /// From a group's settings or the call back to where they were opened.
    pub fn back(&mut self) -> bool {
        let moved = self.places.back(&self.roster());
        if moved {
            self.arrived();
        }
        moved
    }

    /// The conversation above or below in the sidebar. `in_group` when the
    /// sidebar shows a group's channels. False when there is no other.
    pub fn open_neighbor(&mut self, in_group: bool, down: bool) -> bool {
        let next = self.places.neighbor(&self.roster(), in_group, down);
        let found = next.is_some();
        if let Some(place) = next {
            self.arrive(place);
        }
        found
    }

    /// One press of Esc on the groups screen closes the top-most thing, below
    /// menus and sheets, which close themselves. False when nothing was open.
    pub fn escape(&mut self) -> bool {
        if self.voice.leave_full_screen() {
            return true;
        }
        match self.places.get() {
            Some(Place::Group {
                group,
                pane: Pane::Settings { section, .. },
            }) => self.forms.escape(group, *section) || self.back(),
            Some(Place::Group { .. } | Place::Direct { .. }) => self.chats.escape(),
            Some(Place::Add | Place::Invitation) | None => false,
        }
    }

    /// The user chose this place. Before the first list, that opens it.
    fn arrive(&mut self, place: Place) {
        self.places.open(place);
        self.arrived();
    }

    fn arrived(&mut self) {
        self.new_channel = NewChannel::Closed;
        self.forms.arrived();
        if let Some(roster) = self.roster.clone() {
            self.places.reconcile(&roster, &roster, &self.me, None);
            self.enter(&roster);
        }
    }

    /// Opens what is at the place the user came to. A saved archive opens
    /// only this way.
    fn enter(&mut self, roster: &[GroupSnapshot]) {
        self.follow();
        if let Some(Place::Direct { group }) = self.places.get()
            && let Some(group) = roster.iter().find(|g| g.id == *group)
            && let Some(channel) = direct::archive(group)
        {
            self.chats
                .open(&group.id, &channel.id, channel_chat::Access::Archive);
        }
        self.take_cursor();
    }

    /// The user came to this place. In a conversation, typing goes there.
    /// The one beside a call does not take the cursor.
    fn take_cursor(&mut self) {
        if let Some(
            Place::Direct { group }
            | Place::Group {
                group,
                pane: Pane::Conversation(_),
            },
        ) = self.places.get()
        {
            self.chats.arrive(group);
        }
    }

    /// The user is at a message request, which has no conversation yet.
    fn at_request(&self, roster: &[GroupSnapshot]) -> bool {
        let Some(Place::Direct { group }) = self.places.get() else {
            return false;
        };
        roster
            .iter()
            .any(|g| g.id == *group && direct::requested(g))
    }

    /// Text waits here that was never sent.
    pub fn has_draft(&self, group: &str, channel: &str) -> bool {
        self.chats.has_draft(group, channel)
    }
}

/// The main pane.
impl Groups {
    /// Draws the current place.
    pub fn page(&mut self, ui: &mut egui::Ui, pal: &Palette, store: &Store) {
        let Some(place) = self.place().cloned() else {
            return;
        };
        let id = match &place {
            // These two say themselves what is wrong.
            Place::Add => return self.add_page(ui, pal, store),
            Place::Invitation => return self.invitation_page(ui, pal, store),
            Place::Group { group, .. } | Place::Direct { group } => group,
        };
        // Nothing covers a picture that fills the window.
        if !self.voice.full_screen() {
            self.banners(ui, pal, egui::Margin::symmetric(16, 8));
        }
        let roster = self.roster();
        let names = roster.names(store);
        let Some(group) = roster.group(id) else {
            // Opened before the first list arrived.
            ui.add_space(16.0);
            crate::ui::skeleton(ui, pal, 6);
            return;
        };
        // A banner above the page leaves its controls alone.
        keyed(ui, "page", |ui| match place {
            Place::Group {
                pane: Pane::Conversation(channel),
                ..
            } => {
                if let Some(channel) = group.channels.iter().find(|c| c.id == channel) {
                    let muted = self.group_muted(&store.settings, &group.id);
                    self.conversation_page(ui, pal, names, group, channel, muted);
                }
            }
            Place::Group {
                pane: Pane::Empty, ..
            } => self.empty_page(ui, pal, group),
            Place::Group {
                pane: Pane::Voice(channel),
                ..
            } => {
                if self.call_target() == Some((&group.id, &channel)) {
                    self.call_page(ui, pal, names, group);
                } else if let Some(channel) = group.channels.iter().find(|c| c.id == channel) {
                    self.voice_page(ui, pal, group, channel);
                }
            }
            Place::Group {
                pane: Pane::Settings { section, .. },
                ..
            } => self.settings_page(ui, pal, names, group, section),
            Place::Direct { .. } => self.direct_page(ui, pal, names, group),
            Place::Add | Place::Invitation => {}
        });
        keep_focus(ui);
    }

    /// What is wrong with the connection.
    fn trouble(&self) -> Option<&'static str> {
        match self.connection() {
            Connection::Ready | Connection::Connecting => None,
            Connection::Retrying => Some(UNREACHABLE),
            // The Add page explains it to somebody who never had any.
            Connection::NotEnabled => self
                .loaded()
                .then_some("Groups are turned off on this server now."),
            Connection::Refused if self.account != Account::Own => {
                Some("The other device removed this one. See Linked devices in Settings.")
            }
            Connection::Refused => Some("This device can't open groups on this server any more."),
            Connection::BadAddress => Some("Groups need a valid server address. Check Settings."),
        }
    }

    /// How the connection is doing, and why the last place is gone. Home
    /// shows these too.
    pub fn banners(&mut self, ui: &mut egui::Ui, pal: &Palette, margin: egui::Margin) {
        let strip = |ui: &mut egui::Ui, tone, text: &str, action| {
            let strip = |ui: &mut egui::Ui| banner(ui, pal, tone, text, action);
            let button = egui::Frame::NONE.inner_margin(margin).show(ui, strip).inner;
            button.is_some_and(|button| button.clicked())
        };
        if let Some(text) = self.trouble() {
            let waits = matches!(
                self.connection(),
                Connection::BadAddress | Connection::NotEnabled
            );
            let action = (!waits).then_some("Try now");
            if strip(ui, Tone::Warning, text, action) {
                self.refresh();
            }
        }
        if let Some(text) = self.places.notice().map(str::to_owned)
            && strip(ui, Tone::Info, &text, Some("Dismiss"))
        {
            self.places.dismiss();
        }
    }

    /// What lies over any screen: the windows of screens you watch, the share
    /// picker, a new channel's name and questions. Every main screen calls it
    /// once a frame.
    pub fn layers(
        &mut self,
        ctx: &egui::Context,
        pal: &Palette,
        store: &Store,
        recent: &mut Recent,
    ) {
        let roster = self.roster();
        let news = self.call().map(|call| group_voice::about_sound(&call));
        let (names, news) = (roster.names(store), news.unwrap_or_default());
        for act in self.voice.windows(ctx, pal, names, &news) {
            if matches!(act, CallAct::BringBack(_))
                && let Some((group, channel)) = self.voice.place()
            {
                // It goes to the page of the call, so show that.
                let (group, channel) = (group.to_owned(), channel.to_owned());
                self.intents.push(Intent::JoinCall { group, channel });
                crate::show_window(ctx);
            }
            if act == CallAct::AudioSettings {
                crate::show_window(ctx);
            }
            group_voice::follow(ctx, &act);
            self.call_act(act);
        }
        let usual = store.settings.capture_profile;
        self.voice.sheet(ctx, pal, usual, recent);
        self.recorder_sheet(ctx, pal, names, recent);
        self.new_channel_sheet(ctx, pal);
        self.question_sheet(ctx, pal, store);
        self.linking_sheet(ctx, pal);
    }

    /// Whether a watched screen has the whole window now, which then fills the
    /// display, and nothing else is drawn. That needs the page of the call:
    /// `shown` says whether the groups are on screen. Call it every frame
    /// before anything draws.
    pub fn fills_window(&mut self, shown: bool) -> bool {
        let page = matches!(
            self.places.get(),
            Some(Place::Group { group, pane: Pane::Voice(channel) })
                if self.voice.place() == Some((group, channel))
        );
        if !(shown && page) {
            self.voice.leave_full_screen();
        }
        self.voice.full_screen()
    }
}

/// The call.
impl Groups {
    /// The call the user is in.
    pub fn call(&self) -> Option<CallModel> {
        self.voice.model(&self.roster())
    }

    /// How the last call ended, until it is closed or joined again.
    pub fn call_end(&self) -> Option<CallEnd> {
        let reason = match self.voice {
            group_voice::Call::Ended(end) => EndReason::Call(end),
            group_voice::Call::AudioUnavailable => EndReason::NoAudio,
            _ => return None,
        };
        let again = self
            .called
            .clone()
            .filter(|(group, channel)| self.can_join_call(group, channel));
        Some(CallEnd { reason, again })
    }

    /// Mutes, deafens, shares, leaves and everything else a page offers.
    /// Leaving also closes the page of a call that ended.
    pub fn call_act(&mut self, act: CallAct) {
        match act {
            CallAct::AudioSettings => self.intents.push(Intent::AudioSettings),
            act => {
                if let Some((code, percent)) = self.voice.act(act) {
                    self.voice_line.volumes.set(&code, percent);
                }
            }
        }
    }

    /// Whether the user is in a call that ends with this command.
    fn ends_call(&self, command: &GroupCommand) -> bool {
        use GroupCommand as C;
        let Some((group, channel)) = self.voice.place() else {
            return false;
        };
        match command {
            C::Leave { group_id } | C::Delete { group_id } => group_id == group,
            C::DeleteChannel {
                group_id,
                channel_id,
            } => group_id == group && channel_id == channel,
            _ => false,
        }
    }

    /// Calls work there and the account may join.
    pub fn can_join_call(&self, group: &str, channel: &str) -> bool {
        group_voice::voice_available(&self.roster(), group, channel)
    }

    /// Joins a voice channel, muted, and shows it. Another call ends first.
    /// Only for the app, once nothing else has to end before this: pages push
    /// [`Intent::JoinCall`].
    pub fn join_call(
        &mut self,
        ctx: &egui::Context,
        store: &Store,
        runtime: Option<&Handle>,
        (group, channel): (&str, &str),
    ) {
        if !self.can_join_call(group, channel) {
            return self.places.say("That call is no longer available.");
        }
        if self.voice.place() != Some((group, channel)) {
            let (Some(runtime), Some(config)) = (runtime, group_config(store)) else {
                return self.places.say("You can't join a call right now.");
            };
            // The call needs the microphone that a test may still hold.
            self.setup.stop_tests();
            self.voice_line.prefer_server(store.settings.always_relay);
            let dial = group_voice::Dial {
                ctx,
                runtime,
                line: &mut self.voice_line,
                config,
                primary: self.account.primary(),
                audio: &store.settings.audio,
            };
            self.voice.join((group, channel), |previous| {
                group_voice::connect(dial, (group, channel), previous)
            });
            self.called = Some((group.to_owned(), channel.to_owned()));
        }
        self.open_call();
    }

    /// Shows the call, or how the last one ended. False without either.
    pub fn open_call(&mut self) -> bool {
        let Some((group, channel)) = self.call_target() else {
            return false;
        };
        self.arrive(Place::Group {
            group: group.to_owned(),
            pane: Pane::Voice(channel.to_owned()),
        });
        true
    }

    /// Only this exact voice channel shows the live call or its ending.
    fn call_target(&self) -> Option<(&str, &str)> {
        if let Some(target) = self.voice.place() {
            return Some(target);
        }
        self.call_end()?;
        self.called
            .as_ref()
            .map(|(group, channel)| (group.as_str(), channel.as_str()))
    }

    /// What `state::decide` needs to know about the call.
    pub fn call_role(&self) -> CallRole<'_> {
        match self.voice.place() {
            Some((group, channel)) => CallRole::In {
                group,
                channel,
                sharing: self.voice.sharing(),
            },
            None => CallRole::None,
        }
    }

    /// The call as the tray shows it.
    #[cfg(windows)]
    pub fn call_status(&self) -> Option<CallStatus> {
        self.voice.status()
    }

    pub fn call_muted(&self, settings: &Settings) -> bool {
        self.voice.place().is_some_and(|(group, channel)| {
            self.group_muted(settings, group)
                || settings.notification_rules.muted(
                    &settings.signaling_server,
                    &self.me,
                    group,
                    Some(channel),
                )
        })
    }

    #[cfg(windows)]
    pub fn call_alerts(
        &self,
        id: uuid::Uuid,
        event: crate::notification_sound::CallEvent,
        settings: &Settings,
    ) -> bool {
        self.voice.accepts_sound(id, event) && !self.call_muted(settings)
    }

    /// A call can come back deafened. Wait until its worker has told us.
    #[cfg(windows)]
    pub fn quiet_for_notifications(&self) -> Option<&'static str> {
        if self.chats.hear() || self.recording().is_some() {
            return Some("Silent while you record.");
        }
        match self.voice {
            group_voice::Call::In(phase, _) if phase.deafened() => Some("Silent while deafened."),
            group_voice::Call::In(phase, _) if !phase.connected() => {
                Some("Silent while the call connects.")
            }
            _ => None,
        }
    }

    #[cfg(windows)]
    pub fn notification_output(audio: &Audio) -> clarity_client::voice::VoiceOutput {
        voice_setup::routes(audio).1
    }

    #[cfg(windows)]
    pub fn control_call(&mut self, action: CallAction) {
        self.voice.control(action);
    }

    fn drive_gifs(&mut self, ctx: &egui::Context, runtime: Option<&Handle>, play: bool) {
        let server = self.owner.as_ref().map_or("", |(server, _)| server);
        // It is the same one in every group of a server.
        let mut groups = self.roster.iter().flat_map(|roster| roster.iter());
        let pass = groups.find_map(|group| group.gifs.as_deref());
        let plays = play && ctx.global_style().animation_time > 0.0;
        let (pass, front) = (pass.unwrap_or_default(), crate::notice::in_front(ctx));
        self.gifs.drive(ctx, runtime, server, pass, plays, front);
    }

    fn drive_call(&mut self, ctx: &egui::Context, keys: bool) {
        // Nobody in the call shall hear what is said to a recorder.
        let recording = self.chats.hear();
        if recording {
            self.voice.hush();
        }
        let keys = keys && !recording && !sheet_open(ctx);
        let over = self.voice.drive(ctx, keys, &mut self.intents);
        self.intents.extend(over.map(Intent::ShareOver));
        // The page of a call closes with the call, whoever ended it.
        if matches!(self.voice, group_voice::Call::Idle)
            && let Some((called, id)) = self.called.take()
            && let Some(Place::Group {
                group,
                pane: Pane::Voice(channel),
            }) = self.places.get()
            && *group == called
            && *channel == id
        {
            self.back();
        }
    }
}

/// In a window from this width on, a panel beside a page opens by itself.
const ROOMY: f32 = 1200.0;

fn block_target(actor: &str, input: &str) -> Option<String> {
    clarity_protocol::code::normalize(input).filter(|target| target != actor)
}

/// What went wrong and what to do next, in one sentence each.
pub fn explanation(error: GroupError) -> &'static str {
    match error {
        GroupError::Invalid => "That doesn't look right. Check it and try again.",
        GroupError::Forbidden => "You don't have permission to do that.",
        GroupError::NotFound => "That is no longer there.",
        GroupError::Conflict => "That changed in the meantime. Check it and try again.",
        GroupError::LimitReached => "That's the limit. Remove something first.",
        GroupError::InvalidInvite => "That invitation doesn't work. Ask for a new one.",
        GroupError::Unavailable => "Can't reach the server. Try again.",
        GroupError::RateLimited => "Too many tries. Wait a minute, then try again.",
        GroupError::Busy => "The server is busy with other files. Try again in a moment.",
        GroupError::AccountFull => {
            "Your space for voice messages and videos is full. Delete one first, or wait until \
             one expires."
        }
        GroupError::ServerFull => {
            "The server has no space for voice messages and videos right now. Try again later."
        }
    }
}
