//! Which menus, popovers and sheets are open, and where keyboard focus is in them.
//!
//! egui remembers one popup, lets every popup see the same Esc, and moves focus between everything
//! on screen, including what a dialog covers. The kit keeps its own [`Stack`] instead. A plugin
//! hands it the keys that belong to the top layer before egui or the app can read them.

use std::cmp::Ordering;

use egui::{
    Context, Event, FocusDirection, FullOutput, Id, Key, LayerId, Modifiers, Pos2, RawInput, Rect,
    Response, Sense, Ui, Vec2, ViewportIdMap, WidgetRect, accesskit, vec2,
};

/// How the last command arrived.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Via {
    /// Tab or an arrow key, which moves focus.
    Travel,
    /// Any other key that commands a control, or assistive technology.
    #[default]
    Key,
    /// The mouse or a finger. Nothing shows a focus ring for these.
    Pointer,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Kind {
    /// A list of commands. Up and Down move between them.
    Menu,
    /// Controls beside their trigger. The rest of the window stays usable.
    Popover,
    /// A dialog. Nothing below it can be used.
    Sheet,
}

/// One open layer.
///
/// | State | Meaning |
/// | --- | --- |
/// | `Opening` | Opened during this pass. Its size is unknown, so nobody sees it yet. |
/// | `Open` | On screen at `rect`. |
/// | `Dismissed` | Esc was pressed on a layer that decides itself what that does, as every sheet does. Its owner hears so the next time it draws it. |
///
/// `drawn` moves `Opening` to `Open`. Esc moves such a layer from `Open` to `Dismissed`, and
/// `take_dismissed` moves it back, because the owner may keep it open. A layer has no closed
/// state: it leaves the [`Stack`].
#[derive(Clone, Copy, Debug, PartialEq)]
enum Stage {
    Opening,
    Open(Rect),
    Dismissed(Rect),
}

/// Where keyboard focus is, as far as one layer is concerned.
///
/// | State | Meaning |
/// | --- | --- |
/// | `Due` | Focus belongs inside as soon as something there can take it. May name what. |
/// | `Idle` | Nothing inside has focus, and that is fine. May name where Tab continues. |
/// | `On` | This control has focus. |
///
/// Sheets, and layers opened from the keyboard, start `Due`. A menu opened with the mouse starts
/// `Idle`, so nothing is marked before the first arrow key. A sheet only leaves `On` when a click
/// takes focus away. Otherwise a control that vanishes, or a text field that ends with Enter, gives
/// focus back to the sheet.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Within {
    Due(Option<Id>),
    Idle(Option<Id>),
    On(Id),
}

/// A key that moves focus inside the top layer.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Step {
    Next,
    Previous,
    First,
    Last,
    /// The first control of the next line. Those beside each other are one line.
    LineDown,
    LineUp,
    /// Nearest control in this direction. Unlike the others it does not wrap.
    Toward(Vec2),
}

#[derive(Clone, Copy, Debug)]
struct Layer {
    id: Id,
    kind: Kind,
    /// Where it paints, so its controls can be told from the rest.
    area: LayerId,
    /// The trigger. A press on it is a click for the trigger to handle, not a press outside.
    anchor: Rect,
    stage: Stage,
    within: Within,
    origin: Option<Origin>,
    /// Cleared after every pass, to notice when the owner stops drawing it.
    drawn: bool,
    /// Whether its trigger was out of sight in the last pass.
    adrift: bool,
    /// Esc goes to its owner, who may have something to put away first.
    asks: bool,
}

/// The control that gets focus back, and the paint layer it is in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Origin {
    pub id: Id,
    pub area: LayerId,
}

/// A layer that closed during this pass.
#[derive(Clone, Copy, Debug)]
struct Gone {
    area: LayerId,
    origin: Option<Origin>,
}

/// Keys that do their work once, however long they are held. Otherwise the Enter that opened a
/// dialog would answer it too, and Esc would close everything in turn.
const ONCE: [Key; 3] = [Key::Escape, Key::Enter, Key::Space];

/// The first of the two presses of somebody who presses everything twice.
#[derive(Clone, Copy, Debug, PartialEq)]
struct First {
    /// Where the pointer was. None for a key.
    at: Option<Pos2>,
    /// When it is too late for the second one, in the time of egui.
    until: f64,
}

/// The most that lies between two presses that belong together, in seconds and in points.
const TWICE: f64 = 0.4;
const STILL: f32 = 24.0;

/// The open menus, popovers and sheets of one window, bottom first.
///
/// Events:
///
/// - `open`: a trigger was used, or a sheet was drawn for the first time.
/// - `key`: Esc closes the top menu or popover, or dismisses the top sheet. The app only sees it
///   when nothing is open. Tab, and the arrows in a menu, move focus. A popover can ask for its Esc,
///   and is dismissed like a sheet then.
/// - `press`: a press closes every menu and popover above the layer it lands in. Sheets stay, their
///   backdrop reports its own click.
/// - `close`: something was picked, or the owner closed it.
/// - `drift`: its trigger is out of sight. The second pass in a row closes it.
/// - `sweep`: the end of a pass. Layers their owner no longer draws are gone.
///
/// Invariants:
///
/// - An id is in the stack once.
/// - Only the top layer gets keys.
/// - One press of Esc, Enter or Space does one thing. The repeats of a held key go nowhere, except
///   into the text field it was pressed in.
/// - Focus returns to where a layer was opened from when it closes from the keyboard, unless
///   something that is still open took it. When that place is gone, such as a row that was just
///   deleted, its [`heir`] on that page gets the focus, or the title of the page if there is none.
///   After a mouse click nothing has focus, as after every other click, so that Space cannot press
///   the trigger again.
/// - A layer opened from a closed one returns focus to where that one was opened from.
/// - A layer is in front of what it was opened from.
#[derive(Debug, Default)]
pub(crate) struct Stack {
    layers: Vec<Layer>,
    /// Those of [`ONCE`] that are down, with the text field they were pressed in.
    held: Vec<(Key, Option<Id>)>,
    steps: Vec<Step>,
    /// What gets the focus back, unless something that is still open has claimed it by then.
    back: Option<Id>,
    /// In the order they closed.
    gone: Vec<Gone>,
    /// The control clicked last pass. A sheet that opens now belongs to it.
    clicked: Option<Origin>,
    /// What the user commanded last without the mouse, see [`keep_focus`].
    used: Option<Id>,
    /// The parts of the window that keep the focus among their controls in this pass.
    parts: Vec<Part>,
    /// Its second press does nothing, see [`ignore_second_press`].
    first: Option<First>,
    /// The title of the page that this pass drew, see [`starts_here`].
    title: Option<Id>,
    /// The title that had the focus at the end of the last pass.
    resting: Option<Id>,
}

/// A page or a list, which passes the focus on to its own controls only.
#[derive(Clone, Copy, Debug)]
struct Part {
    layer: LayerId,
    rect: Rect,
}

impl Part {
    fn holds(&self, widget: &WidgetRect) -> bool {
        widget.layer_id == self.layer && self.rect.contains(widget.rect.center())
    }
}

impl Stack {
    pub fn any(&self) -> bool {
        !self.layers.is_empty()
    }

    pub fn has_sheet(&self) -> bool {
        self.layers.iter().any(|layer| layer.kind == Kind::Sheet)
    }

    pub fn is_open(&self, id: Id) -> bool {
        self.layers.iter().any(|layer| layer.id == id)
    }

    /// Whether this paint layer is a menu.
    pub fn is_menu(&self, area: LayerId) -> bool {
        let is = |layer: &Layer| layer.area == area && layer.kind == Kind::Menu;
        self.layers.iter().any(is)
    }

    /// Whether this paint layer gets the keys.
    pub fn is_top(&self, area: LayerId) -> bool {
        self.layers.last().is_some_and(|layer| layer.area == area)
    }

    /// Whether a menu or popover opened from inside this part of a paint layer is open.
    pub fn open_from(&self, area: LayerId, rect: Rect) -> bool {
        self.anchors(area)
            .any(|anchor| rect.contains(anchor.center()))
    }

    /// Whether one is open that was opened from another part of this paint layer.
    pub fn open_beside(&self, area: LayerId, rect: Rect) -> bool {
        self.anchors(area)
            .any(|anchor| !rect.contains(anchor.center()))
    }

