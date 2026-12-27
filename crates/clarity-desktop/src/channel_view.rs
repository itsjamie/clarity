//! Drawing a conversation: its header, the history, and the message box below it. It reads the
//! state in `channel_chat.rs`. What the user does becomes a request there, or a message in the
//! outbox, and `Chats::drive` sends it on the next frame.
use super::{
    Access, Add, Again, Answered, AtHand, Change, Conversation, Cursor, Delivery, Filter, Keep,
    News, Outgoing, Page, Playing, ReplyChoice, Request, State, Wish, composer,
    emoji::{Picked, Reacting, name_of},
    files::{Files, Offers, Want, wordless},
    mentions::Directory,
    pictures::{At, Pictures, Seen},
    reactions::{Reactions, few},
    row::{self, Act, Can, Line, Offer, Quote, Standing, Under},
    scroll,
    search::{self, Search},
    viewer::Ask,
};
use crate::{
    dates,
    gifs::Gifs,
    groups::{
        Groups, Intent, Task, channel_notifications, direct, explanation, members,
        place::{self, Section},
    },
    icons::{self, Icon},
    names::Names,
    page::{page_header, side_panel},
    theme::{CARD_RADIUS, Palette},
    ui::{
        Badge, Button, IconButton, Presence, Size, Tone, appeared, avatar_with, banner,
        empty_state, hear, heard, ignore_second_press, keyed, layer_open, moves_to, note,
        passed_going_back, plain, search_field, spinner, strong, text, with_focus, wrapped,
    },
};
use clarity_protocol::{
    ChannelMessage, GifLink, GroupChannel, GroupError, GroupSnapshot, ReplyPreview, emoji,
};
use egui::{
    Align, Event, Id, Key, Layout, Rect, Response, Sense, Ui, UiBuilder, Vec2, accesskit, vec2,
};
use std::time::Duration;
use time::OffsetDateTime;

const SCROLL: &str = "scroll";
/// Between the edges of the page and the message box.
const MARGIN: f32 = 16.0;
/// Below the newest message.
const FOOT: f32 = 12.0;
/// A message that takes longer than this says that it is on its way.
const SLOW: Duration = Duration::from_secs(1);
/// So does a page that is read again. Most of them are here before anybody could see it.
const STALE: Duration = Duration::from_millis(400);

/// What drawing anything in a conversation needs.
#[derive(Clone, Copy)]
pub(super) struct Here<'a> {
    pub pal: &'a Palette,
    pub names: Names<'a>,
    /// The code of this account.
    pub me: &'a str,
    /// The address of the server that this is on.
    pub server: &'a str,
    pub group: &'a GroupSnapshot,
    pub channel: &'a GroupChannel,
    /// The connection is lost, and being made again.
    pub offline: bool,
    /// The emoji that this user has at hand.
    pub hand: &'a AtHand,
    /// What can be recorded here.
    pub offers: Offers,
    /// The screen is being recorded, or a recording of it looked at. There is one at a time.
    pub filming: bool,
    pub playing: &'a Playing,
    /// This app is in a call.
    pub in_call: bool,
    pub pictures: &'a Pictures,
    /// None when the server has none.
    pub gifs: Option<&'a Gifs>,
}

impl Here<'_> {
    /// How many bytes a video may have. None where the server takes none.
    pub fn videos(&self) -> Option<u32> {
        self.group.media.map(|limits| limits.size)
    }

    pub fn at(&self) -> At {
        At {
            group: self.group.id.clone(),
            channel: self.channel.id.clone(),
        }
    }
}

/// What a frame of a conversation leaves for its caller.
struct Drawn {
    /// Made on the page, or a read marker.
    request: Option<Request>,
    /// Names and pictures in the history, and whose card each of them opens.
    people: Vec<(Response, String)>,
    /// The link to a room that the user joins now.
    join: Option<String>,
    pictures: Seen,
    /// Where the history is.
    list: Rect,
    /// The first new message is further up than what is in view.
    new_above: bool,
    /// More people are to come into this group.
    invite: bool,
    /// What the user wants to record.
    record: Option<Add>,
}

impl Groups {
    /// A text channel or a direct message, with its members beside it.
    pub(in crate::groups) fn conversation_page(
        &mut self,
        ui: &mut Ui,
        pal: &Palette,
        names: Names,
        group: &GroupSnapshot,
        channel: &GroupChannel,
        group_muted: bool,
    ) {
        self.conversation_header(ui, pal, names, group, channel, group_muted);
        let changing = channel_notifications::changes(channel);
        if matches!(self.task(&changing), Task::Failed(_)) {
            egui::Frame::NONE
                .inner_margin(egui::Margin::symmetric(16, 8))
                .show(ui, |ui| self.show_task(ui, pal, &changing));
        }
        let whole = ui.available_rect_before_wrap();
        let members = group.direct.is_none() && self.members_open(ui);
        let taken = match members {
            false => 0.0,
            // There is no room for both in a small window that is enlarged.
            true if whole.width() < 300.0 + members::WIDTH => whole.width(),
            true => members::WIDTH,
        };
        let (page, beside) = whole.split_left_right_at_x(whole.right() - taken);
        if page.width() > 0.0 {
            ui.scope_builder(UiBuilder::new().max_rect(page), |ui| {
                self.conversation(ui, pal, names, group, channel, true);
            });
        }
        // The last thing on the page for Tab and for a screen reader.
        if members {
            let mut ui = side_panel(ui, pal, "members", beside);
            self.member_list(&mut ui, pal, names, group);
        }
    }

    fn conversation_header(
        &mut self,
        ui: &mut Ui,
        pal: &Palette,
        names: Names,
        group: &GroupSnapshot,
        channel: &GroupChannel,
        group_muted: bool,
    ) {
        // When the groups lost the server too, the page says so.
        let alone = self.link.trouble().is_none();
        let lost = self.chats.link.retrying();
        let shown = self.chats.shown(group, channel).filter(|_| alone);
        let (reconnecting, stale) = match shown {
            Some(chat) if lost => (chat.waits(), false),
            Some(chat) => (false, chat.stale(ui.ctx())),
            None => (false, false),
        };
        let peer = group.direct.as_ref().map(|direct| &direct.peer);
        let presence = match peer.is_some_and(|peer| self.roster().online(peer)) {
            true => Presence::Online,
            false => Presence::None,
        };
        let leading = |ui: &mut Ui| {
            let name = match peer {
                Some(peer) => {
                    let name = names.of(peer);
                    avatar_with(ui, pal, 24.0, name, presence);
                    name
                }
                None => {
                    icons::show(ui, Icon::Hash, 18.0, pal.text_dim);
                    &channel.name
                }
            };
            ui.add(plain(strong(name, 15.0, pal.text_bright)));
            if reconnecting {
                ui.add(plain(text("Reconnecting…", 12.5, pal.amber)));
            } else if stale {
                spinner(ui, pal, 14.0);
            }
        };
        page_header(ui, pal, leading, |ui| {
            if let Some(chat) = self.chats.shown(group, channel) {
                const WIDTH: f32 = 232.0;
                if chat.search.is_open() {
                    ui.allocate_ui(vec2(WIDTH, 32.0), |ui| chat.search_field(ui, pal));
                } else {
                    let button = IconButton::new(Icon::Search, "Search messages");
                    let keys = format!("{}+F", crate::theme::mod_key());
                    if button.shortcut(&keys).show(ui, pal).clicked() {
                        chat.find();
                    }
                }
            }
            self.notifications(ui, pal, group, channel, group_muted);
            match &group.direct {
                Some(direct) => self.direct_menu(ui, pal, names, group, direct),
                None => self.members_toggle(ui, pal),
            }
        });
    }

    /// History and message box alone, beside a call.
    pub(in crate::groups) fn chat(
        &mut self,
        ui: &mut Ui,
        pal: &Palette,
        names: Names,
        group: &GroupSnapshot,
        channel: &GroupChannel,
    ) {
        self.conversation(ui, pal, names, group, channel, false);
    }

    fn conversation(
        &mut self,
        ui: &mut Ui,
        pal: &Palette,
        names: Names,
        group: &GroupSnapshot,
        channel: &GroupChannel,
        headed: bool,
    ) {
        let (me, hand) = (self.me.clone(), self.at_hand.clone());
        let mut offers = self.chats.offers(ui.ctx(), group);
        let filming = !self.recorder.idle();
        offers.screen &= !filming;
        let here = Here {
            pal,
            names,
            me: &me,
            server: self.owner.as_ref().map_or("", |(server, _)| server),
            group,
            channel,
            offline: self.chats.link.retrying(),
            hand: &hand,
            offers,
            filming,
            playing: &self.playing,
            in_call: self.voice.place().is_some(),
            pictures: &self.pictures,
            gifs: group.gifs.is_some().then_some(&self.gifs),
        };
        let Some(chat) = self.chats.shown(group, channel) else {
            return self.over(ui, pal, group);
        };
        chat.drawn = Some(ui.ctx().cumulative_frame_nr());
        let drawn = chat.panel(ui, here, headed);
        if let Some(request) = drawn.request {
            chat.asked = Some(request);
        }
        let keeps = chat.keeps.drain(..).map(Intent::Emoji);
        self.intents.extend(keeps);
        if let Some(viewer) = drawn.pictures.open {
            self.viewer = Some(viewer);
        }
        self.pictures.on_screen(&drawn.pictures.near);
        if let Some(ask) = &drawn.pictures.ask {
            self.pictures.ask(ask);
        }
        self.look(ui.ctx(), pal, group, channel);
        if drawn.invite {
            self.invite(&group.id);
        }
        if let Some(add) = drawn.record {
            self.record(ui.ctx(), add, group, channel);
        }
        if let Some(link) = drawn.join {
            self.intents.push(Intent::GoTo(link));
        }
        let mut list = ui.new_child(UiBuilder::new().id_salt("people").max_rect(drawn.list));
        list.shrink_clip_rect(drawn.list);
        for (person, code) in &drawn.people {
            self.person_card(&mut list, pal, person, names, group, code);
        }
    }

    /// What the menu beside the message box offers.
    fn record(
        &mut self,
        ctx: &egui::Context,
        add: Add,
        group: &GroupSnapshot,
        channel: &GroupChannel,
    ) {
        match add {
            Add::Voice => {
                self.playing.pause();
                if let Some(chat) = &mut self.chats.open {
                    chat.files.voice(ctx);
                    chat.cursor = Cursor::Composer;
                }
            }
            Add::Screen => self.record_screen(group, &channel.id),
            Add::Review => self.chats.review(group),
            Add::File => {}
        }
    }

    /// The picture that somebody opened, over the window.
    fn look(
        &mut self,
        ctx: &egui::Context,
        pal: &Palette,
        group: &GroupSnapshot,
        channel: &GroupChannel,
    ) {
        let Some(viewer) = &mut self.viewer else {
            return;
        };
        let id = viewer.shared().id.clone();
        let here = viewer.shared().at.is(&group.id, &channel.id);
        // Another conversation takes the window.
        let Some(chat) = self.chats.shown(group, channel).filter(|_| here) else {
            self.viewer = None;
            return;
        };
        let small = self.pictures.shown(&id);
        match viewer.show(ctx, pal, small, chat.files.saving(&id)) {
            Some(Ask::Close) => self.viewer = None,
            Some(Ask::Save) => {
                let page = chat.state.page();
                if let Some(message) = page.and_then(|page| page.message(&id)) {
                    chat.files.ask(message, Want::Save);
                }
            }
            None => {}
        }
    }

    /// The other person ended this conversation while it was on screen. An archive opens only when
    /// the user asks for it, so this is where they do.
    fn over(&mut self, ui: &mut Ui, pal: &Palette, group: &GroupSnapshot) {
        if direct::archive(group).is_none() {
            return;
        }
        let title = "This conversation has ended";
        let body = "You can still read what was said.";
        let shown = instead(ui, pal, Icon::Archive, title, body, |ui| {
            Button::neutral("Show messages").show(ui, pal).clicked()
        });
        if shown {
            self.open_direct(&group.id);
        }
    }

    /// Puts the cursor in the search field of the conversation on screen.
    /// False when there is none.
    pub fn find(&mut self, ctx: &egui::Context) -> bool {
        let shown = |chat: &&mut Conversation| crate::groups::still_drawn(ctx, chat.drawn);
        let Some(chat) = self.chats.open.as_mut().filter(shown) else {
            return false;
        };
        chat.find();
        ctx.request_repaint();
        true
    }
}

impl super::Chats {
    fn shown(
        &mut self,
        group: &GroupSnapshot,
        channel: &GroupChannel,
    ) -> Option<&mut Conversation> {
        let chat = self.open.as_mut()?;
        chat.is(&group.id, &channel.id).then_some(chat)
    }
}

impl Conversation {
    fn find(&mut self) {
        self.search.open();
        self.cursor = Cursor::Search;
    }

    fn search_field(&mut self, ui: &mut Ui, pal: &Palette) {
        let arrives = self.cursor.arrives(Cursor::Search);
        let Some(input) = self.search.input() else {
            return;
        };
        let field = search_field(ui, pal, input, "Search messages");
        if arrives {
            field.request_focus();
        }
        let term = search::term(input);
        let empty = input.trim().is_empty();
        if field.changed() && empty {
            self.show_history();
        } else if field.lost_focus() && ui.input(|input| input.key_pressed(Key::Enter)) {
            if let Some(term) = term {
                self.asked = Some(Request::Search(term, None));
            }
            // The next word is often only a correction away.
            field.request_focus();
        } else if field.lost_focus() && empty {
            self.search = Search::Closed;
        }
    }

    /// The page on screen is old, and has been read again for so long that it needs a sign.
    fn stale(&self, ctx: &egui::Context) -> bool {
        let State::Pending {
            request: Request::Refresh(_) | Request::Read(None) | Request::Search(_, None),
            previous: Some(_),
            since,
            ..
        } = &self.state
        else {
            return false;
        };
        let left = STALE.saturating_sub(since.elapsed());
        if !left.is_zero() {
            ctx.request_repaint_after(left);
        }
        left.is_zero()
    }

    /// The history, and the message box below it. `headed` says that this is a page of its own,
    /// with a header above it.
    fn panel(&mut self, ui: &mut Ui, here: Here, headed: bool) -> Drawn {
        let whole = ui.available_rect_before_wrap();
        let mut drawn = Drawn {
            request: None,
            people: vec![],
            join: None,
            pictures: Seen::default(),
            list: whole,
            new_above: false,
            invite: false,
            record: None,
        };
        if let State::Denied(error) = self.state {
            let title = "This conversation can't be shown";
            let why = match error {
                GroupError::Forbidden | GroupError::NotFound => {
                    "It was removed, or you can't read it any more."
                }
                error => cause(explanation(error)),
            };
            let again = instead(ui, here.pal, Icon::Lock, title, why, |ui| {
                Button::neutral("Try again").show(ui, here.pal)
            });
            if self.cursor.arrives(Cursor::Composer) {
                again.request_focus();
            }
            if again.clicked() {
                self.reopen();
                self.cursor = Cursor::Composer;
            }
            return drawn;
        }
        if headed && self.catches(ui) {
            let composer = self.composer_id();
            ui.memory_mut(|memory| memory.request_focus(composer));
        }
        // The box stands at the bottom and comes last, so this takes its height from the last pass.
        let key = self.history_id().with("message box");
        let known: Option<f32> = ui.data(|data| data.get_temp(key));
        let tallest = (whole.height() * 0.7).round();
        let height = known.unwrap_or(composer::USUAL).min(tallest);
        let split = whole.bottom() - height;
        drawn.list = whole.with_max_y(split);
        let names = Directory::of(here.names, here.group, here.me);
        self.above(ui, here, &names, headed, &mut drawn);
        let below = whole
            .with_min_y(split)
            .shrink2(vec2(MARGIN.min(whole.width() / 20.0), 0.0));
        let builder = UiBuilder::new()
            .id(self.history_id().with("box"))
            .max_rect(below);
        let mut place = ui.new_child(builder);
        match self.access {
            Access::Writable => drawn.record = self.composer(&mut place, here, &names, tallest),
            Access::Archive => composer::ended(&mut place, here),
        }
        let used = place.min_rect().height();
        if known.is_none_or(|known| (known - used).abs() > 0.5) {
            ui.data_mut(|data| data.insert_temp(key, used));
            ui.ctx()
                .request_discard("the message box changed its height");
            ui.ctx().request_repaint();
        }
        self.takes_drops(ui, here, whole);
        let deletion = self.change.confirm(ui.ctx(), here);
        if deletion.is_some() {
            // The row that asked for it goes away.
            self.cursor = Cursor::Composer;
        }
        drawn.request = drawn.request.or(deletion);
        ui.advance_cursor_after_rect(whole);
        drawn
    }

    /// Somebody types although no text field has the cursor. The words belong in the message box.
    fn catches(&self, ui: &Ui) -> bool {
        let words = |event: &Event| matches!(event, Event::Text(text) if !text.trim().is_empty());
        self.cursor == Cursor::Here
            && self.access == Access::Writable
            && !self.files.has_voice()
            && ui.is_enabled()
            && ui.input(|input| input.events.iter().any(words))
            && !layer_open(ui.ctx())
            // A button or a message has no use for them.
            && !ui.ctx().text_edit_focused()
    }

    /// The same on its own page and beside a call, so the scroll is too.
    fn history_id(&self) -> Id {
        Id::new(("channel history", self.editor))
    }

    fn scroll_id(&self) -> Id {
        self.history_id().with(egui::IdSalt::new(SCROLL))
    }

    /// The messages in it, whose ids follow from this one.
    fn list_id(&self) -> Id {
        self.history_id().with("list")
    }

    /// Everything above the message box: the history, and what lies over its edges.
    fn above(
        &mut self,
        ui: &mut Ui,
        here: Here,
        names: &Directory,
        headed: bool,
        drawn: &mut Drawn,
    ) {
        let builder = UiBuilder::new().id(self.history_id()).max_rect(drawn.list);
        let mut place = ui.new_child(builder);
        // This also decides what counts as read.
        place.shrink_clip_rect(drawn.list);
        let ui = &mut place;
        ui.spacing_mut().item_spacing = Vec2::ZERO;
        if !headed && self.search.is_open() {
            self.search_strip(ui, here.pal);
        }
        self.results(ui, here);
        drawn.list = ui.available_rect_before_wrap();
        if self.state.page().is_some_and(|page| !page.found_nothing()) {
            self.history(ui, here, names, drawn);
        } else {
            self.blank(ui, here, drawn);
        }
        self.trouble(ui, here, drawn);
        self.jump(ui, here, drawn);
    }

