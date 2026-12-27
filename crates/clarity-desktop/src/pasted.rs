//! What somebody pasted: the link of a room, an invitation to a group, the code
//! of another device or a friend code, and the page each of them leads to.
//!
//! Nothing here joins, links or connects. The pages ask first. What lets
//! somebody in is never saved or logged, and [`is_secret`] says when the screen
//! hides it.

use std::{ffi::OsString, fmt};

use clarity_client::invite::find_invitation;
use clarity_protocol::links::{AppLink, device_code, group_code, shown_device_code};

use crate::groups::Groups;
use crate::settings::server_address;
use crate::state::{AppState, FriendForm, Overlay, Screen};

#[derive(Clone, PartialEq, Eq)]
pub enum Pasted {
    /// The link of a room, which opens on any server. `on` names the server
    /// when it is not the one in Settings.
    Room {
        url: String,
        on: Option<String>,
    },
    /// The code of an invitation of the server in Settings.
    Group(String),
    /// The code that another device of that server shows.
    Device(String),
    Friend(String),
    /// A link into a group or for a device of another server.
    Elsewhere(AppLink),
    /// Some other address, or a link that lost its end.
    Broken,
}

impl Pasted {
    /// Reads a text that can be anything, such as a search. Ten letters are the
    /// code of a device only the way a device shows it, and a friend code has
    /// to say that it is one, because any word could be either.
    pub fn read(text: &str, server: &str) -> Option<Self> {
        let text = text.trim();
        if let Some(code) = group_code(text) {
            return Some(Self::Group(code));
        }
        if let Some(link) = AppLink::parse(text) {
            return Some(Self::link(link, server));
        }
        if let Some((url, room)) = find_invitation(text) {
            let on = (!is_here(&room.origin, server)).then(|| told_apart(&room.origin, server));
            let on = on.map(str::to_owned);
            return Some(Self::Room { url, on });
        }
        if begins(text, "https://") || begins(text, "http://") {
            return Some(Self::Broken);
        }
        if begins(text, "clr-") {
            return clarity_protocol::code::normalize(text).map(Self::Friend);
        }
        device_code(text)
            .filter(|code| shown_device_code(code) == text)
            .map(Self::Device)
    }

    /// Reads a field that asks for a link or a code, where the code of a device
    /// counts however it is written.
    pub fn answer(text: &str, server: &str) -> Option<Self> {
        Self::read(text, server).or_else(|| device_code(text).map(Self::Device))
    }

    /// What a link is for somebody who uses this server.
    pub fn link(link: AppLink, server: &str) -> Self {
        match link {
            AppLink::Group { origin, code } if is_here(&origin, server) => Self::Group(code),
            AppLink::Device { origin, code } if is_here(&origin, server) => Self::Device(code),
            link => Self::Elsewhere(link),
        }
    }

    /// One sentence about it, for whoever has not gone there yet.
    pub fn about(&self, server: &str) -> String {
        match self {
            Self::Room { on: None, .. } => "This is a link to a room.".into(),
            Self::Room { on: Some(on), .. } => format!("This is a link to a room on {on}."),
            Self::Group(_) => "You see the group before you join it.".into(),
            Self::Device(_) => "This code brings in the groups of another device.".into(),
            Self::Friend(_) => "This is a friend code.".into(),
            Self::Elsewhere(link) => is_for(link, server) + ".",
            Self::Broken => "Some of it may be missing. Copy the whole link.".into(),
        }
    }

    /// Goes to the page that asks about it.
    pub fn follow(self, state: &mut AppState, groups: &mut Groups) {
        match self {
            Self::Room { url, .. } => state.set_overlay(Overlay::Join {
                draft: url,
                wrong: false,
            }),
            Self::Group(code) => {
                groups.open_invitation(code);
                state.go(Screen::Groups);
            }
            Self::Device(code) => {
                state.set_overlay(Overlay::None);
                groups.offer_device_code(code);
            }
            Self::Friend(code) => {
                state.friend_code_draft = code;
                state.friend_form = FriendForm::Open;
                state.open_friend_form();
            }
            Self::Elsewhere(link) => state.set_overlay(Overlay::Elsewhere(link)),
            Self::Broken => {}
        }
    }
}

// Debug output ends up in logs, so it leaves out what lets somebody in.
impl fmt::Debug for Pasted {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Room { .. } => "Room",
            Self::Group(_) => "Group",
            Self::Device(_) => "Device",
            Self::Friend(_) => "Friend",
            Self::Elsewhere(_) => "Elsewhere",
            Self::Broken => "Broken",
        })
    }
}

fn begins(text: &str, with: &str) -> bool {
    let start = text.get(..with.len());
    start.is_some_and(|start| start.eq_ignore_ascii_case(with))
}

