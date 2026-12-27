//! App settings: one section at a time. `state.settings` remembers which, and
//! the sidebar lists them.

#[cfg(test)]
use std::sync::mpsc::Sender;
use std::sync::mpsc::{Receiver, TryRecvError, channel};
use std::time::Duration;

use clarity_client::presence::group_creator_key;
use clarity_client::{VideoCodecCapability, VideoCodecId};
use clarity_identity::GroupAlerts;
use clarity_protocol::profile::MAX_PROFILE_NAME_CHARS;
use eframe::egui;

use crate::groups::{AccountSection, Groups};
use crate::icons::Icon;
use crate::main_window;
use crate::page::page_column;
use crate::presenter::AudioScope;
use crate::share_picker::{about_profile, best_for};
use crate::state::{
    self, AppState, CursorTo, IdentityTrouble, KIND_OF_DEVICE, Overlay, SettingsSection,
};
use crate::theme::Palette;
use crate::ui::{
    Button, CopyButton, Field, IconButton, Presence, Select, SettingsGroup, SettingsRow, Tone,
    banner, keyed, plain, segmented, select_all, settings_block, settings_field, settings_group,
    settings_row, settings_switch, strong, submitted, tag, text,
};

pub fn settings(ui: &mut egui::Ui, pal: &Palette, state: &mut AppState, groups: &mut Groups) {
    let section = state.settings.section;
    let sub = match section {
        SettingsSection::Profile => "The name and code that other people know you by.",
        SettingsSection::Appearance => "How Clarity Share looks on this device.",
        SettingsSection::Notifications => "What Clarity Share tells you about on this device.",
        SettingsSection::VoiceAudio => {
            "Your microphone and speakers in calls. A change counts at once."
        }
        SettingsSection::ScreenSharing => SHARING,
        #[cfg(windows)]
        SettingsSection::QuickShare => "Share your screen from any app with one shortcut.",
        SettingsSection::Privacy => "What others can see, and who can't reach you.",
        SettingsSection::Devices => "Use the same groups on more than one device.",
        SettingsSection::Recovery => "Keep your groups when you lose this device.",
        SettingsSection::Video => "How your screen travels to the people in your room.",
        SettingsSection::Server => "The server that you and your friends use.",
        #[cfg(windows)]
        SettingsSection::Startup => "",
        SettingsSection::About => "A private place to talk and share.",
    };
    page_column(ui, pal, section.label(), sub, |ui| {
        unsaved(ui, pal, state);
        // The banner above leaves the controls below alone.
        keyed(ui, "section", |ui| match section {
            SettingsSection::Profile => profile(ui, pal, state),
            SettingsSection::Appearance => appearance(ui, pal, state),
            SettingsSection::Notifications => notifications(ui, pal, state, groups),
            SettingsSection::VoiceAudio => {
                if groups.audio_settings(ui, pal, &mut state.store.settings.audio) {
                    state.save_settings();
                }
            }
            SettingsSection::ScreenSharing => screen_sharing(ui, pal, state),
            #[cfg(windows)]
            SettingsSection::QuickShare => crate::quick_share::settings(ui, pal, state),
            SettingsSection::Privacy => {
                privacy(ui, pal);
                groups.account_section(ui, pal, &state.store, AccountSection::Blocks);
            }
            SettingsSection::Devices => {
                groups.account_section(ui, pal, &state.store, AccountSection::Devices);
            }
            SettingsSection::Recovery => {
                groups.account_section(ui, pal, &state.store, AccountSection::Recovery);
            }
            SettingsSection::Video => video(ui, pal, state, groups),
            SettingsSection::Server => server(ui, pal, state),
            #[cfg(windows)]
            SettingsSection::Startup => startup(ui, pal, state),
            SettingsSection::About => about(ui, pal, state),
        });
    });
}

/// What the choices under Screen sharing are for.
#[cfg(windows)]
const SHARING: &str = "New rooms start with these, and so does Quick Share. Calls use only “Best \
                       for”, and ask you each time.";
#[cfg(not(windows))]
const SHARING: &str =
    "New rooms start with these. Calls use only “Best for”, and ask you each time.";

/// States of these pages for `CLARITY_SCENE`, and the section each is in.
#[cfg(any(test, debug_assertions))]
pub const SCENES: &[(&str, SettingsSection)] = &[
    ("profile-wrong", SettingsSection::Profile),
    ("profile-nameless", SettingsSection::Profile),
    ("profile-unsaved", SettingsSection::Profile),
    ("alerts-on", SettingsSection::Notifications),
    ("alerts-paused", SettingsSection::Notifications),
    ("alerts-unsaved", SettingsSection::Notifications),
    #[cfg(windows)]
    ("quick-on", SettingsSection::QuickShare),
    #[cfg(windows)]
    ("quick-taken", SettingsSection::QuickShare),
    #[cfg(windows)]
    ("quick-missing", SettingsSection::QuickShare),
    ("video-checked", SettingsSection::Video),
    ("video-failed", SettingsSection::Video),
    ("server-typing", SettingsSection::Server),
    ("server-wrong", SettingsSection::Server),
    ("server-lost", SettingsSection::Server),
    ("server-refused", SettingsSection::Server),
    #[cfg(windows)]
    ("startup-on", SettingsSection::Startup),
    #[cfg(windows)]
    ("startup-blocked", SettingsSection::Startup),
    #[cfg(windows)]
    ("startup-asking", SettingsSection::Startup),
];

