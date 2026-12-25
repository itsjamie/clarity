//! A message and the box to write the next one. Conversations and rooms use the same.

use std::ops::Range;

use egui::{
    Align, Color32, Event, FontId, Id, Key, KeyboardShortcut, Layout, Margin, Modifiers, Rect,
    Response, ScrollArea, Sense, Shape, Stroke, StrokeKind, TextEdit, Ui, UiBuilder, Vec2,
    epaint::RectShape,
    layers::ShapeIdx,
    pos2,
    text::{LayoutJob, TextFormat, TextWrapping},
    vec2,
};

use super::{
    IconButton, Kind, Presence, Words, avatar_with, describe, heard, ignore_second_press, line,
    plain, strong, text,
};
use crate::{
    color_emoji,
    icons::Icon,
    theme::{CARD_RADIUS, Palette, medium},
};

/// From the edge of the list to the picture of the author, the picture, and from there to the text.
pub const MESSAGE_EDGE: f32 = 16.0;
pub const MESSAGE_AVATAR: f32 = 36.0;
pub const MESSAGE_TEXT: f32 = MESSAGE_EDGE + MESSAGE_AVATAR + 12.0;
/// The name of the author, with its line.
const NAME: f32 = 14.0;
pub const MESSAGE_BYLINE: f32 = 20.0;
/// The words, with one line of them.
const SIZE: f32 = 14.5;
pub const MESSAGE_LINE: f32 = 21.0;
/// Above and below the words of one message.
pub const MESSAGE_PAD: f32 = 3.0;
/// The words of the line under the box.
const CAPTION: f32 = 11.5;

/// Above and below the text in the field.
const PAD: [i8; 2] = [12, 11];
/// The field grows up to this many lines and scrolls from then on.
const LINES: f32 = 8.0;

/// The box while its text has one line, and how tall its field can get.
pub const COMPOSER: f32 = MESSAGE_LINE + (PAD[0] + PAD[1]) as f32;
pub const COMPOSER_TALLEST: f32 = (LINES - 1.0) * MESSAGE_LINE + COMPOSER;
/// The buttons in the box, and from its edge to them.
pub const COMPOSER_BUTTON: f32 = 32.0;
pub const COMPOSER_INSET: f32 = 6.0;
/// Below the box: the line about who reads this, and the space around it.
pub const COMPOSER_CAPTION: f32 = 28.0;

pub fn message_name(name: &str, pal: &Palette) -> egui::RichText {
    strong(name, NAME, pal.text_bright)
}

/// What the words of a message look like. In a row that is taller, because a button is in it, they
/// stand in the middle.
pub(super) fn letters(pal: &Palette) -> TextFormat {
    TextFormat {
        line_height: Some(MESSAGE_LINE),
        valign: Align::Center,
        ..TextFormat::simple(FontId::proportional(SIZE), pal.text)
    }
}

/// The same for a name among them.
pub(super) fn name_letters(pal: &Palette) -> TextFormat {
    TextFormat {
        font_id: FontId::new(SIZE, medium()),
        color: pal.text_bright,
        ..letters(pal)
    }
}

/// Lays out what somebody writes. `names` are in order.
fn draft(pal: &Palette, text: &str, names: &[Range<usize>], width: f32) -> LayoutJob {
    let mut job = LayoutJob::default();
    job.wrap.max_width = width;
    let mut at = 0;
    for name in names {
        color_emoji::append(&mut job, &text[at..name.start], 0.0, letters(pal));
        color_emoji::append(&mut job, &text[name.clone()], 0.0, name_letters(pal));
        at = name.end;
    }
    // Also when there is nothing, which makes the empty field as tall as a line.
    color_emoji::append(&mut job, &text[at..], 0.0, letters(pal));
    job
}

