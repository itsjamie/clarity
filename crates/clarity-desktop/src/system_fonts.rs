//! Letters that the app has no font for.
//!
//! The fonts that come with the app have Latin, Greek and Cyrillic letters. People have names in
//! other scripts too, and write ¯\_(ツ)_/¯. A browser takes the fonts for these from the system, and
//! so does this. They are large, so each one is read when the first of its letters is on screen.
//! Until then an empty box stands there, and it stays when the system has no such font.

use std::sync::Arc;

use egui::{
    Context, FontData, FontDefinitions, FontFamily, FullOutput, Plugin, Shape, ViewportId,
    epaint::text::{Fonts, FontsImpl, TextOptions},
};
use tokio::sync::oneshot::{self, error::TryRecvError};

/// Letters that every font for them has together.
struct Script {
    name: &'static str,
    /// The first and the last letter of each part.
    letters: &'static [(char, char)],
    /// The files in which Windows has them. It has one of these.
    #[cfg_attr(not(windows), allow(dead_code))]
    files: &'static [&'static str],
}

const fn script(
    name: &'static str,
    letters: &'static [(char, char)],
    files: &'static [&'static str],
) -> Script {
    Script {
        name,
        letters,
        files,
    }
}

const JAPANESE: &[(char, char)] = &[('\u{3041}', '\u{30ff}'), ('\u{31f0}', '\u{31ff}')];
const CHINESE: &[(char, char)] = &[
    ('\u{2e80}', '\u{312f}'),
    ('\u{3190}', '\u{9fff}'),
    ('\u{f900}', '\u{faff}'),
    ('\u{fe30}', '\u{fe4f}'),
    ('\u{ff00}', '\u{ffef}'),
];
const KOREAN: &[(char, char)] = &[
    ('\u{1100}', '\u{11ff}'),
    ('\u{3131}', '\u{318e}'),
    ('\u{ac00}', '\u{d7ff}'),
];
const ARABIC: &[(char, char)] = &[
    ('\u{600}', '\u{6ff}'),
    ('\u{750}', '\u{77f}'),
    ('\u{8a0}', '\u{8ff}'),
    ('\u{fb50}', '\u{fdff}'),
    ('\u{fe70}', '\u{fefc}'),
];
const INDIA: &[&str] = &["Nirmala.ttc", "Nirmala.ttf"];

/// The first font that has a letter draws it. Japanese also uses Chinese signs, and draws some of
/// them in another way, so it comes first. Windows has several of these in one file. It is read
/// for one of them, and then the others are there. On Linux most have a file of their own.
static SCRIPTS: [Script; 23] = [
    script("Japanese", JAPANESE, &["YuGothM.ttc"]),
    script("Chinese", CHINESE, &["msyh.ttc"]),
    script("Korean", KOREAN, &["malgun.ttf"]),
    script(
        "Hebrew",
        &[('\u{590}', '\u{5ff}'), ('\u{fb1d}', '\u{fb4f}')],
        &["segoeui.ttf"],
    ),
    script("Arabic", ARABIC, &["segoeui.ttf"]),
    script("Devanagari", &[('\u{900}', '\u{97f}')], INDIA),
    script("Bengali", &[('\u{980}', '\u{9ff}')], INDIA),
    script("Gurmukhi", &[('\u{a00}', '\u{a7f}')], INDIA),
    script("Gujarati", &[('\u{a80}', '\u{aff}')], INDIA),
    script("Odia", &[('\u{b00}', '\u{b7f}')], INDIA),
    script("Tamil", &[('\u{b80}', '\u{bff}')], INDIA),
    script("Telugu", &[('\u{c00}', '\u{c7f}')], INDIA),
    script("Kannada", &[('\u{c80}', '\u{cff}')], INDIA),
    script("Malayalam", &[('\u{d00}', '\u{d7f}')], INDIA),
    script("Sinhala", &[('\u{d80}', '\u{dff}')], INDIA),
    script("Thai", &[('\u{e00}', '\u{e7f}')], &["LeelawUI.ttf"]),
    script("Lao", &[('\u{e80}', '\u{eff}')], &["LeelawUI.ttf"]),
    script("Khmer", &[('\u{1780}', '\u{17ff}')], &["LeelawUI.ttf"]),
    script("Burmese", &[('\u{1000}', '\u{109f}')], &["mmrtext.ttf"]),
    script("Ethiopic", &[('\u{1200}', '\u{139f}')], &["ebrima.ttf"]),
    script(
        "Phonetic",
        &[('\u{250}', '\u{2af}'), ('\u{1d00}', '\u{1dbf}')],
        &["segoeui.ttf"],
    ),
    script("Signs", &[('\u{2190}', '\u{2bff}')], &["seguisym.ttf"]),
    script(
        "Mathematics",
        &[('\u{1d400}', '\u{1d7ff}')],
        &["seguisym.ttf"],
    ),
];