    /// Where the open menus and popovers of a paint layer belong to, as soon as they have a place.
    fn anchors(&self, area: LayerId) -> impl Iterator<Item = Rect> {
        self.layers
            .iter()
            .filter(move |layer| {
                layer.kind != Kind::Sheet
                    && layer.origin.is_some_and(|origin| origin.area == area)
                    && layer.anchor.is_finite()
            })
            .map(|layer| layer.anchor)
    }

    /// What in this paint layer gets the focus back when something open closes.
    fn origins(&self, area: LayerId) -> Vec<Id> {
        let origins = self.layers.iter().filter_map(|layer| layer.origin);
        let own = origins.filter(|origin| origin.area == area);
        own.map(|origin| origin.id).collect()
    }

    fn find(&mut self, id: Id) -> Option<&mut Layer> {
        self.layers.iter_mut().find(|layer| layer.id == id)
    }

    fn at(&mut self, area: LayerId) -> Option<&mut Layer> {
        self.layers.iter_mut().find(|layer| layer.area == area)
    }

    /// Opens a layer on top. Menus and popovers that are not below it close first.
    pub fn open(&mut self, id: Id, kind: Kind, area: LayerId, origin: Option<Origin>, via: Via) {
        if self.is_open(id) {
            return;
        }
        let origin = self.surviving(origin);
        self.back = None;
        if kind != Kind::Sheet {
            let below = origin
                .and_then(|origin| self.layers.iter().position(|l| l.area == origin.area))
                .map_or(0, |index| index + 1);
            while self.layers.len() > below
                && self.layers.last().is_some_and(|l| l.kind != Kind::Sheet)
            {
                self.remove(self.layers.len() - 1, Via::Pointer);
            }
        }
        self.layers.push(Layer {
            id,
            kind,
            area,
            anchor: Rect::NOTHING,
            stage: Stage::Opening,
            within: if kind == Kind::Sheet || via != Via::Pointer {
                Within::Due(None)
            } else {
                Within::Idle(None)
            },
            origin,
            drawn: true,
            adrift: false,
            asks: kind == Kind::Sheet,
        });
    }

    /// Whether its owner wants to hear of Esc now, instead of having the layer closed.
    pub fn ask(&mut self, id: Id, asks: bool) {
        if let Some(layer) = self.find(id) {
            layer.asks = asks;
        }
    }

    /// This gets the focus when it closes, and not its trigger. Both are in one paint layer.
    pub fn returns(&mut self, id: Id, to: Id) {
        if let Some(origin) = self.find(id).and_then(|layer| layer.origin.as_mut()) {
            origin.id = to;
        }
    }

    /// Its trigger is out of sight. A row whose controls changed puts them in a wrong place for one
    /// pass, so only the second pass in a row counts as scrolled away.
    pub fn drift(&mut self, id: Id) {
        let Some(layer) = self.find(id) else {
            return;
        };
        layer.drawn = true;
        if std::mem::replace(&mut layer.adrift, true) {
            self.close(id, Via::Pointer);
        }
    }

    /// Its owner drew it. Returns whether it had another size before, or none, so that this pass
    /// placed it by a wrong one.
    pub fn drawn(&mut self, id: Id, rect: Rect, anchor: Rect) -> bool {
        let Some(layer) = self.find(id) else {
            return false;
        };
        layer.drawn = true;
        layer.adrift = false;
        layer.anchor = anchor;
        let (stage, before) = match layer.stage {
            Stage::Opening => (Stage::Open(rect), None),
            Stage::Open(before) => (Stage::Open(rect), Some(before)),
            Stage::Dismissed(before) => (Stage::Dismissed(rect), Some(before)),
        };
        layer.stage = stage;
        before.is_none_or(|before| (before.size() - rect.size()).abs().max_elem() > 0.5)
    }

    /// The height it was last drawn with.
    pub fn height(&self, id: Id) -> Option<f32> {
        let layer = self.layers.iter().find(|layer| layer.id == id)?;
        match layer.stage {
            Stage::Opening => None,
            Stage::Open(rect) | Stage::Dismissed(rect) => Some(rect.height()),
        }
    }

    pub fn is_opening(&self, id: Id) -> bool {
        self.layers
            .iter()
            .any(|layer| layer.id == id && layer.stage == Stage::Opening)
    }

    /// Whether Esc was pressed on this layer. Answers once.
    pub fn take_dismissed(&mut self, id: Id) -> bool {
        match self.find(id) {
            Some(layer) => match layer.stage {
                Stage::Dismissed(rect) => {
                    layer.stage = Stage::Open(rect);
                    true
                }
                _ => false,
            },
            None => false,
        }
    }

    /// Something was picked, or the owner closed this layer.
    pub fn close(&mut self, id: Id, via: Via) {
        if let Some(index) = self.layers.iter().position(|layer| layer.id == id) {
            self.remove(index, via);
        }
    }

    /// Something in a layer that closed during this pass stands for where that was opened from.
    fn surviving(&self, origin: Option<Origin>) -> Option<Origin> {
        let mut origin = origin;
        for gone in &self.gone {
            if origin.is_some_and(|origin| origin.area == gone.area) {
                origin = gone.origin;
            }
        }
        origin
    }

    fn remove(&mut self, index: usize, via: Via) {
        let gone = self.layers.remove(index);
        self.gone.push(Gone {
            area: gone.area,
            origin: gone.origin,
        });
        for layer in &mut self.layers[index..] {
            if layer.origin.is_some_and(|origin| origin.area == gone.area) {
                layer.origin = gone.origin;
            }
        }
        // Focus belongs to whatever is now on top, unless that is still open above this one.
        if index == self.layers.len()
            && via != Via::Pointer
            && let Some(origin) = gone.origin
        {
            self.back = Some(origin.id);
        }
    }

    /// Whether this press only repeats one that has already done its work. `field` is the text field
    /// that has focus.
    fn repeats(&mut self, key: Key, pressed: bool, field: Option<Id>) -> bool {
        if !ONCE.contains(&key) {
            return false;
        }
        let down = self.held.iter().position(|(held, _)| *held == key);
        let down = down.map(|index| self.held.remove(index));
        if !pressed {
            return false;
        }
        let first = down.map_or(field, |(_, first)| first);
        self.held.push((key, first));
        // Holding Enter in a text field goes on adding lines there.
        down.is_some() && (key == Key::Escape || field.is_none() || field != first)
    }

    /// A key was pressed. Returns whether a layer took it.
    fn key(&mut self, key: Key, modifiers: Modifiers, typing: bool) -> bool {
        let plain = modifiers.is_none();
        let Some(top) = self.layers.last_mut() else {
            return false;
        };
        let step = match key {
            Key::Escape if plain => {
                if !top.asks {
                    self.remove(self.layers.len() - 1, Via::Key);
                } else if let Stage::Open(rect) = top.stage {
                    top.stage = Stage::Dismissed(rect);
                }
                return true;
            }
            Key::Tab if plain => Step::Next,
            Key::Tab if modifiers.shift_only() => Step::Previous,
            Key::ArrowDown if plain && top.kind == Kind::Menu => Step::LineDown,
            Key::ArrowUp if plain && top.kind == Kind::Menu => Step::LineUp,
            Key::Home if plain && !typing && top.kind == Kind::Menu => Step::First,
            Key::End if plain && !typing && top.kind == Kind::Menu => Step::Last,
            Key::ArrowDown | Key::ArrowUp | Key::ArrowLeft | Key::ArrowRight => {
                // The focused control sees the arrow first. It may be a slider.
                if plain && !typing {
                    self.steps.push(Step::Toward(match key {
                        Key::ArrowDown => Vec2::DOWN,
                        Key::ArrowUp => Vec2::UP,
                        Key::ArrowLeft => Vec2::LEFT,
                        _ => Vec2::RIGHT,
                    }));
                }
                return false;
            }
            _ => return false,
        };
        self.steps.push(step);
        true
    }

    /// Whether this event is the second press on something that the first one took away. Anything
    /// else that somebody does ends the wait for it.
    fn is_second(&mut self, event: &Event, now: Option<f64>) -> bool {
        let Some(first) = self.first else {
            return false;
        };
        let again = match (event, first.at) {
            (Event::PointerButton { pos, .. }, Some(at)) => pos.distance(at) < STILL,
            (
                Event::Key {
                    key: Key::Enter | Key::Space,
                    pressed: true,
                    ..
                },
                None,
            ) => true,
            // Also without a key, such as when somebody pastes.
            (Event::Text(_) | Event::Paste(_), _) => false,
            (Event::PointerButton { pressed, .. } | Event::Key { pressed, .. }, _) if *pressed => {
                false
            }
            _ => return false,
        };
        let again = again && now.is_some_and(|now| now < first.until);
        if !again {
            self.first = None;
        }
        again
    }

