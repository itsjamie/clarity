//! Clarity desktop — a native egui client shell for the Clarity Share design.
//!
//! This renders the design's window chrome, sidebar, and screens. Screen
//! content is presentational for now; the Room view is the seam where the real
//! `clarity-client` sessions and live video will attach.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod capture;
mod chrome;
mod downloads;
mod group_notice;
mod groups;
mod host;
mod presence;
mod presenter;
#[cfg(windows)]
mod quick_share;
mod room;
mod screens;
#[cfg(windows)]
mod sound_check;
#[cfg(windows)]
mod source_picker;
#[cfg(windows)]
mod startup;
mod state;
#[cfg(windows)]
mod talk_windows;
mod theme;
#[cfg(windows)]
mod tray;
mod ui;
mod viewer;
mod watch;

use std::sync::Arc;

use clarity_client::signaling::SessionIdentity;
use clarity_protocol::RoomAccessPolicy;
use eframe::egui;
use state::{
    AppState, Mode, Overlay, PresenceLinkState, RoomAccess, Screen, Session, SessionStart,
};
use theme::Palette;

/// Screenshot controls, sample identities and automatic session startup
/// belong only to debug builds. Normal desktop and CLI options are separate.
fn development_env(name: &str) -> Option<std::ffi::OsString> {
    #[cfg(debug_assertions)]
    {
        std::env::var_os(name)
    }
    #[cfg(not(debug_assertions))]
    {
        let _ = name;
        None
    }
}

#[test]
fn development_env_is_disabled_without_debug_assertions() {
    assert_eq!(
        development_env("PATH").is_some(),
        cfg!(debug_assertions) && std::env::var_os("PATH").is_some()
    );
}

struct StartupError(String);

impl eframe::App for StartupError {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        ui.heading("Clarity could not open your local profile");
        ui.label(&self.0);
        ui.label("Check the account and folder permissions before reopening Clarity. Keep the original identity file.");
        if ui.button("Close").clicked() {
            ui.ctx().send_viewport_cmd(egui::ViewportCommand::Close);
        }
    }
}

fn main() -> eframe::Result<()> {
    let mut store = match clarity_identity::Store::open() {
        Ok(store) => store,
        Err(error) => {
            eprintln!("clarity: {error}");
            return eframe::run_native(
                "Clarity",
                eframe::NativeOptions::default(),
                Box::new(move |_| Ok(Box::new(StartupError(error.to_string())))),
            );
        }
    };
    if crate::development_env("CLARITY_SEED_DEMO").is_some() {
        seed_demo(&mut store);
    }
    let background = cfg!(windows)
        && store.identity.is_some()
        && std::env::args_os().any(|arg| arg == "--background");
    let icon = egui_extras::image::load_svg_bytes(
        include_bytes!("../assets/clarity-logo.svg"),
        &Default::default(),
    )
    .expect("bundled Clarity logo");
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_icon(egui::IconData {
                width: icon.width() as u32,
                height: icon.height() as u32,
                rgba: icon
                    .pixels
                    .iter()
                    .flat_map(|c| c.to_srgba_unmultiplied())
                    .collect(),
            })
            .with_inner_size([1360.0, 872.0])
            .with_min_inner_size([1040.0, 680.0])
            .with_decorations(false)
            .with_transparent(true)
            .with_active(!background)
            .with_title("Clarity"),
        ..Default::default()
    };
    let result = eframe::run_native(
        "Clarity",
        options,
        Box::new(move |cc| {
            theme::install_fonts(&cc.egui_ctx);
            egui_extras::install_image_loaders(&cc.egui_ctx);
            configure_style(&cc.egui_ctx, &Palette::clarity());
            let mut state = AppState::new(store);
            if crate::development_env("CLARITY_SEED_DEMO").is_some() {
                seed_demo_presence(&mut state);
            }
            // Dev/screenshot aid: auto-join a room by URL on launch.
            if let Some(url) = crate::development_env("CLARITY_VIEW_URL") {
                state.join_room(url.to_string_lossy().into_owned());
            }
            // Dev/screenshot aid: open a room sharing a synthetic source on
            // launch (the link reads the same env to pick the source).
            if crate::development_env("CLARITY_PRESENT_SYNTHETIC").is_some()
                && state.store.identity.is_some()
            {
                state.open_room();
            }
            let mut app = ClarityApp::new(state);
            #[cfg(windows)]
            if background {
                tray::pump(&mut app.state, &mut app.groups, &cc.egui_ctx);
                if app.state.tray.available() {
                    cc.egui_ctx
                        .send_viewport_cmd(egui::ViewportCommand::Visible(false));
                }
            }
            if let Some(scene) = crate::development_env("CLARITY_SEED_PRESENT") {
                app.seed_demo_presenter(&cc.egui_ctx, &scene.to_string_lossy());
            }
            if let Some(scene) = crate::development_env("CLARITY_SEED_WATCH") {
                seed_demo_viewer(&mut app.state, &scene.to_string_lossy());
            }
            // Last, so a scene can place overlays and tabs over seeded state.
            if let Some(scene) = crate::development_env("CLARITY_SCENE") {
                let spec = scene.to_string_lossy();
                app.state.apply_scene(if spec == "groups.empty" {
                    "groups"
                } else {
                    &spec
                });
                if app.offline_mode()
                    && crate::development_env("CLARITY_SEED_DEMO").is_some()
                    && let Some(identity) = &app.state.store.identity
                    && (scene == "groups" || scene == "groups.empty")
                {
                    app.groups
                        .seed_preview(identity.friend_code(), scene == "groups");
                }
            }
            Ok(Box::new(app))
        }),
    );
    // Once the app and its runtime are gone, no call can start new media.
    if !clarity_client::drain_teardowns(std::time::Duration::from_secs(10)) {
        eprintln!("Clarity timed out waiting for media shutdown");
    }
    result
}