/// Shows one of [`SCENES`], without asking the server or Windows.
#[cfg(any(test, debug_assertions))]
pub fn demo_scene(state: &mut AppState, token: &str) -> bool {
    #[cfg(windows)]
    use crate::startup::{Startup, Status};
    use crate::state::{Mode, PresenceLinkState::Running, Screen};
    use clarity_client::presence::PresenceState;
    let Some((_, section)) = SCENES.iter().find(|(name, _)| *name == token) else {
        return false;
    };
    let screen = Screen::Settings;
    (state.mode, state.settings.section) = (Mode::Main { screen }, *section);
    let prefs = &mut state.store.settings;
    match token {
        "profile-wrong" => state.name_draft = "clr-ABCD-EFGH".into(),
        "profile-nameless" => {
            let identity = state.store.identity.as_mut().expect("a demo has one");
            identity.set_display_name("");
            state.name_draft.clear();
        }
        "profile-unsaved" => {
            state.name_draft = "Captain Alex".into();
            let why = clarity_identity::StoreError::IdentityBusy.to_string();
            state.identity_trouble = Some(IdentityTrouble::Names(why));
        }
        "alerts-on" => prefs.group_alerts = GroupAlerts::Enabled,
        "alerts-paused" => prefs.group_alerts = GroupAlerts::Quiet,
        "alerts-unsaved" => {
            prefs.group_alerts = GroupAlerts::Enabled;
            state.settings_save = Err(clarity_identity::StoreError::NoConfigDir);
        }
        #[cfg(windows)]
        "quick-on" => prefs.quick_share = true,
        #[cfg(windows)]
        "quick-taken" => {
            use crate::quick_share::{Hotkey, Refusal};
            prefs.quick_share = true;
            let now = std::time::Instant::now();
            state.quick_hotkey = Hotkey::Unavailable(String::new(), Refusal::Taken, now);
        }
        #[cfg(windows)]
        "quick-missing" => {
            prefs.quick_share = true;
            prefs.quick_source = "a display that is somewhere else".into();
        }
        "video-checked" => {
            use clarity_client::{VideoCodecCapability, VideoCodecId as Codec};
            let entry = |codec, hardware, available| VideoCodecCapability {
                codec,
                hardware,
                available,
            };
            state.codecs = CodecScan::Ready {
                codecs: vec![
                    entry(Codec::Av1, true, false),
                    entry(Codec::Vp9, true, true),
                    entry(Codec::Vp8, false, true),
                ],
                changed: None,
            };
        }
        "video-failed" => state.codecs = CodecScan::Failed,
        "server-typing" => state.settings.address.change(&prefs.signaling_server),
        "server-wrong" => {
            state.settings.address = ServerAddress::Refused("clarity example".into());
        }
        "server-lost" => state
            .presence_view
            .show(Running(PresenceState::Reconnecting)),
        "server-refused" => state.presence_view.show(Running(PresenceState::Failed)),
        #[cfg(windows)]
        "startup-on" => state.startup = Startup::demo(Some(Status::Enabled)),
        #[cfg(windows)]
        "startup-blocked" => state.startup = Startup::demo(Some(Status::DisabledByUser)),
        #[cfg(windows)]
        "startup-asking" => state.startup = Startup::demo(None),
        _ => unreachable!("listed above"),
    }
    true
}

/// A setting or a friend counts at once, but has to be saved to outlive the
/// app.
pub fn unsaved(ui: &mut egui::Ui, pal: &Palette, state: &mut AppState) {
    if state.unsaved() {
        let sentence = "Your last change isn't saved, so it is gone when Clarity Share restarts.";
        let again = banner(ui, pal, Tone::Error, sentence, Some("Try again"));
        if again.is_some_and(|again| again.clicked()) {
            state.save_settings();
            state.save_contacts();
        }
    }
}

fn profile(ui: &mut egui::Ui, pal: &Palette, state: &mut AppState) {
    let Some(identity) = &state.store.identity else {
        return;
    };
    let (code, key) = (identity.friend_code(), identity.public_key());
    // What people see.
    let name = match identity.display_name() {
        "" => code.clone(),
        name => name.to_owned(),
    };
    let wrong = state.typed_name().err();
    let about_name = match state.name_draft.trim() {
        "" => "People in your groups and rooms see your friend code instead.",
        _ => WHO_SEES_NAME,
    };
    let note = "Give your friend code to people you want to add. It doesn't let them into your \
                groups or rooms.";
    let mut commit = false;
    SettingsGroup::new().note(note).show(ui, pal, |ui| {
        let you = SettingsRow::new(&name).avatar(&name, Presence::None);
        you.code(&code).show(ui, pal, |ui| {
            CopyButton::new("Copy friend code", &code).show(ui, pal);
        });
        let typed = Field::new("Display name", &mut state.name_draft)
            .limit(MAX_PROFILE_NAME_CHARS)
            .help(about_name)
            .hint(&code)
            .error(wrong);
        let field = settings_field(ui, pal, typed);
        if state.takes_cursor(CursorTo::DisplayName) {
            select_all(&field, &state.name_draft);
        }
        commit |= submitted(ui, &field) || field.lost_focus();
        let typed = Field::new("Device name", &mut state.device_draft)
            .limit(MAX_PROFILE_NAME_CHARS)
            .help("Only you see it, under Linked devices.")
            .hint(KIND_OF_DEVICE);
        let field = settings_field(ui, pal, typed);
        commit |= submitted(ui, &field) || field.lost_focus();
        if let Some(IdentityTrouble::Names(why)) = &state.identity_trouble {
            let sentence = format!("Your change isn't saved. {why}");
            let row = SettingsRow::error(&sentence).icon(Icon::Warning);
            commit |= row.show(ui, pal, |ui| {
                Button::neutral("Try again").show(ui, pal).clicked()
            });
        }
    });
    if commit {
        state.commit_names();
    }
    let note = "Your identity lives on this device only. If you lose the device, you get a new \
                friend code. A recovery code brings back your groups.";
    let mut replace = false;
    SettingsGroup::new()
        .title("Identity")
        .note(note)
        .show(ui, pal, |ui| {
            let sub = "You get a new friend code and lose access to your groups and direct \
                       messages.";
            replace = settings_row(ui, pal, "Replace your identity", sub, |ui| {
                Button::danger("Replace").show(ui, pal).clicked()
            });
            if let Some(IdentityTrouble::Replacement(why)) = &state.identity_trouble {
                let sentence = format!("Your identity is still the same. {why}");
                let row = SettingsRow::error(&sentence).icon(Icon::Warning);
                row.show(ui, pal, |_| {});
            }
        });
    if replace {
        state.set_overlay(Overlay::ReplaceIdentity { public_key: key });
    }
}

