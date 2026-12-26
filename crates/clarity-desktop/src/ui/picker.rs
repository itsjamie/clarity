//! A panel to search and pick from: emoji, GIFs.
//!
//! ```ignore
//! let picker = Picker::new("GIFs").writes(message_field, message_box);
//! let picked = picker.show(ui, pal, &button, |panel| {
//!     if panel.search("Search GIFs", &mut text) {
//!         // Enter in the search.
//!     }
//!     let mut picked = None;
//!     panel.list(&text, &cells, height, |ui, grid| {
//!         for index in grid.drawn() {
//!             let tile = grid.cell(ui, index);
//!             tile.widget_info(|| WidgetInfo::labeled(WidgetType::Button, true, name(index)));
//!             // Paint it in `tile.rect`.
//!             if tile.clicked() {
//!                 picked = Some(index);
//!             }
//!         }
//!     });
//!     panel.foot(|ui| ui.label("From here"));
//!     if picked.is_some() {
//!         panel.close();
//!     }
//!     picked
//! });
//! ```
//!
//! Whatever somebody types goes to the search. Down leads from there into the list, the arrow keys,
//! Home, End, Page Up and Page Down move in it, and Up from its first line leads back. Esc empties
//! the search and then closes. The search has the focus from the start.

use egui::{
    Align, AsIdSalt, Event, Id, Key, Layout, Modifiers, Pos2, Rangef, Rect, Response, ScrollArea,
    Sense, Stroke, Ui, UiBuilder, Vec2, accesskit,
    text::{CCursor, CCursorRange},
    text_edit::TextEditState,
    vec2,
};

use super::{
    button::describe_trigger,
    field,
    layer::{self, Kind, Via},
    menu::{self, Float},
    paint,
};
use crate::theme::Palette;

const WIDTH: f32 = 352.0;
const HEIGHT: f32 = 400.0;
/// Below this the rows around the list leave too little of it.
const LEAST: f32 = 300.0;
const PAD: f32 = 12.0;
/// What the list has for its cells. The scroll bar is beside it.
pub const PICKER_WIDTH: f32 = 320.0;
const FOOT: f32 = 44.0;
/// What stays in view above a cell that the keyboard goes to, such as the heading of its section.
const ABOVE: f32 = 36.0;
const BELOW: f32 = 8.0;

/// Where a panel is and what it is called. It is open while the stack of layers says so.
#[must_use = "call show"]
pub struct Picker<'a> {
    name: &'a str,
    writes: Option<(Id, Rect)>,
    height: f32,
}

/// What a panel remembers between two frames.
#[derive(Clone, Copy, Debug, Default)]
struct Kept {
    /// Where it was opened. It stays there when its trigger moves on, because somebody else wrote.
    at: Option<Rect>,
    /// Which list the rest is about. Another one starts at its first cell.
    list: Option<Id>,
    /// The cell that had the focus last.
    cell: Option<usize>,
    offset: f32,
    view: f32,
}

impl<'a> Picker<'a> {
    /// `name` is what a screen reader calls it.
    pub fn new(name: &'a str) -> Self {
        Self {
            name,
            writes: None,
            height: HEIGHT,
        }
    }

    /// For a text: its field, which has the cursor again when the panel closes, and the box around
    /// it, which the panel never covers.
    pub fn writes(mut self, field: Id, around: Rect) -> Self {
        self.writes = Some((field, around));
        self
    }

    /// For the few that need less, such as a list without a search.
    pub fn height(mut self, height: f32) -> Self {
        self.height = height;
        self
    }

