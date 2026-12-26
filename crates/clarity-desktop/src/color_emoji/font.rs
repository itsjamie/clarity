//! The emoji font of the system: what it has in color, and the pictures it makes.

use std::{
    panic::{AssertUnwindSafe, catch_unwind},
    path::PathBuf,
};

use egui::{Color32, ColorImage};
use harfrust::{FontRef, ShapeOptions, ShaperData, UnicodeBuffer};
use skrifa::{
    GlyphId, MetadataProvider as _,
    instance::{LocationRef, Size},
};
use vello_cpu::{
    Glyph, Pixmap, RenderContext, Resources,
    color::palette::css::WHITE,
    kurbo::Affine,
    peniko::{Blob, FontData},
};

use super::text::{WIDTH, above};

/// Wider than any single emoji, in ems. What a font can't join stands side by side and is wider.
const WIDEST: f32 = 1.5;
/// More bytes than any emoji has. The longest one has 35. A message can hold a sign of thousands, and
/// then the shaper takes a third of a second.
const LONGEST: usize = 64;

pub(super) struct Font {
    data: FontData,
    shaper: ShaperData,
    units_per_em: f32,
    /// How many pixels an em has in a font that consists of pictures.
    pixels_per_em: f32,
}

/// The glyphs of one emoji, side by side in ems.
pub(super) struct Shaped {
    glyphs: Vec<Glyph>,
    width: f32,
}

impl Font {
    /// The font that the system draws emoji with, if there is one that can be used here.
    pub fn of_system() -> Option<Self> {
        let files = files().into_iter();
        files
            .filter_map(|file| std::fs::read(file).ok())
            .find_map(Self::read)
    }

    pub fn read(bytes: Vec<u8>) -> Option<Self> {
        let data = FontData::new(Blob::from(bytes), 0);
        let font = FontRef::new(data.data.data()).ok()?;
        let metrics = font.metrics(Size::unscaled(), LocationRef::default());
        let strikes = font.bitmap_strikes();
        let font = Self {
            shaper: ShaperData::new(&font),
            units_per_em: f32::from(metrics.units_per_em),
            pixels_per_em: strikes
                .iter()
                .map(|strike| strike.ppem())
                .fold(0.0, f32::max),
            data,
        };
        font.draw(&font.shape("😀")?, 32)?;
        Some(font)
    }

