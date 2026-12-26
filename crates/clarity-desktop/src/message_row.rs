//! One message in the history: who, when, what, and what one can do with it.
use super::{
    emoji::name_of,
    reactions::{Shown as Reaction, TOO_MANY, full, why, word},
    view::Here,
    words,
};
pub(super) use crate::ui::{MESSAGE_EDGE as EDGE, MESSAGE_TEXT as TEXT};
use crate::{
    dates,
    groups::worth_retrying,
    icons::{self, Icon},
    message_parts::copyable,
    names::Author,
    theme::Palette,
    ui::{
        Button, ChipLook, IconButton, MESSAGE_AVATAR as AVATAR, MESSAGE_BYLINE as BYLINE,
        MESSAGE_LINE as LINE, MESSAGE_PAD as PAD, MenuItem, Presence, Size, Tone, Words,
        WordsOutput, avatar_with, chip, close_layer, context_menu, describe, emoji_button,
        focus_ring, hover_tools, ignore_second_press, keyed, link, list_row, menu, menu_danger,
        menu_item, menu_separator, message_name, note, one_stop, open_menu, plain, shows_tools,
        skeleton_fill, surface, text, toggle_picker, tooltip, tooltip_with,
    },
};
use clarity_protocol::{ChannelMessage, GroupError};
use egui::{
    Align, Color32, CornerRadius, Id, Layout, PointerButton, Pos2, Rect, Response, Sense, Shape,
    Ui, UiBuilder, Vec2, accesskit, pos2, vec2,
};

/// The widest text, which is about 78 characters.
pub(super) const MEASURE: f32 = 580.0;

/// How far a message is, and whether it wants something from the reader.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Standing {
    Plain,
    Mentioned,
    /// Its text is in a field.
    Editing,
    /// On its way to the server, or back out of the history.
    Fading,
    /// On its way for so long that it needs a word.
    Slow,
    Failed,
}

/// What a message answers.
pub(super) enum Quote<'a> {
    Of {
        author: &'a str,
        said: &'a str,
        /// The original is in the list, so the quote leads there.
        loaded: bool,
    },
    Gone,
}

pub(super) struct Line<'a> {
    /// Its message or nonce, for the ids of everything in it.
    pub key: &'a str,
    pub author: &'a str,
    pub stamp: u64,
    /// Shows who wrote it. The next ones by the same person follow without.
    pub first: bool,
    pub quote: Option<Quote<'a>>,
    /// None while something else stands in its place.
    pub body: Option<&'a str>,
    /// What its file is, if that is all it says. Only for assistive technology.
    pub file: Option<&'a str>,
    pub edited: bool,
    pub standing: Standing,
    /// The words that were searched for.
    pub found: Option<&'a str>,
    /// Tab stops here. One message of the list has it, and those that wait for the user.
    pub stop: bool,
    /// The reader was just brought here.
    pub lit: bool,
}

pub(super) struct Shown<R> {
    /// The whole row together with its text, for a click with the right button.
    pub row: Response,
    /// The name and picture, if they open a card.
    pub person: Option<Response>,
    /// The quote was used.
    pub to_original: bool,
    pub words: WordsOutput,
    pub inner: R,
    /// How tall the part at its top is that has nothing to click at the end of the line.
    pub free: f32,
    /// Tab stops at what belongs to it.
    pub inside: bool,
}

pub(super) fn id(list: Id, key: &str) -> Id {
    list.with(("message", key))
}

