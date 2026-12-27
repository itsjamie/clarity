//! Placing things that need their own width before they can be drawn, and things that come and go.
//!
//! egui draws while it lays out, so a row of controls that ends at an edge or sits in the middle has
//! to know its width first. These helpers use the width from the last pass. When it was wrong they
//! ask for a second pass, and without any width they draw nothing yet, so nobody sees controls jump.
//! Controls keep their reading order, which `Layout::right_to_left` would turn around for the Tab
//! key.

use std::hash::Hash;

use egui::{
    Align, Id, Key, Layout, Modifiers, Rect, Response, Sense, TextWrapMode, Ui, UiBuilder,
    UiStackInfo, Vec2, accesskit, epaint::util::hash, pos2, vec2,
};

use super::{layer, paint, tools};

/// A part of the window with controls of its own, such as a row in a list or a tile. The controls
/// stay the same ones, with the focus and the menus they opened, whatever comes, goes or moves
/// around them. `push_id` does not promise that, because egui also counts what was drawn before.
/// Nothing else in `ui` may have this `key`.
///
/// A control that follows something optional in its row, such as a tag, needs one of its own too.
pub fn keyed<R>(ui: &mut Ui, key: impl egui::AsIdSalt, add: impl FnOnce(&mut Ui) -> R) -> R {
    let id = ui.id().with(key);
    ui.scope_builder(UiBuilder::new().id(id), add).inner
}

/// Draws `add`, a row of a long list, only while it is near the view. Further away it leaves the
/// space that it took last time, so that the list takes no longer to draw than a short one. `like`
/// is everything that this space depends on, apart from the width. The ids of all rows stay the same
/// when each is [`keyed`].
///
/// A screen reader knows only what is drawn, and gets all of it. A key that moves the focus finds
/// all of it, too, in the pass in which it is pressed. The row with the focus or an open menu stays.
pub fn near<R: Default>(ui: &mut Ui, like: impl Hash, add: impl FnOnce(&mut Ui) -> R) -> R {
    let ctx = ui.ctx().clone();
    let key = ui.id().with("near");
    let (width, scale) = (ui.available_width(), ctx.pixels_per_point());
    let like = hash((like, width.to_bits(), scale.to_bits()));
    let start = ui.cursor().min;
    // What it was like, and where it was drawn.
    let last: Option<(u64, Rect)> = ctx.data(|data| data.get_temp(key));
    if let Some((_, place)) = last.filter(|last| last.0 == like) {
        let view = ui.clip_rect();
        let around = view.expand2(vec2(0.0, view.height()));
        let needed = around.intersects(place.translate(start - place.min))
            || paint::moves_focus(ui)
            // Shift+Tab gives the focus only now to what the last pass drew.
            || layer::holds_open(ui, place)
            || ctx.accesskit_node_builder(ui.unique_id(), |_| ()).is_some();
        if !needed {
            ui.add_space(place.height());
            return R::default();
        }
    }
    let drawn = add(ui);
    let size = vec2(width, ui.cursor().top() - start.y);
    let place = Rect::from_min_size(start, size);
    ctx.data_mut(|data| data.insert_temp(key, (like, place)));
    drawn
}

/// Draws a control that can be off, with the id it is to have. It is the same control either way.
/// `Ui::add_enabled_ui` alone would make another one of it, and the focus would not know that this
/// one is still there.
pub(crate) fn on_or_off(
    ui: &mut Ui,
    on: bool,
    draw: impl FnOnce(&mut Ui, Id) -> Response,
) -> Response {
    let id = ui.next_auto_id();
    if on {
        draw(ui, id)
    } else {
        ui.add_enabled_ui(false, |ui| draw(ui, id)).inner
    }
}

/// `Ui::allocate_exact_size` for a control of [`on_or_off`] that is clicked.
pub(crate) fn allocate(ui: &mut Ui, id: Id, size: Vec2) -> (Rect, Response) {
    let (_, outer) = ui.allocate_space(size);
    let response = ui.interact(outer, id, clicks(ui));
    (ui.layout().align_size_within_rect(size, outer), response)
}

/// Marks the rows of a long list that Tab passes by.
const PASSED: &str = "clarity row without a stop";

/// A row of a long list, as [`list_row`] drew it.
pub struct ListRow<R> {
    pub response: Response,
    pub inner: R,
    /// Tab stops at its controls. Those that are drawn after it need this for [`one_stop`].
    pub inside: bool,
}

