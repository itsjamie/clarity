//! Links that people pass on, and the codes in them.
//!
//! What follows the `#` lets its owner into a group or an account. It never
//! belongs in a log, a crash report or storage. The web client reads links by
//! the same rules, and `web/src/generated/app-links.json` holds both to them.

use std::fmt;

use url::Url;

/// What a code for a device is made of. No letter looks like a digit.
pub const DEVICE_CODE_ALPHABET: &str = "23456789ABCDEFGHJKMNPQRSTVWXYZ";
pub const DEVICE_CODE_LEN: usize = 10;

/// A link into a group or for another device: `https://host/join#<32 hex>`
/// and `https://host/link#<10 characters>`.
///
/// The origin is written as in a browser, so two links to one server have the
/// same one. The code is written as [`group_code`] or [`device_code`] does.
#[derive(Clone, PartialEq, Eq)]
pub enum AppLink {
    Group { origin: String, code: String },
    Device { origin: String, code: String },
}

impl AppLink {
    /// The one in what somebody pasted, see [`only_link`].
    pub fn parse(text: &str) -> Option<Self> {
        only_link(text, Self::read)
    }

    /// Reads one address, which has to look exactly like a link of ours. A
    /// browser would forgive more, such as `/x/../join` or `\` for `/`, but
    /// then a link does not lead where people think. Returns what is behind it.
    fn read<'a>(scheme: &str, address: &'a str) -> Option<(Self, &'a str)> {
        // This leaves out "@", so nothing can stand in front of the server.
        let (host, path) = split(address, |c| {
            !c.is_ascii() || c.is_ascii_alphanumeric() || "._-:[]".contains(c)
        });
        let (group, rest) = match path.strip_prefix("/join") {
            Some(rest) => (true, rest),
            None => (false, path.strip_prefix("/link")?),
        };
        let rest = rest.strip_prefix('/').unwrap_or(rest).strip_prefix('#')?;
        let (code, behind) = split(rest, |c| c.is_ascii_alphanumeric() || c == '-');
        let url = Url::parse(&format!("{scheme}://{host}")).ok()?;
        let origin = url.origin().ascii_serialization();
        let link = if group {
            Self::Group {
                origin,
                code: group_code(code)?,
            }
        } else {
            Self::Device {
                origin,
                code: device_code(code)?,
            }
        };
        Some((link, behind))
    }
}

impl fmt::Display for AppLink {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Group { origin, code } => write!(f, "{origin}/join#{code}"),
            Self::Device { origin, code } => write!(f, "{origin}/link#{code}"),
        }
    }
}

// Debug output ends up in logs, so it leaves out the code.
impl fmt::Debug for AppLink {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let (name, origin) = match self {
            Self::Group { origin, .. } => ("Group", origin),
            Self::Device { origin, .. } => ("Device", origin),
        };
        f.debug_struct(name)
            .field("origin", origin)
            .finish_non_exhaustive()
    }
}

/// The one link in what somebody pasted. The same link twice is fine, but nobody
/// can say which of two different links is meant.
///
/// Text may stand around a link. What is inside another address does not count,
/// because that address leads somewhere else than it looks. A text without any
/// `://` is read as if its first word began with `https://`.
///
/// `read` gets `https` or `http` and all that follows the `://`. It returns the
/// link that begins there and what is behind it.
pub fn only_link<T: PartialEq>(
    text: &str,
    read: impl for<'a> Fn(&str, &'a str) -> Option<(T, &'a str)>,
) -> Option<T> {
    let whole;
    let mut rest = text;
    if !text.contains("://") {
        whole = format!(
            "https://{}",
            text.trim_start_matches(|c: char| !c.is_alphanumeric())
        );
        rest = &whole;
    }
    let mut found = None;
    while let Some(at) = rest.find("://") {
        let (before, address) = (&rest[..at], &rest[at + "://".len()..]);
        let scheme = ["https", "http"]
            .into_iter()
            .find(|name| ends_with(before, name));
        match scheme.and_then(|scheme| read(scheme, address)) {
            Some((link, behind)) => {
                if found.is_some_and(|first| first != link) {
                    return None;
                }
                found = Some(link);
                rest = behind;
            }
            None => {
                let end = address.find(ends_address).unwrap_or(address.len());
                rest = &address[end..];
            }
        }
    }
    found
}