    fn face(&self) -> FontRef<'_> {
        FontRef::new(self.data.data.data()).expect("it could be read before")
    }

    /// The glyphs of an emoji, if this font has all of it in color, and as one.
    pub fn shape(&self, emoji: &str) -> Option<Shaped> {
        // Some color fonts include plain digits as well as their keycaps.
        if emoji.len() > LONGEST || !super::text::is_emoji(emoji) {
            return None;
        }
        let font = self.face();
        let mut buffer = UnicodeBuffer::new();
        buffer.push_str(emoji);
        buffer.guess_segment_properties();
        let shaper = self.shaper.shaper(&font).build();
        let shaped = shaper.shape(buffer, ShapeOptions::new());

        let (outlines, pictures) = (font.color_glyphs(), font.bitmap_strikes());
        let colored = |glyph: GlyphId| {
            outlines.get(glyph).is_some()
                || pictures.glyph_for_size(Size::unscaled(), glyph).is_some()
        };
        let em = |units: i32| units as f32 / self.units_per_em;
        // Some fonts keep a glyph without a picture for each of these.
        let mut signs = emoji.matches('\u{FE0F}').count();
        let (mut glyphs, mut width) = (vec![], 0.0);
        for (glyph, at) in shaped.glyph_infos().iter().zip(shaped.glyph_positions()) {
            if colored(GlyphId::new(glyph.glyph_id)) {
                glyphs.push(Glyph {
                    id: glyph.glyph_id,
                    x: width + em(at.x_offset),
                    y: -em(at.y_offset),
                });
                width += em(at.x_advance);
            } else if at.x_advance == 0 && signs > 0 {
                signs -= 1;
            } else {
                return None;
            }
        }
        (0.0 < width && width <= WIDEST).then_some(Shaped { glyphs, width })
    }

    /// A square picture of that many pixels, with the emoji in the middle of it and on the line that
    /// [`above`] tells. None if nothing comes of it, as in a font that is damaged.
    pub fn draw(&self, emoji: &Shaped, side: usize) -> Option<ColorImage> {
        // The library trusts the font, and panics at some of its mistakes.
        let picture = catch_unwind(AssertUnwindSafe(|| self.paint(emoji, side))).ok()?;
        let ink = picture.pixels.iter().any(|color| color.a() > 0);
        ink.then_some(picture)
    }

    fn paint(&self, emoji: &Shaped, side: usize) -> ColorImage {
        // Pictures in a font are much larger than text. Made smaller at once they lose lines, so
        // they are drawn in about their own size, and then several pixels become one.
        let em = side as f32 / WIDTH;
        let times = (self.pixels_per_em / em).ceil().max(1.0) as usize;
        let em = em * times as f32;
        let large = side * times;

        let mut context = RenderContext::new(large as u16, large as u16);
        let mut resources = Resources::new();
        let left = (large as f32 - emoji.width * em) / 2.0;
        let line = above(side) * times;
        context.set_transform(Affine::translate((f64::from(left), line as f64)));
        context.set_paint(WHITE);
        let glyphs = emoji.glyphs.iter().map(|glyph| Glyph {
            x: glyph.x * em,
            y: glyph.y * em,
            ..*glyph
        });
        // A dozen emoji like 🍊 have slightly other shades than in a browser, because glifo
        // multiplies the colors of a gradient by their alpha before it mixes them.
        let run = context.glyph_run(&mut resources, &self.data);
        run.font_size(em).fill_glyphs(glyphs);
        let mut picture = Pixmap::new(large as u16, large as u16);
        context.render(&mut picture, &mut resources);
        shrink(picture.data_as_u8_slice(), side, times)
    }
}

/// Makes one pixel of every square of `times` by `times`.
fn shrink(pixels: &[u8], side: usize, times: usize) -> ColorImage {
    let one = |x: usize, y: usize| {
        let mut sum = [0; 4];
        for row in y * times..(y + 1) * times {
            let start = (row * side + x) * times * 4;
            for pixel in pixels[start..][..times * 4].as_chunks::<4>().0 {
                for (sum, part) in sum.iter_mut().zip(pixel) {
                    *sum += usize::from(*part);
                }
            }
        }
        let [red, green, blue, alpha] = sum.map(|sum| (sum / (times * times)) as u8);
        Color32::from_rgba_premultiplied(red, green, blue, alpha)
    };
    let pixels = (0..side * side).map(|at| one(at % side, at / side));
    ColorImage::new([side, side], pixels.collect())
}

#[cfg(windows)]
fn files() -> Vec<PathBuf> {
    let windows = std::env::var_os("WINDIR").map(PathBuf::from);
    let file = |windows: PathBuf| windows.join("Fonts").join("seguiemj.ttf");
    windows.map(file).into_iter().collect()
}

/// Where Debian, Fedora, Arch and openSUSE put Noto Color Emoji, made of pictures or of outlines.
#[cfg(not(windows))]
fn files() -> Vec<PathBuf> {
    let folders = [
        "truetype/noto",
        "google-noto-color-emoji-fonts",
        "noto",
        "truetype",
    ];
    let files = |folder| ["NotoColorEmoji.ttf", "Noto-COLRv1.ttf"].map(|name| (folder, name));
    let path = |(folder, name)| PathBuf::from("/usr/share/fonts").join(folder).join(name);
    folders.into_iter().flat_map(files).map(path).collect()
}

#[cfg(test)]
mod tests {
    use egui::{Rect, Vec2, pos2};

    use super::{
        super::tests::{font_of_pictures, spoil},
        *,
    };

