//! The stage of a call: the screens you watch, each as large as it can be,
//! your own screen, and everybody in the call in the room that is left.
use super::{
    CallAct, CallModel, Caller, Mic, OnAir, Screen, Share, Watched, call_screen,
    call_view::{Spot, share_pill, takes_focus},
};
use crate::{
    icons::{self, Icon},
    names::Names,
    placement::Placement,
    theme::{CARD_RADIUS, CONTROL_RADIUS, Palette, medium},
    ui::{
        Button, IconButton, NavRow, Presence, Size, describe, ends, explained, focus_ring, lighten,
        paint_person, person_name, plain, popover, put, right_click_opens, row, spinner,
        status_icon, strong, text, tooltip,
    },
};
use egui::{
    Align, Color32, FontId, Id, Rect, Response, Sense, Shape, Stroke, StrokeKind, Ui, UiBuilder,
    Vec2, WidgetInfo, WidgetType, epaint::RectShape, pos2, vec2,
};

/// Between tiles, and between pictures.
const GAP: f32 = 8.0;
/// Around tiles. A picture goes all the way to the edge.
const EDGE: f32 = 12.0;

/// Opens the card of somebody, by their friend code, from what stands for
/// them. Their volume is in it.
pub(super) type Card<'a> = dyn FnMut(&mut Ui, &Response, &str) + 'a;

/// What a tile looks like. All of them look the same.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Form {
    /// The name below a large avatar.
    Tall,
    /// One line, where there is little height.
    Slim,
}

/// What the tile with the most in it has to hold.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Load {
    Name,
    /// "Watch".
    Offer,
    /// "Bring back" and "Stop watching".
    Window,
}

impl Form {
    fn least(self, load: Load) -> Vec2 {
        match (self, load) {
            (Self::Tall, Load::Name) => vec2(124.0, 96.0),
            (Self::Tall, Load::Offer) => vec2(132.0, 128.0),
            (Self::Tall, Load::Window) => vec2(148.0, 148.0),
            (Self::Slim, Load::Name) => vec2(136.0, 44.0),
            (Self::Slim, Load::Offer) => vec2(190.0, 44.0),
            (Self::Slim, Load::Window) => vec2(230.0, 44.0),
        }
    }

    /// How wide a slim one gets where there is room for more.
    fn widest_line(load: Load) -> f32 {
        match load {
            Load::Name | Load::Offer => 240.0,
            // Two buttons are in it, and the name still needs a place.
            Load::Window => 320.0,
        }
    }

    /// Slim ones are the lines of a list.
    fn gap(self) -> f32 {
        match self {
            Self::Tall => GAP,
            Self::Slim => 6.0,
        }
    }
}

/// From this width on a slim tile has room for a name beside "Bring back".
const WORDED: f32 = 290.0;

/// The lines of a tall tile. Half of a mark hangs below the avatar.
const MARK: f32 = 18.0;
const BELOW: f32 = MARK / 2.0 + 3.0;
const NAME: f32 = 20.0;
const NOTE: f32 = 16.0;

/// Equal tiles in rows, in the middle of `area`. They scroll when it is too low.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Tiles {
    area: Rect,
    form: Form,
    columns: usize,
    size: Vec2,
    count: usize,
    /// Of the one with the most in it. All have to look alike.
    load: Load,
}

/// Where everything goes. The screens come first: whatever else there is gets
/// only room that would not make them larger.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Plan {
    screens: Vec<Rect>,
    /// Your own, while there is no other to watch.
    own: Option<Rect>,
    /// None when the screens need all of the stage. Then everybody stands in
    /// the bar below it, if that has room.
    tiles: Option<Tiles>,
}

impl Plan {
    /// `bar` tells whether the bar below has room for people.
    fn new(area: Rect, ratios: &[f32], own: bool, (count, load): (usize, Load), bar: bool) -> Self {
        if ratios.is_empty() {
            let mut inside = area.shrink(EDGE);
            // Larger ones show nothing more, and two of them stay beside each other.
            let mut widest = (0.36 * inside.width()).clamp(320.0, 480.0);
            let mut own = own.then(|| own_card(inside));
            if let Some(card) = own {
                // The people go below it, and not beyond its sides. They are smaller than it.
                inside = Rect::from_x_y_ranges(
                    card.x_range(),
                    (card.bottom() + GAP).min(inside.bottom())..=inside.bottom(),
                );
                widest = (card.width() - 2.0 * GAP) / 3.0;
            }
            let mut tiles = Tiles::fit(inside, count, load, widest)
                .unwrap_or_else(|| Tiles::slim(inside, count, load));
            if let Some(card) = &mut own {
                tiles.fill_rows();
                // Both together in the middle.
                let left = ((inside.height() - tiles.needs()) / 2.0).max(0.0);
                *card = card.translate(vec2(0.0, left));
                tiles.area = inside.shrink2(vec2(0.0, left));
            }
            return Self {
                screens: vec![],
                own,
                tiles: Some(tiles),
            };
        }
        let (screens, used) = pictures(area.size(), ratios);
        let spare = area.min + used;
        let below = Rect::from_min_max(
            pos2(area.left() + EDGE, spare.y + GAP),
            pos2(area.right() - EDGE, area.bottom()),
        );
        let beside = Rect::from_min_max(
            pos2(spare.x + EDGE, area.top() + EDGE),
            pos2(area.right() - EDGE, area.bottom() - EDGE),
        );
        let rooms = [below, beside].into_iter().filter(Rect::is_positive);
        let tiles = rooms
            .clone()
            .filter_map(|room| Tiles::fit(room, count, load, 240.0))
            .max_by(|a, b| a.size.x.total_cmp(&b.size.x));
        let tiles = tiles.or_else(|| {
            // The bar is better than a single line of them that scrolls.
            let lines = if bar { 2.0 } else { 1.0 };
            let least = Form::Slim.least(load) * vec2(1.0, lines);
            let any = |room: &Rect| room.width() >= least.x && room.height() >= least.y;
            let room = rooms.clone().find(any)?;
            Some(Tiles::slim(room, count, load))
        });
        let start = match tiles {
            Some(_) => area.min,
            None => {
                let left = area.size() - used;
                // A line of black above a picture looks like a mistake. Below is the bar.
                let above = if left.y < 16.0 { 0.0 } else { left.y / 2.0 };
                area.min + vec2(left.x / 2.0, above)
            }
        };
        Self {
            screens: screens
                .into_iter()
                .map(|rect| rect.translate(start.to_vec2()))
                .collect(),
            own: None,
            tiles,
        }
    }

    pub(super) fn has_tiles(&self) -> bool {
        self.tiles.is_some()
    }
}

/// Where these screens go from the corner at zero, and the room they take.
/// Side by side they are equally high and below each other equally wide,
/// whichever shows more. Side by side wins a tie. For three and four
/// pictures also try two rows, with a lone last picture centered.
fn pictures(room: Vec2, ratios: &[f32]) -> (Vec<Rect>, Vec2) {
    let gaps = GAP * (ratios.len() - 1) as f32;
    let wide: f32 = ratios.iter().sum();
    let tall: f32 = ratios.iter().map(|ratio| 1.0 / ratio).sum();
    let height = room.y.min((room.x - gaps) / wide).max(1.0);
    let width = room.x.min((room.y - gaps) / tall).max(1.0);
    let beside = 1.02 * height * height * wide >= width * width * tall;
    let mut at = pos2(0.0, 0.0);
    let rects: Vec<_> = ratios
        .iter()
        .map(|ratio| {
            let size = match beside {
                true => vec2(height * ratio, height),
                false => vec2(width, width / ratio),
            };
            let rect = Rect::from_min_size(at, size);
            match beside {
                true => at.x = rect.right() + GAP,
                false => at.y = rect.bottom() + GAP,
            }
            rect
        })
        .collect();
    if ratios.len() > 2 {
        let cell = ((room - Vec2::splat(GAP)) / 2.0).max(Vec2::splat(1.0));
        let mut grid = Vec::with_capacity(ratios.len());
        for (i, &ratio) in ratios.iter().enumerate() {
            let column = if i == 2 && ratios.len() == 3 {
                0.5
            } else {
                (i % 2) as f32
            };
            let center = cell / 2.0 + vec2(column, (i / 2) as f32) * (cell + Vec2::splat(GAP));
            let size = vec2(ratio, 1.0) * cell.y.min(cell.x / ratio);
            grid.push(Rect::from_center_size(center.to_pos2(), size));
        }
        let area = |screens: &[Rect]| screens.iter().map(Rect::area).sum::<f32>();
        if area(&grid) >= area(&rects) {
            let bounds = grid
                .iter()
                .fold(Rect::NOTHING, |bounds, &rect| bounds.union(rect));
            for rect in &mut grid {
                *rect = rect.translate(-bounds.min.to_vec2());
            }
            return (grid, bounds.size());
        }
    }
    let used = rects
        .iter()
        .fold(Vec2::ZERO, |used, rect| used.max(rect.max.to_vec2()));
    (rects, used)
}

