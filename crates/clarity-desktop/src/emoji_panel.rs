//! Every emoji there is, to search and to pick from. It opens from the smile in the message box, to
//! write, and from "Add reaction". There it also has the quick reactions, and the place to change
//! them.
use super::{
    reactions::{FIVE, Shown, full},
    view::Here,
};
use crate::{
    icons::Icon,
    theme::{CONTROL_RADIUS, Palette, medium},
    ui::{
        Button, EmojiLook, Grid, IconButton, PICKER_WIDTH, Picker, PickerPanel, Size, describe,
        describe_heading, describe_layer, emoji_face, hear, heard, ignore_second_press, keyed,
        moves_to, one_stop, plain, strong, text,
    },
};
use clarity_identity::{QUICK_REACTIONS, Settings};
use clarity_protocol::emoji::{Emoji, categories, find, search};
use egui::{
    Align, Id, Key, Layout, Rect, Response, Sense, Ui, UiBuilder, Vec2, WidgetInfo, WidgetType,
    accesskit, pos2, vec2,
};

/// The emoji that this user has at hand, on this device.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AtHand {
    /// They stand beside the message that somebody points at.
    pub quick: Vec<&'static str>,
    /// The last ones that were written or reacted with, the newest first.
    pub recent: Vec<&'static str>,
}

impl AtHand {
    pub fn of(settings: &Settings) -> Self {
        let known = |saved: &[String]| {
            let known = saved.iter().filter_map(|text| find(text));
            known.map(|emoji| emoji.text).collect()
        };
        Self {
            quick: known(&settings.quick_reactions),
            recent: known(&settings.recent_emoji),
        }
    }
}

/// What to remember on this device.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Keep {
    Used(&'static str),
    Quick(Vec<&'static str>),
}

impl Keep {
    pub fn save(self, settings: &mut Settings) {
        match self {
            Self::Used(emoji) => settings.used_emoji(emoji),
            Self::Quick(quick) => {
                settings.quick_reactions = quick.into_iter().map(str::to_owned).collect();
            }
        }
    }
}

/// What an emoji is called, with a capital letter. Other texts are their own name.
pub(super) fn name_of(text: &str) -> String {
    let name = find(text).map_or(text, |emoji| emoji.name);
    let mut letters = name.chars();
    let first = letters.next().into_iter().flat_map(char::to_uppercase);
    first.chain(letters).collect()
}

/// The emoji that a word stands for, such as "joy" in ":joy:". Its name counts most, and then its
/// other words in their order. A word has no spaces, so "_" stands for one.
pub(super) fn called(word: &str) -> Vec<&'static Emoji> {
    let word = word.trim().replace('_', " ").to_lowercase();
    if word.is_empty() {
        return vec![];
    }
    let place = |emoji: &Emoji| {
        let words = std::iter::once(emoji.name).chain(emoji.keywords.split('|'));
        words.map(str::to_lowercase).position(|own| own == word)
    };
    let all = categories().iter().flat_map(|category| &category.emoji);
    let mut found: Vec<_> = all
        .filter_map(|emoji| Some((place(emoji)?, emoji)))
        .collect();
    found.sort_by_key(|(place, _)| *place);
    found.into_iter().map(|(_, emoji)| emoji).collect()
}

/// What fits a search. The first one is what a second colon would put in.
pub(super) fn results(query: &str) -> Vec<&'static Emoji> {
    let mut found = called(query);
    for emoji in search(&query.replace('_', " ")) {
        if !found.contains(&emoji) {
            found.push(emoji);
        }
    }
    found
}

