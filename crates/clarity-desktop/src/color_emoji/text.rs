//! Which parts of a text are emoji, and how pictures take the place of their glyphs. Where the
//! pictures come from is not known here.

use std::{ops::Range, sync::Arc};

use egui::{
    Align, Color32, FontId, FontSelection, Galley, Pos2, Rect, RichText, Style, Vec2, WidgetText,
    epaint::TextShape,
    pos2,
    text::{LayoutJob, TextFormat},
    vec2,
};
use unicode_segmentation::UnicodeSegmentation as _;

use crate::theme;

/// How wide the bundled font makes an emoji, in ems.
pub(super) const WIDTH: f32 = 1.27;

const TEXT_STYLE: char = '\u{FE0E}';
const EMOJI_STYLE: char = '\u{FE0F}';
const JOINER: char = '\u{200D}';
const KEYCAP: char = '\u{20E3}';

/// The chars that are emoji without a sign that says so: `Emoji_Presentation` in `emoji-data.txt` of
/// Unicode 17.0, the first and the last of each range.
#[rustfmt::skip]
const EMOJI: [(u32, u32); 81] = [
    (0x231A, 0x231B), (0x23E9, 0x23EC), (0x23F0, 0x23F0), (0x23F3, 0x23F3), (0x25FD, 0x25FE),
    (0x2614, 0x2615), (0x2648, 0x2653), (0x267F, 0x267F), (0x2693, 0x2693), (0x26A1, 0x26A1),
    (0x26AA, 0x26AB), (0x26BD, 0x26BE), (0x26C4, 0x26C5), (0x26CE, 0x26CE), (0x26D4, 0x26D4),
    (0x26EA, 0x26EA), (0x26F2, 0x26F3), (0x26F5, 0x26F5), (0x26FA, 0x26FA), (0x26FD, 0x26FD),
    (0x2705, 0x2705), (0x270A, 0x270B), (0x2728, 0x2728), (0x274C, 0x274C), (0x274E, 0x274E),
    (0x2753, 0x2755), (0x2757, 0x2757), (0x2795, 0x2797), (0x27B0, 0x27B0), (0x27BF, 0x27BF),
    (0x2B1B, 0x2B1C), (0x2B50, 0x2B50), (0x2B55, 0x2B55), (0x1F004, 0x1F004), (0x1F0CF, 0x1F0CF),
    (0x1F18E, 0x1F18E), (0x1F191, 0x1F19A), (0x1F1E6, 0x1F1FF), (0x1F201, 0x1F201),
    (0x1F21A, 0x1F21A), (0x1F22F, 0x1F22F), (0x1F232, 0x1F236), (0x1F238, 0x1F23A),
    (0x1F250, 0x1F251), (0x1F300, 0x1F320), (0x1F32D, 0x1F335), (0x1F337, 0x1F37C),
    (0x1F37E, 0x1F393), (0x1F3A0, 0x1F3CA), (0x1F3CF, 0x1F3D3), (0x1F3E0, 0x1F3F0),
    (0x1F3F4, 0x1F3F4), (0x1F3F8, 0x1F43E), (0x1F440, 0x1F440), (0x1F442, 0x1F4FC),
    (0x1F4FF, 0x1F53D), (0x1F54B, 0x1F54E), (0x1F550, 0x1F567), (0x1F57A, 0x1F57A),
    (0x1F595, 0x1F596), (0x1F5A4, 0x1F5A4), (0x1F5FB, 0x1F64F), (0x1F680, 0x1F6C5),
    (0x1F6CC, 0x1F6CC), (0x1F6D0, 0x1F6D2), (0x1F6D5, 0x1F6D8), (0x1F6DC, 0x1F6DF),
    (0x1F6EB, 0x1F6EC), (0x1F6F4, 0x1F6FC), (0x1F7E0, 0x1F7EB), (0x1F7F0, 0x1F7F0),
    (0x1F90C, 0x1F93A), (0x1F93C, 0x1F945), (0x1F947, 0x1F9FF), (0x1FA70, 0x1FA7C),
    (0x1FA80, 0x1FA8A), (0x1FA8E, 0x1FAC6), (0x1FAC8, 0x1FAC8), (0x1FACD, 0x1FADC),
    (0x1FADF, 0x1FAEA), (0x1FAEF, 0x1FAF8),
];

