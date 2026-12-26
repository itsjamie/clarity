//! Every part of the kit in every state, for looking at. Debug builds only.
//!
//! `CLARITY_SCENE=kit` shows it in place of the app, and `kit.rows` opens it on that page. The next
//! word names what is open there: `kit.menu.list`, `kit.dialogs.remove`. Add a size, as in
//! `kit.dialogs@940x600`, to see a page in a window of that size. Controls work, so it is also the
//! place to try the keyboard. Alt+Up and Alt+Down change the page.

mod controls;
mod lists;
mod scenes;

use egui::{Context, CornerRadius, Frame, Id, Key, Margin, Modifiers, Ui, Vec2, vec2};

use super::{IconButton, NavRow, layer_open, paint::Look, plain, section, sheet_open, text};
use crate::{icons::Icon, theme::Palette};
use scenes::Dialog;

/// The state that controls pretend to be in, so that a still picture can show it.
#[derive(Clone, Copy, Debug, Default)]
pub(super) struct Pose {
    pub look: Look,
    pub focus: bool,
    /// Its tooltip shows.
    pub tip: bool,
}

fn key() -> Id {
    Id::new("clarity kit pose")
}

pub(super) fn posed(ctx: &Context) -> Option<Pose> {
    ctx.data(|data| data.get_temp(key()))
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum State {
    Rest,
    Hover,
    Pressed,
    Focus,
    Off,
    Busy,
}

const STATES: [(State, &str); 6] = [
    (State::Rest, "Rest"),
    (State::Hover, "Hover"),
    (State::Pressed, "Pressed"),
    (State::Focus, "Focus"),
    (State::Off, "Disabled"),
    (State::Busy, "Busy"),
];

/// Draws `add` as if it were in `state`. At rest it is live.
fn pose<R>(ui: &mut Ui, state: State, add: impl FnOnce(&mut Ui) -> R) -> R {
    let look = |hover, pressed| Look { hover, pressed };
    let (look, focus) = match state {
        State::Rest | State::Busy => return add(ui),
        State::Off => return ui.add_enabled_ui(false, add).inner,
        State::Hover => (look(1.0, false), false),
        State::Pressed => (look(1.0, true), false),
        State::Focus => (look(0.0, false), true),
    };
    let tip = false;
    put_on(ui, Pose { look, focus, tip }, add)
}

/// Draws `add` as if the pointer had rested on it for a while.
fn tipped<R>(ui: &mut Ui, add: impl FnOnce(&mut Ui) -> R) -> R {
    let pose = Pose {
        look: Look {
            hover: 1.0,
            pressed: false,
        },
        focus: false,
        tip: true,
    };
    put_on(ui, pose, add)
}

fn put_on<R>(ui: &mut Ui, pose: Pose, add: impl FnOnce(&mut Ui) -> R) -> R {
    ui.data_mut(|data| data.insert_temp(key(), pose));
    let inner = add(ui);
    ui.data_mut(|data| data.remove::<Pose>(key()));
    inner
}

/// Draws controls inside a posed one that are not in that state themselves.
fn live<R>(ui: &mut Ui, add: impl FnOnce(&mut Ui) -> R) -> R {
    let pose = posed(ui.ctx());
    ui.data_mut(|data| data.remove::<Pose>(key()));
    let inner = add(ui);
    if let Some(pose) = pose {
        ui.data_mut(|data| data.insert_temp(key(), pose));
    }
    inner
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Page {
    Buttons,
    Rows,
    People,
    Forms,
    Settings,
    Feedback,
    Icons,
    Menu,
    Popover,
    Dialogs,
    Together,
}

const PAGES: [(Page, &str, Icon); 11] = [
    (Page::Buttons, "Buttons", Icon::Pointer),
    (Page::Rows, "Rows", Icon::SidePanel),
    (Page::People, "People", Icon::People),
    (Page::Forms, "Forms", Icon::Pencil),
    (Page::Settings, "Settings", Icon::Settings),
    (Page::Feedback, "Feedback", Icon::Info),
    (Page::Icons, "Icons", Icon::Star),
    (Page::Menu, "Menu", Icon::More),
    (Page::Popover, "Popover", Icon::Headphones),
    (Page::Dialogs, "Dialogs", Icon::Window),
    (Page::Together, "Together", Icon::Chat),
];

const LONG: &str = "The Saturday night screen sharing and board game society";

pub struct Gallery {
    page: Page,
    size: Option<Vec2>,
    /// Drawn since the page was opened.
    frames: u32,
    /// What the scene wants open. The first thing on the page when it does not say.
    open: String,
    dialog: Option<Dialog>,
    name: String,
    code: String,
    note: String,
    query: String,
    search: String,
    on: bool,
    quality: usize,
    volume: f32,
    busy: bool,
    mode: usize,
}

impl Gallery {
    /// The gallery for a scene such as `kit`, `kit.rows` or `kit.dialogs.remove@940x600`.
    pub fn from_scene(scene: &str) -> Option<Self> {
        let (scene, size) = scene.split_once('@').unwrap_or((scene, ""));
        let mut words = scene.split('.');
        if words.next() != Some("kit") {
            return None;
        }
        let page = words.next().unwrap_or_default();
        let page = PAGES
            .iter()
            .find(|(_, name, _)| name.eq_ignore_ascii_case(page))
            .map_or(Page::Buttons, |(page, ..)| *page);
        let size = size
            .split_once('x')
            .and_then(|(x, y)| Some(vec2(x.parse().ok()?, y.parse().ok()?)));
        Some(Self {
            page,
            size,
            frames: 0,
            open: words.next().unwrap_or_default().to_owned(),
            dialog: None,
            name: "Weekend crew".to_owned(),
            code: "clr-9QF2-NKD7".to_owned(),
            note: String::new(),
            query: String::new(),
            search: "mara".to_owned(),
            on: true,
            quality: 1,
            volume: 80.0,
            busy: false,
            mode: 0,
        })
    }

    /// Whether to open the thing with this name now, as if someone had used its trigger.
    fn opens(&self, name: &str, first: bool) -> bool {
        self.frames == 0 && (self.open == name || (first && self.open.is_empty()))
    }

    fn go(&mut self, page: Page) {
        self.page = page;
        self.frames = 0;
        self.open.clear();
        self.dialog = None;
    }

    pub fn show(&mut self, ui: &mut Ui, pal: &Palette) {
        if let Some(size) = self.size.take() {
            for size in [
                egui::ViewportCommand::MinInnerSize(size),
                egui::ViewportCommand::InnerSize(size),
            ] {
                ui.ctx().send_viewport_cmd(size);
            }
        }
        self.keys(ui.ctx());
        let body = ui.max_rect();
        ui.painter()
            .rect_filled(body, CornerRadius::same(12), pal.window);
        egui::Panel::left("kit pages")
            .exact_size(190.0)
            .resizable(false)
            .frame(Frame::NONE.fill(pal.panel).inner_margin(8))
            .show(ui, |ui| self.pages(ui, pal));
        egui::CentralPanel::default()
            .frame(Frame::NONE.fill(pal.window).inner_margin(20))
            .show(ui, |ui| {
                egui::ScrollArea::vertical()
                    .auto_shrink([false, false])
                    .show(ui, |ui| self.page(ui, pal));
            });
        self.frames = self.frames.saturating_add(1);
    }

    /// The way the shortcuts of the app work: none of them while a sheet is open.
    fn keys(&mut self, ctx: &Context) {
        if sheet_open(ctx) {
            return;
        }
        let pressed = |key| ctx.input_mut(|input| input.consume_key(Modifiers::ALT, key));
        let at = PAGES.iter().position(|(page, ..)| *page == self.page);
        let at = at.unwrap_or_default();
        let count = PAGES.len();
        if pressed(Key::ArrowDown) {
            self.go(PAGES[(at + 1) % count].0);
        } else if pressed(Key::ArrowUp) {
            self.go(PAGES[(at + count - 1) % count].0);
        }
    }

    fn pages(&mut self, ui: &mut Ui, pal: &Palette) {
        ui.spacing_mut().item_spacing.y = 2.0;
        section(ui, pal, "UI kit", |ui| {
            let next = IconButton::new(Icon::ChevronRight, "Next page")
                .size(24.0)
                .shortcut("Alt Down");
            if next.show(ui, pal).clicked() {
                let at = PAGES.iter().position(|(page, ..)| *page == self.page);
                self.go(PAGES[at.map_or(0, |at| (at + 1) % PAGES.len())].0);
            }
        });
        for (page, name, icon) in PAGES {
            let row = NavRow::new(name).icon(icon).selected(page == self.page);
            if row.show(ui, pal).clicked() {
                self.go(page);
            }
        }
        let open = if sheet_open(ui.ctx()) {
            "A sheet is open."
        } else if layer_open(ui.ctx()) {
            "A menu is open."
        } else {
            ""
        };
        Frame::NONE.inner_margin(Margin::same(8)).show(ui, |ui| {
            ui.add(plain(text(open, 12.0, pal.text_dim)));
        });
    }

    fn page(&mut self, ui: &mut Ui, pal: &Palette) {
        match self.page {
            Page::Buttons => self.buttons(ui, pal),
            Page::Rows => lists::rows(ui, pal),
            Page::People => lists::people(ui, pal),
            Page::Forms => self.forms(ui, pal),
            Page::Settings => self.settings(ui, pal),
            Page::Feedback => scenes::feedback(ui, pal, &self.code),
            Page::Icons => lists::icons(ui, pal),
            Page::Menu => self.menus(ui, pal),
            Page::Popover => self.popovers(ui, pal),
            Page::Dialogs => self.dialogs(ui, pal),
            Page::Together => scenes::together(ui, pal, &self.code),
        }
    }
}

/// The same controls on each surface of the app.
fn surfaces(ui: &mut Ui, pal: &Palette, add: impl Fn(&mut Ui)) {
    ui.horizontal_top(|ui| {
        ui.spacing_mut().item_spacing.x = 12.0;
        for (name, fill) in [
            ("panel", pal.panel),
            ("window", pal.window),
            ("card", pal.card),
            ("raised", pal.raised),
        ] {
            ui.push_id(name, |ui| {
                Frame::NONE
                    .fill(fill)
                    .stroke(egui::Stroke::new(1.0, pal.border_soft))
                    .corner_radius(11)
                    .inner_margin(12)
                    .show(ui, |ui| {
                        ui.vertical(|ui| {
                            ui.set_width(236.0);
                            ui.spacing_mut().item_spacing = vec2(8.0, 12.0);
                            ui.add(plain(text(name, 11.5, pal.text_dim)));
                            add(ui);
                        });
                    });
            });
        }
    });
}

/// A sidebar of the app.
fn sidebar(ui: &mut Ui, pal: &Palette, add: impl FnOnce(&mut Ui)) {
    Frame::NONE
        .fill(pal.panel)
        .corner_radius(11)
        .inner_margin(Margin::same(8))
        .show(ui, |ui| {
            ui.vertical(|ui| {
                ui.set_width(224.0);
                ui.spacing_mut().item_spacing.y = 2.0;
                add(ui);
            });
        });
}
