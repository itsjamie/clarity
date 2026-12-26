//! What a message is made of: text, the people it mentions, links and code. All of it stays text,
//! and nothing in it can become markup.
//!
//! The browser has the same rules with the same examples, in
//! `web/src/features/groups/components/conversation/message-text.ts`.
//!
//! This runs for every message on screen in every frame. Whatever somebody sends, a text that is
//! twice as long takes only twice the time.
use clarity_protocol::{GIF_MEDIA_URL, GifLink, code, links::AppLink, profile::is_hidden};
use std::{iter::successors, ops::Range};
use unicode_segmentation::UnicodeSegmentation as _;
use url::Url;

use crate::gifs;

/// A part of a message.
#[derive(Debug, PartialEq)]
pub enum Part<'a> {
    Text(&'a str),
    /// The name of somebody whom the message mentions.
    Person(&'a str),
    Link {
        /// The address as it was typed.
        text: &'a str,
        /// Where it really goes. This is ASCII, so no letter in it can look like another one.
        url: String,
    },
    /// The link to a room of the same server, with the key to it.
    Room(String),
    /// The link to the very room whose chat this is in.
    ThisRoom(String),
    /// The link into a group of the same server. It works once, for one person.
    Invitation(String),
    /// The link to a GIF. Opening it tells the provider who looks.
    Gif(GifLink),
    /// Text between backticks.
    Code(&'a str),
    /// Lines between two rows of three backticks.
    Block(&'a str),
}

/// The parts of a message in order. `server` is an address on the server that it came from, and in
/// the chat of a room the link to that room. `name_of` knows the names of the members by their
/// friend codes. The codes of anyone else stay text.
pub fn parts<'a>(
    mut body: &'a str,
    server: &str,
    name_of: impl Fn(&str) -> Option<&'a str>,
) -> Vec<Part<'a>> {
    let mut parts = vec![];
    while let Some((before, code, after)) = block(body) {
        in_lines(before, server, &name_of, &mut parts);
        parts.push(Part::Block(code));
        body = after;
    }
    in_lines(body, server, &name_of, &mut parts);
    parts
}

/// The first block of code in a text, between what is before and after it. A word behind the first
/// backticks names the language, and nobody needs to read it.
fn block(text: &str) -> Option<(&str, &str, &str)> {
    const ROW: &str = "```";
    let opens = |line: &str| {
        let language = |c: char| c.is_ascii_alphanumeric() || "_+#.-".contains(c);
        let after = line.strip_prefix(ROW);
        let after = after.map(|after| after.trim_start_matches(language));
        after.is_some_and(|after| after.ends_with('\n') && after.trim().is_empty())
    };
    let mut at = 0;
    // Where the block starts, and where the code in it does.
    let mut opened = None;
    for line in text.split_inclusive('\n') {
        let next = at + line.len();
        if let Some((start, code)) = opened {
            // The code can end on the same line.
            if let Some(last) = line.trim_end().strip_suffix(ROW) {
                let code = &text[code..at + last.len()];
                let code = code.strip_suffix('\n').unwrap_or(code);
                return Some((&text[..start], code, &text[next..]));
            }
        } else if opens(line) {
            opened = Some((at, next));
        }
        at = next;
    }
    None
}

/// Everything that is no block.
fn in_lines<'a>(
    text: &'a str,
    server: &str,
    name_of: &impl Fn(&str) -> Option<&'a str>,
    parts: &mut Vec<Part<'a>>,
) {
    let mut mentions = code::mentions(text).peekable();
    // How far the text is in `parts`, and how far it was read.
    let (mut done, mut at) = (0, 0);
    while let Some(next) = text[at..].find(['`', '@', 'h', 'H']) {
        at += next;
        let rest = &text[at..];
        // Also what turns out to be plain text is read only once.
        let (part, length) = match rest.as_bytes()[0] {
            b'`' => inline(rest),
            b'@' => {
                while mentions.next_if(|(place, _)| place.start < at).is_some() {}
                match mentions.next_if(|(place, _)| place.start == at) {
                    Some((place, code)) => (name_of(&code).map(Part::Person), place.len()),
                    None => (None, 1),
                }
            }
            _ => link(rest, server),
        };
        if let Some(part) = part {
            if done < at {
                parts.push(Part::Text(&text[done..at]));
            }
            parts.push(part);
            done = at + length;
        }
        at += length;
    }
    if done < text.len() {
        parts.push(Part::Text(&text[done..]));
    }
}

/// Code at the start of a text, up to as many backticks on the same line as before it.
fn inline(text: &str) -> (Option<Part<'_>>, usize) {
    let row = |at: usize| text[at..].bytes().take_while(|b| *b == b'`').count();
    let ticks = row(0);
    if ticks > 3 {
        return (None, ticks);
    }
    let mut at = ticks;
    while let Some(next) = text[at..].find(['`', '\n']) {
        at += next;
        match row(at) {
            0 => break,
            same if same == ticks => return (Some(Part::Code(&text[ticks..at])), at + ticks),
            other => at += other,
        }
    }
    (None, ticks)
}

