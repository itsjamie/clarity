//! What somebody wrote, with names, links and code in it. Conversations and rooms show the same.
//!
//! Text that follows on is laid out in one piece, whatever is in it. So it wraps like a paragraph,
//! and can be selected and copied across links, code and other messages. A link is a place on that
//! text where one can click. A button lies on a place that the text keeps free for it.

use egui::{
    CursorIcon, FontId, Frame, Galley, Id, Label, Margin, OpenUrl, Plugin, Rect, Response, Sense,
    Stroke, Ui, UiBuilder, Vec2, ViewportId, WidgetInfo, WidgetType,
    text::{LayoutJob, TextFormat},
    text_selection::LabelSelectionState,
    vec2,
};

use super::{
    Button, CopyButton, MESSAGE_LINE, Size, context_menu, describe, focus_ring, keyed, menu_item,
    message::{letters, name_letters},
    paint::{self, Look},
    place, tooltip,
};
use crate::{
    color_emoji,
    gifs::Gifs,
    icons::Icon,
    message_parts::{self, Part},
    theme::{CONTROL_RADIUS, Palette, mono},
};

/// Code between words, whose smaller letters stand on the same line as the others in a row as tall
/// as this and two more.
const CODE_LINE: f32 = MESSAGE_LINE - 2.0;
const BLOCK_LINE: f32 = 20.0;
/// With a button in it. Two of them below each other do not touch.
const BUTTON_LINE: f32 = 32.0;
/// Left and right of code, on its card, and of a button.
const PAD: f32 = 4.0;
/// Keeps the place of a button. No line ends within a single letter. This one also stays with the
/// space after it, or the next line would start with that.
const PLACE: char = '\u{a0}';

/// The words of a message.
pub struct Words<'a> {
    pub body: &'a str,
    /// An address on the server that it came from, and in the chat of a room the link to that room.
    pub server: &'a str,
    /// What somebody searched for. It stands out.
    pub found: Option<&'a str>,
    pub edited: bool,
    /// Shows GIFs as pictures. Without this they are buttons that open them.
    pub gifs: Option<&'a Gifs>,
}

/// What the words leave for their caller.
#[derive(Default)]
pub struct WordsOutput {
    /// The text, for a click on the message around it. Links are not in it.
    pub text: Option<Response>,
    /// The links and where they lead, for [`Self::menus`].
    pub links: Vec<(Response, String)>,
    /// The places of the GIFs, for a click with the right button.
    pub gifs: Vec<Response>,
    /// The link to a room or into a group whose button was pressed.
    pub join: Option<String>,
}

impl<'a> Words<'a> {
    /// Draws them in the width of `ui`, which is there for this message alone. `name_of` is for
    /// [`message_parts::parts`].
    pub fn show(
        &self,
        ui: &mut Ui,
        pal: &Palette,
        name_of: impl Fn(&str) -> Option<&'a str>,
    ) -> WordsOutput {
        let mut parts = message_parts::parts(self.body, self.server, name_of);
        if self.gifs.is_some() {
            around_gifs(&mut parts);
        }
        for at in 1..parts.len() {
            // A card begins on a line of its own anyway.
            if let [Part::Text(text), Part::Block(_)] = &mut parts[at - 1..=at] {
                *text = text.strip_suffix('\n').unwrap_or(text);
            }
        }
        // A picture has lines of its own, like a card with code.
        let block = |part: &Part| match part {
            Part::Block(_) => true,
            Part::Gif(_) => self.gifs.is_some(),
            _ => false,
        };
        let mut out = WordsOutput::default();
        keyed(ui, "words", |ui| {
            ui.spacing_mut().item_spacing = Vec2::ZERO;
            let mut last = None;
            let groups = parts.chunk_by(|one, next| !block(one) && !block(next));
            for (at, group) in groups.enumerate() {
                last = None;
                match group {
                    [Part::Gif(link)] if let Some(gifs) = self.gifs => {
                        out.gifs.push(gifs.show(ui, pal, at, link));
                    }
                    [Part::Block(_)] => self.block(ui, pal, group, &mut out),
                    // An empty line between two cards.
                    [Part::Text("")] => ui.add_space(MESSAGE_LINE),
                    _ => last = Some(self.flow(ui, pal, group, &mut out)),
                }
            }
            if self.edited {
                edited(ui, pal, last);
            }
        });
        out
    }

