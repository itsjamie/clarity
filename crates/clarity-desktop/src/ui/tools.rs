//! Controls that show only while someone may want them: over a message, over a picture.

use egui::{
    Align, Color32, Context, CornerRadius, CursorIcon, Direction, Event, Frame, Id, Pos2, Rect,
    Response, Sense, Shape, Stroke, Ui, UiBuilder, pos2, vec2,
};

use super::{layer, paint, place};
use crate::theme::{CONTROL_RADIUS, Palette};

/// Floating tools, and what they belong to. They lie over the neighbor of their owner, which must
/// not show its own while the pointer or the focus is there.
#[derive(Clone)]
struct Floating {
    owner: Id,
    /// Empty while nobody sees them, because they are only there for Shift+Tab to find.
    rect: Rect,
    controls: Vec<Id>,
    pass: u64,
}

impl Floating {
    /// Windows share their data and the name of their lowest layer, but each counts its own passes.
    fn key(ui: &Ui) -> Id {
        ui.layer_id()
            .id
            .with((ui.ctx().viewport_id(), "floating tools"))
    }

    /// Whether it was drawn in the last pass or this one. A window that opens again counts from
    /// zero, so `now` can be the smaller number.
    fn is_current(&self, now: u64) -> bool {
        now.abs_diff(self.pass) <= 1
    }

    /// The last ones that `fits` says yes to.
    fn find(ui: &Ui, fits: impl Fn(&Self) -> bool) -> Option<Self> {
        let (now, key) = (ui.ctx().cumulative_pass_nr(), Self::key(ui));
        let all = ui.data(|data| data.get_temp::<Vec<Self>>(key))?;
        let found = |tools: &&Self| tools.is_current(now) && fits(tools);
        all.iter().rfind(found).cloned()
    }

    /// Whose tools are under the pointer.
    fn owner_at_pointer(ui: &Ui) -> Option<Id> {
        let at = ui.ctx().pointer_hover_pos()?;
        Self::find(ui, |tools| tools.rect.contains(at)).map(|tools| tools.owner)
    }

    fn note(self, ui: &Ui) {
        let key = Self::key(ui);
        ui.data_mut(|data| {
            let all = data.get_temp_mut_or_default::<Vec<Self>>(key);
            all.retain(|tools| tools.is_current(self.pass) && tools.owner != self.owner);
            all.push(self);
        });
    }
}

/// Whether controls that belong to `over` should show now: the pointer is on it, it has keyboard
/// focus, or one of them is in use. A control is in use while it has focus, its menu is open, or a
/// dialog that came from it is. While a menu of something else is open, the pointer only passes by.
///
/// Sense at least `Sense::focusable_noninteractive()` for `over`, or nobody gets to the controls
/// with the keyboard. Paint them over the content instead of making room, so that nothing moves.
/// [`hover_tools`] does all of this for a small toolbar.
pub fn shows_tools(ui: &Ui, over: &Response) -> bool {
    #[cfg(debug_assertions)]
    if let Some(posed) = super::gallery::posed(ui.ctx()) {
        return posed.focus || posed.look.hover > 0.0;
    }
    let hovered = match Floating::owner_at_pointer(ui) {
        Some(owner) => owner == over.id,
        None => over.contains_pointer(),
    };
    // What is out of view can lie under something else that has the focus. The tools do not go out
    // of view with it.
    let seen = over.rect.intersect(ui.clip_rect());
    // Focus that a click left on `over` itself shows nothing.
    let holds = |rect| !over.has_focus() && layer::holds_open(ui, rect);
    let own = Floating::find(ui, |tools| tools.owner == over.id);
    let in_use = |tools: &Floating| layer::in_use(ui, &tools.controls);
    let others = Floating::find(ui, |tools| tools.owner != over.id && in_use(tools));
    (hovered && !layer::opened_beside(ui, seen))
        || paint::keyboard_focus(ui, over)
        // Focus that is about to move on to the controls must find them. It comes from `over` or
        // from something in it.
        || over.lost_focus()
        || own.is_some_and(|tools| in_use(&tools) || paint::tabbing(ui))
        || (others.is_none() && (holds(seen) || layer::returns_to(ui, seen)))
}

