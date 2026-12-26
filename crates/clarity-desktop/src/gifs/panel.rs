//! The panel to search for a GIF and pick one.

use std::time::Instant;

use clarity_protocol::{Gif, GifLink};
use egui::{
    Align2, Color32, Event, FontId, Id, Key, Pos2, Rangef, Rect, Response, Stroke, StrokeKind, Ui,
    UiBuilder, Vec2, WidgetInfo, WidgetType, pos2, vec2,
};

use super::{Gifs, Store, View, Want, label, search::Says};
use crate::{
    icons::{self, Icon},
    theme::{CONTROL_RADIUS, Palette, medium},
    ui::{
        Button, PICKER_WIDTH, Picker, Size, centered_text, describe_heading, focus_ring, hear,
        heard, ignore_second_press, plain, skeleton_fill, text,
    },
};

const GAP: f32 = 8.0;
const COLUMN: f32 = (PICKER_WIDTH - GAP) / 2.0;
/// How tall "Trending" is.
const HEAD: f32 = 32.0;
/// And what there is to say below the GIFs.
const NOTE: f32 = 96.0;
/// A pointer on its way across a GIF does not load it. In seconds.
const REST: f64 = 0.12;
/// Most that move at once.
const AT_ONCE: usize = 4;
/// The shapes of what is still to come.
const BLANK: [(u16, u16); 6] = [(4, 3), (1, 1), (3, 4), (5, 3), (1, 1), (4, 3)];

/// An open panel.
#[derive(Default)]
pub(super) struct Panel {
    pub search: super::search::Search,
    /// It was drawn in the last frame.
    pub drawn: bool,
    text: String,
    /// The GIF that somebody looks at, and since when.
    pointed: Option<(usize, f64)>,
}

#[cfg(any(test, debug_assertions))]
impl Panel {
    /// As it is when somebody searched for this and the server answered, or did not yet.
    pub fn posed(
        text: &str,
        answer: Option<Result<clarity_protocol::GifPage, super::Failure>>,
    ) -> Self {
        let mut panel = Self {
            text: text.into(),
            ..Self::default()
        };
        panel.search.typed(text, Instant::now());
        panel.search.pose(answer);
        panel
    }
}

/// Where pictures of these sizes lie in two columns, and how tall both are. Each one goes to the
/// column that ends highest, so more of them never move those before. Only very wide and very high
/// ones do not show all of them.
fn lay(sizes: impl Iterator<Item = (u16, u16)>, top: f32) -> (Vec<Rect>, f32) {
    let mut ends = [top; 2];
    let cells = sizes.map(|(width, height)| {
        let column = usize::from(ends[1] < ends[0]);
        let shape = (f32::from(height) / f32::from(width.max(1))).clamp(0.4, 1.6);
        let corner = pos2(column as f32 * (COLUMN + GAP), ends[column]);
        let cell = Rect::from_min_size(corner, vec2(COLUMN, (COLUMN * shape).round()));
        ends[column] = cell.bottom() + GAP;
        cell
    });
    (cells.collect(), ends[0].max(ends[1]))
}

/// Which ones move: the one that somebody looks at, and those on screen that have no small picture,
/// from the top. When GIFs do not play by themselves, only the first of these does.
fn moving(
    gifs: &[Gif],
    cells: &[Rect],
    view: Rangef,
    pointed: Option<usize>,
    plays: bool,
) -> Vec<usize> {
    let seen = |at: &usize| cells[*at].y_range().intersects(view);
    let alone = (0..gifs.len()).filter(|at| plays && !gifs[*at].still && seen(at));
    let alone = alone.filter(|at| Some(*at) != pointed);
    pointed.into_iter().chain(alone).take(AT_ONCE).collect()
}

impl Gifs {
    /// The panel was open in the last frame.
    pub fn is_picking(&self) -> bool {
        self.0.borrow().panel.is_some()
    }