impl Tiles {
    /// The largest tiles for so many people. None when they do not fit.
    fn fit(area: Rect, count: usize, load: Load, widest: f32) -> Option<Self> {
        let (columns, mut size) = grid(area.size(), count, widest);
        // Narrow ones are as high as a large face needs.
        let rows = count.max(1).div_ceil(columns) as f32;
        let most = (area.height() + GAP) / rows - GAP;
        size.y = size.y.max(most.min(72.0 + Self::around(load)));
        let least = Form::Tall.least(load);
        if size.x >= least.x && size.y >= least.y {
            return Some(Self {
                area,
                form: Form::Tall,
                columns,
                size,
                count,
                load,
            });
        }
        let slim = Self::slim(area, count, load);
        (slim.size.x >= Form::Slim.least(load).x && slim.needs() <= area.height()).then_some(slim)
    }

    /// Slim ones with room for long names, or more in a row when somebody would be out of sight.
    fn slim(area: Rect, count: usize, load: Load) -> Self {
        let least = Form::Slim.least(load);
        let gap = Form::Slim.gap();
        let rows = |width: f32| {
            let columns = ((area.width() + gap) / (width + gap)) as usize;
            let columns = columns.clamp(1, count.max(1));
            let width = (area.width() + gap) / columns as f32 - gap;
            Self {
                area,
                form: Form::Slim,
                columns,
                size: vec2(width.clamp(1.0, Form::widest_line(load)), least.y),
                count,
                load,
            }
        };
        let easy = rows(least.x + 34.0);
        match easy.needs() <= area.height() {
            true => easy,
            false => rows(least.x),
        }
    }

    /// Makes full rows as wide as the area, unless that would stretch the tiles too much.
    fn fill_rows(&mut self) {
        let (columns, most) = match self.form {
            // A single one takes half.
            Form::Tall => (self.columns.max(2), 2.0 * self.size.y),
            Form::Slim => (self.columns, 320.0),
        };
        let gap = self.form.gap();
        let full = (self.area.width() + gap) / columns as f32 - gap;
        self.size.x = self.size.x.max(full.min(most));
    }

    /// What the fullest tall one needs besides the avatar.
    fn around(load: Load) -> f32 {
        let below = match load {
            Load::Name => 0.0,
            Load::Offer => GAP + Size::Compact.height(),
            Load::Window => NOTE + GAP + Size::Compact.height(),
        };
        BELOW + NAME + below + 20.0
    }

    /// The avatar in tall ones.
    fn face(&self) -> f32 {
        (self.size.y - Self::around(self.load)).clamp(32.0, 88.0)
    }

    /// The height of all rows.
    fn needs(&self) -> f32 {
        let gap = self.form.gap();
        let rows = self.count.div_ceil(self.columns) as f32;
        rows * (self.size.y + gap) - gap
    }

    /// Rows in the middle of `area`, the last one too.
    fn cells(&self, area: Rect) -> impl Iterator<Item = Rect> {
        let Self {
            form,
            columns,
            size,
            count,
            ..
        } = *self;
        let gap = form.gap();
        let step = size + Vec2::splat(gap);
        let top = area.center().y - self.needs() / 2.0;
        (0..count).map(move |i| {
            let (row, column) = (i / columns, i % columns);
            let here = columns.min(count - row * columns);
            let left = area.center().x - (here as f32 * step.x - gap) / 2.0;
            let at = vec2(column as f32, row as f32) * step;
            Rect::from_min_size(pos2(left, top) + at, size)
        })
    }
}

/// The arrangement that makes `count` tiles largest: how many in a row, and
/// their size. Of those that are about as large it takes the one with the
/// fewest holes, then the one that is most like the room. A tall pile of tiles
/// is only for a narrow place.
fn grid(room: Vec2, count: usize, widest: f32) -> (usize, Vec2) {
    const RATIO: f32 = 1.3;
    let count = count.max(1);
    let most = |columns: usize| (room.x - GAP * (columns - 1) as f32) / columns as f32;
    let could_be = |columns: usize| {
        let rows = count.div_ceil(columns);
        let height = (room.y - GAP * (rows - 1) as f32) / rows as f32;
        most(columns).min(height * RATIO).max(0.0)
    };
    let width = |columns: usize| could_be(columns).min(widest);
    let best = (1..=count).map(width).fold(0.0, f32::max);
    let looks = |&columns: &usize| {
        let holes = columns * count.div_ceil(columns) - count;
        (columns == 1 && count > 1, holes)
    };
    let columns = (1..=count)
        .rev()
        .filter(|&columns| width(columns) >= 0.9 * best)
        .min_by(|one, other| {
            let larger = could_be(*other).total_cmp(&could_be(*one));
            looks(one).cmp(&looks(other)).then(larger)
        })
        .unwrap_or(1);
    let height = width(columns) / RATIO;
    // Low tiles may use more of the width.
    let wide = most(columns).min(1.8 * height).min(widest);
    (columns, vec2(wide.max(width(columns)), height))
}

/// Your own screen lies on top of the others in the call.
fn own_card(inside: Rect) -> Rect {
    let width = inside.width().min((0.6 * inside.width()).max(960.0));
    let height = match width >= LYING {
        true => {
            let picture = (0.5 * (width - 2.0 * EDGE)) * 9.0 / 16.0;
            let height = (0.45 * inside.height()).max(140.0);
            height.min(picture + 2.0 * EDGE)
        }
        false => standing(width),
    };
    let left = inside.center().x - width / 2.0;
    Rect::from_min_size(pos2(left, inside.top()), vec2(width, height))
}

/// From this width on the picture and the words of your own screen are beside
/// each other.
const LYING: f32 = 500.0;
/// The words below the picture otherwise, and the buttons.
const WORDS: f32 = 64.0;
/// What one more line of them needs.
const LINE: f32 = 23.0;

/// What you share needs two lines there. The buttons stay where they are when it needs one.
fn standing(width: f32) -> f32 {
    let picture = (width - 2.0 * EDGE) * 9.0 / 16.0;
    2.0 * EDGE + picture + GAP + WORDS + LINE + GAP + Size::Compact.height()
}

/// Who a tile is about, and what it says about them.
struct Tile<'a> {
    id: Id,
    name: &'a str,
    you: bool,
    mic: Mic,
    /// You do not hear them, because you chose so.
    silenced: bool,
    on_air: OnAir,
    /// You watch their screen, but not on this page.
    away: bool,
    /// Your own screen stands in for your face, because it has no other place.
    screen: bool,
    /// What it does, for whoever looks closer. Empty for the others.
    note: String,
}

const AWAY: &str = "In its own window";

impl Tile<'_> {
    fn spoken(&self) -> String {
        let silenced = self.silenced.then_some("Muted for you");
        let you = self.you.then_some("you");
        let parts = [
            Some(self.name),
            Some(self.mic.label()),
            silenced,
            self.on_air.label(),
            self.away.then_some(AWAY),
            you,
        ];
        parts.into_iter().flatten().collect::<Vec<_>>().join(", ")
    }

    /// A screen is wider than a face of the same height.
    fn face_size(&self, height: f32) -> Vec2 {
        match self.screen {
            true => vec2((height * 16.0 / 9.0).round(), height),
            false => Vec2::splat(height),
        }
    }

    fn presence(&self) -> Presence {
        match self.mic {
            Mic::Speaking => Presence::Speaking,
            Mic::On | Mic::Muted | Mic::Deafened => Presence::None,
        }
    }

    /// A tooltip with `label`, and with what your screen does.
    fn tip(&self, response: Response, pal: &Palette, label: &str) -> Response {
        if self.note.is_empty() {
            return tooltip(response, pal, label, None);
        }
        describe(&response, |node| node.set_description(&*self.note));
        match label {
            "" => tooltip(response, pal, &self.note, None),
            _ => explained(response, pal, label, None, &self.note),
        }
    }

    /// Why nobody hears them, or why you do not.
    fn marks(&self) -> impl Iterator<Item = (Icon, &'static str)> {
        let mic = self.mic.icon().map(|icon| (icon, self.mic.label()));
        let silenced = self.silenced.then_some((Icon::SpeakerOff, "Muted for you"));
        mic.into_iter().chain(silenced)
    }
}

