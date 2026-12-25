//! GIFs in conversations and in the panel to pick one. They come through the group's own server,
//! play while somebody can see them, and have their place before they are here.
//!
//! [`Gifs`] belongs to the connection to a server. Drawing asks it for the picture of a place, and
//! says with that what is on screen. [`Gifs::drive`] does the rest between two frames. So a GIF
//! that nobody draws is neither loaded nor read, and is soon forgotten.

mod fetch;
mod film;
mod load;
mod panel;
mod search;
#[cfg(test)]
mod tests;

use std::{
    cell::RefCell,
    collections::{HashMap, HashSet},
};

use clarity_protocol::GifLink;
use egui::{
    Align2, Color32, Context, CornerRadius, FontId, Id, Rect, Response, Sense, TextureHandle,
    TextureOptions, Ui, UiBuilder, Vec2, WidgetInfo, WidgetType, accesskit, vec2,
};
use tokio::runtime::Handle;

use crate::{
    icons::{self, Icon},
    theme::{CONTROL_RADIUS, Palette, bold},
    ui::{Button, IconButton, Size, centered_text, describe, focus_ring, place},
};
#[cfg(any(test, debug_assertions))]
use clarity_protocol::GifPage;
use fetch::{Failure, Of, Way};
use film::{Film, Next};
use load::{Loads, Look};
use panel::Panel;

/// The pass of a server that is not there. Nothing is asked for with it.
#[cfg(any(test, debug_assertions))]
pub const DEMO: &str = "demo";

/// The largest place in a conversation, and the least side of any.
const LARGEST: Vec2 = vec2(400.0, 300.0);
const LEAST: f32 = 44.0;
/// For a link that does not say.
const USUAL: (u16, u16) = (320, 240);
/// Loads and opens what is this close to the view.
const NEAR: f32 = 400.0;
/// What takes longer than this gets a sign, in seconds.
const LATE: f64 = 0.5;
/// GIFs change together in steps of this length, or the app would be drawn again for each of them.
const STEP: f64 = 0.02;
/// The most pixels of all open files together. Each needs a few whole pictures in memory.
const OPEN: usize = 12 * 1024 * 1024;
/// How many files are read at once until their first picture is here.
const OPENING: usize = 3;

/// What stands for a GIF where there is no picture.
pub fn label(title: &str) -> String {
    match title {
        "" => "GIF".into(),
        title => format!("GIF: {title}"),
    }
}

/// How large the place of a GIF is, which is known before it is here.
fn size_of(link: &GifLink, width: f32) -> Vec2 {
    let (own_width, own_height) = link.size.unwrap_or(USUAL);
    let own = vec2(own_width.into(), own_height.into());
    let most = vec2(LARGEST.x.min(width), LARGEST.y);
    (own * (most / own).min_elem().min(1.0)).max(Vec2::splat(LEAST))
}

/// What one place shows.
///
/// ```text
/// Empty | Resting  --a file is here-->                         Opening
/// Opening          --its first picture is here-->              Running, or Resting without room
/// Opening          --it has none-->                            as before. The file is broken
/// Running          --moves, and the next picture is due-->     Running
/// Running          --moves, and the file has only this one-->  Whole
/// Running          --stands, and another needs the room-->     Resting
/// Empty            --the same GIF shows elsewhere-->           Resting, with that picture
/// any              --far out of view for a frame-->            dropped
/// ```
///
/// Only a Running one that moves takes time. It stands when it is stopped, out of view or in a
/// window behind another, and goes on where it was. The small picture is a file of its own, after
/// which a place is Resting. What is on screen never goes away for something that is not here yet.
#[derive(Default)]
enum Shown {
    #[default]
    Empty,
    Opening {
        film: Film,
        of: Of,
        /// Shows until then.
        before: Option<TextureHandle>,
        /// There is room to leave the file open.
        stays: bool,
    },
    Running {
        film: Film,
        picture: TextureHandle,
        /// When the next one follows.
        due: f64,
    },
    /// There is more in the file, which has to be opened for that.
    Resting(TextureHandle),
    /// This is all there is.
    Whole(TextureHandle),
}

