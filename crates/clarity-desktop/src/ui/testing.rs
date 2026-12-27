//! Drives ui code in tests the way a person does: with keys and clicks, and by the names that a
//! screen reader would read out. Nothing here needs to know widget ids or where things are.
//!
//! ```ignore
//! let mut bench = Bench::new(false, |ui, saved| {
//!     if Button::primary("Save").show(ui, &Palette::clarity()).clicked() {
//!         *saved = true;
//!     }
//! });
//! bench.key(Key::Tab);
//! assert_eq!(bench.focused(), "Save");
//! bench.key(Key::Enter);
//! assert!(bench.state);
//! ```

use std::collections::{HashMap, HashSet};
use std::time::Duration;

use egui::{
    Color32, Context, Event, Key, Modifiers, MouseWheelUnit, OutputCommand, PointerButton, Pos2,
    RawInput, Rect, Rgba, Shape, StrokeKind, TextureId, TouchPhase, Ui, Vec2, ViewportCommand,
    ViewportEvent,
    accesskit::{Action, ActionRequest, Live, Node, NodeId, Role, Toggled, TreeId, TreeUpdate},
    epaint::{ClippedShape, RectShape},
    pos2, vec2,
};

use crate::theme::Palette;

/// One thing on screen, as assistive technology sees it.
#[derive(Clone, Debug)]
pub(crate) struct Seen {
    pub id: NodeId,
    pub role: Role,
    pub name: String,
    /// What a field or a select holds, or the amount of a slider in words.
    pub value: Option<String>,
    pub description: Option<String>,
    pub rect: Rect,
    /// What is left of `rect` where a list or a pane cuts it.
    pub visible: Rect,
    pub enabled: bool,
    pub focused: bool,
    /// Whether it can be used at all, unlike text.
    pub control: bool,
    /// Checked, pressed or selected, for controls that can be.
    pub on: Option<bool>,
    /// For the triggers of menus and the like.
    pub expanded: Option<bool>,
    /// What it calls itself, if not by its role.
    pub role_text: Option<String>,
    pub busy: bool,
    /// The row that a field points out while it keeps the focus.
    active: Option<NodeId>,
}

impl Seen {
    fn of(id: NodeId, node: &Node, focused: bool, visible: Option<Rect>) -> Self {
        let owned = |text: Option<&str>| text.map(str::to_owned);
        // The words of a plain label are its value.
        let label = owned(node.label());
        let (name, value) = match (label, owned(node.value())) {
            (None, Some(words)) if node.role() == Role::Label => (words, None),
            (label, value) => (label.unwrap_or_default(), value),
        };
        let rect = node.bounds().unwrap_or_default();
        let point = |x: f64, y: f64| pos2(x as f32, y as f32);
        let rect = Rect::from_min_max(point(rect.x0, rect.y0), point(rect.x1, rect.y1));
        Self {
            id,
            role: node.role(),
            name,
            value,
            description: owned(node.description()),
            rect,
            visible: visible.map_or(rect, |visible| visible.intersect(rect)),
            enabled: !node.is_disabled(),
            focused,
            control: node.supports_action(Action::Click) || node.supports_action(Action::Focus),
            on: match node.role() {
                // Windows exposes list selection only on options that declare this property.
                Role::ListBoxOption => node.is_selected(),
                _ => node
                    .toggled()
                    .map(|toggled| toggled == Toggled::True)
                    .or(node.is_selected()),
            },
            expanded: node.is_expanded(),
            role_text: owned(node.role_description()),
            busy: node.is_busy(),
            active: node.active_descendant(),
        }
    }
}