struct ClarityApp {
    pal: Palette,
    state: AppState,
    capture: capture::Capture,
    /// One runtime shared by the presence and session connections, created on
    /// first async need.
    runtime: Option<tokio::runtime::Runtime>,
    presence: Option<presence::PresenceLink>,
    presence_binding: presence::Binding,
    groups: groups::Groups,
}

impl ClarityApp {
    fn new(state: AppState) -> Self {
        Self {
            pal: Palette::clarity(),
            state,
            capture: capture::Capture::from_env(),
            runtime: None,
            presence: None,
            presence_binding: presence::Binding::default(),
            groups: groups::Groups::default(),
        }
    }

    /// A handle to the shared runtime, created on first use. `None` only if the
    /// runtime could not be built.
    fn runtime(&mut self) -> Option<tokio::runtime::Handle> {
        if self.runtime.is_none() {
            self.runtime = tokio::runtime::Builder::new_multi_thread()
                .worker_threads(1)
                .enable_all()
                .build()
                .ok();
        }
        self.runtime.as_ref().map(|rt| rt.handle().clone())
    }

    /// Screenshot mode renders a static frame, so it must not open network
    /// connections.
    fn offline_mode(&self) -> bool {
        crate::development_env("CLARITY_SHOT").is_some()
    }

    /// Starts the presence connection once an identity exists — and again
    /// whenever the server address or identity changes — and keeps its subscription and
    /// the presence view current.
    fn drive_presence(&mut self, ctx: &egui::Context) {
        if self.offline_mode() {
            return;
        }
        let server = &self.state.store.settings.signaling_server;
        if self
            .presence_binding
            .update(server, self.state.store.identity.as_ref())
        {
            self.presence = None;
            self.groups = groups::Groups::default();
            self.state.presence_view = state::PresenceView::default();
            if self.state.store.identity.is_some()
                && let Some(handle) = self.runtime()
            {
                self.presence = presence::PresenceLink::start(&handle, ctx, &self.state.store);
                self.state.presence_view.link = match self.presence {
                    Some(_) => PresenceLinkState::Running(
                        clarity_client::presence::PresenceState::Connecting,
                    ),
                    None => PresenceLinkState::InvalidServer,
                };
            }
        }
        if let Some(link) = &mut self.presence {
            link.pump(&mut self.state.presence_view, |_code, _room| {
                #[cfg(windows)]
                if self.state.store.settings.notify_favorites
                    && self
                        .state
                        .store
                        .settings
                        .favorites
                        .iter()
                        .any(|p| p == _code)
                    && let Some(name) = self.state.store.contacts.name_of(_code)
                {
                    self.state.tray.friend_live(name, _code, _room);
                }
            });
            link.sync(presence::contact_codes(&self.state.store));
        }
        self.confirm_seen_contacts();
        self.expire_invites();
    }

    /// Marks pending contacts confirmed once presence reveals them. The server
    /// only reveals a friend when the pair is mutual, so a sighting is the
    /// confirmation the contact file is waiting for (the web client does the
    /// same in `confirmSeenContacts`).
    fn confirm_seen_contacts(&mut self) {
        let mut confirmed_any = false;
        for code in self.state.presence_view.friends.keys() {
            let pending = self
                .state
                .store
                .contacts
                .iter()
                .any(|contact| contact.code == *code && contact.pending);
            if pending {
                self.state.store.contacts.confirm(code);
                confirmed_any = true;
            }
        }
        if confirmed_any {
            let _ = self.state.store.persist_contacts();
        }
    }