/// The places beside a message, filled or free.
type Places = [Option<&'static str>; QUICK_REACTIONS];

/// What the panel is for right now.
///
/// ```text
/// Picking --"Edit"-->                             Editing, with a place for each of what was chosen
/// Editing --an emoji, while a place is free-->    Editing, with it in the first free place
/// Editing --an emoji that has a place-->          Editing, as it was
/// Editing --an emoji, while no place is free-->   Editing, and refused
/// Editing --a filled place-->                     Editing, with that place free. The others stay
/// Editing --"Done"-->                             Picking
/// any     --the panel opens-->                    Picking, without a search
/// ```
///
/// Both go by the text of the search. What is chosen counts at once, so there is nothing to lose
/// when the panel closes. No terminal state.
#[derive(Clone, Debug, PartialEq, Eq)]
enum State {
    Picking { text: String },
    Editing { text: String, places: Places },
}

impl Default for State {
    fn default() -> Self {
        Self::Picking {
            text: String::new(),
        }
    }
}

impl State {
    fn text(&mut self) -> &mut String {
        match self {
            Self::Picking { text } | Self::Editing { text, .. } => text,
        }
    }

    fn edit(&mut self, chosen: &[&'static str]) {
        if let Self::Picking { .. } = self {
            *self = Self::Editing {
                text: String::new(),
                places: std::array::from_fn(|place| chosen.get(place).copied()),
            };
        }
    }

    /// Returns whether that changed anything.
    fn fill(&mut self, emoji: &'static str) -> bool {
        let Self::Editing { places, .. } = self else {
            return false;
        };
        let free = places.iter().position(Option::is_none);
        match free.filter(|_| !places.contains(&Some(emoji))) {
            Some(free) => {
                places[free] = Some(emoji);
                true
            }
            None => false,
        }
    }

    fn empty(&mut self, place: usize) {
        if let Self::Editing { places, .. } = self {
            places[place] = None;
        }
    }

    fn done(&mut self) {
        *self = Self::default();
    }

    fn places(&self) -> Option<&Places> {
        match self {
            Self::Picking { .. } => None,
            Self::Editing { places, .. } => Some(places),
        }
    }
}

fn is_full(places: &Places) -> bool {
    places.iter().all(Option::is_some)
}

const SIDE: f32 = 40.0;
/// How tall the heading of a section is.
const HEAD: f32 = 32.0;

const QUICK: &str = "Quick reactions";
const HINT: &str = "Up to five. They stand beside the message you point at.";
const FULL: &str = "Five is the most. Take one out first.";

struct Section {
    /// Stands above it. Results have none.
    name: &'static str,
    emoji: Vec<&'static Emoji>,
    /// On a line of its own while there is no emoji.
    hint: Option<&'static str>,
}

/// Where every emoji and the headings lie in the list.
struct Plan {
    /// What it was made for: the search, and the quick reactions if they are in it.
    of: (String, Option<Vec<&'static str>>),
    /// The names, their hints, and where each section begins.
    heads: Vec<(&'static str, Option<&'static str>, f32)>,
    emoji: Vec<&'static Emoji>,
    cells: Vec<Rect>,
    height: f32,
}

impl Plan {
    fn of(of: (String, Option<Vec<&'static str>>), sections: Vec<Section>) -> Self {
        const COLUMNS: usize = (PICKER_WIDTH / SIDE) as usize;
        let (mut heads, mut all, mut cells) = (vec![], vec![], vec![]);
        let mut top = 0.0;
        for Section { name, emoji, hint } in sections {
            let hint = hint.filter(|_| emoji.is_empty());
            heads.push((name, hint, top));
            if !name.is_empty() {
                top += HEAD;
            }
            for index in 0..emoji.len() {
                let (line, column) = (index / COLUMNS, index % COLUMNS);
                let corner = pos2(column as f32 * SIDE, top + line as f32 * SIDE);
                cells.push(Rect::from_min_size(corner, Vec2::splat(SIDE)));
            }
            let lines = emoji
                .len()
                .div_ceil(COLUMNS)
                .max(usize::from(hint.is_some()));
            top += lines as f32 * SIDE;
            all.extend(emoji);
        }
        Self {
            of,
            heads,
            emoji: all,
            cells,
            height: top,
        }
    }

    /// The section at the top of what is on screen. The last ones may be too short to get there, so
    /// at the end of the list it is the last one.
    fn section_at(&self, view: egui::Rangef) -> usize {
        if view.min > 0.0 && view.max >= self.height - 1.0 {
            return self.heads.len() - 1;
        }
        let above = self.heads.iter().filter(|(.., top)| *top <= view.min + 1.0);
        above.count().saturating_sub(1)
    }
}

/// The message whose reactions somebody picks.
#[derive(Clone, Copy)]
pub(super) enum Reacting<'a> {
    To {
        /// Everything under it.
        shown: &'a [Shown<'a>],
        /// Its server knows only the old five.
        few: bool,
    },
    /// It was deleted meanwhile. The panel stays, or the next keys would land somewhere else.
    Gone,
}

impl Reacting<'_> {
    fn mine(self, emoji: &str) -> bool {
        self.find(emoji).is_some_and(|one| one.mine)
    }

    /// Whether the message takes this one, too.
    fn takes(self, emoji: &str) -> bool {
        match self {
            Self::To { shown, .. } => !full(shown) || self.find(emoji).is_some(),
            Self::Gone => false,
        }
    }

    fn find(&self, emoji: &str) -> Option<&Shown<'_>> {
        match self {
            Self::To { shown, .. } => shown.iter().find(|one| one.emoji == emoji),
            Self::Gone => None,
        }
    }
}