/// A row of a long list, such as a message, with controls of its own. Tab stops at one row of the
/// list, the one with `stop`, and at the controls in it while the keyboard is there. So whoever
/// comes back to the list comes to the row itself. The rest of them work for the pointer and
/// for a screen reader. The list decides which row that is, and moves it with the arrow keys. Ids
/// follow `key`, as in [`keyed`].
pub fn list_row<R>(
    ui: &mut Ui,
    key: impl egui::AsIdSalt,
    stop: bool,
    add: impl FnOnce(&mut Ui) -> R,
) -> ListRow<R> {
    let id = ui.id().with(key);
    // Before the row is drawn, because Tab takes the focus from it right then.
    let inside = stop && tools::keyboard_in(ui, id);
    let sense = if stop { Sense::click() } else { Sense::CLICK };
    let builder = UiBuilder::new().id(id).sense(sense);
    let builder = if inside {
        builder
    } else {
        builder.ui_stack_info(UiStackInfo::default().with_tag(PASSED))
    };
    let drawn = ui.scope_builder(builder, add);
    let rect = drawn.response.rect;
    // egui tells a screen reader about it before it is drawn, and so without its place.
    ui.ctx().accesskit_node_builder(id, |node| {
        node.set_bounds(accesskit::Rect {
            x0: rect.left().into(),
            y0: rect.top().into(),
            x1: rect.right().into(),
            y1: rect.bottom().into(),
        });
        node.add_action(accesskit::Action::Click);
    });
    ListRow {
        response: drawn.response,
        inner: drawn.inner,
        inside,
    }
}

/// One of several controls among which Tab stops only once, such as those of a toolbar. The arrow
/// keys lead to the others, see [`moves_to`].
pub fn one_stop<R>(ui: &mut Ui, stop: bool, add: impl FnOnce(&mut Ui) -> R) -> R {
    let builder = UiBuilder::new();
    let builder = if stop {
        builder
    } else {
        builder.ui_stack_info(UiStackInfo::default().with_tag(PASSED))
    };
    ui.scope_builder(builder, add).inner
}

/// For a control in `rect` that floats over what stands before it, such as a way to the end of a list.
/// Tab stops at it on the way on, but going back leads right to what it lies over.
pub fn passed_going_back<R>(ui: &mut Ui, rect: Rect, add: impl FnOnce(&mut Ui) -> R) -> R {
    let stop = !paint::tabbing_back(ui) || layer::focus_in(ui, rect);
    one_stop(ui, stop, add)
}

/// Takes the first of these keys that was pressed, for a control that has the focus, and returns
/// what stands beside it. The kit moves the focus nowhere then.
pub fn moves_to<T: Copy>(ui: &Ui, keys: &[(Key, T)]) -> Option<T> {
    let pressed = |key: Key| ui.input_mut(|input| input.consume_key(Modifiers::NONE, key));
    let (_, to) = keys.iter().find(|(key, _)| pressed(*key))?;
    keep_arrows(ui);
    Some(*to)
}

/// A control took an arrow key. Both the current layer and egui may already have queued
/// a focus move, even on the first key after Tab.
pub(super) fn keep_arrows(ui: &Ui) {
    layer::with(ui.ctx(), |stack, _| stack.keep_arrows());
    ui.memory_mut(|memory| memory.move_focus(egui::FocusDirection::None));
}

/// Whether Tab does not stop at what is drawn here.
pub(crate) fn is_passed(ui: &Ui) -> bool {
    ui.stack().iter().any(|part| part.tags().contains(PASSED))
}

/// What a control senses: clicks, and the focus unless it is in a row that Tab passes by.
pub(crate) fn clicks(ui: &Ui) -> Sense {
    if is_passed(ui) {
        Sense::CLICK
    } else {
        Sense::click()
    }
}

/// Something a control draws inside itself, kept until its place is known.
pub(crate) type Add<'a> = Box<dyn FnOnce(&mut Ui) + 'a>;