    /// The panel behind a button, which toggles it. Call it every frame.
    pub fn show<R>(
        self,
        ui: &mut Ui,
        pal: &Palette,
        trigger: &Response,
        add: impl FnOnce(&mut PickerPanel) -> R,
    ) -> Option<R> {
        describe_trigger(trigger, menu::is_open(trigger), accesskit::HasPopup::Dialog);
        menu::toggle(trigger, Kind::Popover);
        let id = menu::popup_id(trigger);
        if let Some((field, _)) = self.writes {
            let closed = trigger.clicked() && !menu::is_open(trigger);
            layer::with(ui.ctx(), |stack, _| stack.returns(id, field));
            if closed {
                ui.memory_mut(|memory| memory.request_focus(field));
            }
        }
        self.show_as(ui, pal, id, trigger.rect, add)
    }

    /// One that [`toggle_picker`] opens, because more than one thing does. `trigger` is where the
    /// button is that opened it, which is no place outside of it, or `Rect::NOTHING` when that is
    /// out of view. Call it every frame.
    pub fn show_as<R>(
        self,
        ui: &mut Ui,
        pal: &Palette,
        id: Id,
        trigger: Rect,
        add: impl FnOnce(&mut PickerPanel) -> R,
    ) -> Option<R> {
        let ctx = ui.ctx().clone();
        let (open, opens) = layer::with(&ctx, |s, _| (s.is_open(id), s.is_opening(id)));
        let mut kept = match (open, opens) {
            (false, _) => return None,
            (true, true) => Kept {
                at: ctx.data_mut(|data| data.remove_temp(place_of(id)).flatten()),
                ..Kept::default()
            },
            (true, false) => ctx.data(|data| data.get_temp(id)).unwrap_or_default(),
        };
        if !ui.is_enabled() {
            // Its owner still draws it, so say so.
            layer::with(&ctx, |stack, _| stack.close(id, Via::Pointer));
            return None;
        }
        let at = *kept.at.get_or_insert(trigger);
        let around = self.writes.map(|(_, around)| around);
        let place = place(menu::room(&ctx), at, trigger, around, self.height);
        let float = Float {
            id,
            over: ui.layer_id(),
            anchor: trigger,
            corner: place.min,
            width: WIDTH,
            pad: 0.0,
        };
        float.show(&ctx, pal, |ui| {
            // The size is known, so the pass that nobody sees draws the same as the next one.
            let room = Rect::from_min_size(ui.min_rect().min, place.size());
            ui.allocate_rect(room, Sense::hover());
            let mut inner = ui.new_child(UiBuilder::new().max_rect(room));
            let mut panel = PickerPanel {
                ui: &mut inner,
                pal,
                id,
                room,
                opens,
                writes: self.writes.is_some(),
                foot: false,
                list: room,
                go: None,
                scroll: None,
                kept,
                pointed: None,
            };
            let given = add(&mut panel);
            let kept = panel.kept;
            ctx.data_mut(|data| data.insert_temp(id, kept));
            paint::describe_layer(ui, |node| {
                node.set_role(accesskit::Role::Dialog);
                node.set_label(self.name);
            });
            given
        })
    }
}

fn place_of(id: Id) -> Id {
    id.with("place")
}

/// Opens the panel `id` at this place, or closes it. `trigger` was used for it and gets the focus
/// back. Returns whether it is open now.
pub fn toggle_picker(id: Id, trigger: &Response, at: Rect) -> bool {
    let ctx = &trigger.ctx;
    let open = layer::with(ctx, |stack, via| {
        let open = stack.is_open(id);
        stack.close(id, via);
        open
    });
    if !open {
        ctx.data_mut(|data| data.insert_temp(place_of(id), Some(at)));
        menu::open_as(id, trigger, Kind::Popover, paint::via(ctx));
    }
    !open
}

/// Beside the text field it is for, or else where it was opened. It would rather cover the place it
/// was opened from than be too low to find something in it, but it never covers the field.
fn place(window: Rect, at: Rect, now: Rect, field: Option<Rect>, height: f32) -> Rect {
    let anchor = match field {
        Some(field) => Rect::from_x_y_ranges(now.x_range(), field.y_range()),
        None => at,
    };
    let room = menu::beside(window, anchor);
    let least = if field.is_some() { 0.0 } else { LEAST };
    let height = height.min(room.max(least)).min(window.height());
    let size = vec2(WIDTH, height);
    Rect::from_min_size(menu::place(window, anchor, size), size)
}