/// What came of a frame of the panel.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Picked {
    Emoji {
        text: &'static str,
        /// The panel is still open, to pick several.
        stays: bool,
    },
    /// These stand beside a message from now on.
    Quick(Vec<&'static str>),
}

/// The control that appears where somebody used another one, and gets the focus for it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Next {
    Edit,
    Done,
}

#[derive(Default)]
pub(super) struct EmojiPanel {
    state: State,
    /// As it was when the panel opened, so nothing moves while somebody picks several.
    recent: Vec<&'static str>,
    /// The category in the row of icons that has the focus.
    focused: Option<usize>,
    next: Option<Next>,
    /// The list as it was drawn last.
    plan: Option<Plan>,
}

/// In the order of the categories.
const ICONS: [Icon; 9] = [
    Icon::EmojiSmileys,
    Icon::EmojiPeople,
    Icon::EmojiNature,
    Icon::EmojiFood,
    Icon::EmojiTravel,
    Icon::EmojiActivities,
    Icon::EmojiObjects,
    Icon::EmojiSymbols,
    Icon::EmojiFlags,
];

impl EmojiPanel {
    /// Behind the smile of a message box. `field` is where the text is, and `around` the whole box.
    pub fn write(
        &mut self,
        ui: &mut Ui,
        here: Here,
        smile: &Response,
        field: Id,
        around: Rect,
    ) -> Option<Picked> {
        let picker = Picker::new("Emoji").writes(field, around);
        let picked = picker.show(ui, here.pal, smile, |panel| self.inside(panel, here, None));
        picked.flatten()
    }

    /// Behind "Add reaction", which has opened the panel `id`. `trigger` is where it is now.
    pub fn react(
        &mut self,
        ui: &mut Ui,
        here: Here,
        (id, trigger): (Id, Rect),
        reacting: Reacting,
    ) -> Option<Picked> {
        let picked = if let Reacting::To { few: true, .. } = reacting {
            let picker = Picker::new("Reactions").height(FIVE_HIGH + 16.0);
            picker.show_as(ui, here.pal, id, trigger, |panel| {
                five(panel, here.pal, reacting)
            })
        } else {
            Picker::new("Reactions").show_as(ui, here.pal, id, trigger, |panel| {
                self.inside(panel, here, Some(reacting))
            })
        };
        picked.flatten()
    }