fn appearance(ui: &mut egui::Ui, pal: &Palette, state: &mut AppState) {
    let zoom = &mut state.store.settings.zoom;
    let now = main_window::shown(ui.ctx());
    let sub = match now < *zoom {
        true => format!("This window has room for {now}%. Make it larger for more."),
        false => "Ctrl and +, − or 0 change it anywhere.".to_owned(),
    };
    let names = main_window::ZOOMS.map(|zoom| (zoom, format!("{zoom}%")));
    let options: Vec<_> = names.iter().map(|(zoom, name)| (*zoom, &**name)).collect();
    let picked = settings_group(ui, pal, None, |ui| {
        settings_row(ui, pal, "Zoom", &sub, |ui| {
            Select::new("Zoom").show(ui, pal, &options, *zoom)
        })
    });
    if let Some(picked) = picked {
        *zoom = picked;
        state.save_settings();
    }
    let sub = match ui.style().animation_time > 0.0 {
        true => "Turn it off, and each one waits for a press.",
        false => "Your system asks for less motion, so they wait for a press either way.",
    };
    let play = &mut state.store.settings.play_gifs;
    let changed = settings_group(ui, pal, None, |ui| {
        toggle(ui, pal, "Play GIFs by themselves", sub, play)
    });
    if changed {
        state.save_settings();
    }
}

fn notifications(ui: &mut egui::Ui, pal: &Palette, state: &mut AppState, groups: &mut Groups) {
    #[cfg(windows)]
    notification_sounds(ui, pal, state, groups);
    let mode = state.store.settings.group_alerts;
    let mut next = None;
    let note = match groups.has_notification_choices() {
        true => {
            "Each conversation has its own choice below. A muted one still counts what you \
             haven't read."
        }
        false => "",
    };
    SettingsGroup::new()
        .title("Messages")
        .note(note)
        .show(ui, pal, |ui| {
            let sub =
                "Group and direct messages, with optional room chat. Alerts hide names and text.";
            let on = mode != GroupAlerts::Off;
            next = settings_switch(ui, pal, "New messages", sub, on).map(|on| match on {
                true => GroupAlerts::Enabled,
                false => GroupAlerts::Off,
            });
            // The menu of the tray icon does the same.
            let (pause, paused) = (
                SettingsRow::new("Pause for now"),
                SettingsRow::new("Paused").icon_colored(Icon::BellOff, pal.amber),
            );
            let other = match mode {
                GroupAlerts::Off => None,
                GroupAlerts::Enabled => Some((pause, "Pause", GroupAlerts::Quiet)),
                GroupAlerts::Quiet => Some((paused, "Resume", GroupAlerts::Enabled)),
            };
            if let Some((row, label, other)) = other {
                let row = row.sub("Message notifications stay paused until you resume.");
                let button = Button::neutral(label);
                if row.show(ui, pal, |ui| button.show(ui, pal).clicked()) {
                    next = Some(other);
                }
            }
            if let Some(trouble) = groups.alert_trouble().filter(|_| on) {
                let row = SettingsRow::new(trouble).icon_colored(Icon::Warning, pal.amber);
                row.show(ui, pal, |_| {});
            }
        });
    if let Some(next) = next {
        state.set_group_alerts(next);
    }
    let mut changed = false;
    if state.store.settings.group_alerts != GroupAlerts::Off {
        settings_group(ui, pal, None, |ui| {
            let rules = &mut state.store.settings.notification_rules;
            #[cfg(windows)]
            {
                changed |= toggle(
                    ui,
                    pal,
                    "Play message sounds",
                    "Turn off to keep just the visual alerts.",
                    &mut rules.message_sound,
                );
            }
            changed |= toggle(
                ui,
                pal,
                "Include room chat",
                "Only when you aren't reading the latest messages.",
                &mut rules.room_chat,
            );
        });
    }
    #[cfg(windows)]
    settings_group(ui, pal, Some("Call and sharing sounds"), |ui| {
        let rules = &mut state.store.settings.notification_rules;
        changed |= toggle(
            ui,
            pal,
            "Somebody starts or stops watching my screen",
            "When viewers join or leave a live room or watch your screen in a call.",
            &mut rules.audience,
        );
        changed |= toggle(
            ui,
            pal,
            "Somebody joins or leaves my call",
            "",
            &mut rules.call_members,
        );
        changed |= toggle(
            ui,
            pal,
            "Shared screens in my call",
            "When someone shares or a screen I'm watching ends.",
            &mut rules.shared_screens,
        );
    });
    settings_group(ui, pal, Some("Rooms"), |ui| {
        let prefs = &mut state.store.settings;
        let notices = [
            ("Somebody asks to join my room", &mut prefs.notify_requests),
            #[cfg(windows)]
            (
                "A pinned friend starts sharing",
                &mut prefs.notify_favorites,
            ),
            #[cfg(windows)]
            (
                "Show a banner when someone joins or leaves my room",
                &mut prefs.notify_viewers,
            ),
            #[cfg(windows)]
            (
                "Show a banner when the first viewer sees my screen",
                &mut prefs.notify_first_frame,
            ),
        ];
        for (title, on) in notices {
            changed |= toggle(ui, pal, title, "", on);
        }
    });
    if groups.notification_choices(ui, pal, &mut state.store) {
        #[cfg(windows)]
        state.tray.sounds.messages_changed();
        changed = true;
    }
    if changed {
        #[cfg(windows)]
        crate::notification_sound::sync(state, groups);
        state.save_settings();
    }
}