impl Shown {
    fn picture(&self) -> Option<&TextureHandle> {
        match self {
            Self::Empty => None,
            Self::Opening { before, .. } => before.as_ref(),
            Self::Running { picture, .. } | Self::Resting(picture) | Self::Whole(picture) => {
                Some(picture)
            }
        }
    }

    /// The pixels of its open file.
    fn open(&self) -> usize {
        match self {
            Self::Opening { film, .. } | Self::Running { film, .. } => film.area,
            _ => 0,
        }
    }

    fn begin(&mut self, film: Film, of: Of, stays: bool) {
        let before = match std::mem::take(self) {
            Self::Resting(picture) => Some(picture),
            _ => None,
        };
        *self = Self::Opening {
            film,
            of,
            before,
            stays,
        };
    }

    /// Shows the next picture if it is time for it. Returns the file if there is none in it.
    fn turn(&mut self, moves: bool, ctx: &Context) -> Option<Of> {
        // A frame is on screen a little after it began.
        let (now, frame) = ctx.input(|i| (i.time, f64::from(i.predicted_dt)));
        let step = |due: f64| (due / STEP).round() * STEP;
        *self = match std::mem::take(self) {
            Self::Opening {
                film,
                of,
                before,
                stays,
            } => match film.next() {
                Next::Picture(next) => {
                    // The one before may show in another place, too.
                    let picture = ctx.load_texture("gif", next.image, TextureOptions::LINEAR);
                    // Another one can open now.
                    ctx.request_repaint();
                    if of == Of::File && stays {
                        let due = now + next.lasts;
                        Self::Running { film, picture, due }
                    } else {
                        Self::Resting(picture)
                    }
                }
                Next::Later => Self::Opening {
                    film,
                    of,
                    before,
                    stays,
                },
                Next::Over => {
                    *self = before.map_or(Self::Empty, Self::Resting);
                    return Some(of);
                }
            },
            Self::Running {
                film,
                mut picture,
                due,
            } if moves && step(due) <= now + frame + 0.002 => {
                match film.next() {
                    Next::Picture(next) => {
                        picture.set(next.image, TextureOptions::LINEAR);
                        // Makes good for a late frame, but not for the time that it stood.
                        let due = due.max(now - 0.1) + next.lasts;
                        Self::Running { film, picture, due }
                    }
                    Next::Later => Self::Running { film, picture, due },
                    Next::Over => Self::Whole(picture),
                }
            }
            other => other,
        };
        if let Self::Running { due, .. } = self
            && moves
            && step(*due) > now
        {
            ctx.request_repaint_after_secs((step(*due) - now) as f32);
        }
        None
    }

    /// Closes the file.
    fn rest(&mut self) {
        *self = match std::mem::take(self) {
            Self::Running { picture, .. } => Self::Resting(picture),
            other => other,
        };
    }
}

/// One place on screen or close to it.
struct Place {
    name: String,
    shown: Shown,
    /// Since when it waits for its first picture.
    since: f64,
    /// Drawn in the last frame, and moved in it.
    drawn: bool,
    moved: bool,
}

/// What a place wants.
struct Want<'a> {
    name: &'a str,
    /// It is on screen, and not only close to it.
    seen: bool,
    /// The whole file, and not only a picture that stands still.
    plays: bool,
    /// The server may have a small picture of it.
    still: bool,
    /// In pixels.
    room: Vec2,
}

/// What there is to draw.
#[derive(Clone, PartialEq)]
enum View {
    Picture(TextureHandle),
    Waits { late: bool },
    Failed,
}

