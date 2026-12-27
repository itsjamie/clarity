//! A list of people or emoji that fit the word being typed.

use egui::{
    Align2, Area, CornerRadius, FontId, Id, Order, Rect, Response, Sense, Ui, Vec2, WidgetInfo,
    WidgetType, accesskit, pos2, vec2,
};

use super::{
    avatar::{Presence, paint_person},
    layer,
    menu::{menu_heading, raised_frame},
    paint,
};
use crate::theme::{BUTTON_TEXT, CONTROL_RADIUS, NEUTRAL_TEXT, Palette};

/// Somebody or something a list offers.
pub struct Offer<'a> {
    /// The friend code or emoji, even when the list only shows a name.
    pub key: &'a str,
    pub name: &'a str,
    /// Stands in front of the name, where a person has a picture.
    pub emoji: Option<&'a str>,
    /// Quiet, after the name: what tells two people of that name apart.
    pub detail: Option<&'a str>,
}

/// What the pointer does in the list, with the place of the row.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pointed {
    /// It moved onto another row.
    Over(usize),
    Picked(usize),
}

/// Offers them right above `over`, the box that `field` is in. The cursor stays in the field, so
/// its owner reads the keys: Up and Down change `chosen`, Enter and Tab pick it, Esc closes. `title`
/// names the list.
pub fn suggest(
    ui: &Ui,
    pal: &Palette,
    field: &Response,
    over: Rect,
    title: &str,
    offers: &[Offer],
    chosen: usize,
) -> Option<Pointed> {
    const WIDTH: f32 = 300.0;
    const PAD: f32 = 5.0;
    const GAP: f32 = 6.0;
    let mut pointed = None;
    let mut current = None;
    Area::new(field.id.with("suggestions"))
        .order(Order::Foreground)
        // The default sense would make the list a stop for the Tab key.
        .sense(Sense::CLICK)
        .pivot(Align2::LEFT_BOTTOM)
        .fixed_pos(over.left_top() - vec2(0.0, GAP))
        .show(ui.ctx(), |ui| {
            raised_frame(pal, PAD).show(ui, |ui| {
                ui.set_width(WIDTH.min(over.width() - 2.0 * PAD));
                ui.spacing_mut().item_spacing.y = 0.0;
                menu_heading(ui, pal, title);
                for (place, offer) in offers.iter().enumerate() {
                    let row = row(ui, pal, offer, place == chosen);
                    if place == chosen {
                        current = Some(row.id);
                    }
                    // A screen reader can pick any suggestion without moving the pointer.
                    if row.clicked() {
                        layer::ignore_second_press(ui.ctx());
                        pointed = Some(Pointed::Picked(place));
                    } else if pointed.is_none()
                        && place != chosen
                        && row.contains_pointer()
                        && ui.input(|input| input.pointer.delta() != Vec2::ZERO)
                    {
                        pointed = Some(Pointed::Over(place));
                    }
                }
                paint::describe_layer(ui, |node| {
                    node.set_role(accesskit::Role::ListBox);
                    node.set_label(title);
                });
            });
        });
    if let Some(current) = current.map(|id: Id| id.accesskit_id()) {
        paint::describe(field, |node| node.set_active_descendant(current));
    }
    pointed
}

fn row(ui: &mut Ui, pal: &Palette, offer: &Offer, chosen: bool) -> Response {
    const HEIGHT: f32 = 36.0;
    const AVATAR: f32 = 24.0;
    const EDGE: f32 = 8.0;
    let size = vec2(ui.available_width(), HEIGHT);
    let (_, rect) = ui.allocate_space(size);
    // A request to pick an earlier suggestion cannot pick its replacement at the same index.
    let id = ui.unique_id().with(("suggestion", offer.key));
    let response = ui.interact(rect, id, Sense::CLICK);
    response.widget_info(|| {
        WidgetInfo::selected(WidgetType::SelectableLabel, true, chosen, offer.name)
    });
    paint::list_option(&response, chosen);
    if let Some(detail) = offer.detail {
        paint::describe(&response, |node| node.set_description(detail));
    }
    let below = if chosen {
        let fill = paint::lighten(pal.raised, 0.08);
        let round = CornerRadius::same(CONTROL_RADIUS - 1);
        ui.painter().rect_filled(rect, round, fill);
        fill
    } else {
        pal.raised
    };
    let left = rect.left() + EDGE;
    let middle = rect.center().y;
    let square = Rect::from_center_size(pos2(left + AVATAR / 2.0, middle), Vec2::splat(AVATAR));
    if let Some(emoji) = offer.emoji {
        let line = paint::line(ui, emoji, FontId::proportional(20.0), pal.text_bright, 40.0);
        paint::put(
            ui,
            pos2(square.center().x - line.size().x / 2.0, middle),
            line,
        );
    } else {
        paint_person(ui.painter(), pal, square, offer.name, Presence::None, below);
    }
    let mut end = rect.right() - EDGE;
    if let Some(detail) = offer.detail {
        let font = FontId::proportional(NEUTRAL_TEXT);
        let line = paint::line(ui, detail, font, pal.text_muted, rect.width() / 2.0);
        end -= line.size().x;
        paint::put(ui, pos2(end, middle), line);
        end -= EDGE;
    }
    let start = square.right() + 10.0;
    let font = paint::control_font(BUTTON_TEXT);
    let line = paint::line(ui, offer.name, font, pal.text_bright, end - start);
    paint::put(ui, pos2(start, middle), line);
    response.on_hover_cursor(egui::CursorIcon::PointingHand)
}