/// Whether the keyboard is at the control `id`, at something in it or at its floating tools, or
/// comes back there once what was opened from it closes.
pub(crate) fn keyboard_in(ui: &Ui, id: Id) -> bool {
    if ui.memory(|memory| memory.has_focus(id)) {
        return true;
    }
    let own = Floating::find(ui, |tools| tools.owner == id);
    let place = ui.ctx().read_response(id).map(|own| own.rect);
    let places = [place, own.map(|tools| tools.rect)];
    places
        .into_iter()
        .flatten()
        .any(|rect| layer::focus_in(ui, rect) || layer::returns_to(ui, rect))
}

/// A small toolbar of icon buttons of 28, at the top right corner of `over` while [`shows_tools`]
/// says so. Call it right after the content of `over` and its [`super::focus_ring`], whether it
/// shows or not, so that Tab reaches the controls next. Takes no space.
///
/// What one can click in `over` starts `free` below its top. The toolbar ends there and stands over
/// the neighbor instead, because it comes up under the pointer of somebody who is about to click.
pub fn hover_tools<R>(
    ui: &mut Ui,
    pal: &Palette,
    over: &Response,
    free: f32,
    add: impl FnOnce(&mut Ui) -> R,
) -> Option<R> {
    const HEIGHT: f32 = 32.0;
    let shown = shows_tools(ui, over);
    let (row, view) = (over.rect, ui.clip_rect());
    let top = if view.intersect(row).is_positive() {
        // Inside the edges of a list that is scrolled so far that the corner or most of the row is
        // hidden.
        let view = view.y_range().shrink(4.0);
        let top = row.top() + free - HEIGHT;
        top.min(view.max - HEIGHT).max(view.min)
    } else if row.top() < view.top() {
        // Out of view with all of it, although the keyboard may still be at the controls.
        row.bottom() - HEIGHT
    } else {
        row.top()
    };
    let bounds = Rect::from_min_size(
        pos2(over.rect.left(), top),
        vec2(over.rect.width() - 12.0, HEIGHT),
    );
    // Not those of a row that Tab passes by.
    let hidden =
        !shown && paint::tabbing_back(ui) && over.sense.is_focusable() && !place::is_passed(ui);
    let there = shown || hidden;
    let before = there.then(|| layer::drawn(ui).len());
    // Always made, so that the ids of what follows do not depend on the pointer.
    let (inner, used) = place::row(ui, bounds, Align::Max, |ui| {
        if hidden {
            ui.set_opacity(0.0);
        }
        there.then(|| {
            Frame::NONE
                .fill(pal.raised)
                .stroke(Stroke::new(1.0, pal.border_strong))
                .corner_radius(CornerRadius::same(CONTROL_RADIUS + 2))
                .inner_margin(1)
                .show(ui, |ui| {
                    ui.spacing_mut().item_spacing.x = 0.0;
                    add(ui)
                })
                .inner
        })
    });
    if let Some(before) = before {
        let tools = Floating {
            owner: over.id,
            rect: if shown { used } else { Rect::NOTHING },
            controls: layer::drawn(ui).split_off(before),
            pass: ui.ctx().cumulative_pass_nr(),
        };
        tools.note(ui);
    }
    inner
}

/// Whether the controls over a moving picture show, see [`PictureBar`].
///
/// | State | Meaning |
/// | --- | --- |
/// | `Awake` | Somebody did something a moment ago. They show until then at least. |
/// | `Asleep` | Nobody did for a while, so there is only the picture. |
///
/// It goes on without an end. Every [`Sign`] is read once per pass.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Attention {
    Awake { until: f64 },
    Asleep,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Sign {
    /// A movement, a key, or a control in use.
    Active,
    Still,
    /// The pointer and the keyboard are somewhere else.
    Away,
}