impl Line<'_> {
    /// Draws the message, and `add` below its text. That learns whether the pointer or the keyboard
    /// is at the message.
    pub fn show<R>(
        &self,
        ui: &mut Ui,
        here: Here,
        add: impl FnOnce(&mut Ui, bool) -> R,
    ) -> Shown<R> {
        let back = ui.painter().add(Shape::Noop);
        let drawn = list_row(ui, ("message", self.key), self.stop, |ui| {
            if matches!(self.standing, Standing::Fading | Standing::Slow) {
                ui.set_opacity(0.55);
            }
            ui.spacing_mut().item_spacing = Vec2::ZERO;
            let row = ui.response();
            let place = ui.max_rect();
            let left = place.left() + TEXT;
            let column = place
                .with_min_x(left)
                .with_max_x((left + MEASURE).min(place.right() - EDGE).max(left + 40.0))
                .translate(vec2(0.0, PAD));
            let mut ui_text = ui.new_child(
                UiBuilder::new()
                    .max_rect(column)
                    .layout(Layout::top_down(Align::Min)),
            );
            let to_original = match &self.quote {
                Some(quote) => quoted(&mut ui_text, here, quote),
                None => false,
            };
            let top = ui_text.cursor().top();
            let person = if self.first {
                self.byline(&mut ui_text, here)
            } else {
                None
            };
            let person = self.margin(ui, here, &row, top, person);
            let words = self.body.map(|body| {
                let words = Words {
                    body,
                    server: here.server,
                    found: self.found,
                    edited: self.edited,
                    gifs: here.gifs,
                };
                let name_of = |code: &str| here.names.mentioned(here.group, code);
                words.show(&mut ui_text, here.pal, name_of)
            });
            let near = shows_tools(ui, &row);
            let inner = add(&mut ui_text, near);
            let bottom = ui_text.min_rect().bottom().max(top + LINE) + PAD;
            ui.allocate_rect(place.with_max_y(bottom), Sense::hover());
            (person, to_original, words.unwrap_or_default(), inner)
        });
        let (person, to_original, mut words, inner) = drawn.inner;
        let mut row = drawn.response;
        let over = self.standing == Standing::Editing || shows_tools(ui, &row);
        ui.painter()
            .set(back, self.background(here, row.rect, over));
        focus_ring(ui, row.rect.shrink(4.0), 8.0, &row);
        if row.gained_focus() && !row.is_pointer_button_down_on() {
            row.scroll_to_me(None);
        }
        self.describe(ui, here, row.id);
        if let Some(text) = words.text.take() {
            row = row.union(text);
        }
        let named = self.first && self.quote.is_none();
        Shown {
            row,
            person,
            to_original,
            words,
            inner,
            free: if named { 20.0 } else { PAD },
            inside: drawn.inside,
        }
    }

    fn author<'h>(&self, here: Here<'h>) -> Author<'h>
    where
        Self: 'h,
    {
        here.names.author(here.group, self.author)
    }

    /// The name and the time. Returns the name if it opens a card.
    fn byline(&self, ui: &mut Ui, here: Here) -> Option<Response> {
        const TIME: f32 = 70.0;
        let Author { name, former } = here.names.author(here.group, self.author);
        let members = &here.group.members;
        let known = members.iter().any(|member| member.code == self.author);
        ui.spacing_mut().interact_size.y = BYLINE;
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 8.0;
            let words = message_name(name, here.pal);
            let person = ui.scope(|ui| {
                ui.set_max_width(ui.available_width() - TIME);
                if known {
                    let says = format!("Profile of {name}");
                    return Some(link(ui, here.pal, words, &says));
                }
                let label = ui.add(plain(words).truncate());
                if former {
                    tooltip(label, here.pal, self.author, None);
                }
                None
            });
            let when = match self.standing {
                Standing::Slow => "Sending…".into(),
                _ => dates::clock(super::view::message_time(self.stamp)),
            };
            let when = ui.add(plain(text(when, 11.5, here.pal.text_dim)));
            if let Some(whole) = dates::moment(self.stamp) {
                tooltip(when, here.pal, &whole, None);
            }
            person.inner
        })
        .inner
    }

    /// What stands left of the text: a picture, or the time while the pointer is on the row.
    fn margin(
        &self,
        ui: &mut Ui,
        here: Here,
        row: &Response,
        top: f32,
        person: Option<Response>,
    ) -> Option<Response> {
        let left = ui.max_rect().left() + EDGE;
        let square = Rect::from_min_size(pos2(left, top + 2.0), Vec2::splat(AVATAR));
        if self.first {
            let name = here.names.author(here.group, self.author).name;
            let mut corner = ui.new_child(UiBuilder::new().max_rect(square));
            let picture = avatar_with(&mut corner, here.pal, AVATAR, name, Presence::None);
            // The name beside it says the same.
            describe(&picture, |node| node.set_hidden());
            let person = person?;
            let picture = ui.interact(square, person.id.with("picture"), Sense::CLICK);
            describe(&picture, |node| node.set_hidden());
            return Some(person.union(picture));
        }
        let line = Rect::from_min_size(pos2(left, top), vec2(AVATAR, LINE));
        if self.standing == Standing::Slow {
            let clock = Rect::from_center_size(line.center(), Vec2::splat(12.0));
            icons::paint(ui, Icon::Clock, clock, here.pal.text_dim);
        } else if shows_tools(ui, row) {
            let when = dates::clock(super::view::message_time(self.stamp));
            let font = egui::FontId::proportional(11.5);
            let align = egui::Align2::CENTER_CENTER;
            ui.painter()
                .text(line.center(), align, when, font, here.pal.text_dim);
        }
        None
    }

    fn background(&self, here: Here, rect: Rect, over: bool) -> Shape {
        let wash = if self.lit {
            here.pal.accent_wash
        } else if self.standing == Standing::Mentioned {
            here.pal
                .amber
                .gamma_multiply(if over { 0.13 } else { 0.09 })
        } else if over {
            Color32::from_white_alpha(7)
        } else {
            return Shape::Noop;
        };
        let fill = Shape::rect_filled(rect, CornerRadius::ZERO, wash);
        if self.standing != Standing::Mentioned {
            return fill;
        }
        let bar = rect.with_max_x(rect.left() + 2.0);
        let bar = Shape::rect_filled(bar, CornerRadius::ZERO, here.pal.amber);
        Shape::Vec(vec![fill, bar])
    }

    /// One name for the whole message, so that going from one to the next reads the conversation.
    fn describe(&self, ui: &Ui, here: Here, id: Id) {
        // This runs while egui is locked, so it must not ask egui for anything.
        ui.ctx().accesskit_node_builder(id, |node| {
            let author = self.author(here).name;
            let when = dates::clock(super::view::message_time(self.stamp));
            let mut name = format!("{author}, {when}");
            match self.standing {
                Standing::Plain => {}
                Standing::Mentioned => name += ", mentioned you",
                Standing::Editing => name += ", being edited",
                Standing::Fading | Standing::Slow => name += ", sending",
                Standing::Failed => name += ", not sent",
            }
            if let Some(body) = self.body.or(self.file) {
                name = format!("{name}: {}", words::line(&here, body));
            }
            node.set_role(accesskit::Role::ListItem);
            node.set_label(name);
        });
    }
}