#[derive(Default)]
struct Store {
    way: Way,
    loads: Loads,
    places: HashMap<Id, Place>,
    /// The pixels of all open files.
    open: usize,
    opening: usize,
    /// Something that wants to move did not get room.
    tight: bool,
    /// They play without being asked.
    plays: bool,
    /// The user has the window in front of them.
    front: bool,
    /// Those that somebody stopped, or started if they don't.
    turned: HashSet<Id>,
    /// To pick one from. None while it is closed.
    panel: Option<Panel>,
    /// Opens like this. Nothing asks the server then.
    #[cfg(any(test, debug_assertions))]
    posed: Option<Panel>,
}

impl Store {
    fn view(&mut self, ctx: &Context, id: Id, want: &Want) -> View {
        let now = ctx.input(|i| i.time);
        // A message that went out moves from the outbox to its page, and its GIF must not blink.
        // One that stands does not take a picture that goes on.
        let mut same = None;
        if !self.places.contains_key(&id) {
            let same_name = self.places.values().filter(|it| it.name == want.name);
            let runs = |it: &Place| matches!(it.shown, Shown::Running { .. });
            let mut same_name = same_name.filter(|it| want.plays || !runs(it));
            same = same_name.find_map(|it| it.shown.picture().cloned());
        }
        let place = self.places.entry(id).or_insert_with(|| Place {
            name: want.name.into(),
            shown: same.map_or(Shown::Empty, Shown::Resting),
            since: now,
            drawn: false,
            moved: false,
        });
        let moves = want.plays && want.seen && self.front;
        (place.drawn, place.moved) = (true, moves);
        // One that cannot be loaded says so also while its small picture would do.
        let file = want.plays || !want.still || self.loads.gone(want.name);
        let has = match place.shown {
            Shown::Whole(_) => true,
            Shown::Resting(_) | Shown::Running { .. } => !file,
            Shown::Empty | Shown::Opening { .. } => false,
        };
        let mut failed = false;
        if !has {
            let mut of = if file { Of::File } else { Of::Still };
            let mut look = self.loads.want(want.name, of, want.seen);
            if look == Look::Gone && of == Of::Still {
                of = Of::File;
                look = self.loads.want(want.name, of, want.seen);
            }
            let rests = matches!(place.shown, Shown::Resting(_));
            match look {
                // One that already shows something opens only to move.
                Look::Here(bytes) if matches!(place.shown, Shown::Empty) || rests && moves => {
                    let area = film::area(&bytes);
                    let stays = self.open + area.unwrap_or(0) <= OPEN;
                    if rests && !stays {
                        self.tight = true;
                        ctx.request_repaint_after_secs(0.5);
                    } else if self.opening < OPENING {
                        let wake = ctx.clone();
                        let film = Film::open(bytes, want.room, move || wake.request_repaint());
                        match film {
                            Some(film) => {
                                self.open += film.area;
                                self.opening += 1;
                                place.shown.begin(film, of, stays);
                            }
                            None => self.loads.broken(want.name, of, &self.way.pass),
                        }
                    }
                }
                Look::Here(_) | Look::Waits => {}
                Look::Trouble | Look::Gone => {
                    failed = !matches!(place.shown, Shown::Running { .. });
                }
            }
        }
        if let Some(of) = place.shown.turn(moves, ctx) {
            self.loads.broken(want.name, of, &self.way.pass);
            ctx.request_repaint();
        }
        match place.shown.picture() {
            _ if failed => View::Failed,
            Some(picture) => View::Picture(picture.clone()),
            None => {
                let left = place.since + LATE - now;
                if left > 0.0 {
                    ctx.request_repaint_after_secs(left as f32);
                }
                View::Waits { late: left <= 0.0 }
            }
        }
    }
}

/// The GIFs of one server.
#[derive(Default)]
pub struct Gifs(RefCell<Store>);

