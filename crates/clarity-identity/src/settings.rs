//! User-editable client settings. `#[serde(default)]` means a config file
//! written by an older build gains new fields at their defaults rather than
//! failing to load.

use serde::{Deserialize, Deserializer, Serialize, de::DeserializeOwned};
use serde_json::{Map, Value};
use std::collections::BTreeMap;

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum CaptureProfile {
    /// Sharp at 30 fps — the default, tuned for text and UI.
    #[default]
    Text,
    /// Smooth at 60 fps — for motion.
    Motion,
}

impl CaptureProfile {
    pub fn title(self) -> &'static str {
        match self {
            CaptureProfile::Text => "Text",
            CaptureProfile::Motion => "Motion",
        }
    }

    pub fn fps(self) -> u32 {
        match self {
            CaptureProfile::Text => 30,
            CaptureProfile::Motion => 60,
        }
    }
}

/// Local group alerts start Off. Explicit opt-in enables background
/// monitoring. Quiet suspends it until resumed. Off revokes opt-in.
/// No terminal state. No mode exposes conversation details.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum GroupAlerts {
    #[default]
    Off,
    Enabled,
    Quiet,
}

/// The level of desktop notifications on this device. Choosing a level
/// never subscribes the user to a notification.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum NotificationSounds {
    Off,
    #[default]
    Soft,
    Normal,
}

/// Local overrides never change a channel's acknowledged notification mode.
/// A group covers its text and voice channels. Voice mutes survive a group
/// mute and take effect again when the group is unmuted.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct Muted {
    server: String,
    account: String,
    group: String,
    voice: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct NotificationRules {
    /// Sound for an allowed message. The message subscription is separate.
    pub message_sound: bool,
    /// Include temporary room chat when New messages is on.
    pub room_chat: bool,
    pub audience: bool,
    pub call_members: bool,
    pub shared_screens: bool,
    muted: Vec<Muted>,
}

impl Default for NotificationRules {
    fn default() -> Self {
        Self {
            message_sound: true,
            room_chat: true,
            audience: true,
            call_members: true,
            shared_screens: true,
            muted: Vec::new(),
        }
    }
}

impl NotificationRules {
    /// The exact choice for a group (None) or one of its voice channels.
    pub fn muted(&self, server: &str, account: &str, group: &str, voice: Option<&str>) -> bool {
        self.muted.iter().any(|item| {
            item.server == server
                && item.account == account
                && item.group == group
                && item.voice.as_deref() == voice
        })
    }

    pub fn set_muted(
        &mut self,
        server: &str,
        account: &str,
        group: &str,
        voice: Option<&str>,
        on: bool,
    ) {
        let target = Muted {
            server: server.into(),
            account: account.into(),
            group: group.into(),
            voice: voice.map(str::to_owned),
        };
        self.muted.retain(|old| old != &target);
        if on {
            self.muted.push(target);
        }
    }
}

/// The groups account this device uses when it is not its own: one that
/// gave this device access, or one that was recovered here. It counts only
/// for this server and this device. All three are public, and the server
/// alone decides who may use an account.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LinkedAccount {
    pub server: String,
    /// The public key of this device, as Base64.
    pub device: String,
    /// The public key of the account, as Base64.
    pub account: String,
    /// A recovery code moved it here, and only another one brings it back.
    #[serde(default)]
    pub recovered: bool,
}

/// Where the window of the app was, and how large, while it did not fill the display.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct WindowPlace {
    /// In pixels, from the corner of the main display.
    pub left: i32,
    pub top: i32,
    /// Without the scale of the display.
    pub width: u32,
    pub height: u32,
    pub maximized: bool,
}

/// An invitation that let this device into a group. People come back with its
/// link, which is still in their messages, and this says where it led.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UsedInvitation {
    /// A digest of its code. It opens nothing.
    pub digest: String,
    /// The id of the group.
    pub group: String,
}

/// The channel selected in a group. A voice choice never grants call access.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum ChannelChoice {
    Text(String),
    Voice(String),
}