/// Stands in for the messages until they are here, in the places where they will be. The last one
/// ends `foot` above the bottom. If `stop`, the keyboard can wait there for the newest message.
pub(super) fn placeholders(ui: &mut Ui, pal: &Palette, foot: f32, stop: bool) -> Response {
    const APART: f32 = 16.0;
    /// How much of each line is filled, from the last message up. Uneven lengths read as text.
    const MESSAGES: [&[f32]; 5] = [&[0.52], &[0.94, 0.36], &[0.3], &[0.74], &[0.88, 0.6]];
    let size = ui.available_size_before_wrap();
    let sense = match stop {
        true => Sense::focusable_noninteractive(),
        false => Sense::hover(),
    };
    let (rect, response) = ui.allocate_exact_size(size, sense);
    response.widget_info(|| {
        egui::WidgetInfo::labeled(egui::WidgetType::ProgressIndicator, true, "Loading")
    });
    let fill = skeleton_fill(ui, pal);
    let left = rect.left() + TEXT;
    let width = (rect.right() - EDGE - left).min(MEASURE);
    let bar = |top: f32, height: f32, width: f32| {
        let place = Rect::from_min_size(pos2(left, top + (height - 10.0) / 2.0), vec2(width, 10.0));
        ui.painter().rect_filled(place, 5, fill);
    };
    let mut bottom = rect.bottom() - foot;
    for (above, said) in MESSAGES.into_iter().enumerate() {
        let mut top = bottom - 2.0 * PAD - BYLINE - said.len() as f32 * LINE;
        if top < rect.top() + APART {
            break;
        }
        if above == 0 {
            let newest = rect.with_min_y(top).with_max_y(bottom);
            focus_ring(ui, newest.shrink(4.0), 8.0, &response);
        }
        bottom = top - APART;
        top += PAD;
        let square = pos2(rect.left() + EDGE, top + 2.0);
        let square = Rect::from_min_size(square, Vec2::splat(AVATAR));
        ui.painter()
            .rect_filled(square, crate::theme::CONTROL_RADIUS, fill);
        bar(top, BYLINE, 96.0_f32.min(width));
        for (i, filled) in said.iter().enumerate() {
            let line = top + BYLINE + i as f32 * LINE;
            bar(line, LINE, filled * width);
        }
    }
    response
}