/// The code of an invitation as somebody typed or pasted it, in small letters.
/// Spaces, quotes and the like around it are left out.
pub fn group_code(text: &str) -> Option<String> {
    let code = text.trim_matches(|c: char| !c.is_ascii_alphanumeric());
    (code.len() == 32 && code.bytes().all(|b| b.is_ascii_hexdigit()))
        .then(|| code.to_ascii_lowercase())
}

/// The code for a device as somebody typed or pasted it, in capitals and
/// without the dash. Only its letters and digits count.
pub fn device_code(text: &str) -> Option<String> {
    let code: String = text
        .chars()
        .filter(char::is_ascii_alphanumeric)
        .map(|c| c.to_ascii_uppercase())
        .collect();
    (code.len() == DEVICE_CODE_LEN && code.chars().all(|c| DEVICE_CODE_ALPHABET.contains(c)))
        .then_some(code)
}

/// A code for a device as people see it: `K7QM4-RTX9P`.
pub fn shown_device_code(code: &str) -> String {
    match code.split_at_checked(DEVICE_CODE_LEN / 2) {
        Some((start, end)) => format!("{start}-{end}"),
        None => code.to_owned(),
    }
}

/// Splits a text behind its first characters that are all `kept`.
fn split(text: &str, kept: impl Fn(char) -> bool) -> (&str, &str) {
    text.split_at(text.find(|c| !kept(c)).unwrap_or(text.len()))
}

fn ends_with(text: &str, end: &str) -> bool {
    let from = text.len().checked_sub(end.len());
    from.is_some_and(|from| text.as_bytes()[from..].eq_ignore_ascii_case(end.as_bytes()))
}

/// None of these can be part of an address. White space is what `\s` matches
/// in JavaScript, because the web client uses that.
fn ends_address(c: char) -> bool {
    let space = c.is_whitespace() && c != '\u{85}' || c == '\u{feff}';
    space || matches!(c, '<' | '>' | '"')
}

#[cfg(test)]
mod tests {
    use super::*;

    const GROUP: &str = "0f1e2d3c4b5a49788796a5b4c3d2e1f0";
    const JOIN: &str = "https://clarity.example/join#0f1e2d3c4b5a49788796a5b4c3d2e1f0";
    const LINK: &str = "https://clarity.example/link#K7QM4RTX9P";

    fn group(origin: &str) -> Option<AppLink> {
        Some(AppLink::Group {
            origin: origin.into(),
            code: GROUP.into(),
        })
    }

    fn device(origin: &str) -> Option<AppLink> {
        Some(AppLink::Device {
            origin: origin.into(),
            code: "K7QM4RTX9P".into(),
        })
    }

    #[test]
    fn a_link_is_read_and_written_the_same_way() {
        assert_eq!(AppLink::parse(JOIN), group("https://clarity.example"));
        assert_eq!(AppLink::parse(LINK), device("https://clarity.example"));
        for link in [JOIN, LINK] {
            assert_eq!(AppLink::parse(link).unwrap().to_string(), link);
        }
    }

    #[test]
    fn the_server_of_a_link_is_written_as_in_a_browser() {
        for (server, origin) in [
            ("https://clarity.example", "https://clarity.example"),
            ("HTTPS://Clarity.EXAMPLE", "https://clarity.example"),
            ("https://clarity.example:443", "https://clarity.example"),
            (
                "https://clarity.example:8443",
                "https://clarity.example:8443",
            ),
            ("http://localhost:8787", "http://localhost:8787"),
            ("http://192.168.1.20:8787", "http://192.168.1.20:8787"),
            ("http://[::1]:8787", "http://[::1]:8787"),
            ("https://[2001:DB8::1]", "https://[2001:db8::1]"),
            (
                "https://m\u{fc}nchen.example",
                "https://xn--mnchen-3ya.example",
            ),
        ] {
            for path in ["/join", "/join/"] {
                let text = format!("{server}{path}#{GROUP}");
                assert_eq!(AppLink::parse(&text), group(origin), "{text}");
            }
        }
    }