/// Device-local choices for one groups account.
#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct GroupPreferences {
    /// Server address, then group ID. Channel IDs are local to one server.
    pub channels: BTreeMap<String, BTreeMap<String, ChannelChoice>>,
    /// Microphone playback percentages by friend code, across all calls.
    pub volumes: BTreeMap<String, u16>,
}

/// What this version understands of saved values. One that it can't read, such
/// as the choice of a newer version, counts as never chosen. So it costs only
/// that choice, and nobody their friends and calls.
pub(crate) fn readable<T: Default + DeserializeOwned>(saved: Map<String, Value>) -> T {
    let fits = |(name, value): &(String, Value)| {
        let alone = Map::from_iter([(name.clone(), value.clone())]);
        serde_json::from_value::<T>(alone.into()).is_ok()
    };
    let saved: Map<_, _> = saved.into_iter().filter(fits).collect();
    serde_json::from_value(saved.into()).unwrap_or_default()
}

fn audio<'de, D: Deserializer<'de>>(saved: D) -> Result<Audio, D::Error> {
    Map::deserialize(saved).map(readable)
}

/// How many emoji can stand beside a message.
pub const QUICK_REACTIONS: usize = 5;
/// How many of the last ones are kept, which is two lines of the panel that offers them again.
const RECENT_EMOJI: usize = 16;

/// Older versions saved which of these stand beside a message.
fn quick_reactions<'de, D: Deserializer<'de>>(saved: D) -> Result<Vec<String>, D::Error> {
    const OFFERED: [&str; 5] = ["👍", "❤️", "😂", "🎉", "😮"];
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum Saved {
        Before([bool; 5]),
        Now(Vec<String>),
    }
    Ok(match Saved::deserialize(saved)? {
        Saved::Before(chosen) => {
            let offered = OFFERED.iter().zip(chosen);
            let chosen = offered.filter(|(_, chosen)| *chosen);
            chosen.map(|(emoji, _)| (*emoji).to_owned()).collect()
        }
        Saved::Now(mut chosen) => {
            chosen.truncate(QUICK_REACTIONS);
            chosen
        }
    })
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub signaling_server: String,
    pub capture_profile: CaptureProfile,
    pub max_capture: String,
    pub include_system_audio: bool,
    #[serde(deserialize_with = "audio")]
    pub audio: Audio,
    pub always_relay: bool,
    /// Windows Quick Share preferences.
    pub quick_share: bool,
    pub hdr_tone_mapping: bool,
    pub quick_key: char,
    pub quick_modifiers: String,
    pub quick_source: String,
    pub notify_first_frame: bool,
    pub favorites: Vec<String>,
    pub notify_favorites: bool,
    pub notify_viewers: bool,
    /// Somebody asks to come into the user's room while its window is not in front of them.
    pub notify_requests: bool,
    pub notification_sounds: NotificationSounds,
    pub notification_rules: NotificationRules,
    /// The emoji that stand beside a message, at most [`QUICK_REACTIONS`] of them.
    #[serde(deserialize_with = "quick_reactions")]
    pub quick_reactions: Vec<String>,
    /// The emoji used last, to write or to react, the newest first.
    pub recent_emoji: Vec<String>,
    /// GIFs move without being asked.
    pub play_gifs: bool,
    /// How large everything is drawn, in percent.
    pub zoom: u16,
    pub window: Option<WindowPlace>,
    pub group_alerts: GroupAlerts,
    /// The first run goes on. This device came with the code of another one,
    /// which brings the name along, and nobody was asked for one yet.
    pub first_run: bool,
    /// None is the account of this device.
    pub linked_account: Option<LinkedAccount>,
    /// The active groups account's friend code selects its own preferences.
    pub group_preferences: BTreeMap<String, GroupPreferences>,
    /// The latest first.
    pub used_invitations: Vec<UsedInvitation>,
    pub close_when_empty: bool,
    /// Windows: closing the window leaves Clarity running in the system tray.
    pub keep_running: bool,
    /// Whether the user was told so. That happens the first time only.
    pub told_keeps_running: bool,
    /// Check GitHub and download a signed Windows update. Restarting is always explicit.
    pub automatic_updates: bool,
    /// Whether the user knows that others see the display name. It used to stay on this device, so
    /// the profile of an older version doesn't say.
    pub told_name_shows: bool,
    pub room_access: RoomAccess,
    /// Video codec preference for sharing, best first, as stable lowercase
    /// ids (`av1`, `vp9`, `vp8`). Every ranked codec the
    /// machine can encode is offered; the viewer's answer picks the first it
    /// can decode. An empty list means the engine's default order. Unknown
    /// ids are ignored, so a newer build's ranking loads harmlessly here.
    pub codec_ranking: Vec<String>,
    /// Friend codes whose incoming requests were dismissed, so the server
    /// re-reporting them (it pushes the full pending set on every connect)
    /// does not re-nag. Dismissal is local only; the requester is not told.
    pub dismissed_requests: Vec<String>,
}