/// A message in the `room` with that link, which nobody can answer or change. The next ones by the
/// same author follow without the name. Returns the link to another room that somebody joins now.
pub fn said(
    ui: &mut Ui,
    pal: &Palette,
    author: Option<&str>,
    body: &str,
    room: &str,
) -> Option<String> {
    let place = ui.available_rect_before_wrap();
    let column = place
        .with_min_x(place.left() + MESSAGE_TEXT)
        .with_max_x(place.right() - MESSAGE_EDGE)
        .translate(vec2(0.0, MESSAGE_PAD));
    let down = Layout::top_down(Align::Min);
    let mut column = ui.new_child(UiBuilder::new().max_rect(column).layout(down));
    column.spacing_mut().item_spacing = Vec2::ZERO;
    if let Some(author) = author {
        let corner = place.left_top() + vec2(MESSAGE_EDGE, MESSAGE_PAD + 2.0);
        let corner = Rect::from_min_size(corner, Vec2::splat(MESSAGE_AVATAR));
        let mut corner = ui.new_child(UiBuilder::new().max_rect(corner));
        let picture = avatar_with(&mut corner, pal, MESSAGE_AVATAR, author, Presence::None);
        // The name beside it says the same.
        describe(&picture, |node| node.set_hidden());
        let line = vec2(column.available_width(), MESSAGE_BYLINE);
        let row = Layout::left_to_right(Align::Center);
        column.allocate_ui_with_layout(line, row, |ui| {
            ui.set_min_height(MESSAGE_BYLINE);
            ui.add(plain(message_name(author, pal)).truncate());
        });
    }
    let words = Words {
        body,
        server: room,
        found: None,
        edited: false,
        gifs: None,
    };
    // Friend codes say nothing here.
    let words = words.show(&mut column, pal, |_| None);
    words.menus(&mut column, pal, |_| {});
    let bottom = column.min_rect().bottom() + MESSAGE_PAD;
    ui.allocate_rect(place.with_max_y(bottom), Sense::hover());
    words.join
}

/// A field to write a message in, without a frame. It grows with its text and then scrolls.
pub struct MessageField<'a> {
    pub id: Id,
    /// What a screen reader calls it.
    pub name: &'a str,
    /// Stands in the empty field.
    pub hint: &'a str,
    pub text: &'a mut String,
    /// It takes the cursor now.
    pub arrives: bool,
    /// Tab belongs to something else, such as a list of names to pick from.
    pub tab_taken: bool,
}

pub struct Written {
    pub response: Response,
    /// Enter was pressed to finish. Shift+Enter starts a new line.
    pub enter: bool,
}

/// Whether typing goes to this field. `Response::has_focus` also asks whether the window is in front,
/// and so it forgets the last keys before another window came.
pub fn has_cursor(ui: &Ui, id: Id) -> bool {
    ui.memory(|memory| memory.has_focus(id))
}