/// Where the keyboard goes in the list that is drawn next.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Go {
    /// To what somebody sees first.
    In,
    To(usize),
}

/// The inside of an open [`Picker`], from top to bottom: the search, whatever else its owner puts
/// there, the list and the foot.
pub struct PickerPanel<'u> {
    /// For what stands between the search and the list.
    pub ui: &'u mut Ui,
    pal: &'u Palette,
    id: Id,
    room: Rect,
    opens: bool,
    writes: bool,
    foot: bool,
    /// Where the list is.
    list: Rect,
    go: Option<Go>,
    scroll: Option<f32>,
    kept: Kept,
    pointed: Option<usize>,
}

impl PickerPanel<'_> {
    fn field(&self) -> Id {
        self.id.with("search")
    }

    /// Once, when it was just opened. What its owner keeps of it starts over then.
    pub fn opens(&self) -> bool {
        self.opens
    }

    /// Whether the cursor is in the search. Enter takes the first result then.
    pub fn searching(&self) -> bool {
        self.ui.memory(|memory| memory.has_focus(self.field()))
    }

    /// The cursor goes there, to the end of the text.
    pub fn to_search(&self) {
        let (ctx, id) = (self.ui.ctx(), self.field());
        let mut state = TextEditState::load(ctx, id).unwrap_or_default();
        // The field moves it back to the end of its text.
        let end = CCursorRange::one(CCursor::new(usize::MAX));
        state.cursor.set_char_range(Some(end));
        state.store(ctx, id);
        ctx.memory_mut(|memory| memory.request_focus(id));
    }

    /// The field on top. Returns whether Enter was pressed in it. `hint` is its name.
    pub fn search(&mut self, hint: &str, text: &mut String) -> bool {
        let id = self.field();
        let ctx = self.ui.ctx().clone();
        let escaped = layer::with(&ctx, |stack, _| stack.take_dismissed(self.id));
        if escaped {
            text.clear();
        }
        let area = self.ui.layer_id();
        let elsewhere = !ctx.text_edit_focused() && layer::with(&ctx, |s, _| s.is_top(area));
        if escaped || (elsewhere && self.ui.input(|input| input.events.iter().any(types))) {
            // Now, so that the field gets what is typed in this very frame.
            self.to_search();
        }
        let mut enter = false;
        if self.searching() {
            let plain = Modifiers::NONE;
            self.ui.input_mut(|input| {
                enter = input.events.iter().any(enters);
                input.count_and_consume_key(plain, Key::Enter);
                if input.consume_key(plain, Key::ArrowDown) {
                    self.go = Some(Go::In);
                }
            });
        }
        let place = Rect::from_min_size(
            self.room.min + Vec2::splat(PAD),
            vec2(WIDTH - 2.0 * PAD, 32.0),
        );
        let mut top = self.ui.new_child(UiBuilder::new().max_rect(place));
        field::search_field_with(&mut top, self.pal, text, hint, id);
        self.ui.advance_cursor_after_rect(place);
        let holds = !text.is_empty();
        layer::with(&ctx, |stack, _| stack.ask(self.id, holds));
        enter
    }

    /// There is a [`foot`](Self::foot) below the list. Say so before the list.
    pub fn has_foot(&mut self) {
        self.foot = true;
    }

    /// Scrolls the list that is drawn next. Tab stops at this `cell` then, because the end of a list
    /// may be too short to bring it to the top.
    pub fn scroll_to(&mut self, top: f32, cell: Option<usize>) {
        self.scroll = Some(top);
        self.kept.cell = cell;
    }

    /// The keyboard goes to where Tab stops in the list that is drawn next.
    pub fn go_in(&mut self) {
        self.go = Some(Go::In);
    }

    /// The keyboard goes to this cell of the list that is drawn next.
    pub fn go_to(&mut self, index: usize) {
        self.go = Some(Go::To(index));
    }

    /// The part of the list that was on screen last.
    pub fn view(&self) -> Rangef {
        let Kept { offset, view, .. } = self.kept;
        Rangef::new(offset, offset + view)
    }

    /// The cell under the pointer, or else the one with the focus.
    pub fn pointed(&self) -> Option<usize> {
        self.pointed
    }

    /// The list, in what the rest leaves of the height. `cells` are where its things lie, from its
    /// upper left corner and in the order to read them, and `height` is how tall all of it is.
    /// Another `key` is another list, which starts at its top. Draw only [`Grid::drawn`].
    pub fn list<R>(
        &mut self,
        key: impl AsIdSalt,
        cells: &[Rect],
        height: f32,
        draw: impl FnOnce(&mut Ui, &mut Grid) -> R,
    ) -> R {
        let list = self.id.with(key);
        if self.kept.list != Some(list) {
            self.kept.list = Some(list);
            if self.scroll.is_none() {
                self.scroll_to(0.0, None);
            }
        }
        let foot = if self.foot { FOOT } else { 0.0 };
        let place = Rect::from_min_max(
            self.ui.cursor().min.max(self.room.min) + vec2(PAD, 0.0),
            self.room.max - vec2(4.0, foot),
        );
        self.list = place;
        self.kept.view = place.height();
        self.move_in(list, cells);
        let most = (height - place.height()).max(0.0);
        let mut area = ScrollArea::vertical()
            .id_salt((self.id, "list"))
            .auto_shrink(false)
            .animated(false);
        if let Some(top) = self.scroll.take() {
            area = area.vertical_scroll_offset(top.clamp(0.0, most));
        }
        let mut inner = self.ui.new_child(UiBuilder::new().max_rect(place));
        let out = area.show_viewport(&mut inner, |ui, view| {
            ui.set_height(height);
            let mut grid = Grid {
                list,
                cells,
                origin: ui.min_rect().min,
                view: view.y_range(),
                stop: self.stop(cells, view.y_range()),
                focused: self.kept.cell.filter(|cell| has_focus(ui, list, *cell)),
                hovered: None,
            };
            let given = draw(ui, &mut grid);
            self.kept.cell = grid.focused.or(self.kept.cell);
            self.pointed = grid.hovered.or(grid.focused);
            given
        });
        self.kept.offset = out.state.offset.y;
        self.ui.advance_cursor_after_rect(place);
        out.inner
    }

    /// Where Tab stops in the list: at the cell that had the focus, or else at the first one that
    /// somebody sees.
    fn stop(&self, cells: &[Rect], view: Rangef) -> Option<usize> {
        let seen = |cell: &Rect| cell.top() >= view.min - 1.0 && cell.top() < view.max;
        let had = self
            .kept
            .cell
            .filter(|cell| cells.get(*cell).is_some_and(seen));
        had.or_else(|| cells.iter().position(seen))
            .or(cells.len().checked_sub(1))
    }

    /// Carries out the keys that move in the list, before it is drawn.
    fn move_in(&mut self, list: Id, cells: &[Rect]) {
        let ui = &*self.ui;
        let top = self.scroll.unwrap_or(self.kept.offset);
        let view = Rangef::new(top, top + self.kept.view);
        let from = self.kept.cell.filter(|cell| has_focus(ui, list, *cell));
        let to = match (self.go.take(), from) {
            (Some(Go::To(cell)), _) => Some(To::Cell(cell)),
            (Some(Go::In), _) => self.stop(cells, view).map(To::Cell),
            (None, None) => None,
            (None, Some(from)) => {
                let pressed =
                    |key: &Key| ui.input_mut(|input| input.consume_key(Modifiers::NONE, *key));
                KEYS.iter().find(|key| pressed(key)).map(|key| {
                    layer::with(ui.ctx(), |stack, _| stack.keep_arrows());
                    step(cells, from, *key, self.kept.view - ABOVE)
                })
            }
        };
        match to {
            Some(To::Cell(index)) if index < cells.len() => {
                let cell = cells[index];
                self.kept.cell = Some(index);
                let least = cell.bottom() - self.kept.view + BELOW;
                self.scroll = Some(top.max(least).min(cell.top() - ABOVE).max(0.0));
                ui.memory_mut(|memory| memory.request_focus(list.with(index)));
            }
            Some(To::Search) => self.to_search(),
            _ => {}
        }
    }

    /// Something in the place of the list while that is empty, such as why.
    pub fn instead<R>(&mut self, add: impl FnOnce(&mut Ui) -> R) -> R {
        let place = self.list.with_max_x(self.list.left() + PICKER_WIDTH);
        let place = place.shrink2(vec2(4.0, 12.0));
        add(&mut self.ui.new_child(UiBuilder::new().max_rect(place)))
    }

    /// One line below the list, always as tall. See [`has_foot`](Self::has_foot).
    pub fn foot<R>(&mut self, add: impl FnOnce(&mut Ui) -> R) -> R {
        let place = self.room.with_min_y(self.room.bottom() - FOOT);
        let line = Stroke::new(1.0, self.pal.border);
        self.ui.painter().hline(place.x_range(), place.top(), line);
        let across = Layout::left_to_right(Align::Center);
        let place = UiBuilder::new()
            .max_rect(place.shrink2(vec2(PAD, 0.0)))
            .layout(across);
        add(&mut self.ui.new_child(place))
    }

    /// Closes the panel, because something was picked. The second press of somebody who presses
    /// twice does nothing. After a key in a text it does, because that key is for the text.
    pub fn close(&self) {
        if !self.writes || paint::via(self.ui.ctx()) == Via::Pointer {
            layer::ignore_second_press(self.ui.ctx());
        }
        layer::close_layer(self.ui);
    }
}