    /// Beside a call there is no header to search in.
    fn search_strip(&mut self, ui: &mut Ui, pal: &Palette) {
        const SIDE: f32 = 32.0;
        egui::Frame::NONE
            .inner_margin(egui::Margin::symmetric(12, 8))
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 4.0;
                    let width = ui.available_width() - SIDE - 4.0;
                    ui.allocate_ui(vec2(width, SIDE), |ui| self.search_field(ui, pal));
                    let close = IconButton::new(Icon::Close, "Close search");
                    if close.shortcut("Esc").show(ui, pal).clicked() {
                        self.close_search();
                        self.cursor = Cursor::Composer;
                    }
                });
            });
    }

    /// Says that these are results and not the history.
    fn results(&mut self, ui: &mut Ui, here: Here) {
        const HEIGHT: f32 = 40.0;
        let Some(Filter::Matching(term)) = self.state.page().map(|page| &page.filter) else {
            return;
        };
        let words = format!("Results for “{term}”");
        let size = vec2(ui.available_width(), HEIGHT);
        let row = Layout::left_to_right(Align::Center);
        let mut back = false;
        ui.allocate_ui_with_layout(size, row, |ui| {
            ui.add_space(MARGIN);
            let button = Button::ghost("Back to messages").size(Size::Compact);
            let room = ui.available_width() - button.natural(ui) - 16.0;
            ui.allocate_ui_with_layout(vec2(room, HEIGHT), row, |ui| {
                ui.set_min_size(vec2(room, HEIGHT));
                let words = plain(strong(words, 13.5, here.pal.text_bright));
                let words = ui.add(words.truncate());
                heard(&words);
            });
            back = button.shortcut("Esc").show(ui, here.pal).clicked();
        });
        let line = egui::Stroke::new(1.0, here.pal.border_soft);
        ui.painter()
            .hline(ui.max_rect().x_range(), ui.cursor().top() - 0.5, line);
        if back {
            self.close_search();
            self.cursor = Cursor::Composer;
        }
    }

    /// There are no messages to show: they aren't here yet, or none match.
    fn blank(&mut self, ui: &mut Ui, here: Here, drawn: &mut Drawn) {
        let whole = ui.available_rect_before_wrap();
        // What was written already waits at the bottom, where it will be.
        let waiting = match self.outbox.is_empty() {
            true => 0.0,
            false => (whole.height() * 0.4).round(),
        };
        let upper = whole.with_max_y(whole.bottom() - waiting);
        let mut place = ui.new_child(UiBuilder::new().id_salt("blank").max_rect(upper));
        if self.state.page().is_some() {
            let title = "No messages match";
            let body = "Try fewer or other words.";
            instead(&mut place, here.pal, Icon::Search, title, body, |_| {});
        } else if let State::Retry { request, error, .. } = &self.state {
            let title = "The messages didn't load";
            let body = cause(explanation(*error));
            let again = instead(&mut place, here.pal, Icon::Warning, title, body, |ui| {
                Button::neutral("Try again").show(ui, here.pal)
            });
            if again.clicked() {
                drawn.request = Some(request.clone());
                self.cursor = Cursor::Composer;
            } else {
                self.stands_in(&again);
            }
        } else if here.offline {
            let title = "You're offline";
            let body = "Messages will load when you reconnect.";
            instead(&mut place, here.pal, Icon::Refresh, title, body, |_| {});
        } else {
            let stop = self.access == Access::Archive;
            let newest = row::placeholders(&mut place, here.pal, FOOT, stop);
            self.stands_in(&newest);
        }
        if waiting > 0.0 {
            let lower = whole.with_min_y(upper.bottom());
            let mut place = ui.new_child(UiBuilder::new().id_salt("waiting").max_rect(lower));
            egui::ScrollArea::vertical()
                .auto_shrink([false, false])
                .stick_to_bottom(true)
                .show(&mut place, |ui| {
                    self.waiting(ui, here, drawn);
                });
        }
    }

    /// The keyboard waits here until an archive has messages, because there is no message box.
    fn stands_in(&mut self, place: &Response) {
        if self.access != Access::Archive || self.cursor != Cursor::Composer {
            return;
        }
        if appeared(place) {
            place.request_focus();
        } else if !place.has_focus() {
            // The user went on to something else.
            self.cursor = Cursor::Here;
        }
    }

    /// A read that failed while there are messages on screen. It lies over the list, because the
    /// list must not move for it.
    fn trouble(&mut self, ui: &mut Ui, here: Here, drawn: &mut Drawn) {
        let State::Retry {
            request,
            error,
            page: Some(_),
            again,
        } = &self.state
        else {
            return;
        };
        let changed = matches!(error, GroupError::Conflict | GroupError::NotFound);
        let words = match again {
            // The latest page is on its way already, and shows what happened.
            Again::At(_) if changed => return,
            Again::At(_) => format!("{} {}", undone(request), cause(explanation(*error))),
            Again::WhenAsked => "Something went wrong on your server.".into(),
        };
        let place = drawn.list.shrink2(vec2(MARGIN, 0.0));
        let place = place.with_min_y(place.top() + 8.0);
        let mut place = ui.new_child(UiBuilder::new().id_salt("trouble").max_rect(place));
        let below = place.painter().add(egui::Shape::Noop);
        let retry = Some("Try again");
        let again = banner(&mut place, here.pal, Tone::Error, &words, retry);
        let behind = egui::Shape::rect_filled(place.min_rect(), 8.0, here.pal.window);
        place.painter().set(below, behind);
        if again.is_some_and(|again| again.clicked()) {
            drawn.request = Some(request.clone());
            self.cursor = Cursor::Composer;
        }
    }

    /// The ways to what is out of view: the first new message further up, and the end.
    fn jump(&mut self, ui: &mut Ui, here: Here, drawn: &Drawn) {
        /// To the edge of the list.
        const APART: f32 = 12.0;
        let troubled = matches!(self.state, State::Retry { .. });
        let list = self.list_id();
        let Some(page) = self.state.page_mut() else {
            return;
        };
        if !matches!(page.filter, Filter::All) {
            return;
        }
        let mut steps = false;
        let mut pill = |ui: &mut Ui, key: &str, button: Button, align: Align| {
            let size = vec2(button.natural(ui), Size::Regular.height());
            let place = egui::Align2([Align::Center, align]);
            let place = place.align_size_within_rect(size, drawn.list.shrink(APART));
            let builder = UiBuilder::new().id_salt(key).max_rect(place);
            let mut child = ui.new_child(builder);
            // Going back from the message box, the message comes first.
            let pill =
                passed_going_back(&mut child, place, |ui| button.floating().show(ui, here.pal));
            let arrows = [(Key::ArrowUp, ()), (Key::ArrowDown, ())];
            if pill.has_focus() && moves_to(ui, &arrows).is_some() {
                steps = true;
            }
            if pill.clicked() {
                // By then a message is there, maybe with its reactions.
                ignore_second_press(ui.ctx());
            }
            pill.clicked()
        };
        // What went wrong stands in the same place.
        if let Some((first, label)) = self.news.missed()
            && drawn.new_above
            && !troubled
        {
            let button = Button::neutral(&label).icon(Icon::ArrowUp);
            if pill(ui, "first new", button, Align::Min) {
                page.scroll.show(first);
                // The keyboard goes along. Up and Down lead on from there.
                self.stop = Some(first.to_owned());
                ui.memory_mut(|memory| memory.request_focus(row::id(list, first)));
                ui.ctx().request_repaint();
            }
        }
        if page.scroll.far() {
            // The server counts no further than a badge does.
            let loaded = u32::try_from(page.unread().count()).unwrap_or(u32::MAX);
            let unread = here.channel.unread.unwrap_or_default().max(loaded);
            let label = match Badge::Unread(unread).label() {
                None => "Jump to latest".to_owned(),
                Some(new) => format!("Jump to latest, {new} new"),
            };
            let button = Button::neutral(&label).icon(Icon::ArrowDown);
            if pill(ui, "latest", button, Align::Max) {
                self.go_to_latest();
                self.cursor = Cursor::Composer;
                return;
            }
        }
        if steps && let Some(last) = page.messages.last() {
            let stop = self.stop.as_deref().filter(|id| page.message(id).is_some());
            let to = row::id(list, stop.unwrap_or(&last.id));
            ui.memory_mut(|memory| memory.request_focus(to));
            ui.ctx().request_repaint();
        }
    }

    fn history(&mut self, ui: &mut Ui, here: Here, names: &Directory, drawn: &mut Drawn) {
        let ctx = ui.ctx().clone();
        let scroll_id = self.scroll_id();
        let view = drawn.list.height();
        self.turn_pages(ui, scroll_id, view);
        let stored = egui::scroll_area::State::load(&ctx, scroll_id);
        let stored = stored.map_or(0.0, |state| state.offset.y);
        let ready = matches!(self.state, State::Ready { .. });
        let writable = self.access == Access::Writable;
        let frame = ctx.cumulative_frame_nr();
        let watched = self.tail_seen.is_some_and(|seen| seen + 1 >= frame);
        let Some(page) = self.state.page_mut() else {
            return;
        };
        if !page.seen {
            page.seen = true;
            if writable && matches!(page.filter, Filter::All) {
                self.news.follow(page, watched);
            }
            let words = self.arrivals.follow(page, here.me, |message| {
                let author = here.names.author(here.group, &message.author).name;
                let body = here.names.mentions(here.group, &message.body);
                format!("{author}: {body}")
            });
            if let Some(words) = words {
                let until = ui.input(|input| input.time) + Said::FOR;
                self.said = Some(Said { words, until });
            }
        }
        let short = match page.filter {
            Filter::All => scroll::Short::Bottom,
            Filter::Matching(_) => scroll::Short::Top,
        };
        let start = page.scroll.begin(stored, view, short);
        let upward = ui.input(|input| input.smooth_scroll_delta().y > 0.0);
        let mut last_visible = false;
        let mut tops = vec![];
        let list = UiBuilder::new().id(self.list_id());
        let mut out = egui::ScrollArea::vertical()
            .id_salt(SCROLL)
            .auto_shrink([false, false])
            .animated(false)
            .vertical_scroll_offset(start.offset)
            .show(ui, |ui| {
                ui.spacing_mut().item_spacing = Vec2::ZERO;
                ui.add_space(start.gap);
                let top = ui.cursor().top();
                ui.scope_builder(list, |ui| {
                    tops = self.rows(ui, here, names, drawn, &mut last_visible);
                    self.waiting(ui, here, drawn);
                });
                ui.add_space(FOOT);
                for at in &mut tops {
                    *at -= top;
                }
                ui.cursor().top() - top
            });
        let height = out.inner;
        let last = (height - view).max(0.0);
        let Some(page) = self.state.page_mut() else {
            return;
        };
        let Page {
            scroll,
            messages,
            sight,
            ..
        } = page;
        let ids = messages.iter().map(|message| message.id.as_str());
        let tops: Vec<_> = ids.zip(tops).collect();
        let placed = scroll.end(&scroll::Drawn {
            start,
            height,
            view,
            tops: &tops,
        });
        if let Some(belongs) = placed {
            // Whatever the wheel did in this pass still counts.
            let wheel = out.state.offset.y - start.offset.clamp(0.0, last);
            out.state.offset.y = (belongs + wheel).clamp(0.0, last);
            out.state.store(&ctx, out.id);
            ctx.request_discard("the messages moved");
            ctx.request_repaint();
        }
        let offset = out.state.offset.y;
        let seen = scroll::in_view(&tops, offset, view);
        if seen != sight.as_ref().map(|(first, last)| (&**first, &**last)) {
            *sight = seen.map(|(first, last)| (first.into(), last.into()));
            // Some of them may have to be read again.
            ctx.request_repaint();
        }
        let line = tops.iter().find(|(id, _)| self.news.above(id));
        if let Some((_, top)) = line {
            drawn.new_above = *top < offset;
            if placed.is_none() && (0.0..view).contains(&(top - offset)) {
                self.news.sighted();
            }
        }
        let at_bottom = offset + view + 1.0 >= height;
        // Earlier messages come before anybody can reach the top.
        let near = offset < view && !at_bottom;
        let pulls = upward && ui.rect_contains_pointer(out.inner_rect);
        let wanted = near || pulls || self.news == News::Looking;
        if ready && drawn.request.is_none() && placed.is_none() && wanted {
            drawn.request = page.older().filter(|_| self.asked.is_none());
        }
        // A dialog's backdrop is a layer above this one.
        let covered = ctx
            .layer_id_at(out.inner_rect.center())
            .is_some_and(|top| top.order > ui.layer_id().order);
        let focused = ui.is_enabled()
            && !covered
            && !ctx.will_discard()
            && ui.input(|i| {
                i.raw.focused
                    && i.viewport().focused != Some(false)
                    && i.viewport().visible() != Some(false)
                    && !i.events.contains(&Event::WindowFocused(false))
            });
        let tail_visible = last_visible && at_bottom;
        if focused && tail_visible && page.is_latest() {
            self.tail_seen = Some(frame);
        }
        if drawn.request.is_none() && self.asked.is_none() {
            drawn.request = self.auto_mark(focused, tail_visible);
        }
    }

    /// Page Up and Page Down turn the history, wherever the cursor is.
    fn turn_pages(&self, ui: &Ui, scroll_id: Id, view: f32) {
        if layer_open(ui.ctx()) || !ui.is_enabled() {
            return;
        }
        let pages = ui.input(|input| {
            input.num_presses(Key::PageDown) as f32 - input.num_presses(Key::PageUp) as f32
        });
        if pages != 0.0
            && let Some(mut state) = egui::scroll_area::State::load(ui.ctx(), scroll_id)
        {
            state.offset.y = (state.offset.y + pages * view * 0.85).max(0.0);
            state.store(ui.ctx(), scroll_id);
        }
    }

    /// Draws the messages of the page, apart from those far out of view. Returns where they start.
    fn rows(
        &mut self,
        ui: &mut Ui,
        here: Here,
        names: &Directory,
        drawn: &mut Drawn,
        last_visible: &mut bool,
    ) -> Vec<f32> {
        let list = ui.id();
        let writable = self.access == Access::Writable;
        let running = match &self.state {
            State::Pending { request, .. } => Some(request),
            _ => None,
        };
        let doing: Vec<_> = self.asked.iter().chain(running).cloned().collect();
        // A failed read has a page the server may no longer stand by.
        let answers = writable && !matches!(self.state, State::Retry { .. });
        let Some(page) = self.state.page_mut() else {
            return vec![];
        };
        let now = ui.input(|input| input.time);
        let fresh = |id: &str| page.readings.is_fresh(id);
        self.reactions.settle(&page.messages, fresh, here.me, now);
        let older = page.older();
        drawn.invite = head(ui, here, page, older.is_some_and(|it| doing.contains(&it)));
        let found = match &page.filter {
            Filter::All => None,
            Filter::Matching(term) => Some(term.as_str()),
        };
        let panel = list.with("reactions");
        let mut rows = Rows {
            here,
            names,
            drawn,
            doing,
            writable,
            answers,
            change: &mut self.change,
            keeps: &mut self.keeps,
            files: &mut self.files,
            reply: &mut self.reply,
            reactions: &self.reactions,
            press: None,
            panel,
            cursor: &mut self.cursor,
            step: None,
        };
        let last = page.messages.len().saturating_sub(1);
        let stopped = self.stop.as_deref().and_then(|id| {
            let mut ids = page.messages.iter().map(|message| message.id.as_str());
            ids.position(|own| own == id)
        });
        let stopped = stopped.unwrap_or(last);
        let named = ui.ctx().accesskit_node_builder(list, |node| {
            node.set_role(accesskit::Role::List);
            node.set_label("Messages");
        });
        // A screen reader knows only what is drawn.
        let whole = named.is_some();
        let view = ui.clip_rect().y_range();
        let reach = view.expand(view.span());
        self.heights
            .begin(ui.available_width(), ui.ctx().pixels_per_point());
        let today = dates::now().date();
        let lit = Lit::read(ui, list);
        let mut tops = Vec::with_capacity(page.messages.len());
        let mut previous = None;
        let mut original = None;
        for (i, message) in page.messages.iter().enumerate() {
            let stamp = message_time(message.sent_at);
            let new = writable && self.news.above(&message.id);
            let (new_day, grouped) = message_group(previous, &message.author, stamp, new);
            previous = Some((message.author.as_str(), stamp));
            let first = !grouped || message.reply.is_some();
            let day = new_day.then(|| dates::day(stamp.date(), today));
            between(ui, here, day.as_deref(), new, first);
            let top = ui.cursor().top();
            tops.push(top);
            let stop = i == stopped || rows.change.edits(message);
            let held = whole || stop || rows.files.fills_display(&message.id);
            let space = self.heights.beyond(reach, &message.id, top);
            if let Some(space) = space.filter(|_| !held) {
                ui.add_space(space);
                continue;
            }
            let before = &page.messages[..i];
            let line = Line {
                key: &message.id,
                author: &message.author,
                stamp: message.sent_at,
                first,
                quote: answered(ui, before, message),
                body: Some(&message.body),
                file: None,
                edited: message.revision.is_some_and(|revision| revision > 0),
                standing: Standing::Plain,
                found,
                stop,
                lit: lit.as_ref().is_some_and(|lit| lit.id == message.id),
            };
            let (to_original, focused) = with_focus(ui, |ui| rows.row(ui, message, line));
            if let Some(focused) = focused {
                // egui remembers what took the focus before, so an arrow from outside can lead to a
                // message that Tab passes by now. It takes the focus again, or nothing would have it.
                let again = (!focused.sense.is_focusable()).then_some(i);
                if let Some(to) = keys(ui, i, last).or(again) {
                    rows.step = Some(page.messages[to].id.clone());
                }
            }
            if to_original {
                original = answers_to(before, message);
            }
            self.heights.drawn(&message.id, ui.cursor().top() - top);
            if i == last {
                // The list can be at its end while something around it clips the file or the
                // reactions below the text.
                *last_visible =
                    ui.is_visible() && ui.clip_rect().contains(ui.min_rect().center_bottom());
            }
        }
        let mut step = rows.step;
        let mut press = rows.press;
        if let Some(offer) = ui.data(|data| data.get_temp::<Offer>(panel)) {
            let message = page.message(&offer.message);
            let shown = message.map(|message| self.reactions.shown(message, here.me));
            let reacting = match (message, &shown) {
                (Some(message), Some(shown)) => Reacting::To {
                    shown,
                    few: few(message),
                },
                _ => Reacting::Gone,
            };
            let button = offer.button.and_then(|id| ui.ctx().read_response(id));
            let place = (panel, button.map_or(Rect::NOTHING, |button| button.rect));
            match self.emoji.react(ui, here, place, reacting) {
                Some(Picked::Emoji { text, .. }) => {
                    press = message.zip(shown).map(|(message, shown)| {
                        Press::Wish(Wish::toggle(message, text, &shown), few(message))
                    });
                }
                Some(Picked::Quick(quick)) => self.keeps.push(Keep::Quick(quick)),
                None => {}
            }
        }
        // Without a message box the keyboard starts here.
        if !writable
            && let Some(message) = page.messages.get(stopped)
            && self.cursor.arrives(Cursor::Composer)
        {
            step = Some(message.id.clone());
        }
        if let Some(id) = step {
            step_to(ui, &id);
            self.stop = Some(id);
        }
        if let Some(id) = original {
            page.scroll.show(&id);
            Lit::now(ui, list, id);
            ignore_second_press(ui.ctx());
        }
        if let Some(press) = press {
            self.press(press, now);
            ui.ctx().request_repaint();
        }
        if let Some(left) = self.reactions.held(now) {
            // In every frame, because egui keeps only the earliest one.
            ui.ctx()
                .request_repaint_after(Duration::from_secs_f64(left));
        }
        self.said.take_if(|said| said.until <= now);
        if let Some(said) = &self.said {
            said.show(ui, now);
        }
        tops
    }

    fn press(&mut self, press: Press, now: f64) {
        match press {
            Press::Wish(wish, single) => {
                let name = name_of(&wish.emoji);
                self.said = Some(Said {
                    words: match wish.active {
                        true => format!("{name} added"),
                        false => format!("{name} taken back"),
                    },
                    until: now + Said::FOR,
                });
                self.reactions.hold(&wish.message, now);
                if wish.active {
                    let known = emoji::find(&wish.emoji);
                    self.keeps.extend(known.map(|emoji| Keep::Used(emoji.text)));
                }
                let running = match &self.state {
                    State::Pending {
                        request: Request::React(running, _),
                        ..
                    } => Some(running),
                    _ => None,
                };
                self.reactions.press(wish, single, running);
            }
            Press::Retry(message) => self.reactions.retry(&message),
            Press::Forget(message) => self.reactions.forget(&message),
        }
    }

    /// The messages that the server has not confirmed, below the others. A failed one holds up the
    /// rest until the user decides.
    fn waiting(&mut self, ui: &mut Ui, here: Here, drawn: &mut Drawn) {
        let page = self.state.page();
        let sent = page.map_or(&[][..], |page| &page.messages);
        let last = sent.last();
        let mut previous = last.map(|m| (m.author.clone(), message_time(m.sent_at)));
        let today = dates::now().date();
        let mut choice = None;
        let mut step = None;
        for message in &self.outbox {
            // The clocks here and there can differ, and it comes last in any case.
            let stamp = message_time(message.stamp);
            let stamp = previous
                .as_ref()
                .map_or(stamp, |(_, last)| stamp.max(*last));
            let before = previous.as_ref().map(|(author, at)| (author.as_str(), *at));
            let (new_day, grouped) = message_group(before, here.me, stamp, false);
            previous = Some((here.me.to_owned(), stamp));
            let first = !grouped || message.reply.is_some();
            let day = new_day.then(|| dates::day(stamp.date(), today));
            between(ui, here, day.as_deref(), false, first);
            let line = Line {
                key: &message.nonce,
                author: here.me,
                stamp: stamp.unix_timestamp().unsigned_abs(),
                first,
                quote: message.reply.as_ref().map(|answered| quote(page, answered)),
                body: Some(&message.body),
                file: None,
                edited: false,
                standing: standing(ui.ctx(), message),
                found: None,
                stop: matches!(message.delivery, Delivery::Failed(_)),
                lit: false,
            };
            let (shown, focused) = with_focus(ui, |ui| {
                line.show(ui, here, |ui, _| match message.delivery {
                    Delivery::Failed(error) => failed(ui, here, message, error),
                    Delivery::Waiting => None,
                })
            });
            if focused.is_some()
                && let Some(to) = keys(ui, sent.len(), sent.len())
            {
                step = Some(sent[to].id.clone());
            }
            shown.words.menus(ui, here.pal, |_| {});
            drawn.join = drawn.join.take().or(shown.words.join);
            choice = choice.or(shown.inner);
        }
        if let Some(id) = step {
            step_to(ui, &id);
            self.stop = Some(id);
        }
        match choice {
            Some(Unsent::Resend) => self.resend(),
            Some(Unsent::Edit) => self.recall(),
            Some(Unsent::Discard) => {
                self.discard();
            }
            None => return,
        }
        self.cursor = Cursor::Composer;
    }
}

/// Words for somebody who listens. They are only news, so they go after a while.
pub(super) struct Said {
    words: String,
    until: f64,
}

impl Said {
    const FOR: f64 = 4.0;

    fn show(&self, ui: &Ui, now: f64) {
        // Each time in another place, because the same words in the same place are not told again.
        hear(ui, ("said", self.until.to_bits()), &self.words);
        let left = Duration::from_secs_f64(self.until - now);
        ui.ctx().request_repaint_after(left);
    }
}

/// What somebody did with the reactions of a message.
enum Press {
    /// Everyone has a single reaction there, or not.
    Wish(Wish, bool),
    Retry(String),
    Forget(String),
}

/// What all messages of a page need while they are drawn.
struct Rows<'a> {
    here: Here<'a>,
    names: &'a Directory<'a>,
    drawn: &'a mut Drawn,
    /// Asked of the server, or about to be.
    doing: Vec<Request>,
    writable: bool,
    /// Reactions and replies are possible.
    answers: bool,
    change: &'a mut Change,
    keeps: &'a mut Vec<Keep>,
    files: &'a mut Files,
    reply: &'a mut ReplyChoice,
    reactions: &'a Reactions,
    press: Option<Press>,
    /// The panel to react with.
    panel: Id,
    cursor: &'a mut Cursor,
    /// The message that the keyboard goes to.
    step: Option<String>,
}