impl Script {
    fn has(&self, letter: char) -> bool {
        let mut parts = self.letters.iter();
        parts.any(|(first, last)| (*first..=*last).contains(&letter))
    }
}

/// Watches all windows of this context.
pub fn install(ctx: &Context) {
    ctx.add_plugin(SystemFonts::new(system_font));
}

/// Reads the font of the system for this script, of which this letter is on screen.
type Find = fn(&Script, char) -> Option<FontData>;

/// Looks at every text that is painted, for a letter that no font has.
///
/// It looks for the font of one script at a time, on a thread, so no frame waits for it. What else
/// is missing waits until that font is in use, because it may have it: a Japanese one has Chinese
/// signs. It looks for each script once, and the answer is final.
struct SystemFonts {
    find: Find,
    /// Which of [`SCRIPTS`] it has looked for.
    asked: [bool; SCRIPTS.len()],
    /// Here the thread says what it has found.
    reading: Option<oneshot::Receiver<Option<Font>>>,
}

struct Font {
    name: &'static str,
    data: FontData,
}

impl SystemFonts {
    fn new(find: Find) -> Self {
        Self {
            find,
            asked: Default::default(),
            reading: None,
        }
    }

    fn read(&mut self, ctx: &Context, script: usize, letter: char) {
        self.asked[script] = true;
        let (answer, reading) = oneshot::channel();
        self.reading = Some(reading);
        let (ctx, find, script) = (ctx.clone(), self.find, &SCRIPTS[script]);
        let line = ctx.fonts_mut(|fonts| line(fonts.fonts));
        // Without the thread the boxes stay.
        let _ = std::thread::Builder::new()
            .name("fonts".into())
            .spawn(move || {
                let font = find(script, letter).and_then(|font| fitted(font, letter, line));
                let name = script.name;
                let _ = answer.send(font.map(|data| Font { name, data }));
                ctx.request_repaint_of(ViewportId::ROOT);
            });
    }
}

impl Plugin for SystemFonts {
    fn debug_name(&self) -> &'static str {
        "system fonts"
    }

    fn output_hook(&mut self, ctx: &Context, output: &mut FullOutput) {
        if let Some(reading) = &mut self.reading {
            let answer = reading.try_recv();
            if matches!(answer, Err(TryRecvError::Empty)) {
                return;
            }
            self.reading = None;
            if let Ok(Some(font)) = answer {
                add(ctx, font);
                // The next frame has it, and shows what is still missing.
                return ctx.request_repaint();
            }
        }
        let mut wanted: Option<(usize, char)> = None;
        for painted in &output.shapes {
            for_each_text(&painted.shape, &mut |text| {
                for letter in text.chars().filter(|letter| *letter > '\u{24f}') {
                    if let Some(script) = SCRIPTS.iter().position(|script| script.has(letter))
                        && !self.asked[script]
                        && wanted.is_none_or(|(first, _)| script < first)
                        && !has_letter(ctx, letter)
                    {
                        wanted = Some((script, letter));
                    }
                }
            });
        }
        if let Some((script, letter)) = wanted {
            self.read(ctx, script, letter);
        }
    }
}

fn for_each_text(shape: &Shape, see: &mut impl FnMut(&str)) {
    match shape {
        Shape::Vec(shapes) => shapes.iter().for_each(|shape| for_each_text(shape, see)),
        Shape::Text(text) if !text.galley.text().is_ascii() => see(text.galley.text()),
        _ => {}
    }
}