    fn inside(
        &mut self,
        panel: &mut PickerPanel,
        here: Here,
        reacting: Option<Reacting>,
    ) -> Option<Picked> {
        let pal = here.pal;
        if panel.opens() {
            *self = Self {
                recent: here.hand.recent.clone(),
                ..Self::default()
            };
        }
        let enter = panel.search("Search emoji", self.state.text());
        if let Some(Reacting::Gone) = reacting {
            panel.list("gone", &[], 0.0, |_, _| {});
            let words = plain(text("This message was deleted.", 13.0, pal.text_muted));
            panel.instead(|ui| heard(&ui.add(words)));
            return None;
        }
        let quick = reacting.is_some() && self.state.places().is_none();
        let own = usize::from(quick) + usize::from(!self.recent.is_empty());
        let plan = self.plan(here, quick);
        let current = plan.of.0.is_empty().then(|| plan.section_at(panel.view()));
        let current = current.and_then(|current| current.checked_sub(own));
        self.plan = Some(plan);
        let wanted = self.bar(panel, pal, current);
        if wanted.is_some() {
            self.state.text().clear();
        }
        let mut picked = None;
        if let Some(places) = self.state.places().copied() {
            picked = self.places(panel, pal, &places).map(Picked::Quick);
        }
        let quick = reacting.is_some() && self.state.places().is_none();
        let plan = self.plan(here, quick);
        if let Some(category) = wanted {
            let top = plan.heads[own + category].2;
            let first = plan.cells.partition_point(|cell| cell.top() < top);
            panel.scroll_to(top, Some(first));
        }
        let query = &plan.of.0;
        let searched = !query.is_empty();
        let wants_edit = self.next.take_if(|next| *next == Next::Edit).is_some();
        let first = plan.emoji.first().copied().filter(|_| searched);
        let mut pressed = first.filter(|_| enter);
        let mut edits = false;
        let marked = searched && panel.searching();
        panel.has_foot();
        let editing = self.state.places();
        let is_off = |emoji: &'static str| match (editing, reacting) {
            (Some(places), _) => is_full(places) || places.contains(&Some(emoji)),
            (None, Some(reacting)) => !reacting.takes(emoji),
            (None, None) => false,
        };
        let mine = |emoji: &str| match (editing, reacting) {
            (None, Some(reacting)) => Some(reacting.mine(emoji)),
            _ => None,
        };
        let list = (query, editing.is_some());
        panel.list(list, &plan.cells, plan.height, |ui, grid| {
            for (name, hint, top) in &plan.heads {
                let edit = head(ui, pal, grid, name, *hint, *top);
                if let Some(edit) = edit {
                    if wants_edit {
                        edit.request_focus();
                    }
                    edits |= edit.clicked();
                }
            }
            for index in grid.drawn() {
                let emoji = plan.emoji[index];
                let cell = grid.cell(ui, index);
                let off = is_off(emoji.text);
                let marked = marked && index == 0;
                if one_of_many(ui, pal, &cell, emoji.text, (mine(emoji.text), off, marked)) {
                    pressed = Some(emoji);
                }
            }
        });
        let pointed = panel.pointed().map(|index| plan.emoji[index]);
        let pointed = pointed.or(first.filter(|_| marked));
        let prompt = match reacting {
            Some(_) => "Pick a reaction",
            None => "Pick an emoji",
        };
        let none = searched && plan.emoji.is_empty();
        let count = plan.emoji.len();
        panel.foot(|ui| foot(ui, pal, pointed, prompt));
        if none {
            let words = format!("No emoji for “{query}”.");
            panel.instead(|ui| heard(&ui.add(plain(text(words, 13.0, pal.text_muted)).wrap())));
        } else if let Some(first) = first {
            let results = if count == 1 { "result" } else { "results" };
            let first = name_of(first.text);
            hear(
                panel.ui,
                "results",
                &format!("{count} {results}. Enter takes {first}."),
            );
        }
        let off = pressed.is_some_and(|emoji| is_off(emoji.text));
        if let Some(emoji) = pressed.filter(|_| !off) {
            if editing.is_some() {
                self.state.fill(emoji.text);
                picked = Some(Picked::Quick(self.chosen()));
            } else {
                let stays = panel.ui.input(|input| input.modifiers.shift);
                if !stays {
                    panel.close();
                }
                picked = Some(Picked::Emoji {
                    text: emoji.text,
                    stays,
                });
            }
        }
        self.plan = Some(plan);
        if edits {
            self.state.edit(&here.hand.quick);
            self.next = Some(Next::Done);
            // "Done" comes to the same place.
            ignore_second_press(panel.ui.ctx());
            panel.ui.ctx().request_repaint();
        }
        picked
    }

    /// Takes the list for what is searched or offered now. Making it takes a while, so it is kept.
    fn plan(&mut self, here: Here, quick: bool) -> Plan {
        let of = (
            self.state.text().trim().to_owned(),
            quick.then(|| here.hand.quick.clone()),
        );
        if let Some(plan) = self.plan.take_if(|plan| plan.of == of) {
            return plan;
        }
        let section = |name, emoji, hint| Section { name, emoji, hint };
        if !of.0.is_empty() {
            let results = section("", results(&of.0), None);
            return Plan::of(of, vec![results]);
        }
        let known = |texts: &[&str]| texts.iter().filter_map(|text| find(text)).collect();
        let quick =
            of.1.as_deref()
                .map(|quick| section(QUICK, known(quick), Some(HINT)));
        let recent = section("Recently used", known(&self.recent), None);
        let recent = (!recent.emoji.is_empty()).then_some(recent);
        let all = categories().iter();
        let all = all.map(|category| section(category.name, category.emoji.iter().collect(), None));
        let sections = quick.into_iter().chain(recent).chain(all).collect();
        Plan::of(of, sections)
    }

    fn chosen(&self) -> Vec<&'static str> {
        let places = self.state.places().into_iter().flatten();
        places.flatten().copied().collect()
    }

    /// Leads to the categories, and marks the one at the top of the list. Tab stops here once, and
    /// Down leads into the list.
    fn bar(
        &mut self,
        panel: &mut PickerPanel,
        pal: &Palette,
        current: Option<usize>,
    ) -> Option<usize> {
        let ui = &mut *panel.ui;
        let stop = self.focused.or(current).unwrap_or(0);
        let mut wanted = None;
        let mut buttons = vec![];
        let place = Rect::from_min_size(ui.cursor().min + vec2(12.0, 8.0), vec2(328.0, 32.0));
        let across = Layout::left_to_right(Align::Center);
        let mut row = ui.new_child(UiBuilder::new().max_rect(place).layout(across));
        row.spacing_mut().item_spacing.x = (328.0 - 9.0 * 32.0) / 8.0;
        for (index, (category, icon)) in categories().iter().zip(ICONS).enumerate() {
            let is_current = current == Some(index);
            let button = one_stop(&mut row, index == stop, |ui| {
                let button = IconButton::new(icon, category.name);
                let color = if is_current {
                    pal.accent_text
                } else {
                    pal.text_muted
                };
                button.color(color).show(ui, pal)
            });
            if is_current {
                describe(&button, |node| {
                    node.set_aria_current(accesskit::AriaCurrent::True);
                });
            }
            if button.clicked() {
                wanted = Some(index);
            }
            buttons.push(button);
        }
        describe_layer(&row, |node| {
            node.set_role(accesskit::Role::Toolbar);
            node.set_label("Categories");
        });
        self.focused = buttons.iter().position(Response::has_focus);
        let last = buttons.len() - 1;
        if let Some(from) = self.focused {
            let keys = [
                (Key::ArrowRight, (from + 1) % buttons.len()),
                (Key::ArrowLeft, from.checked_sub(1).unwrap_or(last)),
                (Key::Home, 0),
                (Key::End, last),
            ];
            if let Some(to) = moves_to(ui, &keys) {
                buttons[to].request_focus();
                self.focused = Some(to);
            }
        }
        ui.advance_cursor_after_rect(place.with_max_y(place.bottom() + 4.0));
        if self.focused.is_some() && moves_to(ui, &[(Key::ArrowDown, ())]).is_some() {
            panel.go_in();
        }
        wanted
    }

    /// Where somebody chooses their quick reactions. It stays above the list, so they see what a
    /// press below does. Returns the choice when it changed.
    fn places(
        &mut self,
        panel: &mut PickerPanel,
        pal: &Palette,
        places: &Places,
    ) -> Option<Vec<&'static str>> {
        const HEIGHT: f32 = 116.0;
        let ui = &mut *panel.ui;
        let whole = Rect::from_min_size(ui.cursor().min + vec2(12.0, 0.0), vec2(328.0, HEIGHT));
        let mut ui_places = ui.new_child(UiBuilder::new().max_rect(whole));
        ui.advance_cursor_after_rect(whole);
        let ui = &mut ui_places;
        let mut done = false;
        let mut taken = None;
        let head = Rect::from_min_size(whole.min, vec2(PICKER_WIDTH, HEAD));
        title(ui, pal, head, QUICK);
        let button = head_button(ui, pal, head, "Done");
        if self.next.take_if(|next| *next == Next::Done).is_some() {
            button.request_focus();
        }
        done |= button.clicked();
        // Two lines of it.
        let line = Rect::from_min_size(head.left_bottom(), vec2(PICKER_WIDTH, 32.0));
        let down = Layout::top_down(Align::Min);
        let mut words = ui.new_child(UiBuilder::new().max_rect(line).layout(down));
        let full = is_full(places);
        let hint = match full {
            true => strong(FULL, 12.5, pal.amber),
            false => text(HINT, 12.5, pal.text_muted),
        };
        let hint = words.add(plain(hint));
        if full {
            heard(&hint);
        }
        let row = Rect::from_min_size(
            line.left_bottom() + vec2(0.0, 6.0),
            vec2(PICKER_WIDTH, SIDE),
        );
        let across = Layout::left_to_right(Align::Center);
        let mut row = ui.new_child(UiBuilder::new().max_rect(row).layout(across));
        row.spacing_mut().item_spacing.x = 6.0;
        for (place, emoji) in places.iter().enumerate() {
            let name = match emoji {
                Some(emoji) => format!("Take out {}", name_of(emoji)),
                None => "Free place".into(),
            };
            let button = keyed(&mut row, ("place", place), |ui| {
                let (_, button) = ui.allocate_exact_size(Vec2::splat(SIDE), Sense::click());
                let filled = emoji.is_some();
                button.widget_info(|| WidgetInfo::labeled(WidgetType::Button, filled, &name));
                let edge = egui::Stroke::new(1.0, pal.border_strong);
                let inside = egui::StrokeKind::Inside;
                ui.painter()
                    .rect_stroke(button.rect, CONTROL_RADIUS, edge, inside);
                emoji_face(ui, pal, &button, emoji.unwrap_or(""), EmojiLook::default());
                button
            });
            if button.clicked() && emoji.is_some() {
                taken = Some(place);
            }
        }
        if let Some(place) = taken {
            self.state.empty(place);
            return Some(self.chosen());
        }
        if done {
            self.state.done();
            self.next = Some(Next::Edit);
            panel.scroll_to(0.0, None);
            ignore_second_press(panel.ui.ctx());
            panel.ui.ctx().request_repaint();
        }
        None
    }
}

