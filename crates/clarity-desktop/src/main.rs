//! Clarity desktop, the native client.
//!
//! This file owns the app loop. `ClarityApp::logic` runs every frame, also
//! while the window is hidden. It drives presence, the groups and the room,
//! and starts what the interface asked for. `ClarityApp::ui` draws the title
//! bar, the sidebar, the current screen and what lies above it.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod again;
mod audience;
mod capture;
mod chrome;
mod closing;
mod color_emoji;
mod dates;
#[cfg(any(test, debug_assertions))]
mod demo_pictures;
mod dialogs;
mod downloads;
mod film;
mod friends;
#[cfg(any(test, debug_assertions))]
mod friends_demo;
mod gifs;
mod groups;
mod home;
mod home_sidebar;
mod host;
mod icons;
#[cfg(not(windows))]
mod instance;
#[cfg(windows)]
#[path = "instance_windows.rs"]
mod instance;
mod left_room;
mod live;
mod main_window;
mod message_parts;
mod names;
mod notice;
#[cfg(windows)]
mod notification_sound;
mod onboarding;
mod page;
mod palette;
mod pasted;
mod placement;
mod presence;
mod presenter;
#[cfg(windows)]
mod quick_share;
mod room;
mod screen_tools;
mod settings;
mod share_check;
mod share_picker;
mod share_sound;
#[cfg(windows)]
mod sound_check;
#[cfg(windows)]
mod source_picker;
#[cfg(windows)]
mod startup;
mod state;
mod system_fonts;
#[cfg(windows)]
mod talk_windows;
mod theme;
#[cfg(windows)]
mod tray;
mod ui;
#[cfg(any(windows, test))]
mod updates;
mod video_file;
mod viewer;
mod volume;
mod watch;

use std::sync::Arc;
use std::sync::mpsc::{Receiver, channel};

use clarity_client::signaling::SessionIdentity;
use clarity_protocol::RoomAccessPolicy;
use clarity_protocol::links::AppLink;
use closing::{Close, Exit};
use eframe::egui;
use notice::Notice;
use state::{
    AppState, Leaving, Mode, Overlay, PresenceLinkState, RoomAccess, Screen, Session, SessionStart,
    SettingsSection, Step,
};
use theme::Palette;

/// What the product is called wherever it names itself: in window titles, the
/// tray and notifications.
const APP: &str = "Clarity Share";
/// How Linux desktops tell its windows from those of other apps.
const APP_ID: &str = "Clarity";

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

/// Whether this is a debug build that someone only tries out. It must not show or play anything
/// real to anyone, so it has a tone and silence for devices, and shares test patterns.
fn trial() -> bool {
    development_env("CLARITY_TEST_DEVICES").is_some()
}

#[test]
fn development_env_is_disabled_without_debug_assertions() {
    assert_eq!(
        development_env("PATH").is_some(),
        cfg!(debug_assertions) && std::env::var_os("PATH").is_some()
    );
}

#[cfg(test)]
#[path = "app_test.rs"]
mod tests;

/// What there is instead of the app when the profile on this computer can't be opened.
struct NoProfile {
    pal: Palette,
    why: String,
}

impl NoProfile {
    const SIZE: egui::Vec2 = egui::vec2(560.0, 360.0);

    fn new(error: &clarity_identity::StoreError) -> Self {
        let why = error.to_string();
        Self {
            pal: Palette::clarity(),
            why: format!(
                "{}. Start {APP} again once that is fixed. Keep the identity file, because it is \
                 your account.",
                why.trim_end_matches('.')
            ),
        }
    }

    /// True when the user has read it.
    fn show(&self, ui: &mut egui::Ui) -> bool {
        ui.painter()
            .rect_filled(ui.max_rect(), 0.0, self.pal.window);
        let (pal, title) = (&self.pal, "Your profile can't be opened");
        ui::empty_state(ui, pal, icons::Icon::Warning, title, &self.why, |ui| {
            let close = ui::Button::primary("Close").size(ui::Size::Large);
            close.show(ui, pal).clicked()
        })
    }
}

impl eframe::App for NoProfile {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        if self.show(ui) {
            ui.ctx().send_viewport_cmd(egui::ViewportCommand::Close);
        }
    }
}

/// The icon of every window.
fn logo() -> egui::IconData {
    let svg = include_bytes!("../assets/clarity-logo.svg");
    let icon =
        egui_extras::image::load_svg_bytes(svg, &Default::default()).expect("bundled Clarity logo");
    let pixels = icon.pixels.iter();
    egui::IconData {
        width: icon.width() as u32,
        height: icon.height() as u32,
        rgba: pixels.flat_map(|c| c.to_srgba_unmultiplied()).collect(),
    }
}

/// Before the first frame of any window.
fn prepare(ctx: &egui::Context) {
    ui::install(ctx);
    theme::install_fonts(ctx);
    system_fonts::install(ctx);
    egui_extras::install_image_loaders(ctx);
    configure_style(ctx, &Palette::clarity());
    color_emoji::install(ctx);
    // `MainWindow` has the keys for that.
    ctx.options_mut(|options| options.zoom_with_keyboard = false);
    #[cfg(windows)]
    ctx.add_plugin(ui::PressableTriggers);
}