/// One quiet line above the message. True when it was used.
fn quoted(ui: &mut Ui, here: Here, quote: &Quote) -> bool {
    const HEIGHT: f32 = 20.0;
    ui.spacing_mut().interact_size.y = HEIGHT;
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 6.0;
        icons::show(ui, Icon::Reply, 12.0, here.pal.text_dim);
        let quiet = |said: String| text(said, 12.5, here.pal.text_muted);
        match quote {
            Quote::Gone => {
                ui.add(plain(quiet("The original message is gone".into())));
                false
            }
            Quote::Of {
                author,
                said,
                loaded,
            } => {
                let author = here.names.author(here.group, author).name;
                let line = format!("In reply to {author}: {}", words::line(&here, said));
                if *loaded {
                    let quote = link(ui, here.pal, quiet(line.clone()), &line);
                    describe(&quote, |node| node.set_description("Show the original"));
                    return quote.clicked();
                }
                ui.add(plain(quiet(line)).truncate());
                false
            }
        }
    })
    .inner
}

/// The line between two days, above the first new message, or both in one.
pub(super) fn divider(ui: &mut Ui, here: Here, day: Option<&str>, new: bool) {
    const HEIGHT: f32 = 36.0;
    let size = vec2(ui.available_width(), HEIGHT);
    let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
    let middle = rect.center().y;
    let line = rect.shrink2(vec2(EDGE, 0.0)).x_range();
    let color = if new { here.pal.red } else { here.pal.border };
    ui.painter()
        .hline(line, middle, egui::Stroke::new(1.0, color));
    let label = |words: &str, color: Color32, at: f32, align: Align| {
        let font = egui::FontId::new(11.5, crate::theme::medium());
        let galley = ui.painter().layout_no_wrap(words.into(), font, color);
        let size = galley.size() + vec2(16.0, 0.0);
        let left = match align {
            Align::Center => at - size.x / 2.0,
            _ => at - size.x,
        };
        let place = Rect::from_min_size(pos2(left, middle - size.y / 2.0), size);
        let below = surface(ui, here.pal);
        ui.painter().rect_filled(place, CornerRadius::ZERO, below);
        ui.painter()
            .galley(place.min + vec2(8.0, 0.0), galley, color);
        let node = ui.interact(place, ui.id().with(("divider", words)), Sense::hover());
        node.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Label, true, words));
    };
    if let Some(day) = day {
        label(day, here.pal.text_dim, rect.center().x, Align::Center);
    }
    if new {
        label("New", here.pal.red, line.max + 8.0, Align::Max);
    }
}

/// The emoji under one message, and what this reader may do with them.
#[derive(Clone, Copy)]
pub(super) struct Under<'a> {
    pub message: &'a str,
    pub shown: &'a [Reaction<'a>],
    /// The server knows only the old five.
    pub few: bool,
    /// A press works now. An archive has none, see [`Can`].
    pub takes: bool,
    /// The panel with every emoji.
    pub panel: Id,
}

/// What the open panel with every emoji is for.
#[derive(Clone)]
pub(super) struct Offer {
    pub message: String,
    /// The button that opened it, if that is still there.
    pub button: Option<Id>,
}

impl Under<'_> {
    fn add(&self, ui: &mut Ui, pal: &Palette, side: f32) -> Response {
        let full = full(self.shown);
        let label = if full { TOO_MANY } else { "Add reaction" };
        let button = IconButton::new(Icon::AddReaction, label).size(side);
        button.enabled(self.takes && !full).show(ui, pal)
    }

    /// The same as a button that opens the panel.
    fn offer(&self, ui: &mut Ui, pal: &Palette, side: f32) {
        let button = self.add(ui, pal, side);
        if button.clicked() {
            self.toggle(&button, Some(button.id), button.rect);
        }
    }

    fn toggle(&self, trigger: &Response, button: Option<Id>, at: Rect) {
        if toggle_picker(self.panel, trigger, at) {
            let message = self.message.to_owned();
            let offer = Offer { message, button };
            let ctx = &trigger.ctx;
            ctx.data_mut(|data| data.insert_temp(self.panel, offer));
        }
    }
}

/// What the reactions of a message leave for the rest of the frame.
#[derive(Default)]
pub(super) struct Below {
    pub act: Option<Act>,
    /// The chip where the keyboard was is gone.
    pub lost: bool,
}