impl Rows<'_> {
    /// One message, and what the user does with it. Returns whether its quote was used.
    fn row(&mut self, ui: &mut Ui, message: &ChannelMessage, line: Line) -> bool {
        let leaving = self
            .doing
            .iter()
            .any(|request| matches!(request, Request::Apply(target) if target.matches(message)));
        let editing = self.change.edits(message) && !leaving;
        let saving = self.change.saving(message).map(str::to_owned);
        let line = Line {
            body: match editing || wordless(message) {
                true => None,
                false => saving.as_deref().or(line.body),
            },
            file: line.body.filter(|_| !editing && wordless(message)),
            standing: if leaving {
                Standing::Fading
            } else if editing {
                Standing::Editing
            } else if self.writable && message.mentioned == Some(true) {
                Standing::Mentioned
            } else {
                Standing::Plain
            },
            ..line
        };
        let can = Can {
            archive: !self.writable,
            answer: self.answers && message.revision.is_some(),
            change: self.writable && message.author == self.here.me && message.revision.is_some(),
            edit: self.change.free(),
        };
        let reactions = self.reactions.shown(message, self.here.me);
        let under = Under {
            message: &message.id,
            shown: &reactions,
            few: few(message),
            takes: self.answers && (!few(message) || message.revision.is_some()),
            panel: self.panel,
        };
        let refused = self.reactions.failed(&message.id);
        let shown = line.show(ui, self.here, |ui, near| {
            let seen = &mut self.drawn.pictures;
            self.files.show(ui, self.here, message, seen);
            let below = row::reactions(ui, self.here, &under, can, near);
            let read = refused.and_then(|error| row::refused(ui, self.here, error));
            if editing {
                self.editor(ui, message);
            }
            (below, read)
        });
        let (below, read) = shown.inner;
        // What had the keyboard is gone, so it goes to the message around it.
        if below.lost || read.as_ref().is_some_and(|(_, keyboard)| *keyboard) {
            self.step = Some(message.id.clone());
        }
        let mut act = below.act.or(read.map(|(act, _)| act));
        // The keyboard can be at the one with the stop, also out of view.
        let used = line.stop || ui.clip_rect().intersects(shown.row.rect);
        if used && !editing {
            // Servers from before reactions say nothing about them.
            let known = message.emoji_reactions.is_some() || message.reactions.is_some();
            let under = (known && self.writable).then_some(&under);
            let row = (&shown.row, shown.inside, shown.free);
            act = act.or(keyed(ui, ("tools", &message.id), |ui| {
                row::tools(ui, self.here, row, &shown.words, message, (can, under))
            }));
        }
        if shown.words.join.is_some() {
            self.drawn.join = shown.words.join;
        }
        if let Some(person) = shown.person {
            self.drawn.people.push((person, message.author.clone()));
        }
        match act {
            Some(Act::React(emoji)) => {
                let wish = Wish::toggle(message, &emoji, &reactions);
                self.press = Some(Press::Wish(wish, under.few));
            }
            Some(act) => self.act(message, act),
            None => {}
        }
        shown.to_original
    }

    /// The field in place of the text.
    fn editor(&mut self, ui: &mut Ui, message: &ChannelMessage) {
        let arrives = self.cursor.arrives(Cursor::Edit);
        let edit = (message, arrives);
        let saved = self
            .change
            .edit(ui, self.here, self.names, edit, self.keeps);
        // It also closes when the user cancels, or changed nothing.
        if saved.is_some() || !self.change.edits(message) {
            *self.cursor = Cursor::Composer;
        }
        if saved.is_some() {
            self.drawn.request = saved;
        }
    }

    fn act(&mut self, message: &ChannelMessage, act: Act) {
        match act {
            // The row knows what is there already.
            Act::React(_) => {}
            Act::Retry => self.press = Some(Press::Retry(message.id.clone())),
            Act::Forget => self.press = Some(Press::Forget(message.id.clone())),
            Act::Reply => {
                self.reply.select(message);
                *self.cursor = Cursor::Composer;
            }
            Act::Edit => {
                self.change.start(message, self.here.me, true);
                *self.cursor = Cursor::Edit;
            }
            Act::Delete => self.change.start(message, self.here.me, false),
        }
    }
}

/// A message the reader was just brought to. It stands out for a moment, so that the eye finds it.
#[derive(Clone)]
struct Lit {
    id: String,
    until: f64,
}

impl Lit {
    const FOR: f64 = 1.6;

    fn now(ui: &Ui, list: Id, id: String) {
        let until = ui.input(|input| input.time) + Self::FOR;
        ui.data_mut(|data| data.insert_temp(list.with("lit"), Self { id, until }));
        ui.ctx().request_repaint();
    }

    fn read(ui: &Ui, list: Id) -> Option<Self> {
        let lit: Self = ui.data(|data| data.get_temp(list.with("lit")))?;
        let left = lit.until - ui.input(|input| input.time);
        if left <= 0.0 {
            return None;
        }
        ui.ctx()
            .request_repaint_after(Duration::from_secs_f64(left));
        Some(lit)
    }
}

/// What the user does not have because a request failed.
fn undone(request: &Request) -> &'static str {
    match request {
        Request::Read(Some(_)) => "Earlier messages didn't load.",
        Request::Search(_, None) => "The search didn't work.",
        Request::Search(_, Some(_)) => "Earlier results didn't load.",
        // Follows a reaction, an edit or a deletion. Only a new page tells whether it arrived.
        Request::Refresh(_) => "Your last change may not be saved.",
        _ => "New messages didn't load.",
    }
}

/// What went wrong, beside a button that says "Try again" itself.
pub(super) fn cause(explanation: &str) -> &str {
    explanation
        .strip_suffix(" Try again.")
        .unwrap_or(explanation)
}

/// What the user chose for a message that was not delivered.
enum Unsent {
    Resend,
    Edit,
    Discard,
}

fn failed(ui: &mut Ui, here: Here, message: &Outgoing, error: GroupError) -> Option<Unsent> {
    let why = match error {
        GroupError::Conflict | GroupError::NotFound if message.reply.is_some() => {
            "The message you answered changed or is gone."
        }
        error => cause(explanation(error)),
    };
    ui.add_space(4.0);
    note(ui, here.pal, Tone::Error, &format!("Not sent. {why}"));
    ui.add_space(6.0);
    let mut choice = None;
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 4.0;
        let small = |label| Button::ghost(label).size(Size::Compact);
        let mut again = Button::neutral("Try again").size(Size::Compact);
        if error == GroupError::Unavailable {
            // It can have arrived when only the answer got lost.
            again = again.hint(
                "If it did arrive, trying again won't post it twice, unless the server has \
                 already deleted it.",
            );
        }
        if again.show(ui, here.pal).clicked() {
            choice = Some(Unsent::Resend);
        }
        // There are no words in a GIF, and its link means nothing to anybody.
        let gif = GifLink::parse(&message.body).is_some();
        if !gif && small("Edit").show(ui, here.pal).clicked() {
            choice = Some(Unsent::Edit);
        }
        if small("Discard").show(ui, here.pal).clicked() {
            choice = Some(Unsent::Discard);
        }
    });
    ui.add_space(4.0);
    choice
}

fn standing(ctx: &egui::Context, message: &Outgoing) -> Standing {
    if let Delivery::Failed(_) = message.delivery {
        return Standing::Failed;
    }
    let left = SLOW.saturating_sub(message.since.elapsed());
    if left.is_zero() {
        return Standing::Slow;
    }
    ctx.request_repaint_after(left);
    Standing::Fading
}

fn quote<'a>(page: Option<&Page>, answered: &'a Answered) -> Quote<'a> {
    Quote::Of {
        author: &answered.author,
        said: &answered.body,
        loaded: page.is_some_and(|page| page.message(&answered.target.id).is_some()),
    }
}

/// What a message answers. Looking for the original takes time, so that waits until the message is
/// near the view.
fn answered<'a>(
    ui: &Ui,
    before: &[ChannelMessage],
    message: &'a ChannelMessage,
) -> Option<Quote<'a>> {
    let near = ui.clip_rect().expand(200.0).contains(ui.cursor().min);
    message.reply.as_ref().map(|reply| match reply {
        ReplyPreview::Visible { author, excerpt } => Quote::Of {
            author,
            said: excerpt,
            loaded: near && find(before, author, excerpt).is_some(),
        },
        ReplyPreview::Unavailable => Quote::Gone,
    })
}

/// The message that a quote was taken from, if it is among these. The server only says who wrote
/// it and how it begins.
fn find<'a>(messages: &'a [ChannelMessage], author: &str, excerpt: &str) -> Option<&'a str> {
    let start = excerpt.strip_suffix('…').unwrap_or(excerpt);
    let same = |message: &&ChannelMessage| {
        message.author == author && begins(&message.body, start, start.len() == excerpt.len())
    };
    messages
        .iter()
        .rfind(same)
        .map(|message| message.id.as_str())
}

/// Whether the words of a message start like this, or are just this when it is the `whole`.
fn begins(body: &str, start: &str, whole: bool) -> bool {
    let words: Vec<_> = body.split_whitespace().collect();
    let line = words.join(" ");
    if whole {
        line == start
    } else {
        line.starts_with(start)
    }
}

fn answers_to(before: &[ChannelMessage], message: &ChannelMessage) -> Option<String> {
    let Some(ReplyPreview::Visible { author, excerpt }) = &message.reply else {
        return None;
    };
    find(before, author, excerpt).map(str::to_owned)
}

/// Up, Down, Home and End go from message to message, also from a control in one. Tab goes through
/// the controls of one message and then leaves the list. Returns the place of the next one.
fn keys(ui: &Ui, at: usize, last: usize) -> Option<usize> {
    if ui.ctx().text_edit_focused() {
        return None;
    }
    let pressed = |key| ui.input(|input| input.key_pressed(key));
    let to = if pressed(Key::ArrowUp) {
        at.saturating_sub(1)
    } else if pressed(Key::ArrowDown) {
        (at + 1).min(last)
    } else if pressed(Key::Home) {
        0
    } else if pressed(Key::End) {
        last
    } else {
        return None;
    };
    // egui would look for something to focus in that direction, anywhere in the window.
    ui.memory_mut(|memory| memory.move_focus(egui::FocusDirection::None));
    (to != at).then_some(to)
}

/// Gives the focus to a message of the list `ui`.
fn step_to(ui: &Ui, id: &str) {
    ui.memory_mut(|memory| memory.request_focus(row::id(ui.id(), id)));
    ui.ctx().request_repaint();
}

/// Says in place of the messages why there are none.
fn instead<R>(
    ui: &mut Ui,
    pal: &Palette,
    icon: Icon,
    title: &str,
    body: &str,
    actions: impl FnOnce(&mut Ui) -> R,
) -> R {
    let page = ui.scope(|ui| empty_state(ui, pal, icon, title, body, actions));
    heard(&page.response);
    page.inner
}

/// The space above a message, with the line that belongs there.
fn between(ui: &mut Ui, here: Here, day: Option<&str>, new: bool, first: bool) {
    if day.is_some() || new {
        row::divider(ui, here, day, new);
    } else if first {
        ui.add_space(10.0);
    }
}

/// What stands above the first message. True when people are to be invited from there.
fn head(ui: &mut Ui, here: Here, page: &Page, loading: bool) -> bool {
    /// Always there while something is missing, so that nothing moves when it loads.
    const SLOT: f32 = 48.0;
    if page.has_older {
        let size = vec2(ui.available_width(), SLOT);
        let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
        if loading {
            let place = Rect::from_center_size(rect.center(), Vec2::splat(18.0));
            let mut place = ui.new_child(UiBuilder::new().max_rect(place));
            spinner(&mut place, here.pal, 18.0);
        }
        return false;
    }
    matches!(page.filter, Filter::All) && beginning(ui, here)
}

/// Nobody else is in this group yet, and this account may change that.
fn alone(here: Here) -> bool {
    let role = place::role(here.group, here.me);
    here.group.direct.is_none()
        && here.group.members.len() < 2
        && Section::Invitations.open_to(role)
}

/// The very first thing in a conversation: which one this is, who can read it, and in a new group
/// how others get there. True when that was asked for.
fn beginning(ui: &mut Ui, here: Here) -> bool {
    /// Of the name, and of the words below it.
    const WIDTH: [f32; 2] = [640.0, 460.0];
    const ROUND: f32 = 56.0;
    let pal = here.pal;
    let title = match &here.group.direct {
        Some(direct) => format!(
            "This is the start of your messages with {}.",
            here.names.of(&direct.peer)
        ),
        None => format!("This is the start of #{}.", here.channel.name),
    };
    egui::Frame::NONE
        .inner_margin(egui::Margin {
            left: 16,
            right: 16,
            top: 24,
            bottom: 12,
        })
        .show(ui, |ui| {
            ui.set_max_width(ui.available_width().min(WIDTH[0]));
            match &here.group.direct {
                Some(direct) => {
                    avatar_with(ui, pal, ROUND, here.names.of(&direct.peer), Presence::None);
                }
                None => {
                    let (rect, _) = ui.allocate_exact_size(Vec2::splat(ROUND), Sense::hover());
                    ui.painter().rect_filled(rect, CARD_RADIUS, pal.raised);
                    let hash = Rect::from_center_size(rect.center(), Vec2::splat(28.0));
                    icons::paint(ui, Icon::Hash, hash, pal.text_muted);
                }
            }
            ui.add_space(12.0);
            wrapped(ui, strong(title, 17.0, pal.text_bright));
            ui.add_space(4.0);
            ui.set_max_width(ui.available_width().min(WIDTH[1]));
            let who = composer::storage(here);
            wrapped(ui, text(who, 13.5, pal.text_muted));
            if !alone(here) {
                return false;
            }
            ui.add_space(12.0);
            let invite = Button::neutral("Invite people").icon(Icon::PersonAdd);
            invite.show(ui, pal).clicked()
        })
        .inner
}

pub(super) fn message_time(seconds: u64) -> OffsetDateTime {
    dates::local(seconds).unwrap_or(OffsetDateTime::UNIX_EPOCH)
}

/// Whether a message starts a new day, and whether it goes on under the name of the one before.
fn message_group(
    previous: Option<(&str, OffsetDateTime)>,
    author: &str,
    stamp: OffsetDateTime,
    unread: bool,
) -> (bool, bool) {
    let Some((last, then)) = previous else {
        return (true, false);
    };
    let new_day = then.date() != stamp.date();
    let gap = stamp.unix_timestamp() - then.unix_timestamp();
    (
        new_day,
        !new_day && !unread && last == author && (0..300).contains(&gap),
    )
}

#[cfg(test)]
mod tests {
    use super::super::{
        Change, Chats, Keep, Next,
        files::{self, Enclosed},
        pictures::Shared,
        tests::{
            answer, archived, begin, by, counts, open, page, post, reply, wish, with_here,
            with_pictures,
        },
    };
    use super::*;
    use crate::{
        gifs::DEMO,
        groups::{Socket, Trouble, demo::Profile},
        ui::testing::{Bench, Seen},
    };
    use clarity_protocol::{
        Attachment, EmojiReaction, FileKind, Gif, GifPage, GroupCommand, GroupMember, GroupRole,
    };
    use egui::{PointerButton, pos2};
    use std::time::Instant;

    fn draw(
        ctx: &egui::Context,
        input: egui::RawInput,
        add: impl FnMut(&mut egui::Ui),
    ) -> Vec<egui::epaint::ClippedShape> {
        let mut output = ctx.run_ui(input, add);
        output.textures_delta.clear();
        output.shapes
    }

    fn panel(c: &mut Conversation, ui: &mut egui::Ui, unread: u32) -> Option<Request> {
        with_here(&counts(unread)[0], |here| c.panel(ui, here, true).request)
    }

    fn panel_with(c: &mut Conversation, ui: &mut egui::Ui, pictures: &Pictures) -> Option<Request> {
        with_pictures(&counts(1)[0], pictures, |here| {
            c.panel(ui, here, true).request
        })
    }

    /// Where a line of text is on screen.
    fn find(shapes: &[egui::epaint::ClippedShape], line: &str) -> Option<egui::Rect> {
        shapes.iter().find_map(|s| match &s.shape {
            egui::Shape::Text(t) if t.galley.text() == line => {
                Some(t.galley.rect.translate(t.pos.to_vec2()))
            }
            _ => None,
        })
    }

    #[test]
    fn messages_restart_sender_at_local_midnight_unread_or_five_minutes() {
        let start = time::macros::datetime!(2026-12-23 23:59 -04:00);
        let previous = Some(("A", start));
        assert_eq!(message_group(previous, "A", start, false), (false, true));
        assert_eq!(message_group(previous, "B", start, false), (false, false));
        assert_eq!(message_group(previous, "A", start, true), (false, false));
        assert_eq!(
            message_group(previous, "A", start + time::Duration::MINUTE, false),
            (true, false)
        );
        let day = start - time::Duration::HOUR;
        assert_eq!(
            message_group(
                Some(("A", day)),
                "A",
                day + time::Duration::minutes(5),
                false
            ),
            (false, false)
        );
    }