    /// The panel behind `button`. `field` is where the user writes, and `around` the box around it.
    /// Returns the GIF that they picked.
    pub fn pick(
        &self,
        ui: &mut Ui,
        pal: &Palette,
        button: &Response,
        field: Id,
        around: Rect,
    ) -> Option<GifLink> {
        #[cfg(any(test, debug_assertions))]
        if self.0.borrow().posed.is_some() {
            crate::ui::open_menu(button);
        }
        let picker = Picker::new("GIFs").writes(field, around);
        let picked = picker.show(ui, pal, button, |panel| {
            let mut store = self.0.borrow_mut();
            let Store {
                panel: open,
                plays,
                #[cfg(any(test, debug_assertions))]
                posed,
                ..
            } = &mut *store;
            let plays = *plays;
            if panel.opens() {
                *open = None;
                #[cfg(any(test, debug_assertions))]
                {
                    *open = posed.take();
                }
            }
            let open = open.get_or_insert_default();
            open.drawn = true;
            let enter = panel.search("Search GIFs", &mut open.text);
            open.search.typed(&open.text, Instant::now());
            if enter {
                // Everyone gets what goes out, so this only leads to the first one.
                open.search.enter();
                if !open.search.gifs().is_empty() {
                    panel.go_to(0);
                    ignore_second_press(panel.ui.ctx());
                }
            }
            let gifs = open.search.gifs().to_vec();
            let (words, says) = (open.search.words().to_owned(), open.search.says());
            let own = gifs.iter().map(|gif| (gif.width, gif.height));
            let blank = BLANK.iter().copied().filter(|_| says == Says::Waits);
            let top = if words.is_empty() { HEAD } else { 0.0 };
            let (cells, tall) = lay(own.chain(blank), top);
            let (cells, blank) = cells.split_at(gifs.len());
            let note = match says {
                Says::Waits | Says::Nothing => None,
                Says::Busy => Some("Too many searches. Wait a moment.".to_owned()),
                Says::Failed => Some("GIFs can't be loaded right now.".into()),
                Says::None if words.is_empty() => Some("There are no GIFs right now.".into()),
                Says::None => Some(format!("No GIFs for “{words}”.")),
            };
            let height = tall + if note.is_some() { NOTE } else { 0.0 };
            let view = panel.view();
            if view.max + 2.0 * view.span() > tall {
                open.search.more();
            }
            let now = panel.ui.input(|i| i.time);
            let rested = open.pointed.filter(|(_, since)| now - since >= REST);
            let moving = moving(&gifs, cells, view, rested.map(|(at, _)| at), plays);
            // The words are part of its identity, so other results start at the top.
            panel.has_foot();
            let mut picked = None;
            let mut again = false;
            drop(store);
            panel.list(&words, cells, height, |ui, grid| {
                let at = grid.origin.to_vec2();
                if words.is_empty() {
                    heading(ui, pal, grid.origin);
                }
                for cell in blank {
                    let fill = skeleton_fill(ui, pal);
                    let cell = cell.translate(at);
                    if ui.is_rect_visible(cell) {
                        ui.painter().rect_filled(cell, CONTROL_RADIUS, fill);
                    }
                }
                for index in grid.drawn() {
                    let gif = &gifs[index];
                    let tile = grid.cell(ui, index);
                    if self.tile(ui, pal, &tile, gif, moving.contains(&index)) {
                        picked = Some(index);
                    }
                }
                let place = Rect::from_min_size(pos2(0.0, tall), vec2(PICKER_WIDTH, NOTE));
                if let Some(note) = &note {
                    again = self::note(ui, pal, place.translate(at), note, says);
                } else if says != Says::Waits && !words.is_empty() {
                    hear(ui, "results", &format!("GIFs for {words}"));
                }
            });
            let mut store = self.0.borrow_mut();
            let open = store.panel.get_or_insert_default();
            let pointed = panel.pointed();
            if pointed != open.pointed.map(|(at, _)| at) {
                open.pointed = pointed.map(|at| (at, now));
                panel.ui.ctx().request_repaint_after_secs(REST as f32);
            }
            if again {
                open.search.again();
                // The button goes away, and the keys still work from here.
                panel.to_search();
            }
            panel.foot(|ui| {
                let from = text("From GifSnap, through your server", 11.5, pal.text_dim);
                ui.add(plain(from));
            });
            if let Some(wait) = open.search.wake(Instant::now()) {
                panel.ui.ctx().request_repaint_after(wait);
            }
            let gif = &gifs[picked?];
            panel.close();
            // It would send what is in the box. An emoji goes in there, but a GIF does not.
            ignore_second_press(panel.ui.ctx());
            Some(GifLink {
                name: gif.name.clone(),
                size: Some((gif.width, gif.height)),
                title: gif.title.clone(),
            })
        });
        picked.flatten()
    }