#[derive(Debug)]
struct Dropped(&'static str);

impl egui::DroppedFile for Dropped {
    fn path(&self) -> &std::path::Path {
        self.0.as_ref()
    }

    fn bytes(&self) -> Result<Vec<u8>, String> {
        Err("This is only a name.".into())
    }
}

type Show<S> = Box<dyn FnMut(&mut Ui, &mut S)>;

/// A window with one piece of ui in it, and the state that the ui works on.
pub(crate) struct Bench<S> {
    pub ctx: Context,
    pub state: S,
    show: Show<S>,
    pub size: Vec2,
    /// Pixels per point, as the display asks for them.
    pub scale: f32,
    /// Whether this window has the keyboard, and not another one.
    pub in_front: bool,
    /// Nothing of this window can be seen, as in the tray.
    pub hidden: bool,
    /// Something hangs over the window.
    pub dragged: usize,
    /// These files fall on it in the next frame.
    pub dropped: Vec<&'static str>,
    closing: bool,
    time: f64,
    seen: Vec<Seen>,
    live: HashSet<NodeId>,
    painted: Vec<ClippedShape>,
    commands: Vec<OutputCommand>,
    asked: Vec<ViewportCommand>,
    cursor: egui::CursorIcon,
    /// Whether the last frame asked for another one right away.
    pub moving: bool,
}

impl<S> Bench<S> {
    /// 1000 by 700, in the style of the app but without motion. Draws the first frame.
    pub fn new(state: S, show: impl FnMut(&mut Ui, &mut S) + 'static) -> Self {
        Self::sized(vec2(1000.0, 700.0), state, show)
    }

    pub fn sized(size: Vec2, state: S, show: impl FnMut(&mut Ui, &mut S) + 'static) -> Self {
        let ctx = Context::default();
        super::install(&ctx);
        crate::theme::install_fonts(&ctx);
        crate::configure_style(&ctx, &Palette::clarity());
        ctx.all_styles_mut(|style| style.animation_time = 0.0);
        egui_extras::install_image_loaders(&ctx);
        ctx.enable_accesskit();
        let mut bench = Self {
            ctx,
            state,
            show: Box::new(show),
            size,
            scale: 1.0,
            in_front: true,
            hidden: false,
            dragged: 0,
            dropped: vec![],
            closing: false,
            time: 0.0,
            seen: vec![],
            live: HashSet::new(),
            painted: vec![],
            commands: vec![],
            asked: vec![],
            cursor: egui::CursorIcon::Default,
            moving: false,
        };
        bench.step(vec![]);
        bench
    }

    /// Draw just the app, before the test driver walks the widget and accessibility trees.
    pub fn draw(&mut self, events: Vec<Event>) -> egui::FullOutput {
        self.time += 1.0 / 60.0;
        let mut input = RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, self.size)),
            time: Some(self.time),
            focused: self.in_front,
            events,
            hovered_files: vec![Default::default(); self.dragged],
            ..Default::default()
        };
        for name in self.dropped.drain(..) {
            input.dropped_files.push(std::sync::Arc::new(Dropped(name)));
        }
        if let Some(window) = input.viewports.get_mut(&input.viewport_id) {
            window.native_pixels_per_point = Some(self.scale);
            window.occluded = Some(self.hidden);
            let close = std::mem::take(&mut self.closing).then_some(ViewportEvent::Close);
            window.events.extend(close);
        }
        self.ctx
            .run_ui(input, |ui| (self.show)(ui, &mut self.state))
    }

    /// Draws exactly one frame, in which these things happen.
    pub fn step(&mut self, events: Vec<Event>) {
        let mut output = self.draw(events);
        // Nothing here draws them, and egui insists that someone does.
        output.textures_delta.clear();
        // A test can turn accesskit off to see what everybody else gets.
        let tree = output.platform_output.accesskit_update.take();
        if let Some(tree) = &tree {
            assert_sound(tree);
        }
        let visible: HashMap<_, _> = self.ctx.viewport(|viewport| {
            let widgets = viewport.prev_pass.widgets.layers();
            widgets
                .flat_map(|(_, widgets)| widgets)
                .map(|widget| (widget.id.accesskit_id(), widget.interact_rect))
                .collect()
        });
        let order = tree.as_ref().map(in_reading_order).unwrap_or_default();
        self.live = live(&order);
        let focus = tree.as_ref().map(|tree| tree.focus);
        self.seen = order
            .into_iter()
            .map(|(id, node)| Seen::of(id, node, focus == Some(id), visible.get(&id).copied()))
            .collect();
        self.moving = output
            .viewport_output
            .values()
            .any(|window| window.repaint_delay.is_zero());
        for window in output.viewport_output.into_values() {
            self.asked.extend(window.commands);
        }
        self.painted = output.shapes;
        self.cursor = output.platform_output.cursor_icon;
        self.commands.extend(output.platform_output.commands);
    }

    /// Asks the window to close, as Alt+F4 does. Returns whether it would.
    pub fn close(&mut self) -> bool {
        self.closing = true;
        self.asked.clear();
        self.step(vec![]);
        !self.asked.contains(&ViewportCommand::CancelClose)
    }

    /// Lets time pass.
    pub fn wait(&mut self, seconds: f64) {
        self.time += seconds;
        self.step(vec![]);
    }

    /// Presses and releases a key.
    pub fn key(&mut self, key: Key) {
        self.keys(Modifiers::NONE, key);
    }

    pub fn keys(&mut self, modifiers: Modifiers, key: Key) {
        self.step(vec![
            Event::ModifiersChanged(modifiers),
            press(modifiers, key, true),
            press(modifiers, key, false),
        ]);
        if modifiers != Modifiers::NONE {
            self.step(vec![Event::ModifiersChanged(Modifiers::NONE)]);
        }
    }

    /// Presses a key without letting go. Again and again is what a held key sends.
    pub fn hold(&mut self, key: Key) {
        self.step(vec![press(Modifiers::NONE, key, true)]);
    }

    pub fn write(&mut self, text: &str) {
        self.step(vec![Event::Text(text.to_owned())]);
    }

    pub fn point_at(&mut self, at: Pos2) {
        self.step(vec![Event::PointerMoved(at)]);
    }

    pub fn click_at(&mut self, at: Pos2) {
        self.press_at(at, PointerButton::Primary);
    }

    pub fn press_at(&mut self, at: Pos2, button: PointerButton) {
        let button = |pressed| Event::PointerButton {
            pos: at,
            button,
            pressed,
            modifiers: Modifiers::NONE,
        };
        self.point_at(at);
        self.step(vec![button(true)]);
        self.step(vec![button(false)]);
    }

    /// Presses and lets go before the next frame, as a tap on a touchpad does.
    pub fn tap(&mut self, name: &str) {
        let pos = self.get(name).rect.center();
        let button = |pressed| Event::PointerButton {
            pos,
            button: PointerButton::Primary,
            pressed,
            modifiers: Modifiers::NONE,
        };
        self.step(vec![Event::PointerMoved(pos), button(true), button(false)]);
    }

    /// Turns the wheel here until what is `down` further below has come up.
    pub fn scroll(&mut self, at: Pos2, down: f32) {
        self.point_at(at);
        self.step(vec![Event::MouseWheel {
            unit: MouseWheelUnit::Point,
            delta: vec2(0.0, -down),
            phase: TouchPhase::Move,
            modifiers: Modifiers::NONE,
        }]);
        // egui moves there over a few frames.
        for _ in 0..30 {
            self.step(vec![]);
        }
    }

    /// Clicks the middle of the thing with this name, whatever lies above it there.
    pub fn click(&mut self, name: &str) {
        self.click_at(self.get(name).rect.center());
    }

    /// Moves the focus the way assistive technology does: right there, past everything between.
    pub fn focus(&mut self, name: &str) {
        self.step(vec![Event::AccessKitActionRequest(ActionRequest {
            action: Action::Focus,
            target_tree: TreeId::ROOT,
            target_node: self.get(name).id,
            data: None,
        })]);
    }

    /// Presses something the way assistive technology does, wherever the focus is.
    pub fn invoke(&mut self, name: &str) {
        self.step(vec![Event::AccessKitActionRequest(ActionRequest {
            action: Action::Click,
            target_tree: TreeId::ROOT,
            target_node: self.get(name).id,
            data: None,
        })]);
    }

    /// Everything on screen that has a name, in the order a screen reader comes to it.
    pub fn seen(&self) -> impl Iterator<Item = &Seen> {
        self.seen.iter().filter(|seen| !seen.name.is_empty())
    }

    pub fn has(&self, name: &str) -> bool {
        self.seen().any(|seen| seen.name == name)
    }

    /// The one thing with this name. A control wins over text that says the same.
    #[track_caller]
    pub fn get(&self, name: &str) -> &Seen {
        let mut found: Vec<_> = self.seen().filter(|seen| seen.name == name).collect();
        if found.len() > 1 && found.iter().any(|seen| seen.control) {
            found.retain(|seen| seen.control);
        }
        match found[..] {
            [one] => one,
            [] => panic!("no {name:?} among {:?}", self.names()),
            _ => panic!("{} times {name:?}", found.len()),
        }
    }

    /// The one thing with this role and name, such as a dialog that has its title inside.
    #[track_caller]
    pub fn get_as(&self, role: Role, name: &str) -> &Seen {
        self.seen()
            .find(|seen| seen.role == role && seen.name == name)
            .unwrap_or_else(|| panic!("no {role:?} {name:?} among {:?}", self.names()))
    }

    pub fn names(&self) -> Vec<&str> {
        self.seen().map(|seen| seen.name.as_str()).collect()
    }

    /// What a screen reader says when it appears or changes, wherever the focus is.
    pub fn spoken(&self) -> Vec<&str> {
        let spoken = self.seen().filter(|seen| self.live.contains(&seen.id));
        spoken.map(|seen| seen.name.as_str()).collect()
    }

    /// The name of what has keyboard focus, or nothing.
    pub fn focused(&self) -> &str {
        self.seen()
            .find(|seen| seen.focused)
            .map_or("", |seen| &seen.name)
    }

    /// The name of the row that a screen reader reads out while the focus stays in the field above
    /// it, or nothing.
    pub fn active(&self) -> &str {
        let field = self.seen().find(|seen| seen.focused);
        let row = field.and_then(|field| field.active);
        let row = row.and_then(|row| self.seen().find(|seen| seen.id == row));
        row.map_or("", |seen| &seen.name)
    }

    /// Every piece of text that is painted, where it is, and where it may be painted.
    pub fn texts(&self) -> Vec<(String, Rect, Rect)> {
        let mut texts = vec![];
        for painted in &self.painted {
            walk(&painted.shape, &mut |shape| {
                if let Shape::Text(text) = shape {
                    let rect = text.visual_bounding_rect();
                    texts.push((text.galley.text().to_owned(), rect, painted.clip_rect));
                }
            });
        }
        texts
    }

    /// Every piece of text that ends in "…" because the rest did not fit.
    pub fn shortened(&self) -> Vec<String> {
        let mut shortened = vec![];
        for painted in &self.painted {
            walk(&painted.shape, &mut |shape| match shape {
                Shape::Text(text) if text.galley.elided => {
                    shortened.push(text.galley.text().to_owned());
                }
                _ => {}
            });
        }
        shortened
    }

    /// Where this text is painted.
    #[track_caller]
    pub fn text(&self, text: &str) -> Rect {
        let texts = self.texts();
        let place = texts.iter().find(|(painted, ..)| painted == text);
        place
            .unwrap_or_else(|| panic!("no {text:?} among {texts:?}"))
            .1
    }

    /// Every box that is painted, those at the back first.
    pub fn boxes(&self) -> Vec<RectShape> {
        let mut boxes = vec![];
        for painted in &self.painted {
            walk(&painted.shape, &mut |shape| {
                if let Shape::Rect(shape) = shape {
                    boxes.push(shape.clone());
                }
            });
        }
        boxes
    }

    /// Every straight line that can be seen, such as the one under a link.
    pub fn lines(&self) -> Vec<(Pos2, Pos2)> {
        let mut lines = vec![];
        for painted in &self.painted {
            walk(&painted.shape, &mut |shape| match shape {
                Shape::LineSegment { points, stroke } if stroke.color != Color32::TRANSPARENT => {
                    lines.push((points[0], points[1]));
                }
                _ => {}
            });
        }
        lines
    }

    /// How many widgets there were, in view or not.
    pub fn widgets(&self) -> usize {
        self.ctx.viewport(|viewport| {
            let layers = viewport.prev_pass.widgets.layers();
            layers.map(|(_, widgets)| widgets.len()).sum()
        })
    }

    /// Where every gradient is painted, such as the end of a list that goes on.
    pub fn gradients(&self) -> Vec<Rect> {
        let mut gradients = vec![];
        for painted in &self.painted {
            walk(&painted.shape, &mut |shape| match shape {
                Shape::Mesh(mesh) if mesh.texture_id == TextureId::default() => {
                    gradients.push(mesh.calc_bounds());
                }
                _ => {}
            });
        }
        gradients
    }

    /// The boxes of one color that something is put together from, such as a QR code.
    pub fn mosaic(&self) -> Vec<(Rect, Color32)> {
        let mut boxes = vec![];
        for painted in &self.painted {
            walk(&painted.shape, &mut |shape| match shape {
                Shape::Mesh(mesh) if mesh.texture_id == TextureId::default() => {
                    for corners in mesh.vertices.chunks(4) {
                        let color = corners[0].color;
                        if corners.iter().all(|corner| corner.color == color) {
                            let places: Vec<Pos2> = corners.iter().map(|c| c.pos).collect();
                            boxes.push((Rect::from_points(&places), color));
                        }
                    }
                }
                _ => {}
            });
        }
        boxes
    }

    /// What the pointer looks like.
    pub fn cursor(&self) -> egui::CursorIcon {
        self.cursor
    }

    /// Every box that is painted after the last picture, and so in front of it.
    pub fn boxes_over_picture(&self) -> Vec<RectShape> {
        let mut boxes = vec![];
        for painted in &self.painted {
            walk(&painted.shape, &mut |shape| match shape {
                Shape::Mesh(mesh) if mesh.texture_id != TextureId::default() => boxes.clear(),
                Shape::Rect(shape) => boxes.push(shape.clone()),
                _ => {}
            });
        }
        boxes
    }

    /// Every part of the window that something solid covers. The rest shows what lies behind it.
    pub fn solid(&self) -> Vec<Rect> {
        let mut solid = vec![];
        for painted in &self.painted {
            walk(&painted.shape, &mut |shape| match shape {
                Shape::Rect(shape) if shape.fill.is_opaque() => {
                    // The fill ends where a border inside of the box begins.
                    let border = match shape.stroke_kind {
                        StrokeKind::Inside => shape.stroke.width,
                        StrokeKind::Middle => shape.stroke.width / 2.0,
                        StrokeKind::Outside => 0.0,
                    };
                    solid.push(shape.rect.shrink(border).intersect(painted.clip_rect));
                }
                _ => {}
            });
        }
        solid
    }

    /// Where every picture is painted, uncut.
    pub fn pictures(&self) -> Vec<Rect> {
        let mut pictures = vec![];
        for painted in &self.painted {
            walk(&painted.shape, &mut |shape| match shape {
                // Icons have a texture too. A video is a mesh of its own.
                Shape::Mesh(mesh) if mesh.texture_id != TextureId::default() => {
                    pictures.push(mesh.calc_bounds());
                }
                _ => {}
            });
        }
        pictures
    }

    /// Where the focus ring is, as far as it can be seen.
    pub fn ring(&self) -> Option<Rect> {
        self.rings().pop()
    }

    /// The same for a link, which has one for each of its lines.
    pub fn rings(&self) -> Vec<Rect> {
        let stroke = egui::Stroke::new(2.0, Palette::clarity().accent);
        let mut rings = vec![];
        for painted in &self.painted {
            walk(&painted.shape, &mut |shape| match shape {
                // The edge of something selected is inside it.
                Shape::Rect(shape)
                    if shape.stroke == stroke && shape.stroke_kind == StrokeKind::Outside =>
                {
                    rings.push(shape.rect.intersect(painted.clip_rect));
                }
                _ => {}
            });
        }
        rings
    }

    /// Draws over text with the mouse, and copies what that selects.
    pub fn copy(&mut self, from: Pos2, to: Pos2) -> &str {
        let button = |pos, pressed| Event::PointerButton {
            pos,
            button: PointerButton::Primary,
            pressed,
            modifiers: Modifiers::NONE,
        };
        self.point_at(from);
        self.step(vec![button(from, true)]);
        self.point_at(from.lerp(to, 0.5));
        self.point_at(to);
        self.step(vec![button(to, false)]);
        self.step(vec![Event::Copy]);
        self.copied().unwrap_or_default()
    }

    /// The last text that went to the clipboard.
    pub fn copied(&self) -> Option<&str> {
        self.commands
            .iter()
            .rev()
            .find_map(|command| match command {
                OutputCommand::CopyText(text) => Some(text.as_str()),
                _ => None,
            })
    }

    /// The pages that were opened in the system's browser, the last one at the end.
    pub fn opened(&self) -> Vec<&str> {
        let opened = self.commands.iter().filter_map(|command| match command {
            OutputCommand::OpenUrl(page) => Some(page.url.as_str()),
            _ => None,
        });
        opened.collect()
    }

    /// What was asked of the window since the last look, such as to fill the display.
    pub fn asked(&mut self) -> Vec<ViewportCommand> {
        std::mem::take(&mut self.asked)
    }

    /// Fails when something can be used that a screen reader has no words for.
    #[track_caller]
    pub fn assert_all_named(&self) {
        // A scroll bar says what it is. What is as wide as the window is there for the mouse
        // alone: the strip to drag it by, and what is behind a dialog.
        let needs_words = |seen: &&Seen| {
            seen.control && seen.role != Role::ScrollBar && seen.rect.width() < self.size.x
        };
        let mut controls = self.seen.iter().filter(needs_words);
        assert_eq!(
            controls
                .find(|seen| seen.name.is_empty())
                .map(|seen| seen.rect),
            None
        );
    }

    /// Fails when two widgets share an id, which egui paints over them in debug builds.
    #[track_caller]
    pub fn assert_no_id_clash(&self) {
        let clash = self
            .texts()
            .into_iter()
            .map(|(text, ..)| text)
            .find(|text| text.contains(" use of ") && text.contains("ID"));
        assert_eq!(clash, None);
    }
}

