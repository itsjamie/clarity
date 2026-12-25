//! GIFs that people find through their group's server, and the link that puts
//! one into a message. The server alone talks to the provider.

use std::fmt;

use data_encoding::HEXUPPER;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use ts_rs::TS;
use unicode_general_category::{GeneralCategory, get_general_category};

/// Where the provider keeps its pictures.
pub const GIF_MEDIA_URL: &str = "https://media.gifsnap.com";
pub const MAX_GIF_QUERY_CHARS: usize = 80;
/// Longest width or height in pixels.
pub const MAX_GIF_SIDE: u16 = 4096;
const MAX_NAME_CHARS: usize = 156;
const MAX_WORDS_CHARS: usize = 80;

/// The body of a search. No words ask for what is popular now.
// Without Debug, so what people look for stays out of diagnostic output.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema, TS)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct GifSearch {
    // From GroupSnapshot.gifs.
    pub pass: String,
    pub query: String,
    // Counted from 1.
    pub page: u32,
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema, TS)]
#[serde(rename_all = "camelCase")]
pub struct GifPage {
    pub gifs: Vec<Gif>,
    // The page after this one, if there is more.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub next: Option<u32>,
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema, TS)]
#[serde(rename_all = "camelCase")]
pub struct Gif {
    pub name: String,
    pub title: String,
    pub width: u16,
    pub height: u16,
    // Whether the server also has a small picture that does not move.
    pub still: bool,
}

/// The name without its ending. `None` unless `name` is one plain file name,
/// which cannot leave its folder and means the same in every address.
pub fn gif_stem(name: &str) -> Option<&str> {
    let stem = name
        .strip_suffix(".gif")
        .or_else(|| name.strip_suffix(".webp"))?;
    let plain = |byte: u8| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-');
    ((1..=MAX_NAME_CHARS).contains(&stem.len()) && stem.bytes().all(plain)).then_some(stem)
}

/// A GIF as a link in a message, for example
/// `https://media.gifsnap.com/gifs/klipy_1.gif#498x281-Happy-cat-waves`.
///
/// The provider never sees the part after `#`. It holds the place of the
/// picture before that has loaded, and describes it to people who cannot see
/// it. Without a size there is no such part, and no title.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct GifLink {
    pub name: String,
    /// Width and height in pixels.
    pub size: Option<(u16, u16)>,
    /// Plain text. The link keeps its letters and digits, with their accents.
    pub title: String,
}

impl GifLink {
    /// Reads one whole word of a message. Every GIF has exactly one link, the
    /// one that `Display` writes, so all apps agree on what is one.
    pub fn parse(word: &str) -> Option<Self> {
        let rest = word.strip_prefix(GIF_MEDIA_URL)?.strip_prefix("/gifs/")?;
        let (name, about) = match rest.split_once('#') {
            Some((name, about)) => (name, Some(about)),
            None => (rest, None),
        };
        gif_stem(name)?;
        let mut link = Self {
            name: name.to_owned(),
            size: None,
            title: String::new(),
        };
        if let Some(about) = about {
            let (size, words) = about.split_once('-').unwrap_or((about, ""));
            let (width, height) = size.split_once('x')?;
            link.size = Some((side(width)?, side(height)?));
            link.title = decode(words)?.replace('-', " ");
        }
        (link.to_string() == word).then_some(link)
    }
}

impl fmt::Display for GifLink {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{GIF_MEDIA_URL}/gifs/{}", self.name)?;
        let Some((width, height)) = self.size else {
            return Ok(());
        };
        write!(f, "#{width}x{height}")?;
        let words = words(&self.title);
        if !words.is_empty() {
            write!(f, "-{}", encode(&words))?;
        }
        Ok(())
    }
}

fn side(text: &str) -> Option<u16> {
    let side = text.parse().ok()?;
    (1..=MAX_GIF_SIDE).contains(&side).then_some(side)
}

