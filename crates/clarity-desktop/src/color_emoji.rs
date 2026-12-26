//! Emoji in color, everywhere in the app.
//!
//! egui makes room for emoji, but paints them in one color. [`ColorEmoji`] sees everything that a
//! window is about to paint, and lays pictures over the emoji in it. So no label, field, menu or
//! window has to do anything for it. The pictures come from the emoji font of the system. What that
//! doesn't have in color stays as egui paints it.

mod font;
mod sheets;
#[cfg(test)]
mod tests;
mod text;

use std::{
    collections::HashMap,
    sync::{Arc, Mutex, Weak},
    time::{Duration, Instant},
};

use egui::{
    Color32, ColorImage, Context, FullOutput, Galley, Id, IdSet, Plugin, Rect, Shape,
    TextureHandle, TextureOptions, Ui, ViewportId, emath::GuiRounding as _, epaint::TextShape,
};

use font::Font;
use sheets::{SIDE, Sheets};

pub use text::{append, label, simple};

/// How long a pass draws new pictures, of the 16 ms that a frame has. The others follow in the next
/// ones.
const TIME: Duration = Duration::from_millis(6);
/// The largest picture in pixels. Larger emoji stretch it.
const LARGEST: usize = 255;

/// The emoji font of the system. Emoji have one color unless it is `Ready`.
///
/// - `Reading`: a thread reads the file, so that no frame waits for it.
/// - `Ready` and `Missing` are the answer of that thread. It gives it once, and it is final.
enum SystemFont {
    Reading,
    Ready(Box<Font>),
    Missing,
}

impl From<Option<Font>> for SystemFont {
    fn from(answer: Option<Font>) -> Self {
        answer.map_or(Self::Missing, |font| Self::Ready(Box::new(font)))
    }
}

/// Colors the emoji in all windows of this context.
pub fn install(ctx: &Context) {
    let font = Arc::new(Mutex::new(SystemFont::Reading));
    ctx.add_plugin(ColorEmoji::new(Arc::clone(&font), TIME));
    let ctx = ctx.clone();
    // Without the thread they keep one color.
    let _ = std::thread::Builder::new()
        .name("emoji-font".into())
        .spawn(move || {
            let answer = Font::of_system().into();
            *font.lock().expect("emoji font") = answer;
            ctx.request_repaint_of(ViewportId::ROOT);
        });
}

/// Whether every emoji that was painted last has got its picture, if it can have one.
pub fn settled(ctx: &Context) -> bool {
    ctx.with_plugin(|emoji: &mut ColorEmoji| {
        let reading = matches!(*emoji.font.lock().expect("emoji font"), SystemFont::Reading);
        !reading && !emoji.pictures.waiting
    })
    .unwrap_or(true)
}

struct ColorEmoji {
    font: Arc<Mutex<SystemFont>>,
    pictures: Pictures,
    /// Whether nobody can see the window whose pass ended last.
    hidden: bool,
}

impl ColorEmoji {
    fn new(font: Arc<Mutex<SystemFont>>, time: Duration) -> Self {
        Self {
            font,
            pictures: Pictures {
                time,
                ..Default::default()
            },
            hidden: false,
        }
    }
}

impl Plugin for ColorEmoji {
    fn debug_name(&self) -> &'static str {
        "color emoji"
    }

    fn on_end_pass(&mut self, ui: &mut Ui) {
        self.hidden = ui.input(|input| input.viewport().visible()) == Some(false);
    }

    fn output_hook(&mut self, ctx: &Context, output: &mut FullOutput) {
        // eframe runs a hidden window for the ones that belong to it, but keeps its textures back.
        // The others would miss a picture that was drawn for it.
        if self.hidden {
            return;
        }
        let SystemFont::Ready(font) = &*self.font.lock().expect("emoji font") else {
            return;
        };
        let pictures = &mut self.pictures;
        pictures.begin_pass();
        for painted in &mut output.shapes {
            pictures.color(ctx, font, &mut painted.shape);
        }
        pictures.end_pass();
        if pictures.until.is_some() {
            // The textures for this frame were collected before.
            let new = ctx.tex_manager().write().take_delta();
            output.textures_delta.append(new);
        }
        if pictures.waiting {
            ctx.request_repaint();
        }
    }
}

/// The pictures that were needed so far.
#[derive(Default)]
struct Pictures {
    sheets: Sheets,
    /// One for each sheet.
    textures: Vec<TextureHandle>,
    /// Those that stay in one color. The font can't draw them, or there was no room.
    plain: IdSet,
    /// How long a pass can draw.
    time: Duration,
    /// When this pass has drawn for so long. None before the first one that is new.
    until: Option<Instant>,
    /// Something is still to be drawn.
    waiting: bool,
    /// By the address of the galley that egui made. It paints the same one in every frame while its
    /// text is in use, so each has to be looked at only once.
    texts: HashMap<usize, Text>,
}