/// An address at the start of a text. Only web pages have one.
fn link<'a>(text: &'a str, server: &str) -> (Option<Part<'a>>, usize) {
    let starts = |with: &str| {
        let start = text.get(..with.len());
        start.is_some_and(|start| start.eq_ignore_ascii_case(with))
    };
    if !starts("https://") && !starts("http://") {
        return (None, 1);
    }
    let typed = address(text);
    let address = without_punctuation(typed);
    if let Some(gif) = GifLink::parse(address) {
        return (Some(Part::Gif(gif)), address.len());
    }
    if !has_possible_host(address) {
        return (None, typed.len());
    }
    // A name before the host only serves to make it look like another one.
    let honest = |url: &Url| url.username().is_empty() && url.password().is_none();
    let Some(url) = Url::parse(address).ok().filter(honest) else {
        return (None, typed.len());
    };
    let part = if is_invitation(address, server) {
        Part::Invitation(url.into())
    } else if is_room(&url, server) {
        match Url::parse(server.trim()) {
            Ok(here) if here.path() == url.path() => Part::ThisRoom(url.into()),
            _ => Part::Room(url.into()),
        }
    } else {
        Part::Link {
            text: address,
            url: url.into(),
        }
    };
    (Some(part), address.len())
}

/// An address up to where it ends for sure.
fn address(text: &str) -> &str {
    // The browser asks for `\p{C}`, which Rust does not know. This list has more of what draws
    // nothing. It lacks private and unassigned code points, which `url` shows as numbers.
    let ends = |c: char| c.is_whitespace() || is_hidden(c) || matches!(c, '<' | '>' | '"');
    text.split(ends).next().unwrap_or(text)
}

/// Whether no name in the host of an address, between its dots, is longer than any can be. To read
/// one in other letters takes a time that grows with the square of its length.
fn has_possible_host(address: &str) -> bool {
    const LONGEST: usize = 63;
    let mut pieces = address.split(['/', '\\', '?', '#']).skip(1);
    let host = pieces.find(|piece| !piece.is_empty()).unwrap_or_default();
    let mut names = host.split(['.', ':']);
    names.all(|name| name.chars().nth(LONGEST).is_none())
}

/// An address without what belongs to the sentence around it. A bracket stays if the address opened
/// it itself.
fn without_punctuation(typed: &str) -> &str {
    let count = |bracket: char| typed.matches(bracket).count();
    let mut unopened = [('(', ')'), ('[', ']'), ('{', '}')]
        .map(|(open, close)| (close, count(close).saturating_sub(count(open))));
    typed.trim_end_matches(
        |last| match unopened.iter_mut().find(|(close, _)| *close == last) {
            Some((_, 0)) => false,
            Some((_, more)) => {
                *more -= 1;
                true
            }
            None => ".,;:!?'»”’…。，、！？；：）」』】》".contains(last),
        },
    )
}

/// A link that lets somebody into a group of this server.
fn is_invitation(address: &str, server: &str) -> bool {
    let Some(AppLink::Group { origin, .. }) = AppLink::parse(address) else {
        return false;
    };
    Url::parse(server.trim()).is_ok_and(|server| server.origin().ascii_serialization() == origin)
}

/// A link that lets somebody into a room of this server. Without its key nobody gets in.
fn is_room(url: &Url, server: &str) -> bool {
    let id = url.path().strip_prefix("/r/").unwrap_or_default();
    let plain = |b: u8| b.is_ascii_alphanumeric() || b"_-".contains(&b);
    !id.is_empty()
        && id.bytes().all(plain)
        && url.fragment().is_some_and(|key| !key.is_empty())
        && Url::parse(server.trim()).is_ok_and(|server| server.origin() == url.origin())
}

/// The text on a line that has no room for pictures. The link of a GIF may have been cut off there,
/// and still says what it is.
pub fn without_pictures(text: &str) -> String {
    let mut line = String::new();
    let mut rest = text;
    while let Some(at) = rest.find("https://") {
        line += &rest[..at];
        let typed = address(&rest[at..]);
        rest = &rest[at + typed.len()..];
        let word = without_punctuation(typed);
        let cut = || typed.strip_suffix('…').and_then(cut_title);
        if let Some(gif) = GifLink::parse(word) {
            line += &gifs::label(&gif.title);
            line += &typed[word.len()..];
        } else if let Some(title) = cut() {
            line += &gifs::label(&title);
            line.push('…');
        } else {
            line += typed;
        }
    }
    line + rest
}

/// The title of a GIF whose link was cut off, such as in a quote, as far as it goes. None for
/// another link.
fn cut_title(word: &str) -> Option<String> {
    /// No link to a GIF is longer.
    const LONGEST: usize = 1200;
    let folder = format!("{GIF_MEDIA_URL}/gifs/");
    if !word.starts_with(&folder) {
        let known = folder.starts_with(word) && word.len() > "https://media.".len();
        return known.then(String::new);
    }
    let ends = (folder.len()..=word.len().min(LONGEST)).rev();
    let link = ends
        .filter_map(|end| word.get(..end))
        .find_map(GifLink::parse);
    Some(link.map(|link| link.title).unwrap_or_default())
}