/// The words of a title with one `-` between them. A word begins with a letter
/// or a digit. Accents and vowel signs belong to the letter before them.
fn words(title: &str) -> String {
    let mut in_word = false;
    let keep = |c: char| {
        in_word = c.is_alphanumeric() || in_word && is_mark(c);
        if in_word { c } else { '-' }
    };
    let title: String = title.chars().map(keep).collect();
    let words: Vec<_> = title.split('-').filter(|word| !word.is_empty()).collect();
    let short: String = words.join("-").chars().take(MAX_WORDS_CHARS).collect();
    short.trim_end_matches('-').to_owned()
}

fn is_mark(c: char) -> bool {
    use GeneralCategory::{EnclosingMark, NonspacingMark, SpacingMark};
    matches!(
        get_general_category(c),
        NonspacingMark | SpacingMark | EnclosingMark
    )
}

/// What `encodeURIComponent` makes of the words.
fn encode(words: &str) -> String {
    let encoded = words.bytes().map(|byte| match byte {
        b'-' | b'0'..=b'9' | b'A'..=b'Z' | b'a'..=b'z' => char::from(byte).to_string(),
        _ => format!("%{byte:02X}"),
    });
    encoded.collect()
}

fn decode(text: &str) -> Option<String> {
    let mut parts = text.split('%');
    let mut bytes = parts.next()?.as_bytes().to_vec();
    for part in parts {
        let (code, plain) = part.split_at_checked(2)?;
        bytes.extend(HEXUPPER.decode(code.as_bytes()).ok()?);
        bytes.extend(plain.as_bytes());
    }
    String::from_utf8(bytes).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    const CAT: &str = "https://media.gifsnap.com/gifs/klipy_1.gif";

    fn link(size: Option<(u16, u16)>, title: &str) -> GifLink {
        GifLink {
            name: "klipy_1.gif".into(),
            size,
            title: title.into(),
        }
    }

    #[test]
    fn a_name_is_one_plain_file_name() {
        let longest = "a".repeat(156);
        for (name, stem) in [
            ("klipy_1.gif", "klipy_1"),
            ("Happy-Cat_2.webp", "Happy-Cat_2"),
            (&format!("{longest}.gif"), &longest),
        ] {
            assert_eq!(gif_stem(name), Some(stem), "{name}");
        }
        for name in [
            "",
            ".gif",
            ".webp",
            "cat",
            "cat.png",
            "cat.GIF",
            "cat.gif ",
            "cat.gif.png",
            "cat.mp4.gif",
            "../cat.gif",
            "..gif",
            "a/cat.gif",
            "a\\cat.gif",
            "%2e%2e.gif",
            "cat.gif?size=1",
            "cat.gif#1x1",
            "c at.gif",
            "käfer.gif",
            "cat\0.gif",
            "cat\n.gif",
            &format!("{longest}a.gif"),
        ] {
            assert_eq!(gif_stem(name), None, "{name:?}");
        }
    }

    #[test]
    fn a_link_reads_back_as_it_was_written() {
        for (about, link) in [
            ("", link(None, "")),
            ("#498x281", link(Some((498, 281)), "")),
            ("#1x4096-Cat", link(Some((1, 4096)), "Cat")),
            (
                "#498x281-Happy-cat-waves",
                link(Some((498, 281)), "Happy cat waves"),
            ),
            (
                "#498x281-caf%C3%A9-%E7%8C%AB-2",
                link(Some((498, 281)), "café 猫 2"),
            ),
        ] {
            let word = format!("{CAT}{about}");
            assert_eq!(link.to_string(), word);
            assert_eq!(GifLink::parse(&word), Some(link), "{word}");
        }
    }

    #[test]
    fn a_title_becomes_plain_words_in_a_link() {
        let long = "ab ".repeat(40);
        for (title, words) in [
            ("  \"Oh, no!\" - it's 100% me  ", "-Oh-no-it-s-100-me"),
            ("Ольга & Zoë", "-%D0%9E%D0%BB%D1%8C%D0%B3%D0%B0-Zo%C3%AB"),
            ("a\u{202e}b\0c\nd/e#f?g", "-a-b-c-d-e-f-g"),
            ("🎉 ... 🎉", ""),
            ("", ""),
            (&"é".repeat(81), &format!("-{}", "%C3%A9".repeat(80))),
            // The cut falls between two words.
            (
                &format!("{}b c", "a".repeat(78)),
                &format!("-{}b", "a".repeat(78)),
            ),
            (&long, &format!("-{}ab", "ab-".repeat(26))),
        ] {
            let word = link(Some((8, 9)), title).to_string();
            assert_eq!(word, format!("{CAT}#8x9{words}"), "{title}");
            let read = GifLink::parse(&word).unwrap();
            assert_eq!(read.to_string(), word);
        }
        assert_eq!(link(None, "Happy cat").to_string(), CAT);
    }

    #[test]
    fn a_word_keeps_its_accents_and_vowel_signs() {
        for (title, read) in [
            ("नमस्ते, हिन्दी!", "नमस्ते हिन्दी"),
            ("น่ารัก สวัสดีปีใหม่", "น่ารัก สวัสดีปีใหม่"),
            (
                "re\u{301}sume\u{301} (cafe\u{301})",
                "re\u{301}sume\u{301} cafe\u{301}",
            ),
            // Here no letter comes before the mark.
            ("\u{2764}\u{fe0f} tea -\u{301}- \u{301}", "tea"),
        ] {
            let word = link(Some((8, 9)), title).to_string();
            assert_eq!(GifLink::parse(&word).unwrap().title, read);
        }
    }

    #[test]
    fn anything_else_is_no_gif() {
        let name = "a".repeat(157);
        let words = "a".repeat(81);
        for word in [
            "",
            "klipy_1.gif",
            "http://media.gifsnap.com/gifs/klipy_1.gif",
            "HTTPS://media.gifsnap.com/gifs/klipy_1.gif",
            "https://media.gifsnap.com",
            "https://media.gifsnap.com/gifs/",
            "https://gifsnap.com/gifs/klipy_1.gif",
            "https://media.gifsnap.com.example.org/gifs/klipy_1.gif",
            "https://mara@media.gifsnap.com/gifs/klipy_1.gif",
            "https://media.gifsnap.com:443/gifs/klipy_1.gif",
            "https://media.gifsnap.com//gifs/klipy_1.gif",
            "https://media.gifsnap.com/thumbnails/klipy_1.webp",
            "https://media.gifsnap.com/gifs/klipy_1.png",
            "https://media.gifsnap.com/gifs/more/klipy_1.gif",
            "https://media.gifsnap.com/gifs/../klipy_1.gif",
            "https://media.gifsnap.com/gifs/%2e%2e/klipy_1.gif",
            "https://media.gifsnap.com/gifs/klipy_1.gif/",
            "https://media.gifsnap.com/gifs/klipy_1.gif?size=1",
            "https://media.gifsnap.com/gifs/klipy_1.gif?size=1#8x9-Cat",
            " https://media.gifsnap.com/gifs/klipy_1.gif",
            "https://media.gifsnap.com/gifs/klipy_1.gif ",
            "https://media.gifsnap.com/gifs/klipy_1.gif,",
            "<https://media.gifsnap.com/gifs/klipy_1.gif>",
            &format!("https://media.gifsnap.com/gifs/{name}.gif"),
        ] {
            assert_eq!(GifLink::parse(word), None, "{word}");
        }
        for about in [
            "#",
            "#Happy-cat",
            "#8",
            "#8x",
            "#x9",
            "#8x9x10",
            "#8X9",
            "#8,9",
            "#0x9",
            "#8x0",
            "#4097x9",
            "#8x4097",
            "#8x70000",
            "#-8x9",
            "#+8x9",
            "#08x9",
            "#8x9-",
            "#8x9--Cat",
            "#8x9-Cat-",
            "#8x9-Happy--cat",
            "#8x9-Happy cat",
            "#8x9-Happy_cat",
            "#8x9-Happy%20cat",
            "#8x9-Happy%2Dcat",
            "#8x9-%43at",
            "#8x9-café",
            "#8x9-caf%c3%a9",
            "#8x9-caf%C3",
            "#8x9-caf%C",
            "#8x9-100%",
            "#8x9-%E2%80%AE",
            "#8x9-%CC%81Cat",
            "#8x9-Happy-%CC%81",
            "#8x9-Cat#more",
            &format!("#8x9-{words}"),
        ] {
            let word = format!("{CAT}{about}");
            assert_eq!(GifLink::parse(&word), None, "{word}");
        }
    }
}