    fn press(&mut self, at: Pos2) {
        while let Some(top) = self.layers.last() {
            let inside = matches!(top.stage, Stage::Open(rect) if rect.contains(at));
            if inside || top.kind == Kind::Sheet || top.anchor.contains(at) {
                return;
            }
            self.remove(self.layers.len() - 1, Via::Pointer);
        }
    }

    /// The end of a pass, in which `clicked` was clicked. Drops layers that were not drawn.
    fn sweep(&mut self, via: Via, clicked: Option<Origin>) {
        while let Some(index) = self.layers.iter().rposition(|layer| !layer.drawn) {
            self.remove(index, via);
        }
        for layer in &mut self.layers {
            layer.drawn = false;
        }
        self.clicked = self.surviving(clicked);
        self.steps.clear();
    }

    /// The focused control uses the arrow keys itself.
    pub fn keep_arrows(&mut self) {
        self.steps.retain(|step| !matches!(step, Step::Toward(_)));
    }

    /// Names what gets the first focus. The first offer wins, so a field beats the buttons below it.
    /// Whoever opens a popover with a field is about to type, so that also counts after a click.
    pub fn offer_focus(&mut self, area: LayerId, id: Id) {
        let Some(layer) = self.at(area) else { return };
        let fresh = layer.kind == Kind::Popover && layer.stage == Stage::Opening;
        if layer.within == Within::Due(None) || (fresh && layer.within == Within::Idle(None)) {
            layer.within = Within::Due(Some(id));
        }
    }
}

impl Layer {
    /// Settles where focus is once this layer has drawn its controls. Returns what must take it.
    ///
    /// `controls` are in reading order, and `last` is a control that never gets focus by itself.
    /// `clicked` says that a click may have taken focus away during this pass.
    fn hold(
        &mut self,
        controls: &[(Id, Rect)],
        last: Option<Id>,
        focused: Option<Id>,
        clicked: bool,
    ) -> Option<Id> {
        let has = |id: Id| controls.iter().any(|(control, _)| *control == id);
        if let Some(id) = focused.filter(|id| has(*id)) {
            self.within = Within::On(id);
            return None;
        }
        let first = || {
            controls
                .iter()
                .map(|(id, _)| *id)
                .find(|id| Some(*id) != last)
        };
        let next = match self.within {
            Within::Due(wanted) => wanted.filter(|id| has(*id)).or_else(first)?,
            Within::On(id) if self.kind == Kind::Sheet && !clicked => {
                Some(id).filter(|id| has(*id)).or_else(first)?
            }
            Within::On(id) => {
                self.within = Within::Idle(Some(id));
                return None;
            }
            // Focus is on something a sheet covers.
            Within::Idle(id) if self.kind == Kind::Sheet && focused.is_some() => {
                id.filter(|id| has(*id)).or_else(first)?
            }
            Within::Idle(_) => return None,
        };
        self.within = Within::On(next);
        Some(next)
    }

    /// Where a key moves focus. Tab, and up and down in a menu, wrap around.
    fn step(&self, step: Step, controls: &[(Id, Rect)]) -> Option<Id> {
        let from = match self.within {
            Within::Due(id) | Within::Idle(id) => id,
            Within::On(id) => Some(id),
        };
        let index = from.and_then(|id| controls.iter().position(|(control, _)| *control == id));
        let count = controls.len();
        let to = match (step, index) {
            (Step::Next, Some(index)) => (index + 1) % count,
            (Step::Previous, Some(index)) => (index + count - 1) % count,
            (Step::Next | Step::First, _) => 0,
            (Step::Previous | Step::Last, _) => count.checked_sub(1)?,
            (Step::LineDown, index) => {
                let lines = lines(controls);
                let on = index.map(|index| lines[index]);
                let below = lines.iter().position(|line| Some(*line) > on);
                below.unwrap_or(0)
            }
            (Step::LineUp, index) => {
                let lines = lines(controls);
                let above = index.and_then(|index| lines[index].checked_sub(1));
                let to = above.or(lines.last().copied())?;
                lines.iter().position(|line| *line == to)?
            }
            (Step::Toward(_), None) => return None,
            (Step::Toward(direction), Some(index)) => {
                return toward(controls[index], direction, controls);
            }
        };
        controls.get(to).map(|(id, _)| *id)
    }
}

/// The line of each control, from the top.
fn lines(controls: &[(Id, Rect)]) -> Vec<usize> {
    let mut line = 0;
    let mut before: Option<Rect> = None;
    let line_of = |(_, rect): &(Id, Rect)| {
        let beside = |before: Rect| before.y_range().contains(rect.center().y);
        if before.replace(*rect).is_some_and(|before| !beside(before)) {
            line += 1;
        }
        line
    };
    controls.iter().map(line_of).collect()
}

/// The nearest control in a direction, within 45 degrees of it.
fn toward(from: (Id, Rect), direction: Vec2, controls: &[(Id, Rect)]) -> Option<Id> {
    let apart = |a: egui::Rangef, b: egui::Rangef| {
        let overlap = a.intersection(b).span() >= 0.5 * a.span().min(b.span());
        if overlap {
            0.0
        } else {
            a.center() - b.center()
        }
    };
    controls
        .iter()
        .filter(|(id, _)| *id != from.0)
        .filter_map(|(id, rect)| {
            let way = vec2(
                apart(rect.x_range(), from.1.x_range()),
                apart(rect.y_range(), from.1.y_range()),
            );
            let along = way.normalized().dot(direction);
            (along >= std::f32::consts::FRAC_1_SQRT_2)
                .then(|| (*id, way.length() / (along * along)))
        })
        .min_by(|a, b| a.1.total_cmp(&b.1))
        .map(|(id, _)| id)
}

/// Feeds the [`Stack`] of each window and carries out what it asks for. A window that closes takes
/// its stack along, or what was open and held in it would still be there when it opens again.
#[derive(Default)]
struct Layers {
    windows: ViewportIdMap<Stack>,
    via: Via,
}

