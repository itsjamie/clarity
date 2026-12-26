//! The right panel of the room: its tabs, and the chat.
use std::time::Duration;

use eframe::egui::{
    Align, Frame, Id, Layout, Margin, Rect, ScrollArea, Sense, Shape, Stroke, Ui, UiBuilder, Vec2,
    pos2, vec2,
};

use super::{Draft, Focus, Place, Tab, place, room_people, room_stats, takes_focus};
use crate::groups::Roster;
use crate::icons::Icon;
use crate::state::{AppState, ChatMessage, ChatOrigin, Overlay, Session};
use crate::theme::Palette;
use crate::ui::{
    COMPOSER, COMPOSER_BUTTON, COMPOSER_INSET, COMPOSER_TALLEST, Caption, IconButton, MESSAGE_EDGE,
    MessageField, hear, keyed, message_box, message_caption, near, plain, said, segmented,
    send_button, strong, text, too_long,
};

const TABS: f32 = 48.0;

/// `tabs` are the ones that have something to show.
pub(super) fn show(
    ui: &mut Ui,
    pal: &Palette,
    state: &mut AppState,
    people: &Roster,
    (tabs, at): (&[Tab], Place),
) {
    let (head, body) = ui
        .max_rect()
        .split_top_bottom_at_y(ui.max_rect().top() + TABS);
    let mut strip = head.shrink2(vec2(12.0, 8.0));
    let close = strip.with_min_x(strip.right() - strip.height());
    if at == Place::Over {
        strip.max.x = close.left() - 4.0;
    }
    let line = Stroke::new(1.0, pal.border_soft);
    ui.painter()
        .hline(head.x_range(), head.bottom() - 0.5, line);
    let chat = state.session.chat_label();
    let named = |tab: &Tab| match tab {
        Tab::Chat => (Tab::Chat, chat.as_str()),
        Tab::People => (Tab::People, "People"),
        Tab::Stats => (Tab::Stats, "Stats"),
    };
    let options: Vec<_> = tabs.iter().map(named).collect();
    let tab = state.room.panel.tab();
    if let [(_, only)] = options[..] {
        let title = plain(strong(only, 13.5, pal.text_bright));
        place::row(ui, strip, Align::Min, |ui| ui.add(title));
    } else {
        let wide = Layout::top_down_justified(Align::Min);
        let mut row = ui.new_child(UiBuilder::new().max_rect(strip).layout(wide));
        // Fewer tabs are another control, or the keyboard would move from People to Stats.
        let picked = keyed(&mut row, tabs.len(), |ui| {
            segmented(ui, pal, "Panel", &options, tab)
        });
        if let Some(tab) = picked {
            state.room.panel.select(tab);
        }
    }
    if at == Place::Over {
        let mut corner = ui.new_child(UiBuilder::new().max_rect(close));
        let button = IconButton::new(Icon::Close, "Close panel").shortcut("Esc");
        if button.show(&mut corner, pal).clicked() {
            state.room.close_panel();
        }
    }
    // By tab, so that no field or button inherits the focus of another tab.
    let inner = UiBuilder::new()
        .id(ui.id().with(format!("{tab:?}")))
        .max_rect(body)
        .layout(Layout::top_down(Align::Min));
    let mut ui = ui.new_child(inner);
    ui.shrink_clip_rect(body);
    match tab {
        Tab::Chat => chat_tab(&mut ui, pal, state),
        Tab::People => scrolled(&mut ui, |ui| room_people::show(ui, pal, state, people)),
        Tab::Stats => scrolled(&mut ui, |ui| room_stats::show(ui, pal, state, people)),
    }
}

fn scrolled(ui: &mut Ui, add: impl FnOnce(&mut Ui)) {
    let area = ScrollArea::vertical().auto_shrink(false);
    area.show(ui, |ui| {
        let frame = Frame::NONE.inner_margin(Margin::symmetric(12, 12));
        frame.show(ui, add);
    });
}

