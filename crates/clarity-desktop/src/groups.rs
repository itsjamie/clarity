//! Private group management. Each request owns its own reply channel.
use crate::{theme::Palette, ui::heading};
use clarity_client::presence::{GroupSession, PresenceConfig, group_creator_key, group_public_key};
use clarity_identity::Store;
use clarity_protocol::{
    ChannelKind, GroupCommand, GroupError, GroupMember, GroupReply, GroupRole, GroupSnapshot,
};
use std::time::{Duration, Instant};
use tokio::sync::oneshot;

#[cfg(all(test, windows))]
#[path = "group_alert_fixture.rs"]
pub(crate) mod alert_fixture;
#[path = "group_alerts.rs"]
mod alerts;

#[path = "channel_chat.rs"]
mod channel_chat;
#[path = "channel_notifications.rs"]
mod channel_notifications;
#[path = "direct.rs"]
mod direct;
#[path = "group_voice.rs"]
mod group_voice;
#[cfg(windows)]
pub use group_voice::{CallAction, CallStatus, Microphone};
#[path = "group_sidebar.rs"]
mod sidebar;
pub use sidebar::Jump;
#[path = "voice_setup.rs"]
mod voice_setup;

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

enum RefreshMode {
    /// The latest command chosen while this read runs.
    Timed(Option<GroupCommand>),
    CheckUnread,
    ReloadLatest,
}

/// Initial opens with List. Start moves any idle view to Waiting, which
/// accepts its own receiver's completion into Roster, Loaded or Failed.
/// Waiting remembers its command. Success clears the form text it used, and
/// a failure leaves that text to send again.
/// Only Roster accepts socket updates, preserving its fallback deadline.
/// Roster schedules a read after 30 seconds. Refreshing retains the
/// last snapshot until the matching list settles or fails. It is read-only
/// unless the read is Timed. That one starts by itself, so the page stays
/// usable and a command chosen meanwhile waits in it (see `View::next`).
/// Success or a busy server passes that command to Roster, which sends it
/// on the next frame. Any other outcome drops it with the refresh.
/// A busy or rate-limited timed read returns to Roster until the next one.
/// Manual List from Roster or an invitation retires any token and
/// requests latest chat history after the matching snapshot confirms access.
/// Notification changes also enter Refreshing, preserving the channel
/// and composer without optimistically changing the selected mode.
/// Pushes update the retained list even during refresh. Losing the
/// displayed invitation clears its secret and resumes ordinary polling.
/// Other replies (including secrets) never schedule a refresh.
/// There is no terminal state. Server or key changes drop the whole view,
/// including the receiver, so an old response cannot enter the new view.
/// A successful recovery selects the original account and starts a new List.
/// RecoveryIssued stays in Loaded only until dismissed or the view closes.
#[derive(Default)]
enum View {
    #[default]
    Initial,
    Waiting(GroupCommand, oneshot::Receiver<Reply>),
    Roster {
        groups: Vec<GroupSnapshot>,
        due: Instant,
        held: Option<GroupCommand>,
    },
    Refreshing {
        groups: Vec<GroupSnapshot>,
        mode: RefreshMode,
        rx: oneshot::Receiver<Reply>,
    },
    Loaded(GroupReply),
    Failed(GroupError),
}

impl View {
    /// A timed read leaves the page usable and holds a choice made meanwhile.
    fn accepts_choices(&self) -> bool {
        matches!(
            self,
            Self::Roster { .. }
                | Self::Refreshing {
                    mode: RefreshMode::Timed(_),
                    ..
                }
        )
    }

    /// Pick the command to send now. The socket takes one at a time, so a
    /// choice made during a timed read is held until Roster returns. A newer
    /// choice replaces it.
    fn next(&mut self, chosen: Option<GroupCommand>) -> Option<GroupCommand> {
        match self {
            Self::Refreshing {
                mode: RefreshMode::Timed(held),
                ..
            } => {
                *held = chosen.or(held.take());
                None
            }
            Self::Roster { held, .. } => chosen.or(held.take()),
            _ => chosen,
        }
    }

    fn request(&mut self, command: &GroupCommand, rx: oneshot::Receiver<Reply>) -> bool {
        if matches!(command, GroupCommand::List)
            && let Self::Roster { groups, .. }
            | Self::Loaded(GroupReply::InviteCreated { groups, .. }) = self
        {
            *self = Self::Refreshing {
                groups: std::mem::take(groups),
                mode: RefreshMode::ReloadLatest,
                rx,
            };
            return true;
        }
        if matches!(command, GroupCommand::SetNotifications { .. }) {
            return self.await_snapshot(rx);
        }
        self.start(command, rx)
    }

    fn start(&mut self, command: &GroupCommand, rx: oneshot::Receiver<Reply>) -> bool {
        if matches!(self, Self::Waiting(..) | Self::Refreshing { .. }) {
            return false;
        }
        *self = Self::Waiting(command.clone(), rx);
        true
    }

    fn update_roster(&mut self, next: Vec<GroupSnapshot>) {
        match self {
            Self::Roster { groups, .. } | Self::Refreshing { groups, .. } => *groups = next,
            Self::Loaded(GroupReply::InviteCreated {
                groups, invite_id, ..
            }) => {
                if next
                    .iter()
                    .any(|g| g.invites.iter().any(|i| i.id == *invite_id))
                {
                    *groups = next;
                } else {
                    *self = Self::Roster {
                        groups: next,
                        due: Instant::now() + Duration::from_secs(30),
                        held: None,
                    };
                }
            }
            _ => {}
        }
    }

    fn refresh(&mut self, now: Instant, rx: oneshot::Receiver<Reply>) -> bool {
        if !matches!(self, Self::Roster{due,..} if now >= *due) {
            return false;
        }
        self.retain(RefreshMode::Timed(None), rx)
    }

    fn await_snapshot(&mut self, rx: oneshot::Receiver<Reply>) -> bool {
        self.retain(RefreshMode::CheckUnread, rx)
    }

    fn retain(&mut self, mode: RefreshMode, rx: oneshot::Receiver<Reply>) -> bool {
        let Self::Roster { groups, .. } = self else {
            return false;
        };
        *self = Self::Refreshing {
            groups: std::mem::take(groups),
            mode,
            rx,
        };
        true
    }

    fn finish(&mut self, result: Reply) {
        self.finish_at(result, Instant::now());
    }

    fn finish_at(&mut self, result: Reply, now: Instant) {
        let due = now + Duration::from_secs(30);
        let (timed, held) = match self {
            Self::Refreshing {
                mode: RefreshMode::Timed(held),
                ..
            } => (true, held.take()),
            _ => (false, None),
        };
        if timed
            && let Self::Refreshing { groups, .. } = self
            && matches!(
                result,
                Err(GroupError::Unavailable | GroupError::RateLimited)
            )
        {
            *self = Self::Roster {
                groups: std::mem::take(groups),
                due,
                held,
            };
        } else if matches!(self, Self::Waiting(..) | Self::Refreshing { .. }) {
            *self = match result {
                Ok(GroupReply::Snapshot { groups }) => Self::Roster { groups, due, held },
                Ok(_) if matches!(self, Self::Refreshing { .. }) => {
                    Self::Failed(GroupError::Invalid)
                }
                Ok(reply) => Self::Loaded(reply),
                Err(error) => Self::Failed(error),
            };
        }
    }
}

/// Detached opens a socket on the first command. Attached reuses it
/// until EOF or eviction detaches and invalidates the visible snapshot. A
/// reply that arrived before the socket closed is applied first, so a
/// refusal keeps its reason and closes the chat.
/// Hiding or changing account drops the entire binding. No automatic replay.
#[derive(Default)]
enum Binding<T> {
    #[default]
    Detached,
    Attached(T),
}

impl<T> Binding<T> {
    fn attach(&mut self, session: T) {
        *self = Self::Attached(session);
    }

    fn retire(&mut self, view: &mut View) {
        *self = Self::Detached;
        // The server's own reason for refusing says more than a lost socket.
        if !matches!(view, View::Failed(_)) {
            *view = View::Failed(GroupError::Unavailable);
        }
    }
}

/// Directory shows DMs and group management. Picking an icon enters Opening
/// until a current roster resolves it to Selected and its first text channel.
/// Removal, hiding and returning to the directory reset selection. No terminal state.
#[derive(Default)]
enum Workspace {
    #[default]
    Directory,
    Opening(String),
    Selected(String),
}