    /// One GIF to pick, as its small picture where it has one. True when it was picked. Nobody can
    /// pick what does not show.
    fn tile(&self, ui: &Ui, pal: &Palette, tile: &Response, gif: &Gif, moves: bool) -> bool {
        let want = Want {
            name: &gif.name,
            seen: ui.is_rect_visible(tile.rect),
            plays: moves,
            still: gif.still,
            room: tile.rect.size() * ui.pixels_per_point(),
        };
        let view = self
            .0
            .borrow_mut()
            .view(ui.ctx(), tile.id.with(&gif.name), &want);
        let failed = view == View::Failed;
        let mut name = label(&gif.title);
        if failed {
            name += ", can't be loaded. Try again";
        }
        tile.widget_info(|| WidgetInfo::labeled(WidgetType::Button, true, &name));
        let painter = ui.painter();
        painter.rect_filled(tile.rect, CONTROL_RADIUS, Color32::from_white_alpha(14));
        let sign = |icon| {
            let sign = Rect::from_center_size(tile.rect.center(), Vec2::splat(20.0));
            icons::paint(ui, icon, sign, pal.text_dim);
        };
        match &view {
            View::Picture(picture) => {
                let own = picture.size_vec2();
                // It fills the tile, and its longer side is cut at both ends.
                let shown = tile.rect.size() / own;
                let shown = shown / shown.max_elem();
                let part = Rect::from_center_size(pos2(0.5, 0.5), shown);
                egui::Image::new((picture.id(), own))
                    .uv(part)
                    .corner_radius(CONTROL_RADIUS)
                    .paint_at(ui, tile.rect);
            }
            View::Waits { late: true } => sign(Icon::Gif),
            View::Waits { late: false } => {}
            View::Failed => sign(Icon::Refresh),
        }
        if tile.hovered() {
            let line = Stroke::new(2.0, pal.accent);
            painter.rect_stroke(tile.rect, CONTROL_RADIUS, line, StrokeKind::Inside);
        }
        focus_ring(ui, tile.rect, f32::from(CONTROL_RADIUS), tile);
        let held = |event: &Event| {
            matches!(
                event,
                Event::Key {
                    key: Key::Enter | Key::Space,
                    repeat: true,
                    ..
                }
            )
        };
        if !tile.clicked() || ui.input(|i| i.events.iter().any(held)) {
            return false;
        }
        if failed {
            self.0.borrow_mut().loads.again(&gif.name);
        }
        !failed
    }
}

fn heading(ui: &mut Ui, pal: &Palette, at: Pos2) {
    const WORDS: &str = "Trending";
    let place = Rect::from_min_size(at, vec2(PICKER_WIDTH, HEAD));
    let font = FontId::new(12.0, medium());
    let from = place.left_center() + vec2(4.0, 0.0);
    let align = Align2::LEFT_CENTER;
    let painter = ui.painter();
    painter.text(from, align, WORDS, font, pal.text_dim);
    let head = ui.interact(place, ui.id().with("trending"), egui::Sense::hover());
    describe_heading(&head, WORDS);
}

/// Says why there are no more. True when the user wants to try again.
fn note(ui: &mut Ui, pal: &Palette, place: Rect, words: &str, says: Says) -> bool {
    let inside = UiBuilder::new()
        .id_salt("note")
        .max_rect(place.shrink2(vec2(12.0, 16.0)))
        .layout(egui::Layout::top_down(egui::Align::Center));
    let mut ui = ui.new_child(inside);
    ui.spacing_mut().item_spacing.y = 8.0;
    let font = FontId::proportional(13.0);
    heard(&centered_text(&mut ui, words, font, pal.text_muted));
    let again = Button::neutral("Try again").size(Size::Compact);
    says == Says::Failed && again.show(&mut ui, pal).clicked()
}

#[cfg(test)]
mod tests {
    use super::{super::DEMO, *};
    use crate::ui::{IconButton, testing::Bench};
    use clarity_protocol::GifPage;

    fn gif(at: usize, still: bool) -> Gif {
        Gif {
            name: format!("cat{at}.gif"),
            title: format!("Cat {at}"),
            width: 40,
            height: 30,
            still,
        }
    }