/// The chips under a message. A press adds yours or takes it back. `near` says that the pointer or
/// the keyboard is at the message.
pub(super) fn reactions(ui: &mut Ui, here: Here, under: &Under, can: Can, near: bool) -> Below {
    const HEIGHT: f32 = 26.0;
    let mut below = Below::default();
    let held = under.panel.with("chip with the keyboard");
    let focused = ui.memory(|memory| memory.focused());
    let was = ui.data(|data| data.get_temp::<(String, Id)>(held));
    // Until it is drawn again.
    below.lost = was.is_some_and(|(message, id)| message == under.message && focused == Some(id));
    if under.shown.is_empty() {
        return below;
    }
    ui.add_space(4.0);
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = Vec2::splat(4.0);
        for one in under.shown {
            let who = one.who(|code| here.names.author(here.group, code).name);
            let look = ChipLook {
                on: one.mine,
                waits: one.pending,
                still: can.archive,
                off: !(can.archive || under.takes),
            };
            let words = format!("{} {}", one.emoji, one.count());
            let chip = chip(ui, here.pal, one.emoji, (&words, &one.name(&who)), look);
            // Tab takes the focus away in the moment the chip is drawn. It is not lost then.
            if focused == Some(chip.id) || chip.has_focus() {
                let at = (under.message.to_owned(), chip.id);
                ui.data_mut(|data| data.insert_temp(held, at));
                below.lost = false;
            }
            if chip.clicked() {
                below.act = Some(Act::React(one.emoji.to_owned()));
            }
            if !who.is_empty() {
                tooltip_with(chip, here.pal, one.emoji, &who);
            }
        }
        if can.archive {
            return;
        }
        // It always has its place, so that nothing moves under the pointer.
        let id = ui.id().with("add");
        let (_, place) = ui.allocate_space(Vec2::splat(HEIGHT));
        if near {
            let place = UiBuilder::new().max_rect(place).id(id);
            under.offer(&mut ui.new_child(place), here.pal, HEIGHT);
        }
    });
    below
}

/// Says that the server did not take a reaction, and why.
pub(super) fn refused(ui: &mut Ui, here: Here, error: GroupError) -> Option<(Act, bool)> {
    ui.add_space(4.0);
    let words = format!("Your reaction wasn't saved. {}", why(error));
    note(ui, here.pal, Tone::Error, &words);
    ui.add_space(6.0);
    let mut act = None;
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 4.0;
        let button = |label| Button::neutral(label).size(Size::Compact);
        if worth_retrying(error) {
            let again = button("Try again").show(ui, here.pal);
            act = again.clicked().then(|| (Act::Retry, again.has_focus()));
        }
        let ok = button("OK").kind(crate::ui::Kind::Ghost).show(ui, here.pal);
        if ok.clicked() {
            act = Some((Act::Forget, ok.has_focus()));
        }
    });
    ui.add_space(4.0);
    if act.is_some() {
        // Something else comes to this place, such as the reactions of the next message.
        ignore_second_press(ui.ctx());
    }
    act
}

/// What somebody wants to do with a message.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Act {
    /// Add this emoji, or take it back.
    React(String),
    /// What was pressed goes to the server once more.
    Retry,
    /// The user has read why a reaction went back.
    Forget,
    Reply,
    Edit,
    Delete,
}

/// What can be done with a message now.
#[derive(Clone, Copy)]
pub(super) struct Can {
    /// Nobody can ever answer it again.
    pub archive: bool,
    /// The server knows this version of it, so it can get replies.
    pub answer: bool,
    /// It is your own.
    pub change: bool,
    /// Nothing else is being edited.
    pub edit: bool,
}