impl Gifs {
    /// Call it before each frame. `pass` is from the snapshot of a group. `plays` says whether GIFs
    /// move without being asked, and `front` whether anybody can see it.
    pub fn drive(
        &mut self,
        ctx: &Context,
        runtime: Option<&Handle>,
        server: &str,
        pass: &str,
        plays: bool,
        front: bool,
    ) {
        let store = self.0.get_mut();
        let server = server.trim().trim_end_matches('/');
        if store.way.server != server || store.way.pass != pass {
            (store.way.server, store.way.pass) = (server.into(), pass.into());
        }
        store.front = front;
        if store.plays != plays {
            store.plays = plays;
            store.turned.clear();
        }
        let tight = std::mem::take(&mut store.tight);
        store.places.retain(|_, place| {
            if tight && !place.moved {
                place.shown.rest();
            }
            std::mem::take(&mut place.drawn)
        });
        let shown = || store.places.values().map(|place| &place.shown);
        store.open = shown().map(Shown::open).sum();
        store.opening = shown()
            .filter(|shown| matches!(shown, Shown::Opening { .. }))
            .count();
        #[cfg(any(test, debug_assertions))]
        let runtime = runtime.filter(|_| pass != DEMO);
        store.loads.drive(ctx, runtime, &store.way);
        store
            .panel
            .take_if(|panel| !std::mem::take(&mut panel.drawn));
        if let Some(panel) = &mut store.panel {
            panel.search.drive(ctx, runtime, &store.way);
        }
    }

    /// Puts a file where it would be if the server had sent it, or had none.
    #[cfg(any(test, debug_assertions))]
    pub fn pose(&mut self, name: &str, file: Option<Vec<u8>>) {
        self.0.get_mut().loads.pose(name, Of::Still, None);
        self.0.get_mut().loads.pose(name, Of::File, file);
    }

    /// Opens the panel, as it is when somebody searched for this and the server sent a page. Without
    /// one it is still waiting for it, and an error means that there were too many searches or not.
    #[cfg(any(test, debug_assertions))]
    pub fn pose_panel(&mut self, text: &str, answer: Option<Result<GifPage, bool>>) {
        let answer = answer.map(|page| {
            page.map_err(|busy| match busy {
                true => Failure::Busy,
                false => Failure::Unavailable,
            })
        });
        self.0.get_mut().posed = Some(Panel::posed(text, answer));
    }

    /// The place of a GIF in a conversation, at the width of `ui`. A press stops it or lets it go
    /// on. `key` tells its place from the others in `ui`. Returns all of it, for a menu.
    pub fn show(&self, ui: &mut Ui, pal: &Palette, key: usize, link: &GifLink) -> Response {
        let id = ui.id().with(("gif", key));
        let (rect, _) = ui.allocate_exact_size(size_of(link, ui.available_width()), Sense::hover());
        // An edit can put another GIF there, which starts anew.
        let this = id.with(&link.name);
        let mut store = self.0.borrow_mut();
        let plays = store.plays != store.turned.contains(&this);
        let clip = ui.clip_rect();
        let near = ui.is_visible() && clip.expand(NEAR).intersects(rect);
        let view = if near {
            let want = Want {
                name: &link.name,
                seen: clip.intersects(rect),
                plays,
                still: true,
                room: rect.size() * ui.pixels_per_point(),
            };
            store.view(ui.ctx(), this, &want)
        } else {
            View::Waits { late: false }
        };
        let name = label(&link.title);
        if view == View::Failed {
            drop(store);
            let (whole, again) = failed(ui, pal, id, rect, &name);
            if again {
                self.0.borrow_mut().loads.again(&link.name);
            }
            return whole;
        }
        let picture = ui.interact(rect, id, place::clicks(ui));
        if picture.clicked() && !store.turned.remove(&this) {
            store.turned.insert(this);
        }
        // Nobody looked yet whether one far away is there at all.
        let name = match (near, plays) {
            (false, _) => name,
            (true, true) => name + ", playing",
            (true, false) => name + ", stopped",
        };
        picture.widget_info(|| WidgetInfo::labeled(WidgetType::Button, true, &name));
        if ui.is_rect_visible(rect) {
            paint(ui, pal, rect, &view);
            if !plays && matches!(view, View::Picture(_)) {
                badge(ui, rect);
            }
            focus_ring(ui, rect, f32::from(CONTROL_RADIUS), &picture);
        }
        crate::ui::finish(ui, picture)
    }
}