fn has_letter(ctx: &Context, letter: char) -> bool {
    ctx.fonts_mut(|fonts| {
        let mut text = fonts.fonts.font(&FontFamily::Proportional);
        text.characters().contains_key(&letter)
    })
}

/// Every text falls back to this font from the next frame on.
fn add(ctx: &Context, font: Font) {
    let mut fonts = ctx.fonts(|fonts| fonts.definitions().clone());
    fonts.font_data.insert(font.name.into(), font.data.into());
    for family in fonts.families.values_mut() {
        // In this one of egui the "？" of Japanese and Chinese is an emoji.
        let signs = family.iter().position(|name| name == "emoji-icon-font");
        family.insert(signs.unwrap_or(family.len()), font.name.into());
    }
    ctx.set_fonts(fonts);
}

/// How far below the middle of a row its letters stand, in a text of size 1.
fn line(fonts: &mut FontsImpl) -> f32 {
    let text = fonts.font(&FontFamily::Proportional);
    let row = text.styled_metrics(1.0, 100.0, &Default::default());
    (row.ascent - row.row_height / 2.0) / 100.0
}

/// This font, if it has this letter, with its letters on the line of the text around them: egui
/// aligns the middle of the rows of two fonts. It also ends the program over a font that it can't
/// read, so this tries the font alone first.
fn fitted(font: FontData, letter: char, text_line: f32) -> Option<FontData> {
    let font = Arc::new(font);
    let mut alone = FontDefinitions::empty();
    alone.font_data.insert("font".into(), Arc::clone(&font));
    let family = alone.families.entry(FontFamily::Proportional);
    family.or_default().push("font".into());
    let its_line = std::panic::catch_unwind(move || {
        let mut fonts = Fonts::new(TextOptions::default(), alone).fonts;
        let mut text = fonts.font(&FontFamily::Proportional);
        let has = text.characters().contains_key(&letter);
        has.then(|| line(&mut fonts))
    });
    let its_line = its_line.ok().flatten()?;
    let mut font = Arc::unwrap_or_clone(font);
    font.tweak.y_offset_factor = text_line - its_line;
    Some(font)
}

fn system_font(script: &Script, letter: char) -> Option<FontData> {
    let read = |(file, index)| {
        let mut font = FontData::from_owned(std::fs::read(file).ok()?);
        font.index = index;
        Some(font)
    };
    files(script, letter).into_iter().find_map(read)
}

/// The files that may have it, and which font in them.
#[cfg(windows)]
fn files(script: &Script, _: char) -> Vec<(std::path::PathBuf, u32)> {
    let windows = std::env::var_os("WINDIR").unwrap_or_else(|| r"C:\Windows".into());
    let fonts = std::path::Path::new(&windows).join("Fonts");
    let files = script.files.iter();
    files.map(|file| (fonts.join(file), 0)).collect()
}

/// The file that may have it, and which font in it. Every desktop comes with this program.
#[cfg(not(windows))]
fn files(_: &Script, letter: char) -> Vec<(std::path::PathBuf, u32)> {
    let wanted = format!("sans:scalable=true:color=false:charset={:x}", letter as u32);
    let mut search = std::process::Command::new("fc-match");
    let found = search.args(["-f", "%{file}\n%{index}", &wanted]).output();
    let found = found.map(|found| String::from_utf8_lossy(&found.stdout).into_owned());
    let found = found.unwrap_or_default();
    let Some((file, index)) = found.split_once('\n') else {
        return vec![];
    };
    // What is above is the style of a font that has several.
    let index = index.trim().parse::<u32>().unwrap_or(0) & 0xffff;
    vec![(file.into(), index)]
}

#[cfg(test)]
mod tests {
    use std::{
        sync::atomic::{AtomicUsize, Ordering::SeqCst},
        time::Duration,
    };

    use egui::{
        Color32, FontId,
        epaint::text::{FontsView, Glyph},
    };

    use super::*;
    use crate::ui::testing::Bench;

    fn bench(find: Find) -> Bench<String> {
        let show = |ui: &mut egui::Ui, text: &mut String| {
            ui.label(egui::RichText::new(text.as_str()).size(100.0));
        };
        let bench = Bench::new(String::new(), show);
        crate::theme::install_fonts(&bench.ctx);
        bench.ctx.add_plugin(SystemFonts::new(find));
        bench
    }