    /// Lines of code on a card.
    fn block(&self, ui: &mut Ui, pal: &Palette, code: &[Part], out: &mut WordsOutput) {
        let card = Frame::NONE
            .fill(pal.card)
            .stroke(Stroke::new(1.0, pal.border))
            .corner_radius(CONTROL_RADIUS)
            // Text above and below is less than half a line away. Further off, a selection of both
            // would be copied with an empty line between them.
            .inner_margin(Margin::symmetric(12, 5))
            .outer_margin(Margin::symmetric(0, 3));
        card.show(ui, |ui| {
            ui.set_min_size(vec2(ui.available_width(), BLOCK_LINE));
            self.flow(ui, pal, code, out);
        });
    }

    /// Text and what is in it, on as many lines as it needs. Returns where the last one is.
    fn flow(&self, ui: &mut Ui, pal: &Palette, parts: &[Part], out: &mut WordsOutput) -> Rect {
        let job = self.job(ui, pal, parts);
        // Buttons alone leave nothing to select or to read out.
        let words = !job.text.trim().is_empty();
        let label = Label::new(job).wrap().selectable(words);
        let (at, galley, label) = label.layout_in_ui(ui);
        let last = galley.rows[galley.rows.len() - 1].rect();
        let places = places(&galley, at.to_vec2());
        for (part, place) in &places {
            if let Part::Code(_) = parts[*part] {
                let size = vec2(place.width() + 2.0 * PAD, CODE_LINE);
                let card = Rect::from_center_size(place.center(), size);
                ui.painter().rect_filled(card, 4, pal.card);
            }
        }
        if words {
            let enabled = ui.is_enabled();
            label.widget_info(|| WidgetInfo::labeled(WidgetType::Label, enabled, galley.text()));
            if ui.is_rect_visible(label.rect) {
                let (color, line) = (pal.text, Stroke::NONE);
                LabelSelectionState::label_text_selection(ui, &label, at, galley, color, line);
            }
        }
        for rows in places.chunk_by(|one, next| one.0 == next.0) {
            let (part, place) = rows[0];
            let id = label.id.with(part);
            match &parts[part] {
                Part::Link { text, url } => {
                    let link = link(ui, pal, id, rows, text, url);
                    out.links.push((link, url.clone()));
                }
                Part::Room(url) | Part::Invitation(url) => {
                    let join = |ui: &mut Ui| join_button(&parts[part]).show(ui, pal);
                    let join = show_on(ui, id, place, &label, join);
                    if join.clicked() {
                        out.join = Some(url.clone());
                    }
                    out.links.push((join, url.clone()));
                }
                Part::ThisRoom(url) => {
                    show_on(ui, id, place, &label, |ui| invite(url).show(ui, pal));
                }
                Part::Gif(link) => {
                    let url = &link.to_string();
                    let open = |ui: &mut Ui| open_gif().hint(url).show(ui, pal);
                    let open = show_on(ui, id, place, &label, open);
                    if open.clicked() {
                        ui.ctx().open_url(OpenUrl::new_tab(url));
                    }
                }
                _ => {}
            }
        }
        out.text = Some(match out.text.take() {
            Some(text) => text.union(label),
            None => label,
        });
        last.translate(at.to_vec2())
    }