fn main() -> eframe::Result<()> {
    #[cfg(windows)]
    tray::identify_app();
    if let Err(problem) = clarity_client::use_runtime() {
        // The launcher reads the code and says what to do.
        eprintln!("clarity: {problem}");
        std::process::exit(problem.exit_code());
    }
    #[cfg_attr(not(debug_assertions), allow(unused_mut))] // Only a demo changes it here.
    let mut store = match clarity_identity::Store::open() {
        Ok(store) => store,
        Err(error) => {
            eprintln!("clarity: {error}");
            let viewport = egui::ViewportBuilder::default()
                .with_title(APP)
                .with_icon(logo())
                .with_inner_size(NoProfile::SIZE);
            return eframe::run_native(
                APP_ID,
                eframe::NativeOptions {
                    viewport,
                    ..Default::default()
                },
                Box::new(move |cc| {
                    prepare(&cc.egui_ctx);
                    Ok(Box::new(NoProfile::new(&error)))
                }),
            );
        }
    };
    #[cfg(debug_assertions)]
    if crate::development_env("CLARITY_SEED_DEMO").is_some() {
        seed_demo(&mut store);
    }
    let link = pasted::opened_with(std::env::args_os());
    let faults = again::Faults::told(std::env::args_os());
    let run = again::Run::new(faults);
    let background = cfg!(windows)
        && store.identity.is_some()
        && link.is_none()
        && std::env::args_os().any(|arg| arg == "--background");
    // Another copy of this profile is running. It has the link, and has shown its
    // window.
    let Some(mut running) = instance::claim(store.dir(), background, link.as_ref()) else {
        return Ok(());
    };
    let (links, opened) = channel();
    #[cfg(windows)]
    let (on_update, update) = channel();
    if let Some(link) = link {
        let _ = links.send(link);
    }
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_icon(logo())
            .with_inner_size(capture::window_size())
            .with_min_inner_size(main_window::LEAST)
            .with_resizable(true)
            .with_decorations(false)
            .with_transparent(true)
            // Nobody asked for one that opens after a fault.
            .with_active(!background && !faults.any())
            .with_title(APP),
        wgpu_options: graphics(),
        ..Default::default()
    };
    let window = || {
        eframe::run_native(
            APP_ID,
            options,
            Box::new(|cc| {
                prepare(&cc.egui_ctx);
                let mut state = AppState::new(store);
                state.came_back = faults.any();
                #[cfg(debug_assertions)]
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
                app.links = opened;
                #[cfg(windows)]
                {
                    app.on_update = on_update;
                }
                #[cfg(debug_assertions)]
                if app.offline && crate::development_env("CLARITY_SEED_DEMO").is_some() {
                    app.groups.seed_demo(&cc.egui_ctx, &app.state.store);
                }
                // A background start waits in the tray, if it has an icon there.
                #[cfg(windows)]
                let hidden = background && {
                    tray::pump(&mut app.state, &mut app.groups, &cc.egui_ctx);
                    app.state.tray.available()
                };
                #[cfg(not(windows))]
                let hidden = false;
                if !app.capture.is_on() {
                    let last = app.state.store.settings.window;
                    app.window = main_window::MainWindow::open(cc, last, hidden);
                }
                running.show_on_request(&cc.egui_ctx, hidden, links);
                #[cfg(debug_assertions)]
                if let Some(scene) = crate::development_env("CLARITY_SEED_PRESENT") {
                    app.seed_demo_presenter(&cc.egui_ctx, &scene.to_string_lossy());
                }
                #[cfg(debug_assertions)]
                if let Some(scene) = crate::development_env("CLARITY_SEED_WATCH") {
                    let scene = scene.to_string_lossy();
                    room::demo::seed_viewer(&cc.egui_ctx, &mut app.state, &scene);
                }
                // Last, so a scene can place overlays and tabs over seeded state.
                #[cfg(debug_assertions)]
                if let Some(scene) = crate::development_env("CLARITY_SCENE") {
                    let spec = scene.to_string_lossy();
                    if let Some(gallery) = ui::gallery::Gallery::from_scene(&spec) {
                        app.gallery = Some(gallery);
                        return Ok(Box::new(app));
                    }
                    app.show_scene(&cc.egui_ctx, &spec);
                }
                Ok(Box::new(app))
            }),
        )
    };
    let ended = std::panic::catch_unwind(std::panic::AssertUnwindSafe(window));
    // The window is gone, so the next copy may open while this one ends.
    running.leave();
    let (result, end) = match ended {
        Ok(Ok(())) => (Ok(()), again::End::Quit),
        Ok(error) => (error, again::End::NoWindow),
        Err(_) => (Ok(()), again::End::Fault),
    };
    run.over(end);
    // Once the app and its runtime are gone, no call can start new media.
    if !clarity_client::drain_teardowns(std::time::Duration::from_secs(10)) {
        eprintln!("Clarity Share timed out waiting for media shutdown");
    }
    #[cfg(windows)]
    if end == again::End::Quit
        && let Ok(setup) = update.try_recv()
    {
        updates::install(setup);
    }
    result
}

/// How the window is drawn: on Windows with Direct3D or Vulkan. The library
/// would also get OpenGL ready, in case there is neither. That takes 60 MB,
/// and a hidden window that never answers when Windows asks all windows
/// something, such as whether the user may sign out.
fn graphics() -> eframe::egui_wgpu::WgpuConfiguration {
    use eframe::{egui_wgpu::WgpuSetup, wgpu::Backends};
    let mut options = eframe::egui_wgpu::WgpuConfiguration::default();
    if let WgpuSetup::CreateNew(setup) = &mut options.wgpu_setup {
        let wanted = &mut setup.instance_descriptor.backends;
        // `WGPU_BACKEND` can still ask for it alone.
        if cfg!(windows) && *wanted != Backends::GL {
            wanted.remove(Backends::GL);
        }
    }
    options
}

struct ClarityApp {
    pal: Palette,
    state: AppState,
    /// Nothing connects to a server: for a screenshot, or in a test.
    offline: bool,
    capture: capture::Capture,
    /// One runtime shared by the presence and session connections, created on
    /// first async need.
    runtime: Option<tokio::runtime::Runtime>,
    presence: Option<presence::PresenceLink>,
    presence_binding: presence::Binding,
    groups: groups::Groups,
    /// Those that were opened outside of the app.
    links: Receiver<AppLink>,
    /// Only a confirmed restart can hand Setup to main, after the window closes.
    #[cfg(any(windows, test))]
    on_update: std::sync::mpsc::Sender<updates::Prepared>,
    /// What the window system was last told: that the app fills the display.
    full: bool,
    window: main_window::MainWindow,
    /// Shows the UI kit in place of the app.
    #[cfg(debug_assertions)]
    gallery: Option<ui::gallery::Gallery>,
}