impl Workspace {
    fn choose(&mut self, id: String) {
        if !self.matches(&id) {
            *self = Self::Opening(id);
        }
    }
    fn matches(&self, id: &str) -> bool {
        matches!(self, Self::Selected(g)|Self::Opening(g) if g==id)
    }
    fn resolve(&mut self, groups: &[GroupSnapshot], chat: &mut channel_chat::Chat) {
        if matches!(self, Self::Directory) {
            return;
        }
        let Some(g) = groups
            .iter()
            .find(|g| g.direct.is_none() && self.matches(&g.id))
        else {
            *self = Self::Directory;
            return;
        };
        if matches!(self, Self::Opening(_)) {
            if let Some(c) = g.channels.iter().find(|c| c.kind == ChannelKind::Text) {
                chat.focus(&g.id, &c.id);
            } else {
                *chat = Default::default();
            }
            *self = Self::Selected(g.id.clone());
        }
    }
}

/// Empty starts one background List on Home. Loading owns its session and
/// receiver. Completion or a foreground snapshot replaces it with Ready
/// (names and IDs only). Errors yield no icons. Server/account changes reset it.
/// No terminal state. Cached labels never authorize a channel or a call.
#[derive(Default)]
enum Directory {
    #[default]
    Empty,
    Loading(GroupSession, oneshot::Receiver<Reply>),
    Ready(Vec<(String, String)>),
}
impl Directory {
    fn snapshot(groups: &[GroupSnapshot]) -> Self {
        Self::Ready(
            groups
                .iter()
                .filter(|g| g.direct.is_none())
                .map(|g| (g.id.clone(), g.name.clone()))
                .collect(),
        )
    }
}

#[derive(Default)]
pub struct Groups {
    directory: Directory,
    server: String,
    workspace: Workspace,
    alerts: alerts::Monitor,
    chat: channel_chat::Chat,
    /// The last snapshot the open chat was checked against. The view drops
    /// its groups while a command runs, but the chat and its draft stay.
    confirmed: Vec<GroupSnapshot>,
    voice: group_voice::Panel,
    voice_line: clarity_client::voice::VoiceLine,
    setup: voice_setup::Setup,
    binding: Binding<GroupSession>,
    view: View,
    primary: Option<[u8; 32]>,
    device_key: String,
    block_code: String,
    name: String,
    token: String,
    recovery: String,
    channels: std::collections::HashMap<String, String>,
}

impl Groups {
    pub fn load_icons(
        &mut self,
        ctx: &egui::Context,
        store: &Store,
        rt: &tokio::runtime::Handle,
        home: bool,
    ) {
        if self.server != store.settings.signaling_server {
            self.directory = Directory::Empty;
            self.server = store.settings.signaling_server.clone();
        }
        match &mut self.directory {
            Directory::Empty if home => {
                let Some(config) = group_config(store) else {
                    return;
                };
                let ctx = ctx.clone();
                let session =
                    GroupSession::start(rt, config, self.primary, move || ctx.request_repaint());
                let (tx, rx) = oneshot::channel();
                self.directory = if session.submit(GroupCommand::List, tx).is_ok() {
                    Directory::Loading(session, rx)
                } else {
                    Directory::Ready(vec![])
                };
            }
            Directory::Loading(session, rx) => {
                self.directory = match rx.try_recv() {
                    Ok(Ok(GroupReply::Snapshot { groups })) => Directory::snapshot(&groups),
                    Err(oneshot::error::TryRecvError::Empty) if !session.is_closed() => return,
                    _ => Directory::Ready(vec![]),
                };
            }
            _ => {}
        }
    }

    pub fn icons(&self) -> &[(String, String)] {
        match &self.directory {
            Directory::Ready(items) => items,
            _ => &[],
        }
    }
    pub fn selected_group(&self, id: &str) -> bool {
        self.workspace.matches(id)
    }
    pub fn in_group(&self) -> bool {
        !matches!(self.workspace, Workspace::Directory)
    }
    pub fn open_group(&mut self, id: String) {
        self.workspace.choose(id);
        if let View::Roster { groups, .. } | View::Refreshing { groups, .. } = &self.view {
            self.workspace.resolve(groups, &mut self.chat);
        }
    }
    pub fn directory(&mut self) {
        self.workspace = Workspace::Directory;
    }

    pub fn check_alerts(
        &mut self,
        ctx: &egui::Context,
        store: &Store,
        rt: &tokio::runtime::Handle,
    ) -> bool {
        // Unless its newest message is in view, the user may miss a new post.
        let focused = ctx.input(|i| {
            i.raw.focused
                && i.viewport().focused != Some(false)
                && i.viewport().visible() != Some(false)
        });
        let reading = focused
            .then(|| self.chat.reading(ctx.cumulative_frame_nr()))
            .flatten();
        self.alerts.poll(ctx, store, rt, self.primary, reading)
    }

    pub fn logic(&mut self, ctx: &egui::Context, allowed: bool) {
        self.poll_roster();
        if !allowed {
            self.setup.cancel();
        }
        let active = !self.voice.can_join();
        self.voice.logic(ctx, allowed);
        if active && matches!(self.voice, group_voice::Call::AudioUnavailable) {
            self.setup.invalidate_devices();
        }
    }

    #[cfg(windows)]
    pub fn call(&mut self) -> Option<CallStatus> {
        self.voice.status()
    }

    #[cfg(windows)]
    pub fn control_call(&mut self, action: CallAction) {
        self.voice.control(action);
    }

    /// Preserve the selected account and its opt-in alert monitor within this binding.
    pub fn hide(&mut self) {
        *self = Self {
            primary: self.primary,
            directory: std::mem::take(&mut self.directory),
            server: std::mem::take(&mut self.server),
            voice_line: std::mem::take(&mut self.voice_line),
            alerts: std::mem::take(&mut self.alerts),
            ..Self::default()
        };
    }

    fn select(&mut self, primary: Option<[u8; 32]>) {
        self.alerts = alerts::Monitor::default();
        self.directory = Directory::Empty;
        self.primary = primary;
        self.hide();
    }

    /// Every snapshot, whatever the view is doing, ends calls and chats that
    /// lost access. An open chat survives commands and transient failures.
    fn confirm(&mut self, groups: &[GroupSnapshot]) {
        self.directory = Directory::snapshot(groups);
        self.voice.reconcile(groups);
        self.chat
            .roster_changed(&self.confirmed, groups, Instant::now());
        self.workspace.resolve(groups, &mut self.chat);
        self.confirmed = groups.to_vec();
    }

    fn complete(&mut self, reply: Reply) {
        if !matches!(self.view, View::Waiting(..) | View::Refreshing { .. }) {
            return;
        }
        if let View::Waiting(command, _) = &self.view
            && reply.is_ok()
        {
            let command = command.clone();
            self.clear_used(&command);
        }
        match &reply {
            Ok(GroupReply::Snapshot { groups } | GroupReply::InviteCreated { groups, .. }) => {
                self.confirm(groups);
            }
            // Only a refused list means lost access. The server can refuse
            // one command, and it closes the socket of a revoked device.
            Err(GroupError::Forbidden)
                if matches!(
                    self.view,
                    View::Waiting(GroupCommand::List, _)
                        | View::Refreshing {
                            mode: RefreshMode::Timed(_) | RefreshMode::ReloadLatest,
                            ..
                        }
                ) =>
            {
                self.directory = Directory::Ready(vec![]);
                self.directory();
                self.chat = channel_chat::Chat::default();
            }
            _ => {}
        }
        if let View::Refreshing { mode, .. } = &self.view {
            if matches!(mode, RefreshMode::ReloadLatest)
                && matches!(reply, Ok(GroupReply::Snapshot { .. }))
            {
                self.chat.refresh_latest(Instant::now());
            }
            self.view.finish(reply);
            return;
        }
        if let Ok(GroupReply::Recovered { public_key }) = reply {
            if let Some(key) = group_public_key(&public_key) {
                self.select(Some(key));
            } else {
                self.view.finish(Err(GroupError::Invalid));
            }
        } else {
            self.view.finish(reply);
        }
    }

    // Apply revocations and socket retirement before either surface renders.
    fn poll_roster(&mut self) {
        // Read this first. Everything a closed worker sent is already here.
        let closed = matches!(&self.binding, Binding::Attached(s) if s.is_closed());
        self.take_reply();
        if closed {
            self.binding.retire(&mut self.view);
        }
        let Binding::Attached(session) = &mut self.binding else {
            return;
        };
        let update = match self.view {
            View::Waiting(..) | View::Refreshing { .. } => session.pending_roster(),
            _ => session.take_roster(),
        };
        let Some(groups) = update else { return };
        self.confirm(&groups);
        self.view.update_roster(groups);
    }