/// What a message leaves to copy besides its text: the links of its GIFs. The second says whether
/// it has any text.
pub fn copyable(body: &str) -> (Vec<String>, bool) {
    let parts = parts(body, "", |_| None);
    let links = parts.iter().filter_map(|part| match part {
        Part::Gif(link) => Some(link.to_string()),
        _ => None,
    });
    let words = |part: &Part| match part {
        Part::Gif(_) => false,
        Part::Text(text) => !text.trim().is_empty(),
        _ => true,
    };
    (links.collect(), parts.iter().any(words))
}

/// Where `term` stands in a text. Upper and lower case are alike, as for the server. A sign counts
/// as a whole, because a part of an emoji is another emoji.
pub fn places(text: &str, term: &str) -> Vec<Range<usize>> {
    let signs = text.grapheme_indices(true).map(|(at, _)| at);
    let signs: Vec<_> = signs.chain([text.len()]).collect();
    let mut places: Vec<Range<usize>> = vec![];
    let term = term.to_ascii_lowercase();
    for (at, term) in text.to_ascii_lowercase().match_indices(&term) {
        let start = signs[signs.partition_point(|sign| *sign <= at) - 1];
        let end = signs[signs.partition_point(|sign| *sign < at + term.len())];
        match places.last_mut() {
            Some(last) if start < last.end => last.end = end,
            _ => places.push(start..end),
        }
    }
    places
}

/// Turns the sign before it into an emoji.
const IN_COLOR: char = '\u{fe0f}';

/// A few emoji and nothing else. They say more when they are large.
pub fn only_emoji(body: &str) -> bool {
    /// In UTF-16, as the browser counts.
    const MOST: usize = 60;
    // Some signs are among them that people read as text, such as a trademark.
    let colored = |c: char| c == IN_COLOR || is_emoji(c);
    body.encode_utf16().nth(MOST).is_none()
        && body.contains(colored)
        && successors(Some(body), |rest| after_emoji(rest)).last() == Some("")
}

/// What follows the emoji or the space at the start of a text.
fn after_emoji(text: &str) -> Option<&str> {
    let first = text.chars().next()?;
    let rest = &text[first.len_utf8()..];
    match first {
        // Digits get a key around them.
        '0'..='9' | '#' | '*' => {
            let rest = rest.strip_prefix(IN_COLOR).unwrap_or(rest);
            rest.strip_prefix('\u{20e3}')
        }
        _ if first.is_whitespace() => Some(rest),
        _ => after_picture(text),
    }
}

/// The same for a picture. It can have a skin color, and be joined from several.
fn after_picture(text: &str) -> Option<&str> {
    let first = text.chars().next()?;
    let mut rest = &text[first.len_utf8()..];
    if is_picture(first) {
        rest = rest.strip_prefix(IN_COLOR).unwrap_or(rest);
    } else if !is_emoji(first) {
        return None;
    }
    let rest = rest
        .strip_prefix(|c| matches!(c, '\u{1f3fb}'..='\u{1f3ff}'))
        .unwrap_or(rest);
    match rest.strip_prefix('\u{200d}') {
        Some(joined) => after_picture(joined),
        // Letters that nobody sees tell apart some flags.
        None => Some(rest.trim_start_matches(|c| matches!(c, '\u{e0020}'..='\u{e007f}'))),
    }
}

/// An emoji without being asked: `Emoji_Presentation` in `emoji-data.txt` of Unicode 17.0.
fn is_emoji(c: char) -> bool {
    matches!(c as u32,
        0x231a | 0x231b | 0x23e9..=0x23ec | 0x23f0 | 0x23f3 | 0x25fd | 0x25fe | 0x2614 | 0x2615
        | 0x2648..=0x2653 | 0x267f | 0x2693 | 0x26a1 | 0x26aa | 0x26ab | 0x26bd | 0x26be
        | 0x26c4 | 0x26c5 | 0x26ce | 0x26d4 | 0x26ea | 0x26f2 | 0x26f3 | 0x26f5 | 0x26fa | 0x26fd
        | 0x2705 | 0x270a | 0x270b | 0x2728 | 0x274c | 0x274e | 0x2753..=0x2755 | 0x2757
        | 0x2795..=0x2797 | 0x27b0 | 0x27bf | 0x2b1b | 0x2b1c | 0x2b50 | 0x2b55 | 0x1f004 | 0x1f0cf
        | 0x1f18e | 0x1f191..=0x1f19a | 0x1f1e6..=0x1f1ff | 0x1f201 | 0x1f21a | 0x1f22f
        | 0x1f232..=0x1f236 | 0x1f238..=0x1f23a | 0x1f250 | 0x1f251 | 0x1f300..=0x1f320
        | 0x1f32d..=0x1f335 | 0x1f337..=0x1f37c | 0x1f37e..=0x1f393 | 0x1f3a0..=0x1f3ca
        | 0x1f3cf..=0x1f3d3 | 0x1f3e0..=0x1f3f0 | 0x1f3f4 | 0x1f3f8..=0x1f43e | 0x1f440
        | 0x1f442..=0x1f4fc | 0x1f4ff..=0x1f53d | 0x1f54b..=0x1f54e | 0x1f550..=0x1f567 | 0x1f57a
        | 0x1f595 | 0x1f596 | 0x1f5a4 | 0x1f5fb..=0x1f64f | 0x1f680..=0x1f6c5 | 0x1f6cc
        | 0x1f6d0..=0x1f6d2 | 0x1f6d5..=0x1f6d8 | 0x1f6dc..=0x1f6df | 0x1f6eb | 0x1f6ec
        | 0x1f6f4..=0x1f6fc | 0x1f7e0..=0x1f7eb | 0x1f7f0 | 0x1f90c..=0x1f93a | 0x1f93c..=0x1f945
        | 0x1f947..=0x1f9ff | 0x1fa70..=0x1fa7c | 0x1fa80..=0x1fa8a | 0x1fa8e..=0x1fac6 | 0x1fac8
        | 0x1facd..=0x1fadc | 0x1fadf..=0x1faea | 0x1faef..=0x1faf8)
}