    fn job(&self, ui: &Ui, pal: &Palette, parts: &[Part]) -> LayoutJob {
        let mut job = LayoutJob::default();
        let large = message_parts::only_emoji(self.body);
        let mut padded = false;
        for (at, part) in parts.iter().enumerate() {
            let after_padded = padded;
            padded = matches!(
                part,
                Part::Code(_)
                    | Part::Room(_)
                    | Part::ThisRoom(_)
                    | Part::Invitation(_)
                    | Part::Gif(_)
            );
            let mut format = letters(pal);
            let mut line = MESSAGE_LINE;
            // A letter as wide as a button.
            let mut keep = |button: f32| {
                let width = button.min(ui.available_width());
                let unit = FontId::proportional(1.0);
                let unit = ui.fonts_mut(|fonts| fonts.glyph_width(&unit, PLACE));
                format.font_id.size = width / unit;
                line = BUTTON_LINE;
                PLACE.to_string()
            };
            let words = match part {
                Part::Text(text) => {
                    if large {
                        format.font_id.size = 32.0;
                        line = 40.0;
                    }
                    *text
                }
                Part::Person(name) => {
                    format = name_letters(pal);
                    &format!("@{name}")
                }
                Part::Link { text, .. } => {
                    format.color = pal.accent;
                    *text
                }
                Part::Code(text) | Part::Block(text) => {
                    format.font_id = FontId::new(13.0, mono());
                    format.color = pal.text_bright;
                    line = if padded { CODE_LINE } else { BLOCK_LINE };
                    *text
                }
                Part::Room(_) | Part::Invitation(_) => &keep(join_button(part).natural(ui)),
                Part::ThisRoom(url) => &keep(invite(url).natural(ui)),
                Part::Gif(_) => &keep(open_gif().natural(ui)),
            };
            format.line_height = Some(line + at as f32 * STEP);
            // At the start of a line there is room to the left already.
            let starts = job.text.is_empty() || job.text.ends_with('\n');
            let mut gap = match (padded || after_padded) && !starts {
                true => PAD,
                false => 0.0,
            };
            let mut add = |words: &str, format: TextFormat| {
                if !words.is_empty() {
                    color_emoji::append(&mut job, words, std::mem::take(&mut gap), format);
                }
            };
            let found = self.found.map(|term| message_parts::places(words, term));
            let mut done = 0;
            for place in found.unwrap_or_default() {
                add(&words[done..place.start], format.clone());
                let marked = TextFormat {
                    color: pal.text_bright,
                    background: pal.amber.gamma_multiply(0.36),
                    // Two marks above each other do not mix.
                    expand_bg: 0.0,
                    ..format.clone()
                };
                add(&words[place.clone()], marked);
                done = place.end;
            }
            add(&words[done..], format);
        }
        job
    }
}

impl WordsOutput {
    /// What a click with the right button on a link offers, with `more` below it. Call it every
    /// frame.
    pub fn menus(&self, ui: &mut Ui, pal: &Palette, mut more: impl FnMut(&mut Ui)) {
        for (link, url) in &self.links {
            context_menu(ui, pal, link, |ui| {
                if menu_item(ui, pal, Some(Icon::Copy), "Copy link").clicked() {
                    ui.ctx().copy_text(url.clone());
                }
                more(ui);
            });
        }
    }
}

/// A GIF has lines of its own, so the space around it goes.
fn around_gifs(parts: &mut Vec<Part>) {
    for at in 0..parts.len() {
        if !matches!(parts[at], Part::Gif(_)) {
            continue;
        }
        if let Some(Part::Text(text)) = at.checked_sub(1).map(|at| &mut parts[at]) {
            *text = text.trim_end();
        }
        if let Some(Part::Text(text)) = parts.get_mut(at + 1) {
            *text = text.trim_start();
        }
    }
    parts.retain(|part| !matches!(part, Part::Text("")));
}

/// A room opens at once. An invitation shows its group first.
fn join_button(part: &Part) -> Button<'static> {
    let button = match part {
        Part::Invitation(_) => Button::neutral("Open invitation").icon(Icon::People),
        _ => Button::neutral("Join room").icon(Icon::ShareScreen),
    };
    button.size(Size::Compact)
}

/// Whoever is in a room has nothing to join, but may want others to come. The key in the link is
/// never shown.
fn invite(link: &str) -> CopyButton<'_> {
    CopyButton::new("Copy invite link", link).size(Size::Compact)
}

fn open_gif() -> Button<'static> {
    let button = Button::neutral("Open GIF").icon(Icon::Gif);
    button.size(Size::Compact)
}

/// Draws a button on the `place` that `text` keeps for it.
fn show_on(
    ui: &mut Ui,
    id: Id,
    place: Rect,
    text: &Response,
    button: impl FnOnce(&mut Ui) -> Response,
) -> Response {
    let size = vec2(place.width(), Size::Compact.height());
    let place = Rect::from_center_size(place.center(), size);
    // The text would take a press on the button for the start of a selection.
    let below = ui.interact(place, id.with("below"), text.sense);
    describe(&below, |node| node.set_hidden());
    let place = UiBuilder::new().id(id).max_rect(place);
    button(&mut ui.new_child(place))
}

/// Says that a message was changed, after its `last` line of text or below everything. That is not
/// part of the text, because nobody wants to copy it.
fn edited(ui: &mut Ui, pal: &Palette, last: Option<Rect>) {
    const GAP: f32 = 6.0;
    let font = FontId::proportional(11.5);
    let note = paint::line(ui, "(edited)", font, pal.text_dim, f32::INFINITY);
    let size = vec2(note.size().x, MESSAGE_LINE);
    let beside = last.map(|line| {
        let corner = line.right_top() + vec2(GAP, 0.0);
        Rect::from_min_size(corner, vec2(size.x, line.height()))
    });
    let place = beside.filter(|place| place.right() <= ui.max_rect().right());
    let place = place.unwrap_or_else(|| ui.allocate_space(size).1);
    ui.put(place, Label::new(note).selectable(false));
}