/// The whole picture in the middle of its place.
fn paint(ui: &Ui, pal: &Palette, rect: Rect, view: &View) {
    let painter = ui.painter();
    painter.rect_filled(rect, CONTROL_RADIUS, pal.card);
    match view {
        View::Picture(picture) => {
            let own = picture.size_vec2();
            let own = own * (rect.size() / own).min_elem();
            // One that is a pixel off still fills its place.
            let gap = rect.size() - own;
            let own = Vec2::new(
                if gap.x < 2.0 { rect.width() } else { own.x },
                if gap.y < 2.0 { rect.height() } else { own.y },
            );
            let place = Rect::from_center_size(rect.center(), own);
            egui::Image::new((picture.id(), own))
                .corner_radius(CornerRadius::from(CONTROL_RADIUS))
                .paint_at(ui, place);
        }
        View::Waits { late: true } => {
            let sign = Rect::from_center_size(rect.center(), Vec2::splat(24.0));
            icons::paint(ui, Icon::Gif, sign, pal.text_dim);
        }
        View::Waits { late: false } | View::Failed => {}
    }
}

/// Says that this one stands still, and what it is.
fn badge(ui: &Ui, rect: Rect) {
    let font = FontId::new(11.5, bold());
    let words = ui
        .painter()
        .layout_no_wrap("GIF".into(), font, Color32::WHITE);
    let place = Rect::from_min_size(
        rect.left_bottom() + vec2(6.0, -26.0),
        vec2(words.size().x + 12.0, 20.0),
    );
    ui.painter()
        .rect_filled(place, 5, Color32::from_black_alpha(184));
    let at = Align2::CENTER_CENTER.anchor_size(place.center(), words.size());
    ui.painter().galley(at.min, words, Color32::WHITE);
}

/// Stands where a GIF would be. The second is true when the user wants to try again.
fn failed(ui: &mut Ui, pal: &Palette, id: Id, rect: Rect, name: &str) -> (Response, bool) {
    const WORDS: &str = "This GIF is gone or can't be loaded";
    // Only for a menu, so it is no tab stop.
    let whole = ui.interact(rect, id, Sense::CLICK);
    let name = format!("{name}. {WORDS}");
    whole.widget_info(|| WidgetInfo::labeled(WidgetType::Other, true, &name));
    describe(&whole, |node| node.set_role(accesskit::Role::Group));
    ui.painter().rect_filled(rect, CONTROL_RADIUS, pal.card);
    let height = Size::Compact.height();
    let words = rect.width() >= 180.0 && rect.height() >= 90.0;
    let content = if words {
        vec2(rect.width() - 24.0, 36.0 + 8.0 + height)
    } else {
        Vec2::splat(height)
    };
    let content = Rect::from_center_size(rect.center(), content);
    let layout = egui::Layout::top_down(egui::Align::Center);
    let inside = UiBuilder::new()
        .id_salt(id)
        .max_rect(content)
        .layout(layout);
    let again = ui.scope_builder(inside, |ui| {
        if !words {
            return IconButton::new(Icon::Refresh, "Try again")
                .size(height)
                .show(ui, pal);
        }
        ui.spacing_mut().item_spacing.y = 8.0;
        centered_text(ui, WORDS, FontId::proportional(12.5), pal.text_muted);
        let again = Button::neutral("Try again").icon(Icon::Refresh);
        again.size(Size::Compact).show(ui, pal)
    });
    (whole, again.inner.clicked())
}