    fn take_reply(&mut self) {
        if let View::Waiting(_, rx) | View::Refreshing { rx, .. } = &mut self.view {
            match rx.try_recv() {
                Ok(reply) => self.complete(reply),
                Err(oneshot::error::TryRecvError::Empty) => {}
                Err(oneshot::error::TryRecvError::Closed) => {
                    self.view.finish(Err(GroupError::Unavailable))
                }
            }
        }
    }

    /// Offline screenshot fixture. Never routed to a live session.
    pub(crate) fn seed_preview(&mut self, code: String, populated: bool) {
        let mut groups = Vec::new();
        if populated {
            let channel = |name: &str, kind| clarity_protocol::GroupChannel {
                id: name.into(),
                name: name.into(),
                kind,
                unread: None,
                mentions: None,
                alert_revision: None,
                notification_mode: None,
            };
            groups.push(GroupSnapshot {
                id: "demo".into(),
                name: "Weekend crew".into(),
                direct: None,
                voice_enabled: Some(true),
                show_presence: false,
                show_voice: None,
                bans: vec![],
                invites: vec![],
                members: vec![
                    GroupMember {
                        code: "Mara".into(),
                        role: GroupRole::Member,
                        blocked: false,
                        online: true,
                        voice_channel_id: Some("Lounge".into()),
                    },
                    GroupMember {
                        code,
                        role: GroupRole::Owner,
                        blocked: false,
                        online: false,
                        voice_channel_id: None,
                    },
                ],
                channels: vec![
                    channel("general", ChannelKind::Text),
                    channel("game-night", ChannelKind::Text),
                    channel("photos", ChannelKind::Text),
                    channel("Lounge", ChannelKind::Voice),
                    channel("Game room", ChannelKind::Voice),
                ],
            });
        }
        self.view.start(&GroupCommand::List, oneshot::channel().1);
        self.complete(Ok(GroupReply::Snapshot { groups }));
        if populated {
            self.open_group("demo".into());
            self.chat.seed_preview();
        }
    }