impl ClarityApp {
    fn new(state: AppState) -> Self {
        Self {
            pal: Palette::clarity(),
            state,
            offline: crate::development_env("CLARITY_SHOT").is_some(),
            capture: capture::Capture::from_env(),
            runtime: None,
            presence: None,
            presence_binding: presence::Binding::default(),
            groups: groups::Groups::default(),
            links: channel().1,
            #[cfg(any(windows, test))]
            on_update: channel().0,
            full: false,
            window: Default::default(),
            #[cfg(debug_assertions)]
            gallery: None,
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

    /// Starts the presence connection once an identity exists — and again
    /// whenever the server address or identity changes — and keeps its subscription and
    /// the presence view current.
    fn drive_presence(&mut self, ctx: &egui::Context) {
        if self.offline {
            return;
        }
        let server = &self.state.store.settings.signaling_server;
        if self
            .presence_binding
            .update(server, self.state.store.identity.as_ref())
        {
            self.presence = None;
            // The groups notice by themselves, see `Groups::drive`.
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
            if std::mem::take(&mut self.state.presence_view.hurry) {
                link.hurry();
            }
            let back = link.pump(ctx, &mut self.state.presence_view, |_code, _room| {
                #[cfg(windows)]
                {
                    let store = &self.state.store;
                    let roster = self.groups.roster();
                    if let Some(name) = presence::live_notice(store, roster.names(store), _code) {
                        self.state.tray.friend_live(name, _code, _room);
                    }
                }
            });
            let you = self.state.store.identity.as_ref();
            let name = you.map_or("", |identity| identity.display_name());
            link.sync(presence::contact_codes(&self.state.store), name);
            if back {
                self.groups.server_is_back();
            }
        }
        let state = &mut self.state;
        if presence::learn(&mut state.store.contacts, &state.presence_view) {
            state.save_contacts();
        }
        self.expire_invites();
    }

    /// Drops pending invites that have aged out. The next frame's
    /// [`presence::PresenceLink::sync`] sees the smaller contact set and
    /// resubscribes, which withdraws the request server-side; the web client
    /// sweeps on the same TTL.
    fn expire_invites(&mut self) {
        if self.state.store.contacts.expire_invites() {
            self.state.save_contacts();
        }
    }

    /// Keeps the groups going, whatever is on screen, and carries out what
    /// their pages asked of the app.
    fn drive_groups(&mut self, ctx: &egui::Context) {
        let online = !self.offline && self.state.store.identity.is_some();
        let runtime = online.then(|| self.runtime()).flatten();
        let drive = groups::Drive {
            store: &self.state.store,
            runtime: runtime.as_ref(),
            shown: self.state.groups_shown(),
            keys: self.state.overlay.is_none(),
        };
        let lost = self.groups.connection() == groups::Connection::Retrying;
        // A lost call no longer has a group or channel after this frame.
        let call_muted = self.groups.call_muted(&self.state.store.settings);
        self.groups.drive(ctx, drive);
        if lost
            && self.groups.connection() == groups::Connection::Ready
            && let Some(link) = &self.presence
        {
            // Friends have a connection of their own to the same server.
            link.hurry();
        }
        self.remember_account();
        for intent in self.groups.take_intents() {
            match intent {
                groups::Intent::JoinCall { group, channel } => self.state.join_call(group, channel),
                groups::Intent::Follow(found) => found.follow(&mut self.state, &mut self.groups),
                // The clipboard belongs to whoever uses this computer.
                groups::Intent::Copy(_) if trial() => {}
                groups::Intent::Copy(link) => ctx.copy_text(self.groups.passed_on(&link)),
                groups::Intent::UsedInvitation(used) => {
                    self.state.store.settings.remember_invitation(used);
                    self.state.save_settings();
                }
                groups::Intent::GoTo(link) => self.state.go_to(link),
                groups::Intent::TakeName(name) => self.state.go_by(&name),
                groups::Intent::LinkedDevices => {
                    self.state.open_settings(SettingsSection::Devices);
                }
                groups::Intent::EnterCode => self.state.open_join(),
                groups::Intent::ShareOver(how) => {
                    if !call_muted {
                        self.share_over(ctx, how);
                    }
                }
                #[cfg(windows)]
                groups::Intent::CallSound(id, change) => notification_sound::play(
                    &mut self.state,
                    &self.groups,
                    ctx,
                    notification_sound::Alert::Call(id, change),
                ),
                groups::Intent::AudioSettings => {
                    self.state.open_settings(SettingsSection::VoiceAudio);
                }
                groups::Intent::UseAudio(audio) => {
                    self.state.store.settings.audio = audio;
                    self.state.save_settings();
                }
                groups::Intent::AddFriend(code) => self.state.add_friend(&code),
                groups::Intent::MuteGroup { group, muted } => {
                    self.groups
                        .mute_group(&mut self.state.store.settings, &group, muted);
                    #[cfg(windows)]
                    {
                        self.state.tray.sounds.messages_changed();
                        notification_sound::sync(&mut self.state, &self.groups);
                    }
                    self.state.save_settings();
                }
                groups::Intent::Tell(notice) => self.tell(notice),
                groups::Intent::Emoji(keep) => {
                    keep.save(&mut self.state.store.settings);
                    self.state.save_settings();
                }
                groups::Intent::Show => self.state.go(Screen::Groups),
            }
        }
        // The last one is where they want to go.
        let opened = self.links.try_iter().last();
        let opened = opened.and_then(|link| self.state.opened(link));
        if let Some(link) = opened.or_else(|| self.state.link_to_follow()) {
            link.follow(&mut self.state, &mut self.groups);
        }
        if self.groups.place().is_none() {
            // The server took it away, or this is another account. Home says
            // why, and a room can't return there any more.
            self.state.room_return = state::RoomReturn::Home;
            if self.state.on_screen(Screen::Groups) && self.state.overlay.is_none() {
                self.state.go(Screen::Home);
            }
        }
    }

    /// A name is saved when its field is left, and quitting leaves it too.
    fn save_before_quitting(&mut self, ctx: &egui::Context) {
        if ctx.input(|input| input.viewport().close_requested()) {
            self.state.commit_names();
            if self.window.moved(self.state.store.settings.window) {
                self.state.save_settings();
            }
        }
    }

    /// A linked device goes on with the same account after a restart. Without
    /// an identity nobody knows yet whose choice it was.
    fn remember_account(&mut self) {
        let store = &mut self.state.store;
        let linked = self.groups.linked_account();
        if store.identity.is_some()
            && (self.groups.remember_preferences(&mut store.settings)
                || store.settings.linked_account != linked)
        {
            store.settings.linked_account = linked;
            self.state.save_settings();
        }
    }

    /// Takes the next step of what the interface asked to start.
    fn drive_starting(&mut self, ctx: &egui::Context, frame: &eframe::Frame) {
        let state = &mut self.state;
        let recording = self.groups.has_recording();
        let role = state.session.role();
        let step = state
            .starting
            .step(role, self.groups.call_role(), recording);
        match step {
            Step::Nothing => {}
            Step::Start(start) => self.start(ctx, frame, start),
            Step::Show(SessionStart::Call { .. }) => {
                self.groups.open_call();
                self.state.go(Screen::Groups);
            }
            Step::Show(_) => self.state.go(Screen::Room),
            Step::Refuse(attempt) => {
                self.state.set_overlay(Overlay::Busy(attempt));
                show_window(ctx);
            }
            Step::Ask(leaving, start) => {
                self.state.ask_to_leave(leaving, start);
                show_window(ctx);
            }
            Step::Leave(leaving) => {
                match leaving {
                    Leaving::Call | Leaving::Share => self.groups.call_act(groups::CallAct::Leave),
                    // It says when it has closed, which wakes the app.
                    Leaving::HostedRoom if self.state.waits_for_room() => {
                        return self.state.close_room();
                    }
                    Leaving::HostedRoom | Leaving::WatchedRoom => {
                        self.state.set_session(Session::None);
                    }
                    Leaving::Recording => self.groups.discard_recording(),
                }
                ctx.request_repaint();
            }
        }
    }

    /// Starts a room or a call, once nothing stands in its way. Screenshot
    /// mode must not open network connections, except to join a room
    /// explicitly named for a live capture.
    fn start(&mut self, ctx: &egui::Context, frame: &eframe::Frame, start: SessionStart) {
        if start.quits() {
            #[cfg(any(windows, test))]
            if start == SessionStart::Update && !self.state.updates.handoff(&self.on_update) {
                return;
            }
            self.state.exit = Exit::Leaves;
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            return;
        }
        let named = matches!(start, SessionStart::Join(_))
            && crate::development_env("CLARITY_VIEW_URL").is_some();
        if self.offline && !named {
            return;
        }
        match start {
            SessionStart::Join(url) => self.join_room(ctx, frame, &url),
            SessionStart::Open => self.open_room(ctx, None),
            SessionStart::Back(room) => {
                self.state.left_rooms.forget(&room);
                let silenced = room.silenced;
                let settings = &self.state.store.settings;
                self.host(ctx, presenter::PresenterConfig::going_back(settings, room));
                if silenced {
                    self.state.switch_sound();
                }
            }
            #[cfg(windows)]
            SessionStart::Quick { target, label } => {
                let tone_map = self.state.store.settings.hdr_tone_mapping;
                self.open_room(ctx, Some(presenter::Source::Target { target, tone_map }));
                if let Session::Hosting { link, .. } = &mut self.state.session {
                    link.source_label = label;
                    link.awaits = quick_share::Awaits::Share;
                }
            }
            SessionStart::Call { group, channel } => {
                // Only a room that ended can still be here.
                self.state.set_session(Session::None);
                let runtime = self.runtime();
                let store = &self.state.store;
                let to = (group.as_str(), channel.as_str());
                self.groups.join_call(ctx, store, runtime.as_ref(), to);
                self.state.go(Screen::Groups);
            }
            SessionStart::Quit => unreachable!("it needs no connection"),
            #[cfg(any(windows, test))]
            SessionStart::Update => unreachable!("it needs no connection"),
        }
    }

    /// Answers a request to close the window, see [`Exit`].
    fn drive_closing(&mut self, ctx: &egui::Context) {
        if !ctx.input(|i| i.viewport().close_requested()) {
            return;
        }
        #[cfg(windows)]
        let goes_on = matches!(self.state.mode, Mode::Main { .. })
            && self.state.store.settings.keep_running
            && self.state.tray.available();
        #[cfg(not(windows))]
        let goes_on = false;
        self.groups.out_of_sight();
        match self.state.exit.close(goes_on) {
            Close::Go => return,
            Close::Hide => {
                #[cfg(windows)]
                self.state.hide_in_tray(ctx);
            }
            Close::AskToQuit => self.state.quit(),
        }
        ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
    }

    /// Starts what the interface asked for, pumps the live room, keeps the
    /// overlay consistent with it, and announces a hosted room to friends.
    fn drive_session(&mut self, ctx: &egui::Context, frame: &eframe::Frame) {
        self.drive_starting(ctx, frame);
        match &mut self.state.session {
            Session::Hosting { link, view } => {
                #[cfg(windows)]
                {
                    link.notify_first_frame = self.state.store.settings.notify_first_frame
                        && !self.state.room.alerts.muted();
                }
                if let Some(how) = link.pump(ctx, view)
                    && !self.state.room.alerts.muted()
                {
                    self.share_over(ctx, how);
                }
            }
            Session::Watching { link, view } => link.pump(ctx, view),
            Session::None => {}
        }
        if !self.offline {
            for room in self.state.left_rooms.take_closing() {
                if let Some(handle) = self.runtime() {
                    handle.spawn(room.close());
                }
            }
            let recording = self.groups.has_recording();
            self.state
                .reconcile_overlay(self.groups.call_role(), recording);
            self.announce_hosting();
            if self.state.session.hosting().is_some() {
                self.state.room.check.poll(ctx, &self.state.store.settings);
            }
        }
    }

    /// Manual rooms use the create dialog. Quick Share starts its chosen source
    /// immediately with the link access advertised in Settings.
    fn open_room(&mut self, ctx: &egui::Context, initial: Option<presenter::Source>) {
        let mut config = presenter::PresenterConfig::from_settings(&self.state.store.settings);
        #[cfg(windows)]
        if initial.is_none() {
            config.audio_scope = self.state.room_audio.clone();
        }
        config.expires_in_seconds = self.state.new_room_expiry.seconds();
        let access = match initial {
            Some(_) => RoomAccess::AnyoneWithLink,
            None => self.state.new_room_access,
        };
        match access {
            RoomAccess::AnyoneWithLink => config.access_policy = RoomAccessPolicy::Public,
            RoomAccess::AskFirst => config.access_policy = RoomAccessPolicy::ApprovalRequired,
            RoomAccess::FriendsOnly => {
                config.access_policy = RoomAccessPolicy::FriendsOnly;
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
            config.initial_source = Some(presenter::Source::Pattern(presenter::TEST_PATTERN));
        }
        self.host(ctx, config);
    }

    /// Hosts the room that `config` describes, and shows it.
    fn host(&mut self, ctx: &egui::Context, mut config: presenter::PresenterConfig) {
        let Some(handle) = self.runtime() else {
            return;
        };
        let own = self.state.store.identity.as_ref();
        config.display_name = own.map(|identity| identity.display_name().to_owned());
        self.state.set_session(Session::None);
        let view = host::PresenterView::creating(presenter::bitrate_for(config.profile));
        let link = presenter::PresenterLink::start(&handle, ctx, config);
        self.state.set_session(Session::Hosting { link, view });
        self.state.go(Screen::Room);
    }

    /// Joins the room at `url`, leaving any room being watched first.
    fn join_room(&mut self, ctx: &egui::Context, frame: &eframe::Frame, url: &str) {
        let Some(handle) = self.runtime() else {
            return;
        };
        let mut view = watch::ViewerView::joining(url);
        let name = self.state.return_to(&mut view);
        let own = self.state.store.identity.as_ref();
        let config = viewer::ViewerConfig {
            display_name: name
                .clone()
                .or_else(|| own.map(|identity| identity.display_name().to_owned())),
            identity: session_identity(&self.state.store),
            force_relay: self.state.store.settings.always_relay,
        };
        self.state.set_session(Session::None);
        let link = viewer::ViewerLink::start(&handle, ctx, url, config, native_handle(frame));
        if view.volume != volume::Volume::default() {
            let level = view.volume.level();
            link.command(clarity_client::viewer::ViewerCommand::SetVolume(level));
        }
        self.state.set_session(Session::Watching { link, view });
        self.state.room.name = name;
        self.state.go(Screen::Room);
    }

    /// Does what a press of the Quick Share shortcut asks for.
    #[cfg(windows)]
    fn quick_share(&mut self, ctx: &egui::Context, foreground: u64) {
        use quick_share::Press;
        match Press::now(&self.state) {
            Press::Wait => {}
            Press::Refuse(why) => {
                self.state
                    .tray
                    .alert(why.into(), notification_sound::Alert::Failed);
            }
            Press::Copy => {
                if let Session::Hosting { link, view } = &mut self.state.session {
                    link.copy(view);
                }
            }
            Press::Share => {
                let wanted = &self.state.store.settings.quick_source;
                let why = match self.state.room.check.gap() {
                    Some(gap) => {
                        let [why, help] = gap.words();
                        // The next press asks this computer again.
                        self.state.room.check.check_again();
                        format!("{}. {why} {help}", share_check::UNAVAILABLE)
                    }
                    None => match quick_share::resolve(wanted, foreground) {
                        Some((target, label)) => return self.state.quick_share(target, label),
                        None => quick_share::not_found(wanted).to_owned(),
                    },
                };
                self.refuse_quick_share(ctx, why);
            }
        }
        ctx.request_repaint();
    }

    /// Opens the settings of Quick Share, which then say why nothing is shared.
    #[cfg(windows)]
    fn refuse_quick_share(&mut self, ctx: &egui::Context, why: String) {
        self.state.open_settings(SettingsSection::QuickShare);
        self.state.quick_error = Some(why);
        tray::show(ctx);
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

    /// Nobody sees the screen of whoever shared it in a room or a call. The window says so, too.
    fn share_over(&mut self, ctx: &egui::Context, how: Notice) {
        if !notice::in_front(ctx) {
            self.tell(how);
        } else {
            #[cfg(windows)]
            notification_sound::play(
                &mut self.state,
                &self.groups,
                ctx,
                notification_sound::Alert::Notice(how),
            );
        }
    }

    /// Says something outside the window.
    fn tell(&mut self, notice: Notice) {
        #[cfg(windows)]
        {
            notification_sound::sync(&mut self.state, &self.groups);
            let alert = notification_sound::Alert::Notice(notice);
            if alert.wanted(&self.state.store.settings) {
                self.state.tray.alert(notice.words().into(), alert);
            } else {
                self.state.tray.notify(notice.words().into());
            }
        }
        #[cfg(target_os = "linux")]
        if let Some(rt) = &self.runtime {
            rt.spawn(notice.send());
        }
    }

    /// Shows what `CLARITY_SCENE` names: words between dots, each known to
    /// `AppState::apply_scene` or `Groups::demo_scene`, such as
    /// `groups.call.palette`. The second kind needs the demo's groups.
    #[cfg(any(test, debug_assertions))]
    fn show_scene(&mut self, ctx: &egui::Context, spec: &str) {
        let demo = self.groups.in_demo();
        for token in spec.split('.') {
            let screen = self.state.apply_scene(token);
            let group = demo && self.groups.demo_scene(ctx, &self.state.store, token);
            if !screen && !group {
                eprintln!("clarity: no scene is called {token}");
            }
            if token.ends_with("own-window") {
                // Inside the picture, or it would open a second window.
                ctx.set_embed_viewports(true);
            }
        }
        // Nobody pressed anything, so nothing is copied or saved.
        self.groups.take_intents();
    }

    /// Injects a presenter session for demo screenshots of the Room
    /// (`CLARITY_SEED_PRESENT`), without a running server. The value picks
    /// the state, see [`room::demo::presenter_view`].
    #[cfg(any(test, debug_assertions))]
    fn seed_demo_presenter(&mut self, ctx: &egui::Context, scene: &str) {
        let Some(handle) = self.runtime() else {
            return;
        };
        let profile = self.state.store.settings.capture_profile;
        let mut link = presenter::PresenterLink::detached(&handle, ctx, profile);
        let mut view = room::demo::presenter_view(scene);
        // Of a server that nobody can reach.
        link.server = Some(String::new());
        link.access_policy = RoomAccessPolicy::ApprovalRequired;
        link.audio_scope = presenter::AudioScope::Filtered;
        if view.takes_frames() {
            link.source_label = "Display 1".to_owned();
            if scene != "first" {
                view.picture = room::demo::picture(ctx);
            }
        }
        self.state.set_session(Session::Hosting { link, view });
        self.state.go(Screen::Room);
    }
}

/// A minimized window is still laid out while a screen has a window of its own. Without its frame
/// it is as large as an icon then, so the page keeps the size it had, and its scroll positions.
fn keep_size_while_minimized(input: &mut egui::RawInput) {
    if input.viewport().minimized == Some(true) {
        input.screen_rect = None;
    }
}

/// Egui knows a minimized window, but takes one in the tray for visible.
fn hide_in_the_tray(ctx: &egui::Context, visible: Option<bool>) {
    if visible != Some(false) {
        return;
    }
    ctx.input_mut(|input| {
        if let Some(window) = input.raw.viewports.get_mut(&input.raw.viewport_id) {
            window.occluded = Some(true);
        }
    });
}

impl eframe::App for ClarityApp {
    fn clear_color(&self, _visuals: &egui::Visuals) -> [f32; 4] {
        // Transparent so the rounded window corners read against the desktop.
        [0.0, 0.0, 0.0, 0.0]
    }

    fn raw_input_hook(&mut self, _ctx: &egui::Context, input: &mut egui::RawInput) {
        keep_size_while_minimized(input);
        self.capture.point(input);
    }

    fn logic(&mut self, ctx: &egui::Context, frame: &mut eframe::Frame) {
        #[cfg(debug_assertions)]
        if self.gallery.is_some() {
            return;
        }
        #[cfg(debug_assertions)]
        self.capture.lose_graphics(ctx, frame);
        #[cfg(windows)]
        placement::wake_restored(ctx, placement::is_open);
        let window = frame.winit_window();
        hide_in_the_tray(ctx, window.and_then(|window| window.is_visible()));
        if !self.capture.is_on() {
            self.window
                .follow(frame, &mut self.state.store.settings.window);
        }
        self.save_before_quitting(ctx);
        self.drive_closing(ctx);
        self.drive_presence(ctx);
        self.drive_groups(ctx);
        self.drive_session(ctx, frame);
        #[cfg(any(windows, test))]
        if !self.offline && matches!(self.state.mode, Mode::Main { .. }) {
            self.state
                .updates
                .drive(ctx, self.state.store.settings.automatic_updates);
        }
        // Apply a queued Pause before polling unread changes on this frame.
        #[cfg(windows)]
        tray::pump(&mut self.state, &mut self.groups, ctx);
        #[cfg(windows)]
        notification_sound::drive(&mut self.state, &self.groups, ctx);
        if !self.offline
            && let Some(rt) = self.runtime.as_ref()
            && self
                .groups
                .check_alerts(ctx, &self.state.store, rt.handle())
        {
            self.tell(Notice::Messages);
        }
        let settings = &self.state.store.settings;
        let chat = !self.offline
            && self.state.session.can_chat()
            && settings.group_alerts == clarity_identity::GroupAlerts::Enabled
            && settings.notification_rules.room_chat;
        if self.state.room.alerts.observe(
            self.state.session.messages(),
            chat,
            notice::in_front(ctx),
        ) {
            self.tell(Notice::RoomChat);
        }
        if matches!(self.state.room.alerts, notice::RoomAlerts::Review(_)) {
            ctx.request_repaint();
        }
        if !self.offline
            && self
                .state
                .door_rings(notice::in_front(ctx), std::time::Instant::now())
        {
            self.tell(Notice::Request);
        }
        #[cfg(windows)]
        if !self.offline {
            let enabled = self.state.store.settings.quick_share
                && matches!(self.state.mode, Mode::Main { .. });
            if enabled {
                // This also loads the media engine, so that the first press starts sooner.
                self.state.room.check.poll(ctx, &self.state.store.settings);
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
            {
                self.quick_share(ctx, foreground);
            }
        }
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        #[cfg(debug_assertions)]
        if let Some(gallery) = &mut self.gallery {
            gallery.show(ui, &self.pal);
            self.capture.tick(&ctx);
            return;
        }
        room::before(&ctx, &mut self.state, &self.groups);
        let zoom = &mut self.state.store.settings.zoom;
        let changed = self.window.keys(&ctx, zoom);
        if !self.capture.is_on() {
            main_window::zoom(&ctx, *zoom);
        }
        if changed {
            self.state.save_settings();
        }
        handle_shortcuts(&ctx, &mut self.state, &mut self.groups);
        let shown = self.state.on_screen(Screen::Groups);
        let alone = self.groups.fills_window(shown);
        let full = alone || room::fills_display(&self.state) || ui::window_filled(&ctx);
        // The window of a screenshot stays as large as it is.
        if full != std::mem::replace(&mut self.full, full) && !self.capture.is_on() {
            ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(full));
        }

        // While native video plays, the viewer stage is a transparent hole the
        // subsurface below shows through; everything opaque must paint around
        // it. The rect is last frame's layout, which only lags during a resize.
        let hole = self
            .state
            .session
            .watching()
            .filter(|view| view.native_video && self.state.on_screen(Screen::Room))
            .and_then(|view| view.stage_rect);

        // Rounded window body painted behind the panels. The fill goes under the translucent border,
        // or the desktop shines through where no panel covers it, such as below a separator.
        let painter = ctx.layer_painter(egui::LayerId::background());
        let corners = egui::CornerRadius::same(12);
        match hole {
            Some(hole) => {
                // Four rects can't round corners, so the body loses its corner
                // rounding while a native room is on screen — acceptable.
                crate::ui::fill_around(&painter, ui.max_rect(), hole, self.pal.window);
            }
            None => {
                painter.rect_filled(ui.max_rect(), corners, self.pal.window);
            }
        }
        let border = egui::Stroke::new(1.0_f32, self.pal.border);
        painter.rect_stroke(ui.max_rect(), corners, border, egui::StrokeKind::Inside);

        let window = ui.max_rect();
        let title_bar = room::title_bar(&ctx, &self.state);
        if !alone {
            if title_bar == room::TitleBar::Above {
                chrome::title_bar(ui, &self.pal, &mut self.state, &mut self.groups);
            }
            if !full {
                self.groups.recording_bar(ui, &self.pal);
            }
            if self.state.shows_sidebar() {
                chrome::sidebar(ui, &self.pal, &mut self.state, &mut self.groups);
            }
        }
        let elsewhere = !full
            && matches!(self.state.mode, Mode::Main { .. })
            && self.groups.playing_bar(ui, &self.pal, &self.state.store);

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
                Mode::FirstRun(_) => onboarding::onboarding(ui, &self.pal, &mut self.state),
                Mode::Main { screen } => match screen {
                    Screen::Home => home::home(ui, &self.pal, &mut self.state, &mut self.groups),
                    Screen::Room => room::view(ui, &self.pal, &mut self.state, &mut self.groups),
                    Screen::Friends => {
                        friends::friends(ui, &self.pal, &mut self.state, &mut self.groups);
                    }
                    Screen::Groups => self.groups.page(ui, &self.pal, &self.state.store),
                    Screen::Settings => {
                        settings::settings(ui, &self.pal, &mut self.state, &mut self.groups);
                    }
                },
            });
        if !full {
            self.groups.check_playing_bar(&ctx, elsewhere);
        }
        // Windows of watched screens, and questions, on every main screen.
        if matches!(self.state.mode, Mode::Main { .. }) {
            // Windows of watched screens, and questions, on every main screen.
            room::window(&ctx, &self.pal, &mut self.state, &mut self.groups);
            let state = &mut self.state;
            self.groups
                .layers(&ctx, &self.pal, &state.store, &mut state.recent);
        } else {
            // The link of another device can be all that somebody came with.
            self.groups.linking_sheet(&ctx, &self.pal);
        }

        if let Session::Watching { link, .. } = &self.state.session {
            link.sync_stage(hole);
        }
        if let room::TitleBar::Over(shown) = title_bar {
            let id = ui.id().with("title bar over the stage");
            let mut over = ui.new_child(egui::UiBuilder::new().id(id).max_rect(window));
            over.multiply_opacity(shown);
            chrome::title_bar(&mut over, &self.pal, &mut self.state, &mut self.groups);
        }

        match &self.state.overlay {
            Overlay::None => {}
            Overlay::Palette { .. } => {
                palette::command_palette(&ctx, &self.pal, &mut self.state, &mut self.groups)
            }
            Overlay::Create => dialogs::create_room_modal(&ctx, &self.pal, &mut self.state),
            Overlay::Join { .. } => {
                dialogs::join_modal(&ctx, &self.pal, &mut self.state, &mut self.groups)
            }
            Overlay::Elsewhere(_) => dialogs::elsewhere_modal(&ctx, &self.pal, &mut self.state),
            Overlay::Busy(_) => dialogs::busy_modal(&ctx, &self.pal, &mut self.state),
            Overlay::Leave { .. } => {
                dialogs::leave_question(&ctx, &self.pal, &mut self.state, &self.groups);
            }
            Overlay::ReplaceIdentity { .. } => {
                dialogs::replace_identity_modal(&ctx, &self.pal, &mut self.state)
            }
            Overlay::RenameFriend { .. } => {
                dialogs::rename_friend_modal(&ctx, &self.pal, &mut self.state, &self.groups);
            }
            Overlay::RemoveFriend { .. } => {
                dialogs::remove_friend_modal(&ctx, &self.pal, &mut self.state, &self.groups);
            }
            #[cfg(windows)]
            Overlay::SourcePicker(_) => {
                let runtime = self.runtime.as_ref().filter(|_| !self.offline);
                let helper = runtime.map(|rt| (rt.handle(), &ctx));
                source_picker::source_picker_modal(&ctx, &self.pal, &mut self.state, helper);
            }
        }

        if !full {
            chrome::resize_frame(ui, &self.pal, window);
        }
        self.window.show(&ctx, &self.pal);
        if self.capture.tick(&ctx) {
            self.state.exit = Exit::Leaves;
        }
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

/// Populates an empty store with a demo identity and a few friends, the same
/// people as in the demo groups, for screenshots and manual testing
/// (`CLARITY_SEED_DEMO=1`). A no-op once an identity exists.
#[cfg(debug_assertions)]
fn seed_demo(store: &mut clarity_identity::Store) {
    if store.identity.is_some() {
        return;
    }
    let Ok(identity) = clarity_identity::Identity::create("Jamie", "Studio Mac") else {
        return;
    };
    let own = identity.friend_code();
    use groups::demo::Person;
    for person in [Person::Mara, Person::Priya, Person::Ade, Person::Dan] {
        let code = person.code();
        let _ = store.contacts.add(&code, person.name(), &own);
        // Dan has not answered yet.
        if person != Person::Dan {
            store.contacts.confirm(&code);
        }
    }
    store.contacts.mark_sent();
    store.settings.told_name_shows = true;
    if let Err(error) = store
        .save_identity(identity)
        .and_then(|()| store.persist_contacts())
        .and_then(|()| store.persist_settings())
    {
        eprintln!("clarity: could not save demo data: {error}");
    }
}

/// Puts the demo's friends into the presence view for screenshots: one hosts
/// a room, one is online, one was here before, and somebody new asks.
#[cfg(any(test, debug_assertions))]
fn seed_demo_presence(state: &mut AppState) {
    use groups::demo::Person;
    state.presence_view.link =
        PresenceLinkState::Running(clarity_client::presence::PresenceState::Connected);
    let room = clarity_protocol::HostedRoom {
        room_id: "demo-room".to_owned(),
        viewer_url: "https://clarity.example/r/demo-room#secret".to_owned(),
        viewer_count: 4,
        sharing_state: clarity_protocol::SharingState::Live,
    };
    for (person, hosting, seen) in [
        (Person::Mara, Some(room), None),
        (Person::Priya, None, None),
        (Person::Ade, None, Some(3 * 60 * 60)),
    ] {
        let code = person.code();
        let friend = clarity_protocol::FriendPresence {
            code: code.clone(),
            name: Some(person.name().to_owned()),
            online: seen.is_none(),
            hosting,
            last_seen_seconds_ago: seen,
        };
        state.presence_view.friends.insert(code, friend);
    }
    state.presence_view.requests = vec![Person::Jules.code()];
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

/// Brings the window back from the tray or from behind other windows, for a
/// question the user has to answer.
fn show_window(ctx: &egui::Context) {
    #[cfg(windows)]
    tray::show(ctx);
    #[cfg(not(windows))]
    ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
}

/// The app's shortcuts. Menus and sheets of the UI kit take the keys that
/// belong to them before this runs.
fn handle_shortcuts(ctx: &egui::Context, state: &mut AppState, groups: &mut groups::Groups) {
    use egui::{Key, Modifiers};
    const SHIFTED: Modifiers = Modifiers::COMMAND.plus(Modifiers::SHIFT);
    let pressed = |modifiers, key| ctx.input_mut(|i| i.consume_key(modifiers, key));
    // The search is a sheet too, but one that other shortcuts may replace.
    let searching = matches!(state.overlay, Overlay::Palette { .. });
    // Inert during the first run and while something modal is open.
    if state::shortcuts_allowed(&state.mode, &state.overlay) && (searching || !ui::sheet_open(ctx))
    {
        if pressed(Modifiers::COMMAND, Key::K) {
            state.open_palette();
        }
        if pressed(Modifiers::COMMAND, Key::N) {
            state.open_create();
        }
        if pressed(SHIFTED, Key::A) {
            state.open_friend_form();
        }
        if pressed(Modifiers::COMMAND, Key::Comma) {
            state.go(Screen::Settings);
        }
        if pressed(Modifiers::COMMAND, Key::Q) {
            state.quit();
        }
        if let Some(call) = groups.call() {
            let mute = pressed(SHIFTED, Key::M).then(|| call.mic());
            let deafen = pressed(SHIFTED, Key::D).then(|| call.deafen());
            for act in [mute, deafen].into_iter().flatten().flatten() {
                groups.call_act(act);
            }
        }
        // These are about what the search covers.
        let uncovered = state.overlay.is_none();
        let on_groups = uncovered && state.on_screen(Screen::Groups);
        if on_groups && pressed(Modifiers::COMMAND, Key::F) {
            groups.find(ctx);
        }
        let in_group = on_groups && groups.open_group_id().is_some();
        for (key, down) in [(Key::ArrowUp, false), (Key::ArrowDown, true)] {
            if uncovered
                && matches!(
                    state.screen(),
                    Some(Screen::Home | Screen::Friends | Screen::Groups)
                )
                && pressed(Modifiers::ALT, key)
                && groups.open_neighbor(in_group, down)
            {
                state.go(Screen::Groups);
            }
        }
        let in_room = state.on_screen(Screen::Room) && state.overlay.is_none();
        // `T` toggles theatre in the room, when not typing in a field.
        if in_room && !ctx.text_edit_focused() && pressed(Modifiers::NONE, Key::T) {
            room::toggle_theatre(state);
        }
        if in_room && pressed(Modifiers::NONE, Key::F11) {
            room::toggle_full_screen(state);
        }
    }
    // Esc closes the topmost thing only.
    if !ui::layer_open(ctx)
        && ctx.input(|i| i.key_pressed(Key::Escape))
        && !state.escape()
        && state.on_screen(Screen::Groups)
    {
        groups.escape();
    }
}

/// How long hovers, switches and dialogs take to change, in seconds. Nothing moves when the system
/// asks for less motion, or in a screenshot, which must not catch something halfway.
fn motion() -> f32 {
    if system_animations() && crate::development_env("CLARITY_SHOT").is_none() {
        0.14
    } else {
        0.0
    }
}

#[cfg(windows)]
fn system_animations() -> bool {
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        SPI_GETCLIENTAREAANIMATION, SystemParametersInfoW,
    };
    let mut on: windows_sys::core::BOOL = 1;
    // SAFETY: for this action Windows writes one BOOL to the pointer.
    unsafe { SystemParametersInfoW(SPI_GETCLIENTAREAANIMATION, 0, (&raw mut on).cast(), 0) };
    on != 0
}

/// Linux desktops publish this setting through a portal that the app does not read.
#[cfg(not(windows))]
fn system_animations() -> bool {
    true
}

/// Baseline egui styling: dark, tight spacing, the design's text sizes. Most
/// surfaces are drawn explicitly, so this only sets shared defaults.
fn configure_style(ctx: &egui::Context, pal: &Palette) {
    use egui::{FontFamily, FontId, TextStyle};
    // Title bars follow Windows otherwise, so a popped out screen would get a light one.
    ctx.set_theme(egui::Theme::Dark);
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
        style.visuals.weak_text_color = Some(pal.text_dim);
        style.visuals.text_cursor.stroke = egui::Stroke::new(1.5, pal.accent);
        style.visuals.selection.bg_fill = pal.accent_dim;
        style.visuals.selection.stroke = egui::Stroke::new(1.0_f32, pal.accent);
        style.animation_time = motion();
        if style.animation_time == 0.0 {
            style.scroll_animation = egui::style::ScrollAnimation::none();
        }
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