/// Draws `add` as one row in `bounds`, left to right and centered vertically, against the edge or
/// middle that `align` names. Does not take space in `ui`. Returns where the row belongs, also when
/// this pass only measured it. A row with nothing in it has no width and belongs at that edge.
pub(crate) fn row<R>(
    ui: &mut Ui,
    bounds: Rect,
    align: Align,
    add: impl FnOnce(&mut Ui) -> R,
) -> (R, Rect) {
    let key = ui.next_auto_id().with("row width");
    let last: Option<f32> = ui.data(|data| data.get_temp(key));
    let width = last.unwrap_or(0.0);
    let unknown = width == 0.0 && align != Align::Min;
    let start = |width: f32| {
        let left = match align {
            Align::Min => bounds.left(),
            Align::Center => bounds.center().x - width / 2.0,
            Align::Max => bounds.right() - width,
        };
        left.max(bounds.left())
    };
    // Inside its bounds even now, because focus may already move to something in it.
    let left = if unknown { bounds.left() } else { start(width) };
    // The whole width stays available, or a control that grew would be cut to the old one.
    let mut child = ui.new_child(
        UiBuilder::new()
            .max_rect(Rect::from_min_size(pos2(left, bounds.top()), bounds.size()))
            .layout(Layout::left_to_right(Align::Center)),
    );
    if unknown {
        child.set_opacity(0.0);
    }
    let inner = add(&mut child);
    // As tall as `bounds` or its tallest control, because egui counts the space a row centers in.
    let used = child.min_rect();
    let width = if used.width() < 1.0 {
        0.0
    } else {
        used.width()
    };
    if last.is_none_or(|last| (last - width).abs() > 0.5) {
        ui.data_mut(|data| data.insert_temp(key, width));
        if align != Align::Min {
            ui.ctx().request_discard("Clarity: a row changed its width");
            ui.ctx().request_repaint();
        }
    }
    let place = Rect::from_min_size(pos2(start(width), used.top()), vec2(width, used.height()));
    (inner, place)
}

/// A line with something at its end. `leading` gets what `trailing` and the gap before it leave of
/// `bounds`. It is drawn first and Tab reaches it first. Does not take space in `ui`.
pub(crate) fn split<L, T>(
    ui: &mut Ui,
    bounds: Rect,
    gap: f32,
    leading: impl FnOnce(&mut Ui, Rect) -> L,
    trailing: impl FnOnce(&mut Ui) -> T,
) -> (L, T) {
    // From the last pass. `row` asks for another one when it was wrong.
    let key = ui.next_auto_id().with("trailing width");
    let reserved = ui.data(|data| data.get_temp::<f32>(key)).unwrap_or(0.0);
    let gap = if reserved > 0.0 { gap } else { 0.0 };
    let end = (bounds.right() - reserved - gap).max(bounds.left());
    let first = leading(ui, bounds.with_max_x(end));
    let (second, used) = row(ui, bounds, Align::Max, trailing);
    if (used.width() - reserved).abs() > 0.5 {
        ui.data_mut(|data| data.insert_temp(key, used.width()));
    }
    (first, second)
}

/// [`split`] for two groups of controls, each left to right with its middle on one line. Text on the
/// left is cut before it meets a control on the right.
pub(crate) fn ends<L, T>(
    ui: &mut Ui,
    bounds: Rect,
    leading: impl FnOnce(&mut Ui) -> L,
    trailing: impl FnOnce(&mut Ui) -> T,
) -> (L, T) {
    let first = |ui: &mut Ui, left: Rect| {
        let layout = Layout::left_to_right(Align::Center);
        let mut child = ui.new_child(UiBuilder::new().max_rect(left).layout(layout));
        child.spacing_mut().item_spacing.x = 8.0;
        child.style_mut().wrap_mode = Some(TextWrapMode::Truncate);
        child.shrink_clip_rect(left.expand2(vec2(6.0, 0.0)));
        leading(&mut child)
    };
    split(ui, bounds, 12.0, first, |ui| {
        ui.spacing_mut().item_spacing.x = 4.0;
        trailing(ui)
    })
}

/// Draws a column of this width in the middle of `bounds`, and takes all of `bounds`.
pub(crate) fn centered<R>(
    ui: &mut Ui,
    bounds: Rect,
    width: f32,
    add: impl FnOnce(&mut Ui) -> R,
) -> R {
    let (inner, height) = column(ui, bounds, width, add);
    let taken = Rect::from_min_size(
        bounds.min,
        Vec2::new(bounds.width(), bounds.height().max(height)),
    );
    ui.allocate_rect(taken, egui::Sense::hover());
    inner
}

/// The same without taking space in `ui`. Returns how high the column is.
pub(crate) fn column<R>(
    ui: &mut Ui,
    bounds: Rect,
    width: f32,
    add: impl FnOnce(&mut Ui) -> R,
) -> (R, f32) {
    let key = ui.next_auto_id().with("column height");
    let last: Option<f32> = ui.data(|data| data.get_temp(key));
    let height = last.unwrap_or(0.0);
    let top = (bounds.center().y - height / 2.0).max(bounds.top());
    let mut child = ui.new_child(
        UiBuilder::new()
            .max_rect(Rect::from_min_size(
                pos2(bounds.center().x - width / 2.0, top),
                vec2(width, bounds.bottom() - top),
            ))
            .layout(Layout::top_down(Align::Min)),
    );
    let inner = add(&mut child);
    let used = child.min_rect().height();
    if last.is_none_or(|last| (last - used).abs() > 0.5) {
        ui.data_mut(|data| data.insert_temp(key, used));
        ui.ctx()
            .request_discard("Clarity: a column changed its height");
        ui.ctx().request_repaint();
    }
    (inner, used)
}