    #[test]
    fn a_link_is_found_in_the_text_around_it() {
        for text in [
            format!("Come and join us! {JOIN} See you there."),
            format!("  {JOIN}\r\n"),
            format!("<{JOIN}>"),
            format!("({JOIN})"),
            format!("\u{201e}{JOIN}\u{201c}"),
            format!("{JOIN}."),
            format!("{JOIN}, or later"),
            format!("**{JOIN}**"),
            format!("[Weekend crew]({JOIN})"),
            // Some apps put a space or a tracker behind a link.
            format!("{JOIN}%20"),
            format!("{JOIN}?utm_source=chat"),
            format!("\u{200b}{JOIN}\u{200b}"),
            // There may be no space in front of it.
            format!("Link:{JOIN}"),
            format!("\u{5165}\u{53e3}{JOIN}\u{3067}\u{3059}"),
            // The browser hands links to the desktop app like this.
            format!("clarity-share:{JOIN}"),
            // Another address does no harm.
            format!("Our page is https://example.org/join and here you get in: {JOIN}"),
        ] {
            assert_eq!(
                AppLink::parse(&text),
                group("https://clarity.example"),
                "{text}"
            );
        }
    }

    #[test]
    fn a_link_works_without_its_first_part() {
        for text in [
            "clarity.example/link#K7QM4RTX9P",
            " clarity.example/link/#k7qm4-rtx9p ",
            "<clarity.example/link#K7QM4-RTX9P>",
            "\u{201e}clarity.example/link#K7QM4-RTX9P\u{201c}",
        ] {
            assert_eq!(
                AppLink::parse(text),
                device("https://clarity.example"),
                "{text}"
            );
        }
        for text in [
            "/link#K7QM4RTX9P",
            "#K7QM4RTX9P",
            "K7QM4RTX9P",
            "mailto:mara@clarity.example/link#K7QM4RTX9P",
            "clarity.example/x/link#K7QM4RTX9P",
        ] {
            assert_eq!(AppLink::parse(text), None, "{text}");
        }
    }

    #[test]
    fn two_different_links_are_not_a_choice_for_the_app() {
        let twice = format!("[{JOIN}]({JOIN})");
        assert_eq!(AppLink::parse(&twice), group("https://clarity.example"));
        let capitals = format!("{JOIN} {}", JOIN.replace("clarity", "CLARITY"));
        assert_eq!(AppLink::parse(&capitals), group("https://clarity.example"));
        let other = JOIN.replace("clarity", "friends");
        for text in [
            format!("{JOIN} {LINK}"),
            format!("{JOIN},{other}"),
            format!("{JOIN} {JOIN} {other}"),
        ] {
            assert_eq!(AppLink::parse(&text), None, "{text}");
        }
    }

    #[test]
    fn an_address_that_only_looks_like_a_link_is_refused() {
        for address in [
            // Another program, or no server at all.
            "ftp://clarity.example/join#",
            "steam://clarity.example/join#",
            "https:///join#",
            "https:/clarity.example/join#",
            "https://clarity.example:port/join#",
            // The server is not the one in front.
            "https://clarity.example@friends.example/join#",
            "https://mara:secret@clarity.example/join#",
            "https://clarity.example\\@friends.example/join#",
            "https://clarity%2Eexample/join#",
            // The page is another one.
            "https://clarity.example/#",
            "https://clarity.example/JOIN#",
            "https://clarity.example/joins#",
            "https://clarity.example/app/join#",
            "https://clarity.example/app/../join#",
            "https://clarity.example/join//#",
            "https://clarity.example/%6Aoin#",
            "https://clarity.example/join?#",
            "https://clarity.example/join?group=1#",
            "https://clarity.example/r/room#",
            // It has no code, or has it in the wrong place.
            "https://clarity.example/join",
            "https://clarity.example/join/",
            "https://clarity.example/join%23",
            "https://clarity.example/join##",
            "https://clarity.example/link#",
        ] {
            let text = format!("{address}{GROUP}");
            assert_eq!(AppLink::parse(&text), None, "{text}");
        }
    }