pub(super) struct Stage<'a> {
    pub(super) pal: &'a Palette,
    pub(super) names: Names<'a>,
    pub(super) me: &'a str,
    pub(super) call: &'a CallModel,
}

impl Stage<'_> {
    fn screens(&self) -> impl Iterator<Item = (&Caller, &Watched)> {
        let here = |screen: &Watched| screen.placement == Placement::Stage;
        self.call.watched().filter(move |(_, screen)| here(screen))
    }

    pub(super) fn plan(&self, area: Rect, bar: bool) -> Plan {
        let ratios: Vec<_> = self.screens().map(|(_, screen)| screen.ratio).collect();
        let own = ratios.is_empty() && self.call.share.on();
        let load = self.call.people.iter().map(load).max();
        let count = self.call.people.len() + usize::from(!own);
        let people = (count, load.unwrap_or(Load::Name));
        Plan::new(area, &ratios, own, people, bar)
    }

    pub(super) fn show(&self, ui: &mut Ui, plan: &Plan, card: &mut Card) -> Option<CallAct> {
        let mut act = None;
        for (rect, (who, screen)) in plan.screens.iter().zip(self.screens()) {
            let view = (self.names.of(&who.code), who, screen);
            act = call_screen::show(ui, self.pal, *rect, view, None).or(act);
        }
        if let Some(rect) = plan.own {
            act = self.own_screen(ui, rect).or(act);
        }
        if let Some(tiles) = &plan.tiles {
            act = self.tiles(ui, tiles, plan.own.is_none(), card).or(act);
        }
        act
    }

    fn tiles(&self, ui: &mut Ui, tiles: &Tiles, you: bool, card: &mut Card) -> Option<CallAct> {
        let mut act = None;
        ui.scope_builder(UiBuilder::new().max_rect(tiles.area), |ui| {
            egui::ScrollArea::vertical()
                .id_salt("call people")
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    let room = ui.available_size().max(vec2(0.0, tiles.needs()));
                    let (area, _) = ui.allocate_exact_size(room, Sense::hover());
                    let mut cells = tiles.cells(area);
                    if you && let Some(rect) = cells.next() {
                        act = self.you(ui, rect, tiles, card);
                    }
                    for (rect, who) in cells.zip(&self.call.people) {
                        act = self.person(ui, rect, tiles, who, card).or(act.take());
                    }
                    if self.call.people.is_empty() && self.call.phase.connected() {
                        let words = "Nobody else is here.";
                        let below = match tiles.count {
                            // Your own screen is above it.
                            0 => area.top() + 16.0,
                            _ => area.center().y + tiles.needs() / 2.0 + 24.0,
                        };
                        let line = Rect::from_center_size(
                            pos2(area.center().x, below.min(area.bottom() - 12.0)),
                            vec2(area.width(), 24.0),
                        );
                        ui.put(line, plain(text(words, 13.5, self.pal.text_muted)));
                    }
                });
        });
        act
    }

    fn you(&self, ui: &mut Ui, rect: Rect, tiles: &Tiles, card: &mut Card) -> Option<CallAct> {
        let response = self.tile(ui, rect, tiles, &self.about_you(), None);
        self.your_card(ui, &response, card)
    }

    fn about_you(&self) -> Tile<'_> {
        Tile {
            id: Id::new("call person, you"),
            name: self.names.of(self.me),
            you: true,
            mic: self.call.your_mic(),
            silenced: false,
            on_air: self.call.on_air,
            away: false,
            screen: self.call.share.on(),
            note: match self.call.share.on() {
                true => OwnState::of(self.call).title(),
                false => String::new(),
            },
        }
    }

    /// What is behind you: your screen while you share it, else your card.
    fn your_card(&self, ui: &mut Ui, trigger: &Response, card: &mut Card) -> Option<CallAct> {
        if !self.call.share.on() {
            card(ui, trigger, self.me);
            return None;
        }
        popover(ui, self.pal, trigger, 280.0, |ui| {
            let size = vec2(
                ui.available_width(),
                standing(ui.available_width() + 2.0 * EDGE),
            );
            let (rect, _) = ui.allocate_exact_size(size - vec2(0.0, 2.0 * EDGE), Sense::hover());
            self.own_words(ui, rect, false)
        })
        .flatten()
    }

    fn person(
        &self,
        ui: &mut Ui,
        rect: Rect,
        tiles: &Tiles,
        who: &Caller,
        card: &mut Card,
    ) -> Option<CallAct> {
        let tile = self.about(who);
        let mut act = None;
        let words = tiles.form == Form::Tall || rect.width() >= WORDED;
        let mut buttons = |ui: &mut Ui| act = self.offer(ui, who, words);
        let offers = load(who) != Load::Name;
        let buttons = offers.then_some(&mut buttons as &mut dyn FnMut(&mut Ui));
        let response = self.tile(ui, rect, tiles, &tile, buttons);
        takes_focus(ui, &who.id, Spot::Person, &response);
        card(ui, &response, &who.code);
        act
    }

    fn about<'a>(&'a self, who: &'a Caller) -> Tile<'a> {
        Tile {
            id: Id::new(("call person", &who.id)),
            name: self.names.of(&who.code),
            you: false,
            mic: who.mic,
            silenced: who.volume.silent(),
            on_air: who.screen.on_air(),
            away: load(who) == Load::Window,
            screen: false,
            note: String::new(),
        }
    }

    /// What you can do with the screen that somebody shares. Without `words` a
    /// button that has an icon is only that.
    fn offer(&self, ui: &mut Ui, who: &Caller, words: bool) -> Option<CallAct> {
        let id = || who.id.clone();
        match load(who) {
            Load::Name => None,
            Load::Offer => {
                let may = self.call.may_watch();
                let watch = Button::primary("Watch").size(Size::Compact).enabled(may);
                let watch = match may {
                    true => watch,
                    false => watch.hint("You're watching four screens. Stop watching one first."),
                };
                let clicked = watch.show(ui, self.pal).clicked();
                clicked.then(|| CallAct::Watch(id()))
            }
            Load::Window => {
                let back = Button::neutral("Bring back").size(Size::Compact);
                let back = match words {
                    true => back,
                    false => back.icon(Icon::ArrowLeft).short(true),
                };
                let back = back.show(ui, self.pal).clicked();
                let stop = IconButton::new(Icon::Close, "Stop watching").size(28.0);
                let stop = stop.show(ui, self.pal).clicked();
                let act = back.then(|| CallAct::BringBack(id()));
                act.or_else(|| stop.then(|| CallAct::StopWatching(id())))
            }
        }
    }

    /// Somebody in `rect`, which is one button, with others in it.
    fn tile(
        &self,
        ui: &mut Ui,
        rect: Rect,
        tiles: &Tiles,
        tile: &Tile,
        buttons: Option<&mut dyn FnMut(&mut Ui)>,
    ) -> Response {
        let pal = self.pal;
        let response = ui.interact(rect, tile.id, Sense::click());
        let spoken = tile.spoken();
        response.widget_info(|| WidgetInfo::labeled(WidgetType::Button, true, spoken.as_str()));
        right_click_opens(&response);
        let fill = match response.hovered() {
            true => lighten(pal.card, 0.02),
            false => pal.card,
        };
        ui.painter().rect_filled(rect, CARD_RADIUS, fill);
        if tile.mic == Mic::Speaking {
            let ring = Stroke::new(2.0, pal.green);
            ui.painter()
                .rect_stroke(rect, CARD_RADIUS, ring, StrokeKind::Inside);
        }
        let inside = UiBuilder::new().id(tile.id.with("inside")).max_rect(rect);
        let mut ui = ui.new_child(inside);
        if !self.call.phase.connected() {
            // As they were when the connection was lost.
            ui.multiply_opacity(0.5);
        }
        let (elided, foot) = match tiles.form {
            Form::Tall => {
                let size = tiles.face();
                self.tall(&mut ui, (rect, size), fill, tile, buttons)
            }
            Form::Slim => {
                let elided = self.slim(&mut ui, rect, fill, tile, buttons);
                (elided, rect.bottom())
            }
        };
        focus_ring(&ui, rect, f32::from(CARD_RADIUS), &response);
        let mut response = response.on_hover_cursor(egui::CursorIcon::PointingHand);
        // Their card opens below the name. Below a large tile it would lie on the controls.
        response.rect.max.y = foot;
        match elided {
            true => tile.tip(response, pal, tile.name),
            false if !tile.note.is_empty() => tile.tip(response, pal, ""),
            false => response,
        }
    }

    /// Whether the name had to be cut, and where it ends.
    fn tall(
        &self,
        ui: &mut Ui,
        (rect, size): (Rect, f32),
        fill: Color32,
        tile: &Tile,
        buttons: Option<&mut dyn FnMut(&mut Ui)>,
    ) -> (bool, f32) {
        let words = if tile.away { NOTE } else { 0.0 };
        let below = match buttons {
            Some(_) => BELOW + NAME + words + GAP + Size::Compact.height(),
            None => BELOW + NAME,
        };
        let top = rect.center().y - (size + below) / 2.0;
        let mut size = tile.face_size(size);
        size.x = size.x.min(rect.width() - 16.0);
        let face = Rect::from_min_size(pos2(rect.center().x - size.x / 2.0, top), size);
        self.face(ui, face, tile, fill);
        if tile.on_air != OnAir::No {
            let backing = ui.painter().add(Shape::Noop);
            let place = Rect::from_center_size(face.center_bottom(), vec2(rect.width(), MARK));
            let (_, pill) = row(ui, place, Align::Center, |ui| {
                share_pill(ui, self.pal, tile.on_air)
            });
            let backing_shape = RectShape::filled(pill.expand(2.0), MARK, fill);
            ui.painter().set(backing, backing_shape);
        }
        let across = rect.shrink2(vec2(10.0, 0.0));
        let line = |top: f32, height: f32| {
            Rect::from_min_size(pos2(across.left(), top), vec2(across.width(), height))
        };
        let name = line(face.bottom() + BELOW, NAME);
        let (elided, _) = row(ui, name, Align::Center, |ui| {
            ui.spacing_mut().item_spacing.x = 4.0;
            let mut room = name.width();
            for (icon, label) in tile.marks() {
                status_icon(ui, self.pal, icon, label, self.pal.text_muted);
                room -= 20.0;
            }
            self.name(ui, tile, room)
        });
        if tile.away {
            row(ui, line(name.bottom(), NOTE), Align::Center, |ui| {
                ui.add(plain(text(AWAY, 12.0, self.pal.text_dim)).truncate());
            });
        }
        if let Some(buttons) = buttons {
            let foot = line(name.bottom() + words + GAP, Size::Compact.height());
            row(ui, foot, Align::Center, |ui| {
                ui.spacing_mut().item_spacing.x = 4.0;
                buttons(ui);
            });
        }
        (elided, name.bottom())
    }

    /// Whether the name had to be cut.
    fn slim(
        &self,
        ui: &mut Ui,
        rect: Rect,
        fill: Color32,
        tile: &Tile,
        buttons: Option<&mut dyn FnMut(&mut Ui)>,
    ) -> bool {
        let inside = rect.shrink2(vec2(8.0, 0.0));
        let (elided, ()) = ends(
            ui,
            inside,
            |ui| {
                let (face, _) = ui.allocate_exact_size(tile.face_size(28.0), Sense::hover());
                self.face(ui, face, tile, fill);
                let mut room = ui.available_rect_before_wrap();
                if tile.on_air != OnAir::No {
                    // Below the name, which needs all of the width.
                    let (above, below) = room.split_top_bottom_at_y(room.center().y);
                    room = above.with_min_y(above.bottom() - 18.0);
                    let mark = below.with_max_y(below.top() + MARK);
                    row(ui, mark, Align::Min, |ui| {
                        share_pill(ui, self.pal, tile.on_air)
                    });
                }
                let (elided, _) = row(ui, room, Align::Min, |ui| {
                    ui.spacing_mut().item_spacing.x = 4.0;
                    self.name(ui, tile, room.width())
                });
                elided
            },
            |ui| {
                for (icon, label) in tile.marks() {
                    status_icon(ui, self.pal, icon, label, self.pal.text_muted);
                }
                // "Bring back" says that their screen is somewhere else.
                if let Some(buttons) = buttons {
                    buttons(ui);
                }
            },
        );
        elided
    }

    fn face(&self, ui: &Ui, rect: Rect, tile: &Tile, below: Color32) {
        if tile.screen {
            return self.own_picture(ui, rect);
        }
        let painter = ui.painter();
        paint_person(painter, self.pal, rect, tile.name, tile.presence(), below);
    }

    /// The name in at most `room`, and whether it had to be cut.
    fn name(&self, ui: &mut Ui, tile: &Tile, room: f32) -> bool {
        let font = FontId::new(13.5, medium());
        let you = tile.you.then_some(self.pal.text_dim);
        let look = (font, self.pal.text_bright);
        let (words, elided) = person_name(ui, tile.name, you, look, room);
        for words in words {
            let (rect, _) = ui.allocate_exact_size(words.size(), Sense::hover());
            put(ui, rect.left_center(), words);
        }
        elided
    }

    /// Everybody in one row, for the bar, while the screens have all of the
    /// stage. Whoever shares something comes first.
    pub(super) fn crowd(&self, ui: &mut Ui, area: Rect, card: &mut Card) -> Option<CallAct> {
        const SIDE: f32 = 36.0;
        let mut people: Vec<_> = self.call.people.iter().collect();
        people.sort_by_key(|who| load(who) == Load::Name);
        let mut act = None;
        row(ui, area, Align::Min, |ui| {
            ui.spacing_mut().item_spacing.x = GAP;
            let more = |count: usize| format!("{count} more");
            let label = more(people.len());
            let reserved = Button::neutral(&label).natural(ui) + GAP;
            let compact = |label| Button::primary(label).size(Size::Compact).natural(ui) + GAP;
            let (watch, back) = (compact("Watch"), compact("Bring back"));
            let you = self.about_you();
            let mut room = area.width() - you.face_size(SIDE).x;
            let mut shown = 0;
            for (i, who) in people.iter().enumerate() {
                let buttons = match load(who) {
                    Load::Name => 0.0,
                    Load::Offer => watch,
                    Load::Window => back + Size::Compact.height() + GAP,
                };
                room -= SIDE + GAP + buttons;
                let last = i + 1 == people.len();
                if room >= if last { 0.0 } else { reserved } {
                    shown = i + 1;
                }
            }
            let response = self.badge(ui, SIDE, &you);
            act = self.your_card(ui, &response, card);
            for who in &people[..shown] {
                let response = self.badge(ui, SIDE, &self.about(who));
                takes_focus(ui, &who.id, Spot::Person, &response);
                card(ui, &response, &who.code);
                act = self.offer(ui, who, true).or(act.take());
            }
            let rest = &people[shown..];
            if rest.is_empty() {
                return;
            }
            let trigger = Button::neutral(&more(rest.len())).show(ui, self.pal);
            popover(ui, self.pal, &trigger, 260.0, |ui| {
                ui.spacing_mut().item_spacing.y = 2.0;
                for who in rest {
                    let tile = self.about(who);
                    let response = NavRow::new(tile.name)
                        .avatar(tile.name, tile.presence())
                        .id_salt(&who.id)
                        .status(|ui| {
                            for (icon, label) in tile.marks() {
                                status_icon(ui, self.pal, icon, label, self.pal.text_muted);
                            }
                            share_pill(ui, self.pal, tile.on_air);
                        })
                        .show(ui, self.pal);
                    card(ui, &response, &who.code);
                }
            });
        });
        act
    }

    /// Somebody as an avatar with a mark.
    fn badge(&self, ui: &mut Ui, side: f32, tile: &Tile) -> Response {
        let (rect, _) = ui.allocate_exact_size(tile.face_size(side), Sense::hover());
        let response = ui.interact(rect, tile.id, Sense::click());
        let spoken = tile.spoken();
        response.widget_info(|| WidgetInfo::labeled(WidgetType::Button, true, spoken.as_str()));
        right_click_opens(&response);
        self.face(ui, rect, tile, self.pal.stage);
        if let Some((icon, _)) = tile.marks().next() {
            let at = rect.right_bottom() - vec2(4.0, 4.0);
            ui.painter().circle_filled(at, 9.0, self.pal.stage);
            let mark = Rect::from_center_size(at, Vec2::splat(13.0));
            icons::paint(ui, icon, mark, self.pal.text);
        }
        focus_ring(ui, rect, f32::from(CONTROL_RADIUS), &response);
        let response = response.on_hover_cursor(egui::CursorIcon::PointingHand);
        tile.tip(response, self.pal, &spoken)
    }

    /// Your own screen and what you can do about it.
    fn own_screen(&self, ui: &mut Ui, rect: Rect) -> Option<CallAct> {
        ui.painter().rect_filled(rect, CARD_RADIUS, self.pal.card);
        let builder = UiBuilder::new()
            .id(Id::new("call own screen"))
            .max_rect(rect);
        ui.scope_builder(builder, |ui| {
            self.own_words(ui, rect.shrink(EDGE), rect.width() >= LYING)
        })
        .inner
    }

    fn own_words(&self, ui: &mut Ui, rect: Rect, lying: bool) -> Option<CallAct> {
        let pal = self.pal;
        let picture = match lying {
            true => {
                let width = (rect.height() * 16.0 / 9.0).min(0.5 * rect.width());
                rect.with_max_x(rect.left() + width)
            }
            false => rect.with_max_y(rect.top() + rect.width() * 9.0 / 16.0),
        };
        self.own_picture(ui, picture);
        let own = OwnState::of(self.call);
        let beside = rect.with_min_x(picture.right() + 20.0);
        let title = own.lines(ui, if lying { beside.width() } else { rect.width() });
        let words = match lying {
            true => {
                let more = (title.len() - 1) as f32 * LINE;
                let tall = WORDS + more + 12.0 + Size::Regular.height();
                Rect::from_center_size(beside.center(), vec2(beside.width(), tall))
            }
            false => rect.with_min_y(picture.bottom() + GAP),
        };
        ui.scope_builder(UiBuilder::new().max_rect(words), |ui| {
            ui.spacing_mut().item_spacing.y = 4.0;
            ui.horizontal(|ui| {
                ui.set_min_height(18.0);
                match self.call.share {
                    Share::Live | Share::Paused => share_pill(ui, pal, self.call.on_air),
                    _ => spinner(ui, pal, 16.0),
                }
            });
            for line in title {
                ui.add(plain(strong(line, 15.0, pal.text_bright)).truncate());
            }
            ui.add(plain(text(own.sub, 12.5, pal.text_muted)).truncate());
        });
        let size = match lying {
            true => Size::Regular,
            false => Size::Compact,
        };
        let foot = words.with_min_y(words.bottom() - size.height());
        row(ui, foot, Align::Min, |ui| {
            ui.spacing_mut().item_spacing.x = GAP;
            self.own_buttons(ui, size)
        })
        .0
    }

    /// What the others get, as large as it fits into `rect`.
    fn own_picture(&self, ui: &Ui, rect: Rect) {
        let pal = self.pal;
        let radius = f32::from(CONTROL_RADIUS).min(rect.height() / 7.0);
        ui.painter().rect_filled(rect, radius, pal.stage);
        let paused = self.call.on_air == OnAir::Paused;
        if let Some(texture) = &self.call.preview {
            let size = texture.size_vec2();
            let scale = (rect.width() / size.x).min(rect.height() / size.y);
            let place = Rect::from_center_size(rect.center(), size * scale);
            let tint = match paused {
                true => Color32::from_gray(80),
                false => Color32::WHITE,
            };
            let picture = egui::Image::new(texture).tint(tint).corner_radius(radius);
            picture.paint_at(ui, place);
        }
        let icon = match (paused, &self.call.preview) {
            (true, _) => Icon::Pause,
            (false, None) => Icon::Monitor,
            (false, Some(_)) => return,
        };
        let side = (rect.height() * 0.5).min(32.0);
        let place = Rect::from_center_size(rect.center(), Vec2::splat(side));
        icons::paint(ui, icon, place, pal.text);
    }

    fn own_buttons(&self, ui: &mut Ui, size: Size) -> Option<CallAct> {
        let first = match self.call.share {
            Share::Live => Some((Button::neutral("Pause"), CallAct::PauseShare)),
            Share::Paused => Some((Button::primary("Resume"), CallAct::ResumeShare)),
            _ => None,
        };
        let change = Button::neutral("Change source").icon(Icon::Window);
        let change = first.is_some().then_some((change, CallAct::ChangeShare));
        let stop = (Button::danger("Stop sharing"), CallAct::StopShare);
        let stop = (self.call.share != Share::Stopping).then_some(stop);
        let all = [first, change, stop].into_iter().flatten();
        let all: Vec<_> = all.map(|(it, act)| (it.size(size), act)).collect();
        // Where not all words fit, the ones that matter least are an icon.
        let needs: f32 = all.iter().map(|(it, _)| it.natural(ui) + GAP).sum();
        let short = needs - GAP > ui.available_width();
        let mut chosen = None;
        for (button, act) in all {
            let button = match act {
                CallAct::ChangeShare => button.short(short),
                _ => button,
            };
            if button.show(ui, self.pal).clicked() {
                chosen = Some(act);
            }
        }
        chosen
    }
}