/// Something at the bottom of `bounds` that is as tall as its content, such as the field below a
/// chat. Draw what goes in [`Foot::above`] first, because the keyboard follows the order of drawing.
pub(crate) struct Foot {
    key: egui::Id,
    bounds: Rect,
    height: f32,
}

impl Foot {
    pub fn new(ui: &Ui, bounds: Rect) -> Self {
        let key = ui.id().with("foot height");
        let height = ui.data(|data| data.get_temp(key)).unwrap_or(0.0);
        Self {
            key,
            bounds,
            height,
        }
    }

    /// The space that is left.
    pub fn above(&self) -> Rect {
        let bottom = (self.bounds.bottom() - self.height).max(self.bounds.top());
        self.bounds.with_max_y(bottom)
    }

    pub fn show<R>(self, ui: &mut Ui, add: impl FnOnce(&mut Ui) -> R) -> R {
        // All of the height stays available, or it could not grow.
        let rect = Rect::from_min_size(self.above().left_bottom(), self.bounds.size());
        let mut child = ui.new_child(
            UiBuilder::new()
                .id(self.key.with("foot"))
                .max_rect(rect)
                .layout(Layout::top_down(Align::Min)),
        );
        let inner = add(&mut child);
        let used = child.min_rect().height();
        if (used - self.height).abs() > 0.5 {
            ui.data_mut(|data| data.insert_temp(self.key, used));
            ui.ctx()
                .request_discard("Clarity: a foot changed its height");
            ui.ctx().request_repaint();
        }
        inner
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        icons::Icon,
        theme::Palette,
        ui::{Button, IconButton, menu, menu_item, testing::Bench},
    };
    use egui::{Key, Modifiers, TextEdit};

    #[test]
    fn a_row_keeps_the_focus_and_its_open_menu_when_rows_above_it_come_and_go() {
        let names = |names: &[&str]| names.iter().map(ToString::to_string).collect::<Vec<_>>();
        let mut bench = Bench::new(names(&["Mara", "Dan"]), |ui, people| {
            let pal = Palette::clarity();
            for name in people {
                keyed(ui, ("row", &name), |ui| {
                    Button::neutral(&format!("Call {name}")).show(ui, &pal);
                    let label = format!("More for {name}");
                    let more = IconButton::new(Icon::More, &label).show(ui, &pal);
                    menu(ui, &pal, &more, |ui| {
                        menu_item(ui, &pal, None, &format!("Remove {name}"));
                    });
                });
            }
        });
        bench.focus("Call Dan");
        for people in [&["Dan"][..], &["Priya", "Mara", "Dan"]] {
            bench.state = names(people);
            bench.step(vec![]);
            assert_eq!(bench.focused(), "Call Dan", "{people:?}");
        }
        bench.click("More for Dan");
        assert!(bench.has("Remove Dan"));
        bench.state = names(&["Dan"]);
        bench.step(vec![]);
        bench.step(vec![]);
        assert!(bench.has("Remove Dan"));
        bench.assert_no_id_clash();
    }