/// egui forgets which part of a text a letter is from, but not how tall its line is. So the line of
/// each part is taller than the one before by this, which is too little to see. Counting letters
/// would not do, because words from right to left get more of them than they have.
const STEP: f32 = 1.0 / 65536.0;

/// Where the parts of a text are, with one box for every row that a part is on.
fn places(galley: &Galley, at: Vec2) -> Vec<(usize, Rect)> {
    let mut places = vec![];
    for row in &galley.rows {
        let part = |glyph: &egui::epaint::text::Glyph| (glyph.line_height.fract() / STEP) as usize;
        let parts = row.glyphs.chunk_by(|one, next| part(one) == part(next));
        places.extend(parts.map(|glyphs| {
            let across = glyphs[0].pos.x..=glyphs[glyphs.len() - 1].max_x();
            let place = Rect::from_x_y_ranges(across, 0.0..=row.size.y);
            (part(&glyphs[0]), place.translate(row.pos.to_vec2() + at))
        }));
    }
    places
}

/// The window in which the button is down on a link, until the pointer moves on and selects text.
/// egui shows the cursor for that from the start, so the hand has to come back at the end.
#[derive(Default)]
struct Pressed(Option<ViewportId>);

impl Plugin for Pressed {
    fn debug_name(&self) -> &'static str {
        "Clarity links"
    }

    fn on_end_pass(&mut self, ui: &mut Ui) {
        if self.0 == Some(ui.ctx().viewport_id()) {
            self.0 = None;
            ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
        }
    }
}

/// An address in a text that is already there, with a box for each of its `rows`.
fn link(
    ui: &mut Ui,
    pal: &Palette,
    id: Id,
    rows: &[(usize, Rect)],
    typed: &str,
    url: &str,
) -> Response {
    /// Every host fits in this.
    const LONGEST: usize = 300;
    let mut link = ui.interact(rows[0].1, id, place::clicks(ui));
    for (n, (_, row)) in rows.iter().enumerate().skip(1) {
        link |= ui.interact(*row, id.with(n), Sense::CLICK);
    }
    let enabled = ui.is_enabled();
    link.widget_info(|| WidgetInfo::labeled(WidgetType::Link, enabled, typed));
    describe(&link, |node| {
        node.set_url(url);
        let bare = |address: &str| address.trim_end_matches('/').to_ascii_lowercase();
        if bare(typed) != bare(url) {
            node.set_description(format!("Opens {url}"));
        }
    });
    if ui.is_rect_visible(link.rect) {
        let line = pal.accent.gamma_multiply(Look::of(ui, &link).hover);
        for (n, (_, row)) in rows.iter().enumerate() {
            let below = row.center().y + 6.5;
            ui.painter()
                .hline(row.x_range(), below, Stroke::new(1.0, line));
            // A ring stands out by 4. Those of two lines share the edge between them, or they would
            // run through the letters.
            let mut around = *row;
            around.min.y += if n > 0 { 3.0 } else { 0.0 };
            around.max.y -= if n + 1 < rows.len() { 3.0 } else { 0.0 };
            focus_ring(ui, around, 4.0, &link);
        }
    }
    let pressed = ui.ctx().plugin_or_default::<Pressed>();
    if link.is_pointer_button_down_on() {
        let window = ui.ctx().viewport_id();
        pressed.lock().0 = Some(window);
    }
    if link.clicked() {
        ui.ctx().open_url(OpenUrl::new_tab(url));
    }
    let leads = match url.get(..LONGEST) {
        Some(start) if start.len() < url.len() => &format!("{start}…"),
        _ => url,
    };
    tooltip(paint::finish(ui, link), pal, leads, None)
}

#[cfg(test)]
mod tests {
    use egui::{
        Color32, Event, Key, Modifiers, PointerButton, Pos2, accesskit::Role,
        epaint::text::ByteRangeExt as _, pos2, text::LayoutSection,
    };

    use super::{super::testing::Bench, *};

    const SERVER: &str = "https://clarity.example";
    const MARA: &str = "clr-ABCD-EFGH";
    const MAP: &str = "https://a.example/map";
    const ROOM: &str = "https://clarity.example/r/abc#key";
    const GIF: &str = "https://media.gifsnap.com/gifs/a.gif";