    pub fn show(
        &mut self,
        ui: &mut egui::Ui,
        pal: &Palette,
        store: &Store,
        runtime: Option<&tokio::runtime::Handle>,
        voice_allowed: bool,
        jump: Option<&Jump>,
    ) {
        if !voice_allowed || runtime.is_none() || store.identity.is_none() {
            self.setup.cancel();
            self.voice.leave();
        }
        let Some(identity) = store.identity.as_ref() else {
            return;
        };
        let code = self.primary.map_or_else(
            || identity.friend_code(),
            |key| clarity_protocol::code::encode(&key),
        );
        let mut action = matches!(self.view, View::Initial).then_some(GroupCommand::List);
        if let View::Roster { groups, .. } | View::Refreshing { groups, .. } = &self.view
            && self.view.accepts_choices()
            && let Some(target) = jump
        {
            target.focus(groups, &mut self.chat);
            if let Jump::JoinVoice(..) = target
                && let Some((group, channel)) = groups.iter().find_map(|g| {
                    g.channels
                        .iter()
                        .find(|c| target.joins(g, c))
                        .map(|c| (g, c))
                })
                && self.voice.destination(group, channel) != group_voice::Destination::Current
                && voice_allowed
                && let (Some(rt), Some(config), Some(routes)) =
                    (runtime, group_config(store), self.setup.routes())
            {
                self.voice.join(
                    ui.ctx(),
                    (rt, &mut self.voice_line),
                    config,
                    self.primary,
                    (group, channel),
                    routes,
                );
            }
        }
        self.voice.controls(ui, pal);
        if voice_allowed
            && self.voice.can_join()
            && self.setup.busy()
            && let Some(rt) = runtime
        {
            // Progress and Stop must stay visible across requests, even when the page is scrolled.
            egui::Frame::NONE
                .inner_margin(egui::Margin::symmetric(40, 12))
                .show(ui, |ui| self.setup.show(ui, rt));
        }
        crate::screens::scrolled_page(ui, pal, |ui| {
            ui.spacing_mut().item_spacing = egui::vec2(10.0, 8.0);
            let top = ui.cursor().min;
            let mut details = false;
            if let View::Roster { groups, .. } | View::Refreshing { groups, .. } = &self.view {
                self.chat.reconcile(groups);
                if let Some((group, channel)) = groups
                    .iter()
                    .filter(|g| self.workspace.matches(&g.id))
                    .find_map(|g| {
                        g.channels
                            .iter()
                            .find(|c| c.kind == ChannelKind::Text && self.chat.selected(&c.id))
                            .map(|c| (g, c))
                    })
                {
                    ui.push_id((&group.id, &channel.id, "conversation"), |ui| {
                        if jump.is_some_and(|j| j.channel(&group.id, &channel.id)) {
                            ui.scroll_to_cursor(Some(egui::Align::Min));
                        }
                        ui.horizontal_wrapped(|ui| {
                            ui.label(heading(
                                format!("# {}", channel.name),
                                24.0,
                                pal.text_bright,
                            ));
                            ui.label(crate::ui::text(&group.name, 15.0, pal.text_muted));
                            details =
                                crate::ui::neutral_button(ui, pal, "Group details", 32.0).clicked();
                            if crate::ui::outline_button(ui, pal, "Close chat", 32.0)
                                .on_hover_text("Close this conversation and discard its draft")
                                .clicked()
                            {
                                self.chat.toggle(&group.id, &channel.id);
                            }
                        });
                        ui.separator();
                        self.chat
                            .show(ui, store, runtime, self.primary, &code, (group, channel));
                    });
                    ui.add_space(90.0);
                    ui.separator();
                }
            }
            if matches!(jump, Some(Jump::JoinVoice(..)))
                && (!voice_allowed || self.setup.routes().is_none())
            {
                ui.scroll_to_cursor(Some(egui::Align::Min));
                ui.colored_label(
                    pal.amber,
                    if voice_allowed {
                        "Finish microphone and speaker setup before joining."
                    } else {
                        "Leave your current room before joining voice."
                    },
                );
            }
            ui.label(heading("Groups", 30.0, pal.text_bright));
            match store.settings.group_alerts {
                clarity_identity::GroupAlerts::Enabled => {
                    ui.small(self.alerts.status());
                }
                clarity_identity::GroupAlerts::Quiet => {
                    ui.small("Group alerts paused on this device.");
                }
                clarity_identity::GroupAlerts::Off => {}
            }
            ui.label(crate::ui::text(
                "Select a text channel to chat. Join a voice channel to listen or share your screen. You start muted.",
                14.0,
                pal.text_muted,
            ));
            ui.add_space(14.0);
            if matches!(self.view, View::Waiting(..)) {
                ui.spinner();
                return;
            }
            // Disabling a text field takes its focus for good, so never do
            // that for a read the user did not ask for.
            if matches!(&self.view, View::Refreshing { mode, .. } if !matches!(mode, RefreshMode::Timed(_)))
            {
                ui.disable();
            }
            if let View::Loaded(GroupReply::RecoveryIssued { token }) = &self.view {
                let key = group_creator_key(self.primary.unwrap_or_else(|| identity.public_key()));
                ui.label("Save this account public key with the single-use recovery code in a secure offline location. Anyone with the code can take control. Clear the clipboard after saving.");
                ui.label("After restarting or losing a recovery reply, enter this public key in Privacy, devices and recovery → Linked devices on the replacement device.");
                ui.monospace(&key);
                if ui.button("Copy account public key").clicked() {
                    ui.ctx().copy_text(key);
                }
                if ui.button("Copy recovery code").clicked() {
                    ui.ctx().copy_text(token.clone());
                }
                if ui.button("Clear code and return").clicked() {
                    action = Some(GroupCommand::List);
                }
                return;
            }
            if let Some(primary) = self.primary {
                ui.label(format!("Using linked profile {code}"));
                ui.collapsing("Save account details for your next sign-in", |ui| {
                    ui.monospace(group_creator_key(primary));
                });
                if ui.button("Return to this device’s groups").clicked() {
                    self.select(None);
                    action = Some(GroupCommand::List);
                    return;
                }
            }
            let has_membership = direct::has_membership(&self.view, &code);
            let mut join_form = |ui: &mut egui::Ui| {
                crate::ui::card(ui, pal.card, pal.border, egui::Margin::same(22), |ui| {
                    ui.set_min_width(ui.available_width());
                    crate::ui::section_label(ui, pal, "Join a group", None);
                    ui.label(crate::ui::text(
                        "Ask a group owner or moderator for a one-time invite. Paste it below.",
                        13.0,
                        pal.text_muted,
                    ));
                    ui.horizontal(|ui| {
                        ui.add(
                            egui::TextEdit::singleline(&mut self.token)
                                .password(true)
                                .desired_width((ui.available_width() - 145.0).min(500.0))
                                .margin(egui::Margin::symmetric(12, 9))
                                .hint_text("Paste group invite"),
                        );
                        ui.add_enabled_ui(!self.token.trim().is_empty(), |ui| {
                            if crate::ui::accent_button(ui, pal, "Join group", 36.0).clicked() {
                                action = Some(GroupCommand::Redeem {
                                    token: self.token.trim().to_owned(),
                                });
                            }
                        });
                    });
                    ui.add_space(6.0);
                    ui.separator();
                    ui.collapsing("Create a group", |ui| {
                        ui.label("Only the person chosen by the server owner can create groups on their main device.");
                        ui.horizontal_wrapped(|ui| {
                            ui.add(egui::TextEdit::singleline(&mut self.name).char_limit(48).hint_text("Group name"));
                            let can_create = self.primary.is_none() && !self.name.trim().is_empty();
                            if ui.add_enabled(can_create, egui::Button::new("Create group")).clicked() {
                                action = Some(GroupCommand::Create { name: self.name.trim().to_owned() });
                            }
                        });
                        ui.collapsing("Server setup", |ui| {
                            ui.label("Set GROUPS_CREATOR_KEY on the server to this device’s public key.");
                            if ui.button("Copy public key").clicked() {
                                ui.ctx().copy_text(group_creator_key(identity.public_key()));
                            }
                        });
                    });
                });
            };
            if !has_membership {
                join_form(ui);
            } else {
                ui.collapsing("Join or create a group", join_form);
            }
            let mut selected = None;
            egui::CollapsingHeader::new("Group settings")
                .default_open(!has_membership)
                .show(ui, |ui| {
                crate::ui::card(ui, pal.card, pal.border, egui::Margin::same(16), |ui| {
                ui.set_min_width(ui.available_width());
                ui.horizontal(|ui| {
                    crate::ui::section_label(ui, pal, "Devices and privacy", None);
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui.button("Refresh groups").clicked() {
                            action = Some(GroupCommand::List);
                        }
                    });
                });
                if voice_allowed
                    && self.voice.can_join()
                    && !self.setup.busy()
                    && let Some(rt) = runtime
                {
                    ui.collapsing("Microphone and speakers", |ui| self.setup.show(ui, rt));
                }


                ui.collapsing("Privacy, devices and recovery", |ui| {
                ui.label(format!("Group profile: {code}"));
                ui.collapsing("Personal blocks", |ui| {
                    ui.label("Hide direct messages, presence, friend requests and shared room updates in both directions. Membership and guest links are unaffected. Blocks remain after leaving your last group.");
                    if ui.button("Review blocks").clicked() {
                        action = Some(GroupCommand::ListBlocks);
                    }
                    if has_membership {
                        ui.horizontal_wrapped(|ui| {
                            ui.add(egui::TextEdit::singleline(&mut self.block_code).hint_text("Friend code").char_limit(48));
                            if let Some(target) = block_target(&code, &self.block_code) {
                                if confirmed(ui, "Block by code", &format!("Block {target}")) {
                                    action = Some(GroupCommand::Block { code: target });
                                }
                            } else if !self.block_code.trim().is_empty() {
                                ui.label("Enter another person's friend code.");
                            }
                        });
                    } else {
                        ui.label("Refresh to check access. Adding a block requires a group or an accepted DM.");
                    }
                });
                ui.collapsing("Account recovery", |ui| {
                    ui.label("Only the primary or its recovered controller can replace the recovery code. The previous code stops working immediately.");
                    if has_membership && confirmed(ui, "Issue recovery code", "Replace any existing code") {
                        action = Some(GroupCommand::IssueRecovery);
                    }
                    if self.primary.is_none() {
                        ui.label("On a new device, enter the saved code. This replaces the previous controller, revokes linked devices and cancels pending invitations issued by the account. Keep the original account public key for future sign-ins.");
                        ui.add(egui::TextEdit::singleline(&mut self.recovery).password(true).char_limit(512).hint_text("Single-use recovery code"));
                        if !self.recovery.trim().is_empty() && confirmed(ui, "Recover group account", "Replace controller and revoke devices") {
                            action = Some(GroupCommand::Recover { token: self.recovery.trim().to_owned() });
                        }
                    }
                });
                ui.collapsing("Linked devices", |ui| {
                    if self.primary.is_some() {
                        ui.label("Only a recovered controller can manage this account’s devices. Ordinary linked devices cannot grant access.");
                    }
                    ui.label("Exchange codes only between your own devices. Compare every character before granting access. The other device will have all your group permissions, including access to direct messages.");
                    let device_code = group_creator_key(identity.public_key());
                    ui.monospace(&device_code);
                    if ui.button("Copy device code").clicked() {
                        ui.ctx().copy_text(device_code);
                    }
                    ui.add(egui::TextEdit::singleline(&mut self.device_key).char_limit(48).hint_text("Other device’s code"));
                    let key = group_public_key(&self.device_key).filter(|k| *k != identity.public_key());
                    if let Some(key) = key {
                        ui.monospace(group_creator_key(key));
                        if self.primary.is_none() && ui.button("Use groups from the other device").clicked() {
                            selected = Some(key);
                        }
                        ui.push_id(key, |ui| {
                            if has_membership && confirmed(ui, "Grant this device access", "Confirm access to groups and direct messages") {
                                action = Some(GroupCommand::LinkDevice {public_key: group_creator_key(key)});
                            }
                        });
                    } else if !self.device_key.is_empty() {
                        ui.label("Enter the full code from your other device.");
                    }
                    if ui.button("Review linked devices").clicked() {
                        action = Some(GroupCommand::ListDevices);
                    }
                });
            });
                });
            });
            let routes = self.setup.routes();
            if let Some(key) = selected {
                self.select(Some(key));
                action = Some(GroupCommand::List);
                return;
            }
            ui.add_space(12.0);
            let groups = match &self.view {
                View::Loaded(
                    GroupReply::VoiceJoined { .. }
                    | GroupReply::Messages { .. }
                    | GroupReply::VoiceRefreshed { .. }
                    | GroupReply::RecoveryIssued { .. }
                    | GroupReply::Recovered { .. },
                ) => {
                    return;
                }
                View::Initial | View::Waiting(..) => return,
                View::Failed(error) => {
                    ui.colored_label(pal.amber, explanation(*error));
                    return;
                }
                View::Roster { groups, .. }
                | View::Refreshing { groups, .. }
                | View::Loaded(GroupReply::Snapshot { groups }) => groups,
                View::Loaded(GroupReply::Blocks { codes }) => {
                    ui.label(format!(
                        "{} of 64 blocked. Refresh to return to groups.",
                        codes.len()
                    ));
                    for target in codes {
                        ui.push_id(target, |ui| {
                            ui.horizontal_wrapped(|ui| {
                                if let Some(name) = store.contacts.name_of(target) {
                                    ui.label(name);
                                }
                                ui.monospace(target);
                                if confirmed(ui, "Unblock", &format!("Unblock {target}")) {
                                    action = Some(GroupCommand::Unblock {
                                        code: target.clone(),
                                    });
                                }
                            });
                        });
                    }
                    return;
                }
                View::Loaded(GroupReply::Devices { public_keys }) => {
                    ui.label(format!(
                        "{} linked devices. Refresh to return to groups.",
                        public_keys.len()
                    ));
                    for key in public_keys {
                        ui.push_id(key, |ui| {
                            ui.monospace(key);
                            if confirmed(ui, "Revoke device", "Confirm revocation") {
                                action = Some(GroupCommand::RevokeDevice {
                                    public_key: key.clone(),
                                });
                            }
                        });
                    }
                    return;
                }
                View::Loaded(GroupReply::InviteCreated { groups, .. }) => groups,
            };
            self.chat.reconcile(groups);

            if let Some(command) =
                channel_notifications::show(ui, groups, store, self.view.accepts_choices())
            {
                action = Some(command);
            }
            if !self.in_group()
                && groups.iter().any(|group| group.direct.is_some())
                && let Some(command) = direct::show(
                    ui,
                    groups,
                    store,
                    &mut self.chat,
                    runtime,
                    (self.primary, &code),
                    jump,
                )
            {
                action = Some(command);
            }
            self.channels
                .retain(|id, _| groups.iter().any(|g| g.direct.is_none() && &g.id == id));
            for group in groups.iter().filter(|g| self.workspace.matches(&g.id)) {
                ui.push_id(&group.id, |ui| {
                    if jump.is_some_and(|target| target.group(&group.id)) || (details && group.channels.iter().any(|c|self.chat.selected(&c.id))) {
                        ui.scroll_to_cursor(Some(egui::Align::Min));
                    }
                    crate::ui::card(ui,pal.card,pal.border,egui::Margin::same(22),|ui|{
                    ui.set_min_width(ui.available_width());
                    let role = group.members.iter().find(|m| m.code == code).map(|m| m.role);
                    ui.horizontal_wrapped(|ui| {
                        ui.label(heading(&group.name, 22.0, pal.text_bright));
                        if matches!(role, Some(GroupRole::Owner | GroupRole::Moderator))
                            && crate::ui::accent_button(ui,pal,"Invite a friend",36.0)
                                .on_hover_text("Create a one-time invite valid for one hour")
                                .clicked()
                        {
                            action = Some(GroupCommand::CreateInvite {
                                group_id: group.id.clone(),
                                ttl_seconds: 3600,
                            });
                        }
                    });
                    if let View::Loaded(GroupReply::InviteCreated { token, invite_id, .. }) = &self.view
                        && group.invites.iter().any(|invite| invite.id == *invite_id)
                    {
                        crate::ui::card(ui, pal.accent_wash, pal.accent_dim, egui::Margin::same(14), |ui| {
                            ui.horizontal_wrapped(|ui| {
                                if crate::ui::accent_button(ui, pal, "Copy invite", 34.0).clicked() {
                                    ui.ctx().copy_text(token.clone());
                                }
                                ui.label("Send privately to one friend. Copy before refreshing. Expires in one hour.");
                                ui.monospace(invite_id.chars().take(8).collect::<String>());
                            });
                        });
                    }
                    ui.collapsing("Online visibility", |ui| {
                    // Only the server snapshot persists the choice. A failed
                    // write never leaves an optimistic local visibility flag.
                    let mut visible = group.show_presence;
                    if ui.checkbox(&mut visible, "Show me online in this group on this device").changed() {
                        action = Some(GroupCommand::SetPresence {
                            group_id: group.id.clone(),
                            visible,
                            include_voice: None,
                        });
                    }
                    if let Some(mut listed) = group.show_voice
                        && (group.voice_enabled == Some(true) || listed)
                        && ui.checkbox(&mut listed, "Also show my voice channel to group members").changed() {
                            action = Some(GroupCommand::SetPresence {
                                group_id: group.id.clone(), visible: true, include_voice: Some(listed),
                            });
                        }
                    ui.small("Online visibility also applies outside Groups. People in your voice channel can always see you.");
                    });
                    ui.separator();
                    crate::ui::section_label(ui,pal,"Channels",None);
                    ui.spacing_mut().interact_size.y=32.0;
                    for channel in &group.channels {

                        if channel.kind == ChannelKind::Text {
                            ui.push_id(&channel.id, |ui| {
                                if ui.selectable_label(self.chat.selected(&channel.id), channel_chat::channel_label(&channel.name, channel.unread,channel.mentions)).clicked() {
                                    self.chat.focus(&group.id, &channel.id);
                                    ui.scroll_to_rect(egui::Rect::from_min_size(top,egui::Vec2::ZERO),Some(egui::Align::Min));
                                    ui.ctx().request_repaint();
                                }

                            });
                            continue;
                        }
                        if channel.kind != ChannelKind::Voice || group.voice_enabled != Some(true) {
                            ui.label(format!("{:?}   {}", channel.kind, channel.name));
                            continue;
                        }
                        ui.push_id(&channel.id, |ui| {
                            let destination = self.voice.destination(group,channel);
                            let join = ui.add_enabled(
                                voice_allowed && runtime.is_some() && destination != group_voice::Destination::Current && routes.is_some(),
                                egui::Button::new(format!("{} · {}", destination.label(),channel.name)),
                            );
                            if destination != group_voice::Destination::Current
                                || !self.voice.joined_roster(ui, &store.contacts)
                            {
                                for member in group.members.iter().filter(|m| listed_in(m, &channel.id)) {
                                    let label = if member.code == code { "You" } else { store.contacts.name_of(&member.code).unwrap_or(&member.code) };
                                    ui.colored_label(pal.green, format!("In voice: {label}"));
                                }
                            }
                            if join.clicked() {
                                if let (Some(rt), Some(config), Some(routes)) = (runtime, group_config(store), routes.clone()) {
                                    self.voice.join(ui.ctx(), (rt, &mut self.voice_line), config, self.primary, (group, channel), routes);
                                }
                            } else if !voice_allowed {
                                join.on_disabled_hover_text("Leave your current room before joining voice.");
                            } else if destination == group_voice::Destination::Current {
                                join.on_disabled_hover_text("Use Leave voice to disconnect.");
                            } else if routes.is_none() {
                                join.on_disabled_hover_text("Finish audio setup before joining.");
                            } else {
                                join.on_hover_text(if destination == group_voice::Destination::Switch { "Leave the current channel and join muted. If joining fails, you stay disconnected." } else { "Join muted. Leaving Groups ends the call." });
                            }
                        });
                    }
                    ui.separator();
                    members(ui, pal, store, group, groups, &code, &mut action);
                    if matches!(role, Some(GroupRole::Owner | GroupRole::Moderator)) {
                        manage(
                            ui,
                            group,
                            role == Some(GroupRole::Owner),
                            self.channels.entry(group.id.clone()).or_default(),
                            &mut action,
                        );
                    }
                    });
                });
            }
        });
        let now = Instant::now();
        let action = self.view.next(action);
        if action.is_none() {
            let View::Roster { due, .. } = &self.view else {
                return;
            };
            if *due > now {
                ui.ctx().request_repaint_after(*due - now);
                return;
            }
        }
        let (tx, rx) = oneshot::channel();
        let command = match action {
            Some(command) => {
                if !self.view.request(&command, rx) {
                    return;
                }
                command
            }
            None => {
                if !self.view.refresh(now, rx) {
                    return;
                }
                GroupCommand::List
            }
        };
        ui.ctx().request_repaint();
        if matches!(self.binding, Binding::Detached) {
            let (Some(rt), Some(config)) = (runtime, group_config(store)) else {
                self.view.finish(Err(GroupError::Unavailable));
                return;
            };
            let ctx = ui.ctx().clone();
            let session =
                GroupSession::start(rt, config, self.primary, move || ctx.request_repaint());
            self.binding.attach(session);
        }
        if let Binding::Attached(session) = &self.binding
            && session.submit(command, tx).is_err()
        {
            self.binding.retire(&mut self.view);
        }
    }
}