/// Draws an emoji to pick. `on` says whether it is chosen, where that can be. True when it was used.
fn one_of_many(
    ui: &Ui,
    pal: &Palette,
    cell: &Response,
    emoji: &str,
    (on, off, marked): (Option<bool>, bool, bool),
) -> bool {
    let name = name_of(emoji);
    cell.widget_info(|| match on {
        Some(on) => WidgetInfo::selected(WidgetType::Button, !off, on, &name),
        None => WidgetInfo::labeled(WidgetType::Button, !off, &name),
    });
    let on = on == Some(true);
    emoji_face(ui, pal, cell, emoji, EmojiLook { on, off, marked });
    cell.clicked()
}

const FIVE_HIGH: f32 = 48.0;

/// What there is for a server that knows no others: no search, and one for each person.
fn five(panel: &mut PickerPanel, pal: &Palette, reacting: Reacting) -> Option<Picked> {
    let wide = PICKER_WIDTH / FIVE.len() as f32;
    let left = |index: usize| pos2(index as f32 * wide, 8.0);
    let cells: Vec<_> = (0..FIVE.len())
        .map(|index| Rect::from_min_size(left(index), vec2(wide, FIVE_HIGH)))
        .collect();
    let mut picked = None;
    panel.list("five", &cells, FIVE_HIGH + 16.0, |ui, grid| {
        for index in grid.drawn() {
            let emoji = FIVE[index].emoji();
            let cell = grid.cell(ui, index);
            let look = (Some(reacting.mine(emoji)), false, false);
            if one_of_many(ui, pal, &cell, emoji, look) {
                picked = Some(emoji);
            }
        }
    });
    let text = picked?;
    panel.close();
    Some(Picked::Emoji { text, stays: false })
}