/// The toolbar over a message, and the same behind the right button, Shift+F10 and Enter. On a link
/// in its text the way to copy it comes first.
pub(super) fn tools(
    ui: &mut Ui,
    here: Here,
    (row, inside, free): (&Response, bool, f32),
    words: &WordsOutput,
    message: &ChannelMessage,
    (can, under): (Can, Option<&Under>),
) -> Option<Act> {
    const SIDE: f32 = 28.0;
    let mut act = None;
    let mut corner = None;
    one_stop(ui, inside, |ui| {
        hover_tools(ui, here.pal, row, free, |ui| {
            let small = |icon, label| IconButton::new(icon, label).size(SIDE);
            if let Some(under) = under {
                act = quick(ui, here, under, SIDE);
                under.offer(ui, here.pal, SIDE);
            }
            if !can.archive {
                let reply = small(Icon::Reply, "Reply").enabled(can.answer);
                if reply.show(ui, here.pal).clicked() {
                    act = Some(Act::Reply);
                }
            }
            let more = small(Icon::More, "More actions").show(ui, here.pal);
            menu(ui, here.pal, &more, |ui| {
                act = act
                    .take()
                    .or(commands(ui, here, message, (can, under), &mut corner));
            });
        });
    });
    // A screen reader clicks without the mouse, and so does Enter.
    if row.clicked() && !row.clicked_by(PointerButton::Primary) {
        open_menu(row);
    }
    let mut all = |ui: &mut Ui| {
        act = act
            .take()
            .or(commands(ui, here, message, (can, under), &mut corner));
    };
    context_menu(ui, here.pal, row, &mut all);
    for gif in &words.gifs {
        context_menu(ui, here.pal, gif, &mut all);
    }
    words.menus(ui, here.pal, |ui| {
        menu_separator(ui, here.pal);
        all(ui);
    });
    if let (Some(corner), Some(under)) = (corner, under) {
        under.toggle(row, None, Rect::from_pos(corner));
    }
    act
}

/// Everything that can be done with a message. `corner` is where the menu was that asked for the
/// panel with every emoji.
fn commands(
    ui: &mut Ui,
    here: Here,
    message: &ChannelMessage,
    (can, under): (Can, Option<&Under>),
    corner: &mut Option<Pos2>,
) -> Option<Act> {
    let mut act = None;
    if let Some(under) = under {
        ui.horizontal(|ui| {
            const SIDE: f32 = 32.0;
            ui.spacing_mut().item_spacing.x = 4.0;
            act = quick(ui, here, under, SIDE);
            let add = under.add(ui, here.pal, SIDE);
            if add.clicked() {
                let area = egui::AreaState::load(ui.ctx(), ui.layer_id().id);
                *corner = Some(area.map_or(add.rect.min, |area| area.rect().min));
            }
            if add.clicked() || act.is_some() {
                close_layer(ui);
            }
        });
        menu_separator(ui, here.pal);
    }
    if can.answer && menu_item(ui, here.pal, Some(Icon::Reply), "Reply").clicked() {
        act = Some(Act::Reply);
    }
    act.or(changes(ui, here, message, can))
}

/// The ones that the user wants within reach. Yours are pressed.
fn quick(ui: &mut Ui, here: Here, under: &Under, side: f32) -> Option<Act> {
    let full = full(under.shown);
    let mut chosen = None;
    let quick = here.hand.quick.iter();
    for emoji in quick.filter(|emoji| !under.few || word(emoji).is_some()) {
        let there = under.shown.iter().find(|one| one.emoji == *emoji);
        let mine = there.is_some_and(|one| one.mine);
        let room = there.is_some() || !full;
        let name = match room {
            true => name_of(emoji),
            false => format!("{}. {TOO_MANY}", name_of(emoji)),
        };
        let button = |ui: &mut Ui| emoji_button(ui, here.pal, side, emoji, &name, mine).clicked();
        let takes = under.takes && room;
        if keyed(ui, *emoji, |ui| ui.add_enabled_ui(takes, button).inner) {
            chosen = Some(Act::React((*emoji).to_owned()));
        }
    }
    chosen
}

fn changes(ui: &mut Ui, here: Here, message: &ChannelMessage, can: Can) -> Option<Act> {
    let mut act = None;
    let (gifs, words) = copyable(&message.body);
    if words && menu_item(ui, here.pal, Some(Icon::Copy), "Copy text").clicked() {
        let said = here.names.mentions(here.group, &message.body);
        ui.ctx().copy_text(said.into_owned());
    }
    if !gifs.is_empty() && menu_item(ui, here.pal, Some(Icon::Link), "Copy link").clicked() {
        ui.ctx().copy_text(gifs.join("\n"));
    }
    if can.change {
        let edit = MenuItem::new("Edit").icon(Icon::Pencil).enabled(can.edit);
        if edit.show(ui, here.pal).clicked() {
            act = Some(Act::Edit);
        }
        menu_separator(ui, here.pal);
        if menu_danger(ui, here.pal, Some(Icon::Trash), "Delete").clicked() {
            act = Some(Act::Delete);
        }
    }
    act
}