impl Groups {
    /// Typed text stays until the server accepts the command that uses it, so
    /// a refusal never costs a pasted secret. Text typed since is a new entry.
    fn clear_used(&mut self, command: &GroupCommand) {
        let (field, used) = match command {
            GroupCommand::Create { name } => {
                let used = self.name.trim() == name;
                (&mut self.name, used)
            }
            GroupCommand::Block { code } => {
                let used =
                    clarity_protocol::code::normalize(&self.block_code).as_ref() == Some(code);
                (&mut self.block_code, used)
            }
            GroupCommand::Recover { token } => {
                let used = self.recovery.trim() == token;
                (&mut self.recovery, used)
            }
            GroupCommand::LinkDevice { public_key } => {
                let used = group_public_key(&self.device_key)
                    .map(group_creator_key)
                    .as_ref()
                    == Some(public_key);
                (&mut self.device_key, used)
            }
            GroupCommand::Redeem { token } => {
                let used = self.token.trim() == token;
                (&mut self.token, used)
            }
            GroupCommand::CreateChannel { group_id, name, .. }
            | GroupCommand::Rename { group_id, name }
            | GroupCommand::RenameChannel { group_id, name, .. } => {
                let Some(field) = self.channels.get_mut(group_id) else {
                    return;
                };
                let used = field.trim() == name;
                (field, used)
            }
            _ => return,
        };
        if used {
            field.clear();
        }
    }
}