    /// Shows this text until all fonts are read. Says how many it has looked for by now.
    fn show(bench: &mut Bench<String>, text: &str) -> usize {
        bench.state = text.into();
        let mut rests = 0;
        while rests < 2 {
            bench.step(vec![]);
            let reads = |fonts: &mut SystemFonts| fonts.reading.is_some();
            let reads = bench.ctx.with_plugin(reads).unwrap();
            rests = if reads { 0 } else { rests + 1 };
            std::thread::sleep(Duration::from_millis(reads.into()));
        }
        let asked = |fonts: &mut SystemFonts| fonts.asked.iter().filter(|asked| **asked).count();
        bench.ctx.with_plugin(asked).unwrap()
    }

    #[test]
    fn a_font_is_looked_for_once_and_only_for_a_letter_that_the_app_lacks() {
        static READ: AtomicUsize = AtomicUsize::new(0);
        let mut bench = bench(|script, letter| {
            READ.fetch_add(1, SeqCst);
            assert!(script.has(letter));
            None
        });
        for (text, reads) in [
            ("Юля ❤️ ㊗️ Mia", 0),
            ("สมชาย", 1),
            ("สม and สม", 1),
            // The font for one of the two may have been enough.
            ("さくら 山", 3),
            ("राहुल", 4),
            // On Linux the font for Hindi has no Tamil letters.
            ("தமிழ்", 5),
        ] {
            assert_eq!(show(&mut bench, text), reads, "{text}");
            assert_eq!(READ.load(SeqCst), reads, "{text}");
        }
    }

    #[test]
    fn a_font_that_egui_cannot_read_changes_nothing() {
        // The other one has no such letter.
        let latin = include_bytes!("../assets/fonts/IBMPlexMono-Regular.ttf");
        for font in [b"not a font".as_slice(), latin] {
            assert!(fitted(FontData::from_static(font), 'ส', 0.0).is_none());
        }
        assert!(fitted(FontData::from_static(latin), 'a', 0.0).is_some());
    }

    /// Not every computer has a font for each script, and Linux then names another one.
    fn is_there(script: &Script, letter: char) -> bool {
        assert!(script.has(letter), "{letter} in {}", script.name);
        let font = system_font(script, letter);
        font.is_some_and(|font| fitted(font, letter, 0.0).is_some())
    }

    #[test]
    fn letters_of_the_system_stand_on_the_line_of_the_text_around_them() {
        let mut bench = bench(system_font);
        // None of these reaches far below the line.
        let letters = "さ谁김שدरবਸસରடలಲലපสສកကሰɴⓐ𝐱";
        assert_eq!(letters.chars().count(), SCRIPTS.len());
        for (script, letter) in SCRIPTS.iter().zip(letters.chars()) {
            if !is_there(script, letter) {
                continue;
            }
            let text = format!("x{letter}");
            show(&mut bench, &text);
            assert!(has_letter(&bench.ctx, letter), "{letter}");
            let font = FontId::proportional(100.0);
            let layout = |fonts: &mut FontsView| fonts.layout_no_wrap(text, font, Color32::WHITE);
            let row = &bench.ctx.fonts_mut(layout).rows[0];
            let bottom =
                |glyph: &Glyph| glyph.pos.y + glyph.uv_rect.offset.y + glyph.uv_rect.size.y;
            let off = bottom(&row.glyphs[1]) - bottom(&row.glyphs[0]);
            assert!(off.abs() < 15.0, "{letter} {off}");
        }
    }

    #[test]
    fn japanese_takes_its_chinese_signs_and_its_question_mark_from_one_font() {
        let mut bench = bench(system_font);
        if !is_there(&SCRIPTS[0], 'さ') {
            return;
        }
        assert_eq!(show(&mut bench, "山田さくら？"), 1);
        bench.ctx.fonts_mut(|fonts| {
            let mut text = fonts.fonts.font(&FontFamily::Proportional);
            for letter in "山田さくら？".chars() {
                assert_eq!(text.characters()[&letter][0], SCRIPTS[0].name);
            }
        });
    }
}