fn load(who: &Caller) -> Load {
    match &who.screen {
        Screen::Offered { .. } => Load::Offer,
        Screen::Watched(Watched {
            placement: Placement::Window(_),
            ..
        }) => Load::Window,
        Screen::None | Screen::Watched(_) => Load::Name,
    }
}

/// What your screen does, and what that means for the others.
struct OwnState {
    what: String,
    /// The end of the same sentence, about its sound.
    sound: Option<String>,
    sub: &'static str,
}

impl OwnState {
    fn of(call: &CallModel) -> Self {
        let name = call.source.as_deref();
        let (what, sub) = match call.share {
            Share::Starting => (
                format!("Starting to share {}…", name.unwrap_or("your screen")),
                "Nobody sees it yet.",
            ),
            Share::Changing => (
                format!("Switching to {}…", name.unwrap_or("another screen")),
                "Until then nothing changes for the others.",
            ),
            Share::Paused => (
                format!("{} is paused", name.unwrap_or("Your screen")),
                "Nobody sees it until you resume.",
            ),
            Share::Stopping => ("Stopping…".to_owned(), ""),
            _ => {
                let sound = match &call.sound {
                    Some(app) => format!("with sound from {app}."),
                    None => "without sound.".to_owned(),
                };
                return Self {
                    what: format!("You're sharing {},", name.unwrap_or("your screen")),
                    sound: Some(sound),
                    sub: "Everyone in this call can see it.",
                };
            }
        };
        Self {
            what,
            sound: None,
            sub,
        }
    }