fn block_target(actor: &str, input: &str) -> Option<String> {
    clarity_protocol::code::normalize(input).filter(|target| target != actor)
}

fn confirmed(ui: &mut egui::Ui, label: &str, confirm: &str) -> bool {
    ui.menu_button(label, |ui| {
        let response = ui.button(confirm);
        if response.clicked() {
            ui.close();
        }
        response.clicked()
    })
    .inner
    .unwrap_or(false)
}

fn listed_in(member: &GroupMember, channel: &str) -> bool {
    visible_online(member) && member.voice_channel_id.as_deref() == Some(channel)
}

fn visible_online(member: &GroupMember) -> bool {
    member.online && !member.blocked
}

fn roster_title(members: &[GroupMember]) -> String {
    let count = members
        .iter()
        .filter(|member| visible_online(member))
        .count();
    format!("Members ({}) · {count} online", members.len())
}

fn members(
    ui: &mut egui::Ui,
    pal: &Palette,
    store: &Store,
    group: &GroupSnapshot,
    groups: &[GroupSnapshot],
    actor: &str,
    action: &mut Option<GroupCommand>,
) {
    let role = group
        .members
        .iter()
        .find(|member| member.code == actor)
        .map(|member| member.role);
    let owner = role == Some(GroupRole::Owner);
    let group_id = &group.id;
    let roster = egui::CollapsingHeader::new(roster_title(&group.members)).id_salt("members");
    roster.show(ui, |ui| {
        for member in &group.members {
            let code = &member.code;
            ui.push_id(code, |ui| {
                ui.horizontal_wrapped(|ui| {
                    if let Some(name) = store.contacts.name_of(code) {
                        ui.label(name);
                    }
                    ui.label(format!("{}   {:?}", code, member.role));
                    if visible_online(member) {
                        ui.colored_label(pal.green, "Online");
                    }
                    if code == actor {
                        return;
                    }
                    if direct::can_request(groups, actor, member)
                        && ui.button("Request DM").clicked()
                    {
                        *action = Some(GroupCommand::RequestDirect {
                            group_id: group_id.clone(),
                            code: code.clone(),
                        });
                    }
                    if member.blocked {
                        ui.label("Blocked");
                    } else if confirmed(
                        ui,
                        "Block",
                        &format!("Hide presence and requests both ways with {code}"),
                    ) {
                        *action = Some(GroupCommand::Block { code: code.clone() });
                    }
                    if owner {
                        let (label, role) = if member.role == GroupRole::Moderator {
                            ("Remove moderator", GroupRole::Member)
                        } else {
                            ("Make moderator", GroupRole::Moderator)
                        };
                        if confirmed(ui, label, &format!("{label} for {code}?")) {
                            *action = Some(GroupCommand::SetRole {
                                group_id: group_id.clone(),
                                code: code.clone(),
                                role,
                            });
                        }
                        if confirmed(
                            ui,
                            "Transfer ownership",
                            &format!("Give {code} ownership and lose owner access"),
                        ) {
                            *action = Some(GroupCommand::Transfer {
                                group_id: group_id.clone(),
                                code: code.clone(),
                            });
                        }
                    }
                    if owner
                        || (role == Some(GroupRole::Moderator) && member.role == GroupRole::Member)
                    {
                        if confirmed(ui, "Kick", &format!("Remove {code}")) {
                            *action = Some(GroupCommand::Kick {
                                group_id: group_id.clone(),
                                code: code.clone(),
                            });
                        }
                        if confirmed(ui, "Ban", &format!("Ban {code} from rejoining")) {
                            *action = Some(GroupCommand::Ban {
                                group_id: group_id.clone(),
                                code: code.clone(),
                            });
                        }
                    }
                });
            });
        }
        for code in &group.bans {
            if confirmed(
                ui,
                &format!("Unban {code}"),
                "Allow rejoining by invitation",
            ) {
                *action = Some(GroupCommand::Unban {
                    group_id: group_id.clone(),
                    code: code.clone(),
                });
            }
        }
        if !owner && confirmed(ui, "Leave group", "Leave and require a new invitation") {
            *action = Some(GroupCommand::Leave {
                group_id: group_id.clone(),
            });
        }
    });
}

fn manage(
    ui: &mut egui::Ui,
    group: &GroupSnapshot,
    owner: bool,
    channel: &mut String,
    action: &mut Option<GroupCommand>,
) {
    ui.collapsing("Manage channels and invites", |ui| {
        ui.horizontal_wrapped(|ui| {
            ui.add(
                egui::TextEdit::singleline(channel)
                    .hint_text("New name")
                    .char_limit(48),
            );
            for (label, kind) in [
                ("Add text", ChannelKind::Text),
                ("Add voice", ChannelKind::Voice),
            ] {
                if ui
                    .add_enabled(!channel.trim().is_empty(), egui::Button::new(label))
                    .clicked()
                {
                    *action = Some(GroupCommand::CreateChannel {
                        group_id: group.id.clone(),
                        name: channel.trim().to_owned(),
                        kind,
                    });
                }
            }
        });
        let name = channel.trim();
        if owner {
            ui.horizontal_wrapped(|ui| {
                if ui
                    .add_enabled(!name.is_empty(), egui::Button::new("Rename group"))
                    .clicked()
                {
                    *action = Some(GroupCommand::Rename {
                        group_id: group.id.clone(),
                        name: name.into(),
                    });
                }
                if confirmed(
                    ui,
                    "Delete group",
                    &format!("Permanently delete {}", group.name),
                ) {
                    *action = Some(GroupCommand::Delete {
                        group_id: group.id.clone(),
                    });
                }
            });
        }
        for item in &group.channels {
            ui.push_id(&item.id, |ui| {
                ui.horizontal_wrapped(|ui| {
                    ui.label(format!("{:?}   {}", item.kind, item.name));
                    if ui
                        .add_enabled(!name.is_empty(), egui::Button::new("Rename"))
                        .clicked()
                    {
                        *action = Some(GroupCommand::RenameChannel {
                            group_id: group.id.clone(),
                            channel_id: item.id.clone(),
                            name: name.into(),
                        });
                    }
                    if confirmed(ui, "Delete channel", &format!("Delete {}", item.name)) {
                        *action = Some(GroupCommand::DeleteChannel {
                            group_id: group.id.clone(),
                            channel_id: item.id.clone(),
                        });
                    }
                });
            });
        }
        for invite in &group.invites {
            ui.horizontal_wrapped(|ui| {
                ui.monospace(invite.id.chars().take(8).collect::<String>());
                if ui.button("Revoke").clicked() {
                    *action = Some(GroupCommand::RevokeInvite {
                        group_id: group.id.clone(),
                        invite_id: invite.id.clone(),
                    });
                }
            });
        }
    });
}