    /// Drops pending invites that have aged out. The next frame's
    /// [`presence::PresenceLink::sync`] sees the smaller contact set and
    /// resubscribes, which withdraws the request server-side; the web client
    /// sweeps on the same TTL.
    fn expire_invites(&mut self) {
        if self.state.store.contacts.expire_invites() {
            let _ = self.state.store.persist_contacts();
        }
    }

    /// Starts the session the UI asked for, pumps the live one, keeps the
    /// overlay consistent with it, and announces a hosted room to friends.
    fn drive_session(&mut self, ctx: &egui::Context, frame: &eframe::Frame) {
        let offline = self.offline_mode();
        match self.state.pending_start.take() {
            // Screenshot mode must not open network connections, except to
            // join a room explicitly named for a live capture.
            Some(SessionStart::Open) if !offline => self.open_room(ctx, None),
            Some(SessionStart::Join(url))
                if !offline || crate::development_env("CLARITY_VIEW_URL").is_some() =>
            {
                self.join_room(ctx, frame, &url);
            }
            _ => {}
        }
        match &mut self.state.session {
            Session::Hosting { link, view } => {
                #[cfg(windows)]
                {
                    link.notify_first_frame = self.state.store.settings.notify_first_frame;
                }
                link.pump(ctx, view);
            }
            Session::Watching { link, view } => link.pump(ctx, view),
            Session::None => {}
        }
        if !offline {
            self.state.reconcile_overlay();
            self.announce_hosting();
        }
    }

    /// Manual rooms use the create dialog. Quick Share starts its chosen source
    /// immediately with the link access advertised in Settings.
    fn open_room(&mut self, ctx: &egui::Context, initial: Option<presenter::Source>) {
        if state::decide(self.state.session.role(), state::Start::Open) == state::Decision::Refuse {
            return;
        }
        let Some(handle) = self.runtime() else {
            return;
        };
        let mut config = presenter::PresenterConfig::from_settings(&self.state.store.settings);
        #[cfg(windows)]
        if initial.is_none() {
            config.audio_scope = self.state.room_audio.clone();
        }
        config.expires_in_seconds = self.state.new_room_expiry.seconds();
        config.display_name = self
            .state
            .store
            .identity
            .as_ref()
            .map(|identity| identity.display_name().to_owned());
        let access = if initial.is_some() {
            RoomAccess::AnyoneWithLink
        } else {
            if self.state.store.settings.room_access != self.state.new_room_access {
                self.state.store.settings.room_access = self.state.new_room_access;
                let _ = self.state.store.persist_settings();
            }
            self.state.new_room_access
        };
        match access {
            RoomAccess::AnyoneWithLink => {
                config.access_policy = RoomAccessPolicy::Public;
                config.auto_approve = true;
            }
            RoomAccess::AskFirst => {
                config.access_policy = RoomAccessPolicy::ApprovalRequired;
                config.auto_approve = false;
            }
            RoomAccess::FriendsOnly => {
                config.access_policy = RoomAccessPolicy::FriendsOnly;
                config.auto_approve = true;
                config.allowed_friend_codes = self
                    .state
                    .store
                    .contacts
                    .active()
                    .map(|contact| contact.code.clone())
                    .collect();
            }
        }
        config.initial_source = initial;
        if crate::development_env("CLARITY_PRESENT_SYNTHETIC").is_some() {
            config.initial_source = Some(presenter::Source::Synthetic);
        }
        self.groups.hide();
        self.state.set_session(Session::None);
        let view = host::PresenterView::creating(presenter::bitrate_for(config.profile));
        let link = presenter::PresenterLink::start(&handle, ctx, config);
        #[cfg(windows)]
        let link = {
            let mut link = link;
            link.copy_on_live = initial.is_some();
            link
        };
        self.state.set_session(Session::Hosting { link, view });
    }

    /// Joins the room at `url`, leaving any room being watched first.
    fn join_room(&mut self, ctx: &egui::Context, frame: &eframe::Frame, url: &str) {
        if state::decide(self.state.session.role(), state::Start::Join(url))
            != state::Decision::Proceed
        {
            return;
        }
        let Some(handle) = self.runtime() else {
            return;
        };
        let config = viewer::ViewerConfig {
            display_name: self
                .state
                .store
                .identity
                .as_ref()
                .map(|identity| identity.display_name().to_owned()),
            identity: session_identity(&self.state.store),
            force_relay: self.state.store.settings.always_relay,
        };
        self.groups.hide();
        self.state.set_session(Session::None);
        let view = watch::ViewerView::joining(url);
        let link = viewer::ViewerLink::start(&handle, ctx, url, config, native_handle(frame));
        self.state.set_session(Session::Watching { link, view });
    }