    /// A message that is `width` wide. Its state is the rooms that were joined.
    fn bench(body: &str, width: f32) -> Bench<Vec<String>> {
        shown(body, width, false)
    }

    fn shown(body: &str, width: f32, edited: bool) -> Bench<Vec<String>> {
        let body = body.to_owned();
        Bench::sized(vec2(width, 500.0), vec![], move |ui, joined| {
            let words = Words {
                body: &body,
                server: SERVER,
                found: None,
                edited,
                gifs: None,
            };
            let pal = &Palette::clarity();
            let name_of = |code: &str| (code == MARA).then_some("Mara");
            let out = words.show(ui, pal, name_of);
            out.menus(ui, pal, |_| {});
            joined.extend(out.join);
        })
    }

    /// The mouse is down there, and stays down.
    fn hold<S>(bench: &mut Bench<S>, at: Pos2) {
        bench.point_at(at);
        bench.step(vec![Event::PointerButton {
            pos: at,
            button: PointerButton::Primary,
            pressed: true,
            modifiers: Modifiers::NONE,
        }]);
    }

    #[test]
    fn a_link_opens_with_a_click_and_with_the_keyboard() {
        let mut bench = bench("See https://a.example/map, or not", 600.0);
        let place = bench.get_as(Role::Link, MAP).rect;
        // The words around it are only text.
        for beside in [place.left() - 4.0, place.right() + 4.0] {
            bench.click_at(pos2(beside, place.center().y));
        }
        assert!(bench.opened().is_empty() && bench.lines().is_empty());
        bench.click(MAP);
        assert_eq!(bench.opened(), [MAP]);
        bench.step(vec![]);
        assert_eq!(bench.cursor(), CursorIcon::PointingHand);
        let [(from, to)] = bench.lines()[..] else {
            panic!("{:?}", bench.lines())
        };
        assert!(place.contains(from) && place.contains(to) && from.x == place.left());
        bench.point_at(pos2(300.0, 300.0));
        assert!(bench.ring().is_none() && bench.lines().is_empty());
        bench.key(Key::Tab);
        assert_eq!(bench.focused(), MAP);
        assert!(bench.ring().is_some_and(|ring| ring.contains_rect(place)));
        bench.key(Key::Enter);
        assert_eq!(bench.opened(), [MAP, MAP]);
        bench.assert_all_named();
    }

    #[test]
    fn the_focus_rings_around_two_lines_of_a_link_share_an_edge() {
        let mut bench = bench("https://a.example/more-than-one-line-can-hold", 200.0);
        bench.key(Key::Tab);
        let [first, second] = bench.rings()[..] else {
            panic!("{:?}", bench.rings())
        };
        // Each is 2 thick, outside of its place.
        let apart = second.top() - first.bottom();
        assert!((apart - 2.0).abs() < 0.01, "{first} and {second}");
    }

    #[test]
    fn the_hand_stays_on_a_pressed_link_until_text_is_selected() {
        let mut bench = bench(&format!("See {MAP}"), 600.0);
        let at = bench.get_as(Role::Link, MAP).rect.center();
        hold(&mut bench, at);
        for _ in 0..3 {
            assert_eq!(bench.cursor(), CursorIcon::PointingHand);
            bench.step(vec![]);
        }
        bench.point_at(at + vec2(40.0, 0.0));
        assert_eq!(bench.cursor(), CursorIcon::Text);
    }

    #[test]
    fn a_link_shows_where_it_really_goes() {
        let real = |body: &str| {
            let mut bench = bench(body, 600.0);
            let link = bench.seen().find(|seen| seen.role == Role::Link).cloned();
            let link = link.expect("a link");
            bench.point_at(link.rect.center());
            bench.wait(1.0);
            bench.step(vec![]);
            let tip = bench.texts().pop().expect("a tooltip").0;
            bench.click_at(link.rect.center());
            assert!(bench.opened()[0].starts_with(tip.trim_end_matches('…')));
            (link.description, tip)
        };
        // Its second letter is not Latin.
        let (says, tip) = real("https://p\u{430}ypal.example/a");
        assert_eq!(tip, "https://xn--pypal-4ve.example/a");
        assert_eq!(says, Some(format!("Opens {tip}")));
        let (says, tip) = real("https://a.example/\u{430}");
        assert_eq!(tip, "https://a.example/%D0%B0");
        assert_eq!(says, Some(format!("Opens {tip}")));
        // Who reads the text of these knows it already.
        for body in ["HTTPS://A.example", MAP] {
            assert_eq!(real(body).0, None);
        }
        let long = format!("https://a.example/?{}", "b".repeat(2000));
        let (says, tip) = real(&long);
        assert_eq!((says, tip), (None, format!("{}…", &long[..300])));
    }