fn has_focus(ui: &Ui, list: Id, cell: usize) -> bool {
    ui.memory(|memory| memory.has_focus(list.with(cell)))
}

/// Whether this is something for the search. Space presses what has the focus.
fn types(event: &Event) -> bool {
    match event {
        Event::Text(text) => text != " ",
        Event::Paste(_) => true,
        Event::Key { key, pressed, .. } => *pressed && *key == Key::Backspace,
        _ => false,
    }
}

fn enters(event: &Event) -> bool {
    matches!(
        event,
        Event::Key {
            key: Key::Enter,
            pressed: true,
            repeat: false,
            ..
        }
    )
}

/// The cells of a list while it is drawn.
pub struct Grid<'c> {
    list: Id,
    cells: &'c [Rect],
    /// Where the list starts on screen.
    pub origin: Pos2,
    /// The part of the list that is on screen.
    pub view: Rangef,
    stop: Option<usize>,
    focused: Option<usize>,
    hovered: Option<usize>,
}

impl Grid<'_> {
    /// Which cells to draw: those in view, and the one with the focus.
    pub fn drawn(&self) -> Vec<usize> {
        let seen = |(index, cell): &(usize, &Rect)| {
            cell.y_range().intersects(self.view) || self.focused == Some(*index)
        };
        let seen = self.cells.iter().enumerate().filter(seen);
        seen.map(|(index, _)| index).collect()
    }

    /// The button of a cell. Its owner names it and paints it.
    pub fn cell(&mut self, ui: &mut Ui, index: usize) -> Response {
        let rect = self.cells[index].translate(self.origin.to_vec2());
        // Tab stops at one of them.
        let sense = if self.stop == Some(index) || self.focused == Some(index) {
            Sense::click()
        } else {
            Sense::CLICK
        };
        let response = ui.interact(rect, self.list.with(index), sense);
        if response.has_focus() {
            self.focused = Some(index);
        }
        if response.hovered() {
            if ui.input(|input| input.pointer.delta() != Vec2::ZERO) {
                // Now the pointer says what somebody looks at.
                layer::pointing(ui.ctx());
            }
            if paint::via(ui.ctx()) == Via::Pointer || self.focused.is_none() {
                self.hovered = Some(index);
            }
        }
        response
    }
}