impl MessageField<'_> {
    /// `names` finds where the text names somebody.
    pub fn show(
        self,
        ui: &mut Ui,
        pal: &Palette,
        names: impl Fn(&str) -> Vec<Range<usize>>,
    ) -> Written {
        let id = self.id;
        if self.arrives {
            // Now, so that it gets what is typed in this very frame.
            ui.memory_mut(|memory| memory.request_focus(id));
        }
        // Text that is laid out like this once more every frame comes out of a cache.
        let mut layouter = |ui: &Ui, text: &dyn egui::TextBuffer, width: f32| {
            let text = text.as_str();
            let job = draft(pal, text, &names(text), width);
            ui.painter().layout_job(job)
        };
        let width = ui.available_width();
        let font = FontId::proportional(SIZE);
        let own = ui.fonts_mut(|fonts| fonts.row_height(&font));
        ui.spacing_mut().extra_text_line_spacing = MESSAGE_LINE - own;
        let margin = Margin {
            top: PAD[0],
            bottom: PAD[1],
            ..Margin::ZERO
        };
        // Text that does not fit ends where the margin starts, and not at the edge of the box.
        let tall = layouter(ui, &self.text.as_str(), width).size().y + margin.sum().y;
        let scrolls = tall > ui.available_height().min(COMPOSER_TALLEST) + 0.5;
        ui.spacing_mut().scroll.fade.strength = 0.0;
        let out = ScrollArea::vertical()
            .id_salt(("message field", id))
            .max_height(COMPOSER_TALLEST)
            .auto_shrink([false, true])
            .animated(false)
            .show(ui, |ui| {
                if scrolls {
                    ui.shrink_clip_rect(ui.clip_rect() - margin);
                }
                TextEdit::multiline(self.text)
                    .id(id)
                    .font(font)
                    .return_key(KeyboardShortcut::new(Modifiers::SHIFT, Key::Enter))
                    .frame(egui::Frame::NONE.inner_margin(margin))
                    .desired_width(width)
                    .desired_rows(1)
                    .lock_focus(self.tab_taken)
                    .layouter(&mut layouter)
                    .show(ui)
            })
            .inner;
        let response = out.response.response;
        if self.arrives && !has_cursor(ui, id) {
            // A click somewhere else brought it here, and egui takes it away again for that.
            response.request_focus();
            ui.ctx().request_repaint();
        }
        if self.text.is_empty() && !self.hint.is_empty() {
            hint(ui, pal, self.hint, out.galley_pos, width);
        }
        describe(&response, |node| node.set_label(self.name));
        let enter = has_cursor(ui, id)
            && !response.gained_focus()
            && ui.input(|input| input.events.iter().any(plain_enter));
        Written { response, enter }
    }
}

/// One line that is cut with an ellipsis. egui would break it into two.
fn hint(ui: &Ui, pal: &Palette, hint: &str, at: egui::Pos2, width: f32) {
    // Between the cursor and the first letter.
    const AFTER: f32 = 1.0;
    let mut job = draft(pal, hint, &[], width);
    job.wrap = TextWrapping::truncate_at_width(width - AFTER);
    for part in &mut job.sections {
        part.format.color = pal.text_dim;
    }
    let galley = ui.painter().layout_job(job);
    ui.painter()
        .galley(at + vec2(AFTER, 0.0), galley, pal.text_dim);
}

fn plain_enter(event: &Event) -> bool {
    matches!(event, Event::Key {
        key: Key::Enter,
        pressed: true,
        repeat: false,
        modifiers,
        ..
    } if modifiers.is_none())
}

/// Draws the box around a field and its buttons where `below` keeps the place for it. Its edge is
/// red while the text is `wrong` and thicker while somebody writes, even on an error.
pub fn message_box(ui: &Ui, pal: &Palette, below: ShapeIdx, rect: Rect, wrong: bool, writes: bool) {
    let edge = match (wrong, writes) {
        (true, _) => pal.red,
        (false, true) => pal.accent,
        (false, false) => super::paint::input_edge(pal),
    };
    let edge = Stroke::new(if writes { 2.0 } else { 1.0 }, edge);
    let shape = RectShape::new(rect, CARD_RADIUS, pal.input, edge, StrokeKind::Inside);
    ui.painter().set(below, Shape::Rect(shape));
}

/// "Send" at the end of the box. Draw it only when there is something to send. What stands beside
/// it moves into its place then, and a second press does not reach that.
pub fn send_button(ui: &mut Ui, pal: &Palette) -> bool {
    let send = IconButton::new(Icon::Send, "Send").kind(Kind::Primary);
    let clicked = send.show(ui, pal).clicked();
    if clicked {
        ignore_second_press(ui.ctx());
    }
    clicked
}

/// What the line under the box says.
#[derive(Clone, Copy)]
pub enum Caption<'a> {
    /// Who reads this, from the longest way to say it to the shortest. The first one that fits is
    /// shown.
    Readers(&'a [&'a str]),
    /// What is wrong with the text.
    Wrong(&'a str),
}