    #[test]
    fn the_menu_of_a_link_copies_its_address() {
        let link = "https://p\u{430}ypal.example/a";
        let mut bench = bench(&format!("Not {link}"), 600.0);
        bench.press_at(bench.get(link).rect.center(), PointerButton::Secondary);
        bench.click("Copy link");
        let real = Some("https://xn--pypal-4ve.example/a");
        assert_eq!(bench.copied(), real);
        assert!(bench.opened().is_empty());
        bench.step(vec![]);
        assert!(!bench.has("Copy link"));
        bench.focus(link);
        bench.keys(Modifiers::SHIFT, Key::F10);
        assert_eq!(bench.focused(), "Copy link");
    }

    #[test]
    fn text_is_selected_and_copied_across_everything() {
        let body = "Hi @clr-ABCD-EFGH, https://a.example/map says `a  b`.\n\
                    ```\nfn a() {\n\n    b()\n}\n```\nDone";
        let mut bench = bench(body, 600.0);
        assert_eq!(
            bench.copy(Pos2::ZERO, pos2(599.0, 499.0)),
            "Hi @Mara, https://a.example/map says a  b.\nfn a() {\n\n    b()\n}\nDone"
        );
        // Nobody wants to go there who only selects its letters.
        let link = bench.get(MAP).rect;
        let part = bench.copy(link.left_center() + vec2(1.0, 0.0), link.center());
        assert!(MAP.starts_with(part) && part.len() > 5, "{part:?}");
        assert!(bench.opened().is_empty());
    }

    #[test]
    fn a_selection_can_end_beside_a_short_line() {
        for long in ["A line that is longer", MAP, "`some code` and more"] {
            for edited in [false, true] {
                let mut bench = shown(&format!("{long}\nthan"), 600.0, edited);
                let beside = pos2(90.0, 1.5 * MESSAGE_LINE);
                let all = format!("{}\nthan", long.replace('`', ""));
                assert_eq!(bench.copy(pos2(1.0, 3.0), beside), all, "{edited}");
            }
        }
        let mut bench = bench(&format!("A line that is longer\nthan\n{ROOM}"), 600.0);
        let copied = bench.copy(pos2(1.0, 3.0), pos2(90.0, 1.5 * MESSAGE_LINE));
        assert_eq!(copied, "A line that is longer\nthan");
    }

    #[test]
    fn a_link_that_goes_on_in_the_next_line_is_one() {
        let address = format!("https://a.example/{}", "and-on-".repeat(12));
        let mut bench = bench(&format!("Look at {address} now"), 240.0);
        let links = bench.seen().filter(|seen| seen.role == Role::Link);
        assert_eq!(links.count(), 1);
        let place = bench.get(&address).rect;
        assert!(place.height() > 3.0 * MESSAGE_LINE);
        for line in 0..3 {
            let y = place.top() + (line as f32 + 0.5) * MESSAGE_LINE;
            bench.click_at(pos2(120.0, y));
            assert_eq!(bench.opened().len(), line + 1);
        }
        let lines = bench.lines();
        assert!(lines.len() >= 4, "{lines:?}");
        bench.key(Key::Tab);
        assert_eq!(bench.focused(), address);
        bench.key(Key::Tab);
        assert_eq!(bench.focused(), "");
        bench.assert_no_id_clash();
    }