#[cfg(windows)]
fn notification_sounds(ui: &mut egui::Ui, pal: &Palette, state: &mut AppState, groups: &Groups) {
    use crate::notification_sound::{Alert, Cue, Sounds};
    use clarity_identity::NotificationSounds::{Normal, Off, Soft};
    let options = [(Off, "Off"), (Soft, "Soft"), (Normal, "Normal")];
    let level = state.store.settings.notification_sounds;
    let title = "Notification sounds";
    let quiet = crate::notification_sound::quiet(state, groups);
    let sub = match state.tray.sounds {
        Sounds::Waiting {
            alert: Alert::Preview(_),
            ..
        } => "Loading preview…",
        Sounds::PreviewFailed => "Couldn't play the preview. Check Voice and audio.",
        _ => quiet.unwrap_or("Alerts and Quick Share use your call speakers."),
    };
    let ready = quiet.is_none() && !state.tray.sounds.busy();
    let (picked, preview) = settings_group(ui, pal, None, |ui| {
        let picked = settings_row(ui, pal, title, sub, |ui| {
            segmented(ui, pal, title, &options, level)
        });
        let preview = settings_row(ui, pal, "Sound to preview", "", |ui| {
            if let Some(cue) =
                Select::new("Sound to preview").show(ui, pal, &Cue::CHOICES, state.settings.preview)
                && cue != state.settings.preview
            {
                state.settings.preview = cue;
                state.tray.sounds.preview_changed();
            }
            Button::neutral("Preview")
                .enabled(ready)
                .show(ui, pal)
                .clicked()
        });
        (picked, preview)
    });
    if let Some(level) = picked {
        state.store.settings.notification_sounds = level;
        crate::notification_sound::sync(state, groups);
        state.save_settings();
    }
    if preview {
        crate::notification_sound::preview(state, groups, ui.ctx());
    }
}

/// A switch over a saved setting. True when it changed.
pub fn toggle(ui: &mut egui::Ui, pal: &Palette, title: &str, sub: &str, on: &mut bool) -> bool {
    let next = settings_switch(ui, pal, title, sub, *on);
    if let Some(next) = next {
        *on = next;
    }
    next.is_some()
}

fn screen_sharing(ui: &mut egui::Ui, pal: &Palette, state: &mut AppState) {
    const SIZES: [(&str, &str); 2] = [("2560 × 1440", "1440p"), ("1920 × 1080", "1080p")];
    let prefs = &mut state.store.settings;
    let mut changed = false;
    let calls = "In calls the picture is at most 1080p.";
    let group = SettingsGroup::new().title("Picture").note(calls);
    group.show(ui, pal, |ui| {
        let now = prefs.capture_profile;
        let sub = about_profile(now);
        let picked = settings_row(ui, pal, "Best for", sub, |ui| best_for(ui, pal, now));
        if let Some(profile) = picked {
            prefs.capture_profile = profile;
            changed = true;
        }
        let size = usize::from(!prefs.max_capture.starts_with("2560"));
        let sub = format!("Up to {}. Larger screens are scaled down.", SIZES[size].0);
        let sizes = [(0, SIZES[0].1), (1, SIZES[1].1)];
        let picked = settings_row(ui, pal, "Largest size", &sub, |ui| {
            segmented(ui, pal, "Largest size", &sizes, size)
        });
        if let Some(size) = picked {
            prefs.max_capture = SIZES[size].0.to_owned();
            changed = true;
        }
        #[cfg(windows)]
        {
            let title = "Adjust HDR colors";
            let sub = "For HDR displays that look washed out to others. Experimental, needs \
                       Direct3D 12.";
            changed |= toggle(ui, pal, title, sub, &mut prefs.hdr_tone_mapping);
        }
    });
    settings_group(ui, pal, Some("Rooms"), |ui| {
        let title = "Share sound";
        let sub = AudioScope::about_setting();
        changed |= toggle(ui, pal, title, sub, &mut prefs.include_system_audio);
        #[cfg(windows)]
        {
            let title = "Close empty rooms";
            let sub = "Five minutes after the last person leaves. Counts for an open room, too.";
            changed |= toggle(ui, pal, title, sub, &mut prefs.close_when_empty);
        }
    });
    if changed {
        state.save_settings();
    }
}

/// Who can see and read what. Everything here is true whatever is set below.
fn privacy(ui: &mut egui::Ui, pal: &Palette) {
    settings_group(ui, pal, None, |ui| {
        for (icon, title, sub) in [
            (
                Icon::Eye,
                "Friends see when you're online",
                "And which room you have open. Each group has its own setting for this.",
            ),
            (
                Icon::Server,
                "Group messages stay on your server",
                "So do direct messages and files. Whoever runs the server can read them.",
            ),
            (
                Icon::Chat,
                "Room chat disappears",
                "Its messages are gone when you leave the room.",
            ),
        ] {
            let row = SettingsRow::new(title).sub(sub).icon(icon);
            row.show(ui, pal, |_| {});
        }
    });
}

/// The address under Server and network.
///
/// ```text
/// Shown           --"Change"-->                   Opening, with the address in use
/// any             --"Use" for a link's server-->  Opening, with that address
/// Opening         --its field takes the cursor--> Typing, all of it selected
/// Typing          --Connect, Enter: not one-->    Refused, and says why
/// Refused         --the text changes-->           Typing
/// Typing          --Connect, Enter: an address--> Closing, and Clarity moves there
/// Typing, Refused --Cancel, Esc-->                Closing
/// Closing         --"Change" takes the focus-->   Shown
/// any             --another section or page-->    Shown
/// ```
///
/// Nothing connects to a new address before the user says so. No terminal
/// state.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum ServerAddress {
    #[default]
    Shown,
    Opening(String),
    Typing(String),
    Refused(String),
    Closing,
}