impl Attention {
    /// Long enough to read the controls and reach for one.
    const LINGER: f64 = 2.5;

    fn next(self, sign: Sign, now: f64) -> Self {
        match (self, sign) {
            (_, Sign::Active) => Self::Awake {
                until: now + Self::LINGER,
            },
            (Self::Awake { until }, Sign::Still) if now < until => self,
            (_, Sign::Still | Sign::Away) => Self::Asleep,
        }
    }
}

/// What [`PictureBar`] remembers of a picture from one pass to the next.
#[derive(Clone, Copy)]
struct Watched {
    attention: Attention,
    /// How much of the controls shows on the way there, from 0 to 1.
    shown: f32,
    /// Windows also reports a pointer that stays where it is, so movement is a new place.
    pointer: Option<Pos2>,
    pass: u64,
}

impl Watched {
    fn key(over: Id, reach: Reach) -> Id {
        over.with(("attention", reach))
    }

    /// Of the last pass or this one.
    fn now(ctx: &Context, key: Id) -> Option<Self> {
        let pass = ctx.cumulative_pass_nr();
        ctx.data(|data| data.get_temp::<Self>(key))
            .filter(|before| pass.abs_diff(before.pass) <= 1)
    }
}

/// What brings back the controls of a [`PictureBar`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Reach {
    /// The pointer on the picture, or the keyboard in it. There is more to see around it.
    Picture,
    /// Any key and any movement, because the picture has the window to itself. The pointer goes
    /// away with the controls.
    Window,
}

/// Controls along the bottom edge of a moving picture. They fade after a moment without movement, so
/// that they never cover the picture for long. Tab and screen readers find them at any time, and
/// what has focus still works. Takes no space. Show it right after the picture, for as long as there
/// is one. Its buttons are of [`super::Kind::Over`].
#[must_use = "call show"]
pub struct PictureBar<'a> {
    over: &'a Response,
    reach: Reach,
    stays: bool,
    round: u8,
}

impl<'a> PictureBar<'a> {
    pub const HEIGHT: f32 = 52.0;

    pub fn new(over: &'a Response, reach: Reach) -> Self {
        Self {
            over,
            reach,
            stays: false,
            round: 0,
        }
    }

    /// There is no picture now that the controls could cover, so they do not go away.
    pub fn stays(mut self, stays: bool) -> Self {
        self.stays = stays;
        self
    }

    /// The corners of the picture, which the shade must not stick out of.
    pub fn round(mut self, radius: u8) -> Self {
        self.round = radius;
        self
    }

    /// How much of the controls showed the last time, from 0 to 1, for whatever comes and goes with
    /// them. They start with a picture that has the window to itself, to show the way out.
    pub fn shown(ctx: &Context, over: Id, reach: Reach) -> f32 {
        let start = f32::from(reach == Reach::Window);
        Watched::now(ctx, Watched::key(over, reach)).map_or(start, |watched| watched.shown)
    }