impl egui::Plugin for Layers {
    fn debug_name(&self) -> &'static str {
        "Clarity layers"
    }

    fn input_hook(&mut self, ctx: &Context, input: &mut RawInput) {
        self.windows
            .retain(|window, _| input.viewports.contains_key(window));
        let stack = self.windows.entry(input.viewport_id).or_default();
        let typing = ctx.text_edit_focused();
        let focused = ctx.memory(|memory| memory.focused());
        let field = focused.filter(|_| typing);
        // A popup that egui manages itself lies above the kit's layers and closes on Esc too.
        let covered = egui::Popup::is_any_open(ctx);
        let via = &mut self.via;
        let now = input.time;
        input.events.retain(|event| !stack.is_second(event, now));
        input.events.retain(|event| match event {
            Event::Key {
                key,
                pressed,
                modifiers,
                ..
            } => {
                if stack.repeats(*key, *pressed, field) {
                    return false;
                }
                if !*pressed {
                    return true;
                }
                match key {
                    Key::Tab | Key::ArrowDown | Key::ArrowUp | Key::ArrowLeft | Key::ArrowRight => {
                        *via = Via::Travel
                    }
                    Key::Enter | Key::Space => {
                        *via = Via::Key;
                        stack.used = focused;
                    }
                    Key::Escape | Key::Home | Key::End | Key::PageUp | Key::PageDown => {
                        *via = Via::Key
                    }
                    // Typing does not say how someone moves around, and neither does editing.
                    Key::A | Key::C | Key::V | Key::X | Key::Y | Key::Z => {}
                    // A shortcut, which can open a dialog.
                    _ if modifiers.command => *via = Via::Key,
                    _ => {}
                }
                (covered && *key == Key::Escape) || !stack.key(*key, *modifiers, typing)
            }
            Event::PointerButton {
                pos, pressed: true, ..
            } => {
                *via = Via::Pointer;
                stack.press(*pos);
                true
            }
            Event::AccessKitActionRequest(request) => {
                if is_covered(ctx, request.target_node) {
                    return false;
                }
                *via = Via::Key;
                stack.used = focused;
                true
            }
            // Releases go to another window from here on.
            Event::WindowFocused(false) => {
                stack.held.clear();
                true
            }
            _ => true,
        });
    }

    fn on_begin_pass(&mut self, ui: &mut Ui) {
        let ctx = ui.ctx();
        let Some(stack) = self.windows.get_mut(&ctx.viewport_id()) else {
            return;
        };
        give_back(ctx, stack);
        stack.parts.clear();
        // Before anything is drawn, so the new focus shows in this pass.
        let steps: Vec<_> = stack
            .steps
            .iter()
            .copied()
            .filter(|step| !matches!(step, Step::Toward(_)))
            .collect();
        if let Some(top) = stack.layers.last_mut()
            && !steps.is_empty()
        {
            let controls = controls(ctx, top.area, false);
            for step in steps {
                if let Some(id) = top.step(step, &controls) {
                    top.within = Within::On(id);
                    ctx.memory_mut(|memory| memory.request_focus(id));
                }
            }
        }
    }

    fn on_end_pass(&mut self, ui: &mut Ui) {
        let ctx = ui.ctx();
        let Some(stack) = self.windows.get_mut(&ctx.viewport_id()) else {
            return;
        };
        if let Some(top) = stack.layers.last_mut() {
            for step in &stack.steps {
                if let Step::Toward(_) = step
                    && let Some(id) = top.step(*step, &controls(ctx, top.area, true))
                {
                    top.within = Within::On(id);
                    ctx.memory_mut(|memory| memory.request_focus(id));
                    ctx.request_repaint();
                }
            }
            // egui would now move focus to the nearest control in the whole window.
            ctx.memory_mut(|memory| memory.move_focus(FocusDirection::None));
        }
        // A row may go away while the question about it is still open.
        let origins = stack.layers.iter_mut().filter_map(|l| l.origin.as_mut());
        for origin in origins.filter(|origin| !is_drawn(ctx, origin.id)) {
            *origin = heir(ctx, &stack.parts, origin.id).unwrap_or(*origin);
        }
        let clicked = ctx
            .viewport(|viewport| viewport.interact_widgets.clicked)
            .and_then(|id| area_of(ctx, id).map(|area| Origin { id, area }));
        stack.sweep(self.via, clicked);
        give_back(ctx, stack);
        stack.gone.clear();
        start_over(ctx, stack, self.via);
        if let Some(layer) = stack.layers.iter().find(|layer| is_behind(ctx, layer))
            && let Some(origin) = layer.origin
        {
            ctx.set_sublayer(origin.area, layer.area);
        }
    }

    /// Focus can go to a control in the very pass that no longer draws it, such as the menu button
    /// of somebody who was just removed. egui lets go of it one pass later. accesskit does not wait:
    /// it ends the program. Until then it hears that focus is on the window.
    fn output_hook(&mut self, _ctx: &Context, output: &mut FullOutput) {
        if let Some(update) = &mut output.platform_output.accesskit_update
            && let Some(tree) = &update.tree
            && !update.nodes.iter().any(|(id, _)| *id == update.focus)
        {
            update.focus = tree.root;
        }
    }
}

/// Whether what this layer was opened from covers it. A tap on a touchpad presses and lets go in one
/// frame. egui then brings the two to the front together, in the order that they had last time.
fn is_behind(ctx: &Context, layer: &Layer) -> bool {
    let below = layer.origin.map(|origin| origin.area);
    let Some(below) = below.filter(|below| below.order == layer.area.order) else {
        return false;
    };
    ctx.memory(|memory| {
        let place = |area| memory.layer_ids().position(|layer| layer == area);
        place(layer.area) < place(below)
    })
}

fn give_back(ctx: &Context, stack: &mut Stack) {
    let Some(back) = stack.back.take() else {
        return;
    };
    // A question can close together with the card below it, and then the focus is in the question.
    let claimed = ctx
        .memory(|memory| memory.focused())
        .and_then(|id| area_of(ctx, id))
        .is_some_and(|area| stack.gone.iter().all(|gone| gone.area != area));
    if !claimed {
        let next = heir(ctx, &stack.parts, back).map_or(back, |heir| heir.id);
        stack.used = Some(next);
        ctx.memory_mut(|memory| memory.request_focus(next));
        ctx.request_repaint();
    }
}

/// When what has the focus is gone and nothing took over from it, the title of the page does.
fn start_over(ctx: &Context, stack: &mut Stack, via: Via) {
    let title = stack.title.take();
    let focused = ctx.memory(|memory| memory.focused());
    let lost = focused.is_some_and(|id| !is_drawn(ctx, id));
    if lost
        && via != Via::Pointer
        && !stack.any()
        && let Some(title) = title
    {
        stack.used = Some(title);
        ctx.memory_mut(|memory| memory.request_focus(title));
        ctx.request_repaint();
    }
    stack.resting = title.filter(|title| ctx.memory(|memory| memory.has_focus(*title)));
}

/// What gets the focus of a control that this pass did not draw, such as the button of a row that
/// left its list: the same button of the next row, or of the row above, or else whatever was
/// nearest. When nothing was near, it is what came next. A control that is there but turned off
/// passes it on in its own row, if it can. Only things that were there before count, by where they
/// were then, so that the focus does not land on another page out of the blue. They are in the same
/// one of `parts`, or the button that closes the window could be the nearest one.
fn heir(ctx: &Context, parts: &[Part], gone: Id) -> Option<Origin> {
    /// Two rows of a list.
    const REACH: f32 = 120.0;
    let usable = |widget: &&WidgetRect| widget.enabled && widget.sense.is_focusable();
    ctx.viewport(|viewport| {
        let (before, now) = (&viewport.prev_pass.widgets, &viewport.this_pass.widgets);
        let gone = before.get(gone)?;
        let part = parts.iter().find(|part| part.holds(gone))?;
        let still = now.get(gone.id);
        if still.filter(usable).is_some() {
            return None;
        }
        let was = gone.rect.center();
        let rank = |rect: Rect| {
            if still.is_some() {
                return (!rect.y_range().contains(was.y), false);
            }
            let sides = [
                rect.left() - gone.rect.left(),
                rect.right() - gone.rect.right(),
            ];
            let column = sides.iter().all(|apart| apart.abs() < 1.0);
            (!column, column && rect.center().y < was.y)
        };
        let far = |rect: Rect| [rect.distance_to_pos(was), rect.center().distance(was)];
        let near = now
            .get_layer(gone.layer_id)
            .filter(usable)
            .filter_map(|widget| before.get(widget.id))
            .filter(|widget| part.holds(widget))
            .filter(|widget| widget.rect.distance_to_pos(was) <= REACH)
            .min_by(|a, b| {
                let nearer = far(a.rect).partial_cmp(&far(b.rect));
                let ranked = rank(a.rect).cmp(&rank(b.rect));
                ranked.then(nearer.unwrap_or(Ordering::Equal))
            });
        let next = || {
            before
                .get_layer(gone.layer_id)
                .skip_while(|widget| widget.id != gone.id)
                .filter(|widget| part.holds(widget))
                .find(|widget| now.get(widget.id).filter(usable).is_some())
        };
        near.or_else(next).map(|widget| Origin {
            id: widget.id,
            area: widget.layer_id,
        })
    })
}

fn is_drawn(ctx: &Context, id: Id) -> bool {
    ctx.viewport(|viewport| viewport.this_pass.widgets.contains(id))
}

/// What can take focus in a paint layer, in the order it was drawn.
fn controls(ctx: &Context, area: LayerId, this_pass: bool) -> Vec<(Id, Rect)> {
    ctx.viewport(|viewport| {
        let pass = if this_pass {
            &viewport.this_pass
        } else {
            &viewport.prev_pass
        };
        pass.widgets
            .get_layer(area)
            .filter(|widget| widget.enabled && widget.sense.is_focusable())
            .map(|widget| (widget.id, widget.rect))
            .collect()
    })
}

/// The first control that this pass drew in `bounds`, as the Tab key would find it.
pub(crate) fn first_control(ui: &Ui, bounds: Rect) -> Option<Id> {
    controls(ui.ctx(), ui.layer_id(), true)
        .into_iter()
        .find(|(_, rect)| bounds.contains(rect.center()))
        .map(|(id, _)| id)
}

fn area_of(ctx: &Context, id: Id) -> Option<LayerId> {
    ctx.viewport(|viewport| {
        [&viewport.this_pass, &viewport.prev_pass]
            .into_iter()
            .find_map(|pass| pass.widgets.get(id))
            .map(|widget| widget.layer_id)
    })
}