/// What can be one at all: `Extended_Pictographic` in the same file.
fn is_picture(c: char) -> bool {
    matches!(c as u32,
        0xa9 | 0xae | 0x203c | 0x2049 | 0x2122 | 0x2139 | 0x2194..=0x2199 | 0x21a9 | 0x21aa
        | 0x231a | 0x231b | 0x2328 | 0x23cf | 0x23e9..=0x23f3 | 0x23f8..=0x23fa | 0x24c2
        | 0x25aa | 0x25ab | 0x25b6 | 0x25c0 | 0x25fb..=0x25fe | 0x2600..=0x2604 | 0x260e | 0x2611
        | 0x2614 | 0x2615 | 0x2618 | 0x261d | 0x2620 | 0x2622 | 0x2623 | 0x2626 | 0x262a
        | 0x262e | 0x262f | 0x2638..=0x263a | 0x2640 | 0x2642 | 0x2648..=0x2653 | 0x265f | 0x2660
        | 0x2663 | 0x2665 | 0x2666 | 0x2668 | 0x267b | 0x267e | 0x267f | 0x2692..=0x2697 | 0x2699
        | 0x269b | 0x269c | 0x26a0 | 0x26a1 | 0x26a7 | 0x26aa | 0x26ab | 0x26b0 | 0x26b1
        | 0x26bd | 0x26be | 0x26c4 | 0x26c5 | 0x26c8 | 0x26ce | 0x26cf | 0x26d1 | 0x26d3 | 0x26d4
        | 0x26e9 | 0x26ea | 0x26f0..=0x26f5 | 0x26f7..=0x26fa | 0x26fd | 0x2702 | 0x2705
        | 0x2708..=0x270d | 0x270f | 0x2712 | 0x2714 | 0x2716 | 0x271d | 0x2721 | 0x2728
        | 0x2733 | 0x2734 | 0x2744 | 0x2747 | 0x274c | 0x274e | 0x2753..=0x2755 | 0x2757
        | 0x2763 | 0x2764 | 0x2795..=0x2797 | 0x27a1 | 0x27b0 | 0x27bf | 0x2934 | 0x2935
        | 0x2b05..=0x2b07 | 0x2b1b | 0x2b1c | 0x2b50 | 0x2b55 | 0x3030 | 0x303d | 0x3297 | 0x3299
        | 0x1f004 | 0x1f02c..=0x1f02f | 0x1f094..=0x1f09f | 0x1f0af | 0x1f0b0 | 0x1f0c0
        | 0x1f0cf | 0x1f0d0 | 0x1f0f6..=0x1f0ff | 0x1f170 | 0x1f171 | 0x1f17e | 0x1f17f | 0x1f18e
        | 0x1f191..=0x1f19a | 0x1f1ae..=0x1f1e5 | 0x1f201..=0x1f20f | 0x1f21a | 0x1f22f
        | 0x1f232..=0x1f23a | 0x1f23c..=0x1f23f | 0x1f249..=0x1f25f | 0x1f266..=0x1f321
        | 0x1f324..=0x1f393 | 0x1f396 | 0x1f397 | 0x1f399..=0x1f39b | 0x1f39e..=0x1f3f0
        | 0x1f3f3..=0x1f3f5 | 0x1f3f7..=0x1f3fa | 0x1f400..=0x1f4fd | 0x1f4ff..=0x1f53d
        | 0x1f549..=0x1f54e | 0x1f550..=0x1f567 | 0x1f56f | 0x1f570 | 0x1f573..=0x1f57a | 0x1f587
        | 0x1f58a..=0x1f58d | 0x1f590 | 0x1f595 | 0x1f596 | 0x1f5a4 | 0x1f5a5 | 0x1f5a8
        | 0x1f5b1 | 0x1f5b2 | 0x1f5bc | 0x1f5c2..=0x1f5c4 | 0x1f5d1..=0x1f5d3 | 0x1f5dc..=0x1f5de
        | 0x1f5e1 | 0x1f5e3 | 0x1f5e8 | 0x1f5ef | 0x1f5f3 | 0x1f5fa..=0x1f64f | 0x1f680..=0x1f6c5
        | 0x1f6cb..=0x1f6d2 | 0x1f6d5..=0x1f6e5 | 0x1f6e9 | 0x1f6eb..=0x1f6f0 | 0x1f6f3..=0x1f6ff
        | 0x1f7da..=0x1f7ff | 0x1f80c..=0x1f80f | 0x1f848..=0x1f84f | 0x1f85a..=0x1f85f
        | 0x1f888..=0x1f88f | 0x1f8ae | 0x1f8af | 0x1f8bc..=0x1f8bf | 0x1f8c2..=0x1f8cf
        | 0x1f8d9..=0x1f8ff | 0x1f90c..=0x1f93a | 0x1f93c..=0x1f945 | 0x1f947..=0x1f9ff
        | 0x1fa58..=0x1fa5f | 0x1fa6e..=0x1faff | 0x1fc00..=0x1fffd)
}