    #[test]
    fn more_gifs_do_not_move_those_before() {
        let sizes = [(40, 30), (30, 40), (1, 900), (900, 1), (0, 0), (40, 40)];
        let (all, tall) = lay(sizes.into_iter(), HEAD);
        for count in 0..sizes.len() {
            let (some, _) = lay(sizes.into_iter().take(count), HEAD);
            assert_eq!(some, all[..count]);
        }
        for (at, cell) in all.iter().enumerate() {
            assert!(cell.top() >= HEAD && cell.bottom() <= tall);
            assert!(cell.left() >= 0.0 && cell.right() <= PICKER_WIDTH);
            assert!(cell.height() >= 0.4 * COLUMN - 1.0 && cell.height() <= 1.6 * COLUMN + 1.0);
            let apart = |other: &Rect| !other.expand(GAP / 2.0 - 0.1).intersects(*cell);
            assert!(all[at + 1..].iter().all(apart), "{at}");
        }
        assert_eq!(lay([].into_iter(), HEAD), (vec![], HEAD));
    }

    #[test]
    fn only_a_few_move_and_the_one_under_the_pointer_first() {
        let gifs: Vec<_> = (0..20).map(|at| gif(at, at % 2 == 0)).collect();
        let sizes = gifs.iter().map(|gif| (gif.width, gif.height));
        let (cells, _) = lay(sizes, 0.0);
        let row = cells[0].height() + GAP;
        let view = |from: f32, rows: f32| Rangef::new(from * row, (from + rows) * row - GAP - 1.0);
        for (view, pointed, plays, move_now) in [
            // Those with a small picture stand still.
            (view(0.0, 3.0), None, true, vec![1, 3, 5]),
            (view(2.0, 2.0), None, true, vec![5, 7]),
            (view(0.0, 9.0), None, true, vec![1, 3, 5, 7]),
            (view(0.0, 9.0), Some(4), true, vec![4, 1, 3, 5]),
            (view(0.0, 9.0), Some(3), true, vec![3, 1, 5, 7]),
            (view(0.0, 9.0), Some(3), false, vec![3]),
            (view(0.0, 9.0), None, false, vec![]),
        ] {
            assert_eq!(moving(&gifs, &cells, view, pointed, plays), move_now);
        }
    }

    /// The panel as it opens after this answer.
    fn panel(text: &str, answer: Option<Result<GifPage, bool>>) -> Bench<Gifs> {
        let mut gifs = Gifs::default();
        gifs.pose_panel(text, answer);
        let mut bench = Bench::sized(vec2(600.0, 600.0), gifs, |ui, gifs| {
            gifs.drive(&ui.ctx().clone(), None, "", DEMO, false, true);
            let pal = Palette::clarity();
            ui.add_space(550.0);
            let button = IconButton::new(Icon::Gif, "Add a GIF").show(ui, &pal);
            gifs.pick(ui, &pal, &button, Id::new("box"), button.rect);
        });
        for _ in 0..4 {
            bench.step(vec![]);
        }
        bench
    }

    #[test]
    fn the_panel_says_what_there_is() {
        let page = |count| GifPage {
            gifs: (0..count).map(|at| gif(at, true)).collect(),
            next: None,
        };
        let notes = [
            "No GIFs for “xyz”.",
            "There are no GIFs right now.",
            "Too many searches. Wait a moment.",
            "GIFs can't be loaded right now.",
        ];
        for (text, answer, note) in [
            ("", None, None),
            ("", Some(Ok(page(3))), None),
            ("xyz", Some(Ok(page(3))), None),
            ("xyz", Some(Ok(page(0))), Some(0)),
            ("", Some(Ok(page(0))), Some(1)),
            ("xyz", Some(Err(true)), Some(2)),
            ("xyz", Some(Err(false)), Some(3)),
        ] {
            let found = matches!(&answer, Some(Ok(page)) if !page.gifs.is_empty());
            let bench = panel(text, answer);
            assert!(bench.has("Search GIFs"));
            assert_eq!(bench.has("Trending"), text.is_empty(), "{note:?}");
            for (at, words) in notes.iter().enumerate() {
                assert_eq!(bench.has(words), note == Some(at), "{note:?}");
            }
            assert_eq!(bench.has("Try again"), note == Some(3));
            assert_eq!(bench.has("GIF: Cat 2"), found);
        }
    }

    #[test]
    fn trying_again_goes_back_to_the_words() {
        let mut bench = panel("xyz", Some(Err(false)));
        bench.focus("Try again");
        bench.key(Key::Enter);
        bench.step(vec![]);
        assert!(!bench.has("Try again"));
        assert_eq!(bench.focused(), "Search GIFs");
    }
}