    /// Announces the hosted room to presence once it opens (and withdraws it
    /// when it ends or the session goes), so mutually-added friends see it
    /// live. The server tracks the announced room's viewer count and sharing
    /// state itself afterwards.
    fn announce_hosting(&mut self) {
        let Some(presence) = &mut self.presence else {
            return;
        };
        let hosting = match &self.state.session {
            Session::Hosting { link, view }
                if self.presence_binding.accepts_room(link.server.as_deref()) =>
            {
                view.open().map(|open| (view, open))
            }
            _ => None,
        };
        let wanted = hosting.map(|(_, open)| open.room_id.as_str());
        if presence.announced() == wanted {
            return;
        }
        presence.announce(hosting.map(|(view, open)| {
            clarity_client::presence::HostingAnnouncement {
                room: clarity_protocol::HostedRoom {
                    room_id: open.room_id.clone(),
                    viewer_url: open.viewer_url.clone(),
                    viewer_count: view.connected_viewers() as u32,
                    sharing_state: open.share.sharing(),
                },
                presenter_secret: open.presenter_secret.clone(),
            }
        }));
    }

    /// Injects a presenter session for demo screenshots of the Room
    /// (`CLARITY_SEED_PRESENT`), without a running server. The value picks
    /// the phase: `idle`, `picking`, `closing`, `ended`, `failed`, or
    /// anything else for a live share.
    fn seed_demo_presenter(&mut self, ctx: &egui::Context, scene: &str) {
        let Some(handle) = self.runtime() else {
            return;
        };
        let profile = self.state.store.settings.capture_profile;
        let link = presenter::PresenterLink::detached(&handle, ctx, profile);
        let view = demo_presenter_view(scene);
        self.state.set_session(Session::Hosting { link, view });
        self.state.go(Screen::Room);
    }
}

impl eframe::App for ClarityApp {
    fn clear_color(&self, _visuals: &egui::Visuals) -> [f32; 4] {
        // Transparent so the rounded window corners read against the desktop.
        [0.0, 0.0, 0.0, 0.0]
    }