    #[test]
    fn a_row_far_out_of_view_leaves_its_space_until_somebody_needs_it() {
        const ROWS: usize = 100;
        /// Which rows were drawn, and how tall each is.
        type State = (Vec<usize>, f32);
        let rows = |ui: &mut Ui, (drawn, tall): &mut State| {
            drawn.clear();
            let list = egui::ScrollArea::vertical().auto_shrink(false);
            let list = list.show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 0.0;
                for i in 0..ROWS {
                    let row = |ui: &mut Ui| {
                        drawn.push(i);
                        ui.allocate_exact_size(vec2(20.0, *tall), Sense::click());
                    };
                    keyed(ui, i, |ui| near(ui, tall.to_bits(), row));
                }
            });
            assert_eq!(list.content_size.y, *tall * ROWS as f32);
        };
        let mut bench = Bench::sized(vec2(200.0, 100.0), (vec![], 20.0), rows);
        let list = pos2(100.0, 50.0);
        bench.step(vec![]);
        assert_eq!(bench.state.0.len(), ROWS, "for a screen reader");
        bench.ctx.disable_accesskit();
        // The view and as much above and below it.
        for (down, near) in [(0.0, 0..=10), (1010.0, 45..=60), (5000.0, 89..=99)] {
            bench.scroll(list, down);
            assert_eq!(bench.state.0, near.collect::<Vec<_>>());
        }
        bench.key(Key::Tab);
        assert_eq!(bench.state.0.len(), ROWS, "for the Tab key");
        // The one with the focus stays, however fast the others go by.
        bench.scroll(list, 5000.0);
        bench.scroll(list, -1010.0);
        let drawn = &bench.state.0;
        assert!(
            drawn[0] == 0 && drawn[1] > 30 && drawn.len() == 17,
            "{drawn:?}"
        );
        // How tall they were says nothing any more.
        bench.state.1 = 30.0;
        bench.step(vec![]);
        assert_eq!(bench.state.0.len(), ROWS);
    }

    #[test]
    fn keys_move_the_focus_to_rows_out_of_view_and_only_then_are_all_rows_drawn() {
        const ROWS: usize = 100;
        /// The view, as much above and below it, and the row with the focus.
        const FEW: usize = 15;
        #[derive(Default)]
        struct State {
            text: String,
            drawn: usize,
            focused: Option<usize>,
        }
        let mut bench = Bench::sized(vec2(200.0, 160.0), State::default(), |ui, state| {
            ui.add(TextEdit::multiline(&mut state.text).desired_rows(1));
            (state.drawn, state.focused) = (0, None);
            let list = egui::ScrollArea::vertical().auto_shrink(false);
            list.show(ui, |ui| {
                for i in 0..ROWS {
                    let row = |ui: &mut Ui| {
                        state.drawn += 1;
                        let row = Button::neutral("Row").show(ui, &Palette::clarity());
                        state.focused = state.focused.or(row.has_focus().then_some(i));
                    };
                    keyed(ui, i, |ui| near(ui, (), row));
                }
            });
        });
        // A screen reader would get all of them.
        bench.ctx.disable_accesskit();
        let list = pos2(100.0, 120.0);
        for (modifiers, key, to) in [
            (Modifiers::NONE, Key::Tab, None),
            (Modifiers::NONE, Key::Tab, Some(0)),
            (Modifiers::NONE, Key::Tab, Some(1)),
            (Modifiers::NONE, Key::ArrowDown, Some(2)),
            (Modifiers::NONE, Key::ArrowDown, Some(3)),
            (Modifiers::NONE, Key::ArrowUp, Some(2)),
            (Modifiers::SHIFT, Key::Tab, Some(1)),
        ] {
            // The row that has the focus is far away, and so is the one next to it.
            bench.scroll(list, if to.is_some() { 2000.0 } else { 0.0 });
            assert!(bench.state.drawn <= FEW, "{key:?} {to:?}");
            bench.keys(modifiers, key);
            bench.step(vec![]);
            assert_eq!(bench.state.focused, to, "{key:?}");
            for _ in 0..3 {
                bench.step(vec![]);
            }
            assert_eq!(bench.state.focused, to, "{key:?} a little later");
            assert!(bench.state.drawn <= FEW, "{key:?} {to:?}");
        }
        // While somebody writes, the arrows move the cursor.
        bench.click_at(pos2(50.0, 10.0));
        bench.write("ab");
        for key in [Key::ArrowLeft, Key::ArrowUp] {
            bench.key(key);
            assert!(bench.state.drawn <= FEW, "{key:?} {}", bench.state.drawn);
        }
    }

    #[test]
    fn tab_stops_at_one_row_of_a_long_list_and_the_others_work_all_the_same() {
        let mut bench = Bench::new(vec![], |ui, used: &mut Vec<usize>| {
            let pal = Palette::clarity();
            for i in 0..4 {
                let row = list_row(ui, i, i == 1, |ui| {
                    let label = format!("Reply to {i}");
                    Button::neutral(&label).show(ui, &pal).clicked()
                });
                ui.ctx().accesskit_node_builder(row.response.id, |node| {
                    node.set_label(format!("Message {i}"));
                });
                used.extend(row.inner.then_some(i));
            }
            Button::neutral("After").show(ui, &pal);
        });
        for stop in ["Message 1", "Reply to 1", "After"] {
            bench.key(Key::Tab);
            assert_eq!(bench.focused(), stop);
        }
        bench.click("Reply to 3");
        assert_eq!(bench.state, [3]);
        // A screen reader finds every row, in its place and with what is in it.
        for i in 0..4 {
            let row = bench.get(&format!("Message {i}"));
            let reply = bench.get(&format!("Reply to {i}"));
            assert!(row.control && row.rect.contains_rect(reply.rect), "{row:?}");
        }
    }
}