/// Whether a sheet covers what assistive technology wants to use. egui itself keeps only the
/// pointer and Tab away from there.
fn is_covered(ctx: &Context, node: accesskit::NodeId) -> bool {
    let area = ctx.viewport(|viewport| {
        [&viewport.this_pass, &viewport.prev_pass]
            .into_iter()
            .flat_map(|pass| pass.widgets.layers())
            .flat_map(|(_, widgets)| widgets)
            .find(|widget| widget.id.accesskit_id() == node)
            .map(|widget| widget.layer_id)
    });
    area.is_some_and(|area| !ctx.memory(|memory| memory.allows_interaction(area)))
}

/// Whether the last command came from the keyboard or assistive technology, so that focus should
/// go where the next step is. After a mouse click nothing has focus.
pub fn by_keyboard(ctx: &Context) -> bool {
    with(ctx, |_, via| via != Via::Pointer)
}

/// This is what a popover is for. It has the focus first when the keyboard opened it, although
/// other controls stand above it. The first one of several counts.
pub fn leads(control: Response) -> Response {
    with(&control.ctx, |stack, via| {
        if via != Via::Pointer {
            stack.offer_focus(control.layer_id, control.id);
        }
    });
    control
}

/// Moves the focus to where the user goes on once a command of theirs is done, which can take until
/// the server has answered. Not after a click, and not when they went on to something else.
pub fn goes_on(control: &Response) {
    let focused = control.ctx.memory(|memory| memory.focused());
    let waits = with(&control.ctx, |stack, via| {
        via != Via::Pointer && (focused.is_none() || focused == stack.used)
    });
    if waits {
        control.request_focus();
    }
}

/// The title of a view that took the place of another one. When the keyboard led here it has the
/// focus, so that a screen reader says it and Tab goes on below it. It is no stop on the way back,
/// because it does nothing. Whoever moved on in the meantime keeps their place. Later it gets the
/// focus of a control that is gone when nothing near that one can take over.
pub fn starts_here(title: &Response) {
    let ctx = &title.ctx;
    let focused = ctx.memory(|memory| memory.focused());
    let gone = |id| ctx.viewport(|viewport| !viewport.this_pass.widgets.contains(id));
    let arrives = appeared(title) && by_keyboard(ctx) && !layer_open(ctx);
    let had_it = with(ctx, |stack, _| {
        stack.title = Some(title.id);
        stack.resting == Some(title.id)
    });
    // Drawing text takes the focus from it.
    let stays = focused.is_none() && had_it;
    if stays || arrives && focused.is_none_or(gone) {
        title.request_focus();
        let _ = title.interact(Sense::focusable_noninteractive());
    }
}

/// Whether this control was not there in the last pass.
pub fn appeared(control: &Response) -> bool {
    let id = control.id;
    !control
        .ctx
        .viewport(|viewport| viewport.prev_pass.widgets.contains(id))
}

/// Call when a page has drawn its controls. Popovers do so themselves. A control that is gone or
/// off because of what it did, such as the button of a row that left its list, passes the focus on
/// to its [`heir`]. Otherwise the next Tab would start at the top of the window. When somebody else
/// took the row out, no other control gets the focus, because the key that is just being pressed
/// was meant for the row. Nor does any when the row was scrolled out of view, because the page
/// would jump back.
pub fn keep_focus(ui: &Ui) {
    let ctx = ui.ctx();
    let part = Part {
        layer: ui.layer_id(),
        rect: ui.clip_rect(),
    };
    let used = with(ctx, |stack, via| {
        stack.parts.push(part);
        stack.used.filter(|_| via != Via::Pointer)
    });
    let focused = ctx.memory(|memory| memory.focused());
    let mine =
        |widget: &WidgetRect| widget.enabled && widget.sense.is_focusable() && part.holds(widget);
    let next = used
        .filter(|used| focused.is_none_or(|focused| focused == *used))
        .filter(|used| ctx.viewport(|v| v.prev_pass.widgets.get(*used).is_some_and(mine)))
        .and_then(|used| heir(ctx, &[part], used));
    if let Some(next) = next {
        ctx.memory_mut(|memory| memory.request_focus(next.id));
        ctx.request_repaint();
    }
}

/// Call before the first frame, so that it does not matter which part of the kit is used first.
pub fn install(ctx: &Context) {
    ctx.plugin_or_default::<Layers>();
}

/// Runs `f` on this window's stack. `f` must not call back into egui, which may hold the same lock.
pub(crate) fn with<R>(ctx: &Context, f: impl FnOnce(&mut Stack, Via) -> R) -> R {
    let window = ctx.viewport_id();
    let handle = ctx.plugin_or_default::<Layers>();
    let mut layers = handle.lock();
    let via = layers.via;
    f(layers.windows.entry(window).or_default(), via)
}

/// The mouse moved onto something that marks itself, like a menu row. Focus rings go away.
pub(crate) fn pointing(ctx: &Context) {
    ctx.plugin_or_default::<Layers>().lock().via = Via::Pointer;
}

/// Some people press everything twice. When a press takes away what it was on, the second one would
/// go to whatever lies below, or to what has the focus now. Call this with the first one, and the
/// second one does nothing.
pub fn ignore_second_press(ctx: &Context) {
    let (at, now) = ctx.input(|input| (input.pointer.interact_pos(), input.time));
    with(ctx, |stack, via| {
        stack.first = Some(First {
            at: at.filter(|_| via == Via::Pointer),
            until: now + TWICE,
        });
    });
}

/// Where focus returns when a sheet that opens now closes again.
pub(crate) fn origin(ctx: &Context) -> Option<Origin> {
    let now = ctx.viewport(|viewport| viewport.interact_widgets.clicked);
    let of = |id: Id| area_of(ctx, id).map(|area| Origin { id, area });
    now.and_then(of)
        .or_else(|| with(ctx, |stack, _| stack.clicked))
        .or_else(|| ctx.memory(|memory| memory.focused()).and_then(of))
}

/// Call after a layer has drawn its controls. `last` never gets focus by itself.
pub(crate) fn hold_focus(ctx: &Context, id: Id, area: LayerId, last: Option<Id>) {
    let controls = controls(ctx, area, true);
    let focused = ctx.memory(|memory| memory.focused());
    let clicked = ctx.input(|input| input.pointer.any_click() || input.pointer.any_pressed());
    let next = with(ctx, |stack, _| {
        if !stack.is_top(area) {
            return None;
        }
        stack
            .find(id)
            .and_then(|layer| layer.hold(&controls, last, focused, clicked))
    });
    if let Some(next) = next {
        ctx.memory_mut(|memory| memory.request_focus(next));
        ctx.request_repaint();
    }
}

/// Whether any menu, popover or sheet of the kit is open in this window. Esc belongs to it.
pub fn layer_open(ctx: &Context) -> bool {
    with(ctx, |stack, _| stack.any())
}

/// Whether a sheet is open in this window. App shortcuts stay quiet meanwhile.
pub fn sheet_open(ctx: &Context) -> bool {
    with(ctx, |stack, _| stack.has_sheet())
}

/// Whether something open, such as a dialog, gives the focus back to a control in `rect`.
pub(crate) fn returns_to(ui: &Ui, rect: Rect) -> bool {
    let origins = with(ui.ctx(), |stack, _| stack.origins(ui.layer_id()));
    ui.ctx().viewport(|viewport| {
        let passes = [&viewport.this_pass, &viewport.prev_pass];
        let control = |id| passes.iter().find_map(|pass| pass.widgets.get(id));
        let mut controls = origins.into_iter().filter_map(control);
        controls.any(|control| rect.contains(control.rect.center()))
    })
}

/// Closes the menu or popover that contains `ui`, as picking a menu item does.
pub fn close_layer(ui: &Ui) {
    let area = ui.layer_id();
    with(ui.ctx(), |stack, via| {
        if let Some(id) = stack.at(area).map(|layer| layer.id) {
            stack.close(id, via);
        }
    });
    ui.ctx().request_repaint();
}

/// Whether controls that only show on hover must stay in `rect`: one of them has focus, or the menu
/// it opened is still open.
pub(crate) fn holds_open(ui: &Ui, rect: Rect) -> bool {
    focus_in(ui, rect) || opened_from(ui, rect)
}