    fn logic(&mut self, ctx: &egui::Context, frame: &mut eframe::Frame) {
        self.drive_presence(ctx);
        if !self.offline_mode()
            && let Some(rt) = self.runtime.as_ref()
        {
            self.groups.load_icons(
                ctx,
                &self.state.store,
                rt.handle(),
                self.state.on_screen(Screen::Home),
            );
        }
        if !matches!(
            self.state.mode,
            Mode::Main {
                screen: Screen::Groups
            }
        ) {
            self.groups.hide();
        } else {
            self.groups.logic(
                ctx,
                matches!(self.state.overlay, Overlay::None)
                    && matches!(self.state.session, Session::None)
                    && !self.offline_mode(),
            );
        }
        self.drive_session(ctx, frame);
        // Apply a queued Pause before polling unread changes on this frame.
        #[cfg(windows)]
        tray::pump(&mut self.state, &mut self.groups, ctx);
        if !self.offline_mode()
            && let Some(rt) = self.runtime.as_ref()
            && self
                .groups
                .check_alerts(ctx, &self.state.store, rt.handle())
        {
            #[cfg(windows)]
            self.state.tray.notify(group_notice::MESSAGE.into());
            #[cfg(target_os = "linux")]
            rt.spawn(group_notice::send());
        }
        #[cfg(windows)]
        {
            let enabled = self.state.store.settings.quick_share
                && !self.offline_mode()
                && matches!(self.state.mode, Mode::Main { .. });
            if enabled {
                static WARM: std::sync::Once = std::sync::Once::new();
                WARM.call_once(|| {
                    let _ = std::thread::Builder::new()
                        .name("clarity-warmup".into())
                        .spawn(clarity_client::ensure_gstreamer);
                });
            }
            let active = self
                .state
                .session
                .hosting()
                .and_then(|view| view.open())
                .filter(|open| {
                    enabled
                        && !open.closing
                        && open.share.sharing() != clarity_protocol::SharingState::Idle
                })
                .map(|open| open.room_id.as_str());
            if self.state.stop_hotkey.stop_requested(active, ctx) {
                self.state.stop_share();
                return;
            }
            if let Some(foreground) =
                self.state
                    .quick_hotkey
                    .poll(enabled, &self.state.store.settings, ctx)
                && matches!(self.state.overlay, Overlay::None)
            {
                match &mut self.state.session {
                    Session::Hosting { view, link } if view.running() => {
                        if !link.copy_on_live
                            && let Some(open) = view.open()
                            && !open.closing
                        {
                            link.copy(&open.viewer_url, view.sharing());
                            ctx.request_repaint();
                        }
                    }
                    Session::Watching { view, .. } if !view.ended() => {}
                    _ => {
                        self.state.go(Screen::Room);
                        match quick_share::resolve(
                            &self.state.store.settings.quick_source,
                            foreground,
                        ) {
                            Some((target, label)) => {
                                self.open_room(
                                    ctx,
                                    Some(presenter::Source::Target {
                                        target,
                                        tone_map: self.state.store.settings.hdr_tone_mapping,
                                    }),
                                );
                                if let Session::Hosting { link, .. } = &mut self.state.session {
                                    link.source_label = label;
                                }
                            }
                            None => {
                                self.state.go(Screen::Settings);
                                self.state.quick_error = Some(
                                    "Source unavailable. Choose a Quick Share source before sharing.".into()
                                );
                                tray::show(ctx);
                            }
                        }
                    }
                }
            }
        }
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        handle_shortcuts(&ctx, &mut self.state);

        // While native video plays, the viewer stage is a transparent hole the
        // subsurface below shows through; everything opaque must paint around
        // it. The rect is last frame's layout, which only lags during a resize.
        let hole = self
            .state
            .session
            .watching()
            .filter(|view| view.native_video && self.state.on_screen(Screen::Room))
            .and_then(|view| view.stage_rect);

        // Rounded window body painted behind the panels.
        let painter = ctx.layer_painter(egui::LayerId::background());
        match hole {
            Some(hole) => {
                // Four rects can't round corners, so the body loses its corner
                // rounding while a native room is on screen — acceptable.
                crate::ui::fill_around(&painter, ui.max_rect(), hole, self.pal.window);
                painter.rect_stroke(
                    ui.max_rect(),
                    egui::CornerRadius::same(12),
                    egui::Stroke::new(1.0_f32, self.pal.border),
                    egui::StrokeKind::Inside,
                );
            }
            None => {
                painter.rect(
                    ui.max_rect(),
                    egui::CornerRadius::same(12),
                    self.pal.window,
                    egui::Stroke::new(1.0_f32, self.pal.border),
                    egui::StrokeKind::Inside,
                );
            }
        }

        chrome::title_bar(ui, &self.pal, &mut self.state);

        let jump = if self.state.shows_sidebar() {
            chrome::sidebar(ui, &self.pal, &mut self.state, &mut self.groups)
        } else {
            None
        };

        // With a hole, nothing opaque may cover the stage: the room's own
        // panels fill themselves, and `viewer_stage` covers the rest.
        let central_frame = if hole.is_some() {
            egui::Frame::NONE
        } else {
            egui::Frame::NONE.fill(self.pal.window)
        };
        egui::CentralPanel::default()
            .frame(central_frame)
            .show(ui, |ui| match self.state.mode {
                Mode::FirstRun { .. } => screens::onboarding(ui, &self.pal, &mut self.state),
                Mode::Main { screen } => match screen {
                    Screen::Home => screens::home(ui, &self.pal, &mut self.state),
                    Screen::Room => room::view(ui, &self.pal, &mut self.state),
                    Screen::Friends => screens::friends(ui, &self.pal, &mut self.state),
                    Screen::Groups => {
                        let runtime = self
                            .runtime
                            .as_ref()
                            .filter(|_| !self.offline_mode())
                            .map(|rt| rt.handle());
                        let key = egui::Id::new("quick-reactions");
                        let prefs = self.state.store.settings.quick_reactions;
                        ui.data_mut(|d| d.insert_temp(key, prefs));
                        self.groups.show(
                            ui,
                            &self.pal,
                            &self.state.store,
                            runtime,
                            matches!(self.state.session, Session::None),
                            jump.as_ref(),
                        );
                        if let Some(next) = ui.data(|d| d.get_temp::<[bool; 5]>(key))
                            && next != prefs
                        {
                            self.state.store.settings.quick_reactions = next;
                            if self.state.store.persist_settings().is_err() {
                                ui.label("Could not save quick reactions.");
                            }
                        }
                    }
                    Screen::Settings => screens::settings(ui, &self.pal, &mut self.state),
                },
            });

        if let Session::Watching { link, .. } = &self.state.session {
            link.sync_stage(hole);
        }

        match &self.state.overlay {
            Overlay::None => {}
            Overlay::Palette { .. } => screens::command_palette(&ctx, &self.pal, &mut self.state),
            Overlay::Create { .. } => screens::create_room_modal(&ctx, &self.pal, &mut self.state),
            Overlay::Join { .. } => screens::join_room_modal(&ctx, &self.pal, &mut self.state),
            Overlay::Busy(_) => screens::busy_modal(&ctx, &self.pal, &mut self.state),
            #[cfg(windows)]
            Overlay::SourcePicker(_) => {
                source_picker::source_picker_modal(&ctx, &self.pal, &mut self.state);
            }
        }

        self.capture.tick(&ctx);
    }
}