    /// Draws `leading` on the left and `trailing` on the right.
    pub fn show<L, T>(
        self,
        ui: &mut Ui,
        leading: impl FnOnce(&mut Ui) -> L,
        trailing: impl FnOnce(&mut Ui) -> T,
    ) -> (L, T) {
        /// How far the shade goes on above the controls, which need all of it: the picture can be
        /// white.
        const FADE: f32 = 44.0;
        let Self {
            over,
            reach,
            stays,
            round,
        } = self;
        let rect = over.rect;
        let bar = rect.with_min_y((rect.bottom() - Self::HEIGHT).max(rect.top()));
        let key = Watched::key(over.id, reach);
        let (now, pass) = (ui.input(|input| input.time), ui.ctx().cumulative_pass_nr());
        let pointer = ui.ctx().pointer_hover_pos();
        // A picture that comes back starts over.
        let before = Watched::now(ui.ctx(), key);
        let start = match reach {
            Reach::Picture => Attention::Asleep,
            Reach::Window => Attention::Asleep.next(Sign::Active, now),
        };
        let last = before.map_or(start, |before| before.attention);
        let moved = before.and_then(|before| before.pointer) != pointer;
        let sign = match stays {
            true => Sign::Active,
            false => sign(ui, over, bar, (reach, moved)),
        };
        let attention = last.next(sign, now);
        let asleep = match attention {
            Attention::Awake { until } => {
                if !stays {
                    let left = std::time::Duration::from_secs_f64((until - now).max(0.0));
                    ui.ctx().request_repaint_after(left);
                }
                false
            }
            Attention::Asleep => true,
        };
        if asleep && last != Attention::Asleep {
            layer::settle(ui.ctx());
        }
        let shown = paint::ease(ui, key.with("fade"), !asleep);
        let watched = Watched {
            attention,
            shown,
            pointer,
            pass,
        };
        ui.data_mut(|data| data.insert_temp(key, watched));
        if before.is_some_and(|before| before.shown != shown) {
            // For what goes by `Self::shown`.
            ui.ctx().request_repaint();
        }
        if shown > 0.0 && !stays {
            let black = |alpha: f32| Color32::from_black_alpha((alpha * shown) as u8);
            let fade = rect
                .with_max_y(bar.top())
                .with_min_y((bar.top() - FADE).max(rect.top()));
            let shade = |part, from, to| {
                let colors = [black(from), black(to)];
                Shape::gradient_rect(part, Direction::BottomUp, colors)
            };
            // A gradient has no round corners.
            let (shaded, high) = match round {
                0 => (shade(bar, 210.0, 160.0), 160.0),
                _ => {
                    let corners = CornerRadius {
                        nw: 0,
                        ne: 0,
                        sw: round,
                        se: round,
                    };
                    (Shape::rect_filled(bar, corners, black(185.0)), 185.0)
                }
            };
            ui.painter().extend([shaded, shade(fade, high, 0.0)]);
        }
        let builder = UiBuilder::new().id(key.with("bar")).max_rect(bar);
        let mut child = ui.new_child(builder);
        child.multiply_opacity(shown);
        let drawn = place::ends(&mut child, bar.shrink2(vec2(12.0, 8.0)), leading, trailing);
        if asleep {
            // A click can wake them, and nothing else, because nobody sees what it would hit.
            ui.interact(bar, key.with("cover"), Sense::CLICK);
            if reach == Reach::Window && ui.rect_contains_pointer(rect) {
                ui.ctx().set_cursor_icon(CursorIcon::None);
            }
        }
        drawn
    }
}

/// A short bar in the middle of `bounds` by which people move a card over a picture. It follows the
/// drag of the response. Only for the mouse, like the edge of a window: Tab and screen readers pass
/// it by.
pub fn grip(ui: &Ui, pal: &Palette, bounds: Rect) -> Response {
    let grip = ui.interact(bounds, ui.id().with("grip"), Sense::DRAG);
    let (color, hand) = match (grip.dragged(), grip.hovered()) {
        (true, _) => (pal.text_muted, CursorIcon::Grabbing),
        (false, true) => (pal.text_muted, CursorIcon::Grab),
        (false, false) => (pal.border_strong, CursorIcon::Grab),
    };
    let bar = Rect::from_center_size(bounds.center(), vec2(32.0, 4.0));
    ui.painter().rect_filled(bar, 2, color);
    grip.on_hover_and_drag_cursor(hand)
}