#[cfg(test)]
mod tests {
    use std::sync::LazyLock;

    use egui::{Event, Modifiers, PointerButton, vec2};

    use super::*;
    use crate::ui::testing::Bench;

    static PAL: LazyLock<Palette> = LazyLock::new(Palette::clarity);
    const LONG: &str = "The Saturday night screen sharing and board game society";

    #[derive(Default)]
    struct Writing {
        text: String,
        chosen: usize,
        pointed: Vec<Pointed>,
        code: &'static str,
        detail: Option<&'static str>,
    }

    /// A field with the cursor in it, and the people it offers.
    fn bench() -> Bench<Writing> {
        let mut bench = Bench::new(Writing::default(), |ui, writing: &mut Writing| {
            ui.add_space(300.0);
            let field = ui.text_edit_singleline(&mut writing.text);
            field.widget_info(|| WidgetInfo::labeled(WidgetType::TextEdit, true, "Message"));
            let offers = [
                ("clr-DANI-DANI", "Dan", Some("clr-DANI-DANI")),
                ("clr-LONG-LONG", LONG, None),
                (writing.code, "Mara", writing.detail),
            ];
            let offers = offers.map(|(key, name, detail)| Offer {
                key,
                name,
                emoji: None,
                detail,
            });
            let over = field.rect.with_max_x(field.rect.left() + 200.0);
            let chosen = writing.chosen;
            let pointed = suggest(ui, &PAL, &field, over, "People", &offers, chosen);
            writing.pointed.extend(pointed);
        });
        bench.focus("Message");
        bench
    }

    #[test]
    fn the_list_stands_above_the_field_and_leaves_it_the_cursor() {
        let mut bench = bench();
        bench.state.chosen = 1;
        bench.write("@");
        assert_eq!(bench.focused(), "Message");
        assert_eq!(bench.state.text, "@");
        let list = bench.get_as(accesskit::Role::ListBox, "People").rect;
        assert!(list.bottom() < bench.get("Message").rect.top());
        let on = ["Dan", LONG, "Mara"].map(|name| bench.get(name).on);
        assert_eq!(on, [Some(false), Some(true), Some(false)]);
        // Long names are cut, and named in full.
        for (words, place, _) in bench.texts() {
            assert!(place.right() <= 200.0, "{words:?} is at {place}");
        }
        // Tab belongs to the field, so nothing in the list is a stop.
        bench.key(egui::Key::Tab);
        assert!(["", "Message"].contains(&bench.focused()));
    }

    #[test]
    fn an_assistive_press_picks_a_suggestion_without_the_pointer() {
        let mut bench = bench();
        bench.invoke("Mara");
        assert_eq!(bench.state.pointed, [Pointed::Picked(2)]);
        assert_eq!(bench.focused(), "Message");
    }

    #[test]
    fn a_late_press_cannot_choose_a_different_person_with_the_same_name() {
        for show_code in [false, true] {
            let mut bench = bench();
            bench.state.code = "clr-MARA-MARA";
            bench.state.detail = show_code.then_some(bench.state.code);
            bench.step(vec![]);
            bench.state.code = "clr-MARI-MARI";
            bench.state.detail = show_code.then_some(bench.state.code);
            bench.invoke("Mara");
            assert!(bench.state.pointed.is_empty());
            bench.invoke("Mara");
            assert_eq!(bench.state.pointed, [Pointed::Picked(2)]);
        }
    }

    #[test]
    fn the_pointer_moves_the_choice_and_picks_with_a_click() {
        let mut bench = bench();
        // A list that comes up under a resting pointer leaves the choice alone.
        let place = bench.get("Mara").rect.center();
        bench.point_at(place);
        assert_eq!(bench.state.pointed, []);
        bench.point_at(place + vec2(2.0, 0.0));
        assert_eq!(bench.state.pointed, [Pointed::Over(2)]);
        bench.state.chosen = 2;
        // Resting there says nothing again, so that the arrow keys can take over.
        bench.step(vec![]);
        assert_eq!(bench.state.pointed, [Pointed::Over(2)]);
        for (pressed, last) in [(true, Pointed::Over(2)), (false, Pointed::Picked(2))] {
            bench.step(vec![Event::PointerButton {
                pos: place,
                button: PointerButton::Primary,
                pressed,
                modifiers: Modifiers::NONE,
            }]);
            assert_eq!(bench.state.pointed.last(), Some(&last));
        }
    }
}