/// The heading of a section, if it is in view. Returns the button that changes the quick reactions.
fn head(
    ui: &mut Ui,
    pal: &Palette,
    grid: &Grid,
    name: &str,
    hint: Option<&str>,
    top: f32,
) -> Option<Response> {
    let below = if hint.is_some() { SIDE } else { 0.0 };
    let seen = top < grid.view.max && top + HEAD + below > grid.view.min;
    if name.is_empty() || !seen {
        return None;
    }
    let place = Rect::from_min_size(grid.origin + vec2(0.0, top), vec2(PICKER_WIDTH, HEAD));
    title(ui, pal, place, name);
    if let Some(hint) = hint {
        let place = place.translate(vec2(0.0, HEAD));
        let down = Layout::top_down(Align::Min);
        let mut place = ui.new_child(UiBuilder::new().max_rect(place).layout(down));
        place.add(plain(text(hint, 12.5, pal.text_muted)));
    }
    (name == QUICK).then(|| head_button(ui, pal, place, "Edit"))
}

fn title(ui: &mut Ui, pal: &Palette, place: Rect, name: &str) {
    let across = Layout::left_to_right(Align::Center);
    let place = UiBuilder::new().max_rect(place.with_min_x(place.left() + 4.0));
    let mut place = ui.new_child(place.layout(across));
    let font = egui::FontId::new(12.5, medium());
    let words = egui::RichText::new(name).font(font).color(pal.text_muted);
    let words = place.add(plain(words));
    describe_heading(&words, name);
}