    /// Some letters are drawn as one sign or as several, so nobody can count them.
    #[test]
    fn links_and_code_are_where_their_letters_are() {
        for before in [
            "",
            "`a` ",
            "\u{5e9}\u{5dc}\u{5d5}\u{5dd} \u{645}\u{631}\u{62d}\u{628}\u{627} ",
            "\u{1f1e8}\u{1f1e6}\u{1f468}\u{200d}\u{1f469}\u{200d}\u{1f467} office e\u{301} ",
            "\u{915}\u{94d}\u{937}\u{93f} ",
        ] {
            for scale in [1.0, 1.1, 1.25, 1.5, 2.0] {
                let mut bench = bench(&format!("{before}{MAP} `code`"), 600.0);
                bench.scale = scale;
                bench.step(vec![]);
                let shown = before.replace('`', "");
                let font = FontId::proportional(14.5);
                let width = |text: String| {
                    let color = Palette::clarity().text;
                    let fonts = |fonts: &mut egui::epaint::FontsView<'_>| {
                        fonts.layout_no_wrap(text, font.clone(), color).size().x
                    };
                    bench.ctx.fonts_mut(fonts)
                };
                let left = width(shown);
                let link = bench.get(MAP).rect;
                let off = link.left() - left;
                assert!((-2.0..12.0).contains(&off), "{before:?} {scale}: {off}");
                assert!((link.width() - width(MAP.into())).abs() < 2.0);
                let card = bench.boxes().pop().expect("the card of the code");
                assert!(card.rect.left() > link.right());
            }
        }
    }

    #[test]
    fn a_search_marks_its_words_in_text_names_links_and_code() {
        let words = Words {
            body: "a Mara @clr-ABCD-EFGH https://a.example/MARA `mara`",
            server: SERVER,
            found: Some("mara"),
            edited: false,
            gifs: None,
        };
        let bench = Bench::new(LayoutJob::default(), move |ui, job| {
            let parts = message_parts::parts(words.body, SERVER, |_| Some("Mara"));
            *job = words.job(ui, &Palette::clarity(), &parts);
        });
        let job = &bench.state;
        assert_eq!(job.text, "a Mara @Mara https://a.example/MARA mara");
        let marked = |part: &&LayoutSection| part.format.background != Color32::TRANSPARENT;
        let marked = job.sections.iter().filter(marked);
        let marked: Vec<_> = marked
            .map(|part| &job.text[part.byte_range.as_usize()])
            .collect();
        assert_eq!(marked, ["Mara", "Mara", "MARA", "mara"]);
    }

    #[test]
    fn a_room_is_joined_and_a_gif_is_opened_with_a_button() {
        let mut bench = bench(&format!("Here: {ROOM}\n{GIF}"), 600.0);
        assert!(!bench.names().iter().any(|name| name.contains("key")));
        bench.click("Join room");
        assert_eq!(bench.state, [ROOM]);
        bench.click("Open GIF");
        assert_eq!(bench.opened(), [GIF]);
        bench.press_at(
            bench.get("Join room").rect.center(),
            PointerButton::Secondary,
        );
        bench.click("Copy link");
        assert_eq!(bench.copied(), Some(ROOM));
        assert_eq!(bench.state.len(), 1);
    }

    #[test]
    fn an_invitation_is_opened_with_a_button_and_never_shows_its_code() {
        let link = "https://clarity.example/join#0b6e746969f748158a8602d8347f951b";
        let mut bench = bench(&format!("Come in: {link}"), 600.0);
        assert!(!bench.names().iter().any(|name| name.contains("0b6e")));
        bench.click("Open invitation");
        assert_eq!(bench.state, [link]);
    }

    /// The text lies below them.
    #[test]
    fn a_button_among_words_is_a_button_and_nothing_to_select() {
        let mut bench = bench(&format!("Here: {ROOM} and {GIF}"), 600.0);
        bench.assert_all_named();
        let join = bench.get("Join room").rect;
        assert_eq!(bench.copy(join.center(), pos2(599.0, 20.0)), "");
        bench.key(Key::Escape);
        bench.press_at(join.center(), PointerButton::Secondary);
        bench.key(Key::Escape);
        hold(&mut bench, join.center());
        assert_eq!(bench.cursor(), CursorIcon::PointingHand);
        for alone in [ROOM.to_owned(), format!("{ROOM} {GIF}")] {
            let bench = shown(&alone, 600.0, false);
            bench.assert_all_named();
            let words = bench.names().iter().any(|name| name.trim().is_empty());
            assert!(!words, "{:?}", bench.names());
        }
    }

    #[test]
    fn edited_stands_behind_the_last_line_or_below_it() {
        let place = |body: &str| {
            let bench = shown(body, 280.0, true);
            (
                bench.text("(edited)"),
                bench.ctx.globally_used_rect().bottom(),
            )
        };
        let (beside, bottom) = place("Short");
        assert!(beside.left() > 40.0 && bottom == MESSAGE_LINE, "{beside}");
        assert!((beside.center().y - MESSAGE_LINE / 2.0).abs() < 2.0);
        for body in ["Long enough to need all of the line", "```\nls\n```"] {
            let (below, bottom) = place(body);
            assert!(below.left() < 2.0 && below.top() > MESSAGE_LINE, "{below}");
            assert!((bottom - MESSAGE_LINE / 2.0 - below.center().y).abs() < 2.0);
        }
    }

    #[test]
    fn text_stands_beside_the_middle_of_a_button_in_every_line() {
        for (times, above, beside) in [(1, 0.0, true), (6, 1.0, false), (14, 2.0, true)] {
            let words = "Go on ".repeat(times);
            let bench = bench(&format!("{words}{ROOM}"), 300.0);
            // The lines above are no taller than others, even if there was no room for the button.
            let line = above * MESSAGE_LINE;
            let button = bench.get("Join room").rect;
            assert_eq!(button.center().y, line + BUTTON_LINE / 2.0, "{times}");
            assert_eq!(button.left() > 0.0, beside, "{times}");
            let words = format!("{words}{PLACE}");
            let [button, text] = ["Join room", &words].map(|words| bench.text(words).bottom());
            let apart = (button - text).abs();
            assert!(!beside || apart < 1.5, "{times}: {button} {text}");
        }
    }

    /// Whoever sends a link must not choose which part of it others see.
    #[test]
    fn a_long_word_after_a_button_stays_in_its_column() {
        let path = "sign-in/index.html/session?from=start&quality=best&autoplay=no&list=evening";
        for button in [ROOM, GIF] {
            for between in [" ", " or ", ", with the notes that I wrote for all of us: "] {
                for width in [220.0, 316.0, 556.0, 580.0] {
                    let body = format!("Come: {button}{between}https://a.example/{path}");
                    let bench = bench(&body, width);
                    for (text, place, _) in bench.texts() {
                        let within = place.left() >= -1.0 && place.right() <= width + 1.0;
                        assert!(within, "{text:?} is at {place} in {width}");
                    }
                }
            }
        }
    }

    #[test]
    fn buttons_below_each_other_line_up_and_do_not_touch() {
        for body in [
            [ROOM; 3].join("\n"),
            format!("Two:\n{ROOM}\n{GIF}\nand more"),
            [ROOM; 7].join(" "),
        ] {
            let bench = bench(&body, 316.0);
            let buttons = bench.seen().filter(|seen| seen.role == Role::Button);
            let mut lines: Vec<Rect> = vec![];
            for button in buttons.map(|seen| seen.rect) {
                match lines.last() {
                    Some(line) if line.top() == button.top() => {}
                    _ => lines.push(button),
                }
            }
            assert!(lines.len() > 1, "{body:?} {lines:?}");
            for line in &lines {
                assert_eq!(line.left(), 0.0, "{body:?} {lines:?}");
            }
            for pair in lines.windows(2) {
                assert!(
                    pair[1].top() - pair[0].bottom() >= 4.0,
                    "{body:?} {lines:?}"
                );
            }
        }
    }

    #[test]
    fn a_few_emoji_are_large() {
        let height = |body: &str| bench(body, 600.0).text(body).height();
        let (alone, among) = (height("\u{1f389}"), height("a \u{1f389}"));
        assert!(alone > 1.5 * among, "{alone} {among}");
    }

    #[test]
    fn an_empty_line_before_a_block_stays() {
        let top = |before: &str| {
            let bench = bench(&format!("{before}```\nls\n```"), 600.0);
            bench.text("ls").top()
        };
        for before in ["a\n", "```\na\n```\n"] {
            let further = top(&format!("{before}\n")) - top(before);
            assert_eq!(further, MESSAGE_LINE, "{before:?}");
        }
    }

    #[test]
    fn code_stands_on_a_card_and_a_block_on_one_of_its_own() {
        let pal = Palette::clarity();
        let bench = bench("Run `cargo test` or\n```\nls\n```\n```\n```", 600.0);
        let cards = bench.boxes().into_iter();
        let cards: Vec<_> = cards.filter(|shape| shape.fill == pal.card).collect();
        let [code, block, empty] = &cards[..] else {
            panic!("{cards:?}")
        };
        assert_eq!(code.rect.height(), CODE_LINE);
        assert!(code.rect.width() < 120.0 && block.rect.width() > 580.0);
        assert!(code.rect.bottom() < block.rect.top());
        assert!(block.rect.contains_rect(bench.text("ls")));
        assert_eq!(empty.rect.height(), block.rect.height());
    }
}