/// Whether a menu or popover that was opened from this part of `ui` is open.
pub(crate) fn opened_from(ui: &Ui, rect: Rect) -> bool {
    let area = ui.layer_id();
    with(ui.ctx(), |stack, _| stack.open_from(area, rect))
}

/// Whether a menu or popover is open that was opened from another part of `ui`. The pointer may pass
/// here on its way to it, so nothing new shows up under it.
pub(crate) fn opened_beside(ui: &Ui, rect: Rect) -> bool {
    let area = ui.layer_id();
    with(ui.ctx(), |stack, _| stack.open_beside(area, rect))
}

/// Whether one of these controls has the focus, or gets it back when something open closes.
pub(crate) fn in_use(ui: &Ui, controls: &[Id]) -> bool {
    let focused = ui.memory(|memory| memory.focused());
    let origins = with(ui.ctx(), |stack, _| stack.origins(ui.layer_id()));
    let mut used = origins.iter().chain(&focused);
    used.any(|id| controls.contains(id))
}

/// Everything that this pass has drawn in the paint layer of `ui`, in that order.
pub(crate) fn drawn(ui: &Ui) -> Vec<Id> {
    ui.ctx().viewport(|viewport| {
        let widgets = viewport.this_pass.widgets.get_layer(ui.layer_id());
        widgets.map(|widget| widget.id).collect()
    })
}

/// Whether something in this part of `ui` has keyboard focus.
pub(crate) fn focus_in(ui: &Ui, rect: Rect) -> bool {
    let area = ui.layer_id();
    let ctx = ui.ctx();
    ctx.memory(|memory| memory.focused()).is_some_and(|id| {
        ctx.viewport(|viewport| {
            [&viewport.this_pass, &viewport.prev_pass]
                .into_iter()
                .find_map(|pass| pass.widgets.get(id))
                .is_some_and(|widget| {
                    widget.layer_id == area && rect.contains(widget.rect.center())
                })
        })
    })
}

/// Runs `add`, and returns what has the focus if that was drawn right here, and not in a menu of it.
pub fn with_focus<R>(ui: &mut Ui, add: impl FnOnce(&mut Ui) -> R) -> (R, Option<WidgetRect>) {
    let area = ui.layer_id();
    let focused = ui.memory(|memory| memory.focused());
    let find = |ui: &Ui| {
        ui.ctx()
            .viewport(|viewport| viewport.this_pass.widgets.get(focused?).copied())
            .filter(|widget| widget.layer_id == area)
    };
    let before = find(ui);
    let drawn = add(ui);
    (drawn, find(ui).filter(|_| before.is_none()))
}