/// Whether what a reader takes for one sign is an emoji. What follows its first char can ask for one,
/// or for plain text.
pub(super) fn is_emoji(sign: &str) -> bool {
    let mut chars = sign.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    match chars.next() {
        Some(TEXT_STYLE) => false,
        // They can also be left over behind a letter or a space.
        Some(EMOJI_STYLE | JOINER | KEYCAP | '\u{1F3FB}'..='\u{1F3FF}') => {
            first >= '‼' || "#*0123456789©®".contains(first)
        }
        _ => {
            let first = u32::from(first);
            let range = EMOJI.partition_point(|(_, last)| *last < first);
            EMOJI.get(range).is_some_and(|(start, _)| *start <= first)
        }
    }
}

/// False for most text, and at once. Every emoji has a char like these.
pub(super) fn may_have_emoji(text: &str) -> bool {
    let hint = |char| char >= '\u{231A}' || char == KEYCAP;
    !text.is_ascii() && text.chars().any(hint)
}

/// The emoji that begin with a char of the fonts for words, 1️⃣ and ™️ for example. egui takes a sign
/// from the first font that has this char, and there they are too narrow for a picture.
fn like_text(text: &str) -> impl Iterator<Item = Range<usize>> {
    let marks = text.match_indices([EMOJI_STYLE, KEYCAP]);
    marks.filter_map(|(at, mark)| {
        let before = &text[..at];
        let (before, first) = match mark.starts_with(KEYCAP) {
            true => (
                before.strip_suffix(EMOJI_STYLE).unwrap_or(before),
                "#*0123456789",
            ),
            false => (before, "©®™↔↕↖↗↘↙"),
        };
        let first = before
            .chars()
            .next_back()
            .filter(|char| first.contains(*char))?;
        Some(before.len() - first.len_utf8()..at + mark.len())
    })
}

/// Like [`LayoutJob::append`], but also an emoji such as 1️⃣ or ™️ comes from the emoji font, where it
/// has as much room as the others.
pub fn append(job: &mut LayoutJob, text: &str, leading_space: f32, format: TextFormat) {
    let mut found = like_text(text).peekable();
    if found.peek().is_none() {
        return job.append(text, leading_space, format);
    }
    let mut space = leading_space;
    let mut add = |part: &str, format: &TextFormat| {
        if !part.is_empty() {
            job.append(part, std::mem::take(&mut space), format.clone());
        }
    };
    let mut wide = format.clone();
    wide.font_id.family = theme::emoji();
    let mut rest = 0;
    for emoji in found {
        add(&text[rest..emoji.start], &format);
        add(&text[emoji.clone()], &wide);
        rest = emoji.end;
    }
    add(&text[rest..], &format);
}

/// Like [`LayoutJob::simple`], with that room for every emoji.
pub fn simple(text: &str, font: FontId, color: Color32, width: f32) -> LayoutJob {
    let mut job = LayoutJob::default();
    job.wrap.max_width = width;
    append(&mut job, text, 0.0, TextFormat::simple(font, color));
    job
}

/// The words of a label, with that room for every emoji. They need a font and a color of their own.
pub fn label(words: RichText) -> WidgetText {
    if like_text(words.text()).next().is_none() {
        return words.into();
    }
    let (mut whole, mut job) = (LayoutJob::default(), LayoutJob::default());
    let style = Style::default();
    words.append_to(&mut whole, &style, FontSelection::Default, Align::BOTTOM);
    append(&mut job, &whole.text, 0.0, whole.sections.remove(0).format);
    job.into()
}

/// An emoji in a text that is laid out.
#[derive(Debug, PartialEq)]
pub(super) struct Emoji<'a> {
    pub text: &'a str,
    /// Those that can be seen. It has more than one if the bundled font does not know it as a whole.
    glyphs: Vec<Spot>,
}

/// A glyph, by its line and its place there.
type Spot = (usize, usize);