impl ServerAddress {
    pub fn is_open(&self) -> bool {
        self.text().is_some()
    }

    fn text(&self) -> Option<&str> {
        match self {
            Self::Opening(text) | Self::Typing(text) | Self::Refused(text) => Some(text),
            Self::Shown | Self::Closing => None,
        }
    }

    /// Asks about this address, and does nothing with it yet.
    pub fn change(&mut self, to: &str) {
        *self = Self::Opening(to.to_owned());
    }

    /// Closes the field without a new address.
    pub fn close(&mut self) {
        if self.is_open() {
            *self = Self::Closing;
        }
    }

    /// The field was drawn, with this in it now.
    fn typed(&mut self, now: String) {
        if self.is_open() && !matches!(self, Self::Refused(old) if *old == now) {
            *self = Self::Typing(now);
        }
    }

    /// The address to move to, unless it is the one in use or none at all.
    fn submit(&mut self, in_use: &str) -> Option<String> {
        let text = self.text()?.to_owned();
        let Some(address) = typed_server(&text) else {
            *self = Self::Refused(text);
            return None;
        };
        *self = Self::Closing;
        (server_address(in_use).as_ref() != Some(&address)).then_some(address)
    }

    /// True once after the field has closed.
    fn returned(&mut self) -> bool {
        let closing = *self == Self::Closing;
        if closing {
            *self = Self::Shown;
        }
        closing
    }
}

/// The address of a server in what somebody typed or pasted, which may be the
/// link of a room, and then keeps nothing of its secret. Encrypted unless they
/// say `http://` themselves.
pub fn server_address(typed: &str) -> Option<String> {
    let typed = typed.trim();
    let whole = match typed.contains("://") {
        true => typed.to_owned(),
        false => format!("https://{typed}"),
    };
    let url = url::Url::parse(&whole).ok()?;
    let web = matches!(url.scheme(), "https" | "http");
    // The name before an @ is not the server, although it can look like one.
    let plain = url.username().is_empty() && url.password().is_none();
    (web && plain).then(|| url.origin().ascii_serialization())
}

/// The same in what somebody typed just now. A word alone names no server. It is
/// more likely a code, which belongs neither in the settings nor in a question to
/// whoever looks up names.
pub fn typed_server(typed: &str) -> Option<String> {
    let around = |c: char| !(c.is_alphanumeric() || matches!(c, '[' | ']' | '/'));
    let typed = typed.trim_matches(around);
    let name = typed.split(['/', '?', '#']).next()?;
    let named = name.contains(['.', ':']) || name.eq_ignore_ascii_case("localhost");
    named.then(|| server_address(typed)).flatten()
}

/// Clarity Share used to save an address as it was typed, and that could be a
/// link with its secret. Leaves only the server of it, and says whether there
/// was more.
pub fn keep_only_the_server(settings: &mut clarity_identity::Settings) -> bool {
    let saved = &settings.signaling_server;
    let Some(server) = server_address(saved).filter(|server| server != saved) else {
        return false;
    };
    // The account that this device uses there is known by the same address.
    if let Some(linked) = &mut settings.linked_account
        && linked.server == *saved
    {
        linked.server.clone_from(&server);
    }
    settings.signaling_server = server;
    true
}

/// Below the field for your own name, here and in the first run.
pub const WHO_SEES_NAME: &str = "Friends and people in your groups and rooms see this name.";

/// What to say when [`typed_server`] finds none.
const NOT_A_SERVER: &str =
    "That isn't the address of a server. One looks like https://clarity.example.";

/// What is typed is only used on "Connect" or Enter, because another server
/// ends the call and has other groups.
fn address_row(
    ui: &mut egui::Ui,
    pal: &Palette,
    row: SettingsRow,
    place: &mut ServerAddress,
    in_use: &str,
) -> Option<String> {
    let Some(mut typed) = place.text().map(str::to_owned) else {
        let change = row.show(ui, pal, |ui| Button::neutral("Change").show(ui, pal));
        if place.returned() {
            change.request_focus();
        }
        if change.clicked() {
            place.change(in_use);
        }
        return None;
    };
    let refused = matches!(place, ServerAddress::Refused(_));
    let ready = !typed.trim().is_empty();
    let field = Field::new("Server address", &mut typed)
        .hint("https://clarity.example")
        .error(refused.then_some(NOT_A_SERVER))
        .mono();
    let (field, [connect, cancel]) = row.edit(ui, pal, field, |ui| {
        let connect = Button::primary("Connect").enabled(ready);
        [connect, Button::ghost("Cancel")].map(|button| button.show(ui, pal).clicked())
    });
    if matches!(place, ServerAddress::Opening(_)) {
        select_all(&field, &typed);
    }
    place.typed(typed);
    let entered = submitted(ui, &field);
    if cancel {
        place.close();
        return None;
    }
    let to = (entered || connect).then(|| place.submit(in_use)).flatten();
    if connect && matches!(place, ServerAddress::Refused(_)) {
        field.request_focus();
    }
    to
}