/// Without what is hidden from a screen reader.
fn in_reading_order(tree: &TreeUpdate) -> Vec<(NodeId, &Node)> {
    let nodes: HashMap<_, _> = tree.nodes.iter().map(|(id, node)| (*id, node)).collect();
    let root = tree.tree.as_ref().expect("egui names the root every time");
    let mut left = vec![root.root];
    let mut order = vec![];
    while let Some(id) = left.pop() {
        let Some(node) = nodes.get(&id).filter(|node| !node.is_hidden()) else {
            continue;
        };
        order.push((id, *node));
        left.extend(node.children().iter().rev());
    }
    order
}

/// The parts of something live are live as well.
fn live(order: &[(NodeId, &Node)]) -> HashSet<NodeId> {
    let mut live = HashSet::new();
    for (id, node) in order {
        match node.live() {
            Some(Live::Off) => {
                live.remove(id);
            }
            Some(_) => {
                live.insert(*id);
            }
            None => {}
        }
        if live.contains(id) {
            live.extend(node.children());
        }
    }
    live
}

/// What accesskit insists on. It ends the program otherwise, but only for people who use assistive
/// technology, so nobody else would notice.
fn assert_sound(tree: &TreeUpdate) {
    let there: HashSet<_> = tree.nodes.iter().map(|(id, _)| *id).collect();
    assert!(
        there.contains(&tree.focus),
        "focus is on nothing that is on screen"
    );
    let mut placed = HashSet::new();
    for child in tree.nodes.iter().flat_map(|(_, node)| node.children()) {
        assert!(
            there.contains(child),
            "a part of something is not on screen"
        );
        assert!(placed.insert(*child), "one thing is in two places");
    }
    assert_eq!(
        placed.len() + 1,
        there.len(),
        "something belongs to nothing"
    );
}

/// How well opaque colors can be told apart, from 1 to 21. Text needs 4.5 to be readable.
pub(crate) fn contrast(one: Color32, other: Color32) -> f32 {
    let [one, other] = [one, other].map(|color| {
        let [red, green, blue, _] = Rgba::from(color).to_array();
        0.2126 * red + 0.7152 * green + 0.0722 * blue + 0.05
    });
    one.max(other) / one.min(other)
}

/// When whatever `run` calls asks to be drawn again at the latest, counted from now.
pub(crate) fn wakes(ctx: &Context, run: impl FnOnce()) -> Option<Duration> {
    let (tell, asked) = std::sync::mpsc::channel();
    ctx.set_request_repaint_callback(move |info| {
        let _ = tell.send(info.delay);
    });
    run();
    asked.try_iter().min()
}

fn press(modifiers: Modifiers, key: Key, pressed: bool) -> Event {
    Event::Key {
        key,
        physical_key: None,
        pressed,
        repeat: false,
        modifiers,
    }
}

fn walk(shape: &Shape, see: &mut impl FnMut(&Shape)) {
    match shape {
        Shape::Vec(shapes) => shapes.iter().for_each(|shape| walk(shape, see)),
        shape => see(shape),
    }
}