/// The links that a computer opens in this app, as the installer declares them,
/// begin with this. Behind it is the link that a browser would open.
const SCHEME: &str = "clarity-share:";

/// The link that the app was opened with.
pub fn opened_with(args: impl Iterator<Item = OsString>) -> Option<AppLink> {
    let mut args = args.filter_map(|arg| arg.into_string().ok());
    AppLink::parse(&args.find(|arg| begins(arg, SCHEME))?)
}

/// Whether to hide this text like a password. People share their screens, and a
/// link or the code of an invitation lets somebody in. In a field that `asks`
/// for one, that begins before it is whole. The short code of another device is
/// read off its screen, and nobody types that blindly.
pub fn is_secret(text: &str, asks: bool) -> bool {
    let text = text.trim();
    let word = |c: char| c.is_alphanumeric() || c.is_whitespace() || matches!(c, '-' | '_');
    let short = text.chars().count() <= 14 && text.chars().all(word);
    !short && (asks || Pasted::read(text, "").is_some())
}

/// What a link of another server than this one is for.
pub fn is_for(link: &AppLink, server: &str) -> String {
    let what = match link {
        AppLink::Group { .. } => "This invitation",
        AppLink::Device { .. } => "This code",
    };
    format!("{what} is for {}", told_apart(origin(link), server))
}

pub fn origin(link: &AppLink) -> &str {
    let (AppLink::Group { origin, .. } | AppLink::Device { origin, .. }) = link;
    origin
}

/// A server as people say it, next to another one: its name, or the whole
/// address when they have the same name.
pub fn told_apart<'a>(address: &'a str, other: &str) -> &'a str {
    fn name(address: &str) -> &str {
        address.split_once("://").map_or(address, |(_, name)| name)
    }
    match name(address) == name(other) {
        true => address,
        false => name(address),
    }
}

fn is_here(origin: &str, server: &str) -> bool {
    server_address(server).as_deref() == Some(origin)
}

#[cfg(test)]
mod tests {
    use super::*;

    const CODE: &str = "0123456789abcdef0123456789abcdef";
    const HERE: &str = "https://clarity.example";

    fn read(text: &str) -> Option<Pasted> {
        Pasted::read(text, HERE)
    }

    fn room(url: &str, on: Option<&str>) -> Option<Pasted> {
        Some(Pasted::Room {
            url: url.to_owned(),
            on: on.map(str::to_owned),
        })
    }

    #[test]
    fn a_link_of_this_server_opens_a_room_a_group_or_the_groups_of_another_device() {
        let link = format!("{HERE}/r/one?access=approval#secret");
        assert_eq!(read(&format!(" {link}\n")), room(&link, None));
        let group = Some(Pasted::Group(CODE.into()));
        assert_eq!(read(&format!("Come in: {HERE}/join#{CODE}")), group);
        assert_eq!(read(&format!("clarity-share:{HERE}/join#{CODE}")), group);
        assert_eq!(read(&format!(" {} ", CODE.to_uppercase())), group);
        let device = Some(Pasted::Device("K7QM4RTX9P".into()));
        assert_eq!(read(&format!("{HERE}/link#k7qm4-rtx9p")), device);
        // The address in Settings may be written in another way.
        let link = format!("{HERE}/join#{CODE}");
        for server in ["clarity.example", "HTTPS://Clarity.Example:443/"] {
            assert_eq!(Pasted::read(&link, server), group, "{server}");
        }
    }

    #[test]
    fn the_link_of_a_room_is_found_in_a_whole_message() {
        let link = format!("{HERE}/r/one?access=approval#secret");
        for text in [
            format!("Come and watch: {link} See you there"),
            format!("Movie night ({link})."),
            link.replace("https://", ""),
        ] {
            assert_eq!(read(&text), room(&link, None), "{text}");
            assert!(is_secret(&text, false), "{text}");
        }
        let two = format!("{link} or {HERE}/r/two#secret");
        assert_eq!(read(&format!("Come in: {two}")), None);
    }

    #[test]
    fn the_app_takes_one_link_that_it_was_opened_with() {
        let with = |args: &[&str]| opened_with(args.iter().map(OsString::from));
        let link = format!("{HERE}/join#{CODE}");
        let whole = format!("clarity-share:{link}");
        let group = AppLink::parse(&link);
        assert!(group.is_some());
        for args in [
            vec!["clarity-gui.exe", &whole],
            vec!["clarity-gui.exe", "--background", &whole, "more"],
        ] {
            assert_eq!(with(&args), group, "{args:?}");
        }
        let two = format!("{whole} https://evil.example/join#{CODE}");
        for other in [
            "",
            "--background",
            &link,
            "clarity-share:",
            "clarity-share:--setup",
            "clarity-share:https://clarity.example/r/one#secret",
            &two,
        ] {
            assert_eq!(with(&["clarity-gui.exe", other]), None, "{other}");
        }
    }