/// Proof material for identity-checked (friends-only) rooms, from the local
/// identity. `None` before onboarding.
fn session_identity(store: &clarity_identity::Store) -> Option<SessionIdentity> {
    let identity = store.identity.as_ref()?;
    let signer = identity.clone();
    Some(SessionIdentity {
        public_key: identity.public_key().to_vec(),
        sign: Arc::new(move |message: &[u8]| signer.sign(message)),
    })
}

/// Populates an empty store with a demo identity and a couple of pending
/// contacts, for screenshots and manual testing (`CLARITY_SEED_DEMO=1`). A
/// no-op once an identity exists.
fn seed_demo(store: &mut clarity_identity::Store) {
    if store.identity.is_some() {
        return;
    }
    let Ok(identity) = clarity_identity::Identity::create("Jamie", "Studio Mac") else {
        return;
    };
    let own = identity.friend_code();
    for name in ["Mara Kovács", "Dan Reyes"] {
        if let Ok(friend) = clarity_identity::Identity::create(name, "device") {
            let _ = store.contacts.add(&friend.friend_code(), name, &own);
        }
    }
    // Confirm the first contact so the demo shows an active friend alongside a
    // pending one.
    let first = store.contacts.iter().next().map(|c| c.code.clone());
    if let Some(first) = first {
        store.contacts.confirm(&first);
    }
    if let Err(error) = store
        .save_identity(identity)
        .and_then(|()| store.persist_contacts())
    {
        eprintln!("clarity: could not save demo data: {error}");
    }
}

/// A demo presenter view for screenshots, in the phase `scene` names (see
/// [`ClarityApp::seed_demo_presenter`]).
fn demo_presenter_view(scene: &str) -> host::PresenterView {
    use clarity_protocol::SharingState;
    use host::{HostEnd, HostEvent};

    let mut view = host::PresenterView::creating(6_000);
    if scene == "failed" {
        view.on(HostEvent::Ended(HostEnd::Failed(
            "Could not create the room: connection refused".to_owned(),
        )));
        return view;
    }
    view.on(HostEvent::Opened {
        room_id: "YCIUG6X8".to_owned(),
        viewer_url: "https://clarity.example/r/YCIUG6X8#secret".to_owned(),
        presenter_secret: secrecy::SecretString::from("demo".to_owned()),
    });
    view.countdown = Some(state::RoomCountdown {
        seconds: 3 * 60 * 60 + 12 * 60,
        at: std::time::Instant::now(),
    });
    view.messages = vec![
        state::ChatMessage {
            from: "June Tan".to_owned(),
            text: "the left column is dropping frames on scroll".to_owned(),
            own: false,
        },
        state::ChatMessage {
            from: "You".to_owned(),
            text: "switching to text mode — better?".to_owned(),
            own: true,
        },
        state::ChatMessage {
            from: "Ade Okafor".to_owned(),
            text: "much clearer now, keep it there".to_owned(),
            own: false,
        },
    ];
    if scene == "idle" || scene == "picking" {
        if scene == "picking" {
            view.on(HostEvent::Share);
        }
        return view;
    }
    view.viewers.insert(
        "v1".to_owned(),
        state::ViewerCard {
            name: "June Tan".to_owned(),
            connected: true,
            bitrate_kbps: Some(2_100),
            round_trip_ms: Some(12.0),
            packets_lost: Some(0),
            packets_sent: Some(184_000),
            audio_target_kbps: Some(128),
            target_kbps: 6_000,
            codec: Some("AV1".to_owned()),
        },
    );
    view.viewers.insert(
        "v2".to_owned(),
        state::ViewerCard {
            name: "Ade Okafor".to_owned(),
            connected: true,
            bitrate_kbps: Some(1_450),
            round_trip_ms: Some(96.0),
            packets_lost: Some(1_400),
            packets_sent: Some(100_000),
            audio_target_kbps: Some(128),
            target_kbps: 2_500,
            codec: Some("VP8".to_owned()),
        },
    );
    // A minute of samples so the diagnostics sparkline has a shape.
    let now = std::time::Instant::now();
    for i in 0..60u32 {
        let age = std::time::Duration::from_secs((60 - i).into());
        if let Some(at) = now.checked_sub(age) {
            let wave = ((i as f32 / 6.0).sin() * 800.0) as i32;
            view.bitrate_history
                .record_at(at, (3_400 + wave).max(0) as u32);
        }
    }
    view.on(HostEvent::JoinRequested(state::JoinRequest {
        peer_id: "p1".to_owned(),
        name: Some("Priya".to_owned()),
        friend_code: Some("clr-9QF2-X1LM".to_owned()),
    }));
    view.on(HostEvent::Sharing(SharingState::Live));
    match scene {
        "closing" => {
            view.on(HostEvent::Close);
        }
        "ended" => {
            view.on(HostEvent::Ended(HostEnd::CloseUnconfirmed));
        }
        _ => {}
    }
    view
}