fn chat_tab(ui: &mut Ui, pal: &Palette, state: &mut AppState) {
    if !state.session.can_chat() {
        return log(ui, pal, state, ui.max_rect());
    }
    let foot = place::Foot::new(ui, ui.max_rect());
    log(ui, pal, state, foot.above());
    foot.show(ui, |ui| {
        let frame = Frame::NONE.inner_margin(Margin::symmetric(MESSAGE_EDGE as i8, 0));
        frame.show(ui, |ui| composer(ui, pal, state));
    });
}

fn log(ui: &mut Ui, pal: &Palette, state: &mut AppState, bounds: Rect) {
    let mut ui = ui.new_child(UiBuilder::new().max_rect(bounds));
    ui.shrink_clip_rect(bounds);
    say_new(&ui, state.session.messages());
    if state.session.messages().is_empty() {
        // Where the first message will be.
        let last_line = Layout::bottom_up(Align::Min);
        let bounds = UiBuilder::new().max_rect(bounds.shrink2(vec2(MESSAGE_EDGE, 12.0)));
        let quiet = plain(text("No messages yet", 12.5, pal.text_dim));
        ui.new_child(bounds.layout(last_line)).add(quiet);
        return;
    }
    // A few messages stand right above the box, like the first one.
    let key = ui.id().with("messages height");
    let height = ui.data(|data| data.get_temp(key)).unwrap_or(0.0_f32);
    let mut join = None;
    let scroll = ScrollArea::vertical()
        .auto_shrink(false)
        .stick_to_bottom(true)
        .show(&mut ui, |ui| {
            ui.spacing_mut().item_spacing.y = 0.0;
            ui.add_space((bounds.height() - height).max(0.0));
            let frame = Frame::NONE.inner_margin(Margin::symmetric(0, 12));
            let messages = frame.show(ui, |ui| {
                let mut last: Option<&ChatMessage> = None;
                let here = state.session.address().unwrap_or_default();
                for message in state.session.messages() {
                    let room = keyed(ui, message.number, |ui| row(ui, pal, message, last, here));
                    join = room.or(join.take());
                    last = Some(message);
                }
            });
            messages.response.rect.height()
        });
    if (scroll.inner - height).abs() > 0.5 {
        ui.data_mut(|data| data.insert_temp(key, scroll.inner));
        ui.ctx()
            .request_discard("Clarity: the messages of the room changed");
        ui.ctx().request_repaint();
    }
    let end = scroll.state.offset.y + scroll.inner_rect.height() + 1.0 >= scroll.content_size.y;
    let seen = ui.input(|input| input.focused)
        && matches!(state.overlay, Overlay::None)
        && !crate::ui::sheet_open(ui.ctx())
        && !ui.is_sizing_pass();
    state.session.observe_log(seen, end);
    if let Some(link) = join {
        state.go_to(link);
    }
}

/// What this chat has said to somebody who listens. A message is said once, for a moment, when it
/// comes, or when the chat is opened again after that.
///
/// ```text
/// { next }  --the first look-->       nothing is said, all of it was there before
/// { next }  --more messages-->        those from `next` on are said until some seconds later
/// { next }  --fewer messages-->       another room, and nothing is said
/// ```
#[derive(Clone, Copy, Debug, PartialEq)]
struct Told {
    from: usize,
    /// The number that the next message gets.
    next: usize,
    until: f64,
}

impl Told {
    const FOR: f64 = 4.0;
    /// More of them are only counted.
    const READ: usize = 3;

    fn all(next: usize, now: f64) -> Self {
        let (from, until) = (next, now);
        Self { from, next, until }
    }

    fn follow(self, next: usize, now: f64) -> Self {
        match next.cmp(&self.next) {
            std::cmp::Ordering::Equal => self,
            std::cmp::Ordering::Less => Self::all(next, now),
            std::cmp::Ordering::Greater => Self {
                from: self.next,
                next,
                until: now + Self::FOR,
            },
        }
    }

    /// Nothing for what the user wrote.
    fn words(self, messages: &[ChatMessage]) -> Option<String> {
        let new = |message: &&ChatMessage| {
            message.number >= self.from && message.origin != ChatOrigin::Sent
        };
        let new = || messages.iter().filter(new);
        let read = |message: &ChatMessage| format!("{}: {}", message.from, message.text);
        match new().count() {
            0 => None,
            count if count > Self::READ => Some(format!("{count} new messages")),
            _ => Some(new().map(read).collect::<Vec<_>>().join("\n")),
        }
    }
}