/// The emoji of a text, in its order. Those behind the "…" of a text that is cut are not among them.
pub(super) fn emoji_of(galley: &Galley) -> Vec<Emoji<'_>> {
    // Every char has a glyph, also the later ones of an emoji. Only the end of a line has none.
    let glyphs = galley.rows.iter().enumerate().flat_map(|(row, line)| {
        let glyphs = line.glyphs.iter().map(|glyph| glyph.chr).enumerate();
        let end = line.ends_with_newline.then_some((usize::MAX, '\n'));
        glyphs.chain(end).map(move |(at, char)| ((row, at), char))
    });
    let glyphs: Vec<(Spot, char)> = glyphs.collect();
    let visible = |&(row, at): &Spot| !galley.rows[row].glyphs[at].uv_rect.is_nothing();
    let mut found = vec![];
    let mut at = 0;
    // The glyphs of a word from right to left have another order, also those of the emoji in it. So a
    // word counts only if its glyphs are in step with its chars, and the next space is a new start.
    let (mut word, mut in_step) = (0, true);
    for sign in galley.text().graphemes(true) {
        let own = |(_, char): &&(Spot, char)| sign.contains(*char);
        if sign.trim().is_empty() {
            at += glyphs[at..].iter().take_while(|glyph| !own(glyph)).count();
            (word, in_step) = (found.len(), true);
        }
        if !in_step {
            continue;
        }
        let chars = sign.chars().count();
        let shown = glyphs[at..].iter().take(chars).take_while(own).count();
        let spots = &glyphs[at..at + shown];
        at += shown;
        let cut = galley.elided && at + 1 >= glyphs.len();
        if shown < chars && !cut {
            in_step = false;
            found.truncate(word);
            continue;
        }
        // One that is being deleted ends in a joiner for a while.
        let text = sign.trim_end_matches(JOINER);
        if !is_emoji(text) {
            continue;
        }
        let spots = spots.iter().map(|(spot, _)| *spot);
        let glyphs: Vec<_> = spots.filter(visible).collect();
        if !glyphs.is_empty() {
            found.push(Emoji { text, glyphs });
        } else if shown == chars {
            // That joiner took this one into the glyphs of the one before.
            found.pop();
        }
    }
    found
}

impl Emoji<'_> {
    /// Where its picture belongs, from the corner of the text, and the side of that in pixels. None
    /// for one that the font of the text drew. A picture as narrow as that is too small to read.
    pub fn place(&self, galley: &Galley) -> Option<(Rect, usize)> {
        let (row, at) = self.glyphs[0];
        let line = &galley.rows[row];
        let glyph = &line.glyphs[at];
        let width = glyph.advance_width;
        // The room of all its glyphs stays, but a line can end between them.
        let last = self.glyphs.iter().rfind(|spot| spot.0 == row);
        let last = last.map_or(glyph, |spot| &line.glyphs[spot.1]);
        let start = vec2((glyph.pos.x + last.max_x() - width) / 2.0, glyph.pos.y);
        let wide = width >= glyph.font_face_height;
        wide.then(|| square(line.pos + start, width, galley.pixels_per_point))
    }

    /// The color of its glyph.
    pub fn color(&self, galley: &Galley) -> Color32 {
        let (row, at) = self.glyphs[0];
        let line = &galley.rows[row];
        line.visuals.mesh.vertices[line.glyphs[at].first_vertex as usize].color
    }

    /// Leaves nothing of its glyphs but their room.
    pub fn hide(&self, galley: &mut Arc<Galley>) {
        let rows = &mut Arc::make_mut(galley).rows;
        for &(row, at) in &self.glyphs {
            let line = Arc::make_mut(&mut rows[row].row);
            let first = line.glyphs[at].first_vertex as usize;
            let corners = &mut line.visuals.mesh.vertices[first..][..4];
            let corner = corners[0].pos;
            corners.iter_mut().for_each(|vertex| vertex.pos = corner);
        }
    }
}

/// How many pixels of a picture are above the line that its text stands on.
pub(super) fn above(side: usize) -> usize {
    // The middle of the emoji in the bundled font, and in those of the systems, is this far up.
    ((0.5 + 0.345 / WIDTH) * side as f32).round() as usize
}

/// The place of a picture whose glyph starts here on the line. It covers whole pixels, so that it
/// stays sharp.
fn square(start: Pos2, width: f32, scale: f32) -> (Rect, usize) {
    let side = (width * scale).round() as usize;
    let left = (start.x * scale).round();
    let top = (start.y * scale).round() - above(side) as f32;
    let pixels = Rect::from_min_size(pos2(left, top), Vec2::splat(side as f32));
    (pixels / scale, side)
}

/// White, as strong as the tessellator would paint a glyph of this color. An emoji has its own
/// colors, but it fades like the words around it.
pub(super) fn tint(text: &TextShape, glyph: Color32) -> Color32 {
    let color = match text.override_text_color {
        Some(color) => color,
        None if glyph == Color32::PLACEHOLDER => text.fallback_color,
        None => glyph,
    };
    Color32::from_white_alpha(color.a()).gamma_multiply(text.opacity_factor.clamp(0.0, 1.0))
}