    #[test]
    fn scrolling_up_requests_history_and_anchors_the_visible_message() {
        let mut c = open();
        let now = Instant::now();
        let ctx = egui::Context::default();
        crate::theme::install_fonts(&ctx);
        let long_page = |ack: Option<&str>| answer(ack, |m| m[0].body = "line\n".repeat(80));
        let input = || egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(1000.0, 760.0),
            )),
            ..Default::default()
        };
        // Returns where the history is after a frame.
        let frame = |c: &mut Conversation| {
            let mut next = None;
            draw(&ctx, input(), |ui| next = panel(c, ui, 0));
            let place = egui::scroll_area::State::load(&ctx, c.scroll_id()).unwrap();
            (place.offset.y, next)
        };
        // Puts the same scroll area at a place that does not stick to the end.
        let scroll_up = |c: &Conversation| {
            draw(&ctx, input(), |ui| {
                let own = egui::UiBuilder::new().id(c.history_id());
                ui.scope_builder(own, |ui| {
                    egui::ScrollArea::vertical()
                        .id_salt(SCROLL)
                        .max_height(260.0)
                        .vertical_scroll_offset(42.0)
                        .show(ui, |ui| ui.add_space(1000.0));
                });
            });
        };
        begin(&mut c, Request::Read(None)).unwrap();
        c.finish(long_page(None), now);
        frame(&mut c);
        let (bottom, next) = frame(&mut c);
        assert!(bottom > 200.0 && next.is_none());
        scroll_up(&c);
        let older = Request::Read(Some("old".into()));
        let (offset, next) = frame(&mut c);
        assert!(offset == 42.0 && next.as_ref() == Some(&older));
        c.draft = "unsent".into();
        assert!(matches!(
            begin(&mut c, Request::Refresh(None)),
            Some(GroupCommand::History { before: None, .. })
        ));
        // One request at a time, so scrolling asks again when it is done.
        assert!(matches!(frame(&mut c), (at, None) if at == 42.0));
        c.finish(long_page(None), now);
        assert_eq!(frame(&mut c).0, 42.0);
        begin(&mut c, Request::Read(None)).unwrap();
        assert_eq!(frame(&mut c).0, 42.0);
        c.finish(long_page(None), now);
        assert_eq!(frame(&mut c).0, 42.0);
        assert_eq!(c.draft, "unsent");
        // Sending moves to the end at once, where the message waits.
        scroll_up(&c);
        let (nonce, _) = post(&mut c);
        assert!(frame(&mut c).0 > bottom);
        scroll_up(&c);
        frame(&mut c);
        c.finish(long_page(Some(&nonce)), now);
        assert_eq!(frame(&mut c).0, 42.0);
        begin(&mut c, older).unwrap();
        let earlier = answer(None, |m| {
            m[0].id = "earlier".into();
            m[0].body = "line\n".repeat(80);
        });
        c.finish(earlier, now);
        let anchored = frame(&mut c).0;
        assert!(anchored > bottom + 42.0);
        assert_eq!(frame(&mut c).0, anchored);
    }

    #[test]
    fn a_visible_caption_does_not_mark_a_clipped_attachment_read() {
        let mut c = open();
        page(&mut c).has_older = false;
        let post = &mut page(&mut c).messages[0];
        post.unread = Some(true);
        let file = |kind, name: &str| Attachment::Available {
            kind,
            name: name.into(),
            size: 128,
            expires_at: 123,
        };
        post.attachment = Some(file(FileKind::Text, "map.txt"));
        let ctx = egui::Context::default();
        crate::theme::install_fonts(&ctx);
        let focused = || egui::RawInput {
            focused: true,
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(1000.0, 320.0),
            )),
            ..Default::default()
        };
        let none = Pictures::default();
        let clipped = |c: &mut Conversation, pictures: &Pictures, clip_bottom: f32| {
            let mut action = None;
            let shapes = draw(&ctx, focused(), |ui| {
                let mut clip = ui.clip_rect();
                clip.max.y = clip_bottom;
                ui.set_clip_rect(clip);
                action = panel_with(c, ui, pictures);
            });
            (action, shapes)
        };
        let all = 100_000.0;
        // Use the actual layout to clip the parent between caption and controls.
        clipped(&mut c, &none, all);
        let (_, shapes) = clipped(&mut c, &none, all);
        let caption = find(&shapes, "hello").unwrap();
        let card = find(&shapes, "map.txt").unwrap();
        assert!(caption.bottom() < card.top());
        let between = (caption.bottom() + card.top()) / 2.0;
        assert!(clipped(&mut c, &none, between).0.is_none());
        // Seeing the name of the file still hides the end of the row.
        assert!(clipped(&mut c, &none, card.bottom()).0.is_none());
        let marked =
            |action: Option<Request>| matches!(action, Some(Request::Mark(id)) if id == "old");
        assert!(marked(clipped(&mut c, &none, all).0));

        // A picture taller than the list pushes the caption above the
        // viewport. The end of the post must still be reachable.
        let picture = Shared {
            at: At {
                group: c.group.clone(),
                channel: c.channel.clone(),
            },
            id: "old".into(),
            file: Enclosed::File(file(FileKind::Png, "map.png")),
        };
        page(&mut c).messages[0].attachment = Some(file(FileKind::Png, "map.png"));
        let image = egui::ColorImage::filled([320, 900], egui::Color32::BLUE);
        let mut pictures = Pictures::default();
        pictures.put(
            &picture,
            Ok(ctx.load_texture("map", image, Default::default())),
        );
        // The history follows its newest post down by itself.
        let (action, shapes) = clipped(&mut c, &pictures, all);
        assert!(marked(action));
        let caption = find(&shapes, "hello");
        assert!(
            caption.is_none_or(|caption| caption.bottom() < 0.0),
            "{caption:?}"
        );
        // A dialog above it hides the tail, so nothing is read behind it.
        let covered = |c: &mut Conversation| {
            let mut action = None;
            draw(&ctx, focused(), |ui| {
                action = panel_with(c, ui, &pictures);
                egui::Area::new("scrim".into())
                    .order(egui::Order::Middle)
                    .fixed_pos(egui::Pos2::ZERO)
                    .show(ui.ctx(), |ui| {
                        ui.allocate_rect(ui.ctx().content_rect(), egui::Sense::click());
                    });
            });
            action
        };
        // egui measures a new dialog in one frame and places it in the next.
        covered(&mut c);
        covered(&mut c);
        let before = c.tail_seen;
        assert!(covered(&mut c).is_none());
        assert_eq!(c.tail_seen, before);
        clipped(&mut c, &pictures, all);
        assert!(marked(clipped(&mut c, &pictures, all).0));
        // Only a tail in view counts as reading, and only while it stays there.
        let seen = c.tail_seen.unwrap();
        clipped(&mut c, &pictures, 1.0);
        clipped(&mut c, &pictures, 1.0);
        assert_eq!(c.tail_seen, Some(seen));
        let chats = Chats {
            open: Some(c),
            ..Default::default()
        };
        assert_eq!(chats.reading(seen + 1), Some(("group", "text")));
        assert_eq!(chats.reading(seen + 2), None);
    }

    #[test]
    fn enter_sends_only_from_the_composer_and_shift_enter_inserts_a_line() {
        let ctx = egui::Context::default();
        crate::theme::install_fonts(&ctx);
        let mut c = open();
        c.draft = "draft".into();
        let mut frame = |focus: bool, modifiers: egui::Modifiers| {
            let input = egui::RawInput {
                events: [true, false]
                    .map(|pressed| egui::Event::Key {
                        key: egui::Key::Enter,
                        physical_key: None,
                        pressed,
                        repeat: false,
                        modifiers,
                    })
                    .into(),
                ..Default::default()
            };
            let composer = c.composer_id();
            draw(&ctx, input, |ui| {
                if focus {
                    ui.memory_mut(|m| m.request_focus(composer));
                }
                panel(&mut c, ui, 0);
            });
            (c.outbox.len(), c.draft.clone())
        };
        assert_eq!(frame(false, egui::Modifiers::NONE).0, 0);
        let (sent, draft) = frame(true, egui::Modifiers::SHIFT);
        assert!(sent == 0 && draft.contains('\n'));
        let (sent, draft) = frame(true, egui::Modifiers::NONE);
        assert!(sent == 1 && draft.is_empty());
    }

    #[test]
    fn typing_continues_through_background_reads_and_sends() {
        let ctx = egui::Context::default();
        crate::theme::install_fonts(&ctx);
        let mut c = open();
        let composer = c.composer_id();
        let frame = |c: &mut Conversation, events: Vec<egui::Event>| {
            let input = egui::RawInput {
                events,
                ..Default::default()
            };
            draw(&ctx, input, |ui| {
                panel(c, ui, 0);
            });
            ctx.memory(|memory| memory.focused())
        };
        frame(&mut c, vec![]);
        ctx.memory_mut(|memory| memory.request_focus(composer));
        frame(&mut c, vec![]);
        frame(&mut c, vec![egui::Event::Text("map".into())]);
        assert_eq!(c.draft, "map");
        begin(&mut c, Request::Refresh(None)).unwrap();
        frame(&mut c, vec![egui::Event::Text("s".into())]);
        c.finish(reply(None), Instant::now());
        assert_eq!(c.draft, "maps");
        post(&mut c);
        frame(&mut c, vec![]);
        // Still in the field while the message is on its way.
        assert_eq!(
            frame(&mut c, vec![egui::Event::Text("next".into())]),
            Some(composer)
        );
        assert_eq!(c.draft, "next");
    }

    const DAN: &str = "clr-DANI-DANI";
    const MARA: &str = "clr-MARA-MARA";
    /// A page as wide as the one beside the members, and the space beside a call.
    const PAGE: Vec2 = vec2(760.0, 700.0);
    const BESIDE: Vec2 = vec2(340.0, 700.0);

    /// "me", Dan and Mara.
    fn crew() -> GroupSnapshot {
        let member = |(code, name): (&str, &str)| GroupMember {
            code: code.into(),
            name: Some(name.into()),
            role: GroupRole::Member,
            blocked: false,
            online: false,
            voice_channel_id: None,
        };
        let mut group = counts(0).remove(0);
        group.members = [("me", "Me"), (DAN, "Dan"), (MARA, "Mara Lind")]
            .map(member)
            .into();
        group
    }

    /// A conversation in a window of its own. What the user asks for waits in `asked`.
    fn bench(size: Vec2, c: Conversation) -> Bench<Conversation> {
        bench_in(crew(), size, c)
    }

    fn bench_in(group: GroupSnapshot, size: Vec2, c: Conversation) -> Bench<Conversation> {
        bench_with(group, Gifs::default(), size, c)
    }

    fn bench_with(
        group: GroupSnapshot,
        mut gifs: Gifs,
        size: Vec2,
        c: Conversation,
    ) -> Bench<Conversation> {
        Bench::sized(size, c, move |ui, c| {
            if group.gifs.is_some() {
                gifs.drive(&ui.ctx().clone(), None, "", DEMO, false, true);
            }
            with_here(&group, |here| {
                let here = Here {
                    gifs: group.gifs.is_some().then_some(&gifs),
                    ..here
                };
                let drawn = c.panel(ui, here, true);
                c.asked = drawn.request.or(c.asked.take());
            });
        })
    }

    /// Each of them a message of its own, an hour apart so that none is grouped.
    fn said(c: &mut Conversation, messages: &[(&str, &str, &str)]) {
        let page = page(c);
        let one = page.messages[0].clone();
        let messages = messages.iter().enumerate();
        let messages = messages.map(|(i, (id, author, body))| ChannelMessage {
            id: (*id).into(),
            author: (*author).into(),
            body: (*body).into(),
            sent_at: 1_000_000 + 3600 * i as u64,
            ..one.clone()
        });
        page.messages = messages.collect();
        page.has_older = false;
    }

    /// "a" by Dan, "b" by "me", "c" by Mara.
    fn three() -> Conversation {
        let mut c = open();
        said(
            &mut c,
            &[
                ("a", DAN, "who is in"),
                ("b", "me", "count me in"),
                ("c", MARA, "same here"),
            ],
        );
        c
    }

    fn react(c: &mut Conversation, at: usize, reactions: &[(&str, &[&str])]) {
        let reactions = reactions.iter().map(|(emoji, people)| by(emoji, people));
        page(c).messages[at].emoji_reactions = Some(reactions.collect());
    }

    /// The first press that the server does not have yet.
    fn pressed(bench: &Bench<Conversation>) -> Wish {
        bench.state.reactions.next().expect("a press").clone()
    }

    /// Enough to scroll through.
    fn long() -> Conversation {
        let mut c = open();
        let lines: Vec<_> = (0..40)
            .map(|i| (format!("m{i}"), format!("line {i}")))
            .collect();
        let lines: Vec<_> = lines
            .iter()
            .map(|(id, body)| (id.as_str(), DAN, body.as_str()))
            .collect();
        said(&mut c, &lines);
        c
    }

    fn settle(bench: &mut Bench<Conversation>) {
        for _ in 0..4 {
            bench.step(vec![]);
        }
    }

    /// Turns the wheel over the history, and waits until egui has scrolled that far.
    fn wheel(bench: &mut Bench<Conversation>, down: f32) {
        bench.step(vec![
            Event::PointerMoved(pos2(200.0, 200.0)),
            Event::MouseWheel {
                unit: egui::MouseWheelUnit::Point,
                delta: vec2(0.0, -down),
                phase: egui::TouchPhase::Move,
                modifiers: egui::Modifiers::NONE,
            },
        ]);
        for _ in 0..30 {
            bench.step(vec![]);
        }
    }

    /// Uses a button with the keyboard.
    fn press(bench: &mut Bench<Conversation>, button: &str) {
        bench.focus(button);
        bench.step(vec![]);
        assert_eq!(bench.focused(), button);
        bench.key(Key::Enter);
        settle(bench);
    }

    /// What Shift+Tab leads to from here, one after the other.
    fn before(bench: &mut Bench<Conversation>, count: usize) -> Vec<String> {
        let back = |_| {
            bench.keys(egui::Modifiers::SHIFT, Key::Tab);
            bench.step(vec![]);
            bench.focused().to_owned()
        };
        (0..count).map(back).collect()
    }

    /// The same for Tab.
    fn after(bench: &mut Bench<Conversation>, count: usize) -> Vec<String> {
        let on = |_| {
            bench.key(Key::Tab);
            bench.step(vec![]);
            bench.focused().to_owned()
        };
        (0..count).map(on).collect()
    }

    /// Gives a message the keyboard. Its controls can have it after that.
    fn go_to(bench: &mut Bench<Conversation>, with: &str) {
        let row = |seen: &&Seen| seen.role == accesskit::Role::ListItem && seen.name.contains(with);
        let name = bench.seen().find(row).expect("the message").name.clone();
        bench.focus(&name);
        settle(bench);
        assert_eq!(bench.focused(), name);
    }

    /// Goes back with Shift+Tab to the one message where it stops.
    #[track_caller]
    fn back_to_message(bench: &mut Bench<Conversation>) -> String {
        let mut steps = (0..20).flat_map(|_| before(bench, 1));
        let message = steps.find(|name| name.contains(','));
        message.expect("it stops at a message")
    }

    fn row(bench: &Bench<Conversation>, starts: &str) -> Rect {
        let mut seen = bench.seen();
        let row = seen
            .find(|seen| seen.role == accesskit::Role::ListItem && seen.name.starts_with(starts));
        row.unwrap_or_else(|| panic!("no row {starts:?} among {:?}", bench.names()))
            .rect
    }

    fn point_at(bench: &mut Bench<Conversation>, starts: &str) {
        let row = row(bench, starts);
        bench.point_at(row.right_center() - vec2(200.0, 0.0));
        bench.step(vec![]);
    }

    /// Four messages by Dan in the same minute, so that only the first has a name. Lines end where
    /// the tools stand.
    fn in_a_row() -> Bench<Conversation> {
        let mut c = open();
        c.cursor = Cursor::Composer;
        let line = "Here are some words before the link at the end of the line";
        let bodies = ["a", "b", "c", "d"].map(|id| format!("{line} https://a.co/{id}"));
        let ids = ["a", "b", "c", "d"].iter().zip(&bodies);
        let messages: Vec<_> = ids.map(|(id, body)| (*id, DAN, body.as_str())).collect();
        said(&mut c, &messages);
        let messages = &mut page(&mut c).messages;
        for message in &mut *messages {
            message.sent_at = 1_000_000;
        }
        messages[3].reply = Some(ReplyPreview::Visible {
            author: DAN.into(),
            excerpt: format!(
                "{} and some more to fill the whole line up to its end",
                bodies[0]
            ),
        });
        bench(vec2(600.0, 700.0), c)
    }

    #[test]
    fn what_opens_over_a_message_leaves_its_first_line_free() {
        let mut bench = in_a_row();
        let all = [("a", 1), ("b", 1), ("c", 1), ("d", 1)];
        for (id, _) in all {
            let address = format!("https://a.co/{id}");
            let link = bench.get(&address).rect;
            let mut tools = Rect::NOTHING;
            for down in 0..=link.height() as usize {
                let at = pos2(link.right() - 1.0, link.top() + down as f32);
                bench.click_at(at.min(link.max - Vec2::splat(0.5)));
                let used = bench.opened().iter().filter(|url| **url == address).count();
                assert_eq!(used, down + 1, "{id}, {down} points down");
                tools = bench.get("More actions").rect;
            }
            assert!(tools.left() < link.right(), "{tools} is not above {link}");
            assert!(bench.state.asked.is_none());
        }
        // The answer starts with what it answers.
        let quote = bench.seen().find(|seen| seen.name.starts_with("In reply"));
        let quote = quote.expect("a quote").rect;
        for down in [0.5, 10.0, quote.height() - 0.5] {
            bench.click_at(quote.right_top() + vec2(-60.0, down));
            assert!(bench.state.asked.is_none(), "{down} points down");
        }
    }

    /// The end of the one toolbar that shows.
    #[track_caller]
    fn toolbar(bench: &Bench<Conversation>) -> Option<Rect> {
        let buttons = bench.seen().filter(|seen| seen.control);
        let more = buttons.filter(|seen| seen.name == "More actions");
        let more: Vec<_> = more.map(|seen| seen.rect).collect();
        assert!(more.len() < 2, "two messages have one: {more:?}");
        more.first().copied()
    }

    #[test]
    fn tools_that_stand_over_another_message_belong_to_their_own() {
        let mut bench = in_a_row();
        // Each is a link among the words of its message.
        let [above, own] = ["https://a.co/b", "https://a.co/c"].map(|url| bench.get(url).rect);
        bench.point_at(own.center());
        let tools = toolbar(&bench).expect("a toolbar");
        assert!(tools.intersects(above) && !tools.intersects(own), "{tools}");
        // The way to them leads over nothing else, and they stay while they are in use.
        for y in [own.top() - 2.0, tools.bottom() - 1.0, above.center().y] {
            bench.point_at(pos2(tools.center().x, y));
            assert_eq!(toolbar(&bench), Some(tools), "at {y}");
        }
        bench.click("More actions");
        settle(&mut bench);
        bench.point_at(pos2(5.0, 690.0));
        settle(&mut bench);
        assert!(bench.has("Copy text"));
        assert_eq!(toolbar(&bench), Some(tools));
        bench.key(Key::Escape);
        settle(&mut bench);
        // Tab does not stop at them there, so the message has the keyboard now.
        assert!(bench.focused().ends_with("/c"), "{}", bench.focused());
        assert_eq!(toolbar(&bench), Some(tools));
    }

    #[test]
    fn the_keyboard_finds_tools_that_stand_over_another_message() {
        let mut bench = in_a_row();
        bench.focus("Message #chat");
        assert_eq!(toolbar(&bench), None);
        assert_eq!(before(&mut bench, 1), ["Attach a file"]);
        assert_eq!(toolbar(&bench), None);
        assert!(before(&mut bench, 1)[0].ends_with("/d"));
        settle(&mut bench);
        // Up from the last of its tools leads to the message above, and Tab through that one. The
        // last message is an answer, so it says who wrote it.
        for (id, name) in [("d", 1), ("c", 0)] {
            assert!(bench.focused().ends_with(id), "{}", bench.focused());
            assert!(toolbar(&bench).is_some());
            let stops = std::iter::from_fn(|| {
                bench.key(Key::Tab);
                settle(&mut bench);
                assert!(toolbar(&bench).is_some(), "at {}", bench.focused());
                Some(bench.focused().to_owned())
            });
            let stops: Vec<_> = stops.take(7 + name).collect();
            assert_eq!(stops[name], format!("https://a.co/{id}"), "{stops:?}");
            let [.., reply, more] = &stops[..] else {
                panic!("{stops:?}");
            };
            assert_eq!([reply, more], ["Reply", "More actions"]);
            if id == "d" {
                bench.key(Key::ArrowUp);
                settle(&mut bench);
            }
        }
        // The tools of a message are over the one before it, and still go on from their own.
        bench.key(Key::ArrowUp);
        settle(&mut bench);
        assert!(bench.focused().ends_with("/b"), "{}", bench.focused());
    }

    #[test]
    fn hover_actions_are_scoped_to_the_message_and_do_not_move_history() {
        let mut bench = bench(PAGE, three());
        let places = |bench: &Bench<Conversation>| {
            ["who is in", "count me in", "same here"].map(|line| bench.text(line))
        };
        let before = places(&bench);
        assert!(!bench.has("Reply"));
        for author in ["Dan,", "Me,", "Mara Lind,"] {
            point_at(&mut bench, author);
            let row = row(&bench, author);
            for tool in ["Thumbs up", "Add reaction", "Reply", "More actions"] {
                let tool = bench.get(tool).rect;
                assert!(tool.center().y < row.center().y && tool.right() <= row.right());
                // It stands at the top edge of its own message.
                assert!(
                    (tool.center().y - row.top()).abs() < 20.0,
                    "{tool} over {row}"
                );
            }
            assert_eq!(places(&bench), before);
        }
        bench.point_at(pos2(300.0, 690.0));
        bench.step(vec![]);
        assert!(!bench.has("Reply"));
    }

    #[test]
    fn a_message_can_be_copied_in_an_archive_and_while_the_server_does_not_answer() {
        for archive in [false, true] {
            let mut c = three();
            if archive {
                c.access = Access::Archive;
            } else {
                begin(&mut c, Request::Search("in".into(), None)).unwrap();
                c.finish(Err(GroupError::Unavailable), Instant::now());
            }
            let mut bench = bench(PAGE, c);
            settle(&mut bench);
            point_at(&mut bench, "Dan,");
            for tool in ["Thumbs up", "Add reaction", "Reply"] {
                // Nothing moves when the server is back, and an archive has no use for them.
                let there = bench.seen().find(|seen| seen.name == tool);
                assert_eq!(there.map(|tool| tool.enabled), (!archive).then_some(false));
            }
            bench.click("More actions");
            settle(&mut bench);
            bench.click("Copy text");
            assert_eq!(bench.copied(), Some("who is in"));
        }
    }

    #[test]
    fn a_reaction_goes_out_from_its_chip_and_from_the_toolbar() {
        let mut c = three();
        react(&mut c, 0, &[("👍", &[DAN, "me"])]);
        react(&mut c, 2, &[]);
        let mut bench = bench(PAGE, c);
        bench.click("Thumbs up, 2: you and Dan");
        assert_eq!(pressed(&bench), wish("a", "👍", false));
        // It shows at once.
        bench.step(vec![]);
        assert!(bench.has("Thumbs up, 1: Dan"));
        bench.state.reactions.forget("a");

        // The quick ones are there at once.
        point_at(&mut bench, "Mara Lind,");
        bench.click("Red heart");
        assert_eq!(pressed(&bench), wish("c", "❤️", true));
        settle(&mut bench);
        assert!(bench.has("Red heart, 1: you"));
        bench.state.reactions.forget("c");
        // Every other one is in the panel, which one choice closes.
        point_at(&mut bench, "Mara Lind,");
        bench.click("Add reaction");
        settle(&mut bench);
        assert_eq!(bench.focused(), "Search emoji");
        bench.write("birthday");
        settle(&mut bench);
        bench.key(Key::Enter);
        assert_eq!(pressed(&bench), wish("c", "🎂", true));
        settle(&mut bench);
        assert!(!bench.has("Search emoji"));
        assert!(bench.has("Birthday cake, 1: you"));
    }

    #[test]
    fn the_keyboard_stays_at_a_message_whose_only_reaction_is_taken_back() {
        let both: &[(&str, &[&str])] = &[("👍", &["me"]), ("❤️", &["me", DAN])];
        let mut c = three();
        react(&mut c, 2, both);
        let mut bench = bench(PAGE, c);
        // Somebody else has this one too, so it stays.
        go_to(&mut bench, "Mara Lind,");
        press(&mut bench, "Red heart, 2: you and Dan");
        assert_eq!(bench.focused(), "Red heart, 1: Dan");
        // The other one is there until the server knows, so a second press hits it.
        press(&mut bench, "Thumbs up, 1: you");
        assert_eq!(bench.focused(), "Thumbs up, 0");
        react(&mut bench.state, 2, &[("❤️", &[DAN])]);
        bench.state.reactions.forget("c");
        bench.wait(1.0);
        settle(&mut bench);
        assert!(
            !bench
                .names()
                .iter()
                .any(|name| name.starts_with("Thumbs up, "))
        );
        let at = bench.focused();
        assert!(at.starts_with("Mara Lind,"), "{at}");
        // The mouse leaves the keyboard alone.
        react(&mut bench.state, 2, both);
        bench.click("Message #chat");
        bench.click("Thumbs up, 1: you");
        react(&mut bench.state, 2, &[("❤️", &[DAN])]);
        bench.state.reactions.forget("c");
        bench.wait(1.0);
        settle(&mut bench);
        assert_eq!(bench.focused(), "");
        // One that goes away by itself does not hand its focus to the next one either.
        react(&mut bench.state, 2, both);
        go_to(&mut bench, "Mara Lind,");
        bench.focus("Thumbs up, 1: you");
        assert_eq!(bench.focused(), "Thumbs up, 1: you");
        react(&mut bench.state, 2, &both[1..]);
        settle(&mut bench);
        assert!(bench.has("Red heart, 2: you and Dan"));
        assert!(bench.focused().starts_with("Mara Lind,"));
    }

    #[test]
    fn a_second_press_on_your_only_reaction_hits_the_same_one() {
        for (reactions, left) in [
            // Another one would come under the pointer, or the button after the last one.
            (&[("👍", &["me"][..]), ("❤️", &[MARA])][..], 1..),
            (&[("❤️", &[MARA][..]), ("👍", &["me"])], 0..),
        ] {
            let mut c = three();
            react(&mut c, 2, reactions);
            let mut bench = bench(PAGE, c);
            let at = bench.get("Thumbs up, 1: you").rect.center();
            bench.click_at(at);
            let rest = &[("❤️", &[MARA][..])];
            assert_eq!(rest, &reactions[left][..1]);
            // The server is quick.
            react(&mut bench.state, 2, rest);
            bench.state.reactions.forget("c");
            settle(&mut bench);
            bench.click_at(at);
            assert_eq!(pressed(&bench), wish("c", "👍", true));
            settle(&mut bench);
            assert!(!bench.has("Search emoji"));
            // Without another press it goes a moment later.
            bench.click_at(at);
            bench.state.reactions.forget("c");
            settle(&mut bench);
            assert!(bench.has("Thumbs up, 0"));
            bench.wait(1.0);
            settle(&mut bench);
            assert!(!bench.has("Thumbs up, 0") && bench.has("Red heart, 1: Mara Lind"));
        }
    }

    #[test]
    fn a_reaction_that_arrived_although_the_answer_got_lost_is_no_failure() {
        let mut c = three();
        react(&mut c, 2, &[]);
        let mut bench = bench(PAGE, c);
        let now = Instant::now();
        bench
            .state
            .reactions
            .press(wish("c", "🎂", true), false, None);
        let request = bench.state.chosen().unwrap();
        begin(&mut bench.state, request).unwrap();
        bench.state.lost(now);
        settle(&mut bench);
        bench.text("Your reaction wasn't saved. The server didn't answer.");
        // The next connection brings the page, first without it and then with it.
        for there in [false, true] {
            let mut messages = page(&mut bench.state).messages.clone();
            if there {
                messages[2].emoji_reactions = Some(vec![by("🎂", &["me"])]);
            }
            begin(&mut bench.state, Request::Refresh(None)).unwrap();
            let read = answer(None, |own| *own = messages);
            bench.state.finish(read, now);
            settle(&mut bench);
            assert_eq!(bench.has("Try again"), !there);
            assert_eq!(bench.has("Birthday cake, 1: you"), there);
        }
    }

    #[test]
    fn the_same_reaction_to_another_message_is_announced_again() {
        let mut c = three();
        for at in 0..3 {
            react(&mut c, at, &[]);
        }
        let mut bench = bench(PAGE, c);
        let said = |bench: &Bench<Conversation>| {
            let said = bench.seen().filter(|seen| seen.name == "Thumbs up added");
            said.map(|seen| seen.id).collect::<Vec<_>>()
        };
        let mut before = vec![];
        for author in ["Dan,", "Mara Lind,"] {
            point_at(&mut bench, author);
            bench.click("Thumbs up");
            settle(&mut bench);
            // A screen reader tells what is new, and not the same words in the same place.
            let now = said(&bench);
            assert!(now.len() == 1 && now != before);
            before = now;
        }
        // It is over then, and not a line of the conversation.
        bench.wait(5.0);
        assert!(said(&bench).is_empty());
    }

    #[test]
    fn twenty_reactions_stay_in_the_column_and_there_is_no_room_for_another() {
        let categories = emoji::categories().iter();
        let some = categories.flat_map(|category| category.emoji.iter().map(|emoji| emoji.text));
        let some: Vec<(&str, &[&str])> = some.take(20).map(|emoji| (emoji, &[DAN][..])).collect();
        let mut c = three();
        react(&mut c, 2, &some);
        let mut bench = bench(PAGE, c);
        let column = row(&bench, "Mara Lind,");
        let chips: Vec<_> = bench
            .seen()
            .filter(|seen| seen.name.ends_with(", 1: Dan"))
            .collect();
        assert_eq!(chips.len(), 20);
        assert!(chips.iter().all(|chip| column.contains_rect(chip.rect)));
        let first = chips[0].rect;
        assert!(chips[19].rect.top() > first.bottom());
        // It says so instead of what it would do.
        bench.point_at(first.center());
        settle(&mut bench);
        assert!(!bench.has("Add reaction"));
        let full = |seen: &&Seen| seen.name == super::super::reactions::TOO_MANY;
        assert!(bench.seen().filter(full).all(|add| !add.enabled));
        assert_eq!(bench.seen().filter(full).count(), 2);
        let quick = format!("Red heart. {}", super::super::reactions::TOO_MANY);
        assert!(!bench.get(&quick).enabled);
        // Those that are there can still be joined.
        bench.click_at(first.center());
        assert_eq!(pressed(&bench), wish("c", some[0].0, true));
    }

    #[test]
    fn a_refused_reaction_goes_back_and_its_message_says_why() {
        let mut c = three();
        react(&mut c, 2, &[]);
        let mut bench = bench(PAGE, c);
        for (error, why, again) in [
            (GroupError::Unavailable, "The server didn't answer.", true),
            (
                GroupError::LimitReached,
                "20 different reactions are the most.",
                false,
            ),
        ] {
            let heart = wish("c", "❤️", true);
            bench.state.reactions.press(heart.clone(), false, None);
            settle(&mut bench);
            assert!(bench.has("Red heart, 1: you"));
            let request = bench.state.chosen().unwrap();
            begin(&mut bench.state, request).unwrap();
            bench.state.finish(Err(error), Instant::now());
            settle(&mut bench);
            assert!(!bench.has("Red heart, 1: you"));
            bench.text(&format!("Your reaction wasn't saved. {why}"));
            assert_eq!(bench.has("Try again"), again);
            if again {
                bench.click("Try again");
                settle(&mut bench);
                assert_eq!(pressed(&bench), heart);
                assert!(bench.has("Red heart, 1: you") && !bench.has("Try again"));
                bench.state.reactions.forget("c");
            } else {
                go_to(&mut bench, "Mara Lind,");
                press(&mut bench, "OK");
                assert!(!bench.has("OK"));
                // The keyboard is where it was.
                assert!(bench.focused().starts_with("Mara Lind,"));
            }
        }
    }

    #[test]
    fn an_older_server_offers_five_reactions_and_none_that_it_does_not_know() {
        let count = clarity_protocol::ReactionCount {
            reaction: clarity_protocol::Reaction::Like,
            count: 2,
            mine: true,
        };
        let mut c = three();
        page(&mut c).messages[0].reactions = Some(vec![count]);
        let mut bench = bench(PAGE, c);
        assert!(bench.has("Thumbs up, 2: you and 1 other"));
        point_at(&mut bench, "Mara Lind,");
        bench.click("Add reaction");
        settle(&mut bench);
        assert!(!bench.has("Search emoji"));
        for emoji in [
            "Thumbs up",
            "Red heart",
            "Party popper",
            "Face with open mouth",
        ] {
            assert!(bench.has(emoji), "{emoji}");
        }
        assert!(!bench.has("Birthday cake"));
        bench.click("Party popper");
        assert_eq!(pressed(&bench), wish("c", "🎉", true));
        settle(&mut bench);
        assert!(!bench.has("Face with open mouth"));
        // Another choice takes its place.
        point_at(&mut bench, "Mara Lind,");
        bench.click("Red heart");
        settle(&mut bench);
        assert!(bench.has("Red heart, 1: you") && !bench.has("Party popper, 1: you"));
        assert_eq!(pressed(&bench), wish("c", "❤️", true));
    }

    #[test]
    fn what_is_typed_for_a_message_that_was_deleted_goes_nowhere() {
        let mut c = three();
        react(&mut c, 2, &[]);
        let mut bench = bench(PAGE, c);
        point_at(&mut bench, "Mara Lind,");
        bench.click("Add reaction");
        settle(&mut bench);
        bench.write("bir");
        page(&mut bench.state).messages.remove(2);
        settle(&mut bench);
        bench.text("This message was deleted.");
        bench.step(vec![Event::Text("thday".into())]);
        bench.key(Key::Enter);
        settle(&mut bench);
        assert!(bench.state.draft.is_empty());
        assert!(bench.state.reactions.next().is_none());
        // The first one empties the search.
        for _ in 0..2 {
            bench.key(Key::Escape);
            settle(&mut bench);
        }
        assert!(!bench.has("This message was deleted."));
    }

    #[test]
    fn replying_puts_the_cursor_in_the_message_box_and_escape_takes_the_reply_back() {
        let mut bench = bench(PAGE, three());
        point_at(&mut bench, "Dan,");
        bench.click("Reply");
        settle(&mut bench);
        assert_eq!(bench.focused(), "Message #chat");
        bench.text("Replying to Dan: who is in");
        bench.write("me too");
        assert_eq!(bench.state.draft, "me too");
        assert!(bench.state.escape());
        settle(&mut bench);
        assert!(!bench.has("Cancel reply"));
        assert_eq!(bench.focused(), "Message #chat");
        assert_eq!(bench.state.draft, "me too");
    }

    #[test]
    fn an_edit_starts_from_the_menu_and_enter_saves_it() {
        let mut bench = bench(PAGE, three());
        let place = row(&bench, "Me,").center();
        bench.press_at(place, egui::PointerButton::Secondary);
        settle(&mut bench);
        bench.click("Edit");
        settle(&mut bench);
        assert_eq!(bench.focused(), "Edit message");
        // The cursor is behind the text, where one goes on.
        bench.write(", twice");
        // Its buttons are in reach, although Tab stops at another message otherwise.
        for button in ["Save", "Cancel"] {
            bench.key(Key::Tab);
            bench.step(vec![]);
            assert_eq!(bench.focused(), button);
        }
        assert_eq!(before(&mut bench, 2), ["Save", "Edit message"]);
        bench.key(Key::Enter);
        let Some(apply @ Request::Apply(_)) = bench.state.asked.take() else {
            panic!("nothing was saved")
        };
        assert!(matches!(
            begin(&mut bench.state, apply),
            Some(GroupCommand::EditMessage { message_id, body, .. })
                if message_id == "b" && body == "count me in, twice"
        ));
        settle(&mut bench);
        // The new text shows while it is on its way, and the cursor is back in the message box.
        bench.text("count me in, twice");
        assert_eq!(bench.focused(), "Message #chat");
    }

    #[test]
    fn nobody_can_change_what_others_wrote() {
        let mut bench = bench(PAGE, three());
        let place = row(&bench, "Dan,").center();
        bench.press_at(place, egui::PointerButton::Secondary);
        settle(&mut bench);
        assert!(bench.has("Reply") && bench.has("Copy text"));
        assert!(!bench.has("Edit") && !bench.has("Delete"));
        bench.click("Copy text");
        assert_eq!(bench.copied(), Some("who is in"));
    }

    #[test]
    fn deleting_asks_first() {
        let mut bench = bench(PAGE, three());
        let mine = row(&bench, "Me,");
        bench.press_at(mine.center(), egui::PointerButton::Secondary);
        settle(&mut bench);
        bench.click("Delete");
        settle(&mut bench);
        assert!(bench.has("Delete this message?") && bench.state.asked.is_none());
        // The message in question stays marked.
        let tools = bench.get("More actions").rect;
        assert!((tools.center().y - mine.top()).abs() < 20.0);
        bench.click("Cancel");
        settle(&mut bench);
        assert!(bench.state.change.idle() && bench.state.asked.is_none());

        // With the keyboard, the same leads back to where it began.
        assert!(back_to_message(&mut bench).starts_with("Mara Lind,"));
        bench.key(Key::ArrowUp);
        settle(&mut bench);
        press(&mut bench, "More actions");
        press(&mut bench, "Delete");
        assert_eq!(bench.focused(), "Cancel");
        bench.key(Key::Escape);
        settle(&mut bench);
        assert!(bench.state.change.idle() && bench.state.asked.is_none());
        assert_eq!(bench.focused(), "More actions");

        point_at(&mut bench, "Me,");
        bench.click("More actions");
        settle(&mut bench);
        bench.click("Delete");
        settle(&mut bench);
        bench.click("Delete");
        let apply = bench.state.asked.take().expect("a deletion");
        assert!(matches!(
            begin(&mut bench.state, apply),
            Some(GroupCommand::DeleteMessage { message_id, .. }) if message_id == "b"
        ));
        settle(&mut bench);
        assert_eq!(bench.focused(), "Message #chat");
    }

    #[test]
    fn a_second_enter_after_a_deletion_does_not_send_the_unfinished_text() {
        let mut c = three();
        c.draft = "half a sent".into();
        let mut bench = bench(PAGE, c);
        settle(&mut bench);
        back_to_message(&mut bench);
        bench.key(Key::ArrowUp);
        settle(&mut bench);
        press(&mut bench, "More actions");
        press(&mut bench, "Delete");
        bench.focus("Delete");
        bench.key(Key::Enter);
        let apply = bench.state.asked.take().expect("a deletion");
        begin(&mut bench.state, apply);
        for _ in 0..3 {
            bench.key(Key::Enter);
        }
        assert_eq!(bench.focused(), "Message #chat");
        assert!(
            bench.state.outbox.is_empty(),
            "{:?}",
            bench.state.outbox[0].body
        );
    }

    #[test]
    fn an_open_editor_keeps_the_cursor_when_rows_above_it_move() {
        let mut c = open();
        page(&mut c).messages[0].author = "me".into();
        let mut bench = bench(vec2(900.0, 700.0), c);
        point_at(&mut bench, "Me,");
        bench.click("More actions");
        settle(&mut bench);
        bench.click("Edit");
        settle(&mut bench);
        bench.write(" there");
        let top = |bench: &Bench<Conversation>| bench.text("hello there").top();
        let before = top(&bench);
        // The rest of the history arrives above it.
        let c = &mut bench.state;
        begin(c, Request::Read(Some("old".into()))).unwrap();
        let earlier = answer(None, |messages| {
            messages[0].id = "earlier".into();
            messages[0].body = "one\ntwo\nthree".into();
        });
        c.finish(earlier, Instant::now());
        bench.step(vec![]);
        bench.step(vec![]);
        assert!(bench.text("one\ntwo\nthree").bottom() < top(&bench));
        // The reader stays where they are, and so does the field.
        assert!((top(&bench) - before).abs() < 1.0);
        bench.write(", all");
        assert!(matches!(
            &bench.state.change,
            Change::Editing { body, .. } if body == "hello there, all"
        ));
    }

    #[test]
    fn a_failed_message_stays_below_the_history_with_a_way_out() {
        let mut c = open();
        c.draft = "lost words".into();
        post(&mut c);
        let mut bench = bench(PAGE, c);
        assert!(bench.text("lost words").top() > bench.text("hello").bottom());
        assert!(
            bench
                .names()
                .iter()
                .any(|name| name.contains(", sending: lost words"))
        );
        bench
            .state
            .finish(Err(GroupError::RateLimited), Instant::now());
        settle(&mut bench);
        assert!(
            bench
                .names()
                .iter()
                .any(|name| name.contains(", not sent: lost words"))
        );
        let back = before(&mut bench, 2);
        assert!(back[1].ends_with(", not sent: lost words"), "{back:?}");
        assert_eq!(after(&mut bench, 4)[1..], ["Try again", "Edit", "Discard"]);
        bench.click("Edit");
        settle(&mut bench);
        let c = &bench.state;
        assert!(c.draft == "lost words" && c.outbox.is_empty());
        assert_eq!(bench.focused(), "Message #chat");
    }

    #[test]
    fn a_message_says_that_it_is_being_sent_only_when_that_takes_long() {
        let mut c = open();
        c.draft = "hi".into();
        post(&mut c);
        // This computer may be slow itself.
        c.outbox[0].since += 100 * SLOW;
        let mut bench = bench(PAGE, c);
        assert!(!bench.has("Sending…"));
        bench.state.outbox[0].since -= 101 * SLOW;
        bench.step(vec![]);
        assert!(bench.has("Sending…"));
    }

    #[test]
    fn a_mention_shows_a_name_wherever_the_message_appears() {
        let mut c = open();
        c.draft = format!("thanks @{DAN}");
        post(&mut c);
        let message = &mut page(&mut c).messages[0];
        message.author = DAN.into();
        message.body = format!("ask @{DAN}");
        message.reply = Some(ReplyPreview::Visible {
            author: DAN.into(),
            excerpt: format!("or @{DAN}"),
        });
        let message = message.clone();
        c.reply.select(&message);
        c.draft = format!("and @{DAN}, too");
        let bench = bench(PAGE, c);
        for line in [
            "ask @Dan",
            "In reply to Dan: or @Dan",
            "Replying to Dan: ask @Dan",
            "thanks @Dan",
            "and @Dan, too",
        ] {
            bench.text(line);
        }
        let texts = bench.texts();
        assert!(!texts.iter().any(|(text, ..)| text.contains(DAN)));
        assert!(!bench.names().iter().any(|name| name.contains(DAN)));
    }

    const PAGES: [&str; 2] = ["https://a.example/one", "https://a.example/two"];

    #[test]
    fn tab_leads_to_the_links_of_the_message_where_it_stops() {
        let mut c = open();
        let both = PAGES.join(" or ");
        said(
            &mut c,
            &[("a", DAN, "https://a.example/other"), ("b", MARA, &both)],
        );
        c.cursor = Cursor::Composer;
        let mut bench = bench(PAGE, c);
        settle(&mut bench);
        assert!(before(&mut bench, 2)[1].starts_with("Mara Lind,"));
        // The tools that show on hover come after what the message says.
        assert_eq!(
            after(&mut bench, 4),
            ["Profile of Mara Lind", PAGES[0], PAGES[1], "Thumbs up"]
        );
        before(&mut bench, 2);
        assert_eq!(bench.focused(), PAGES[0]);
        bench.key(Key::Enter);
        settle(&mut bench);
        assert_eq!(bench.opened(), [PAGES[0]]);
        // That was for the link alone, and not for the message around it.
        assert!(!bench.has("Copy text"));
        assert_eq!(bench.focused(), PAGES[0]);
    }

    #[test]
    fn the_arrows_go_on_to_the_next_message_from_anything_in_one() {
        let mut c = open();
        let all = format!(
            "{} https://clarity.example/r/abc#key https://media.gifsnap.com/gifs/1.gif",
            PAGES[0]
        );
        let bodies = ["one", &all, PAGES[1], "four"];
        said(
            &mut c,
            &[
                ("a", DAN, bodies[0]),
                ("b", MARA, bodies[1]),
                ("c", DAN, bodies[2]),
                ("d", "me", bodies[3]),
            ],
        );
        let message = &mut page(&mut c).messages[1];
        message.reply = Some(ReplyPreview::Visible {
            author: DAN.into(),
            excerpt: "one".into(),
        });
        message.emoji_reactions = Some(vec![EmojiReaction {
            emoji: "👍".into(),
            by: vec![DAN.into()],
        }]);
        c.cursor = Cursor::Composer;
        let mut bench = bench(PAGE, c);
        settle(&mut bench);
        back_to_message(&mut bench);
        let press = |bench: &mut Bench<Conversation>, key: Key| {
            bench.key(key);
            bench.step(vec![]);
            bench.focused().to_owned()
        };
        // egui looks for the next one also among all that ever took the focus.
        assert!(press(&mut bench, Key::Home).ends_with(bodies[0]));
        let message = press(&mut bench, Key::ArrowDown);
        let tabs = std::iter::repeat_with(|| press(&mut bench, Key::Tab));
        let stops: Vec<_> = tabs
            .take(30)
            .take_while(|stop| stop != "Attach a file")
            .collect();
        let own = [
            "In reply to Dan: one",
            "Profile of Mara Lind",
            PAGES[0],
            "Join room",
            "Open GIF",
            "Thumbs up, 1: Dan",
        ];
        assert_eq!(stops[..6], own);
        let end = ["Add reaction", "Reply", "More actions"];
        assert_eq!(stops[stops.len() - 3..], end, "{stops:?}");
        for stop in &stops {
            for (key, there, back) in [
                (Key::ArrowUp, bodies[0], Key::ArrowDown),
                (Key::ArrowDown, bodies[2], Key::ArrowUp),
                (Key::Home, bodies[0], Key::ArrowDown),
            ] {
                go_to(&mut bench, &message);
                let mut on = (0..stops.len()).flat_map(|_| after(&mut bench, 1));
                assert!(on.any(|now| now == *stop), "Tab leads to {stop:?}");
                let now = press(&mut bench, key);
                assert!(now.ends_with(there), "{key:?} on {stop:?} leads to {now:?}");
                assert_eq!(press(&mut bench, back), message);
            }
        }
        // What opens above the messages has the arrows to itself, also at its edge.
        go_to(&mut bench, &message);
        let mut on = (0..stops.len()).flat_map(|_| after(&mut bench, 1));
        assert!(on.any(|now| now == "More actions"));
        for (key, there) in [
            (Key::Enter, "Thumbs up"),
            (Key::ArrowUp, "Copy link"),
            (Key::ArrowDown, "Thumbs up"),
            // The emoji are one line. The hint with their name is not in the way of the next one.
            (Key::ArrowDown, "Reply"),
            (Key::ArrowUp, "Thumbs up"),
            (Key::ArrowRight, "Red heart"),
        ] {
            assert_eq!(press(&mut bench, key), there, "{key:?}");
        }
        bench.step(vec![]);
        let hint = bench.text("Red heart");
        assert!(hint.bottom() < bench.text("Reply").top() - 32.0);
        press(&mut bench, Key::Escape);
        assert_eq!(bench.focused(), "More actions");
        assert!(press(&mut bench, Key::End).ends_with(bodies[3]));
    }

    #[test]
    fn up_leads_from_the_message_box_to_a_message_that_tab_passes_by() {
        // egui takes the last message for the nearest, or a link in it when the message is tall.
        let tall = format!("{}https://a.io{}", "line\n".repeat(20), "\nline".repeat(4));
        for body in ["same here", &tall] {
            let mut c = three();
            page(&mut c).messages[2].body = body.into();
            let mut bench = bench(PAGE, c);
            settle(&mut bench);
            back_to_message(&mut bench);
            bench.key(Key::Home);
            settle(&mut bench);
            assert!(bench.focused().starts_with("Dan"));
            bench.focus("Attach a file");
            settle(&mut bench);
            for there in ["Mara Lind,", "Me,"] {
                bench.key(Key::ArrowUp);
                settle(&mut bench);
                let now = bench.focused();
                assert!(now.starts_with(there), "{now:?} instead of {there:?}");
            }
        }
    }

    #[test]
    fn the_arrows_stay_in_a_message_that_is_being_edited() {
        let mut bench = bench(PAGE, three());
        point_at(&mut bench, "Me,");
        bench.click("More actions");
        settle(&mut bench);
        bench.click("Edit");
        settle(&mut bench);
        let field = bench.focused().to_owned();
        for key in [Key::ArrowUp, Key::ArrowDown, Key::Home, Key::End] {
            bench.key(key);
            settle(&mut bench);
            assert_eq!(bench.focused(), field, "{key:?}");
        }
    }

    #[test]
    fn up_leads_from_a_message_that_was_not_sent_back_to_the_others() {
        let mut c = three();
        c.draft = format!("see {}", PAGES[0]);
        post(&mut c);
        let mut bench = bench(PAGE, c);
        let failed = Err(GroupError::RateLimited);
        bench.state.finish(failed, Instant::now());
        settle(&mut bench);
        for stop in [PAGES[0], "Try again", "Edit", "Discard"] {
            for (key, there) in [
                (Key::ArrowDown, stop),
                (Key::End, stop),
                (Key::ArrowUp, "Mara Lind,"),
            ] {
                go_to(&mut bench, ", not sent");
                let mut on = (0..5).flat_map(|_| after(&mut bench, 1));
                assert!(on.any(|now| now == stop), "Tab leads to {stop:?}");
                bench.key(key);
                bench.step(vec![]);
                let now = bench.focused();
                assert!(
                    now.starts_with(there),
                    "{key:?} on {stop:?} leads to {now:?}"
                );
            }
        }
    }

    #[test]
    fn the_menu_of_a_link_has_what_can_be_done_with_its_message() {
        let mut c = open();
        said(&mut c, &[("a", DAN, &format!("see {}", PAGES[0]))]);
        let mut bench = bench(PAGE, c);
        let link = bench.get(PAGES[0]).rect;
        bench.press_at(
            link.left_center() - vec2(10.0, 0.0),
            egui::PointerButton::Secondary,
        );
        settle(&mut bench);
        assert!(bench.has("Copy text") && !bench.has("Copy link"));
        bench.key(Key::Escape);
        settle(&mut bench);
        bench.press_at(link.center(), egui::PointerButton::Secondary);
        settle(&mut bench);
        // The toolbar has the others too.
        let quick = bench.seen().filter(|seen| seen.name == "Red heart").last();
        let menu = [
            bench.get("Copy link").rect,
            quick.expect("the first row").rect,
            bench.get("Copy text").rect,
        ];
        assert!(menu.is_sorted_by(|above, below| above.bottom() <= below.top()));
        bench.click("Copy link");
        settle(&mut bench);
        assert_eq!(bench.copied(), Some(PAGES[0]));
        bench.press_at(link.center(), egui::PointerButton::Secondary);
        settle(&mut bench);
        let reply = bench.get_as(accesskit::Role::MenuItem, "Reply").rect;
        bench.click_at(reply.center());
        settle(&mut bench);
        assert!(bench.has("Cancel reply"), "{:?}", bench.names());
        assert!(bench.opened().is_empty());
    }

    #[test]
    fn a_message_that_was_not_sent_has_links_as_well() {
        let mut c = open();
        c.draft = PAGES.join(" ");
        post(&mut c);
        let mut bench = bench(PAGE, c);
        bench.click(PAGES[0]);
        assert_eq!(bench.opened(), [PAGES[0]]);
        bench.press_at(
            bench.get(PAGES[1]).rect.center(),
            egui::PointerButton::Secondary,
        );
        settle(&mut bench);
        // Nobody can answer it yet.
        assert!(!bench.has("Copy text"));
        bench.click("Copy link");
        assert_eq!(bench.copied(), Some(PAGES[1]));
        let failed = Err(GroupError::RateLimited);
        bench.state.finish(failed, Instant::now());
        settle(&mut bench);
        bench.focus("Message #chat");
        before(&mut bench, 2);
        let stops = [PAGES[0], PAGES[1], "Try again", "Edit", "Discard"];
        assert_eq!(after(&mut bench, 6)[1..], stops);
    }

    #[test]
    fn a_colon_and_two_letters_offer_emoji_by_their_names() {
        let used = |bench: &mut Bench<Conversation>| std::mem::take(&mut bench.state.keeps);
        let mut c = three();
        c.cursor = Cursor::Composer;
        let mut bench = bench(PAGE, c);
        bench.write("hey :h");
        bench.step(vec![]);
        assert!(!bench.has("Emoji"));
        bench.write("eart");
        bench.step(vec![]);
        let list = bench.get_as(accesskit::Role::ListBox, "Emoji").rect;
        assert!(list.bottom() < bench.get("Message #chat").rect.top());
        assert_eq!(bench.get("Red heart").on, Some(true));
        // It has the keys, and typing goes on in the field.
        bench.key(Key::ArrowDown);
        assert_eq!(bench.active(), "Heart with arrow");
        bench.key(Key::ArrowUp);
        assert_eq!(bench.active(), "Red heart");
        assert_eq!(bench.focused(), "Message #chat");
        bench.key(Key::Enter);
        settle(&mut bench);
        assert_eq!(bench.state.draft, "hey ❤️ ");
        assert!(bench.state.outbox.is_empty() && !bench.has("Emoji"));
        assert_eq!(used(&mut bench), [Keep::Used("❤️")]);
        bench.write("and :thumbs");
        bench.step(vec![]);
        bench.click("Thumbs up");
        settle(&mut bench);
        assert_eq!(bench.state.draft, "hey ❤️ and 👍 ");
        assert_eq!(bench.focused(), "Message #chat");
        assert_eq!(used(&mut bench), [Keep::Used("👍")]);
        // Esc closes it for this word, and Enter sends again.
        bench.write(":smi");
        bench.step(vec![]);
        assert!(bench.has("Emoji") && bench.state.escape());
        bench.write("le");
        bench.step(vec![]);
        assert!(!bench.has("Emoji"));
        bench.key(Key::Enter);
        assert_eq!(bench.state.outbox[0].body, "hey ❤️ and 👍 :smile");
    }

    #[test]
    fn a_word_between_two_colons_becomes_its_emoji() {
        let mut c = three();
        c.cursor = Cursor::Composer;
        let mut bench = bench(PAGE, c);
        for letter in ["so ", ":", "j", "o", "y", ":"] {
            bench.write(letter);
        }
        assert_eq!(bench.state.draft, "so 😂");
        assert_eq!(bench.state.keeps, [Keep::Used("😂")]);
        bench.write("! at 10:30: http://a.example/:joy:");
        settle(&mut bench);
        assert_eq!(bench.state.draft, "so 😂! at 10:30: http://a.example/:joy:");
        // What was copied stays what it is.
        bench.step(vec![Event::Paste(" :joy:".into())]);
        assert!(bench.state.draft.ends_with(" :joy:"));
    }

    #[test]
    fn up_in_the_empty_box_edits_your_last_message() {
        let up = |bench: &mut Bench<Conversation>| {
            bench.key(Key::ArrowUp);
            settle(bench);
        };
        let mut c = three();
        c.cursor = Cursor::Composer;
        let mut bench = bench(PAGE, c);
        bench.write("a");
        up(&mut bench);
        assert_eq!(bench.focused(), "Message #chat");
        // Up went to the start of the text.
        bench.key(Key::Delete);
        up(&mut bench);
        assert_eq!(bench.focused(), "Edit message");
        bench.write("!");
        // It goes on with an open edit, wherever the cursor was meanwhile.
        bench.focus("Message #chat");
        bench.step(vec![]);
        up(&mut bench);
        assert_eq!(bench.focused(), "Edit message");
        bench.write("!");
        bench.key(Key::Enter);
        settle(&mut bench);
        assert_eq!(bench.focused(), "Message #chat");
        let Some(apply) = bench.state.asked.take() else {
            panic!("nothing was saved")
        };
        assert!(matches!(
            begin(&mut bench.state, apply),
            Some(GroupCommand::EditMessage { message_id, body, .. })
                if message_id == "b" && body == "count me in!!"
        ));

        // One on its way is the last one, and nobody can edit it yet.
        let mut c = three();
        c.cursor = Cursor::Composer;
        c.draft = "last".into();
        post(&mut c);
        let mut bench = self::bench(PAGE, c);
        up(&mut bench);
        assert!(bench.state.change.idle());
        assert_eq!(bench.focused(), "Message #chat");
        // Nor is there one among results, or where only others wrote.
        let mut c = three();
        c.cursor = Cursor::Composer;
        page(&mut c).messages.remove(1);
        let mut bench = self::bench(PAGE, c);
        up(&mut bench);
        assert!(bench.state.change.idle());
        assert_eq!(bench.focused(), "Message #chat");
    }

    #[test]
    fn typing_an_at_sign_offers_people_and_the_server_gets_their_code() {
        let mut c = three();
        c.cursor = Cursor::Composer;
        let mut bench = bench(PAGE, c);
        bench.write("hey @");
        bench.step(vec![]);
        assert!(bench.has("Dan") && bench.has("Mara Lind") && !bench.has("Me"));
        bench.write("mar");
        bench.step(vec![]);
        assert!(!bench.has("Dan"));
        // Enter picks here, and sends only once the list is closed.
        bench.key(Key::Enter);
        bench.step(vec![]);
        assert_eq!(bench.state.draft, format!("hey @{MARA} "));
        assert!(!bench.has("Mara Lind") && bench.state.outbox.is_empty());
        bench.write("look");
        bench.text("hey @Mara Lind look");
        bench.key(Key::Enter);
        assert_eq!(bench.state.outbox[0].body, format!("hey @{MARA} look"));
        // Esc closes the list and nothing else.
        bench.write("@");
        bench.step(vec![]);
        assert!(bench.has("Dan"));
        assert!(bench.state.escape());
        settle(&mut bench);
        assert!(!bench.has("Dan") && bench.state.draft == "@");
        assert_eq!(bench.focused(), "Message #chat");
    }

    /// Windows can tell of the last keys and of another window in one frame.
    #[test]
    fn keys_pressed_right_before_another_window_comes_to_the_front_still_count() {
        let mut c = three();
        c.cursor = Cursor::Composer;
        let mut bench = bench(PAGE, c);
        bench.write("see you");
        bench.in_front = false;
        bench.key(Key::Enter);
        assert_eq!(bench.state.outbox[0].body, "see you");
        assert_eq!(bench.state.draft, "");
    }

    #[test]
    fn the_people_on_offer_are_still_there_when_the_user_comes_back_to_the_window() {
        let mut c = three();
        c.cursor = Cursor::Composer;
        let mut bench = bench(PAGE, c);
        bench.write("@d");
        bench.step(vec![]);
        bench.in_front = false;
        settle(&mut bench);
        bench.in_front = true;
        settle(&mut bench);
        assert!(bench.has("Dan"));
        bench.key(Key::Enter);
        assert_eq!(bench.state.draft, format!("@{DAN} "));
        // A click on something else closes the list for good, without a name.
        bench.write("@");
        bench.step(vec![]);
        bench.click_at(row(&bench, "Dan,").right_center() - vec2(200.0, 0.0));
        settle(&mut bench);
        assert!(!bench.has("Mara Lind") && bench.state.draft == format!("@{DAN} @"));
    }

    #[test]
    fn enter_sends_when_the_last_person_on_offer_has_just_left() {
        let enter = Event::Key {
            key: Key::Enter,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        };
        let mut glance = Glance::new(3, false);
        glance.c.cursor = Cursor::Composer;
        glance.frame(vec![Event::Text("@mar".into())]);
        glance.frame(vec![]);
        assert!(glance.c.picking.is_open());
        glance.group.members.retain(|member| member.code != MARA);
        glance.frame(vec![enter]);
        assert_eq!(glance.c.outbox[0].body, "@mar");
    }

    /// BUGS.md, D8.
    #[test]
    fn a_text_that_is_too_long_stays_in_the_message_box_and_says_so() {
        let mut c = open();
        c.cursor = Cursor::Composer;
        let mut bench = bench(PAGE, c);
        let long = "a".repeat(super::super::MAX_MESSAGE_BYTES + 2);
        bench.write(&long);
        bench.key(Key::Enter);
        assert!(bench.state.draft == long && bench.state.outbox.is_empty());
        bench.step(vec![]);
        assert!(bench.has("Too long by 2. Shorten it to send it."));
        assert!(!bench.has("Send"));
        bench.key(Key::Backspace);
        bench.key(Key::Backspace);
        bench.step(vec![]);
        assert!(bench.has("Send"));
        bench.key(Key::Enter);
        assert_eq!(bench.state.outbox[0].body.len(), long.len() - 2);
        assert!(bench.state.draft.is_empty());
    }

    /// The server counts the code, and the field shows the name.
    #[test]
    fn the_limit_counts_what_the_server_gets() {
        let room = super::super::MAX_MESSAGE_BYTES - DAN.len() - 1;
        for (words, fits) in [(room, true), (room + 1, false)] {
            let mut c = open();
            c.draft = format!("{}@{DAN}", "a ".repeat(room)[..words - 1].to_owned() + " ");
            let bench = bench(PAGE, c);
            assert_eq!(bench.has("Send"), fits);
        }
    }

    #[test]
    fn an_edit_that_is_too_long_stays_open() {
        let mut c = three();
        let message = page(&mut c).messages[1].clone();
        let long = "a".repeat(super::super::MAX_MESSAGE_BYTES + 1);
        c.change = Change::editing(&message, &long);
        c.cursor = Cursor::Edit;
        let mut bench = bench(PAGE, c);
        settle(&mut bench);
        bench.key(Key::Enter);
        assert!(bench.state.asked.is_none());
        assert!(matches!(&bench.state.change, Change::Editing { body, .. } if *body == long));
        assert!(bench.has("Too long by 1. Shorten it to save it."));
        assert!(!bench.get("Save").enabled);
    }

    #[test]
    fn a_failed_read_leaves_the_history_on_screen_and_an_edit_open() {
        let mut c = open();
        let message = page(&mut c).messages[0].clone();
        c.change = Change::editing(&message, "half done");
        begin(&mut c, Request::Search("hi".into(), None)).unwrap();
        c.finish(Err(GroupError::RateLimited), Instant::now());
        let mut bench = bench(PAGE, c);
        bench.text("half done");
        assert!(bench.has("Edit message") && !bench.state.change.idle());
        bench.click("Try again");
        let again = Request::Search("hi".into(), None);
        assert!(bench.state.asked.take() == Some(again));
    }

    #[test]
    fn a_failed_read_says_what_is_missing() {
        let shown = |c: Conversation| bench(PAGE, c).names().join("\n");
        let failed = |c: &mut Conversation, request: Request, error: GroupError| {
            begin(c, request).unwrap();
            c.finish(Err(error), Instant::now());
        };
        for (request, missing) in [
            (
                Request::Read(Some("old".into())),
                "Earlier messages didn't load.",
            ),
            (Request::Read(None), "New messages didn't load."),
            (
                Request::Search("hi".into(), None),
                "The search didn't work.",
            ),
        ] {
            let mut c = open();
            failed(&mut c, request, GroupError::Unavailable);
            let shown = shown(c);
            let line = format!("{missing} Can't reach the server.");
            assert!(shown.contains(&line), "{shown}");
            assert!(shown.contains("Try again"));
        }
        let mut c = open();
        begin(&mut c, Request::Search("hi".into(), None)).unwrap();
        c.finish(reply(None), Instant::now());
        let older = Request::Search("hi".into(), Some("old".into()));
        failed(&mut c, older, GroupError::Unavailable);
        assert!(shown(c).contains("Earlier results didn't load."));
        let edited = |error| {
            let mut c = open();
            let mut message = page(&mut c).messages[0].clone();
            message.author = "me".into();
            c.change = Change::editing(&message, "better");
            let apply = Request::Apply(c.change.target().unwrap().clone());
            failed(&mut c, apply, error);
            shown(c)
        };
        let line = "Your last change may not be saved. Can't reach the server.";
        assert!(edited(GroupError::Unavailable).contains(line));
        // Only the message is out of date, and the latest page comes by itself.
        assert!(!edited(GroupError::Conflict).contains("Try again"));
        // The server says that something is read, and still counts it.
        let mut c = open();
        let unread = |messages: &mut Vec<ChannelMessage>| messages[0].unread = Some(true);
        unread(&mut page(&mut c).messages);
        begin(&mut c, Request::Mark("old".into())).unwrap();
        c.finish(answer(None, unread), Instant::now());
        let wrong = shown(c);
        assert!(wrong.contains("Something went wrong on your server."));
        assert!(wrong.contains("Try again"));
    }

    #[test]
    fn a_pill_leads_to_the_first_new_message_until_the_reader_has_seen_it() {
        let fresh = |from: usize| {
            let mut c = long();
            for message in &mut page(&mut c).messages[from..] {
                message.unread = Some(true);
            }
            let mut bench = bench(PAGE, c);
            settle(&mut bench);
            bench
        };
        let mut bench = fresh(10);
        let line = |bench: &Bench<Conversation>| {
            let texts = bench.texts();
            let mut line = texts.iter().filter(|(text, ..)| text == "New");
            let line = line.next().map(|(_, place, clip)| (*place, *clip));
            line.filter(|(place, clip)| clip.contains_rect(*place))
        };
        assert_eq!(line(&bench), None);
        bench.click("30 new messages");
        settle(&mut bench);
        let (there, _) = line(&bench).expect("the line in view");
        assert!(there.bottom() < bench.text("line 10").top());
        assert!(!bench.has("30 new messages"));
        wheel(&mut bench, 5000.0);
        assert!(line(&bench).is_none() && !bench.has("30 new messages"));
        // The keyboard goes along, and the arrows lead on from there.
        let mut bench = fresh(10);
        press(&mut bench, "30 new messages");
        assert!(line(&bench).is_some());
        assert!(bench.focused().ends_with("line 10"), "{}", bench.focused());
        bench.key(Key::ArrowDown);
        bench.step(vec![]);
        assert!(bench.focused().ends_with("line 11"), "{}", bench.focused());
        // Nobody needs a way to what is in view already.
        let bench = fresh(38);
        assert!(line(&bench).is_some());
        assert!(
            !bench
                .names()
                .iter()
                .any(|name| name.contains("new message"))
        );
    }

    #[test]
    fn going_back_from_the_message_box_passes_the_pills() {
        let mut c = long();
        for message in &mut page(&mut c).messages[10..] {
            message.unread = Some(true);
        }
        c.cursor = Cursor::Composer;
        let mut bench = bench(PAGE, c);
        settle(&mut bench);
        assert!(bench.has("30 new messages"));
        let back = before(&mut bench, 2);
        assert_eq!(back[0], "Attach a file");
        assert!(back[1].ends_with("line 39"), "{back:?}");
        // They come after the message, and before the message box again.
        let on = after(&mut bench, 9);
        assert_eq!(on[7..], ["30 new messages", "Attach a file"], "{on:?}");
        // From there the arrows lead to the messages, too.
        for key in [Key::ArrowUp, Key::ArrowDown] {
            bench.focus("30 new messages");
            bench.key(key);
            settle(&mut bench);
            assert!(bench.focused().ends_with("line 39"), "{}", bench.focused());
        }
        bench.focus("30 new messages");
        assert!(before(&mut bench, 1)[0].ends_with("line 39"));
    }

    #[test]
    fn a_click_beside_the_text_stays_in_the_message_box() {
        let mut c = three();
        c.draft = vec!["x"; 30].join("\n");
        c.cursor = Cursor::Composer;
        let mut bench = bench(PAGE, c);
        settle(&mut bench);
        let field = bench.get("Message #chat").rect;
        bench.click_at(field.left_top() + vec2(-20.0, 30.0));
        settle(&mut bench);
        assert_eq!(bench.focused(), "Message #chat");
        bench.write("y");
        assert!(bench.state.draft.contains('y'));
    }

    #[test]
    fn an_edit_that_somebody_overtook_leaves_its_text_to_copy() {
        for (size, reply) in [(PAGE, false), (BESIDE, true)] {
            let mut c = three();
            c.change = Change::Changed(Some(format!("ask @{DAN}")));
            if reply {
                let message = page(&mut c).messages[0].clone();
                c.reply.select(&message);
            }
            let mut bench = bench(size, c);
            settle(&mut bench);
            assert_eq!(
                bench.spoken(),
                [
                    "Your edit wasn't saved",
                    "The message changed or was deleted in the meantime."
                ]
            );
            bench.click("Copy your text");
            assert_eq!(bench.copied(), Some("ask @Dan"));
            bench.click("Dismiss");
            settle(&mut bench);
            assert!(bench.state.change.idle());
            assert!(!bench.has("Your edit wasn't saved"));
            assert_eq!(bench.has("Cancel reply"), reply);
        }
    }

    #[test]
    fn a_button_that_goes_away_when_it_is_used_leaves_the_cursor_in_the_message_box() {
        type Set = fn(&mut Conversation);
        let fail = |c: &mut Conversation, request: Request, error: GroupError| {
            begin(c, request).unwrap();
            c.finish(Err(error), Instant::now());
        };
        let used = |c: Conversation, button: &str| {
            let mut bench = bench(PAGE, c);
            settle(&mut bench);
            if !bench.state.outbox.is_empty() {
                go_to(&mut bench, "not sent");
            }
            press(&mut bench, button);
            assert_eq!(bench.focused(), "Message #chat", "after {button:?}");
            bench.state
        };
        let cases: [(&str, Set); 6] = [
            ("Attach a file", |_| {}),
            ("Remove file", |c| {
                c.files = files::Files::with_file("a.png")
            }),
            ("Send", |c| c.files = files::Files::with_file("a.png")),
            ("Try again", |c| c.files = files::Files::failed("a.png", "")),
            ("Dismiss", |c| c.files = files::Files::refused()),
            ("Dismiss", |c| c.change = Change::Changed(None)),
        ];
        for (button, set) in cases {
            let mut c = three();
            set(&mut c);
            used(c, button);
        }
        // A message that didn't go out.
        for (button, left) in [("Try again", 1), ("Edit", 0), ("Discard", 0)] {
            let mut c = open();
            c.draft = "lost words".into();
            post(&mut c);
            c.finish(Err(GroupError::RateLimited), Instant::now());
            assert_eq!(used(c, button).outbox.len(), left, "{button}");
        }
        // Messages that didn't load, with and without others on screen, and a page that is gone.
        let mut c = three();
        fail(&mut c, Request::Read(None), GroupError::Unavailable);
        assert!(used(c, "Try again").asked == Some(Request::Read(None)));
        let mut c = Conversation::new("group", "text", Access::Writable);
        fail(&mut c, Request::Read(None), GroupError::RateLimited);
        assert!(used(c, "Try again").asked == Some(Request::Read(None)));
        let mut c = three();
        fail(&mut c, Request::Refresh(None), GroupError::Forbidden);
        used(c, "Try again");
    }

    #[test]
    fn an_archive_gives_the_keyboard_to_its_newest_message() {
        let mut c = three();
        c.access = Access::Archive;
        c.cursor = Cursor::Composer;
        let mut bench = bench(PAGE, c);
        settle(&mut bench);
        assert!(bench.focused().starts_with("Mara Lind,"));
        assert!(bench.has("More actions"));
        // For somebody with a mouse nothing stands out.
        bench.click_at(pos2(300.0, 200.0));
        bench.state.cursor = Cursor::Composer;
        settle(&mut bench);
        assert!(bench.focused().starts_with("Mara Lind,"));
        assert!(!bench.has("More actions") && bench.ring().is_none());
        bench.key(Key::ArrowUp);
        bench.step(vec![]);
        assert!(bench.focused().starts_with("Me,"), "{}", bench.focused());
        // Once. It doesn't come back after the reader went elsewhere.
        bench.key(Key::Tab);
        settle(&mut bench);
        assert_eq!(bench.focused(), "Profile of Me");
    }

    #[test]
    fn the_keyboard_waits_in_an_archive_where_its_newest_message_will_be() {
        let archive = || {
            let mut c = Conversation::new("group", "text", Access::Archive);
            c.cursor = Cursor::Composer;
            begin(&mut c, Request::Read(None)).unwrap();
            let mut bench = bench(PAGE, c);
            settle(&mut bench);
            assert_eq!(bench.focused(), "Loading");
            bench
        };
        let arrive = |bench: &mut Bench<Conversation>| {
            bench.state.finish(answer(None, |_| {}), Instant::now());
            settle(bench);
        };
        let mut bench = archive();
        let waits = bench.ring();
        assert!(waits.is_some());
        arrive(&mut bench);
        assert!(bench.focused().ends_with("hello"));
        assert_eq!(bench.ring(), waits, "nothing jumps");
        // It leads to what can be done when they don't come, and back when they are read again.
        let mut bench = archive();
        let failed = Err(GroupError::Unavailable);
        bench.state.finish(failed, Instant::now());
        settle(&mut bench);
        assert_eq!(bench.focused(), "Try again");
        begin(&mut bench.state, Request::Read(None)).unwrap();
        settle(&mut bench);
        assert_eq!(bench.focused(), "Loading");
        arrive(&mut bench);
        assert!(bench.focused().ends_with("hello"));
        // The server doesn't let anybody read it any more.
        let mut bench = archive();
        bench
            .state
            .finish(Err(GroupError::NotFound), Instant::now());
        settle(&mut bench);
        assert!(bench.has("This conversation can't be shown"));
        assert_eq!(bench.focused(), "Try again");
        // Not for somebody who went on to something else, such as the sidebar.
        let mut bench = archive();
        bench.ctx.memory_mut(|memory| {
            let place = memory.focused().expect("the place");
            memory.surrender_focus(place);
        });
        settle(&mut bench);
        arrive(&mut bench);
        assert_eq!(bench.focused(), "");
    }

    #[test]
    fn an_ended_conversation_stays_on_screen_while_the_server_is_away() {
        const RECONNECTING: &str = "Reconnecting…";
        for ended in [true, false] {
            let profile = Profile::new("outage");
            let roster = if ended { archived(0) } else { counts(0) };
            let group = roster[0].clone();
            let mut groups = Groups::connected(&profile, roster);
            match ended {
                true => groups.open_direct("group"),
                false => groups.open_channel("group", "text"),
            }
            let chats = &mut groups.chats;
            chats.link.connect(Socket::Demo(vec![]));
            let chat = chats.open.as_mut().expect("just opened");
            begin(chat, Request::Read(None)).unwrap();
            chat.finish(reply(None), Instant::now());
            let contacts = clarity_identity::Contacts::default();
            let mut bench = Bench::sized(PAGE, groups, move |ui, groups| {
                let names = Names::new(&contacts, &[]);
                let channel = &group.channels[0];
                groups.conversation_page(ui, &Palette::clarity(), names, &group, channel, false);
            });
            let now = Instant::now();
            let lose = |bench: &mut Bench<Groups>| {
                let chats = &mut bench.state.chats;
                chats.link.closed(Trouble::Unreachable, now);
                chats.all().for_each(|chat| chat.lost(now));
                bench.step(vec![]);
            };
            lose(&mut bench);
            bench.text("hello");
            assert_eq!(bench.has(RECONNECTING), !ended, "nothing new comes there");
            // Whoever reads further up waits for an answer, and it is asked again by itself.
            let older = Request::Read(Some("old".into()));
            let chats = &mut bench.state.chats;
            chats.link.connect(Socket::Demo(vec![]));
            begin(chats.open.as_mut().unwrap(), older.clone()).unwrap();
            lose(&mut bench);
            bench.text("hello");
            assert!(bench.has(RECONNECTING));
            assert!(bench.has("Earlier messages didn't load. Can't reach the server."));
            let next = bench.state.chats.next(true, now + Duration::from_secs(60));
            let again = matches!(next, Next::Send { request, .. } if request == older);
            assert!(again, "by itself");
        }
    }

    #[test]
    fn a_gif_is_offered_only_where_the_server_looks_for_them() {
        for pass in [None, Some("pass".to_owned())] {
            let mut group = crew();
            group.gifs = pass.clone();
            let bench = bench_in(group, PAGE, three());
            assert_eq!(bench.has("Add a GIF"), pass.is_some());
        }
    }

    /// A GIF whose picture is broken in two ways, and one that is there.
    const CATS: [&str; 3] = ["Happy cat", "Lost cat", "Old cat"];

    /// The panel has been opened, and the server found these.
    fn picking(c: Conversation) -> Bench<Conversation> {
        let mut group = crew();
        group.gifs = Some(DEMO.into());
        let mut gifs = Gifs::default();
        let found = CATS.iter().enumerate().map(|(at, title)| Gif {
            name: format!("cat{at}.gif"),
            title: (*title).into(),
            width: 90,
            height: 60,
            still: true,
        });
        let found: Vec<_> = found.collect();
        let film = crate::demo_pictures::gif(24, 16);
        gifs.pose("cat0.gif", Some(film.clone()));
        gifs.pose("cat1.gif", None);
        gifs.pose("cat2.gif", Some(film));
        gifs.pose_panel(
            "cat",
            Some(Ok(GifPage {
                gifs: found,
                next: None,
            })),
        );
        let mut bench = bench_with(group, gifs, PAGE, c);
        settle(&mut bench);
        assert_eq!(bench.focused(), "Search GIFs");
        bench
    }

    #[test]
    fn a_gif_goes_out_at_once_with_the_chosen_reply_and_the_text_stays() {
        for keys in [false, true] {
            let mut c = three();
            c.draft = "half a sent".into();
            let asked = page(&mut c).messages[0].clone();
            c.reply.select(&asked);
            let mut bench = picking(c);
            if keys {
                // Enter in the search only leads to the first one, however long it is held.
                bench.hold(Key::Enter);
                settle(&mut bench);
                assert_eq!(bench.focused(), "GIF: Happy cat");
                bench.wait(1.0);
                for _ in 0..5 {
                    bench.hold(Key::Enter);
                }
                bench.key(Key::Enter);
                assert!(bench.state.outbox.is_empty());
                bench.key(Key::Enter);
            } else {
                bench.click("GIF: Happy cat");
            }
            settle(&mut bench);
            assert!(!bench.has("Search GIFs"));
            assert_eq!(bench.focused(), "Message #chat");
            let c = &bench.state;
            assert_eq!(c.outbox.len(), 1);
            let link = "https://media.gifsnap.com/gifs/cat0.gif#90x60-Happy-cat";
            assert_eq!(c.outbox[0].body, link);
            assert!(c.outbox[0].reply.is_some() && c.reply.answered().is_none());
            assert_eq!(c.draft, "half a sent");
            // The next keys are for the text again.
            bench.write("ence");
            assert_eq!(bench.state.draft, "half a sentence");
            assert_eq!(bench.state.outbox.len(), 1);
        }
    }

    #[test]
    fn a_second_enter_on_a_gif_does_not_send_the_unfinished_text() {
        let mut c = three();
        c.draft = "half a sent".into();
        let mut bench = picking(c);
        bench.focus("GIF: Happy cat");
        bench.key(Key::Enter);
        bench.key(Key::Enter);
        settle(&mut bench);
        assert_eq!(bench.focused(), "Message #chat");
        assert_eq!(bench.state.outbox.len(), 1);
        assert_eq!(bench.state.draft, "half a sent");
        // A little later it is for the text again.
        bench.wait(0.5);
        bench.key(Key::Enter);
        assert_eq!(bench.state.outbox.len(), 2);
    }

    #[test]
    fn a_second_enter_on_what_leads_to_the_box_does_not_send_what_waits_there() {
        for name in ["Reply", "Cancel reply", "Dismiss"] {
            let mut c = three();
            c.draft = "half a sent".into();
            let other = page(&mut c).messages[0].clone();
            match name {
                "Cancel reply" => c.reply.select(&other),
                "Dismiss" => c.change = Change::Changed(None),
                _ => {}
            }
            let mut bench = bench(PAGE, c);
            settle(&mut bench);
            if name == "Reply" {
                back_to_message(&mut bench);
                bench.key(Key::Home);
                settle(&mut bench);
                let mut on = (0..9).flat_map(|_| after(&mut bench, 1));
                assert!(on.any(|now| now == name));
            }
            bench.focus(name);
            bench.key(Key::Enter);
            bench.key(Key::Enter);
            settle(&mut bench);
            assert_eq!(bench.focused(), "Message #chat", "{name}");
            assert!(bench.state.outbox.is_empty(), "{name}");
            assert_eq!(bench.state.draft, "half a sent");
            // Whoever goes on writing can send it at once.
            bench.write("ence");
            bench.key(Key::Enter);
            assert_eq!(bench.state.outbox[0].body, "half a sentence", "{name}");
        }
    }

    #[test]
    fn nobody_can_send_a_gif_that_does_not_show() {
        let mut bench = picking(three());
        bench.click("GIF: Lost cat, can't be loaded. Try again");
        settle(&mut bench);
        assert!(bench.has("Search GIFs") && bench.state.outbox.is_empty());
        assert!(bench.has("GIF: Lost cat"), "it is loaded again");
    }

    #[test]
    fn no_gif_can_be_picked_for_a_message_that_is_gone() {
        let mut c = three();
        let asked = page(&mut c).messages[1].clone();
        c.reply.select(&asked);
        let mut bench = picking(c);
        page(&mut bench.state).messages.remove(1);
        settle(&mut bench);
        assert!(!bench.has("Search GIFs") && !bench.get("Add a GIF").enabled);
        assert_eq!(bench.focused(), "Message #chat");
        bench.click("Cancel reply");
        settle(&mut bench);
        assert!(bench.get("Add a GIF").enabled);
    }

    #[test]
    fn the_link_of_a_gif_is_in_the_menu_of_its_message_and_nowhere_else() {
        const LINK: &str = "https://media.gifsnap.com/gifs/cat0.gif#90x60-Happy-cat";
        let mut c = open();
        let with_text = format!("Look! {LINK}");
        said(&mut c, &[("a", DAN, LINK), ("b", MARA, &with_text)]);
        let mut group = crew();
        group.gifs = Some(DEMO.into());
        let mut bench = bench_in(group, PAGE, c);
        settle(&mut bench);
        let gifs: Vec<_> = bench
            .seen()
            .filter(|seen| seen.control && seen.name == "GIF: Happy cat, stopped")
            .map(|seen| seen.rect)
            .collect();
        assert_eq!(gifs.len(), 2);
        assert!(!bench.names().iter().any(|name| name.contains("gifsnap")));
        assert!(
            bench
                .names()
                .iter()
                .any(|name| name.ends_with(": GIF: Happy cat"))
        );
        for (gif, text) in gifs.into_iter().zip([false, true]) {
            bench.press_at(gif.center(), PointerButton::Secondary);
            settle(&mut bench);
            assert_eq!(bench.has("Copy text"), text);
            bench.click("Copy link");
            settle(&mut bench);
            assert_eq!(bench.copied(), Some(LINK));
        }
        // Without a pass it opens in the browser, and only when somebody wants that.
        let mut c = open();
        said(&mut c, &[("a", DAN, LINK)]);
        let mut bench = bench_in(crew(), PAGE, c);
        settle(&mut bench);
        assert!(bench.opened().is_empty() && !bench.has("GIF: Happy cat, stopped"));
        bench.click("Open GIF");
        assert_eq!(bench.opened(), [LINK]);
    }

    #[test]
    fn a_gif_that_did_not_go_out_has_no_text_to_edit() {
        let mut bench = picking(three());
        bench.click("GIF: Old cat");
        settle(&mut bench);
        bench.state.undelivered(GroupError::Unavailable);
        settle(&mut bench);
        assert!(bench.has("Try again") && bench.has("Discard") && !bench.has("Edit"));
    }

    #[test]
    fn an_emoji_lands_at_the_cursor_and_the_text_goes_on_after_it() {
        for keys in [false, true] {
            let mut c = three();
            c.cursor = Cursor::Composer;
            let mut bench = bench(PAGE, c);
            settle(&mut bench);
            bench.write("ab");
            bench.key(Key::ArrowLeft);
            bench.click("Add an emoji");
            settle(&mut bench);
            assert_eq!(bench.focused(), "Search emoji");
            assert!(bench.has("Pick an emoji"));
            bench.write("heart");
            settle(&mut bench);
            if keys {
                bench.key(Key::Enter);
            } else {
                bench.click("Red heart");
            }
            assert_eq!(bench.focused(), "Message #chat");
            bench.write("c");
            assert!(!bench.has("Search emoji"));
            assert_eq!(bench.state.draft, "a❤️cb");
            assert_eq!(bench.state.keeps, [Keep::Used("❤️")]);
        }
    }

    #[test]
    fn the_panel_stays_open_for_several_and_off_the_message_box() {
        let mut c = three();
        c.cursor = Cursor::Composer;
        c.draft = "line\n".repeat(12);
        let mut bench = bench(vec2(700.0, 560.0), c);
        settle(&mut bench);
        bench.click("Add an emoji");
        settle(&mut bench);
        let around = bench.get("Message #chat").rect;
        assert!(bench.get("Emoji").rect.bottom() < around.top());
        bench.write("wave");
        for _ in 0..2 {
            bench.keys(egui::Modifiers::SHIFT, Key::Enter);
            settle(&mut bench);
            assert_eq!(bench.focused(), "Search emoji");
        }
        assert!(bench.state.draft.ends_with("👋👋"));
        // The first press empties the search.
        bench.key(Key::Escape);
        assert!(bench.has("Search emoji"));
        bench.key(Key::Escape);
        settle(&mut bench);
        assert!(!bench.has("Search emoji"));
        assert_eq!(bench.focused(), "Message #chat");
    }

    #[test]
    fn a_category_leads_to_its_first_emoji() {
        for (typed, key) in [("", Key::Tab), ("", Key::ArrowDown), ("cat", Key::Tab)] {
            let mut bench = bench(PAGE, three());
            settle(&mut bench);
            bench.click("Add an emoji");
            bench.write(typed);
            // The last one is too short to get to the top of the list.
            while bench.focused() != "Smileys & Emotion" {
                bench.key(Key::Tab);
            }
            bench.key(Key::End);
            bench.key(Key::Enter);
            settle(&mut bench);
            assert_eq!(bench.focused(), "Flags");
            bench.key(key);
            settle(&mut bench);
            assert_eq!(bench.focused(), "Chequered flag", "{typed} {key:?}");
        }
    }

    #[test]
    fn a_second_press_on_send_opens_nothing() {
        let mut c = three();
        c.cursor = Cursor::Composer;
        let mut bench = bench(PAGE, c);
        bench.write("hello");
        settle(&mut bench);
        let send = bench.get("Send").rect.center();
        bench.click_at(send);
        settle(&mut bench);
        assert!(bench.get("Add an emoji").rect.contains(send));
        bench.click_at(send);
        settle(&mut bench);
        assert!(!bench.has("Search emoji") && !bench.has("Send"));
        assert_eq!(bench.state.outbox.len(), 1);
        assert_eq!(bench.focused(), "Message #chat");
        bench.wait(1.0);
        bench.click_at(send);
        settle(&mut bench);
        assert!(bench.has("Search emoji"));
    }

    #[test]
    fn a_file_waits_above_the_text_and_gives_it_back_when_it_is_not_sent() {
        let mut c = three();
        c.files = files::Files::with_file("map.png");
        c.cursor = Cursor::Composer;
        let mut bench = bench(PAGE, c);
        settle(&mut bench);
        let field = bench.get("Message #chat").rect;
        assert!(bench.text("map.png, 640 KB").bottom() < field.top());
        assert!(!bench.get("Attach a file").enabled);
        bench.write("look");
        bench.key(Key::Enter);
        settle(&mut bench);
        let c = &bench.state;
        assert!(c.draft.is_empty() && c.outbox.is_empty());
        assert_eq!(c.files.caption(), Some("look"));
        bench.text("Sending map.png…");
        bench.text("With “look”");
        // Writing goes on while it is on its way.
        bench.write("and this");
        bench.click("Stop sending");
        settle(&mut bench);
        assert_eq!(bench.state.draft, "look\nand this");
        assert!(bench.get("Attach a file").enabled);
        assert_eq!(bench.focused(), "Message #chat");
    }

    /// BUGS.md, D35.
    #[test]
    fn beside_a_call_everything_fits_and_the_message_box_has_one_line() {
        let mut c = three();
        let messages = &mut page(&mut c).messages;
        messages[0].body =
            "a sentence that is a good deal wider than the space beside a call".into();
        messages[1].body = "w".repeat(200);
        messages[2].attachment = Some(clarity_protocol::Attachment::Available {
            kind: clarity_protocol::FileKind::Png,
            name: "a-name-that-is-far-too-long-for-the-narrow-space-beside-a-call.png".into(),
            size: 128,
            expires_at: 123,
        });
        messages[2].reply = Some(ReplyPreview::Visible {
            author: DAN.into(),
            excerpt: "a sentence that is a good deal wider than the space beside a call".into(),
        });
        let bench = bench(BESIDE, c);
        let texts = bench.texts();
        for (text, place, _) in texts.iter().filter(|(text, ..)| !text.is_empty()) {
            assert!(
                place.left() >= 0.0 && place.right() <= BESIDE.x - 8.0,
                "{text:?} is at {place}"
            );
        }
        for seen in bench.seen().filter(|seen| seen.control) {
            assert!(seen.rect.right() <= BESIDE.x, "{seen:?}");
        }
        let one = |starts: &str| {
            let found = texts.iter().find(|(text, ..)| text.starts_with(starts));
            let (_, place, _) = found.unwrap_or_else(|| panic!("no {starts:?} in {texts:?}"));
            assert!(place.height() < 20.0, "{starts:?} is {place}");
        };
        one("Message #chat");
        one("Visible to everyone in channel");
    }

    /// BUGS.md, D37.
    #[test]
    fn a_screen_reader_meets_the_messages_and_then_the_message_box() {
        let mut c = three();
        c.draft = "hello".into();
        let bench = bench(PAGE, c);
        let names = bench.names();
        let place = |starts: &str| {
            let found = names.iter().position(|name| name.starts_with(starts));
            found.unwrap_or_else(|| panic!("no {starts:?} in {names:?}"))
        };
        let order = [
            "Messages",
            "Dan,",
            "Me,",
            "Mara Lind,",
            "Attach a file",
            "Message #chat",
            "Add an emoji",
            "Send",
        ];
        let order = order.map(place);
        assert!(order.is_sorted(), "{order:?} in {names:?}");
    }

    #[test]
    fn tab_stops_once_in_the_history_and_the_arrows_go_from_message_to_message() {
        let mut c = three();
        c.cursor = Cursor::Composer;
        let mut bench = bench(PAGE, c);
        settle(&mut bench);
        assert_eq!(bench.focused(), "Message #chat");
        // Every stop on the way back. The message itself comes before what one can do with it.
        let back = before(&mut bench, 4);
        assert_eq!(back[0], "Attach a file");
        assert!(back[1].starts_with("Mara Lind,"), "{back:?}");
        // Nothing is above the history here, so it goes on from the end.
        assert_eq!(back[2..], ["Add an emoji", "Message #chat"]);
        assert!(back_to_message(&mut bench).starts_with("Mara Lind,"));
        assert!(
            bench.has("Reply"),
            "the toolbar shows for the keyboard as well"
        );
        for (key, there) in [
            (Key::ArrowUp, "Me,"),
            (Key::ArrowUp, "Dan,"),
            (Key::ArrowUp, "Dan,"),
            (Key::ArrowDown, "Me,"),
            (Key::End, "Mara Lind,"),
            (Key::ArrowDown, "Mara Lind,"),
            (Key::Home, "Dan,"),
        ] {
            bench.key(key);
            bench.step(vec![]);
            assert!(
                bench.focused().starts_with(there),
                "{key:?}: {}",
                bench.focused()
            );
        }
        // Tab goes through what one can do with it, and then on to the message box.
        let stops = [
            "Profile of Dan",
            "Thumbs up",
            "Red heart",
            "Face with tears of joy",
            "Add reaction",
            "Reply",
            "More actions",
            "Attach a file",
        ];
        assert_eq!(after(&mut bench, 8), stops);
        // The same message is where Tab comes back to.
        bench.focus("Message #chat");
        let message = back_to_message(&mut bench);
        assert!(message.starts_with("Dan,"), "{message}");
        // Enter opens what a click with the right button does, and Esc brings the focus back.
        bench.key(Key::Enter);
        settle(&mut bench);
        assert!(bench.has("Copy text"));
        bench.key(Key::Escape);
        settle(&mut bench);
        assert!(!bench.has("Copy text"));
        assert!(bench.focused().starts_with("Dan,"), "{}", bench.focused());
        // Words are for the message box, wherever the focus is in the history.
        bench.write("hello");
        assert_eq!(bench.state.draft, "hello");
        assert_eq!(bench.focused(), "Message #chat");
    }

    #[test]
    fn the_pointer_on_another_message_does_not_take_the_keyboard_from_a_toolbar() {
        let mut bench = bench(PAGE, three());
        settle(&mut bench);
        assert!(back_to_message(&mut bench).starts_with("Mara Lind,"));
        bench.step(vec![]);
        bench.focus("Reply");
        settle(&mut bench);
        assert_eq!(bench.focused(), "Reply");
        // Its toolbar is new, so egui lays out everything once more.
        point_at(&mut bench, "Dan,");
        settle(&mut bench);
        let replies = bench.seen().filter(|seen| seen.name == "Reply");
        assert_eq!(replies.count(), 2);
        assert_eq!(bench.focused(), "Reply");
    }

    #[test]
    fn a_toolbar_in_use_scrolls_away_with_its_message_and_tab_brings_it_back() {
        let mut bench = bench(PAGE, long());
        settle(&mut bench);
        assert!(back_to_message(&mut bench).ends_with("line 39"));
        bench.step(vec![]);
        bench.focus("Reply");
        let place = |bench: &Bench<Conversation>, there: &str| {
            let used = bench.seen().find(|seen| seen.focused);
            let used = used.filter(|used| used.name == there);
            used.expect("the keyboard is there").rect
        };
        let field = bench.get("Message #chat").rect;
        assert!(place(&bench, "Reply").bottom() < field.top());
        wheel(&mut bench, -600.0);
        assert!(place(&bench, "Reply").top() > field.bottom());
        bench.key(Key::Tab);
        settle(&mut bench);
        assert!(place(&bench, "More actions").bottom() < field.top());
    }

    #[test]
    fn a_reader_further_up_gets_a_way_back_that_counts_what_is_new() {
        let mut c = long();
        c.cursor = Cursor::Here;
        let mut bench = bench(PAGE, c);
        settle(&mut bench);
        let label = |bench: &Bench<Conversation>| {
            let names = bench.names();
            let found = names.iter().find(|name| name.starts_with("Jump to latest"));
            found.map(|name| (*name).to_owned())
        };
        assert_eq!(label(&bench), None);
        let last = bench.get("line 39").rect;
        wheel(&mut bench, -600.0);
        assert_eq!(label(&bench).as_deref(), Some("Jump to latest"));
        let shown = bench.text("line 20");
        // Two more arrive, and nothing moves.
        let mut messages = page(&mut bench.state).messages.clone();
        for id in ["x", "y"] {
            messages.push(ChannelMessage {
                id: id.into(),
                body: format!("new {id}"),
                sent_at: messages.last().unwrap().sent_at + 3600,
                unread: Some(true),
                ..messages[0].clone()
            });
        }
        begin(&mut bench.state, Request::Refresh(None)).unwrap();
        bench
            .state
            .finish(answer(None, |all| *all = messages), Instant::now());
        settle(&mut bench);
        assert_eq!(bench.text("line 20"), shown);
        assert_eq!(label(&bench).as_deref(), Some("Jump to latest, 2 new"));
        bench.click("Jump to latest, 2 new");
        settle(&mut bench);
        assert_eq!(label(&bench), None);
        assert_eq!(bench.get("new y").rect.bottom(), last.bottom());
        assert_eq!(bench.focused(), "Message #chat");
        // The server stops counting at 100.
        for (new, words) in [(99, "99 new"), (100, "99+ new"), (130, "99+ new")] {
            let one = page(&mut bench.state).messages[0].clone();
            let message = |at: usize| ChannelMessage {
                id: at.to_string(),
                unread: Some(at >= 10),
                ..one.clone()
            };
            page(&mut bench.state).messages = (0..new + 10).map(message).collect();
            wheel(&mut bench, -600.0);
            let label = label(&bench).unwrap_or_default();
            assert_eq!(label, format!("Jump to latest, {words}"));
        }
    }

    #[test]
    fn what_others_write_is_said_out_loud_for_a_moment() {
        let mut bench = bench(PAGE, three());
        settle(&mut bench);
        assert_eq!(bench.spoken(), [""; 0], "it was there before");
        // Another page of the same conversation, with these below the others.
        let arrive = |bench: &mut Bench<Conversation>, new: &[(&str, &str, &str)]| {
            let mut messages = page(&mut bench.state).messages.clone();
            for (id, author, body) in new {
                messages.push(ChannelMessage {
                    id: (*id).into(),
                    author: (*author).into(),
                    body: (*body).into(),
                    ..messages[0].clone()
                });
            }
            begin(&mut bench.state, Request::Refresh(None)).unwrap();
            let answer = answer(None, |all| *all = messages);
            bench.state.finish(answer, Instant::now());
            settle(bench);
        };
        let hi = "hi @clr-DANI-DANI";
        arrive(&mut bench, &[("d", "me", "me"), ("e", MARA, hi)]);
        assert_eq!(bench.spoken(), ["Mara Lind: hi @Dan"]);
        let first = bench.get("Mara Lind: hi @Dan").id;
        arrive(&mut bench, &[]);
        assert_eq!(bench.get("Mara Lind: hi @Dan").id, first, "once");
        // The same words again are news as well.
        arrive(&mut bench, &[("f", MARA, hi)]);
        assert_ne!(bench.get("Mara Lind: hi @Dan").id, first);
        bench.wait(4.1);
        assert_eq!(bench.spoken(), [""; 0]);
        let four = ["g", "h", "i", "j"].map(|id| (id, DAN, "more"));
        arrive(&mut bench, &four);
        assert_eq!(bench.spoken(), ["4 new messages"]);
        // Dan is blocked now.
        bench.state.hide_history();
        settle(&mut bench);
        assert_eq!(bench.spoken(), [""; 0]);
    }

    #[test]
    fn a_quote_leads_to_its_original() {
        let mut c = long();
        let messages = &mut page(&mut c).messages;
        messages[39].reply = Some(ReplyPreview::Visible {
            author: DAN.into(),
            excerpt: "line 3".into(),
        });
        // Out of reach, so it is only text.
        messages[38].reply = Some(ReplyPreview::Visible {
            author: DAN.into(),
            excerpt: "from long ago".into(),
        });
        messages[37].reply = Some(ReplyPreview::Unavailable);
        let mut bench = bench(PAGE, c);
        settle(&mut bench);
        let leads = |said: &str| {
            let name = format!("In reply to Dan: {said}");
            let mut seen = bench.seen();
            seen.any(|seen| seen.control && seen.name == name)
        };
        assert!(leads("line 3") && !leads("from long ago"));
        bench.text("The original message is gone");
        bench.click("In reply to Dan: line 3");
        settle(&mut bench);
        let place = bench.text("line 3");
        assert!(
            (100.0..400.0).contains(&place.center().y),
            "it is at {place}"
        );
    }

    #[test]
    fn a_search_brings_the_reader_back_to_where_they_were() {
        let mut c = long();
        c.cursor = Cursor::Here;
        let mut bench = bench(PAGE, c);
        settle(&mut bench);
        wheel(&mut bench, -600.0);
        let before = bench.text("line 20");
        let search = Request::Search("needle".into(), None);
        begin(&mut bench.state, search).unwrap();
        let found = answer(None, |messages| {
            messages[0].body = "a needle in the hay".into()
        });
        bench.state.finish(found, Instant::now());
        settle(&mut bench);
        assert!(bench.has("Results for “needle”"));
        assert!(!bench.texts().iter().any(|(text, ..)| text == "line 20"));
        bench.click("Back to messages");
        settle(&mut bench);
        assert_eq!(bench.text("line 20"), before);
        assert_eq!(bench.focused(), "Message #chat");
    }

    #[test]
    fn the_message_box_grows_to_eight_lines_and_the_history_stays_at_its_end() {
        let mut bench = bench(PAGE, long());
        settle(&mut bench);
        let field = |bench: &Bench<Conversation>| bench.get("Message #chat").rect;
        let one = field(&bench);
        let gap = one.top() - bench.text("line 39").bottom();
        let mut heights = vec![one.height()];
        for lines in [3, 8, 30] {
            bench.state.draft = vec!["x"; lines].join("\n");
            settle(&mut bench);
            let grown = field(&bench);
            heights.push(one.bottom() - grown.top());
            let now = grown.top() - bench.text("line 39").bottom();
            assert!(
                (now - gap).abs() < 1.0,
                "{lines} lines: {now} instead of {gap}"
            );
            assert!(!bench.moving, "{lines} lines never come to rest");
        }
        assert!(heights.is_sorted() && heights[1] > heights[0]);
        assert_eq!(heights[2], heights[3]);
    }

    #[test]
    fn a_short_history_stands_right_above_the_message_box() {
        let mut bench = bench(PAGE, three());
        settle(&mut bench);
        let gap = bench.get("Message #chat").rect.top() - bench.text("same here").bottom();
        assert!((0.0..40.0).contains(&gap), "{gap}");
        bench.assert_no_id_clash();
        assert!(!bench.moving);
    }

    #[test]
    fn text_can_be_selected_across_messages_and_copied() {
        let mut bench = bench(PAGE, three());
        settle(&mut bench);
        let from = bench.text("who is in").left_center() + vec2(1.0, 0.0);
        let to = bench.text("count me in").right_center();
        assert_eq!(bench.copy(from, to), "who is in\n\ncount me in");
    }

    #[test]
    fn a_selection_across_messages_has_their_links_and_code() {
        let mut c = open();
        let go = format!("go to {}", PAGES[0]);
        let run = "then `make`\n```\nok\n```";
        said(
            &mut c,
            &[("a", DAN, &go), ("b", MARA, run), ("c", DAN, "done")],
        );
        let mut bench = bench(PAGE, c);
        settle(&mut bench);
        let from = bench.get(PAGES[0]).rect.left_center() + vec2(1.0, 0.0);
        let to = bench.text("done").right_center() - vec2(1.0, 0.0);
        assert_eq!(
            bench.copy(from, to),
            format!("{}\n\nthen make\nok\n\ndone", PAGES[0])
        );
        assert!(bench.opened().is_empty());
    }

    #[test]
    fn words_typed_without_a_cursor_go_only_to_the_conversation_the_user_came_to() {
        for (cursor, there) in [(Cursor::Here, "hi"), (Cursor::Away, "")] {
            let mut c = three();
            c.cursor = cursor;
            let mut bench = bench(PAGE, c);
            settle(&mut bench);
            assert_eq!(bench.focused(), "");
            bench.write("hi");
            assert_eq!(bench.state.draft, there);
            // Such as after a menu that was opened with it.
            bench.focus("Attach a file");
            bench.write("!");
            assert_eq!(
                bench.state.draft.len(),
                if there.is_empty() { 0 } else { 3 }
            );
        }
    }

    /// A conversation that no screen reader looks at, unless `read_out`.
    struct Glance {
        c: Conversation,
        group: GroupSnapshot,
        ctx: egui::Context,
        size: Vec2,
        time: f64,
    }

    impl Glance {
        fn new(count: usize, read_out: bool) -> Self {
            let mut c = open();
            let all: Vec<_> = (0..count)
                .map(|i| {
                    (
                        format!("m{i}"),
                        format!("line {i} {}", "and more ".repeat(i % 30)),
                    )
                })
                .collect();
            let who = [DAN, MARA, "me"];
            let all: Vec<_> = all
                .iter()
                .enumerate()
                .map(|(i, (id, body))| (id.as_str(), who[i % 3], body.as_str()))
                .collect();
            said(&mut c, &all);
            let ctx = egui::Context::default();
            crate::ui::install(&ctx);
            crate::theme::install_fonts(&ctx);
            crate::configure_style(&ctx, &Palette::clarity());
            egui_extras::install_image_loaders(&ctx);
            if read_out {
                ctx.enable_accesskit();
            }
            Self {
                c,
                group: crew(),
                ctx,
                size: PAGE,
                time: 0.0,
            }
        }

        /// Returns the words in view, and where they are.
        fn frame(&mut self, events: Vec<Event>) -> Vec<(String, Rect)> {
            self.time += 1.0 / 60.0;
            let input = egui::RawInput {
                screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, self.size)),
                time: Some(self.time),
                events,
                ..Default::default()
            };
            let (c, group) = (&mut self.c, &self.group);
            let shapes = draw(&self.ctx, input, |ui| {
                with_here(group, |here| {
                    c.panel(ui, here, true);
                });
            });
            let mut words = vec![];
            for painted in shapes {
                if let egui::Shape::Text(text) = &painted.shape
                    && painted.clip_rect.intersects(text.visual_bounding_rect())
                {
                    let place = text.visual_bounding_rect();
                    words.push((text.galley.text().to_owned(), place));
                }
            }
            words
        }

        /// How much there was in the last frame, whether it was in view or not.
        fn widgets(&self) -> usize {
            self.ctx.viewport(|viewport| {
                let layers = viewport.prev_pass.widgets.layers();
                layers.map(|(_, widgets)| widgets.len()).sum()
            })
        }
    }

    #[test]
    fn a_long_history_draws_only_what_is_near_and_nobody_can_tell() {
        let mut some = Glance::new(150, false);
        let mut all = Glance::new(150, true);
        let mut both = |events: Vec<Event>, change: &dyn Fn(&mut Glance)| {
            let [some, all] = [&mut some, &mut all].map(|glance| {
                change(glance);
                glance.frame(events.clone())
            });
            assert_eq!(some, all);
        };
        let nothing = |_: &mut Glance| {};
        for _ in 0..4 {
            both(vec![], &nothing);
        }
        for down in [-300.0, -900.0, 400.0, -2000.0] {
            let wheel = Event::MouseWheel {
                unit: egui::MouseWheelUnit::Point,
                delta: vec2(0.0, -down),
                phase: egui::TouchPhase::Move,
                modifiers: egui::Modifiers::NONE,
            };
            both(
                vec![Event::PointerMoved(pos2(200.0, 200.0)), wheel],
                &nothing,
            );
            for _ in 0..30 {
                both(vec![], &nothing);
            }
        }
        for change in [
            |glance: &mut Glance| page(&mut glance.c).scroll.show("m7"),
            |glance: &mut Glance| glance.size.x -= 200.0,
            |glance: &mut Glance| glance.c.go_to_latest(),
        ] {
            both(vec![], &change);
            both(vec![], &nothing);
            both(vec![], &nothing);
        }
        let few = {
            let mut short = Glance::new(60, false);
            short.size = some.size;
            for _ in 0..4 {
                short.frame(vec![]);
            }
            short.widgets()
        };
        assert!(all.widgets() > 2 * some.widgets());
        assert!(
            some.widgets().abs_diff(few) < few / 3,
            "{} and {few}",
            some.widgets()
        );
    }

    #[test]
    fn a_message_that_changed_out_of_reach_is_right_when_the_reader_gets_there() {
        let mut glance = Glance::new(150, false);
        for _ in 0..3 {
            glance.frame(vec![]);
        }
        page(&mut glance.c).messages[4].body = "one\ntwo\nthree\nfour".into();
        glance.frame(vec![]);
        page(&mut glance.c).scroll.show("m4");
        for _ in 0..3 {
            glance.frame(vec![]);
        }
        let words = glance.frame(vec![]);
        let place = |start: &str| {
            let found = words.iter().find(|(words, _)| words.starts_with(start));
            found
                .unwrap_or_else(|| panic!("no {start:?} in {words:?}"))
                .1
        };
        assert!(place("line 5").top() > place("one\ntwo").bottom());
    }

    #[test]
    fn an_edit_goes_on_while_the_reader_looks_at_other_messages() {
        let mut glance = Glance::new(150, false);
        let message = page(&mut glance.c).messages[149].clone();
        glance.c.change = Change::editing(&message, "half done");
        glance.c.cursor = Cursor::Edit;
        for _ in 0..3 {
            glance.frame(vec![]);
        }
        let field = glance.ctx.memory(|memory| memory.focused());
        assert!(field.is_some());
        page(&mut glance.c).scroll.show("m4");
        for _ in 0..3 {
            glance.frame(vec![]);
        }
        glance.frame(vec![Event::Text(", and more".into())]);
        assert_eq!(glance.ctx.memory(|memory| memory.focused()), field);
        assert!(matches!(
            &glance.c.change,
            Change::Editing { body, .. } if body == "half done, and more"
        ));
    }

    #[test]
    fn a_conversation_without_messages_says_why() {
        let shown = |c: Conversation| {
            let bench = bench(PAGE, c);
            bench.names().join("\n")
        };
        // Nothing was written yet.
        let mut c = open();
        said(&mut c, &[]);
        assert!(shown(c).contains("This is the start of #chat."));
        // The first page didn't load.
        let mut c = Conversation::new("group", "text", Access::Writable);
        begin(&mut c, Request::Read(None)).unwrap();
        c.finish(Err(GroupError::RateLimited), Instant::now());
        let failed = shown(c);
        assert!(failed.contains("The messages didn't load") && failed.contains("Try again"));
        // The server says no.
        let mut c = open();
        begin(&mut c, Request::Refresh(None)).unwrap();
        c.finish(Err(GroupError::Forbidden), Instant::now());
        let denied = shown(c);
        assert!(denied.contains("This conversation can't be shown"));
        assert!(!denied.contains("Message #chat"));
    }

    #[test]
    fn a_search_that_finds_nothing_says_so_in_the_middle_of_the_page() {
        let searched = |mut c: Conversation| {
            begin(&mut c, Request::Search("nothing".into(), None)).unwrap();
            c.finish(answer(None, Vec::clear), Instant::now());
            page(&mut c).has_older = false;
            let mut bench = bench(PAGE, c);
            settle(&mut bench);
            bench
        };
        let bench = searched(three());
        let title = bench.text("No messages match").center();
        assert!((title.x - PAGE.x / 2.0).abs() < 1.0, "{title}");
        assert!((0.4..0.6).contains(&(title.y / PAGE.y)), "{title}");
        // Whoever searched with the keys alone hears how it went.
        assert_eq!(
            bench.spoken(),
            [
                "Results for “nothing”",
                "No messages match",
                "Try fewer or other words."
            ]
        );
        // What the user wrote doesn't go away with the history.
        let mut c = three();
        c.draft = "on my way".into();
        post(&mut c);
        c.finish(Err(GroupError::RateLimited), Instant::now());
        let bench = searched(c);
        let title = bench.text("No messages match");
        assert!(title.bottom() < bench.text("on my way").top());
        assert!(bench.has("Try again"));
    }
}