fn say_new(ui: &Ui, messages: &[ChatMessage]) {
    let now = ui.input(|input| input.time);
    let next = messages.last().map_or(0, |last| last.number + 1);
    let key = ui.id().with("told");
    let told: Option<Told> = ui.data(|data| data.get_temp(key));
    let told = told.unwrap_or(Told::all(next, now)).follow(next, now);
    ui.data_mut(|data| data.insert_temp(key, told));
    let left = told.until - now;
    if left > 0.0
        && let Some(words) = told.words(messages)
    {
        hear(ui, ("said", next), &words);
        ui.ctx()
            .request_repaint_after(Duration::from_secs_f64(left));
    }
}

/// Messages in a row from one person share one name. Returns the link to a room that somebody
/// joins now.
fn row(
    ui: &mut Ui,
    pal: &Palette,
    message: &ChatMessage,
    last: Option<&ChatMessage>,
    here: &str,
) -> Option<String> {
    let mine = |message: &ChatMessage| message.origin == ChatOrigin::Sent;
    let goes_on = last.is_some_and(|last| last.from == message.from && mine(last) == mine(message));
    let author = (!goes_on).then_some(message.from.as_str());
    let first = last.is_none();
    near(ui, (first, author, &message.text), |ui| {
        if !goes_on && !first {
            ui.add_space(10.0);
        }
        said(ui, pal, author, &message.text, here)
    })
}

/// The same box as in a conversation, for text only.
fn composer(ui: &mut Ui, pal: &Palette, state: &mut AppState) {
    const NAME: &str = "Message the room";
    let draft = match &mut state.session {
        Session::Hosting { view, .. } => &mut view.chat_draft,
        Session::Watching { view, .. } => &mut view.chat_draft,
        Session::None => return,
    };
    ui.spacing_mut().item_spacing.y = 0.0;
    let below = ui.painter().add(Shape::Noop);
    let start = ui.cursor().min;
    let end = start.x + ui.available_width() - COMPOSER_INSET;
    let send = end - COMPOSER_BUTTON;
    // Only when there is something to send.
    let offers = Draft::of(draft) == Draft::Ready;
    let field = Rect::from_min_max(
        start + vec2(12.0, 0.0),
        pos2(
            if offers { send - COMPOSER_INSET } else { end },
            start.y + COMPOSER_TALLEST,
        ),
    );
    let mut place = ui.new_child(UiBuilder::new().max_rect(field));
    let written = MessageField {
        id: Id::new(NAME),
        name: NAME,
        hint: NAME,
        text: draft,
        arrives: false,
        tab_taken: false,
    }
    .show(&mut place, pal, |_| vec![]);
    let tall = place.min_rect().height().max(COMPOSER);
    let whole = Rect::from_min_size(start, vec2(end + COMPOSER_INSET - start.x, tall));
    let ready = Draft::of(draft);
    let corner = pos2(send, whole.bottom() - COMPOSER + COMPOSER_INSET);
    let corner = Rect::from_min_size(corner, Vec2::splat(COMPOSER_BUTTON));
    let mut corner = ui.new_child(UiBuilder::new().max_rect(corner));
    let pressed = offers && send_button(&mut corner, pal);
    let wrong = match ready {
        Draft::TooLong(over) => Some(too_long(over, "send")),
        Draft::Empty | Draft::Ready => None,
    };
    let field = &written.response;
    message_box(ui, pal, below, whole, wrong.is_some(), field.has_focus());
    ui.allocate_rect(whole, Sense::hover());
    match &wrong {
        Some(wrong) => message_caption(ui, pal, Caption::Wrong(wrong)),
        None => {
            let readers = ["Everyone here sees this. Nothing is saved."];
            message_caption(ui, pal, Caption::Readers(&readers))
        }
    };
    if (written.enter || pressed) && ready == Draft::Ready {
        let text = std::mem::take(draft);
        state.send_chat(text);
        ui.ctx().request_repaint();
    }
    if pressed {
        field.request_focus();
    }
    takes_focus(state, Focus::Composer, field);
}