impl Settings {
    /// The user wrote or reacted with this emoji.
    pub fn used_emoji(&mut self, emoji: &str) {
        self.recent_emoji.retain(|other| other != emoji);
        self.recent_emoji.insert(0, emoji.to_owned());
        self.recent_emoji.truncate(RECENT_EMOJI);
    }

    /// Notes where an invitation led. Only the last ones stay.
    pub fn remember_invitation(&mut self, used: UsedInvitation) {
        const KEPT: usize = 20;
        let kept = &mut self.used_invitations;
        kept.retain(|other| other.digest != used.digest);
        kept.insert(0, used);
        kept.truncate(KEPT);
    }

    /// The "Max capture" choice as pixel dimensions (width, height). An
    /// unrecognized stored value falls back to the 2560 × 1440 default.
    #[must_use]
    pub fn max_capture_dimensions(&self) -> (u32, u32) {
        if self.max_capture.starts_with("1920") {
            (1920, 1080)
        } else {
            (2560, 1440)
        }
    }
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            // The Clarity signaling server this device talks to. A neutral local
            // default; set to your own deployment on the first-run screen or in
            // Settings. A room is created against it.
            signaling_server: "http://127.0.0.1:3000".to_owned(),
            capture_profile: CaptureProfile::Text,
            max_capture: "2560 × 1440".to_owned(),
            include_system_audio: true,
            audio: Audio::default(),
            always_relay: false,
            quick_share: false,
            hdr_tone_mapping: false,
            quick_key: 'S',
            quick_modifiers: "Ctrl+Alt+Shift".into(),
            quick_source: "primary".into(),
            notify_first_frame: true,
            favorites: Vec::new(),
            notify_favorites: false,
            notify_viewers: false,
            notify_requests: true,
            notification_sounds: NotificationSounds::default(),
            notification_rules: NotificationRules::default(),
            quick_reactions: ["👍", "❤️", "😂"].map(str::to_owned).to_vec(),
            recent_emoji: Vec::new(),
            play_gifs: true,
            zoom: 100,
            window: None,
            group_alerts: GroupAlerts::Off,
            first_run: false,
            linked_account: None,
            group_preferences: BTreeMap::new(),
            used_invitations: Vec::new(),
            close_when_empty: false,
            keep_running: true,
            told_keeps_running: false,
            automatic_updates: false,
            told_name_shows: false,
            room_access: RoomAccess::FriendsOnly,
            codec_ranking: Vec::new(),
            dismissed_requests: Vec::new(),
        }
    }
}

/// How the microphone opens in a call. Every call starts muted all the same.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum TalkKey {
    /// With a click, until the next one.
    #[default]
    Off,
    /// While a key is held and Clarity is in front.
    InApp,
    /// While a key is held, whatever is in front.
    Anywhere,
}

