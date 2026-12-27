//! Text fields.

use egui::{
    Align, FontFamily, FontId, FontSelection, Id, Key, Margin, Rect, Response, RichText,
    TextBuffer, TextEdit, Ui, UiBuilder, Vec2, accesskit, pos2,
    text::{LayoutJob, TextFormat},
    vec2,
};

use super::{
    button::{IconButton, Kind},
    feedback::{Tone, note},
    layer, paint, place, plain, strong,
};
use crate::{
    color_emoji,
    icons::{self, Icon},
    theme::{BUTTON_TEXT, CONTROL_RADIUS, NEUTRAL_TEXT, Palette, mono},
};

/// Between a label, its control and the line below.
const LABEL_GAP: f32 = 6.0;

/// A labelled text field, 40 tall: the label above, a hint inside, and what is wrong below. In a
/// row of a settings group it is 32 tall, see [`super::settings_field`].
#[must_use = "call show"]
pub struct Field<'a> {
    label: &'a str,
    buffer: &'a mut String,
    hint: &'a str,
    error: Option<&'a str>,
    help: Option<&'a str>,
    limit: Option<usize>,
    secret: bool,
    mono: bool,
    show_label: bool,
    show_note: bool,
    in_row: bool,
}

impl<'a> Field<'a> {
    pub fn new(label: &'a str, buffer: &'a mut String) -> Self {
        Self {
            label,
            buffer,
            hint: "",
            error: None,
            help: None,
            limit: None,
            secret: false,
            mono: false,
            show_label: true,
            show_note: true,
            in_row: false,
        }
    }

    /// An example of what goes in. Never the only place that says what the field is.
    pub fn hint(mut self, hint: &'a str) -> Self {
        self.hint = hint;
        self
    }

    /// What is wrong and what to do about it. Takes the place of the help text.
    pub fn error(mut self, error: Option<&'a str>) -> Self {
        self.error = error;
        self
    }

    pub fn help(mut self, help: &'a str) -> Self {
        self.help = Some(help);
        self
    }

    /// The most characters it takes.
    pub fn limit(mut self, characters: usize) -> Self {
        self.limit = Some(characters);
        self
    }

    /// Hides what is typed.
    pub fn secret(mut self) -> Self {
        self.secret = true;
        self
    }

    /// Monospace, for codes and links.
    pub fn mono(mut self) -> Self {
        self.mono = true;
        self
    }

    /// Keeps the label for assistive technology only. For a field whose title is right above it.
    pub fn hide_label(mut self) -> Self {
        self.show_label = false;
        self
    }

    /// Where a settings row has its title.
    pub(super) fn in_row(mut self) -> Self {
        self.in_row = true;
        self.hide_label()
    }

    /// Only the box, because its row says the rest. What that is comes first: the label, the help
    /// and the error.
    pub(super) fn at_the_end_of_row(mut self) -> ((&'a str, &'a str, Option<&'a str>), Self) {
        let said = (self.label, self.help.unwrap_or_default(), self.error);
        self.show_note = false;
        (said, self.in_row())
    }

    pub fn show(self, ui: &mut Ui, pal: &Palette) -> Response {
        self.lay(ui, pal, |ui, input, buffer| {
            (input.show(ui, pal, buffer), ())
        })
        .0
    }

    /// With controls beside it, such as the button that sends what was typed. They are level with
    /// the box and laid out left to right. Returns the response of the field, and theirs.
    pub fn show_beside<R>(
        self,
        ui: &mut Ui,
        pal: &Palette,
        controls: impl FnOnce(&mut Ui) -> R,
    ) -> (Response, R) {
        const GAP: f32 = 8.0;
        self.lay(ui, pal, |ui, input, buffer| {
            let (_, line) = ui.allocate_space(vec2(ui.available_width(), input.height));
            place::split(
                ui,
                line,
                GAP,
                |ui, rect| {
                    let mut child = ui.new_child(UiBuilder::new().max_rect(rect));
                    input.show(&mut child, pal, buffer)
                },
                |ui| {
                    ui.spacing_mut().item_spacing.x = GAP;
                    controls(ui)
                },
            )
        })
    }

    /// Everything around the box, which `draw` puts in its place.
    fn lay<R>(
        self,
        ui: &mut Ui,
        pal: &Palette,
        draw: impl FnOnce(&mut Ui, Input, &mut String) -> (Response, R),
    ) -> (Response, R) {
        // From the label, so that rows above it can come and go without taking its focus.
        let id = ui.make_persistent_id(("field", self.label));
        ui.scope(|ui| {
            ui.spacing_mut().item_spacing.y = LABEL_GAP;
            if self.show_label {
                field_label(ui, pal, self.label);
            }
            let (height, font) = match self.in_row {
                true => (32.0, BUTTON_TEXT),
                false => (40.0, BUTTON_TEXT + 0.5),
            };
            let input = Input {
                id: Some(id),
                name: self.label,
                hint: self.hint,
                height,
                font,
                mono: self.mono,
                secret: self.secret,
                limit: self.limit,
                wrong: self.error.is_some(),
                margin: Margin::symmetric(12, 0),
                boxed: true,
            };
            let (response, inner) = draw(ui, input, self.buffer);
            let below = match (self.error, self.help) {
                (Some(error), _) => Some((Tone::Error, error)),
                (None, help) => help.map(|help| (Tone::Info, help)),
            };
            if let Some((tone, words)) = below {
                if self.show_note {
                    note(ui, pal, tone, words);
                }
                paint::describe(&response, |node| {
                    node.set_description(words);
                    if tone == Tone::Error {
                        node.set_invalid(accesskit::Invalid::True);
                    }
                });
            }
            (response, inner)
        })
        .inner
    }
}

/// Puts the cursor in this field with all of its text selected, so that typing replaces it. For a
/// name that is about to be changed.
pub fn select_all(field: &Response, text: &str) {
    let mut state = egui::text_edit::TextEditState::load(&field.ctx, field.id).unwrap_or_default();
    let end = egui::text::CCursor::new(text.chars().count());
    let all = egui::text::CCursorRange::two(egui::text::CCursor::default(), end);
    state.cursor.set_char_range(Some(all));
    state.store(&field.ctx, field.id);
    field.request_focus();
}

/// Enter was pressed in this field. The cursor stays in it, for the next entry or to correct this
/// one, and a question that opens now gives it back.
pub fn submitted(ui: &Ui, field: &Response) -> bool {
    let entered = field.lost_focus() && ui.input(|input| input.key_pressed(Key::Enter));
    if entered {
        field.request_focus();
    }
    entered
}

/// The box and the text edit of every field.
struct Input<'a> {
    id: Option<Id>,
    name: &'a str,
    hint: &'a str,
    height: f32,
    font: f32,
    mono: bool,
    secret: bool,
    limit: Option<usize>,
    wrong: bool,
    margin: Margin,
    /// Without one it neither looks like a box nor shows where the focus is.
    boxed: bool,
}