struct Text {
    /// What egui made. No other galley gets its address as long as this is here.
    source: Weak<Galley>,
    /// None if it has no pictures.
    colored: Option<Colored>,
}

/// A text with pictures in the place of its emoji.
struct Colored {
    /// What egui made, without the glyphs of these emoji.
    galley: Arc<Galley>,
    pictures: Vec<Picture>,
}

struct Picture {
    /// Of an emoji in one size.
    id: Id,
    /// From the corner of the text.
    square: Rect,
    /// Of the glyph that was there.
    color: Color32,
}

impl Pictures {
    fn begin_pass(&mut self) {
        self.sheets.next_pass();
        self.until = None;
        self.waiting = false;
    }

    fn end_pass(&mut self) {
        // While pictures are missing the next pass has to look at all texts again.
        let whole = !self.waiting;
        self.texts
            .retain(|_, text| whole && text.source.strong_count() > 0);
    }

    /// Colors all text in a shape but rotated text.
    fn color(&mut self, ctx: &Context, font: &Font, shape: &mut Shape) {
        match shape {
            Shape::Vec(shapes) => {
                for shape in shapes {
                    self.color(ctx, font, shape);
                }
            }
            Shape::Text(text) if text.angle == 0.0 && text::may_have_emoji(text.galley.text()) => {
                let pictures = self.lay_over(ctx, font, text);
                if !pictures.is_empty() {
                    let text = std::mem::replace(shape, Shape::Noop);
                    let both = std::iter::once(text).chain(pictures);
                    *shape = Shape::Vec(both.collect());
                }
            }
            _ => {}
        }
    }

    /// The pictures for a text, which loses the glyphs below them.
    fn lay_over(&mut self, ctx: &Context, font: &Font, text: &mut TextShape) -> Vec<Shape> {
        let address = Arc::as_ptr(&text.galley).addr();
        if !self.texts.contains_key(&address) {
            let colored = self.look(ctx, font, &text.galley);
            let source = Arc::downgrade(&text.galley);
            self.texts.insert(address, Text { source, colored });
        }
        let Some(colored) = &self.texts[&address].colored else {
            return vec![];
        };
        text.galley = Arc::clone(&colored.galley);
        let corner = text.pos.round_to_pixels(text.galley.pixels_per_point);
        let mut shapes = vec![];
        for picture in &colored.pictures {
            if let Some(place) = self.sheets.find(picture.id) {
                shapes.push(Shape::image(
                    self.textures[place.sheet].id(),
                    picture.square.translate(corner.to_vec2()),
                    place.uv(),
                    text::tint(text, picture.color),
                ));
            }
        }
        shapes
    }

    /// Finds the pictures for a text. None when there is none.
    fn look(&mut self, ctx: &Context, font: &Font, source: &Arc<Galley>) -> Option<Colored> {
        let mut galley = Arc::clone(source);
        let mut pictures = vec![];
        for emoji in text::emoji_of(source) {
            if let Some((square, side)) = emoji.place(source)
                && let Some(id) = self.find(ctx, font, emoji.text, side)
            {
                let color = emoji.color(source);
                pictures.push(Picture { id, square, color });
                emoji.hide(&mut galley);
            }
        }
        (!pictures.is_empty()).then_some(Colored { galley, pictures })
    }

    /// The picture of an emoji, which is drawn if it is new.
    fn find(&mut self, ctx: &Context, font: &Font, emoji: &str, side: usize) -> Option<Id> {
        let side = side.min(LARGEST);
        let id = Id::new((emoji, side));
        if self.plain.contains(&id) {
            return None;
        }
        if self.sheets.find(id).is_some() {
            return Some(id);
        }
        let now = Instant::now();
        if *self.until.get_or_insert(now + self.time) < now {
            self.waiting = true;
            return None;
        }
        let drawn = self.draw(ctx, font, emoji, side, id);
        if drawn.is_none() {
            self.plain.insert(id);
        }
        drawn
    }

    fn draw(&mut self, ctx: &Context, font: &Font, emoji: &str, side: usize, id: Id) -> Option<Id> {
        let picture = font.draw(&font.shape(emoji)?, side)?;
        let place = self.sheets.add(id, side)?;
        if place.at == [0, 0] {
            self.clear(ctx, place.sheet);
        }
        self.textures[place.sheet].set_partial(place.at, picture, TextureOptions::LINEAR);
        Some(id)
    }

    fn clear(&mut self, ctx: &Context, sheet: usize) {
        let empty = ColorImage::filled([SIDE, SIDE], Color32::TRANSPARENT);
        match self.textures.get_mut(sheet) {
            Some(texture) => {
                texture.set(empty, TextureOptions::LINEAR);
                // Some had their pictures here, and there is room for others now.
                self.texts.clear();
                self.plain.clear();
            }
            None => {
                let texture = ctx.load_texture("emoji", empty, TextureOptions::LINEAR);
                self.textures.push(texture);
            }
        }
    }
}