/// At the end of a heading.
fn head_button(ui: &mut Ui, pal: &Palette, place: Rect, label: &str) -> Response {
    let button = Button::ghost(label).size(Size::Compact);
    let size = vec2(button.natural(ui), Size::Compact.height());
    let corner = pos2(place.right() - size.x, place.center().y - size.y / 2.0);
    keyed(ui, label, |ui| {
        let mut place = ui.new_child(UiBuilder::new().max_rect(Rect::from_min_size(corner, size)));
        button.show(&mut place, pal)
    })
}

/// The emoji under the pointer or the focus, large and with its name.
fn foot(ui: &mut Ui, pal: &Palette, emoji: Option<&Emoji>, prompt: &str) {
    ui.spacing_mut().item_spacing.x = 10.0;
    match emoji {
        Some(emoji) => {
            ui.add(plain(text(emoji.text, 24.0, pal.text_bright)));
            let name = strong(name_of(emoji.text), 13.5, pal.text_bright);
            ui.add(plain(name).truncate());
        }
        None => {
            ui.add(plain(text(prompt, 13.0, pal.text_muted)));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn five_places_are_filled_and_freed_until_done() {
        let mut state = State::default();
        *state.text() = "cat".into();
        // Nothing is chosen while somebody picks.
        assert!(!state.fill("🎂"));
        state.empty(0);
        assert!(state.places().is_none());
        state.edit(&["👍", "❤️", "😂"]);
        assert_eq!(state.text(), "");
        let places = |state: &State| *state.places().unwrap();
        assert!(state.fill("🎂"));
        assert!(!state.fill("👍"), "it has a place");
        assert!(state.fill("🎉") && is_full(&places(&state)));
        assert!(!state.fill("😮"));
        // The others stay where they are, and the next one takes the free place.
        state.empty(1);
        assert_eq!(places(&state)[..3], [Some("👍"), None, Some("😂")]);
        // Pressed twice, "Edit" begins once.
        state.edit(&[]);
        assert!(state.fill("😮"));
        assert_eq!(places(&state)[1], Some("😮"));
        state.done();
        assert_eq!(state, State::default());
        // An older file may have more of them.
        state.edit(&["👍", "❤️", "😂", "🎂", "🎉", "😮"]);
        assert!(is_full(&places(&state)));
    }

    fn texts(emoji: Vec<&'static Emoji>) -> Vec<&'static str> {
        emoji.into_iter().map(|emoji| emoji.text).collect()
    }

    #[test]
    fn a_search_begins_with_what_the_word_stands_for() {
        assert_eq!(texts(called("red_heart")), ["❤️"]);
        assert_eq!(texts(called("Red Heart")), ["❤️"]);
        assert!(called("red hea").is_empty() && called("").is_empty());
        assert!(results("  ").is_empty() && results("qqq").is_empty());
        for word in ["joy", "heart", "cat", "red_heart"] {
            let found = texts(results(word));
            assert_eq!(found.first(), texts(called(word)).first(), "{word}");
            let mut once = found.clone();
            once.sort_unstable();
            once.dedup();
            assert_eq!(once.len(), found.len(), "{word}");
        }
    }

    #[test]
    fn what_is_at_hand_comes_from_the_settings_and_goes_there() {
        let mut settings = Settings::default();
        assert_eq!(AtHand::of(&settings).quick, ["👍", "❤️", "😂"]);
        Keep::Used("🎂").save(&mut settings);
        Keep::Used("👍").save(&mut settings);
        Keep::Quick(vec!["🎉"]).save(&mut settings);
        // A newer version may have saved one that this one does not know.
        settings.quick_reactions.push("no emoji".into());
        let hand = AtHand::of(&settings);
        assert_eq!((hand.quick, hand.recent), (vec!["🎉"], vec!["👍", "🎂"]));
    }

    #[test]
    fn every_emoji_on_offer_has_a_picture() {
        let ctx = egui::Context::default();
        crate::theme::install_fonts(&ctx);
        let mut output = ctx.run_ui(Default::default(), |ui| {
            let picture = |text: &str| {
                let font = egui::FontId::proportional(22.0);
                let galley = ui
                    .painter()
                    .layout_no_wrap(text.into(), font, egui::Color32::WHITE);
                galley.rows[0].glyphs[0].uv_rect
            };
            // egui draws this one for a character that no font has.
            let missing = picture("◻");
            assert_eq!(picture("\u{10ffff}"), missing);
            let all = categories().iter().flat_map(|category| &category.emoji);
            for emoji in all.filter(|emoji| emoji.text != "◻️") {
                assert_ne!(picture(emoji.text), missing, "{}", emoji.name);
            }
        });
        output.textures_delta.clear();
    }
}