fn explanation(error: GroupError) -> &'static str {
    match error {
        GroupError::Invalid => "Check the name or invitation and try again.",
        GroupError::Forbidden => {
            "You don’t have permission to do that. Ask the group owner or server owner for help."
        }
        GroupError::NotFound => "No longer available. Refresh to see your current memberships.",
        GroupError::Conflict => {
            "That change conflicts with the current group. Refresh and check again."
        }
        GroupError::LimitReached => {
            "Limit reached. Check your blocks, memberships or group capacity."
        }
        GroupError::InvalidInvite => "Invitation unavailable. Ask for a fresh invitation.",
        GroupError::Unavailable => {
            "Groups couldn’t connect. Check the server address in Settings, then refresh before trying again."
        }
        GroupError::RateLimited => "Too many requests. Wait a minute and refresh.",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn socket_loss_clears_visible_data_and_discards_pending_results() {
        let mut binding = Binding::default();
        assert!(matches!(binding, Binding::Detached));
        let mut view = View::Loaded(GroupReply::RecoveryIssued {
            token: "sensitive".into(),
        });
        binding.attach(1u32);
        assert!(matches!(binding, Binding::Attached(1)));
        binding.retire(&mut view);
        assert!(matches!(binding, Binding::Detached));
        assert!(matches!(view, View::Failed(GroupError::Unavailable)));
        binding.attach(2);
        let (tx, rx) = oneshot::channel();
        assert!(view.start(&GroupCommand::List, rx));
        binding.retire(&mut view);
        assert!(tx.is_closed());
        assert!(matches!(view, View::Failed(GroupError::Unavailable)));
    }

    #[test]
    fn only_a_read_nobody_asked_for_keeps_the_pickers_usable() {
        let refreshing = |mode| View::Refreshing {
            groups: vec![],
            mode,
            rx: oneshot::channel().1,
        };
        assert!(refreshing(RefreshMode::Timed(None)).accepts_choices());
        assert!(!refreshing(RefreshMode::CheckUnread).accepts_choices());
        assert!(!refreshing(RefreshMode::ReloadLatest).accepts_choices());
        assert!(!View::Initial.accepts_choices());
    }

    #[test]
    fn a_refusal_delivered_before_the_socket_closed_keeps_its_reason() {
        let (tx, rx) = oneshot::channel();
        let mut groups = Groups {
            view: View::Refreshing {
                groups: vec![channel_notifications::tests::group()],
                mode: RefreshMode::Timed(None),
                rx,
            },
            chat: channel_chat::Chat::Open(channel_chat::tests::open()),
            ..Default::default()
        };
        tx.send(Err(GroupError::Forbidden)).unwrap();
        groups.take_reply();
        groups.binding.retire(&mut groups.view);
        assert!(matches!(groups.view, View::Failed(GroupError::Forbidden)));
        assert!(matches!(groups.chat, channel_chat::Chat::Closed));
    }

    #[test]
    fn roster_counts_only_visible_online_members() {
        let entry = |online, blocked| GroupMember {
            code: "clr-ABCD-EFGH".into(),
            role: GroupRole::Member,
            online,
            voice_channel_id: Some("lounge".into()),
            blocked,
        };
        assert_eq!(roster_title(&[]), "Members (0) · 0 online");
        let members = [entry(true, false), entry(false, false), entry(true, true)];
        assert_eq!(roster_title(&members), "Members (3) · 1 online");
        assert!(listed_in(&members[0], "lounge"));
        assert!(!listed_in(&members[0], "study"));
        assert!(!listed_in(&members[1], "lounge"));
        assert!(!listed_in(&members[2], "lounge"));
        assert!(!visible_online(&members[1]));
        assert!(!visible_online(&members[2]));
    }

    #[test]
    fn personal_blocks_use_canonical_codes_and_reject_self() {
        let actor = "clr-ABCD-EFGH";
        assert_eq!(block_target(actor, "abcd efgh"), None);
        assert_eq!(block_target(actor, "bad"), None);
        assert_eq!(
            block_target(actor, "ijkl mnop").as_deref(),
            Some("clr-IJKL-MNOP")
        );
    }

    #[test]
    fn changing_accounts_discards_block_targets_and_results() {
        let mut groups = Groups {
            block_code: "clr-ABCD-EFGH".into(),
            ..Default::default()
        };
        groups.view.start(&GroupCommand::List, oneshot::channel().1);
        groups.complete(Ok(GroupReply::Blocks {
            codes: vec![groups.block_code.clone()],
        }));
        assert!(matches!(
            groups.view,
            View::Loaded(GroupReply::Blocks { .. })
        ));
        groups.select(Some([1; 32]));
        assert!(groups.block_code.is_empty());
        assert!(matches!(groups.view, View::Initial));
    }

    #[test]
    fn recovery_selects_original_account_and_clears_forms_only_for_the_live_request() {
        let mut groups = Groups::default();
        let recovered = || {
            Ok(GroupReply::Recovered {
                public_key: group_creator_key([2; 32]),
            })
        };
        groups.complete(recovered());
        assert!(groups.primary.is_none());
        groups.recovery = "temporary".into();
        groups.view.start(&GroupCommand::List, oneshot::channel().1);
        groups.complete(recovered());
        assert_eq!(groups.primary, Some([2; 32]));
        assert!(groups.recovery.is_empty());
        assert!(matches!(groups.view, View::Initial));
        groups.view.start(&GroupCommand::List, oneshot::channel().1);
        groups.complete(Ok(GroupReply::Recovered {
            public_key: "invalid".into(),
        }));
        assert!(matches!(groups.view, View::Failed(GroupError::Invalid)));
        assert_eq!(groups.primary, Some([2; 32]));
    }

    #[test]
    fn closing_recovery_drops_the_single_use_code() {
        let mut groups = Groups::default();
        groups.view.start(&GroupCommand::List, oneshot::channel().1);
        groups.complete(Ok(GroupReply::RecoveryIssued {
            token: "temporary".into(),
        }));
        assert!(matches!(
            groups.view,
            View::Loaded(GroupReply::RecoveryIssued { .. })
        ));
        groups.hide();
        assert!(matches!(groups.view, View::Initial));
    }

    #[test]
    fn switching_account_retires_requests_and_navigation_preserves_only_the_selection() {
        let mut groups = Groups::default();
        let (tx, rx) = oneshot::channel();
        groups.view.start(&GroupCommand::List, rx);
        groups.select(Some([1; 32]));
        assert!(tx.is_closed());
        groups.token = "sensitive".into();
        groups.hide();
        assert_eq!(groups.primary, Some([1; 32]));
        assert!(groups.token.is_empty());
        groups.select(None);
        assert!(groups.primary.is_none());
        assert!(matches!(groups.view, View::Initial));
    }

    #[test]
    fn only_one_request_at_a_time_and_retiring_the_view_discards_its_reply() {
        let mut view = View::default();
        let (sender, rx) = oneshot::channel();
        assert!(view.start(&GroupCommand::List, rx));
        assert!(!view.start(&GroupCommand::List, oneshot::channel().1));
        drop(view);
        assert!(sender.send(Err(GroupError::Unavailable)).is_err());
    }

    #[test]
    fn only_rosters_refresh_and_retired_requests_cannot_replace_a_new_account() {
        let mut view = View::default();
        let now = Instant::now();
        let later = now + Duration::from_secs(30);
        let snapshot = || Ok(GroupReply::Snapshot { groups: vec![] });
        assert!(!view.refresh(later, oneshot::channel().1));
        view.start(&GroupCommand::List, oneshot::channel().1);
        view.update_roster(vec![]);
        assert!(matches!(view, View::Waiting(..)));
        view.finish_at(snapshot(), now);
        view.update_roster(vec![]);
        assert!(matches!(view,View::Roster{due,..} if due==later));
        assert!(!view.refresh(now, oneshot::channel().1));
        assert!(view.refresh(later, oneshot::channel().1));
        assert!(!view.start(&GroupCommand::List, oneshot::channel().1));
        assert!(!view.refresh(later, oneshot::channel().1));
        view.finish_at(snapshot(), later);
        assert!(!view.refresh(later, oneshot::channel().1));
        let (tx, rx) = oneshot::channel();
        assert!(view.refresh(later + Duration::from_secs(30), rx));
        let mut groups = Groups {
            view,
            ..Default::default()
        };
        groups.select(Some([2; 32]));
        assert!(tx.send(snapshot()).is_err());
        assert!(matches!(groups.view, View::Initial));
        let mut view = View::Loaded(GroupReply::RecoveryIssued {
            token: "secret".into(),
        });
        assert!(!view.refresh(later, oneshot::channel().1));
        view.start(&GroupCommand::List, oneshot::channel().1);
        view.finish_at(snapshot(), now);
        assert!(view.refresh(later, oneshot::channel().1));
        view.finish_at(Ok(GroupReply::Blocks { codes: vec![] }), later);
        assert!(matches!(view, View::Failed(GroupError::Invalid)));
        view.start(&GroupCommand::List, oneshot::channel().1);
        view.finish_at(snapshot(), now);
        assert!(view.refresh(later, oneshot::channel().1));
        view.finish_at(Err(GroupError::Forbidden), later);
        assert!(matches!(view, View::Failed(GroupError::Forbidden)));
    }

    #[test]
    fn a_busy_timed_refresh_keeps_the_roster_but_a_user_request_reports_it() {
        let now = Instant::now();
        let roster = || View::Roster {
            groups: vec![channel_notifications::tests::group()],
            due: now,
            held: None,
        };
        for error in [GroupError::Unavailable, GroupError::RateLimited] {
            let mut view = roster();
            assert!(view.refresh(now, oneshot::channel().1));
            view.finish_at(Err(error), now);
            assert!(
                matches!(&view, View::Roster { groups, due, .. } if groups.len() == 1 && *due > now)
            );
            let mut view = roster();
            assert!(view.request(&GroupCommand::List, oneshot::channel().1));
            view.finish_at(Err(error), now);
            assert!(matches!(view, View::Failed(e) if e == error));
        }
    }

    #[test]
    fn a_command_chosen_during_a_timed_refresh_waits_for_the_roster() {
        let now = Instant::now();
        let roster = || View::Roster {
            groups: vec![],
            due: now,
            held: None,
        };
        let leave = |id: &str| {
            Some(GroupCommand::Leave {
                group_id: id.into(),
            })
        };
        for reply in [
            Ok(GroupReply::Snapshot { groups: vec![] }),
            Err(GroupError::Unavailable),
        ] {
            let mut view = roster();
            assert_eq!(view.next(leave("a")), leave("a"));
            view.refresh(now, oneshot::channel().1);
            assert_eq!(view.next(leave("a")), None);
            assert_eq!(view.next(leave("b")), None);
            assert_eq!(view.next(None), None);
            view.update_roster(vec![]);
            view.finish_at(reply, now);
            assert_eq!(view.next(None), leave("b"));
            assert_eq!(view.next(None), None);
        }
        let mut view = roster();
        view.refresh(now, oneshot::channel().1);
        view.next(leave("a"));
        view.finish_at(Err(GroupError::Forbidden), now);
        assert_eq!(view.next(None), None);
        view.finish_at(Ok(GroupReply::Snapshot { groups: vec![] }), now);
        assert_eq!(view.next(None), None);
    }

    #[test]
    fn typed_text_clears_only_for_the_command_that_used_it() {
        let key = group_creator_key([7; 32]);
        let mut groups = Groups {
            name: " Friends ".into(),
            token: " invite ".into(),
            recovery: "secret".into(),
            block_code: "clr-abcd-efgh".into(),
            device_key: key.clone(),
            ..Default::default()
        };
        groups.channels.insert("g".into(), "general".into());
        groups.clear_used(&GroupCommand::List);
        let redeem = |token: &str| GroupCommand::Redeem {
            token: token.into(),
        };
        groups.clear_used(&redeem("older"));
        assert_eq!(groups.token, " invite ");
        groups.clear_used(&redeem("invite"));
        assert_eq!(groups.token, "");
        assert_eq!(groups.recovery, "secret");
        assert_eq!(groups.name, " Friends ");
        groups.clear_used(&GroupCommand::Create {
            name: "Friends".into(),
        });
        groups.clear_used(&GroupCommand::Recover {
            token: "secret".into(),
        });
        let code = clarity_protocol::code::normalize(&groups.block_code).unwrap();
        groups.clear_used(&GroupCommand::Block { code });
        groups.clear_used(&GroupCommand::LinkDevice { public_key: key });
        groups.clear_used(&GroupCommand::CreateChannel {
            group_id: "g".into(),
            name: "general".into(),
            kind: ChannelKind::Text,
        });
        for field in [
            &groups.name,
            &groups.recovery,
            &groups.block_code,
            &groups.device_key,
            &groups.channels["g"],
        ] {
            assert_eq!(field, "");
        }
        let (group_id, name) = ("g".to_owned(), "study".to_owned());
        for command in [
            GroupCommand::Rename {
                group_id: group_id.clone(),
                name: name.clone(),
            },
            GroupCommand::RenameChannel {
                group_id: group_id.clone(),
                channel_id: "c".into(),
                name: name.clone(),
            },
        ] {
            groups.channels.insert(group_id.clone(), name.clone());
            groups.clear_used(&command);
            assert_eq!(groups.channels["g"], "");
        }
    }

    #[test]
    fn a_refused_form_keeps_its_text_and_an_accepted_one_clears_it() {
        let mut groups = Groups {
            token: "invite".into(),
            ..Default::default()
        };
        let redeem = GroupCommand::Redeem {
            token: "invite".into(),
        };
        for error in [GroupError::RateLimited, GroupError::NotFound] {
            assert!(groups.view.request(&redeem, oneshot::channel().1));
            groups.complete(Err(error));
            assert_eq!(groups.token, "invite");
        }
        assert!(groups.view.request(&redeem, oneshot::channel().1));
        groups.complete(Ok(GroupReply::Snapshot { groups: vec![] }));
        assert_eq!(groups.token, "");
    }

    #[test]
    fn an_open_chat_survives_commands_until_a_snapshot_or_denial_retires_it() {
        let groups = vec![channel_notifications::tests::group()];
        let snapshot = |groups: &[GroupSnapshot]| {
            Ok(GroupReply::Snapshot {
                groups: groups.to_vec(),
            })
        };
        let open = || {
            let mut desktop = Groups::default();
            desktop
                .view
                .start(&GroupCommand::List, oneshot::channel().1);
            desktop.complete(snapshot(&groups));
            desktop.chat.toggle("g", "c");
            desktop
        };
        for reply in [
            snapshot(&groups),
            Ok(GroupReply::InviteCreated {
                groups: groups.clone(),
                token: "secret".into(),
                invite_id: "invite".into(),
            }),
            Ok(GroupReply::Blocks { codes: vec![] }),
            Err(GroupError::Conflict),
            Err(GroupError::Forbidden),
            Err(GroupError::RateLimited),
        ] {
            let mut desktop = open();
            assert!(
                desktop
                    .view
                    .start(&GroupCommand::ListBlocks, oneshot::channel().1)
            );
            desktop.complete(reply);
            assert!(desktop.chat.selected("c"));
            assert!(
                desktop
                    .view
                    .start(&GroupCommand::List, oneshot::channel().1)
            );
            desktop.complete(snapshot(&[]));
            assert!(!desktop.chat.selected("c"));
        }
        let mut desktop = open();
        desktop
            .view
            .request(&GroupCommand::List, oneshot::channel().1);
        desktop.complete(Err(GroupError::Forbidden));
        assert!(!desktop.chat.selected("c"));
        // After a lost socket, the list the user asks for finds the denial.
        let mut desktop = open();
        desktop.binding.retire(&mut desktop.view);
        assert!(desktop.chat.selected("c"));
        desktop
            .view
            .request(&GroupCommand::List, oneshot::channel().1);
        desktop.complete(Err(GroupError::Forbidden));
        assert!(!desktop.chat.selected("c"));
        // A block made in between is still new to the chat afterwards.
        let mut desktop = open();
        desktop
            .view
            .start(&GroupCommand::List, oneshot::channel().1);
        desktop.complete(Ok(GroupReply::Blocks { codes: vec![] }));
        let mut blocked = groups.clone();
        blocked[0].members.push(GroupMember {
            code: "clr-ABCD-EFGH".into(),
            role: GroupRole::Member,
            online: false,
            voice_channel_id: None,
            blocked: true,
        });
        desktop
            .view
            .start(&GroupCommand::List, oneshot::channel().1);
        desktop.complete(snapshot(&blocked));
        assert!(!desktop.chat.selected("c"));
    }

    #[test]
    fn roster_loss_clears_invite_and_updates_a_pending_refresh() {
        let mut group = channel_notifications::tests::group();
        group.invites.push(clarity_protocol::GroupInvite {
            id: "invite".into(),
            expires_at: 123,
        });
        let mut view = View::Loaded(GroupReply::InviteCreated {
            groups: vec![group.clone()],
            token: "secret".into(),
            invite_id: "invite".into(),
        });
        group.name = "updated".into();
        view.update_roster(vec![group.clone()]);
        assert!(
            matches!(&view, View::Loaded(GroupReply::InviteCreated { groups, .. }) if groups[0].name == "updated")
        );
        group.invites.clear();
        view.update_roster(vec![group]);
        assert!(matches!(&view, View::Roster { groups, .. } if groups.len() == 1));
        assert!(view.await_snapshot(oneshot::channel().1));
        view.update_roster(vec![]);
        assert!(matches!(view, View::Refreshing { groups, .. } if groups.is_empty()));
    }

    #[test]
    fn failed_requests_can_refresh_and_loaded_views_accept_new_commands() {
        let mut view = View::default();
        view.finish(Err(GroupError::Unavailable));
        assert!(matches!(view, View::Initial));
        assert!(view.start(&GroupCommand::List, oneshot::channel().1));
        view.finish(Err(GroupError::Forbidden));
        assert!(matches!(view, View::Failed(GroupError::Forbidden)));
        assert!(view.start(&GroupCommand::List, oneshot::channel().1));
        view.finish(Ok(GroupReply::Snapshot { groups: vec![] }));
        assert!(matches!(view, View::Roster { .. }));
        assert!(view.start(&GroupCommand::List, oneshot::channel().1));
    }
}
