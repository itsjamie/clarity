//! The name an account shows to people in its groups.
//!
//! [`parse`] is the server's rule. [`shareable`] turns any local display name
//! into one that passes it. Both are mirrored by the web client in
//! `web/src/lib/identity/profile-name.ts`, with the same test cases.

/// Longest shared name, counted after spaces are trimmed and joined.
pub const MAX_PROFILE_NAME_CHARS: usize = 40;

/// The form to store, where empty means no name. `None` refuses a name that
/// is too long, looks blank, hides characters or reads as a friend code.
pub fn parse(input: &str) -> Option<String> {
    let name = join_spaces(input);
    let refused = input.chars().any(is_hidden)
        || name.chars().count() > MAX_PROFILE_NAME_CHARS
        || (!name.is_empty() && name.chars().all(|c| c == EMOJI_STYLE))
        || is_code(&name);
    (!refused).then_some(name)
}

/// The part of a local display name that can be shared. Empty if none can.
pub fn shareable(input: &str) -> String {
    let short: String = visible_line(input)
        .chars()
        .take(MAX_PROFILE_NAME_CHARS)
        .collect();
    parse(short.trim_end()).unwrap_or_default()
}

/// What people can see of a text from somebody else, on one line.
pub fn visible_line(input: &str) -> String {
    let visible: String = input
        .chars()
        .filter(|c| c.is_whitespace() || !is_hidden(*c))
        .collect();
    join_spaces(&visible)
}

fn join_spaces(input: &str) -> String {
    input.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Picks the color form of a symbol. It draws nothing on its own.
const EMOJI_STYLE: char = '\u{fe0f}';

/// Breaks the line, changes the reading order or draws nothing. A name or an
/// address with one of these can look like another one, or like none at all.
pub fn is_hidden(c: char) -> bool {
    c.is_control()
        || matches!(c,
            '\u{ad}' | '\u{34f}' | '\u{61c}' | '\u{115f}' | '\u{1160}' | '\u{17b4}' | '\u{17b5}'
            | '\u{180b}'..='\u{180f}'
            // Zero-width characters and direction marks.
            | '\u{200b}'..='\u{200f}'
            // Line separators, then direction embeddings and overrides.
            | '\u{2028}'..='\u{202e}'
            // Joiners, then direction isolates.
            | '\u{2060}'..='\u{206f}'
            | '\u{2800}' | '\u{3164}' | '\u{fe00}'..='\u{fe0e}' | '\u{feff}' | '\u{ffa0}'
            | '\u{fff0}'..='\u{fffb}' | '\u{1bca0}'..='\u{1bca3}' | '\u{1d173}'..='\u{1d17a}'
            | '\u{e0000}'..='\u{e0fff}')
}

/// People compare friend codes to know who someone is, so nobody can use
/// one as a name. A plain eight-letter name such as "Jonathan" is fine.
fn is_code(name: &str) -> bool {
    let mut letters = name.chars().filter(char::is_ascii_alphanumeric);
    "clr"
        .chars()
        .all(|c| letters.next().is_some_and(|l| l.eq_ignore_ascii_case(&c)))
        && crate::code::is_valid(name)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_are_trimmed_joined_and_limited() {
        for (input, stored) in [
            ("Mara", "Mara"),
            ("  Mara   Lindqvist ", "Mara Lindqvist"),
            ("Mara\u{a0}\u{3000}L", "Mara L"),
            ("", ""),
            ("   ", ""),
            ("Zoë 莉莉 Ольга", "Zoë 莉莉 Ольга"),
            ("I \u{2764}\u{fe0f} tea", "I \u{2764}\u{fe0f} tea"),
            // Eight letters could be a code without its prefix.
            ("Jonathan", "Jonathan"),
            ("clr-fan", "clr-fan"),
        ] {
            assert_eq!(parse(input).as_deref(), Some(stored), "{input:?}");
            assert_eq!(shareable(input), stored, "{input:?}");
        }
        let longest = "é".repeat(MAX_PROFILE_NAME_CHARS);
        assert_eq!(parse(&longest).as_deref(), Some(longest.as_str()));
        assert_eq!(parse(&format!("{longest}é")), None);
        assert_eq!(shareable(&format!("{longest}é")), longest);
        // The cut can fall on the space between two words.
        let spaced = format!("{} {}", "a".repeat(39), "b".repeat(9));
        assert_eq!(shareable(&spaced), "a".repeat(39));
    }

    #[test]
    fn hidden_characters_are_refused_and_never_sent() {
        for (input, sent) in [
            ("Ma\0ra", "Mara"),
            ("Mara\n", "Mara"),
            ("Mara\tL", "Mara L"),
            ("Mara\u{85}L", "Mara L"),
            ("Mara\u{2028}L", "Mara L"),
            ("Mara\u{2029}L", "Mara L"),
            ("\u{202e}araM", "araM"),
            ("\u{2067}Mara\u{2069}", "Mara"),
            ("\u{200f}Mara", "Mara"),
            ("\u{61c}Mara", "Mara"),
            ("Ma\u{200b}ra", "Mara"),
            ("Ma\u{200d}ra", "Mara"),
            ("Ma\u{2060}ra", "Mara"),
            ("\u{feff}Mara", "Mara"),
            ("Ma\u{ad}ra", "Mara"),
            ("Mara\u{e0041}", "Mara"),
            // These render as an empty label.
            ("\u{3164}", ""),
            ("\u{2800}\u{2800}", ""),
            ("\u{fe0f}", ""),
        ] {
            assert_eq!(parse(input), None, "{input:?}");
            assert_eq!(shareable(input), sent, "{input:?}");
        }
    }

    #[test]
    fn a_friend_code_is_not_a_name() {
        for input in [
            "clr-ABCD-EFGH",
            "CLR ABCD EFGH",
            "(clr-abcd-efgh)",
            "clrabcdefgh",
        ] {
            assert_eq!(parse(input), None, "{input:?}");
            assert_eq!(shareable(input), "", "{input:?}");
        }
    }

    #[test]
    fn a_shareable_name_always_passes_the_server_check() {
        let points = (0..=0x1ffff).chain(0xe0000..=0xe0fff);
        for point in points.filter_map(char::from_u32) {
            for input in [point.to_string(), format!("a{point}b")] {
                let name = shareable(&input);
                assert_eq!(parse(&name), Some(name), "{point:?}");
            }
        }
    }
}