const KEYS: [Key; 8] = [
    Key::ArrowLeft,
    Key::ArrowRight,
    Key::ArrowUp,
    Key::ArrowDown,
    Key::PageUp,
    Key::PageDown,
    Key::Home,
    Key::End,
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum To {
    Cell(usize),
    Search,
}

/// Where a key leads from a cell. Left and Right go along the line, and at its end on to the next
/// one. Up and Down go to whatever is closest that way, so columns of pictures with different heights
/// work as well as even lines. Page Up and Page Down go on by up to `page`.
fn step(cells: &[Rect], from: usize, key: Key, page: f32) -> To {
    let last = cells.len() - 1;
    To::Cell(match key {
        Key::ArrowLeft => beside(cells, from, -1.0).unwrap_or(from.saturating_sub(1)),
        Key::ArrowRight => beside(cells, from, 1.0).unwrap_or((from + 1).min(last)),
        Key::ArrowUp => match closest(cells, from, -1.0) {
            Some(above) => above,
            None => return To::Search,
        },
        Key::ArrowDown => closest(cells, from, 1.0).unwrap_or(from),
        Key::PageUp => turn(cells, from, -1.0, page),
        Key::PageDown => turn(cells, from, 1.0, page),
        Key::Home => 0,
        _ => last,
    })
}

/// The next one on the same line.
fn beside(cells: &[Rect], from: usize, way: f32) -> Option<usize> {
    let own = cells[from];
    best(cells, |cell| {
        let away = (cell.left() - own.left()) * way;
        let shared = own.y_range().intersection(cell.y_range()).span();
        (away > 0.0 && shared > 0.0).then_some(away - shared)
    })
}

/// The closest one above or below. Height counts more, so a short line is not skipped.
fn closest(cells: &[Rect], from: usize, way: f32) -> Option<usize> {
    let own = cells[from];
    best(cells, |cell| {
        let away = if way > 0.0 {
            cell.top() - own.bottom()
        } else {
            own.top() - cell.bottom()
        };
        let aside = (cell.center().x - own.center().x).abs();
        (away >= -0.01).then_some(away * 10.0 + aside)
    })
}

fn turn(cells: &[Rect], from: usize, way: f32, page: f32) -> usize {
    let mut at = from;
    while let Some(next) = closest(cells, at, way) {
        if at != from && (cells[next].top() - cells[from].top()).abs() > page {
            break;
        }
        at = next;
    }
    at
}

/// The one with the lowest score. Those without a score do not count.
fn best(cells: &[Rect], score: impl Fn(&Rect) -> Option<f32>) -> Option<usize> {
    let scores = cells.iter().enumerate();
    let scores = scores.filter_map(|(index, cell)| Some((index, score(cell)?)));
    scores
        .min_by(|a, b| a.1.total_cmp(&b.1))
        .map(|(index, _)| index)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::{Button, testing::Bench};
    use egui::{WidgetInfo, WidgetType, pos2};

    /// Lines of eight, and a short line at the end.
    fn squares(count: usize) -> Vec<Rect> {
        let at = |index: usize| {
            let corner = pos2((index % 8) as f32 * 40.0, (index / 8) as f32 * 40.0);
            Rect::from_min_size(corner, Vec2::splat(40.0))
        };
        (0..count).map(at).collect()
    }

    #[test]
    fn keys_move_along_the_lines_and_between_them() {
        let cells = squares(20);
        for (from, key, to) in [
            (0, Key::ArrowRight, To::Cell(1)),
            (7, Key::ArrowRight, To::Cell(8)),
            (8, Key::ArrowLeft, To::Cell(7)),
            (0, Key::ArrowLeft, To::Cell(0)),
            (19, Key::ArrowRight, To::Cell(19)),
            (3, Key::ArrowDown, To::Cell(11)),
            (15, Key::ArrowDown, To::Cell(19)),
            (19, Key::ArrowDown, To::Cell(19)),
            (19, Key::ArrowUp, To::Cell(11)),
            (3, Key::ArrowUp, To::Search),
            (11, Key::Home, To::Cell(0)),
            (3, Key::End, To::Cell(19)),
            (3, Key::PageDown, To::Cell(19)),
            (19, Key::PageUp, To::Cell(3)),
        ] {
            assert_eq!(step(&cells, from, key, 100.0), to, "{key:?} from {from}");
        }
    }

    #[test]
    fn keys_move_between_columns_of_pictures_with_different_heights() {
        let picture = |left, top, height| Rect::from_min_size(pos2(left, top), vec2(150.0, height));
        let cells = [
            picture(0.0, 0.0, 200.0),
            picture(160.0, 0.0, 80.0),
            picture(160.0, 90.0, 100.0),
            picture(0.0, 210.0, 50.0),
        ];
        for (from, key, to) in [
            // To the one that shares most of its line.
            (0, Key::ArrowRight, 2),
            (1, Key::ArrowLeft, 0),
            (1, Key::ArrowDown, 2),
            (2, Key::ArrowLeft, 0),
            (0, Key::ArrowDown, 3),
            (2, Key::ArrowDown, 3),
        ] {
            assert_eq!(
                step(&cells, from, key, 300.0),
                To::Cell(to),
                "{key:?} from {from}"
            );
        }
    }

    #[test]
    fn a_panel_stays_off_the_field_it_is_for_and_gets_lower_instead() {
        let window = Rect::from_min_size(Pos2::ZERO, vec2(940.0, 600.0)).shrink(8.0);
        let button = Rect::from_min_size(pos2(860.0, 520.0), Vec2::splat(32.0));
        let field = |top| Rect::from_min_max(pos2(300.0, top), pos2(900.0, 560.0));
        let at = |top| place(window, button, button, Some(field(top)), HEIGHT);
        assert_eq!(at(510.0).height(), HEIGHT);
        assert_eq!(at(510.0).bottom(), 506.0);
        assert_eq!(at(350.0).top(), 8.0, "a long text");
        assert_eq!(at(350.0).bottom(), 346.0);
        // Without a field there is room to find something, over the button if it has to be.
        let middle = Rect::from_center_size(window.center(), Vec2::splat(32.0));
        let over = place(window, middle, middle, None, HEIGHT);
        assert_eq!(over.height(), LEAST);
        assert!(window.contains_rect(over));
    }

    #[derive(Default)]
    struct Picks {
        text: String,
        picked: Vec<usize>,
        below: usize,
        moved: f32,
    }

    /// A button with a panel of 200 numbers, and something to press below the panel.
    fn bench() -> Bench<Picks> {
        Bench::new(Picks::default(), |ui, state: &mut Picks| {
            let pal = Palette::clarity();
            ui.add_space(20.0 + state.moved);
            let open = Button::neutral("Open").show(ui, &pal);
            for line in 0..8 {
                if Button::neutral(&format!("Below {line}"))
                    .show(ui, &pal)
                    .clicked()
                {
                    state.below += 1;
                }
            }
            let count = if state.text.is_empty() { 200 } else { 10 };
            let cells = squares(count);
            let picked = Picker::new("Numbers").show(ui, &pal, &open, |panel| {
                panel.has_foot();
                let enter = panel.search("Search numbers", &mut state.text);
                let mut picked = enter.then_some(0);
                let key = state.text.clone();
                let height = (count as f32 / 8.0).ceil() * 40.0;
                panel.list(key, &cells, height, |ui, grid| {
                    for index in grid.drawn() {
                        let cell = grid.cell(ui, index);
                        let name = format!("Number {index}");
                        cell.widget_info(|| WidgetInfo::labeled(WidgetType::Button, true, &name));
                        if cell.clicked() {
                            picked = Some(index);
                        }
                    }
                });
                let pointed = panel.pointed().map_or("Pick".into(), |i| format!("At {i}"));
                panel.foot(|ui| ui.label(pointed));
                if picked.is_some() {
                    panel.close();
                }
                picked
            });
            state.picked.extend(picked.flatten());
        })
    }

    #[test]
    fn typing_goes_to_the_search_and_the_keys_lead_through_the_list_and_back() {
        let mut bench = bench();
        bench.click("Open");
        assert_eq!(bench.focused(), "Search numbers", "also after a click");
        bench.key(Key::ArrowDown);
        assert_eq!(bench.focused(), "Number 0");
        assert!(bench.has("At 0"));
        for (key, name) in [
            (Key::ArrowRight, "Number 1"),
            (Key::ArrowDown, "Number 9"),
            (Key::End, "Number 199"),
            (Key::ArrowUp, "Number 191"),
            (Key::Home, "Number 0"),
            (Key::PageDown, "Number 48"),
        ] {
            bench.key(key);
            assert_eq!(bench.focused(), name);
            let cell = bench.get(name);
            assert_eq!(cell.visible, cell.rect, "{name} is in view");
        }
        // A letter counts where the focus was not.
        bench.write("se");
        assert_eq!(bench.focused(), "Search numbers");
        assert_eq!(bench.state.text, "se");
        bench.key(Key::ArrowDown);
        bench.key(Key::ArrowUp);
        assert_eq!(bench.focused(), "Search numbers", "up from the first line");
        bench.write("ven");
        assert_eq!(bench.state.text, "seven", "goes on at the end");
    }

    #[test]
    fn escape_empties_the_search_and_then_closes() {
        let mut bench = bench();
        bench.click("Open");
        bench.write("x");
        bench.key(Key::ArrowDown);
        bench.key(Key::Escape);
        assert_eq!(bench.state.text, "");
        assert_eq!(bench.focused(), "Search numbers");
        bench.key(Key::Escape);
        assert!(!bench.has("Search numbers"));
        assert_eq!(bench.focused(), "Open");
    }

    #[test]
    fn enter_takes_the_first_result_once() {
        let mut bench = bench();
        bench.click("Open");
        bench.write("x");
        for _ in 0..5 {
            bench.hold(Key::Enter);
        }
        assert_eq!(bench.state.picked, [0]);
        assert!(!bench.has("Search numbers"));
    }

    #[test]
    fn tab_stops_at_one_cell_only() {
        let mut bench = bench();
        bench.click("Open");
        bench.write("x");
        let mut stops = vec![];
        for _ in 0..4 {
            bench.key(Key::Tab);
            stops.push(bench.focused().to_owned());
        }
        assert_eq!(stops, ["Clear", "Number 0", "Search numbers", "Clear"]);
    }

    #[test]
    fn the_second_press_on_a_picked_cell_hits_nothing_below() {
        let mut bench = bench();
        bench.click("Open");
        let below = bench.get("Below 3").rect;
        let covered = |cell: &usize| {
            let name = format!("Number {cell}");
            bench.has(&name) && below.contains(bench.get(&name).rect.center())
        };
        let cell = (0..40).find(covered).expect("one lies over it");
        let at = bench.get(&format!("Number {cell}")).rect.center();
        bench.click_at(at);
        bench.click_at(at);
        assert_eq!(bench.state.picked, [cell]);
        assert_eq!(bench.state.below, 0);
        bench.wait(1.0);
        bench.click_at(at);
        assert_eq!(bench.state.below, 1);
    }

    #[test]
    fn it_stays_where_it_opened_when_its_button_moves() {
        let mut bench = bench();
        bench.click("Open");
        let before = bench.get("Numbers").rect;
        bench.state.moved = 30.0;
        bench.step(vec![]);
        assert_eq!(bench.get("Numbers").rect, before);
    }
}