/// Focus stays where it is, but nobody is on the way to it any more, so its tooltip goes.
pub(crate) fn settle(ctx: &Context) {
    let handle = ctx.plugin_or_default::<Layers>();
    let mut layers = handle.lock();
    if layers.via == Via::Travel {
        layers.via = Via::Key;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::{Order, ViewportId, pos2};

    fn id(name: &str) -> Id {
        Id::new(name)
    }

    fn area(name: &str) -> LayerId {
        LayerId::new(Order::Foreground, id(name))
    }

    fn page(name: &str) -> Option<Origin> {
        Some(Origin {
            id: id(name),
            area: LayerId::background(),
        })
    }

    fn inside(layer: &str, name: &str) -> Option<Origin> {
        Some(Origin {
            id: id(name),
            area: area(layer),
        })
    }

    fn square(x: f32, y: f32) -> Rect {
        Rect::from_min_size(pos2(x, y), Vec2::splat(10.0))
    }

    /// Opens and draws a layer at `x`, with its trigger just above it.
    fn open(stack: &mut Stack, name: &str, kind: Kind, origin: Option<Origin>, x: f32) {
        stack.open(id(name), kind, area(name), origin, Via::Key);
        assert!(stack.is_opening(id(name)));
        assert!(stack.drawn(id(name), square(x, 100.0), square(x, 80.0)));
        assert!(!stack.is_opening(id(name)));
    }

    fn names(stack: &Stack) -> Vec<Id> {
        stack.layers.iter().map(|layer| layer.id).collect()
    }

    fn press(stack: &mut Stack, key: Key) -> bool {
        stack.key(key, Modifiers::NONE, false)
    }

    #[test]
    fn a_layer_is_opening_until_it_has_been_drawn_once() {
        let mut stack = Stack::default();
        stack.open(id("menu"), Kind::Menu, area("menu"), None, Via::Key);
        assert!(stack.is_opening(id("menu")));
        assert!(stack.drawn(id("menu"), square(0.0, 0.0), Rect::NOTHING));
        assert!(!stack.drawn(id("menu"), square(0.0, 0.0), Rect::NOTHING));
        assert!(!stack.drawn(id("other"), square(0.0, 0.0), Rect::NOTHING));
        stack.open(id("menu"), Kind::Menu, area("menu"), None, Via::Key);
        assert_eq!(names(&stack), [id("menu")], "an id is in the stack once");
        assert!(!stack.is_opening(id("menu")));
    }

    #[test]
    fn a_menu_closes_once_its_trigger_is_out_of_sight_for_two_passes() {
        let mut stack = Stack::default();
        open(&mut stack, "menu", Kind::Menu, page("more"), 0.0);
        stack.drift(id("menu"));
        assert!(!stack.drawn(id("menu"), square(0.0, 100.0), square(0.0, 80.0)));
        stack.drift(id("menu"));
        assert!(stack.is_open(id("menu")), "it was back in between");
        stack.drift(id("menu"));
        assert!(!stack.is_open(id("menu")));
    }

    #[test]
    fn escape_closes_one_layer_per_press_and_reaches_the_app_when_nothing_is_open() {
        let mut stack = Stack::default();
        open(&mut stack, "sheet", Kind::Sheet, page("open"), 0.0);
        open(
            &mut stack,
            "popover",
            Kind::Popover,
            inside("sheet", "volume"),
            0.0,
        );
        open(
            &mut stack,
            "menu",
            Kind::Menu,
            inside("popover", "device"),
            0.0,
        );

        assert!(press(&mut stack, Key::Escape));
        assert_eq!(names(&stack), [id("sheet"), id("popover")]);
        assert_eq!(stack.back.take(), Some(id("device")));

        assert!(press(&mut stack, Key::Escape));
        assert_eq!(names(&stack), [id("sheet")]);
        assert_eq!(stack.back.take(), Some(id("volume")));

        assert!(press(&mut stack, Key::Escape));
        assert!(stack.take_dismissed(id("sheet")), "its owner hears of it");
        assert!(!stack.take_dismissed(id("sheet")), "once");
        assert_eq!(names(&stack), [id("sheet")], "and decides");

        stack.sweep(Via::Key, None);
        stack.sweep(Via::Key, None);
        assert!(!stack.any());
        assert!(!press(&mut stack, Key::Escape), "the app gets this one");
    }

    #[test]
    fn a_held_key_acts_once_except_in_the_text_field_it_was_pressed_in() {
        for key in ONCE {
            let mut stack = Stack::default();
            assert!(!stack.repeats(key, true, None));
            assert!(stack.repeats(key, true, None), "{key:?}");
            assert!(stack.repeats(key, true, None), "{key:?}");
            let opened = Some(id("a field of the dialog it opened"));
            assert!(stack.repeats(key, true, opened), "{key:?}");
            assert!(!stack.repeats(key, false, opened), "its release");
            assert!(!stack.repeats(key, true, opened), "a new press");
            assert_eq!(stack.repeats(key, true, opened), key == Key::Escape);
            assert!(stack.repeats(key, true, None), "{key:?} ended the field");
        }
        let mut stack = Stack::default();
        assert!(!stack.repeats(Key::ArrowDown, true, None));
        assert!(
            !stack.repeats(Key::ArrowDown, true, None),
            "it goes on moving"
        );
        assert!(!stack.repeats(Key::Enter, true, None));
        assert!(!stack.repeats(Key::Space, true, None), "another key");
    }

    #[test]
    fn a_press_closes_what_it_is_outside_of() {
        let mut stack = Stack::default();
        open(&mut stack, "popover", Kind::Popover, page("audio"), 0.0);
        open(
            &mut stack,
            "menu",
            Kind::Menu,
            inside("popover", "device"),
            50.0,
        );
        stack.press(pos2(55.0, 105.0));
        assert_eq!(stack.layers.len(), 2, "inside the menu");
        stack.press(pos2(55.0, 85.0));
        assert_eq!(stack.layers.len(), 2, "on its trigger, which toggles it");
        stack.press(pos2(5.0, 105.0));
        assert_eq!(names(&stack), [id("popover")], "inside the popover");
        stack.press(pos2(500.0, 500.0));
        assert!(!stack.any(), "outside both");
        assert_eq!(stack.back, None, "the click decides where focus goes");
    }

    #[test]
    fn a_press_never_closes_a_sheet() {
        let mut stack = Stack::default();
        open(&mut stack, "sheet", Kind::Sheet, None, 0.0);
        open(
            &mut stack,
            "menu",
            Kind::Menu,
            inside("sheet", "more"),
            50.0,
        );
        stack.press(pos2(500.0, 500.0));
        assert_eq!(names(&stack), [id("sheet")]);
        assert!(!stack.take_dismissed(id("sheet")));
    }

    #[test]
    fn opening_another_menu_replaces_the_one_beside_it() {
        let mut stack = Stack::default();
        open(&mut stack, "sheet", Kind::Sheet, None, 0.0);
        open(
            &mut stack,
            "popover",
            Kind::Popover,
            inside("sheet", "a"),
            0.0,
        );
        open(&mut stack, "first", Kind::Menu, inside("popover", "b"), 0.0);
        open(
            &mut stack,
            "second",
            Kind::Menu,
            inside("popover", "c"),
            0.0,
        );
        assert_eq!(names(&stack), [id("sheet"), id("popover"), id("second")]);
        open(&mut stack, "third", Kind::Menu, inside("sheet", "d"), 0.0);
        assert_eq!(names(&stack), [id("sheet"), id("third")]);
    }

    #[test]
    fn focus_returns_after_a_key_and_not_after_a_click() {
        for (via, back) in [
            (Via::Key, Some(id("more"))),
            (Via::Travel, Some(id("more"))),
            (Via::Pointer, None),
        ] {
            let mut stack = Stack::default();
            open(&mut stack, "menu", Kind::Menu, page("more"), 0.0);
            stack.close(id("menu"), via);
            assert!(!stack.any());
            assert_eq!(stack.back, back, "{via:?}");
        }
    }

    #[test]
    fn a_layer_that_is_no_longer_drawn_is_closed() {
        let mut stack = Stack::default();
        open(&mut stack, "sheet", Kind::Sheet, page("create"), 0.0);
        stack.sweep(Via::Key, None);
        assert!(stack.any(), "it was drawn in this pass");
        stack.sweep(Via::Key, None);
        assert!(!stack.any());
        assert_eq!(stack.back, Some(id("create")));
    }

    #[test]
    fn a_sheet_opened_from_a_menu_returns_focus_to_the_menu_trigger() {
        for picked in [Via::Key, Via::Pointer] {
            // The pick closes the menu, then the sheet opens in the same pass.
            let mut stack = Stack::default();
            open(&mut stack, "menu", Kind::Menu, page("more"), 0.0);
            stack.close(id("menu"), picked);
            open(
                &mut stack,
                "sheet",
                Kind::Sheet,
                inside("menu", "remove"),
                0.0,
            );
            assert_eq!(stack.back, None, "the sheet keeps focus");
            stack.close(id("sheet"), Via::Key);
            assert_eq!(stack.back, Some(id("more")));

            // Or in the next one.
            let mut stack = Stack::default();
            open(&mut stack, "menu", Kind::Menu, page("more"), 0.0);
            stack.close(id("menu"), picked);
            stack.sweep(picked, inside("menu", "remove"));
            let clicked = stack.clicked;
            open(&mut stack, "sheet", Kind::Sheet, clicked, 0.0);
            stack.close(id("sheet"), Via::Key);
            assert_eq!(stack.back, Some(id("more")));
        }

        // The popover goes away while the sheet it opened stays.
        let mut stack = Stack::default();
        open(&mut stack, "card", Kind::Popover, page("mara"), 0.0);
        open(&mut stack, "sheet", Kind::Sheet, inside("card", "ban"), 0.0);
        stack.close(id("card"), Via::Key);
        assert_eq!(names(&stack), [id("sheet")]);
        assert_eq!(stack.back, None, "the sheet keeps focus");
        stack.close(id("sheet"), Via::Key);
        assert_eq!(stack.back, Some(id("mara")));

        // A menu in a popover, both closed by one pick.
        let mut stack = Stack::default();
        open(&mut stack, "card", Kind::Popover, page("mara"), 0.0);
        open(&mut stack, "menu", Kind::Menu, inside("card", "more"), 0.0);
        stack.close(id("menu"), Via::Pointer);
        stack.close(id("card"), Via::Pointer);
        open(&mut stack, "sheet", Kind::Sheet, inside("menu", "ban"), 0.0);
        stack.close(id("sheet"), Via::Key);
        assert_eq!(stack.back, Some(id("mara")));
    }

    fn layer(kind: Kind, within: Within) -> Layer {
        Layer {
            id: id("layer"),
            kind,
            area: area("layer"),
            anchor: Rect::NOTHING,
            stage: Stage::Open(Rect::NOTHING),
            within,
            origin: None,
            drawn: true,
            adrift: false,
            asks: false,
        }
    }

    /// Three controls in a row, then one below the first.
    fn some_controls() -> Vec<(Id, Rect)> {
        vec![
            (id("a"), square(0.0, 0.0)),
            (id("b"), square(20.0, 0.0)),
            (id("c"), square(40.0, 0.0)),
            (id("d"), square(0.0, 20.0)),
        ]
    }

    #[test]
    fn the_first_control_takes_the_focus_that_is_due() {
        let controls = some_controls();
        let mut fresh = layer(Kind::Sheet, Within::Due(None));
        assert_eq!(fresh.hold(&[], None, None, false), None);
        assert_eq!(fresh.within, Within::Due(None), "nothing can take it yet");
        assert_eq!(fresh.hold(&controls, None, None, false), Some(id("a")));
        assert_eq!(fresh.within, Within::On(id("a")));

        let mut fresh = layer(Kind::Sheet, Within::Due(None));
        assert_eq!(
            fresh.hold(&controls, Some(id("a")), None, false),
            Some(id("b")),
            "never a close icon"
        );
        let mut fresh = layer(Kind::Sheet, Within::Due(None));
        assert_eq!(fresh.hold(&controls[..1], Some(id("a")), None, false), None);

        let mut fresh = layer(Kind::Menu, Within::Due(Some(id("c"))));
        assert_eq!(fresh.hold(&controls, None, None, false), Some(id("c")));
        let mut fresh = layer(Kind::Menu, Within::Due(Some(id("gone"))));
        assert_eq!(fresh.hold(&controls, None, None, false), Some(id("a")));
    }

    #[test]
    fn the_first_offer_of_focus_wins() {
        let mut stack = Stack::default();
        open(&mut stack, "sheet", Kind::Sheet, None, 0.0);
        stack.offer_focus(area("other"), id("other"));
        stack.offer_focus(area("sheet"), id("name"));
        stack.offer_focus(area("sheet"), id("create"));
        assert_eq!(stack.layers[0].within, Within::Due(Some(id("name"))));
        stack.layers[0].within = Within::On(id("note"));
        stack.offer_focus(area("sheet"), id("name"));
        assert_eq!(stack.layers[0].within, Within::On(id("note")));
    }

    #[test]
    fn a_popover_with_a_field_starts_in_it_also_after_a_click() {
        for (kind, within) in [
            (Kind::Popover, Within::Due(Some(id("search")))),
            (Kind::Menu, Within::Idle(None)),
        ] {
            let mut stack = Stack::default();
            stack.open(id("picker"), kind, area("picker"), None, Via::Pointer);
            stack.offer_focus(area("picker"), id("search"));
            assert_eq!(stack.layers[0].within, within);
            // Later it is up to the user again.
            stack.layers[0].within = Within::Idle(None);
            stack.drawn(id("picker"), Rect::EVERYTHING, Rect::NOTHING);
            stack.offer_focus(area("picker"), id("search"));
            assert_eq!(stack.layers[0].within, Within::Idle(None));
        }
    }

    #[test]
    fn a_sheet_keeps_focus_until_a_click_takes_it() {
        let controls = some_controls();
        let mut sheet = layer(Kind::Sheet, Within::On(id("b")));
        assert_eq!(
            sheet.hold(&controls, None, None, false),
            Some(id("b")),
            "Enter ended the text field"
        );
        assert_eq!(
            sheet.hold(&controls, None, Some(id("page")), false),
            Some(id("b")),
            "focus went to something the sheet covers"
        );
        assert_eq!(
            sheet.hold(&controls[2..], None, None, false),
            Some(id("c")),
            "the field is gone"
        );
        assert_eq!(sheet.hold(&controls, None, None, true), None);
        assert_eq!(sheet.within, Within::Idle(Some(id("c"))));
        assert_eq!(
            sheet.hold(&controls, None, None, false),
            None,
            "it stays idle"
        );
        assert_eq!(
            sheet.hold(&controls, None, Some(id("page")), false),
            Some(id("c"))
        );
        assert_eq!(sheet.hold(&controls, None, Some(id("a")), false), None);
        assert_eq!(sheet.within, Within::On(id("a")));
    }

    #[test]
    fn a_menu_lets_focus_go() {
        let controls = some_controls();
        for kind in [Kind::Menu, Kind::Popover] {
            let mut menu = layer(kind, Within::On(id("b")));
            assert_eq!(menu.hold(&controls, None, None, false), None);
            assert_eq!(menu.within, Within::Idle(Some(id("b"))));
            assert_eq!(menu.hold(&controls, None, Some(id("page")), false), None);
        }
    }

    #[test]
    fn steps_wrap_and_enter_from_the_matching_end() {
        let controls = some_controls();
        let at = |name: &str| layer(Kind::Menu, Within::On(id(name)));
        let go = |layer: Layer, step| layer.step(step, &controls);
        assert_eq!(go(at("a"), Step::Next), Some(id("b")));
        assert_eq!(go(at("d"), Step::Next), Some(id("a")));
        assert_eq!(go(at("a"), Step::Previous), Some(id("d")));
        assert_eq!(go(at("b"), Step::First), Some(id("a")));
        assert_eq!(go(at("b"), Step::Last), Some(id("d")));
        assert_eq!(go(at("gone"), Step::Next), Some(id("a")));

        let idle = layer(Kind::Menu, Within::Idle(None));
        assert_eq!(go(idle, Step::Next), Some(id("a")));
        assert_eq!(go(idle, Step::Previous), Some(id("d")));
        assert_eq!(idle.step(Step::Next, &[]), None);
        assert_eq!(idle.step(Step::Previous, &[]), None);
        let left = layer(Kind::Sheet, Within::Idle(Some(id("b"))));
        assert_eq!(go(left, Step::Next), Some(id("c")), "Tab continues there");
    }

    #[test]
    fn up_and_down_in_a_menu_go_from_line_to_line() {
        // Three beside each other, then one below them and another one.
        let mut controls = some_controls();
        controls.push((id("e"), square(0.0, 40.0)));
        let go = |within, step| layer(Kind::Menu, within).step(step, &controls);
        let from = |name: &str, step| go(Within::On(id(name)), step);
        for (at, below, above) in [
            ("a", "d", "e"),
            ("b", "d", "e"),
            ("c", "d", "e"),
            ("d", "e", "a"),
            ("e", "a", "d"),
        ] {
            assert_eq!(from(at, Step::LineDown), Some(id(below)), "{at}");
            assert_eq!(from(at, Step::LineUp), Some(id(above)), "{at}");
        }
        assert_eq!(go(Within::Idle(None), Step::LineDown), Some(id("a")));
        assert_eq!(go(Within::Idle(None), Step::LineUp), Some(id("e")));
        for step in [Step::LineDown, Step::LineUp] {
            assert_eq!(layer(Kind::Menu, Within::Idle(None)).step(step, &[]), None);
        }
    }

    #[test]
    fn arrows_find_the_nearest_control_in_their_direction() {
        let controls = some_controls();
        let at = |name: &str| layer(Kind::Popover, Within::On(id(name)));
        let go = |layer: Layer, way| layer.step(Step::Toward(way), &controls);
        assert_eq!(go(at("a"), Vec2::RIGHT), Some(id("b")));
        assert_eq!(go(at("c"), Vec2::LEFT), Some(id("b")));
        assert_eq!(go(at("a"), Vec2::DOWN), Some(id("d")));
        assert_eq!(go(at("d"), Vec2::UP), Some(id("a")));
        assert_eq!(go(at("a"), Vec2::LEFT), None, "it does not wrap");
        assert_eq!(
            go(layer(Kind::Popover, Within::Idle(None)), Vec2::DOWN),
            None
        );
    }

    #[test]
    fn only_the_top_layer_takes_keys_and_text_fields_keep_theirs() {
        let none = Modifiers::NONE;
        let mut stack = Stack::default();
        assert!(!stack.key(Key::Tab, none, false), "nothing is open");
        assert!(!stack.key(Key::ArrowDown, none, false));

        open(&mut stack, "sheet", Kind::Sheet, None, 0.0);
        assert!(stack.key(Key::Tab, none, false));
        assert!(stack.key(Key::Tab, Modifiers::SHIFT, false));
        assert!(!stack.key(Key::Tab, Modifiers::CTRL, false));
        assert_eq!(stack.steps, [Step::Next, Step::Previous]);
        stack.steps.clear();
        assert!(!stack.key(Key::ArrowDown, none, true), "in a text field");
        assert_eq!(stack.steps, []);
        assert!(!stack.key(Key::ArrowDown, none, false), "maybe a slider");
        assert_eq!(stack.steps, [Step::Toward(Vec2::DOWN)]);
        stack.keep_arrows();
        assert_eq!(stack.steps, [], "it is a slider");
        assert!(!stack.key(Key::Enter, none, false));

        open(&mut stack, "menu", Kind::Menu, None, 0.0);
        assert!(stack.key(Key::ArrowDown, none, true));
        assert!(stack.key(Key::ArrowUp, none, false));
        assert!(stack.key(Key::Home, none, false));
        assert!(stack.key(Key::End, none, false));
        assert!(!stack.key(Key::End, none, true), "in a text field");
        assert_eq!(
            stack.steps,
            [Step::LineDown, Step::LineUp, Step::First, Step::Last]
        );
        stack.steps.clear();
        assert!(!stack.key(Key::ArrowRight, none, true), "in a text field");
        assert_eq!(stack.steps, []);
        assert!(!stack.key(Key::ArrowRight, none, false), "maybe a slider");
        assert_eq!(stack.steps, [Step::Toward(Vec2::RIGHT)]);
        assert!(!stack.key(Key::Escape, Modifiers::CTRL, false));
        assert!(stack.key(Key::Escape, none, false));
        assert_eq!(names(&stack), [id("sheet")]);
    }

    #[test]
    fn a_window_that_opens_again_has_nothing_open_or_held() {
        let ctx = Context::default();
        let frame = |window, on_screen: &[ViewportId], draw: &mut dyn FnMut(&Context)| {
            let input = RawInput {
                viewport_id: window,
                viewports: on_screen
                    .iter()
                    .map(|id| (*id, Default::default()))
                    .collect(),
                events: vec![Event::Key {
                    key: Key::Escape,
                    physical_key: None,
                    pressed: true,
                    repeat: false,
                    modifiers: Modifiers::NONE,
                }],
                ..Default::default()
            };
            let mut output = ctx.run_ui(input, |ui| draw(ui.ctx()));
            output.textures_delta.clear();
        };
        let both = [ViewportId::ROOT, ViewportId::from_hash_of("pop out")];
        frame(both[1], &both, &mut |ctx| {
            with(ctx, |stack, _| {
                stack.open(id("menu"), Kind::Menu, area("menu"), None, Via::Pointer);
            });
        });
        frame(both[0], &both[..1], &mut |_| {});
        let mut seen = None;
        frame(both[1], &both, &mut |ctx| {
            let escape = ctx.input(|input| input.key_pressed(Key::Escape));
            seen = Some((layer_open(ctx), escape));
        });
        assert_eq!(seen, Some((false, true)), "open, and Esc reached the app");
    }

    #[test]
    fn a_layer_holds_the_controls_it_was_opened_from() {
        let mut stack = Stack::default();
        open(&mut stack, "menu", Kind::Menu, page("more"), 0.0);
        let row = square(0.0, 80.0).expand(5.0);
        assert!(stack.open_from(LayerId::background(), row));
        assert!(!stack.open_from(area("other"), row));
        assert!(!stack.open_from(LayerId::background(), square(200.0, 80.0)));
    }
}