    #[test]
    fn a_link_inside_another_address_does_not_count() {
        for address in [
            "steam://openurl/",
            "https://example.org/",
            "https://example.org/login?next=",
            // Whoever reads only the beginning sees a server they know.
            "https://friends.example/join?from=%20",
            "https://friends.example/join#0f1e",
        ] {
            let text = format!("{address}{JOIN}");
            assert_eq!(AppLink::parse(&text), None, "{text}");
            // One that stands alone still does.
            let beside = format!("<{text}> {JOIN}");
            assert_eq!(
                AppLink::parse(&beside),
                group("https://clarity.example"),
                "{beside}"
            );
        }
    }

    #[test]
    fn a_code_belongs_to_its_page_and_is_complete() {
        for (page, code, good) in [
            ("join", GROUP, true),
            ("join", &GROUP.to_uppercase(), true),
            ("join", &GROUP[1..], false),
            ("join", &format!("{GROUP}0"), false),
            ("join", &format!("{GROUP}x"), false),
            ("join", &GROUP.replace('0', "g"), false),
            ("join", "%E0%A4%A", false),
            ("join", "K7QM4RTX9P", false),
            ("link", "K7QM4RTX9P", true),
            ("link", "K7QM4-RTX9P", true),
            ("link", "k7qm4-rtx9p", true),
            ("link", "K7QM4-RTX9", false),
            ("link", "K7QM4-RTX9PP", false),
            ("link", "K7QM4%2DRTX9P", false),
            ("link", GROUP, false),
        ] {
            let text = format!("https://clarity.example/{page}#{code}");
            assert_eq!(AppLink::parse(&text).is_some(), good, "{text}");
        }
    }

    #[test]
    fn a_typed_group_code_may_have_capitals_and_things_around_it() {
        for text in [
            GROUP.to_owned(),
            format!(" \t{GROUP}\r\n"),
            GROUP.to_uppercase(),
            format!("\u{feff}\u{a0}\"{GROUP}\"."),
        ] {
            assert_eq!(group_code(&text).as_deref(), Some(GROUP), "{text:?}");
        }
        for text in [
            "",
            &GROUP[1..],
            &format!("{GROUP}0"),
            &format!("{} {}", &GROUP[..16], &GROUP[16..]),
            &GROUP.replace('0', "o"),
            JOIN,
        ] {
            assert_eq!(group_code(text), None, "{text:?}");
        }
    }

    #[test]
    fn a_typed_device_code_may_lack_the_dash_and_the_capitals() {
        for text in [
            "K7QM4-RTX9P",
            "K7QM4RTX9P",
            " k7qm4 rtx9p\n",
            "K7Q M4R TX9 P",
            // A phone likes to make a long dash of it.
            "K7QM4\u{2013}RTX9P",
        ] {
            assert_eq!(device_code(text).as_deref(), Some("K7QM4RTX9P"), "{text:?}");
        }
        for text in [
            "",
            "K7QM4-RTX9",
            "K7QM4-RTX9PP",
            // These look like others, so no code has them.
            "K7QM4-RTX90",
            "K7QM4-RTX9O",
            "K7QM4-RTX91",
            "K7QM4-RTX9I",
            "K7QM4-RTX9L",
            "K7QM4-RTX9U",
            // These only turn into S and K when a language is too helpful.
            "K7QM4-RTX9\u{17f}",
            "\u{212a}7QM4-RTX9P",
            LINK,
        ] {
            assert_eq!(device_code(text), None, "{text:?}");
        }
    }

    #[test]
    fn a_code_reads_back_as_people_see_it() {
        assert_eq!(shown_device_code("K7QM4RTX9P"), "K7QM4-RTX9P");
        assert_eq!(DEVICE_CODE_ALPHABET.len(), 30);
        for start in (0..30).step_by(DEVICE_CODE_LEN) {
            let code = &DEVICE_CODE_ALPHABET[start..start + DEVICE_CODE_LEN];
            assert_eq!(device_code(&shown_device_code(code)).as_deref(), Some(code));
        }
        // Showing something that is no code must not fail.
        for code in ["", "K7", "K7QM\u{e9}"] {
            assert_eq!(shown_device_code(code), code);
        }
    }

    #[test]
    fn diagnostics_omit_the_code_of_a_link() {
        for link in [JOIN, LINK] {
            let debug = format!("{:?}", AppLink::parse(link));
            assert!(debug.contains("https://clarity.example"), "{debug}");
            assert!(!debug.contains(link.split_once('#').unwrap().1), "{debug}");
        }
    }
}