fn server(ui: &mut egui::Ui, pal: &Palette, state: &mut AppState) {
    let (tone, status) = state.presence_view.link.banner();
    let (color, wrong) = match tone {
        state::Tone::Good => (pal.green, None),
        state::Tone::Pending => (pal.amber, None),
        state::Tone::Bad => (pal.red, Some(status)),
    };
    let in_use = state.store.settings.signaling_server.clone();
    // The color is about the server in use, not about what is being typed.
    let color = match state.settings.address.text() {
        Some(_) => pal.text_muted,
        None => color,
    };
    let note = "Your groups belong to the server they are on. Changing it ends your call.";
    let mut to = None;
    SettingsGroup::new().note(note).show(ui, pal, |ui| {
        let row = SettingsRow::new(&in_use).news(status).wrong(wrong);
        let row = row.icon_colored(Icon::Server, color);
        to = address_row(ui, pal, row, &mut state.settings.address, &in_use);
    });
    if let Some(server) = to {
        state.connect_to(server);
    }
    let mut relay = false;
    SettingsGroup::new()
        .title("Rooms and group calls")
        .note("Applies when you next join a room or group call.")
        .show(ui, pal, |ui| {
            let title = "Always relay through my server";
            let sub = "Send room and call media through your server. Otherwise calls start peer to peer \
                       and can shift listeners or viewers to the server when upload is limited.";
            let on = &mut state.store.settings.always_relay;
            relay = toggle(ui, pal, title, sub, on);
        });
    if relay {
        state.save_settings();
    }
    if let Some(identity) = &state.store.identity {
        let key = group_creator_key(identity.public_key());
        SettingsGroup::new()
            .title("For whoever runs the server")
            .note("They set GROUPS_CREATOR_KEY to your public key to let you create groups.")
            .show(ui, pal, |ui| {
                SettingsRow::new("Your public key")
                    .code(&key)
                    .show(ui, pal, |ui| {
                        CopyButton::new("Copy public key", &key).show(ui, pal);
                    });
            });
    }
}

#[cfg(windows)]
fn startup(ui: &mut egui::Ui, pal: &Palette, state: &mut AppState) {
    settings_group(ui, pal, None, |ui| {
        state.startup.row(ui, pal);
        let title = "Keep running when I close the window";
        let sub = "Messages and calls still reach you. To quit, use the icon in the system tray.";
        let keep = &mut state.store.settings.keep_running;
        if toggle(ui, pal, title, sub, keep) {
            state.save_settings();
        }
    });
}

fn about(ui: &mut egui::Ui, pal: &Palette, _state: &mut AppState) {
    const LOGO: f32 = 40.0;
    #[cfg(any(windows, test))]
    let version = _state.updates.version();
    #[cfg(not(any(windows, test)))]
    let version = env!("CARGO_PKG_VERSION");
    settings_group(ui, pal, None, |ui| {
        settings_block(ui, pal, |ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 14.0;
                let logo = egui::include_image!("../assets/clarity-logo.svg");
                ui.add(egui::Image::new(logo).fit_to_exact_size(egui::Vec2::splat(LOGO)));
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = 2.0;
                    ui.add(plain(strong("Clarity Share", 16.0, pal.text_bright)));
                    ui.add(plain(text(
                        format!("Version {version}"),
                        13.0,
                        pal.text_muted,
                    )));
                });
            });
        });
    });
    #[cfg(any(windows, test))]
    crate::updates::settings(ui, pal, _state);
}

/// What this computer can encode.
///
/// ```text
/// Idle     --Video is drawn-->                 Scanning
/// Scanning --the worker answers-->             Ready
/// Scanning --the worker fails-->               Failed
/// Ready    --the user checks again-->          Scanning  and knows what there was before
/// Failed   --the user tries again-->           Scanning  and knows that there was nothing
/// Ready    --the user opens Video again-->     Ready     the news of a second look are read
/// Failed   --the user opens Video again-->     Idle
/// ```
///
/// Each scan has a worker and a reply channel of its own, so a late answer
/// dies with it. Ready stays until Clarity quits. No terminal state.
pub enum CodecScan {
    Idle,
    Scanning {
        answer: Receiver<Codecs>,
        /// Only when the user asked for another look.
        before: Option<Codecs>,
    },
    Ready {
        codecs: Codecs,
        /// Whether another look found something else.
        changed: Option<bool>,
    },
    Failed,
}

type Codecs = Vec<VideoCodecCapability>;

/// Sees only what there was when Clarity started.
fn codecs_at_start() -> Option<Codecs> {
    Some(clarity_client::video_codec_inventory())
}

/// Sees also what was installed since then.
fn codecs_by_now() -> Option<Codecs> {
    clarity_client::look_for_plugins().ok()?;
    codecs_at_start()
}

/// Where a codec would do its work. None when it can't work here.
fn place(codecs: &[VideoCodecCapability], codec: VideoCodecId) -> Option<&'static str> {
    let known = codecs.iter().find(|entry| entry.codec == codec);
    let works = known.filter(|entry| entry.available)?;
    Some(match works.hardware {
        true => "On your graphics card",
        false => "On your processor",
    })
}

impl CodecScan {
    pub fn reopen(&mut self) {
        match self {
            Self::Ready { changed, .. } => *changed = None,
            Self::Failed => *self = Self::Idle,
            Self::Idle | Self::Scanning { .. } => {}
        }
    }

    /// Let a test window answer each scan when it has seen the busy button.
    #[cfg(test)]
    pub(crate) fn test_scans(ctx: &egui::Context) -> Receiver<Sender<Codecs>> {
        let (requests, scans) = channel();
        ctx.data_mut(|data| data.insert_temp(egui::Id::NULL, requests));
        scans
    }

    /// Asks `look` on a thread of its own. None means that it failed.
    fn scan(&mut self, ctx: &egui::Context, look: fn() -> Option<Codecs>) {
        let (sender, answer) = channel();
        let ctx = ctx.clone();
        self.look(answer);
        #[cfg(test)]
        if let Some(requests) =
            ctx.data(|data| data.get_temp::<Sender<Sender<Codecs>>>(egui::Id::NULL))
        {
            requests.send(sender).unwrap();
            return;
        }
        std::thread::spawn(move || {
            if let Some(codecs) = look() {
                let _ = sender.send(codecs);
            }
            ctx.request_repaint();
        });
    }