/// Injects a viewing session for demo screenshots of the watching Room
/// (`CLARITY_SEED_WATCH`), without a running server. The value picks the
/// phase: `connecting`, `awaiting`, `idle` (admitted to an idle room),
/// `away` (the presenter disconnected), `signaling` (this viewer's link
/// dropped), `recovering`, `rejected`, or `ended`.
fn seed_demo_viewer(state: &mut AppState, scene: &str) {
    use clarity_client::viewer::{EndReason, ViewerPhase};
    use clarity_protocol::SharingState;
    use watch::{WatchEnd, WatchEvent};

    let mut view = watch::ViewerView::joining("https://clarity.example/r/DEMOROOM#secret");
    let sharing = |view: &mut watch::ViewerView, sharing| view.on(WatchEvent::Sharing(sharing));
    match scene {
        "connecting" => {}
        "awaiting" => {
            view.on(WatchEvent::Phase(ViewerPhase::AwaitingApproval));
            sharing(&mut view, SharingState::Idle);
        }
        "idle" => {
            view.on(WatchEvent::Phase(ViewerPhase::Negotiating));
            sharing(&mut view, SharingState::Idle);
        }
        "away" => {
            view.on(WatchEvent::Phase(ViewerPhase::Negotiating));
            sharing(&mut view, SharingState::Live);
            view.on(WatchEvent::PresenterConnected(false));
        }
        "signaling" => {
            view.on(WatchEvent::Phase(ViewerPhase::Live));
            sharing(&mut view, SharingState::Live);
            view.on(WatchEvent::Signaling(
                clarity_client::signaling::SignalingState::Reconnecting,
            ));
        }
        "recovering" => {
            view.on(WatchEvent::Phase(ViewerPhase::Live));
            sharing(&mut view, SharingState::Live);
            view.on(WatchEvent::Connection(
                clarity_client::ConnectionState::Failed,
            ));
        }
        "rejected" => {
            sharing(&mut view, SharingState::Idle);
            view.on(WatchEvent::Ended(WatchEnd::Room(EndReason::Rejected)));
        }
        _ => {
            sharing(&mut view, SharingState::Idle);
            view.on(WatchEvent::Ended(WatchEnd::Room(EndReason::RoomClosed)));
        }
    }
    state.set_session(Session::Watching {
        link: viewer::ViewerLink::detached(),
        view,
    });
    state.go(Screen::Room);
}

/// Injects a live friend into the presence view for demo screenshots, so the
/// populated "Live now"/room UI is exercised without a running server.
fn seed_demo_presence(state: &mut AppState) {
    state.presence_view.link =
        PresenceLinkState::Running(clarity_client::presence::PresenceState::Connected);
    let Some(code) = state
        .store
        .contacts
        .active()
        .next()
        .map(|contact| contact.code.clone())
    else {
        return;
    };
    state.presence_view.friends.insert(
        code.clone(),
        clarity_protocol::FriendPresence {
            code,
            online: true,
            hosting: Some(clarity_protocol::HostedRoom {
                room_id: "demo-room".to_owned(),
                viewer_url: "https://clarity.example/r/demo-room#secret".to_owned(),
                viewer_count: 4,
                sharing_state: clarity_protocol::SharingState::Live,
            }),
            last_seen_seconds_ago: None,
        },
    );
}