/// The sound devices of calls, and how the microphone behaves.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Audio {
    /// None follows the system.
    pub microphone: Option<SoundDevice>,
    pub speakers: Option<SoundDevice>,
    pub push_to_talk: TalkKey,
    pub noise_suppression: bool,
    pub automatic_volume: bool,
    pub echo_cancellation: bool,
}

impl Default for Audio {
    fn default() -> Self {
        Self {
            microphone: None,
            speakers: None,
            push_to_talk: TalkKey::Off,
            noise_suppression: true,
            automatic_volume: true,
            echo_cancellation: true,
        }
    }
}

/// A device somebody chose. It need not be connected now.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SoundDevice {
    /// The system's own identifier. Only this computer ever sees it.
    pub id: String,
    /// What it was called when it was chosen.
    pub name: String,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sound_choices_survive_a_restart_and_older_files_clean_up_the_microphone() {
        let device = |id: &str| SoundDevice {
            id: id.into(),
            name: "Headset".into(),
        };
        let audio = Audio {
            microphone: Some(device("in")),
            speakers: Some(device("out")),
            push_to_talk: TalkKey::Anywhere,
            echo_cancellation: false,
            ..Audio::default()
        };
        let prefs = Settings {
            audio: audio.clone(),
            ..Settings::default()
        };
        let loaded: Settings =
            serde_json::from_slice(&serde_json::to_vec(&prefs).unwrap()).unwrap();
        assert_eq!(loaded.audio, audio);
        let older: Settings = serde_json::from_str("{}").expect("parse");
        assert_eq!(older.audio, Audio::default());
        assert!(older.audio.noise_suppression && older.audio.echo_cancellation);
        assert_eq!(older.audio.push_to_talk, TalkKey::Off);
    }

    #[test]
    fn a_value_that_cannot_be_read_costs_only_that_choice() {
        let read = |saved: &str| -> Settings { readable(serde_json::from_str(saved).unwrap()) };
        for unreadable in [
            r#""audio":null"#,
            r#""audio":"loud""#,
            r#""audio":{"automatic_volume":"high"}"#,
            r#""audio":{"noise_suppression":null}"#,
            r#""audio":{"push_to_talk":"Whispering"}"#,
            r#""audio":{"microphone":{"id":"x"}}"#,
            r#""audio":{"microphone":"x"}"#,
            r#""favorites":"everyone""#,
            r#""room_access":"Nobody""#,
            r#""signaling_server":7"#,
        ] {
            let settings = read(&format!(r#"{{"always_relay":true,{unreadable}}}"#));
            assert!(settings.always_relay, "{unreadable}");
            assert_eq!(settings.audio, Audio::default(), "{unreadable}");
            let usual = Settings::default();
            assert_eq!(settings.favorites, usual.favorites);
            assert_eq!(settings.room_access, usual.room_access);
            assert_eq!(settings.signaling_server, usual.signaling_server);
        }
        let headset = r#"{"id":"1","name":"Headset"}"#;
        let settings = read(&format!(
            r#"{{"audio":{{"speakers":{headset},"noise_suppression":false,"automatic_volume":2}}}}"#
        ));
        let audio = settings.audio;
        assert_eq!(audio.speakers.map(|d| d.name).as_deref(), Some("Headset"));
        assert!(!audio.noise_suppression && audio.automatic_volume);
    }

    #[test]
    fn tolerates_missing_fields() {
        // A file from an older build with only one known field still loads.
        let settings: Settings = serde_json::from_str(r#"{"always_relay":true}"#).expect("parse");
        assert!(settings.always_relay);
        assert!(settings.keep_running);
        assert!(!settings.automatic_updates);
        assert_eq!(settings.group_alerts, GroupAlerts::Off);
        assert!(settings.notify_requests && settings.play_gifs);
        assert_eq!(settings.quick_reactions, ["👍", "❤️", "😂"]);
        assert!(settings.recent_emoji.is_empty());
        assert_eq!(
            settings.signaling_server,
            Settings::default().signaling_server
        );
        assert_eq!(settings.capture_profile, CaptureProfile::Text);
    }

    #[test]
    fn quick_reactions_of_an_older_version_become_the_same_emoji() {
        let load = |saved: &str| -> Settings {
            let saved = format!(r#"{{"quick_reactions": {saved}, "always_relay": true}}"#);
            let settings: Settings = readable(serde_json::from_str(&saved).unwrap());
            assert!(settings.always_relay, "the other settings stay");
            settings
        };
        let before = load("[true, false, false, true, true]");
        assert_eq!(before.quick_reactions, ["👍", "🎉", "😮"]);
        assert!(
            load("[false,false,false,false,false]")
                .quick_reactions
                .is_empty()
        );
        assert!(
            load("[]").quick_reactions.is_empty(),
            "nobody has to have any"
        );
        assert_eq!(load(r#"["🥾", "👍"]"#).quick_reactions, ["🥾", "👍"]);
        let many = load(r#"["1", "2", "3", "4", "5", "6"]"#);
        assert_eq!(many.quick_reactions, ["1", "2", "3", "4", "5"]);
        let unreadable = load(r#"{"like": true}"#);
        assert_eq!(
            unreadable.quick_reactions,
            Settings::default().quick_reactions
        );
        let again = serde_json::to_string(&before.quick_reactions).unwrap();
        assert_eq!(load(&again).quick_reactions, before.quick_reactions);
    }

    #[test]
    fn the_last_sixteen_emoji_are_kept_each_once() {
        let mut settings = Settings::default();
        for emoji in 0..20 {
            settings.used_emoji(&emoji.to_string());
        }
        settings.used_emoji("10");
        assert_eq!(settings.recent_emoji.len(), 16);
        assert_eq!(settings.recent_emoji[..3], ["10", "19", "18"]);
        assert_eq!(settings.recent_emoji.last().unwrap(), "4");
    }

    #[test]
    fn group_alert_preferences_survive_restart() {
        for mode in [GroupAlerts::Off, GroupAlerts::Quiet, GroupAlerts::Enabled] {
            let prefs = Settings {
                group_alerts: mode,
                ..Settings::default()
            };
            let loaded: Settings =
                serde_json::from_slice(&serde_json::to_vec(&prefs).unwrap()).unwrap();
            assert_eq!(loaded.group_alerts, mode);
        }
    }

    #[test]
    fn notification_rules_are_local_to_the_account_server_group_and_voice_channel() {
        let mut prefs = Settings::default();
        let rules = &mut prefs.notification_rules;
        rules.set_muted("server", "account", "one", None, true);
        rules.set_muted("server", "account", "one", Some("office"), true);
        rules.message_sound = false;
        rules.call_members = false;
        let mut loaded: Settings =
            serde_json::from_slice(&serde_json::to_vec(&prefs).unwrap()).unwrap();
        let rules = &mut loaded.notification_rules;
        assert_eq!(rules, &prefs.notification_rules);
        assert!(rules.muted("server", "account", "one", None));
        assert!(!rules.muted("other", "account", "one", None));
        assert!(!rules.muted("server", "other", "one", None));
        assert!(!rules.muted("server", "account", "two", None));
        rules.set_muted("server", "account", "one", None, false);
        assert!(!rules.muted("server", "account", "one", None));
        assert!(rules.muted("server", "account", "one", Some("office")));
        assert!(!rules.muted("server", "account", "one", Some("kitchen")));
        let old: Settings =
            serde_json::from_str(r#"{"notification_sounds":"Off","notify_viewers":false}"#)
                .unwrap();
        assert_eq!(old.notification_sounds, NotificationSounds::Off);
        assert_eq!(old.notification_rules, NotificationRules::default());
        assert!(!old.notify_viewers);
        assert_eq!(old.group_alerts, GroupAlerts::Off);
    }

    #[test]
    fn notification_volume_survives_restart_without_enabling_messages() {
        use NotificationSounds::*;
        for level in [Off, Soft, Normal] {
            let prefs = Settings {
                notification_sounds: level,
                notify_requests: false,
                ..Settings::default()
            };
            let saved = serde_json::to_vec(&prefs).unwrap();
            let loaded: Settings = serde_json::from_slice(&saved).unwrap();
            assert_eq!(loaded.notification_sounds, level);
            assert_eq!(loaded.group_alerts, GroupAlerts::Off);
            assert!(!loaded.notify_requests);
        }
        for old in [
            r#"{"group_alerts":"Quiet"}"#,
            r#"{"group_alerts":"Quiet","notification_sounds":"Unknown"}"#,
        ] {
            let loaded: Settings = readable(serde_json::from_str(old).unwrap());
            assert_eq!(loaded.notification_sounds, Soft);
            assert_eq!(loaded.group_alerts, GroupAlerts::Quiet);
        }
    }

    #[test]
    fn a_linked_account_survives_a_restart_and_older_files_have_none() {
        let linked = LinkedAccount {
            server: "https://clarity.example".into(),
            device: "ZGV2aWNl".into(),
            account: "YWNjb3VudA==".into(),
            recovered: false,
        };
        let recovered = LinkedAccount {
            recovered: true,
            ..linked.clone()
        };
        for account in [None, Some(linked.clone()), Some(recovered)] {
            let prefs = Settings {
                linked_account: account.clone(),
                ..Settings::default()
            };
            let loaded: Settings =
                serde_json::from_slice(&serde_json::to_vec(&prefs).unwrap()).unwrap();
            assert_eq!(loaded.linked_account, account);
        }
        let older: Settings = serde_json::from_str("{}").expect("parse");
        assert_eq!(older.linked_account, None);
        // One from before the app told the two apart.
        let mut saved = serde_json::to_value(&linked).unwrap();
        saved.as_object_mut().unwrap().remove("recovered");
        let older: LinkedAccount = serde_json::from_value(saved).expect("parse");
        assert_eq!(older, linked);
    }

    #[test]
    fn the_last_twenty_used_invitations_survive_a_restart() {
        let used = |digest: usize, group: &str| UsedInvitation {
            digest: digest.to_string(),
            group: group.into(),
        };
        let mut settings = Settings::default();
        for digest in 0..25 {
            settings.remember_invitation(used(digest, "crew"));
        }
        // One that was there moves to the front.
        settings.remember_invitation(used(10, "studio"));
        let saved = serde_json::to_vec(&settings).unwrap();
        let loaded: Settings = serde_json::from_slice(&saved).unwrap();
        let kept = loaded.used_invitations;
        assert_eq!(kept.len(), 20);
        assert_eq!(kept[..2], [used(10, "studio"), used(24, "crew")]);
        assert_eq!(kept.iter().filter(|used| used.digest == "10").count(), 1);
    }

    #[test]
    fn codec_ranking_defaults_to_empty() {
        let settings: Settings = serde_json::from_str("{}").expect("parse");
        assert!(settings.codec_ranking.is_empty());
    }

    #[test]
    fn max_capture_parses_to_dimensions() {
        let mut settings = Settings::default();
        assert_eq!(settings.max_capture_dimensions(), (2560, 1440));
        settings.max_capture = "1920 × 1080".to_owned();
        assert_eq!(settings.max_capture_dimensions(), (1920, 1080));
        settings.max_capture = "garbage".to_owned();
        assert_eq!(settings.max_capture_dimensions(), (2560, 1440));
    }
}

/// Who may join a new room — the create modal's "Who can join" dropdown.
#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Debug)]
pub enum RoomAccess {
    FriendsOnly,
    AnyoneWithLink,
    AskFirst,
}

impl RoomAccess {
    pub const ALL: [RoomAccess; 3] = [
        RoomAccess::FriendsOnly,
        RoomAccess::AnyoneWithLink,
        RoomAccess::AskFirst,
    ];

    pub fn label(self) -> &'static str {
        match self {
            RoomAccess::FriendsOnly => "Friends only",
            RoomAccess::AnyoneWithLink => "Anyone with the link",
            RoomAccess::AskFirst => "Ask me first",
        }
    }
}