    pub(crate) fn look(&mut self, answer: Receiver<Codecs>) {
        let before = match std::mem::replace(self, Self::Idle) {
            Self::Ready { codecs, .. } => Some(codecs),
            Self::Failed => Some(vec![]),
            Self::Idle | Self::Scanning { .. } => None,
        };
        *self = Self::Scanning { answer, before };
    }

    fn poll(&mut self, ctx: &egui::Context) {
        match self {
            Self::Idle => self.scan(ctx, codecs_at_start),
            Self::Scanning { answer, before } => match answer.try_recv() {
                Ok(codecs) => {
                    let moved = |before: Codecs| {
                        let mut all = VideoCodecId::ALL.into_iter();
                        all.any(|codec| place(&before, codec) != place(&codecs, codec))
                    };
                    let changed = before.take().map(moved);
                    *self = Self::Ready { codecs, changed };
                }
                Err(TryRecvError::Disconnected) => *self = Self::Failed,
                Err(TryRecvError::Empty) => ctx.request_repaint_after(Duration::from_millis(100)),
            },
            Self::Ready { .. } | Self::Failed => {}
        }
    }

    fn place(&self, codec: VideoCodecId) -> Option<&'static str> {
        match self {
            Self::Idle | Self::Scanning { .. } => Some("Checking…"),
            Self::Failed => Some("Not checked"),
            Self::Ready { codecs, .. } => place(codecs, codec),
        }
    }

    /// For a user who asked for another look.
    fn news(&self) -> &'static str {
        match self {
            Self::Scanning {
                before: Some(_), ..
            } => "Checking…",
            Self::Ready {
                changed: Some(true),
                ..
            } => "The list above has changed.",
            Self::Ready {
                changed: Some(false),
                ..
            } => "Nothing new was found.",
            _ => "",
        }
    }
}