    #[test]
    fn windows_opens_such_links_in_this_app() {
        let setup = include_str!("../../../deploy/windows/Clarity.iss");
        let key = format!(r"Software\Classes\{}", SCHEME.trim_end_matches(':'));
        let command = setup
            .lines()
            .find(|line| {
                line.starts_with("Root: HKCU;")
                    && line.contains(&format!(r"{key}\shell\open\command"))
            })
            .expect("a per-user deep link handler");
        assert!(
            setup
                .lines()
                .any(|line| line.contains(&key) && line.contains("\"URL Protocol\""))
        );
        // One argument, whatever the link holds.
        assert!(
            command.contains(r#"ValueData: """{app}\bin\clarity-launcher.exe"" ""%1""""#),
            "{command}"
        );
    }

    #[test]
    fn a_link_of_another_server_says_which_one_that_is() {
        let other = "https://friends.example:8443";
        let link = format!("{other}/r/one#secret");
        assert_eq!(read(&link), room(&link, Some("friends.example:8443")));
        for (address, name) in [
            (other, "friends.example:8443"),
            // Another scheme is another server with the same name.
            ("http://clarity.example", "http://clarity.example"),
        ] {
            let found = read(&format!("{address}/join#{CODE}")).expect("a link");
            assert!(matches!(&found, Pasted::Elsewhere(link) if origin(link) == address));
            let about = found.about(HERE);
            assert_eq!(about, format!("This invitation is for {name}."));
            let found = read(&format!("{address}/link#K7QM4RTX9P")).expect("a link");
            assert_eq!(found.about(HERE), format!("This code is for {name}."));
        }
        // No server is in use at all.
        let found = Pasted::read(&format!("{HERE}/join#{CODE}"), "");
        assert!(matches!(found, Some(Pasted::Elsewhere(_))));
    }

    #[test]
    fn an_address_that_opens_nothing_is_told_from_words() {
        for broken in ["/r/one", "/r/one#", "/join#0123", "/friends", ""] {
            assert_eq!(read(&format!("{HERE}{broken}")), Some(Pasted::Broken));
        }
        // A group code in the key of a room is a part of that key.
        let link = format!("{HERE}/r/one#{CODE}");
        assert_eq!(read(&link), room(&link, None));
        let words = ["", "general", "clr", "trailmap", "K7QM4RTX9P", "Zoë", "://"];
        for words in words {
            assert_eq!(read(words), None, "{words}");
        }
    }

    #[test]
    fn a_short_code_counts_where_nobody_could_mean_a_word() {
        let friend = Some(Pasted::Friend("clr-7BAZ-XB6X".into()));
        assert_eq!(read(" clr-7baz-xb6x "), friend);
        assert_eq!(read("7BAZ-XB6X"), None);
        let device = Some(Pasted::Device("K7QM4RTX9P".into()));
        assert_eq!(read(" K7QM4-RTX9P "), device);
        for text in ["K7QM4RTX9P", "k7qm4-rtx9p", "k7qm4 rtx9p"] {
            assert_eq!(read(text), None, "{text}");
            assert_eq!(Pasted::answer(text, HERE), device, "{text}");
        }
        assert_eq!(Pasted::answer("clr-7BAZ-XB6X", HERE), friend);
        assert_eq!(Pasted::answer("general", HERE), None);
    }

    #[test]
    fn what_lets_somebody_in_is_hidden_and_in_no_debug_output() {
        let links = [
            format!("{HERE}/r/one#secret"),
            format!("{HERE}/join#{CODE}"),
            "https://friends.example/link#K7QM4RTX9P".to_owned(),
            CODE.to_owned(),
        ];
        for link in &links {
            assert!(is_secret(link, false) && is_secret(link, true), "{link}");
            let said = format!("{:?}", read(link).expect("a link"));
            assert!(!said.contains("secret") && !said.contains(CODE), "{said}");
            assert!(!said.contains("K7QM4"), "{said}");
        }
        // The beginning of one, and a sentence with a code in the middle.
        for text in ["https://clarity", &CODE[..20]] {
            assert!(is_secret(text, true), "{text}");
        }
        assert!(!is_secret(&CODE[..20], false), "a search finds nothing");
        for text in ["", "Weekend crew", " K7QM4-RTX9P ", " clr-7BAZ-XB6X "] {
            assert!(!is_secret(text, false) && !is_secret(text, true), "{text}");
        }
    }
}