#[cfg(test)]
mod tests {
    use super::{Part::*, *};

    const MARA: &str = "clr-ABCD-EFGH";
    const SERVER: &str = "https://clarity.example";

    fn read(body: &str) -> Vec<Part<'_>> {
        parts(body, SERVER, |code| (code == MARA).then_some("Mara"))
    }

    fn page(text: &str) -> Part<'_> {
        to(text, text)
    }

    fn to<'a>(text: &'a str, url: &str) -> Part<'a> {
        let url = url.to_owned();
        Link { text, url }
    }

    // These are the examples of the browser, in the same order.

    #[test]
    fn a_member_is_found_wherever_the_code_stands_alone() {
        assert_eq!(
            read("Hi @clr-ABCD-EFGH, look"),
            [Text("Hi "), Person("Mara"), Text(", look")]
        );
        assert_eq!(read("@CLR-abcd-efgh"), [Person("Mara")]);
    }

    #[test]
    fn everything_else_stays_as_it_was_typed() {
        for body in [
            "me@clr-ABCD-EFGH",
            "@clr-ABCD-EFGHI",
            "x/@clr-ABCD-EFGH",
            "@clr-ABCD",
            "@clr-ZZZZ-ZZZZ",
        ] {
            assert_eq!(read(body), [Text(body)]);
        }
        assert_eq!(read(""), []);
    }

    #[test]
    fn the_punctuation_around_an_address_belongs_to_the_sentence() {
        assert_eq!(
            read("See https://example.com/map. Or (https://example.com/a_(b))!"),
            [
                Text("See "),
                page("https://example.com/map"),
                Text(". Or ("),
                page("https://example.com/a_(b)"),
                Text(")!"),
            ]
        );
        assert_eq!(
            read("“https://example.com/?q=1,2&x”"),
            [Text("“"), page("https://example.com/?q=1,2&x"), Text("”")]
        );
    }

    #[test]
    fn only_web_pages_are_links() {
        for body in [
            "javascript:alert(1)",
            "data:text/html,hi",
            "file:///C:/x",
            "ftp://example.com",
            "www.example.com",
            "https://",
            "http://?",
        ] {
            assert_eq!(read(body), [Text(body)]);
        }
    }

    #[test]
    fn an_address_cannot_pretend_to_be_another_one() {
        let name = "https://bank.example@evil.example/";
        assert_eq!(read(name), [Text(name)]);
        // An invisible character turns the reading direction around.
        assert_eq!(
            read("https://example.com/\u{202e}gnp.exe"),
            [page("https://example.com/"), Text("\u{202e}gnp.exe")]
        );
        let other = "https://ex\u{430}mple.com";
        assert_eq!(read(other), [to(other, "https://xn--exmple-4nf.com/")]);
    }

    #[test]
    fn no_link_goes_to_a_host_with_a_name_that_none_can_have() {
        // Reading 990 different letters takes more than 2 ms, and that in every frame.
        let letters = |count: u32| -> String {
            (0..count)
                .filter_map(|n| char::from_u32(0x4e00 + n))
                .collect()
        };
        for name in [
            letters(990),
            letters(64),
            "a".repeat(64),
            "xn--".to_owned() + &"a".repeat(1990),
        ] {
            for body in [
                format!("https://{name}.example/"),
                format!("https://www.{name}:80"),
                format!("https://\\/{name}?a"),
            ] {
                assert_eq!(read(&body), [Text(&body)]);
            }
        }
        for name in [letters(15), "a".repeat(63)] {
            let body = format!("https://{name}.{name}.{name}:8080/{}", "a".repeat(990));
            assert!(
                matches!(read(&body)[..], [Link { text, .. }] if text == body),
                "{body}"
            );
        }
    }

    #[test]
    fn the_rooms_of_this_server_are_known() {
        let room = "https://clarity.example/r/abc123?access=x#key";
        assert_eq!(read(room), [Room(room.into())]);
        // Without its key nobody gets in, and another server is another place.
        for body in [
            "https://clarity.example/r/abc123",
            "https://elsewhere.example/r/abc123#key",
        ] {
            assert_eq!(read(body), [page(body)]);
        }
    }

    #[test]
    fn an_invitation_into_a_group_of_this_server_is_known() {
        const CODE: &str = "0b6e746969f748158a8602d8347f951b";
        let link = format!("https://clarity.example/join#{CODE}");
        assert_eq!(
            read(&format!("Come in: {link}.")),
            [Text("Come in: "), Invitation(link.clone()), Text(".")]
        );
        for other in [
            // It lost its end.
            link[..link.len() - 1].to_owned(),
            format!("https://elsewhere.example/join#{CODE}"),
            // This one links a device, and nobody else should have it.
            "https://clarity.example/link#K7QM4RTX9P".into(),
        ] {
            assert_eq!(read(&other), [page(&other)]);
        }
    }

    const CAT: &str = "https://media.gifsnap.com/gifs/klipy_1.gif#498x281-Happy-cat-waves";
    const BARE: &str = "https://media.gifsnap.com/gifs/happy_dance-1.gif";

    #[test]
    fn gifs_are_found_between_words_with_their_size_and_title() {
        let gif = GifLink {
            name: "klipy_1.gif".into(),
            size: Some((498, 281)),
            title: "Happy cat waves".into(),
        };
        let body = format!("Look: {CAT}!");
        assert_eq!(read(&body), [Text("Look: "), Gif(gif), Text("!")]);
        let bare = GifLink {
            name: "happy_dance-1.gif".into(),
            size: None,
            title: String::new(),
        };
        assert_eq!(read(BARE), [Gif(bare)]);
        // Only the one way to write it counts. The rest is a page like any other.
        for other in [
            &format!("{BARE}?size=1"),
            &format!("{BARE}#1x0"),
            "https://media.gifsnap.com/gifs/../a.gif",
            "https://media.gifsnap.com/gifs/a.png",
        ] {
            assert!(matches!(read(other)[..], [Link { .. }]), "{other}");
        }
        assert_eq!(read(&format!("`{CAT}`")), [Code(CAT)]);
    }

    #[test]
    fn a_line_without_pictures_says_what_they_are_also_when_their_link_was_cut_off() {
        let start = |length: usize| format!("{}…", &CAT[..length]);
        for (typed, read) in [
            (
                format!("Look: {CAT}. And {BARE}"),
                "Look: GIF: Happy cat waves. And GIF",
            ),
            (start(CAT.len() - 2), "GIF: Happy cat wav…"),
            (format!("Look: {}", start(45)), "Look: GIF…"),
            ("Look: https://media.gifs…".into(), "Look: GIF…"),
        ] {
            assert_eq!(without_pictures(&typed), read);
        }
        for other in [
            "See https://example.com/a.gif",
            "See https://media.example.com/gi…",
            "Wait…",
        ] {
            assert_eq!(without_pictures(other), other);
        }
    }

    #[test]
    fn a_cut_link_keeps_as_much_of_its_title_as_it_has() {
        let word = "https://media.gifsnap.com/gifs/klipy_1.gif#498x281-Happy-caf%C3%A9-cat";
        let cut = |end: &str| cut_title(&word[..word.find(end).unwrap() + end.len()]);
        for (end, title) in [
            ("cat", "Happy café cat"),
            ("%A9-", "Happy café"),
            ("%C3%A", "Happy caf"),
            ("Hap", "Hap"),
            ("281-", ""),
            ("498x", ""),
            ("#", ""),
            (".gi", ""),
            ("gifs/", ""),
            ("media.gif", ""),
        ] {
            assert_eq!(cut(end).as_deref(), Some(title), "{end}");
        }
        for other in [
            "https://media.",
            "https://",
            "https://media.example.org/gifs/a.gif",
            "https://media.gifsnap.org/",
        ] {
            assert_eq!(cut_title(other), None, "{other}");
        }
    }

    #[test]
    fn there_are_only_links_to_copy_when_nothing_else_was_said() {
        let links = |links: &[&str]| links.iter().map(|link| link.to_string()).collect();
        assert_eq!(copyable(CAT), (links(&[CAT]), false));
        let two = format!("{CAT}\n{BARE}");
        assert_eq!(copyable(&two), (links(&[CAT, BARE]), false));
        assert_eq!(copyable(&format!("Look: {CAT}")), (links(&[CAT]), true));
        assert_eq!(copyable("See https://example.com"), (vec![], true));
    }

    #[test]
    fn what_stands_between_backticks_stays_as_it_is() {
        assert_eq!(
            read("Run `ls -la @clr-ABCD-EFGH` now"),
            [Text("Run "), Code("ls -la @clr-ABCD-EFGH"), Text(" now")]
        );
        assert_eq!(read("``a ` b``"), [Code("a ` b")]);
        assert_eq!(read("```one line```"), [Code("one line")]);
        for body in ["`", "``", "a ` b", "`a\nb`"] {
            assert_eq!(read(body), [Text(body)]);
        }
    }

    #[test]
    fn the_lines_between_two_rows_of_three_are_one_block() {
        assert_eq!(
            read("Look:\n```ts\nif (a) {\n\n  b();\n}\n```\nIt works"),
            [
                Text("Look:\n"),
                Block("if (a) {\n\n  b();\n}"),
                Text("It works")
            ]
        );
        assert_eq!(
            read("```\n<b>https://example.com</b>\n```"),
            [Block("<b>https://example.com</b>")]
        );
        // It was never closed.
        assert_eq!(read("```\na"), [Text("```\na")]);
    }

    #[test]
    fn a_message_of_a_few_emoji_is_known() {
        for body in [
            "\u{1f389}",
            "\u{1f44d}\u{1f3fd} \u{1f602}",
            "\u{2764}\u{fe0f}",
            "\u{1f468}\u{200d}\u{1f469}\u{200d}\u{1f467}",
            "\u{1f1e8}\u{1f1e6}",
            "1\u{fe0f}\u{20e3}",
        ] {
            assert!(only_emoji(body), "{body:?}");
        }
        let many = "\u{1f389}".repeat(40);
        for body in ["", " ", "42", "\u{2122}", "\u{1f389} yes", &many] {
            assert!(!only_emoji(body), "{body:?}");
        }
    }

    #[test]
    fn a_search_never_takes_an_emoji_apart() {
        for (text, term, all) in [
            ("a 👩‍🚀 and 👩", "👩", vec!["👩‍🚀", "👩"]),
            ("a 👩‍🚀!", "🚀!", vec!["👩‍🚀!"]),
            ("❤️ 👍🏽 1️⃣2", "❤", vec!["❤️"]),
            ("❤️ 👍🏽 1️⃣2", "1", vec!["1️⃣"]),
            // Twice in one emoji, and once from one into the next.
            ("👩‍👩‍👦", "👩", vec!["👩‍👩‍👦"]),
            ("👩x👩‍👩x👩", "👩x👩", vec!["👩x👩‍👩x👩"]),
        ] {
            let found = places(text, term);
            let found: Vec<_> = found.into_iter().map(|place| &text[place]).collect();
            assert_eq!(found, all, "{term} in {text}");
        }
    }

    #[test]
    fn a_search_finds_its_words_as_they_were_typed() {
        // In turns: not found, found, not found and so on.
        fn turns<'a>(text: &'a str, term: &str) -> Vec<&'a str> {
            let (mut turns, mut at) = (vec![], 0);
            for place in places(text, term) {
                turns.extend([&text[at..place.start], &text[place.clone()]]);
                at = place.end;
            }
            turns.push(&text[at..]);
            turns
        }
        assert_eq!(
            turns("Tent, a tent (2)", "tent"),
            ["", "Tent", ", a ", "tent", " (2)"]
        );
        assert_eq!(turns("Really (2)?", "(2)?"), ["Really ", "(2)?", ""]);
        assert_eq!(turns("nothing", "tent"), ["nothing"]);
    }

    // The browser does the same without an example for it.

    #[test]
    fn a_block_ends_with_the_first_line_that_ends_with_three() {
        assert_eq!(read("```\n```"), [Block("")]);
        assert_eq!(read("```\n\n```"), [Block("")]);
        assert_eq!(read("```\na```"), [Block("a")]);
        assert_eq!(
            read("```c++ \n\n a\n\n`````  \nb"),
            [Block("\n a\n\n``"), Text("b")]
        );
        assert_eq!(read("```\na\n```\n```\nb\n```"), [Block("a"), Block("b")]);
        // Words behind the last three are not the end, and words behind the first are no language.
        assert_eq!(read("```\na\n``` b"), [Text("```\na\n``` b")]);
        assert_eq!(read("```a b\nc\n```"), [Text("```a b\nc\n```")]);
        // Four are none, and three in the middle of a line begin nothing.
        assert_eq!(read("````\na\n````"), [Text("````\na\n````")]);
        assert_eq!(read("a```\nb\n```"), [Text("a```\nb\n```")]);
    }

    #[test]
    fn code_ends_with_as_many_backticks_as_it_began() {
        assert_eq!(read("`a``b`"), [Code("a``b")]);
        assert_eq!(read("``a`b"), [Text("``a`b")]);
        assert_eq!(read("```a`b`"), [Text("```a"), Code("b")]);
        assert_eq!(read("````a````"), [Text("````a````")]);
        assert_eq!(read("`a` `b"), [Code("a"), Text(" `b")]);
        assert_eq!(read("`https://a.example`"), [Code("https://a.example")]);
        // An address that has begun keeps them.
        assert_eq!(
            read("https://a.example/`b`"),
            [to("https://a.example/`b`", "https://a.example/%60b%60")]
        );
    }

    #[test]
    fn an_address_keeps_only_the_brackets_that_it_opened() {
        for (address, after) in [
            ("https://a.example/(b)", " c"),
            ("https://a.example/b", ") c"),
            ("https://a.example/(b)", ")."),
            ("https://a.example/((b)", "."),
            ("https://a.example/b", "?!…」。"),
            ("https://a.example/{b}", "]}"),
        ] {
            let body = format!("{address}{after}");
            let url = address.replace('{', "%7B").replace('}', "%7D");
            assert_eq!(read(&body), [to(address, &url), Text(after)]);
        }
    }

    #[test]
    fn nothing_that_nobody_sees_belongs_to_an_address() {
        // Fillers, joiners, soft hyphens, marks and turns of direction, and tags. Then spaces.
        let hidden = "\u{ad}\u{34f}\u{61c}\u{180e}\u{200b}\u{200d}\u{200f}\u{2028}\u{202a}\u{2060}\
                      \u{2066}\u{2800}\u{3164}\u{feff}\u{e0041}\u{a0}\u{3000}\t\n<>\"";
        for hidden in hidden.chars() {
            let after = format!("{hidden}b");
            let body = format!("https://a.example/{after}");
            assert_eq!(read(&body), [page("https://a.example/"), Text(&after)]);
        }
    }

    #[test]
    fn a_link_tells_where_it_really_goes() {
        for (typed, url) in [
            ("http://2130706433/a", "http://127.0.0.1/a"),
            ("https://ＥＸＡＭＰＬＥ.com", "https://example.com/"),
            (
                "https://example.com/ä?ß=€",
                "https://example.com/%C3%A4?%C3%9F=%E2%82%AC",
            ),
            ("https://example.com/a/../b", "https://example.com/b"),
            ("https:///example.com", "https://example.com/"),
        ] {
            assert_eq!(read(typed), [to(typed, url)]);
        }
        for refused in [
            "https://a:b@example.com",
            "https://:b@example.com",
            "https://a@example.com",
            "https://exa%mple.com",
            "http://example.com:99999/",
        ] {
            assert_eq!(read(refused), [Text(refused)]);
        }
    }

    #[test]
    fn a_room_is_on_the_server_of_the_message() {
        let is_room = |link: &str, server: &str| match parts(link, server, |_| None)[..] {
            [Room(_)] => true,
            [Link { .. }] => false,
            ref other => panic!("{other:?}"),
        };
        for (link, server) in [
            ("http://127.0.0.1:3000/r/a#k", "http://127.0.0.1:3000"),
            (
                "https://CLARITY.example:443/r/a_-Z9#k",
                " https://clarity.example/ ",
            ),
        ] {
            assert!(is_room(link, server), "{link}");
        }
        for (link, server) in [
            ("http://clarity.example/r/a#k", SERVER),
            ("https://clarity.example:8443/r/a#k", SERVER),
            ("https://clarity.example.evil.example/r/a#k", SERVER),
            ("https://clarity.example/r/a#", SERVER),
            ("https://clarity.example/r/#k", SERVER),
            ("https://clarity.example/r/a/b#k", SERVER),
            ("https://clarity.example/r/%2e%2e#k", SERVER),
            ("https://clarity.example/r/a#k", ""),
        ] {
            assert!(!is_room(link, server), "{link}");
        }
    }

    #[test]
    fn the_link_to_a_room_is_another_part_in_the_chat_of_that_room() {
        let chat = "https://clarity.example/r/abc?access=public#key";
        let read = |link| parts(link, chat, |_| None);
        let here = "https://clarity.example/r/abc#key";
        assert_eq!(read(here), [ThisRoom(here.into())]);
        for other in [
            "https://clarity.example/r/ABC#key",
            "https://clarity.example/r/abcd#key",
        ] {
            assert_eq!(read(other), [Room(other.into())]);
        }
        let elsewhere = "https://other.example/r/abc#key";
        assert_eq!(read(elsewhere), [page(elsewhere)]);
    }

    #[test]
    fn emoji_are_large_only_as_a_whole() {
        for body in [
            // A flag of a region, a sign beside one that is always in color, and a lone letter.
            "\u{1f3f4}\u{e0067}\u{e0062}\u{e0065}\u{e006e}\u{e0067}\u{e007f}",
            "\u{2764}\n\u{1f389}",
            "\u{1f1e8}",
            // Thirty of them are sixty in UTF-16.
            &"\u{1f389}".repeat(30),
        ] {
            assert!(only_emoji(body), "{body:?}");
        }
        for body in [
            "\u{2764}",
            "1\u{fe0f}",
            "a\u{fe0f}",
            "\u{1f389}\u{200d}",
            "\u{200d}\u{1f389}",
            "\u{1f469}\u{200d} \u{1f467}",
            "\u{1f469}\u{200d}1\u{fe0f}\u{20e3}",
            "\u{1f1e8}\u{fe0f}",
            &"\u{1f389}".repeat(31),
        ] {
            assert!(!only_emoji(body), "{body:?}");
        }
    }

    /// A message has 3,072 bytes at most, and it is read in every frame. These are a hundred times
    /// as long, and what takes a time that grows with the square of that would never end here.
    #[test]
    fn no_message_takes_long_to_read() {
        const LONG: usize = 300_000;
        let begun = std::time::Instant::now();
        for (start, again) in [
            ("", "http://a "),
            ("", "http://"),
            ("http://a/", ")"),
            ("http://a/", "("),
            ("http://a/", ".)]}"),
            ("", "`"),
            ("", "`a` "),
            ("", "` "),
            ("", "` `` ``` ```` "),
            ("", "```` "),
            ("", "`a\n"),
            ("", "```a\n"),
            ("", "```\n"),
            ("```\n", "```a "),
            ("", "@clr-ABCD-EFGH "),
            ("", "@clr-ZZZZ-ZZZZ "),
            ("", "@"),
            ("", "h"),
        ] {
            let body = start.to_owned() + &again.repeat(LONG / again.len());
            let parts = read(&body);
            assert!(!parts.is_empty());
            assert!(!only_emoji(&body));
        }
        let took = begun.elapsed();
        assert!(took.as_secs() < 60, "{took:?}");
    }
}