/// Window handles for the native video path, behind `CLARITY_NATIVE_VIDEO=1`.
/// `None` — the default, and any non-Wayland session — keeps the viewer on
/// the frame-sink → egui-texture path.
fn native_handle(frame: &eframe::Frame) -> Option<clarity_client::NativeHandle> {
    use raw_window_handle::{HasDisplayHandle, HasWindowHandle, RawDisplayHandle, RawWindowHandle};
    if std::env::var("CLARITY_NATIVE_VIDEO").as_deref() != Ok("1") {
        return None;
    }
    let display = frame.display_handle().ok()?.as_raw();
    let window = frame.window_handle().ok()?.as_raw();
    match (display, window) {
        (RawDisplayHandle::Wayland(display), RawWindowHandle::Wayland(window)) => {
            Some(clarity_client::NativeHandle::Wayland {
                display: display.display.as_ptr(),
                surface: window.surface.as_ptr(),
            })
        }
        _ => None,
    }
}

fn handle_shortcuts(ctx: &egui::Context, state: &mut AppState) {
    // Read focus first: `memory()` takes the same context lock that `input_mut()`
    // holds, so reading it inside the closure would deadlock.
    let typing = ctx.memory(|m| m.focused().is_some());
    // Global shortcuts are inert during the first run and under a modal.
    let global = state::shortcuts_allowed(&state.mode, &state.overlay);
    ctx.input_mut(|i| {
        if global && i.consume_key(egui::Modifiers::COMMAND, egui::Key::K) {
            state.open_palette();
        }
        // ⌘N opens the create-room modal, unless typing in a field.
        if global && !typing && i.consume_key(egui::Modifiers::COMMAND, egui::Key::N) {
            state.open_create();
        }
        // The palette's advertised shortcuts: ⌘⇧A → Friends, ⌘, → Settings.
        if global
            && i.consume_key(
                egui::Modifiers::COMMAND | egui::Modifiers::SHIFT,
                egui::Key::A,
            )
        {
            state.go(Screen::Friends);
        }
        if global && i.consume_key(egui::Modifiers::COMMAND, egui::Key::Comma) {
            state.go(Screen::Settings);
        }
        // Esc closes the topmost layer only: an overlay before theatre.
        if i.key_pressed(egui::Key::Escape) {
            state.escape();
        }
        // `T` toggles theatre in the room, when not typing in a field.
        if state.on_screen(Screen::Room)
            && state.overlay.is_none()
            && !typing
            && i.consume_key(egui::Modifiers::NONE, egui::Key::T)
        {
            state.theatre = !state.theatre;
        }
    });
}

/// Baseline egui styling: dark, tight spacing, the design's text sizes. Most
/// surfaces are drawn explicitly, so this only sets shared defaults.
fn configure_style(ctx: &egui::Context, pal: &Palette) {
    use egui::{FontFamily, FontId, TextStyle};
    ctx.all_styles_mut(|style| {
        style.visuals = egui::Visuals::dark();
        let widgets = &mut style.visuals.widgets;
        widgets.noninteractive.bg_stroke = egui::Stroke::new(1.0, pal.border);
        widgets.noninteractive.fg_stroke.color = pal.text_muted;
        for (widget, fill, edge) in [
            (&mut widgets.inactive, pal.raised, pal.border),
            (
                &mut widgets.hovered,
                ui::lighten(pal.raised, 0.06),
                pal.border_strong,
            ),
            (&mut widgets.active, pal.accent_dim, pal.accent),
            (&mut widgets.open, pal.accent_wash, pal.accent_dim),
        ] {
            widget.bg_fill = fill;
            widget.weak_bg_fill = fill;
            widget.bg_stroke = egui::Stroke::new(1.0, edge);
            widget.fg_stroke.color = pal.text_bright;
            widget.corner_radius = egui::CornerRadius::same(theme::CONTROL_RADIUS);
            widget.expansion = 0.0;
        }
        style.visuals.override_text_color = Some(pal.text);
        style.visuals.window_fill = pal.window;
        style.visuals.panel_fill = pal.window;
        style.visuals.extreme_bg_color = pal.input;
        style.visuals.selection.bg_fill = pal.accent_dim;
        style.visuals.selection.stroke = egui::Stroke::new(1.0_f32, pal.accent);
        style.spacing.item_spacing = egui::vec2(8.0, 8.0);
        style.spacing.button_padding = egui::vec2(12.0, 7.0);
        style.text_styles = [
            (TextStyle::Body, FontId::new(14.0, FontFamily::Proportional)),
            (TextStyle::Button, FontId::new(13.0, theme::medium())),
            (
                TextStyle::Small,
                FontId::new(12.5, FontFamily::Proportional),
            ),
            (
                TextStyle::Monospace,
                FontId::new(11.0, FontFamily::Monospace),
            ),
            (
                TextStyle::Heading,
                FontId::new(28.0, FontFamily::Proportional),
            ),
        ]
        .into();
    });
}