impl Input<'_> {
    fn show(self, ui: &mut Ui, pal: &Palette, buffer: &mut String) -> Response {
        let family = if self.mono {
            mono()
        } else {
            FontFamily::Proportional
        };
        let font = FontId::new(self.font, family);
        // A text edit is as tall as its line and whole pixels around it, which differs between
        // fonts. The box takes the exact height, and the text edit sits in the middle of it.
        let line = ui.fonts_mut(|fonts| fonts.row_height(&font));
        let line = line + ui.spacing().extra_text_line_spacing;
        let around = ((self.height - line) / 2.0).floor().max(0.0);
        let margin = Margin {
            top: around as i8,
            bottom: around as i8,
            ..self.margin
        };
        let (_, rect) = ui.allocate_space(vec2(ui.available_width(), self.height));
        let middle = Rect::from_center_size(rect.center(), vec2(rect.width(), line + 2.0 * around));
        // As egui lays it out, but with room for every emoji.
        let mut lay_out = |ui: &Ui, typed: &dyn TextBuffer, _: f32| {
            let mut job = LayoutJob {
                break_on_newline: false,
                keep_trailing_whitespace: true,
                ..Default::default()
            };
            let mut format = TextFormat::simple(font.clone(), pal.text_bright);
            format.line_height = Some(line);
            color_emoji::append(&mut job, typed.as_str(), 0.0, format);
            ui.painter().layout_job(job)
        };
        // In the font and the color that egui would give it.
        let hint = RichText::new(self.hint)
            .font(FontSelection::Default.resolve(ui.style()))
            .color(ui.visuals().weak_text_color());
        let mut edit = TextEdit::singleline(buffer)
            .hint_text(color_emoji::label(hint))
            .desired_width(f32::INFINITY)
            .vertical_align(Align::Center)
            .margin(margin)
            .password(self.secret)
            .font(font.clone())
            .text_color(pal.text_bright)
            // The box is painted here instead, to share its states with the other controls.
            .frame(egui::Frame::NONE.inner_margin(margin));
        if let Some(limit) = self.limit {
            edit = edit.char_limit(limit);
        }
        if let Some(id) = self.id {
            edit = edit.id(id);
        }
        // What is secret is hidden by the layout of egui.
        if !self.secret {
            edit = edit.layouter(&mut lay_out);
        }
        let below = ui.painter().add(egui::Shape::Noop);
        let mut response = ui.new_child(UiBuilder::new().max_rect(middle)).add(edit);
        response.rect = rect;
        paint::describe(&response, |node| {
            node.set_label(self.name);
            node.set_bounds(paint::bounds(rect));
        });
        layer::with(ui.ctx(), |stack, _| {
            stack.offer_focus(response.layer_id, response.id);
        });
        if !self.boxed {
            return response;
        }
        let hover = paint::Look::of(ui, &response).hover;
        let line = if self.wrong {
            pal.red
        } else {
            paint::input_edge(pal).lerp_to_gamma(pal.text_muted, hover)
        };
        ui.painter().set(below, paint::well(pal, rect, line));
        // A field shows where typing goes however it got focus.
        if response.has_focus() || paint::keyboard_focus(ui, &response) {
            paint::ring(ui, rect.expand(2.0), f32::from(CONTROL_RADIUS) + 2.0);
        }
        if response.gained_focus() && layer::by_keyboard(ui.ctx()) {
            response.scroll_to_me(None);
        }
        if response.changed() {
            // What depends on the text, such as its error, was drawn from what it was before.
            ui.ctx().request_repaint();
        }
        response
    }
}