#[cfg(test)]
mod tests {
    use egui::{
        Context, FontFamily, Pos2,
        text::{CCursor, LayoutSection, TextWrapping},
    };

    use super::{super::tests::visible, *};

    fn context() -> Context {
        let ctx = Context::default();
        theme::install_fonts(&ctx);
        let mut output = ctx.run_ui(Default::default(), |_| {});
        output.textures_delta.clear();
        ctx
    }

    /// Lays text out as the app does, in the size of a message.
    fn lay_out(ctx: &Context, text: &str, wrap: TextWrapping) -> Arc<Galley> {
        let font = FontId::proportional(14.5);
        let mut job = simple(text, font, Color32::WHITE, 0.0);
        job.wrap = wrap;
        ctx.fonts_mut(|fonts| fonts.layout_job(job))
    }

    fn line(text: &str) -> Arc<Galley> {
        lay_out(&context(), text, TextWrapping::default())
    }

    fn texts<'a>(emoji: &[Emoji<'a>]) -> Vec<&'a str> {
        emoji.iter().map(|emoji| emoji.text).collect()
    }

    #[test]
    fn signs_that_are_emoji() {
        let emoji = "😀 ⌚ 🫯 ❤️ ♥️ ©️ ™️ ↔️ 1️⃣ #️⃣ 1\u{20E3} 👍🏽 ☝🏽 👩‍🚀 ❤️‍🔥 👨‍👩‍👧‍👦 🏳️‍🌈 🇩🇪 🏴󠁧󠁢󠁥󠁮󠁧󠁿";
        for sign in emoji.split(' ') {
            assert!(is_emoji(sign), "{sign}");
            assert!(may_have_emoji(sign), "{sign}");
        }
        let plain =
            "1 # * © ™ ♥ ❤ ☺ ✈ ↔ a é e\u{301} ß … 漢 क्षि ⌚\u{FE0E} ❤\u{FE0E} \u{FE0F} \u{200D}";
        let rests = [
            "a\u{FE0F}",
            "é🏽",
            " \u{FE0F}",
            " 🏽",
            ".\u{200D}",
            "a\u{20E3}",
        ];
        for sign in plain.split(' ').chain(rests).chain([" ", "\r\n", ""]) {
            assert!(!is_emoji(sign), "{sign:?}");
        }
    }

    #[test]
    fn the_table_is_in_order_and_whole() {
        assert!(EMOJI.iter().all(|(first, last)| first <= last));
        assert!(EMOJI.windows(2).all(|pair| pair[0].1 + 1 < pair[1].0));
        let chars: u32 = EMOJI.iter().map(|(first, last)| last - first + 1).sum();
        assert_eq!(chars, 1219, "so many have the property in Unicode 17.0");
    }

    /// egui's own cursor tells where the glyph of a char is.
    #[test]
    fn each_emoji_is_found_at_its_glyph() {
        for (text, all) in [
            ("no emoji", vec![]),
            ("😀", vec!["😀"]),
            ("a 😀 b ❤️", vec!["😀", "❤️"]),
            ("👩‍🚀👩‍🚀👨‍👩‍👧‍👦👍🏽", vec!["👩‍🚀", "👩‍🚀", "👨‍👩‍👧‍👦", "👍🏽"]),
            ("♥ ♥️ ⌚\u{FE0E} ⌚", vec!["♥️", "⌚"]),
            ("1 1️⃣ 1", vec!["1️⃣"]),
            ("🇩🇪🇳🇱", vec!["🇩🇪", "🇳🇱"]),
            ("one\ntwo 😀\r\n\n\tthree 😀\n", vec!["😀", "😀"]),
            ("e\u{301}\u{302} 😀 क्षि 😀 ฟื้ 😀", vec!["😀", "😀", "😀"]),
            // The bundled font has several glyphs for the first one.
            ("🧑🏻‍🐰‍🧑🏼 😀", vec!["🧑🏻‍🐰‍🧑🏼", "😀"]),
            // Someone deletes an astronaut.
            ("👩\u{200D} 👩🏽\u{200D}", vec!["👩", "👩🏽"]),
            ("❤\u{200D} a\u{200D} \u{200D}", vec![]),
        ] {
            let galley = line(text);
            let emoji = emoji_of(&galley);
            assert_eq!(texts(&emoji), all, "{text:?}");
            for emoji in emoji {
                let at = emoji.text.as_ptr().addr() - galley.text().as_ptr().addr();
                let cursor = CCursor::new(text[..at].chars().count());
                let (row, glyph) = emoji.glyphs[0];
                let row = &galley.rows[row];
                let glyph = &row.glyphs[glyph];
                let start = galley.pos_from_cursor(cursor);
                assert_eq!(start.left(), row.pos.x + glyph.pos.x, "{text:?}");
                assert!(start.y_range().contains(row.pos.y + glyph.pos.y));
                assert!(emoji.place(&galley).is_some(), "{text:?}");
            }
        }
    }

    /// egui makes more glyphs than chars of words from right to left.
    #[test]
    fn an_emoji_behind_words_from_right_to_left_is_found() {
        for text in ["שלום 🎉 x", "x مرحبا بالعالم 🎉"] {
            let galley = line(text);
            let emoji = emoji_of(&galley);
            assert_eq!(texts(&emoji), ["🎉"]);
            let (row, glyph) = emoji[0].glyphs[0];
            assert_eq!(galley.rows[row].glyphs[glyph].chr, '🎉', "{text}");
        }
    }

    /// No font here has them, so they are boxes that egui takes from the same font as the emoji.
    #[test]
    fn letters_from_right_to_left_stay_beside_an_emoji() {
        for (text, found) in [
            ("שלום👩‍🚀 🎉", 1),
            ("👩‍🚀👩‍🎨ש 🎉", 1),
            ("🎉 👩ש👩‍🎨 🎉", 2),
            ("אב❤️❤️❤️❤️ x❤️❤️", 2),
            ("שלום", 0),
        ] {
            let whole = line(text);
            let mut galley = Arc::clone(&whole);
            let emoji = emoji_of(&whole);
            emoji.iter().for_each(|emoji| emoji.hide(&mut galley));
            assert_eq!(emoji.len(), found, "{text:?}");
            assert_eq!(visible(&galley), visible(&whole) - found, "{text:?}");
        }
    }

    /// To the font a joiner joins whatever is beside it, also where there are two emoji to a reader.
    /// Then the first one can have the glyphs of both.
    #[test]
    fn an_emoji_never_takes_the_place_of_the_next_one() {
        for (text, found) in [
            ("👩\u{200D}\u{200D}👩", vec!["👩", "👩"]),
            ("👩🏽\u{200D}\u{200D}👩🏽", vec![]),
            ("👩🏽\u{200D}\u{200D}😀", vec![]),
            ("🇩🇪\u{200D}😀", vec![]),
            ("😀👩🏽\u{200D}\u{200D}👩🏽🥾 😀", vec!["😀", "🥾", "😀"]),
        ] {
            assert_eq!(texts(&emoji_of(&line(text))), found, "{text:?}");
        }
    }

    #[test]
    fn nothing_but_the_words_is_left_on_any_line() {
        // The bundled font has two glyphs for the third one, and three for the next ones.
        let text = "Cakes 🥞 with 👩‍🚀👯🏻🧑🏻‍🐰‍🧑🏼👯🏻‍♀️1️⃣ and ❤️";
        let ctx = context();
        for width in 15..200 {
            let wrap = TextWrapping::wrap_at_width(width as f32);
            let mut galley = lay_out(&ctx, text, wrap);
            let whole = Arc::clone(&galley);
            let emoji = emoji_of(&whole);
            assert_eq!(emoji.len(), 7, "{width}");
            emoji.iter().for_each(|emoji| emoji.hide(&mut galley));
            assert_eq!(visible(&galley), "Cakeswithand".len(), "{width}");
        }
    }

    #[test]
    fn the_dots_of_a_text_that_is_cut_stay() {
        let ctx = context();
        for width in 32..120 {
            let wrap = TextWrapping::truncate_at_width(width as f32);
            let mut galley = lay_out(&ctx, "👩‍🚀👩‍🚀👩‍🚀👩‍🚀👩‍🚀👩‍🚀 and more", wrap);
            let whole = Arc::clone(&galley);
            assert!(visible(&whole) > 1, "{width}");
            for emoji in emoji_of(&whole) {
                emoji.hide(&mut galley);
            }
            assert_eq!(visible(&galley), 1, "{width}");
        }
    }

    /// Whatever sign it begins with, and whatever font and line the text has.
    #[test]
    fn an_emoji_stands_where_egui_puts_one_among_letters() {
        let ctx = context();
        for (family, size, line_height) in [
            (FontFamily::Proportional, 14.5, Some(21.0)),
            (FontFamily::Proportional, 32.0, Some(40.0)),
            (theme::medium(), 13.0, None),
            (theme::bold(), 20.0, None),
        ] {
            let mut format = TextFormat::simple(FontId::new(size, family), Color32::WHITE);
            format.line_height = line_height;
            let lay_out = |job: LayoutJob| ctx.fonts_mut(|fonts| fonts.layout_job(job));
            let mut job = LayoutJob::default();
            job.append("x😀", 0.0, format.clone());
            let usual = lay_out(job);
            for emoji in ["😀", "❤️", "1️⃣", "™️", "❌"] {
                for text in [format!("x{emoji}"), emoji.to_owned()] {
                    let mut job = LayoutJob::default();
                    append(&mut job, &text, 0.0, format.clone());
                    let galley = lay_out(job);
                    let (row, at) = emoji_of(&galley)[0].glyphs[0];
                    let glyph = galley.rows[row].glyphs[at];
                    assert_eq!(glyph.pos.y, usual.rows[0].glyphs[1].pos.y, "{text} {size}");
                    assert_eq!(galley.size().y, usual.size().y, "{text} {size}");
                }
            }
        }
    }

    #[test]
    fn an_emoji_that_begins_like_text_gets_as_much_room_as_the_others() {
        let ctx = context();
        let width = |text: &str| lay_out(&ctx, text, TextWrapping::default()).size().x;
        for emoji in "0️⃣ 1️⃣ 9️⃣ *️⃣ #️⃣ ©️ ®️ ™️ ↔️ ↕️ ↖️ ↗️ ↘️ ↙️ ‼️ ℹ️ ⌚ ❤️".split(' ')
        {
            assert_eq!(width(emoji), width("😀"), "{emoji}");
            // The words around it keep their font.
            let words = width("1st ") + width("😀") + width(" (1) ©");
            assert!((width(&format!("1st {emoji} (1) ©")) - words).abs() < 1.0);
        }
    }

    /// Whatever is left over behind it, and in every font that words have.
    #[test]
    fn a_sign_that_is_no_emoji_is_laid_out_as_before() {
        let ctx = context();
        for family in [FontFamily::Proportional, theme::medium(), theme::bold()] {
            let chars = ctx.fonts_mut(|fonts| fonts.fonts.font(&family).characters().clone());
            let format = TextFormat::simple(FontId::new(14.5, family), Color32::WHITE);
            for (first, fonts) in chars {
                // These would come from the font of the text.
                let both = fonts[0] != "emoji" && fonts.iter().any(|font| font == "emoji");
                let both = both && !first.is_whitespace() && !first.is_control();
                for rest in [
                    "",
                    "\u{FE0F}",
                    "\u{20E3}",
                    "\u{FE0F}\u{20E3}",
                    "\u{200D}",
                    "🏽",
                ] {
                    let asks = match first {
                        '#' | '*' | '0'..='9' => rest.ends_with(KEYCAP),
                        _ => rest.starts_with(EMOJI_STYLE),
                    };
                    let text = format!("{first}{rest}");
                    let (mut usual, mut own) = (LayoutJob::default(), LayoutJob::default());
                    usual.append(&text, 0.0, format.clone());
                    append(&mut own, &text, 0.0, format.clone());
                    if both && asks {
                        let galley = ctx.fonts_mut(|fonts| fonts.layout_job(own));
                        let width = galley.rows[0].glyphs[0].advance_width;
                        assert!((width - WIDTH * 14.5).abs() < 0.1, "{text:?}");
                    } else {
                        assert_eq!(own, usual, "{text:?}");
                    }
                }
            }
        }
    }

    #[test]
    fn a_text_is_appended_in_as_few_parts_as_it_needs() {
        for (text, parts) in [
            ("", vec![""]),
            ("1st (1) © ™ …", vec!["1st (1) © ™ …"]),
            ("😀a❤️b👩‍🚀c♥d", vec!["😀a❤️b👩‍🚀c♥d"]),
            ("1️⃣™️❤️😀", vec!["1️⃣™️", "❤️😀"]),
            ("1️⃣ and 2️⃣", vec!["1️⃣", " and ", "2️⃣"]),
            ("and 1️⃣ \u{FE0F}", vec!["and ", "1️⃣", " \u{FE0F}"]),
        ] {
            let mut job = LayoutJob::default();
            append(&mut job, text, 9.0, TextFormat::default());
            let range = |part: &LayoutSection| part.byte_range.start.0..part.byte_range.end.0;
            let added = job.sections.iter().map(|part| &job.text[range(part)]);
            let added: Vec<_> = added.collect();
            assert_eq!(added, parts, "{text:?}");
            // The space before a text counts once, whatever that begins with.
            let spaces: Vec<_> = job.sections.iter().map(|part| part.leading_space).collect();
            assert_eq!(spaces[0], 9.0, "{text:?}");
            assert!(spaces[1..].iter().all(|space| *space == 0.0), "{text:?}");
        }
    }

    #[test]
    fn a_label_keeps_its_font_and_its_color() {
        let bold = FontId::new(15.0, theme::bold());
        let words = |text| RichText::new(text).font(bold.clone()).color(Color32::RED);
        assert!(matches!(label(words("Weekend")), WidgetText::RichText(_)));
        let WidgetText::LayoutJob(job) = label(words("1️⃣ Weekend")) else {
            panic!("no room for the emoji");
        };
        assert_eq!(job.text, "1️⃣ Weekend");
        let formats = job.sections.iter().map(|part| part.format.clone());
        let fonts = [FontId::new(15.0, theme::emoji()), bold];
        let wanted = fonts.map(|font| TextFormat::simple(font, Color32::RED));
        assert!(formats.eq(wanted), "{job:?}");
    }

    /// Also when the line ends between them.
    #[test]
    fn a_picture_is_in_the_middle_of_all_the_room_it_has() {
        let ctx = context();
        let room = WIDTH * 14.5;
        for (width, glyphs) in [(f32::INFINITY, 3.0), (2.5 * room, 2.0), (1.5 * room, 1.0)] {
            let galley = lay_out(&ctx, "🧑🏻‍🐰‍🧑🏼", TextWrapping::wrap_at_width(width));
            let (square, _) = emoji_of(&galley)[0].place(&galley).expect("a place");
            assert!(
                (square.center().x - glyphs * room / 2.0).abs() < 1.0,
                "{square}"
            );
            assert!((square.width() - room).abs() < 1.0, "{square}");
        }
    }

    #[test]
    fn a_picture_covers_whole_pixels_and_stands_on_the_line() {
        for scale in [1.0, 1.25, 1.5, 2.0] {
            for start in [pos2(0.0, 11.0), pos2(3.3, 14.7), pos2(47.77, 30.49)] {
                let (square, side) = square(start, 18.4, scale);
                let pixels = square * scale;
                for edge in [pixels.min.x, pixels.min.y, pixels.max.x, pixels.max.y] {
                    assert!((edge - edge.round()).abs() < 0.001, "{edge} at {scale}");
                }
                assert_eq!(pixels.size().round(), Vec2::splat(side as f32));
                assert!((side as f32 - 18.4 * scale).abs() <= 0.5);
                assert!((square.min.x - start.x).abs() <= 0.5 / scale + 0.001);
                let line = square.min.y + above(side) as f32 / scale;
                assert!((line - start.y).abs() <= 0.5 / scale + 0.001);
            }
        }
    }

    #[test]
    fn a_picture_fades_with_its_text() {
        let text = |color| TextShape::new(Pos2::ZERO, line("😀"), color);
        let white = Color32::from_white_alpha;
        assert_eq!(tint(&text(Color32::RED), Color32::BLUE), Color32::WHITE);
        assert_eq!(tint(&text(Color32::RED), white(100)), white(100));
        // What the text has no color for gets that of the shape.
        assert_eq!(tint(&text(white(50)), Color32::PLACEHOLDER), white(50));
        let own = text(Color32::RED).with_override_text_color(white(70));
        assert_eq!(tint(&own, Color32::BLUE), white(70));
        let half = text(Color32::RED).with_opacity_factor(0.5);
        assert_eq!(
            tint(&half, Color32::BLUE),
            Color32::WHITE.gamma_multiply(0.5)
        );
        assert_eq!(
            tint(&text(Color32::RED).with_opacity_factor(0.0), Color32::BLUE),
            white(0)
        );
    }
}