/// The line under the box. Always one line, so that nothing moves while somebody types.
pub fn message_caption(ui: &mut Ui, pal: &Palette, caption: Caption) -> Response {
    let size = vec2(ui.available_width(), COMPOSER_CAPTION);
    let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
    let place = Rect::from_min_max(
        rect.min + vec2(12.0, 5.0),
        pos2(rect.right() - 12.0, rect.bottom()),
    );
    let mut place = ui.new_child(UiBuilder::new().max_rect(place));
    match caption {
        Caption::Wrong(words) => message_limit(&mut place, pal, words),
        Caption::Readers(ways) => {
            let room = place.available_width();
            let font = FontId::proportional(CAPTION);
            let fits = |words: &&&str| {
                let whole = line(&place, words, font.clone(), pal.text_dim, f32::INFINITY);
                whole.size().x <= room
            };
            let words = ways.iter().find(fits).or(ways.last());
            small(&mut place, words.copied().unwrap_or_default(), pal.text_dim)
        }
    }
}

/// One small line that says that a text is too long.
pub fn message_limit(ui: &mut Ui, pal: &Palette, words: &str) -> Response {
    let line = small(ui, words, pal.red);
    heard(&line);
    line
}

fn small(ui: &mut Ui, words: &str, color: Color32) -> Response {
    ui.add(plain(text(words, CAPTION, color)).truncate())
}

/// Says how many characters have to go before somebody can `send` or `save` a message.
pub fn too_long(over: usize, does: &str) -> String {
    format!("Too long by {over}. Shorten it to {does} it.")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_stand_out_in_what_somebody_writes() {
        let pal = Palette::clarity();
        let job = draft(&pal, "ask @Dan or @Mara too", &[4..8, 12..17], 100.0);
        let parts: Vec<_> = job
            .sections
            .iter()
            .map(|part| {
                let words = &job.text[part.byte_range.start.0..part.byte_range.end.0];
                (words, part.format.color)
            })
            .collect();
        let [plain, name] = [pal.text, pal.text_bright];
        let ask = [("ask ", plain), ("@Dan", name), (" or ", plain)];
        assert_eq!(
            parts,
            [&ask[..], &[("@Mara", name), (" too", plain)]].concat()
        );
    }

    #[test]
    fn an_empty_field_is_as_tall_as_one_line_of_text() {
        let ctx = egui::Context::default();
        crate::theme::install_fonts(&ctx);
        let mut heights = vec![];
        let mut output = ctx.run_ui(Default::default(), |ui| {
            for text in ["", "a", "a\n"] {
                let job = draft(&Palette::clarity(), text, &[], 100.0);
                heights.push(ui.painter().layout_job(job).size().y);
            }
        });
        output.textures_delta.clear();
        assert_eq!(heights, [MESSAGE_LINE, MESSAGE_LINE, 2.0 * MESSAGE_LINE]);
    }

    #[test]
    fn a_hint_is_quiet_to_its_end() {
        let pal = Palette::clarity();
        let ctx = egui::Context::default();
        crate::theme::install_fonts(&ctx);
        let mut output = ctx.run_ui(Default::default(), |ui| {
            hint(ui, &pal, "Message 1️⃣ hikes", egui::Pos2::ZERO, 500.0);
        });
        output.textures_delta.clear();
        let texts = output.shapes.iter().filter_map(|shape| match &shape.shape {
            Shape::Text(text) => Some(&text.galley.job.sections),
            _ => None,
        });
        let colors: Vec<_> = texts.flatten().map(|part| part.format.color).collect();
        assert_eq!(colors, [pal.text_dim; 3]);
    }

    #[test]
    fn a_text_that_is_too_long_says_by_how_much() {
        let words = "Too long by 12. Shorten it to send it.";
        assert_eq!(too_long(12, "send"), words);
    }
}