/// Any other control of a form, with its name above it like that of a [`Field`]. The control still
/// has to say its name itself.
pub fn labelled<R>(ui: &mut Ui, pal: &Palette, label: &str, add: impl FnOnce(&mut Ui) -> R) -> R {
    ui.scope(|ui| {
        ui.spacing_mut().item_spacing.y = LABEL_GAP;
        field_label(ui, pal, label);
        add(ui)
    })
    .inner
}

/// A control beside a [`Field`], such as the button that uses it. It is level with the box, below the
/// line of the label.
pub fn beside_field<R>(ui: &mut Ui, add: impl FnOnce(&mut Ui) -> R) -> R {
    let font = paint::control_font(NEUTRAL_TEXT);
    let label = ui.fonts_mut(|fonts| fonts.row_height(&font));
    ui.vertical(|ui| {
        ui.spacing_mut().item_spacing.y = 0.0;
        ui.add_space(label + LABEL_GAP);
        add(ui)
    })
    .inner
}

/// A form field's label — the medium-weight caption sitting above an input.
pub fn field_label(ui: &mut Ui, pal: &Palette, label: &str) {
    ui.add(plain(strong(label, NEUTRAL_TEXT, pal.text_muted)));
}

/// A field that filters what is below it, with a button that empties it. `hint` is its name.
/// `changed()` is also true when the button was used.
pub fn search_field(ui: &mut Ui, pal: &Palette, buffer: &mut String, hint: &str) -> Response {
    let id = ui.make_persistent_id(("search", hint));
    search_field_with(ui, pal, buffer, hint, id)
}

/// The same with an id that its owner knows.
pub(super) fn search_field_with(
    ui: &mut Ui,
    pal: &Palette,
    buffer: &mut String,
    hint: &str,
    id: Id,
) -> Response {
    let input = Input {
        id: Some(id),
        name: hint,
        hint,
        height: 32.0,
        font: BUTTON_TEXT,
        mono: false,
        secret: false,
        limit: None,
        wrong: false,
        margin: Margin {
            left: 32,
            right: 32,
            top: 0,
            bottom: 0,
        },
        boxed: true,
    };
    let response = input.show(ui, pal, buffer);
    let rect = response.rect;
    let icon = Rect::from_center_size(pos2(rect.left() + 17.0, rect.center().y), Vec2::splat(16.0));
    icons::paint(ui, Icon::Search, icon, pal.text_dim);
    clearable(ui, pal, buffer, response, "Clear", 24.0)
}

/// A single action clears a search and leaves the cursor in it, ready for another query.
fn clearable(
    ui: &mut Ui,
    pal: &Palette,
    buffer: &mut String,
    mut response: Response,
    label: &str,
    side: f32,
) -> Response {
    paint::describe(&response, |node| {
        node.set_role(accesskit::Role::SearchInput);
    });
    let rect = response.rect;
    let corner = Rect::from_center_size(
        rect.right_center() - vec2(rect.height() / 2.0, 0.0),
        Vec2::splat(side),
    );
    // Always made, so that later widgets keep their ids when it comes and goes.
    let mut child = ui.new_child(UiBuilder::new().max_rect(corner));
    if !buffer.is_empty() {
        let clear = IconButton::new(Icon::Close, label)
            .kind(Kind::Ghost)
            .size(side)
            .show(&mut child, pal);
        if clear.clicked() {
            buffer.clear();
            response.mark_changed();
            response.request_focus();
        }
    }
    response
}

/// The field on top of a [`Sheet::finder`](super::Sheet::finder), 52 tall. It has no box and no
/// ring. The marked row shows the ring while typing. Tab can reach Clear search when there
/// is text. `secret` hides what is typed, like [`Field::secret`].
pub fn finder_field(
    ui: &mut Ui,
    pal: &Palette,
    buffer: &mut String,
    (name, hint): (&str, &str),
    secret: bool,
) -> Response {
    const ROOM: Margin = Margin {
        left: 46,
        right: 46,
        top: 0,
        bottom: 0,
    };
    let input = Input {
        id: Some(ui.make_persistent_id(("finder", name))),
        name,
        hint,
        height: 52.0,
        font: 15.0,
        mono: false,
        secret,
        limit: None,
        wrong: false,
        margin: ROOM,
        boxed: false,
    };
    let response = input.show(ui, pal, buffer);
    let left = response.rect.left_center() + vec2(26.0, 0.0);
    let icon = Rect::from_center_size(left, Vec2::splat(18.0));
    icons::paint(ui, Icon::Search, icon, pal.text_dim);
    clearable(ui, pal, buffer, response, "Clear search", 32.0)
}