fn sign(ui: &Ui, over: &Response, bar: Rect, (reach, moved): (Reach, bool)) -> Sign {
    let (touched, typed) = ui.input(|input| {
        let mut events = input.events.iter();
        let touched = |event: &Event| {
            matches!(
                event,
                Event::PointerButton { .. } | Event::MouseWheel { .. } | Event::Touch { .. }
            )
        };
        let typed = |event: &Event| {
            matches!(
                event,
                Event::Key { pressed: true, .. } | Event::AccessKitActionRequest(_)
            )
        };
        (events.clone().any(touched), events.any(typed))
    });
    // Somebody who writes looks at the text.
    let typed = typed && !ui.ctx().text_edit_focused();
    let moved = moved || touched;
    let used = layer::opened_from(ui, bar) || ui.ctx().dragged_id().is_some();
    let active = match reach {
        Reach::Window => used || moved || typed,
        Reach::Picture => {
            let focused = paint::keyboard_focus(ui, over)
                || (paint::via(ui.ctx()) != layer::Via::Pointer && layer::focus_in(ui, bar));
            let here = over.contains_pointer();
            if !here && !focused && !used {
                return Sign::Away;
            }
            used || focused || (here && (moved || ui.rect_contains_pointer(bar)))
        }
    };
    match active {
        true => Sign::Active,
        false => Sign::Still,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        icons::Icon,
        ui::{
            Button, Choice, Confirm, IconButton, list_row, menu, menu_item, one_stop, popover,
            testing::Bench,
        },
    };
    use egui::{
        Event, Key, Modifiers, MouseWheelUnit, Pos2, ScrollArea, Sense, TextEdit, TouchPhase,
        UiBuilder, Vec2, ViewportId, WidgetInfo, WidgetType,
    };

    #[test]
    fn tab_goes_from_a_control_in_a_row_to_the_toolbar_of_the_row_and_on() {
        let mut bench = Bench::new((), |ui, ()| {
            let pal = Palette::clarity();
            for i in 0..2 {
                let row = UiBuilder::new().id_salt(i).sense(Sense::click());
                let row = ui.scope_builder(row, |ui| ui.button(format!("Profile {i}")));
                hover_tools(ui, &pal, &row.response, 20.0, |ui| {
                    let more = format!("More for {i}");
                    IconButton::new(Icon::More, &more).size(28.0).show(ui, &pal);
                });
            }
        });
        bench.focus("Profile 0");
        let mut there = |key: Modifiers| {
            bench.keys(key, Key::Tab);
            bench.step(vec![]);
            bench.focused().to_owned()
        };
        assert_eq!(there(Modifiers::NONE), "More for 0");
        // The next row has no name of its own here.
        assert_eq!(there(Modifiers::NONE), "");
        assert_eq!(there(Modifiers::NONE), "Profile 1");
        assert_eq!(there(Modifiers::NONE), "More for 1");
        assert_eq!(there(Modifiers::SHIFT), "Profile 1");
        assert_eq!(there(Modifiers::SHIFT), "");
        assert_eq!(there(Modifiers::SHIFT), "More for 0");
    }

    #[test]
    fn going_back_leads_to_the_row_itself_and_from_there_past_its_tools() {
        let mut bench = Bench::new((), |ui, ()| {
            let pal = Palette::clarity();
            Button::neutral("Before").show(ui, &pal);
            for i in 0..3 {
                let row = list_row(ui, i, i == 1, |ui| {
                    ui.label(format!("Row {i}"));
                    let who = format!("Profile {i}");
                    Button::neutral(&who).show(ui, &pal);
                });
                one_stop(ui, row.inside, |ui| {
                    hover_tools(ui, &pal, &row.response, 20.0, |ui| {
                        let more = format!("More for {i}");
                        IconButton::new(Icon::More, &more).size(28.0).show(ui, &pal);
                    });
                });
            }
            Button::neutral("After").show(ui, &pal);
        });
        bench.focus("After");
        let mut there = |key: Modifiers| {
            bench.keys(key, Key::Tab);
            bench.step(vec![]);
            bench.focused().to_owned()
        };
        // The row has no name of its own here.
        assert_eq!(there(Modifiers::SHIFT), "");
        assert_eq!(there(Modifiers::NONE), "Profile 1");
        assert_eq!(there(Modifiers::NONE), "More for 1");
        assert_eq!(there(Modifiers::SHIFT), "Profile 1");
        assert_eq!(there(Modifiers::SHIFT), "");
        assert_eq!(there(Modifiers::SHIFT), "Before");
        assert_eq!(there(Modifiers::NONE), "");
        for name in ["Profile 1", "More for 1", "After"] {
            assert_eq!(there(Modifiers::NONE), name);
        }
    }

    /// Five messages of 40 in a list of 100, with a field below it. The third goes on behind the
    /// field.
    fn list() -> Bench<String> {
        Bench::new(String::new(), |ui, text: &mut String| {
            let pal = Palette::clarity();
            ui.spacing_mut().item_spacing = Vec2::ZERO;
            ScrollArea::vertical().max_height(100.0).show(ui, |ui| {
                for i in 0..5 {
                    let sense = Sense::focusable_noninteractive();
                    let (_, row) = ui.allocate_exact_size(vec2(500.0, 40.0), sense);
                    hover_tools(ui, &pal, &row, 20.0, |ui| {
                        let more = format!("More for {i}");
                        let more = IconButton::new(Icon::More, &more).size(28.0);
                        let more = more.show(ui, &pal);
                        menu(ui, &pal, &more, |ui| {
                            menu_item(ui, &pal, None, "Copy text");
                        });
                    });
                }
            });
            let field = ui.add(TextEdit::multiline(text).desired_width(500.0));
            field.widget_info(|| WidgetInfo::labeled(WidgetType::TextEdit, true, "Message"));
        })
    }

    #[test]
    fn a_toolbar_stays_inside_its_list_and_so_does_its_menu() {
        let mut bench = list();
        bench.point_at(pos2(200.0, 95.0));
        let more = bench.get("More for 2").rect;
        assert!(more.top() > 60.0 && more.bottom() < 100.0, "{more}");
        bench.click("More for 2");
        bench.point_at(bench.get("Message").rect.center());
        bench.step(vec![]);
        assert!(bench.has("Copy text") && bench.has("More for 2"));
    }

    #[test]
    fn a_toolbar_goes_out_of_view_with_its_row_and_keeps_the_focus() {
        let mut bench = list();
        bench.point_at(pos2(200.0, 20.0));
        bench.focus("More for 0");
        bench.step(vec![Event::MouseWheel {
            unit: MouseWheelUnit::Point,
            delta: vec2(0.0, -80.0),
            phase: TouchPhase::Move,
            modifiers: Modifiers::NONE,
        }]);
        for _ in 0..30 {
            bench.step(vec![]);
        }
        let more = bench.get("More for 0");
        assert!(more.focused && more.rect.bottom() < 0.0, "{}", more.rect);
    }

    #[test]
    fn a_question_from_the_menu_of_a_toolbar_gives_the_focus_back_to_it() {
        let mut bench = Bench::new(false, |ui, asking| {
            let pal = Palette::clarity();
            let row = UiBuilder::new().sense(Sense::click());
            let row = ui.scope_builder(row, |ui| ui.button("Profile"));
            hover_tools(ui, &pal, &row.response, 20.0, |ui| {
                let more = IconButton::new(Icon::More, "More").size(28.0);
                let more = more.show(ui, &pal);
                menu(ui, &pal, &more, |ui| {
                    *asking |= menu_item(ui, &pal, None, "Delete").clicked();
                });
            });
            let question = Confirm::new("delete", "Delete it?", "It goes away.", "Yes");
            let question = question.danger();
            if *asking && question.show(ui.ctx(), &pal) == Some(Choice::Cancel) {
                *asking = false;
            }
        });
        let settle = |bench: &mut Bench<bool>| {
            for _ in 0..3 {
                bench.step(vec![]);
            }
        };
        bench.focus("Profile");
        for (key, there) in [
            (Key::Tab, "More"),
            (Key::Enter, "Delete"),
            (Key::Enter, "Cancel"),
            (Key::Escape, "More"),
        ] {
            bench.key(key);
            settle(&mut bench);
            assert_eq!(bench.focused(), there, "after {key:?}");
        }
        // Until then it shows what the question is about, also after a click.
        for name in ["More", "Delete"] {
            bench.click(name);
            settle(&mut bench);
        }
        assert!(bench.state && bench.has("More"));
        bench.click("Cancel");
        settle(&mut bench);
        assert!(!bench.state && !bench.has("More"));
        assert_eq!(bench.focused(), "");
    }

    #[test]
    fn a_message_that_goes_on_behind_a_field_shows_nothing_while_somebody_types_there() {
        let mut bench = list();
        bench.focus("Message");
        bench.write("hello");
        bench.step(vec![]);
        assert_eq!(bench.state, "hello");
        assert!(!bench.names().iter().any(|name| name.starts_with("More")));
    }

    #[test]
    fn controls_over_a_picture_stay_for_a_moment_and_only_a_sign_brings_them_back() {
        let awake = Attention::Asleep.next(Sign::Active, 10.0);
        assert_eq!(awake, Attention::Awake { until: 12.5 });
        assert_eq!(awake.next(Sign::Still, 12.4), awake);
        assert_eq!(awake.next(Sign::Still, 12.5), Attention::Asleep);
        assert_eq!(
            awake.next(Sign::Active, 12.0),
            Attention::Awake { until: 14.5 }
        );
        assert_eq!(awake.next(Sign::Away, 10.0), Attention::Asleep);
        for sign in [Sign::Still, Sign::Away] {
            assert_eq!(Attention::Asleep.next(sign, 20.0), Attention::Asleep);
        }
    }

    /// A picture with a bar that counts how often "Mute" was used.
    fn picture(reach: Reach) -> Bench<u32> {
        Bench::new(0, move |ui, used| {
            let pal = Palette::clarity();
            let rect = match reach {
                Reach::Window => ui.max_rect(),
                Reach::Picture => Rect::from_min_size(pos2(100.0, 100.0), vec2(640.0, 360.0)),
            };
            let over = ui.interact(rect, Id::new("picture"), Sense::click());
            over.widget_info(|| {
                egui::WidgetInfo::labeled(egui::WidgetType::Image, true, "Dan's screen")
            });
            PictureBar::new(&over, reach).show(
                ui,
                |_| {},
                |ui| {
                    let mute = IconButton::new(Icon::Mic, "Mute").show(ui, &pal);
                    *used += u32::from(mute.clicked());
                    let more = IconButton::new(Icon::More, "More").show(ui, &pal);
                    popover(ui, &pal, &more, 200.0, |ui| ui.label("Inside"));
                },
            );
        })
    }

    /// Whether the dark edge behind the controls is there.
    fn shows(bench: &Bench<u32>) -> bool {
        !bench.gradients().is_empty()
    }

    #[test]
    fn the_controls_of_a_picture_come_with_the_pointer_and_leave_with_it() {
        let mut bench = picture(Reach::Picture);
        assert!(!shows(&bench));
        bench.point_at(pos2(300.0, 200.0));
        assert!(shows(&bench));
        bench.wait(3.0);
        assert!(!shows(&bench), "it rests on the picture");
        bench.point_at(pos2(301.0, 200.0));
        assert!(shows(&bench));
        bench.point_at(pos2(20.0, 20.0));
        assert!(!shows(&bench), "it went elsewhere");
        // On the controls themselves it can rest.
        let mute = bench.get("Mute").rect.center();
        bench.point_at(mute);
        bench.wait(5.0);
        bench.wait(5.0);
        assert!(shows(&bench));
    }

    #[test]
    fn the_keyboard_finds_the_controls_of_a_picture_and_holds_them() {
        let mut bench = picture(Reach::Picture);
        bench.key(Key::Tab);
        assert_eq!(bench.focused(), "Dan's screen");
        assert!(shows(&bench));
        bench.key(Key::Tab);
        assert_eq!(bench.focused(), "Mute");
        bench.wait(10.0);
        assert!(shows(&bench));
        bench.key(Key::Enter);
        assert_eq!(bench.state, 1);
    }

    #[test]
    fn a_picture_alone_in_its_window_gets_rid_of_controls_and_pointer_until_a_key_or_a_movement() {
        let mut bench = picture(Reach::Window);
        assert!(shows(&bench), "they show how to get out");
        bench.point_at(pos2(500.0, 300.0));
        bench.wait(3.0);
        assert!(!shows(&bench));
        assert_eq!(bench.cursor(), CursorIcon::None);
        bench.key(Key::K);
        assert!(shows(&bench));
        assert_ne!(bench.cursor(), CursorIcon::None);
        bench.wait(3.0);
        assert!(!shows(&bench));
        bench.point_at(pos2(510.0, 300.0));
        assert!(shows(&bench));
    }

    #[test]
    fn a_click_on_controls_that_nobody_sees_only_brings_them_back() {
        let mut bench = picture(Reach::Window);
        bench.click("Mute");
        assert_eq!(bench.state, 1);
        bench.wait(3.0);
        assert!(!shows(&bench), "the pointer still rests on the button");
        bench.click("Mute");
        assert_eq!(bench.state, 1);
        assert!(shows(&bench));
        bench.click("Mute");
        assert_eq!(bench.state, 2);
    }

    #[test]
    fn a_control_that_has_the_focus_works_while_nobody_sees_it() {
        let mut bench = picture(Reach::Window);
        bench.focus("Mute");
        bench.wait(3.0);
        assert!(!shows(&bench));
        bench.key(Key::Enter);
        assert_eq!(bench.state, 1);
        assert!(shows(&bench));
    }

    #[test]
    fn an_open_popover_keeps_the_controls_it_came_from() {
        let mut bench = picture(Reach::Window);
        bench.click("More");
        bench.wait(3.0);
        bench.wait(3.0);
        assert!(shows(&bench) && bench.has("Inside"));
        bench.key(Key::Escape);
        bench.wait(3.0);
        bench.wait(3.0);
        assert!(!shows(&bench));
    }

    #[test]
    fn tools_count_for_one_pass_and_not_after_their_window_opened_again() {
        let tools = Floating {
            owner: Id::NULL,
            rect: Rect::NOTHING,
            controls: vec![],
            pass: 7,
        };
        assert!(tools.is_current(7) && tools.is_current(8));
        assert!(!tools.is_current(9));
        assert!(!tools.is_current(0));
    }

    #[test]
    fn a_window_does_not_mistake_the_tools_of_another_for_its_own() {
        let ctx = egui::Context::default();
        let windows = [ViewportId::ROOT, ViewportId::from_hash_of("pop out")];
        let mut shows = |window: ViewportId| {
            let input = egui::RawInput {
                viewport_id: window,
                viewports: windows
                    .map(|id| (id, Default::default()))
                    .into_iter()
                    .collect(),
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(400.0, 300.0))),
                events: vec![egui::Event::PointerMoved(pos2(170.0, 10.0))],
                ..Default::default()
            };
            let mut shown = false;
            let mut output = ctx.run_ui(input, |ui| {
                let (_, message) = ui.allocate_exact_size(vec2(200.0, 50.0), Sense::click());
                let tools = hover_tools(ui, &Palette::clarity(), &message, 20.0, |ui| {
                    ui.allocate_space(vec2(56.0, 28.0));
                });
                shown = tools.is_some();
            });
            output.textures_delta.clear();
            shown
        };
        // The pointer is over the same place in both.
        let mut shown = [false; 2];
        for _ in 0..4 {
            shown = windows.map(&mut shows);
        }
        assert_eq!(shown, [true, true]);
    }
}