    #[test]
    fn what_is_no_emoji_font_is_not_used() {
        let fonts = concat!(env!("CARGO_MANIFEST_DIR"), "/assets/fonts/");
        let bundled = |name| std::fs::read(format!("{fonts}{name}")).expect("a font");
        assert!(Font::read(vec![]).is_none());
        assert!(Font::read(b"This is no font at all.".repeat(99)).is_none());
        assert!(Font::read(bundled("SpaceGrotesk-400.ttf")).is_none());
        // It has them all, but none in color.
        assert!(Font::read(bundled("NotoEmoji.ttf")).is_none());
        let mut half = font_of_pictures();
        half.truncate(half.len() / 2);
        assert!(Font::read(half).is_none());
        let mut first = font_of_pictures();
        spoil(&mut first, 0);
        assert!(Font::read(first).is_none(), "not even 😀 can be drawn");
    }

    /// A message can hold one of thousands of chars. The time grows with the square of that.
    #[test]
    fn a_sign_that_is_longer_than_any_emoji_never_reaches_the_shaper() {
        let font = Font::read(font_of_pictures()).expect("a font");
        let shaped = |signs| font.shape(&format!("😀{}", "\u{FE0F}".repeat(signs)));
        assert!(shaped(20).is_some());
        assert!(shaped(21).is_none());
    }

    #[test]
    fn a_font_made_of_pictures_is_drawn_in_every_size() {
        let font = Font::read(font_of_pictures()).expect("a font");
        let shaped = font.shape("😀").expect("an emoji");
        for side in [10, 18, 23, 28, 37, 61, 200, 255] {
            let pixel = side as f32 / WIDTH / 109.0;
            let left = side as f32 / 2.0 - (136.0 / 2.0 - 8.0) * pixel;
            let top = above(side) as f32 - (101.0 - 4.0) * pixel;
            let red = Rect::from_min_size(pos2(left, top), Vec2::splat(120.0 * pixel));
            let picture = font.draw(&shaped, side).expect("a picture");
            assert_eq!(picture.size, [side, side]);
            for (at, color) in picture.pixels.iter().enumerate() {
                let middle = pos2((at % side) as f32 + 0.5, (at / side) as f32 + 0.5);
                if red.shrink(1.0).contains(middle) {
                    assert_eq!(*color, Color32::RED, "{middle} of {side}");
                } else if !red.expand(1.0).contains(middle) {
                    assert_eq!(*color, Color32::TRANSPARENT, "{middle} of {side}");
                }
            }
        }
    }

    /// Checks something only where the system has an emoji font.
    #[test]
    fn the_system_draws_whole_emoji_and_nothing_else() {
        let Some(font) = Font::of_system() else {
            return;
        };
        for emoji in "😀 ❤️ 👍🏽 👩‍🚀 1️⃣ ©️".split(' ') {
            let shaped = font.shape(emoji).expect(emoji);
            let picture = font.draw(&shaped, 40).expect(emoji);
            let ink = picture.pixels.iter().filter(|color| color.a() > 0);
            assert!(ink.count() > 200, "{emoji}");
            let gray = |color: &Color32| color.r() == color.g() && color.g() == color.b();
            assert!(!picture.pixels.iter().all(gray), "{emoji}");
            // Nothing is cut off at the edge.
            let edge = |at: usize| [at % 40, at / 40].iter().any(|line| [0, 39].contains(line));
            let mut pixels = picture.pixels.iter().enumerate();
            assert!(
                !pixels.any(|(at, color)| edge(at) && color.a() > 0),
                "{emoji}"
            );
        }
        // Two emoji, ones that don't join, and signs that are no emoji.
        for other in [
            "",
            "a",
            "1",
            "😀😀",
            "😀a",
            "👩\u{200D}🍕",
            "a\u{200D}",
            "\u{FE0F}",
        ] {
            assert!(font.shape(other).is_none(), "{other:?}");
        }
        #[cfg(windows)]
        for flag in ["🇩🇪", "🏴󠁧󠁢󠁥󠁮󠁧󠁿"] {
            assert!(
                font.shape(flag).is_none(),
                "Windows has no flags of countries"
            );
        }
    }
}