    fn title(&self) -> String {
        match &self.sound {
            Some(sound) => format!("{} {sound}", self.what),
            None => self.what.clone(),
        }
    }

    /// The title on one line, or on two where that is too short. Whatever the name of a window
    /// is, nobody has to guess whether its sound goes along.
    fn lines(&self, ui: &Ui, width: f32) -> Vec<String> {
        let title = self.title();
        let font = FontId::new(15.0, medium());
        let all = ui
            .painter()
            .layout_no_wrap(title.clone(), font, Color32::WHITE);
        match &self.sound {
            Some(sound) if all.size().x > width => vec![self.what.clone(), sound.clone()],
            _ => vec![title],
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::model::testing::{OFFERED, call, person, watched};
    use super::*;
    use crate::ui::testing::Bench;
    use clarity_identity::Contacts;
    use egui::Key;

    /// The stage of a normal window without and with a chat beside it, of the smallest one, and of
    /// a large one.
    const STAGES: [Vec2; 4] = [
        vec2(1056.0, 708.0),
        vec2(716.0, 708.0),
        vec2(636.0, 436.0),
        vec2(1616.0, 916.0),
    ];
    const FILM: f32 = 16.0 / 9.0;
    /// What people share: a film, a display, a square, a phone, and a very wide display.
    const SHAPES: [f32; 5] = [FILM, 1.6, 1.0, 9.0 / 16.0, 21.0 / 9.0];

    fn stage(size: Vec2) -> Rect {
        Rect::from_min_size(pos2(304.0, 88.0), size)
    }

    /// Every plan with these numbers of people, whatever they do, and with room in the bar or not.
    fn plans(size: Vec2, ratios: &[f32], own: bool) -> Vec<(usize, Plan)> {
        let mut plans = vec![];
        for count in 1..=12 {
            for load in [Load::Name, Load::Offer, Load::Window] {
                for bar in [true, false] {
                    let plan = Plan::new(stage(size), ratios, own, (count, load), bar);
                    plans.push((count, plan));
                }
            }
        }
        plans
    }

    #[test]
    fn a_watched_screen_uses_every_pixel_the_stage_has_for_it() {
        for size in STAGES {
            for ratio in SHAPES {
                for (count, plan) in plans(size, &[ratio], false) {
                    let [screen] = plan.screens[..] else {
                        panic!("one screen")
                    };
                    let (wide, high) = (screen.width() / size.x, screen.height() / size.y);
                    assert!(
                        wide > 0.999 || high > 0.999,
                        "{ratio} with {count} people is {screen:?} of {size:?}"
                    );
                    assert!((screen.aspect_ratio() / ratio - 1.0).abs() < 0.001);
                    assert!(stage(size).expand(0.5).contains_rect(screen));
                }
            }
        }
    }

    #[test]
    fn two_screens_are_beside_or_below_each_other_whichever_shows_more() {
        let area = |rects: &[Rect]| rects.iter().map(Rect::area).sum::<f32>();
        for size in STAGES {
            for (one, other) in SHAPES
                .into_iter()
                .flat_map(|one| SHAPES.map(|two| (one, two)))
            {
                for (_, plan) in plans(size, &[one, other], false) {
                    let [first, second] = plan.screens[..] else {
                        panic!("two screens")
                    };
                    assert!(stage(size).expand(0.5).contains_rect(first.union(second)));
                    let height = size.y.min((size.x - GAP) / (one + other));
                    let width = size.x.min((size.y - GAP) / (1.0 / one + 1.0 / other));
                    let beside = height * height * (one + other);
                    let below = width * width * (1.0 / one + 1.0 / other);
                    let shown = area(&plan.screens);
                    assert!(
                        shown >= 0.98 * beside.max(below),
                        "{one} and {other} in {size:?}"
                    );
                    let gaps = (second.min - first.max).max_elem();
                    assert!((gaps - GAP).abs() < 0.5, "{gaps} between them");
                }
            }
        }
        let films = |size| Plan::new(stage(size), &[FILM; 2], false, (3, Load::Name), true).screens;
        let wide = films(vec2(1616.0, 916.0));
        assert_eq!(wide[0].top(), wide[1].top());
        let narrow = films(vec2(716.0, 708.0));
        assert_eq!(narrow[0].left(), narrow[1].left());
    }

    #[test]
    fn people_only_get_room_that_no_screen_can_use() {
        for size in STAGES {
            for ratio in SHAPES {
                for ratios in [&[ratio][..], &[FILM, ratio]] {
                    for (_, plan) in plans(size, ratios, false) {
                        let Some(tiles) = &plan.tiles else { continue };
                        assert!(stage(size).contains_rect(tiles.area));
                        for screen in &plan.screens {
                            assert!(!screen.shrink(0.5).intersects(tiles.area));
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn people_stand_where_the_picture_leaves_room_or_in_the_bar() {
        let plan = |size, ratio, load| Plan::new(stage(size), &[ratio], false, (4, load), true);
        // There is a strip below a film.
        for (size, load) in [
            (STAGES[0], Load::Offer),
            (STAGES[1], Load::Offer),
            (STAGES[2], Load::Name),
        ] {
            let plan = plan(size, FILM, load);
            let tiles = plan.tiles.expect("a strip");
            assert!(tiles.area.top() >= plan.screens[0].bottom(), "in {size:?}");
            assert!(tiles.needs() <= tiles.area.height(), "it does not scroll");
        }
        // A square leaves room at its side.
        let square = plan(STAGES[0], 1.0, Load::Offer);
        let tiles = square.tiles.expect("a column");
        assert!(tiles.area.left() >= square.screens[0].right());
        // Where they would need more than one line, or in a large window, there is none.
        for (size, load) in [(STAGES[2], Load::Offer), (STAGES[3], Load::Name)] {
            let film = plan(size, FILM, load);
            assert_eq!(film.tiles, None);
            let aside = film.screens[0].center().x - stage(size).center().x;
            assert!(aside.abs() < 0.5, "it is in the middle");
        }
    }

    /// A few pixels were left over, and half of them were a black line below the header.
    #[test]
    fn a_picture_is_in_the_middle_or_touches_the_header() {
        for size in STAGES {
            for ratio in SHAPES {
                for (_, plan) in plans(size, &[ratio], false) {
                    if plan.tiles.is_some() {
                        continue;
                    }
                    let above = plan.screens[0].top() - stage(size).top();
                    let below = stage(size).bottom() - plan.screens[0].bottom();
                    let middle = (above - below).abs() < 0.5 && above >= 8.0;
                    assert!(middle || above == 0.0, "{ratio} in {size:?}: {above}");
                }
            }
        }
    }

    /// They were lines of a list in a window that had room for all of the faces.
    #[test]
    fn everybody_has_a_face_where_there_is_room_for_it() {
        let beside_a_chat = vec2(300.0, 436.0);
        for (size, count, columns, face) in [(beside_a_chat, 4, 2, 71.0), (STAGES[2], 10, 4, 40.0)]
        {
            let plan = Plan::new(stage(size), &[], false, (count, Load::Offer), true);
            let tiles = plan.tiles.expect("everybody is on the stage");
            assert_eq!((tiles.form, tiles.columns), (Form::Tall, columns));
            assert!(tiles.face() >= face, "{count}: {}", tiles.face());
            assert!(tiles.needs() <= tiles.area.height());
        }
    }

    /// The last ones had to be scrolled to, though closer together there is room for all.
    #[test]
    fn slim_tiles_move_closer_before_somebody_is_out_of_sight() {
        let small = stage(STAGES[2]);
        let below_your_screen = Plan::new(small, &[], true, (9, Load::Offer), true);
        let below_two = Plan::new(small, &[0.96, FILM], false, (10, Load::Offer), true);
        for plan in [below_your_screen, below_two] {
            let tiles = plan.tiles.expect("everybody is on the stage");
            assert_eq!((tiles.form, tiles.columns), (Form::Slim, 3));
            assert!(tiles.needs() <= tiles.area.height());
        }
        // With few people long names get more room.
        let few = Tiles::slim(small.shrink(EDGE), 4, Load::Offer);
        assert_eq!((few.columns, few.size.x), (2, 240.0));
    }

    #[test]
    fn the_people_below_your_own_screen_fill_rows_as_wide_as_it_is() {
        for size in STAGES {
            for count in [2, 3, 6] {
                let plan = Plan::new(stage(size), &[], true, (count, Load::Offer), true);
                let own = plan.own.expect("you share something");
                let tiles = plan.tiles.expect("everybody is on the stage");
                let cells: Vec<_> = tiles.cells(tiles.area).collect();
                let row = cells[0].union(cells[tiles.columns - 1]);
                assert!((row.left() - own.left()).abs() < 0.5, "{count} in {size:?}");
                assert!((row.right() - own.right()).abs() < 0.5, "{count}: {row:?}");
                assert_eq!(count % tiles.columns, 0, "nobody is alone below the others");
                assert!(row.height() < own.height(), "yours is the largest");
            }
        }
    }

    #[test]
    fn two_people_stand_beside_each_other() {
        for size in STAGES {
            for load in [Load::Name, Load::Offer] {
                let plan = Plan::new(stage(size), &[], false, (2, load), true);
                let tiles = plan.tiles.expect("everybody is on the stage");
                let cells: Vec<_> = tiles.cells(tiles.area).collect();
                assert_eq!(cells[0].top(), cells[1].top(), "in {size:?}");
                assert_eq!(cells[1].left() - cells[0].right(), GAP);
            }
        }
    }

    #[test]
    fn tiles_grow_to_the_room_and_leave_the_fewest_holes() {
        // Four people fill two rows of two, not three and one, also where a row of four fits.
        assert_eq!(grid(vec2(860.0, 600.0), 4, 260.0).0, 2);
        assert_eq!(grid(vec2(1900.0, 1200.0), 4, 480.0).0, 2);
        assert_eq!(grid(vec2(1200.0, 300.0), 4, 260.0).0, 4);
        assert_eq!(grid(Vec2::ZERO, 0, 260.0).1, Vec2::ZERO);
        // No other number of columns makes them much larger.
        for size in STAGES {
            for count in 1..=12 {
                let (_, chosen) = grid(size, count, f32::INFINITY);
                for columns in 1..=count {
                    let rows = count.div_ceil(columns);
                    let free = size - GAP * vec2(columns as f32 - 1.0, rows as f32 - 1.0);
                    let most = free / vec2(columns as f32, rows as f32);
                    let height = most.y.min(most.x / 1.3);
                    assert!(
                        chosen.y >= 0.89 * height,
                        "{count} in {columns} columns of {size:?}"
                    );
                }
            }
        }
    }

    #[test]
    fn people_are_only_piled_up_where_two_do_not_fit_beside_each_other() {
        for size in STAGES {
            for count in 3..=12 {
                let columns = grid(size - Vec2::splat(2.0 * EDGE), count, 320.0).0;
                assert!(columns > 1, "{count} people in {size:?}");
            }
        }
        // Beside a picture.
        assert_eq!(grid(vec2(200.0, 684.0), 4, 240.0).0, 1);
    }

    #[test]
    fn every_tile_is_inside_and_apart_from_the_others() {
        let all = STAGES.into_iter().flat_map(|size| {
            let alone = plans(size, &[], false);
            let own = plans(size, &[], true);
            let watching = plans(size, &[FILM], false);
            [alone, own, watching].concat()
        });
        for (count, plan) in all {
            let Some(tiles) = &plan.tiles else { continue };
            // As the page draws it: what does not fit scrolls.
            let tall = tiles.area.height().max(tiles.needs());
            let area = Rect::from_min_size(tiles.area.min, vec2(tiles.area.width(), tall));
            let cells: Vec<_> = tiles.cells(area).collect();
            assert_eq!(cells.len(), count);
            let least = tiles.form.least(tiles.load);
            for (i, cell) in cells.iter().enumerate() {
                assert!(area.expand(0.5).contains_rect(*cell), "{count}: {cell:?}");
                assert!(cell.height() + 0.5 >= least.y, "{count}: {cell:?}");
                for other in &cells[..i] {
                    assert!(!cell.shrink(0.5).intersects(*other), "{count}");
                }
            }
        }
    }

    #[test]
    fn your_own_screen_lies_above_the_people_and_both_are_in_the_middle() {
        for size in STAGES {
            for (count, plan) in plans(size, &[], true) {
                let own = plan.own.expect("you share something");
                let tiles = plan.tiles.expect("everybody is on the stage");
                assert!(stage(size).contains_rect(own));
                assert!(own.bottom() < tiles.area.top(), "{count} in {size:?}");
                let ends = tiles.area.center().y + tiles.needs().min(tiles.area.height()) / 2.0;
                let (above, below) = (own.top() - stage(size).top(), stage(size).bottom() - ends);
                assert!((above - below).abs() < 1.0, "{above} and {below}");
                assert_eq!(own.center().x, tiles.area.center().x);
            }
        }
    }

    type Call = (CallModel, Vec<CallAct>);

    /// The stage of a call, and what was chosen on it.
    fn bench(size: Vec2, call: CallModel) -> Bench<Call> {
        Bench::sized(size, (call, vec![]), |ui, (call, acts)| {
            let contacts = Contacts::default();
            let stage = Stage {
                pal: &Palette::clarity(),
                names: Names::new(&contacts, &[]),
                me: "me",
                call,
            };
            let plan = stage.plan(ui.max_rect(), true);
            acts.extend(stage.show(ui, &plan, &mut |_, _, _| {}));
        })
    }

    #[test]
    fn watch_can_be_reached_directly_and_is_a_button_of_its_own() {
        let mut bench = bench(STAGES[0], call(vec![person("dan", OFFERED)]));
        bench.focus("Watch");
        bench.step(vec![]);
        assert_eq!(bench.focused(), "Watch");
        bench.key(Key::Enter);
        assert_eq!(bench.state.1, [CallAct::Watch("PA_dan".into())]);
        // The tile around it is another one, and asks for nothing.
        bench.click_at(bench.get("dan, Mic on, Sharing a screen").rect.min + vec2(9.0, 9.0));
        assert_eq!(bench.state.1.len(), 1);
    }

    #[test]
    fn the_focus_stays_with_somebody_while_others_come_go_and_mute() {
        let people = vec![person("eve", Screen::None), person("dan", OFFERED)];
        let mut bench = bench(STAGES[0], call(people));
        bench.focus("Watch");
        bench.step(vec![]);
        type Change = fn(&mut CallModel);
        let changes: [(&str, Change); 4] = [
            ("Eve muted", |call| call.people[0].mic = Mic::Muted),
            ("Dan muted", |call| call.people[1].mic = Mic::Muted),
            ("Eve left", |call| drop(call.people.remove(0))),
            ("you share too", |call| call.share = Share::Starting),
        ];
        for (what, change) in changes {
            change(&mut bench.state.0);
            bench.step(vec![]);
            assert_eq!(bench.focused(), "Watch", "{what}");
        }
    }

    #[test]
    fn a_fifth_screen_waits_until_one_of_four_is_closed_including_windows() {
        let away = |code| person(code, Screen::Watched(watched(Placement::own_window())));
        let people = vec![
            away("dan"),
            away("eve"),
            away("uma"),
            away("li"),
            person("mara", OFFERED),
        ];
        let mut bench = bench(STAGES[0], call(people));
        assert!(!bench.get("Watch").enabled);
        bench.state.0.people[0].screen = OFFERED;
        bench.step(vec![]);
        let mut offers = bench.seen().filter(|seen| seen.name == "Watch");
        assert!(offers.all(|watch| watch.enabled));
    }

    #[test]
    fn three_and_four_pictures_fit_without_distortion_or_overlap() {
        for size in STAGES {
            for shapes in [&[FILM; 3][..], &[FILM; 4], &[0.35, 1.0, 2.0, 3.5]] {
                let (screens, used) = pictures(size, shapes);
                assert_eq!(screens.len(), shapes.len());
                let bounds = Rect::from_min_size(egui::Pos2::ZERO, used);
                assert!(used.x <= size.x + 0.5 && used.y <= size.y + 0.5);
                for (i, screen) in screens.iter().enumerate() {
                    assert!(bounds.expand(0.5).contains_rect(*screen));
                    assert!((screen.aspect_ratio() - shapes[i]).abs() < 0.001);
                    assert!(screens[..i].iter().all(|other| !other.intersects(*screen)));
                }
            }
        }
        let size = vec2(1288.0, 728.0);
        let (four, _) = pictures(size, &[FILM; 4]);
        assert_eq!(four[0].size(), vec2(640.0, 360.0));
        assert_eq!(four[3].min, pos2(648.0, 368.0));
        let (three, _) = pictures(size, &[FILM; 3]);
        assert_eq!(three[2].center().x, size.x / 2.0);
    }

    #[test]
    fn somebody_whose_screen_has_a_window_can_be_brought_back_from_their_tile() {
        let dan = person("dan", Screen::Watched(watched(Placement::own_window())));
        let mut bench = bench(STAGES[0], call(vec![dan]));
        assert!(bench.has("dan, Mic on, Sharing a screen, In its own window"));
        bench.click("Bring back");
        bench.click("Stop watching");
        let who = || "PA_dan".to_owned();
        let expected = [CallAct::BringBack(who()), CallAct::StopWatching(who())];
        assert_eq!(bench.state.1, expected);
    }

    /// Two buttons left "…" of the name, and half of the mark that they are live.
    #[test]
    fn a_name_and_its_mark_have_room_beside_bring_back() {
        let mut lines = 0;
        for size in STAGES {
            for others in [0, 1, 3, 6] {
                let away = Screen::Watched(watched(Placement::own_window()));
                let mut dan = person("Alexandra", away);
                (dan.mic, dan.volume) = (Mic::Muted, crate::volume::Volume::Muted(80));
                let ada = person("ada", Screen::Watched(watched(Placement::Stage)));
                let more = (0..others).map(|i| person(&format!("guest {i}"), Screen::None));
                let call = call([dan, ada].into_iter().chain(more).collect());
                let bench = bench(size, call);
                if !bench.has("Bring back") {
                    // They are in the bar below.
                    continue;
                }
                lines += 1;
                let what = format!("{others} others in {size:?}");
                assert_eq!(bench.shortened(), [""; 0], "{what}");
                let stop = bench.get("Bring back").rect;
                let name = bench.text("Alexandra");
                let live = bench
                    .texts()
                    .into_iter()
                    .filter(|(text, ..)| text == "LIVE");
                let near = |place: &Rect| (place.center().x - name.left()).abs() < 60.0;
                let mut live = live.map(|(_, place, ..)| place).filter(near);
                let live = live.next().expect("the mark of Alexandra");
                let beside = stop.y_range().intersects(name.y_range());
                assert!(
                    !beside || name.right().max(live.right()) < stop.left(),
                    "{what}"
                );
            }
        }
        assert!(lines >= 8, "only {lines} were drawn on the stage");
    }

    #[test]
    fn a_silent_person_says_why_on_the_tile() {
        let mut dan = person("dan", Screen::None);
        dan.volume = crate::volume::Volume::Muted(80);
        let mut eve = person("eve", Screen::None);
        eve.mic = Mic::Muted;
        let bench = bench(STAGES[0], call(vec![dan, eve]));
        assert!(bench.has("dan, Mic on, Muted for you"));
        assert!(bench.has("eve, Muted"));
    }

    #[test]
    fn what_you_share_is_named_in_every_state() {
        for share in [Share::Starting, Share::Live, Share::Paused, Share::Changing] {
            let mut call = call(vec![]);
            call.share = share;
            call.source = Some("Ridge loop".into());
            let own = OwnState::of(&call);
            assert!(own.title().contains("Ridge loop"), "{}", own.title());
            assert!(!own.sub.is_empty());
            // Not every desktop tells what was chosen.
            call.source = None;
            let title = OwnState::of(&call).title();
            assert!(
                title.contains("screen") || title.contains("Screen"),
                "{title}"
            );
        }
    }

    #[test]
    fn your_own_screen_says_whose_sound_goes_along_whatever_its_name_is() {
        let shared = |source: &str, sound: Option<&str>| {
            let mut call = call(vec![person("dan", Screen::None)]);
            (call.share, call.on_air) = (Share::Live, OnAir::Live);
            call.source = Some(source.into());
            call.sound = sound.map(str::to_owned);
            call
        };
        let bench_of = |size, source, sound| bench(size, shared(source, sound));
        let one = bench_of(STAGES[0], "Display 1", Some("Halo"));
        assert!(one.has("You're sharing Display 1, with sound from Halo."));
        let one = bench_of(STAGES[0], "Display 1", None);
        assert!(one.has("You're sharing Display 1, without sound."));
        // A long name gives way, and the rest of the sentence never does.
        let window = "Evening walk along the ridge and back through the woods, part 2";
        for size in STAGES {
            let bench = bench_of(size, window, Some("Halo"));
            let sound = bench.text("with sound from Halo.");
            for cut in bench.shortened() {
                assert!(cut.starts_with("You're sharing Evening"), "{cut}");
            }
            assert!(
                sound.bottom() < bench.text("Stop sharing").top(),
                "{size:?}"
            );
        }
    }

    #[test]
    fn your_own_tile_says_the_same_to_whoever_looks_closer() {
        let dan = person("dan", Screen::Watched(watched(Placement::Stage)));
        let mut call = call(vec![dan]);
        let me = "me, Muted, you";
        let bench = bench(STAGES[0], call.clone());
        assert_eq!(bench.get(me).description, None);
        call.share = Share::Live;
        call.source = Some("Display 1".into());
        let mut bench = self::bench(STAGES[0], call);
        let words = "You're sharing Display 1, without sound.";
        assert_eq!(bench.get(me).description.as_deref(), Some(words));
        bench.point_at(bench.get(me).rect.center());
        bench.wait(1.0);
        bench.wait(1.0);
        assert!(bench.has(words));
    }

    #[test]
    fn your_own_screen_can_be_paused_changed_and_stopped() {
        let mut call = call(vec![person("dan", Screen::None)]);
        (call.share, call.on_air) = (Share::Live, OnAir::Live);
        let mut bench = bench(STAGES[0], call);
        for button in ["Pause", "Change source", "Stop sharing"] {
            bench.click(button);
        }
        let expected = [
            CallAct::PauseShare,
            CallAct::ChangeShare,
            CallAct::StopShare,
        ];
        assert_eq!(bench.state.1, expected);
        (bench.state.0.share, bench.state.0.on_air) = (Share::Paused, OnAir::Paused);
        bench.step(vec![]);
        assert!(!bench.has("Pause"));
        bench.click("Resume");
        assert_eq!(bench.state.1.last(), Some(&CallAct::ResumeShare));
        // Too early to do anything but to give up.
        bench.state.0.share = Share::Starting;
        bench.step(vec![]);
        assert!(!bench.has("Pause") && !bench.has("Change source"));
        assert!(bench.has("Stop sharing"));
    }

    #[test]
    fn the_words_on_your_own_screen_are_never_cut() {
        for size in STAGES.into_iter().chain([vec2(274.0, 436.0)]) {
            for (share, on_air, first) in [
                (Share::Live, OnAir::Live, "Pause"),
                (Share::Paused, OnAir::Paused, "Resume"),
            ] {
                let mut call = call(vec![person("dan", Screen::None)]);
                (call.share, call.on_air) = (share, on_air);
                call.sound = Some("Halo".into());
                let bench = bench(size, call);
                assert_eq!(bench.shortened(), [""; 0], "{size:?}");
                let stop = bench.text("Stop sharing");
                assert!(bench.text(first).right() < stop.left(), "{size:?}");
                assert!(bench.has("Change source"), "{size:?}");
            }
        }
    }

    #[test]
    fn the_bar_shows_who_shares_first_and_keeps_the_rest_in_a_list() {
        let mut people: Vec<_> = ["ann", "ben", "cleo", "dora", "emil", "fay", "gus"]
            .map(|code| person(code, Screen::None))
            .into();
        people[6].screen = OFFERED;
        let mut bench = Bench::new((call(people), vec![]), |ui, (call, acts): &mut Call| {
            let contacts = Contacts::default();
            let stage = Stage {
                pal: &Palette::clarity(),
                names: Names::new(&contacts, &[]),
                me: "me",
                call,
            };
            let place = Rect::from_min_size(pos2(16.0, 600.0), vec2(340.0, 72.0));
            acts.extend(stage.crowd(ui, place, &mut |_, _, _| {}));
        });
        let gus = bench.get("gus, Mic on, Sharing a screen").rect;
        assert!(gus.left() < bench.get("ann, Mic on").rect.left());
        bench.click("Watch");
        assert_eq!(bench.state.1, [CallAct::Watch("PA_gus".into())]);
        let names = bench.names();
        let more = names.iter().find_map(|name| name.strip_suffix(" more"));
        let more: usize = more.expect("no room for all").parse().expect("a number");
        let shown = names
            .iter()
            .filter(|name| name.contains(", Mic on"))
            .count();
        assert_eq!(shown + more, 7);
        bench.click(&format!("{more} more"));
        for hidden in ["ann", "ben", "cleo", "dora", "emil", "fay"]
            .iter()
            .rev()
            .take(more)
        {
            assert!(bench.has(hidden), "{hidden} is in the list");
        }
        bench.assert_no_id_clash();
    }
}