/// The ranked codec list: every codec the engine knows, in the user's order,
/// each labelled hardware or software so the ranking is an informed choice.
/// Reordering persists the full explicit ranking.
fn video(ui: &mut egui::Ui, pal: &Palette, state: &mut AppState, groups: &Groups) {
    state.codecs.poll(ui.ctx());
    // Effective order: the persisted ranking's known ids, then anything it
    // does not mention in the engine's default order, so a codec added by a
    // newer build appears rather than vanishing.
    let mut order: Vec<VideoCodecId> = Vec::new();
    let ranking = state.store.settings.codec_ranking.iter();
    for id in ranking
        .filter_map(|id| VideoCodecId::parse(id))
        .chain(VideoCodecId::ALL)
    {
        if !order.contains(&id) {
            order.push(id);
        }
    }
    let known = matches!(state.codecs, CodecScan::Ready { .. });
    let works = |codec: &&VideoCodecId| state.codecs.place(**codec).is_some();
    let first = order.iter().find(works).filter(|_| known).copied();
    let last = order.len() - 1;
    // Nothing may use the media engine while its parts change. A room that
    // ended uses nothing.
    let shares = state.session.hosting().is_some_and(|view| view.running());
    let watches = state.session.watching().is_some_and(|view| !view.ended());
    let busy = if shares || watches || groups.call().is_some() {
        Some("Not during a room or a call.")
    } else {
        let busy = groups.uses_media();
        #[cfg(windows)]
        let busy = busy || state.tray.sounds.busy();
        busy.then_some("Not while you record or play something.")
    };
    let (mut moved, mut again) = (None, false);
    let note = "Viewers get the first one that they can play. Your graphics card does it almost \
                for free. Your processor works hard for a large picture.";
    SettingsGroup::new()
        .title("Formats, best first")
        .note(note)
        .show(ui, pal, |ui| {
            for (index, codec) in order.iter().enumerate() {
                let name = codec.label();
                let place = state.codecs.place(*codec);
                let row = SettingsRow::new(name).sub(place.unwrap_or("Not on this computer"));
                keyed(ui, ("codec", codec.id()), |ui| {
                    row.show(ui, pal, |ui| {
                        if first == Some(*codec) {
                            tag(ui, pal, "First choice");
                        }
                        keyed(ui, "move", |ui| {
                            let up = format!("Move {name} up");
                            let up = IconButton::new(Icon::ArrowUp, &up).enabled(index > 0);
                            if up.show(ui, pal).clicked() {
                                moved = Some((index, index - 1));
                            }
                            let down = format!("Move {name} down");
                            let down = IconButton::new(Icon::ArrowDown, &down);
                            if down.enabled(index < last).show(ui, pal).clicked() {
                                moved = Some((index, index + 1));
                            }
                        });
                    });
                });
            }
            if matches!(state.codecs, CodecScan::Failed) {
                let sentence = "Clarity Share couldn't check what this computer can do.";
                let row = SettingsRow::error(sentence).icon(Icon::Warning);
                again = row.show(ui, pal, |ui| {
                    Button::neutral("Try again").show(ui, pal).clicked()
                });
                return;
            }
            let row = SettingsRow::new("Installed a new driver or codec?");
            let row = match busy {
                None => row.news(state.codecs.news()),
                Some(why) => row.sub(why),
            };
            again = row.show(ui, pal, |ui| {
                let check = Button::neutral("Check again").enabled(busy.is_none());
                let check = check.busy(!known);
                check.show(ui, pal).clicked()
            });
        });
    if again && busy.is_none() {
        state.codecs.scan(ui.ctx(), codecs_by_now);
        // What a room needs may be there by now as well.
        state.room.check.check_again();
    } else if again {
        state.codecs.scan(ui.ctx(), codecs_at_start);
    }
    if let Some((from, to)) = moved {
        order.swap(from, to);
        state.store.settings.codec_ranking = order.iter().map(|id| id.id().to_owned()).collect();
        state.save_settings();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scan_results_are_cached_and_disconnected_workers_report_failure() {
        let ctx = egui::Context::default();
        let mut scan = CodecScan::Idle;
        let (tx, rx) = channel();
        scan.look(rx);
        scan.poll(&ctx);
        assert!(matches!(scan, CodecScan::Scanning { .. }));
        tx.send(Vec::new()).unwrap();
        scan.poll(&ctx);
        scan.poll(&ctx);
        scan.reopen();
        assert!(matches!(scan, CodecScan::Ready { .. }));
        let (tx, rx) = channel();
        drop(tx);
        scan.look(rx);
        scan.poll(&ctx);
        scan.poll(&ctx);
        assert!(matches!(scan, CodecScan::Failed), "it doesn't try forever");
        scan.reopen();
        assert!(matches!(scan, CodecScan::Idle));
    }

    #[test]
    fn a_second_look_forgets_what_the_first_one_found_and_says_what_is_new() {
        const CODEC: VideoCodecId = VideoCodecId::Vp8;
        fn all() -> Option<Codecs> {
            let codec = |codec| VideoCodecCapability {
                codec,
                hardware: false,
                available: true,
            };
            Some(VideoCodecId::ALL.map(codec).into())
        }
        let ctx = egui::Context::default();
        let mut scan = CodecScan::Idle;
        let mut after = |look: fn() -> Option<Codecs>| {
            scan.scan(&ctx, look);
            assert_eq!(scan.place(CODEC), Some("Checking…"));
            while matches!(scan, CodecScan::Scanning { .. }) {
                scan.poll(&ctx);
                std::thread::yield_now();
            }
            (scan.place(CODEC), scan.news())
        };
        let works = Some("On your processor");
        assert_eq!(after(all), (works, ""), "nobody asked for the first one");
        assert_eq!(after(all), (works, "Nothing new was found."));
        assert_eq!(
            after(|| Some(vec![])),
            (None, "The list above has changed.")
        );
        assert_eq!(after(|| None), (Some("Not checked"), ""));
        assert_eq!(after(all), (works, "The list above has changed."));
        scan.reopen();
        assert_eq!((scan.place(CODEC), scan.news()), (works, ""));
    }

    #[test]
    fn a_server_address_is_found_in_what_people_type_or_paste() {
        for (typed, address) in [
            ("https://clarity.example", "https://clarity.example"),
            (" clarity.example ", "https://clarity.example"),
            ("Clarity.Example/", "https://clarity.example"),
            ("clarity.example:8443", "https://clarity.example:8443"),
            ("https://clarity.example:443", "https://clarity.example"),
            ("http://127.0.0.1:3000/", "http://127.0.0.1:3000"),
            ("http://localhost:3000", "http://localhost:3000"),
            // The secret of a pasted link stays out of the settings.
            (
                "https://clarity.example/r/ABC?access=public#secret",
                "https://clarity.example",
            ),
            (
                "clarity.example/join#0123456789abcdef0123456789abcdef",
                "https://clarity.example",
            ),
            (
                "https://clarity.example/link#K7QM4RTX9P",
                "https://clarity.example",
            ),
        ] {
            assert_eq!(server_address(typed).as_deref(), Some(address), "{typed}");
        }
        for typed in [
            "",
            "   ",
            "https://",
            "ftp://clarity.example",
            "clarity example",
            "https://clarity.example@evil.example",
            "https://someone:secret@clarity.example",
        ] {
            assert_eq!(server_address(typed), None, "{typed}");
        }
    }

    #[test]
    fn a_word_alone_is_no_server_because_it_can_be_a_code() {
        for (typed, address) in [
            ("clarity.example", "https://clarity.example"),
            ("(https://clarity.example/).", "https://clarity.example"),
            ("chat.maxx.de.", "https://chat.maxx.de"),
            ("nas:8787", "https://nas:8787"),
            ("http://nas", "http://nas"),
            ("Localhost", "https://localhost"),
            ("[::1]:8787", "https://[::1]:8787"),
        ] {
            assert_eq!(typed_server(typed).as_deref(), Some(address), "{typed}");
        }
        for typed in [
            "",
            "nas",
            "k7qm4rtx9p",
            "K7QM4-RTX9P.",
            "0123456789abcdef0123456789abcde",
            "clarity/join",
            "mara@clarity.example",
        ] {
            assert_eq!(typed_server(typed), None, "{typed}");
            let mut field = ServerAddress::Typing(typed.into());
            assert_eq!(field.submit("https://clarity.example"), None);
            assert_eq!(field, ServerAddress::Refused(typed.into()));
        }
    }

    #[test]
    fn an_address_counts_only_when_the_user_says_so() {
        use ServerAddress::*;
        const NOW: &str = "https://clarity.example/";
        let mut place = Shown;
        place.change(NOW);
        assert_eq!(place, Opening(NOW.into()));
        place.typed(NOW.into());
        assert_eq!(place, Typing(NOW.into()));
        place.typed("no server".into());
        assert_eq!(place.submit(NOW), None);
        assert_eq!(place, Refused("no server".into()));
        place.typed("no server".into());
        assert_eq!(place, Refused("no server".into()), "until it is edited");
        place.typed("other.example".into());
        assert_eq!(place, Typing("other.example".into()));
        assert_eq!(place.submit(NOW).as_deref(), Some("https://other.example"));
        assert_eq!(place, Closing);
        assert!(place.returned() && !place.returned());
        assert_eq!(place, Shown);
        // The same server is no change, however it is written.
        place.change(NOW);
        place.typed("clarity.example".into());
        assert_eq!(place.submit(NOW), None);
        assert_eq!(place, Closing);
        // Leaving it changes nothing either.
        for open in [Opening(NOW.into()), Typing("x".into()), Refused("x".into())] {
            place = open;
            assert!(place.is_open());
            place.close();
            assert_eq!(place, Closing);
        }
        for closed in [Shown, Closing] {
            place = closed.clone();
            place.close();
            place.typed("late".into());
            assert_eq!(place.submit(NOW), None);
            assert_eq!(place, closed);
        }
    }
}
