//! The message box: the text, what goes out with it, and who can read it.
use super::{
    Add, Conversation, Cursor, Keep,
    emoji::Picked,
    field::{self, Field},
    files::{self, Act, Pressed},
    mentions::Directory,
    tidy,
    view::Here,
    words,
};
use crate::{
    film::fit,
    gifs::Gifs,
    icons::{self, Icon},
    theme::CARD_RADIUS,
    ui::{
        COMPOSER as ROW, COMPOSER_BUTTON as SIDE, COMPOSER_CAPTION as CAPTION,
        COMPOSER_INSET as EDGE, Caption, IconButton, has_cursor, heard, ignore_second_press,
        message_box, message_caption, plain, send_button, spinner, text, tooltip, wrapped,
    },
};
use egui::{
    Align, Color32, Id, Key, Layout, Modifiers, Rect, Sense, Shape, Stroke, TextureHandle, Ui,
    UiBuilder, Vec2, layers::ShapeIdx, pos2, vec2,
};

/// Between the buttons behind the text.
const BETWEEN: f32 = 2.0;
/// The side of the buttons in a strip.
pub(super) const SMALL: f32 = 28.0;
/// The box of a conversation that was never drawn, with the line under it.
pub(super) const USUAL: f32 = ROW + CAPTION;

/// What stands in front of the words of a [`Strip`].
pub(super) enum Lead<'a> {
    Icon(Icon, Color32),
    Picture(&'a TextureHandle),
    Busy,
}

/// Something that goes out with the text, or went wrong with it. It lies in the box above the text,
/// with a line below it.
pub(super) struct Strip<'a> {
    pub lead: Lead<'a>,
    pub words: &'a str,
    /// What went wrong. Takes as many lines as it needs, and is heard with the words.
    pub why: Option<&'a str>,
    /// The text that goes with it, of which one line is enough.
    pub said: Option<&'a str>,
    /// What to know before sending it. Takes as many lines as it needs.
    pub more: Option<&'a str>,
    /// How wide its buttons are together.
    pub room: f32,
}

impl Strip<'_> {
    pub fn show<R>(self, ui: &mut Ui, here: Here, buttons: impl FnOnce(&mut Ui) -> R) -> R {
        const LINE: f32 = 36.0;
        const PAD: f32 = 12.0;
        let pal = here.pal;
        let start = ui.cursor().min;
        let width = ui.available_width();
        let (lead, line) = match self.lead {
            Lead::Picture(_) => (vec2(56.0, 40.0), 52.0),
            _ => (Vec2::splat(16.0), LINE),
        };
        let middle = start.y + line / 2.0;
        let square = Rect::from_center_size(pos2(start.x + PAD + lead.x / 2.0, middle), lead);
        match self.lead {
            Lead::Icon(icon, color) => icons::paint(ui, icon, square, color),
            Lead::Busy => {
                let place = UiBuilder::new().max_rect(square);
                spinner(&mut ui.new_child(place), pal, square.width());
            }
            Lead::Picture(picture) => {
                let place = fit(square, picture.size_vec2());
                egui::Image::new(picture)
                    .corner_radius(4)
                    .paint_at(ui, place);
            }
        }
        let left = square.right() + 10.0;
        let right = start.x + width - EDGE - self.room;
        let column = Rect::from_min_max(pos2(left, start.y), pos2(right - 8.0, start.y + 200.0));
        let mut column = ui.new_child(UiBuilder::new().max_rect(column));
        column.spacing_mut().item_spacing.y = 0.0;
        let row = Layout::left_to_right(Align::Center);
        let size = vec2(column.available_width(), line);
        column.allocate_ui_with_layout(size, row, |ui| {
            ui.set_min_height(line);
            let words = ui.add(plain(text(self.words, 12.5, pal.text)).truncate());
            if let Lead::Icon(Icon::Warning, _) = self.lead {
                heard(&words);
            }
        });
        if self.why.is_some() || self.said.is_some() || self.more.is_some() {
            let small = |words| {
                let words = text(words, 12.0, pal.text_muted);
                plain(words.line_height(Some(16.0)))
            };
            // Close to the words it belongs to.
            column.add_space(-8.0);
            if let Some(why) = self.why {
                heard(&column.add(small(why).wrap()));
            }
            if let Some(said) = self.said {
                column.add(small(said).truncate());
            }
            if let Some(more) = self.more {
                column.add(small(more).wrap());
            }
            column.add_space(10.0);
        }
        let height = column.min_rect().height().max(line);
        let place = Rect::from_min_size(pos2(right, start.y), vec2(self.room, line));
        let mut end = ui.new_child(UiBuilder::new().max_rect(place).layout(row));
        end.spacing_mut().item_spacing.x = 4.0;
        let given = buttons(&mut end);
        let whole = Rect::from_min_size(start, vec2(width, height));
        ui.allocate_rect(whole, Sense::hover());
        ui.painter().hline(
            whole.x_range().shrink(1.0),
            whole.bottom() - 0.5,
            Stroke::new(1.0, pal.border_soft),
        );
        given
    }
}

impl Conversation {
    pub(super) fn composer_id(&self) -> Id {
        Id::new(("channel composer", self.editor))
    }

    /// The box and the line under it, at the end of `ui`. It never gets taller than `tallest`.
    /// Returns what the user wants to record.
    pub(super) fn composer(
        &mut self,
        ui: &mut Ui,
        here: Here,
        names: &Directory,
        tallest: f32,
    ) -> Option<Add> {
        let pal = here.pal;
        ui.spacing_mut().item_spacing.y = 0.0;
        let below = ui.painter().add(Shape::Noop);
        let top = ui.cursor().top();
        // A click beside the text, such as on the edge of a full box, is meant for the text.
        let all = ui.max_rect();
        let all = all.with_max_y(all.bottom() - CAPTION);
        if ui
            .interact(all, ui.id().with("back"), Sense::CLICK)
            .clicked()
        {
            self.cursor = Cursor::Composer;
        }
        if self.change.notice(ui, here) {
            self.cursor = Cursor::Composer;
        }
        self.reply_strip(ui, here);
        let mut review = None;
        match self.files.strip(ui, here) {
            Some(Pressed::Back(parcel)) => self.put_back(&parcel.caption, parcel.answers),
            Some(Pressed::Done) => self.cursor = Cursor::Composer,
            Some(Pressed::Review) => review = Some(Add::Review),
            None => {}
        }
        if self.files.has_voice() {
            self.recorder(ui, here, below, top);
            return None;
        }
        let (left, right) = (ui.max_rect().left(), ui.max_rect().right());
        let start = ui.cursor().top();
        // Where the box ends, unless its height is changing in this very pass.
        let end = (ui.max_rect().bottom() - CAPTION).max(start + ROW);
        let button =
            |left: f32| Rect::from_min_size(pos2(left, end - ROW + EDGE), Vec2::splat(SIDE));
        let mut place = ui.new_child(UiBuilder::new().max_rect(button(left + EDGE)));
        let add = self.files.add(&mut place, here, SIDE);
        if add == Some(Add::File) {
            // For when the file window is closed again. Enter sends the file then.
            self.cursor = Cursor::Composer;
        }
        // "Send" is there only when there is something to send.
        let ready = self.sendable(&tidy(&self.draft));
        let count = 1 + usize::from(here.group.gifs.is_some()) + usize::from(ready);
        let tools = right - EDGE - count as f32 * (SIDE + BETWEEN) + BETWEEN;
        let most = (tallest - (start - top) - CAPTION).max(ROW);
        let field = Rect::from_min_max(
            pos2(left + 2.0 * EDGE + SIDE, start),
            pos2(tools - EDGE, start + most),
        );
        let hint = match &here.group.direct {
            Some(direct) => format!("Message {}", here.names.of(&direct.peer)),
            None => format!("Message #{}", here.channel.name),
        };
        let mut place = ui.new_child(UiBuilder::new().max_rect(field));
        if self.goes_up(ui) {
            self.edit_last(here.me);
        }
        let arrives = self.cursor.arrives(Cursor::Composer);
        if arrives && ui.input(|input| input.key_pressed(Key::Enter)) {
            // Enter on something else brought it here, such as "Reply". The second press of somebody
            // who presses twice must not send what waits in the box.
            ignore_second_press(ui.ctx());
        }
        // Nothing ever turns the field off, so typing goes on through every request.
        let written = Field {
            id: self.composer_id(),
            name: &hint,
            hint: &hint,
            body: &mut self.draft,
            picking: &mut self.picking,
            keeps: &mut self.keeps,
            arrives,
        }
        .show(&mut place, here, names);
        if written.response.gained_focus() {
            self.cursor = Cursor::Here;
        }
        self.files.take_paste(ui, written.response.has_focus());
        let tall = place.min_rect().height().max(ROW);
        let row = egui::Rangef::new(tools, right - EDGE);
        let place = Rect::from_x_y_ranges(row, button(tools).y_range());
        let across = Layout::left_to_right(Align::Center);
        let mut place = ui.new_child(UiBuilder::new().max_rect(place).layout(across));
        place.spacing_mut().item_spacing.x = BETWEEN;
        let whole = Rect::from_min_max(pos2(left, top), pos2(right, start + tall));
        self.pickers(&mut place, here, names, whole);
        if (ready && send_button(&mut place, pal)) || written.enter {
            self.post();
            ui.ctx().request_repaint();
        }
        let now = tidy(&self.draft);
        if self.sendable(&now) != ready {
            ui.ctx()
                .request_discard("\"Send\" comes or goes with what was just typed");
            ui.ctx().request_repaint();
        }
        let wrong = field::limit(&now, "send");
        let writes = written.response.has_focus();
        message_box(ui, pal, below, whole, wrong.is_some(), writes);
        let writing = (&mut self.draft, &mut self.picking);
        let used = field::offer(ui, here, names, &written, whole, writing);
        self.keeps.extend(used);
        ui.allocate_rect(whole.with_min_y(start), Sense::hover());
        if let Some(wrong) = wrong {
            message_caption(ui, pal, Caption::Wrong(&wrong));
        } else {
            let line = audience(here, |ways| {
                message_caption(ui, pal, Caption::Readers(ways))
            });
            tooltip(line, pal, &storage(here), None);
        }
        review.or(add.filter(|add| *add != Add::File))
    }

    /// Whether Up was pressed in the empty field.
    fn goes_up(&self, ui: &Ui) -> bool {
        let up = |input: &mut egui::InputState| {
            input.modifiers.is_none() && input.consume_key(Modifiers::NONE, Key::ArrowUp)
        };
        self.draft.is_empty() && has_cursor(ui, self.composer_id()) && ui.input_mut(up)
    }

    /// Edits the last message of your own, or goes on with an open edit.
    fn edit_last(&mut self, me: &str) {
        // One on its way is the last one, and nobody can edit it yet.
        let latest = self.state.page_mut().filter(|page| page.is_latest());
        let Some(page) = latest.filter(|_| self.outbox.is_empty()) else {
            return;
        };
        let begins = self.change.free();
        let wanted = page.messages.iter().rfind(|message| match begins {
            true => message.author == me && message.revision.is_some(),
            false => self.change.edits(message),
        });
        let Some(message) = wanted else { return };
        if begins {
            self.change.start(message, me, true);
        }
        let id = message.id.clone();
        if !page.shows(&id) {
            page.scroll.show(&id);
        }
        self.cursor = Cursor::Edit;
    }

    /// GIF and emoji, behind the text. `around` is the whole box, which their panels stay off.
    fn pickers(&mut self, ui: &mut Ui, here: Here, names: &Directory, around: Rect) {
        if let Some(gifs) = here.gifs {
            self.gif_button(ui, here, gifs, around);
        }
        let smile = IconButton::new(Icon::Smile, "Add an emoji").show(ui, here.pal);
        let id = self.composer_id();
        let picked = self.emoji.write(ui, here, &smile, id, around);
        if let Some(Picked::Emoji { text, stays }) = picked {
            field::insert(ui.ctx(), id, names, &mut self.draft, text, stays);
            self.keeps.push(Keep::Used(text));
        }
    }

    /// Picking a GIF sends it, and what is in the box stays there.
    fn gif_button(&mut self, ui: &mut Ui, here: Here, gifs: &Gifs, around: Rect) {
        // The strip above the text says that the message to answer is gone.
        let ready = self.answers();
        if !ready && gifs.is_picking() {
            // The panel closes, and the cursor must not stay in it.
            self.cursor = Cursor::Composer;
        }
        let picked = ui.add_enabled_ui(ready, |ui| {
            let button = IconButton::new(Icon::Gif, "Add a GIF").show(ui, here.pal);
            gifs.pick(ui, here.pal, &button, self.composer_id(), around)
        });
        if let Some(gif) = picked.inner {
            self.post_gif(&gif);
            ui.ctx().request_repaint();
        }
    }

    /// The recorder, in place of the text and its buttons. What was written waits.
    fn recorder(&mut self, ui: &mut Ui, here: Here, below: ShapeIdx, top: f32) {
        let pal = here.pal;
        let keys = self.cursor.arrives(Cursor::Composer);
        let act = self.files.voice_row(ui, here, keys);
        if act.is_some() {
            // It could send the text that comes back, or what nobody has listened to yet.
            ignore_second_press(ui.ctx());
        }
        let edges = ui.max_rect().x_range();
        let whole = Rect::from_x_y_ranges(edges, top..=ui.cursor().top());
        message_box(ui, pal, below, whole, false, false);
        let muted = "You're muted in the call";
        let kept = files::audience(here.group.direct.is_some());
        if let Some(why) = self.files.voice_failure(here) {
            message_caption(ui, pal, Caption::Wrong(why));
        } else if let Some(note) = self.files.voice_note() {
            heard(&message_caption(ui, pal, Caption::Readers(&[note])));
        } else if here.in_call && self.files.hears() {
            let both = format!("{muted}. {kept}");
            message_caption(ui, pal, Caption::Readers(&[&both, muted]));
        } else {
            let ways = [kept, "Shared for up to 7 days"];
            message_caption(ui, pal, Caption::Readers(&ways));
        }
        match act {
            Some(Act::Send) => self.post(),
            Some(Act::Cancel) => {
                self.files.discard_voice();
                self.cursor = Cursor::Composer;
            }
            Some(Act::Stay) => self.cursor = Cursor::Composer,
            None => {}
        }
    }

    fn reply_strip(&mut self, ui: &mut Ui, here: Here) {
        let Some(answered) = self.reply.answered() else {
            return;
        };
        let lost = self
            .state
            .page()
            .is_some_and(|page| !self.reply.valid_on(page));
        let said = words::line(&here, &answered.body);
        let line = if lost {
            "The message you are answering changed or is gone.".into()
        } else if answered.author == here.me {
            format!("Replying to yourself: {said}")
        } else {
            let author = here.names.author(here.group, &answered.author).name;
            format!("Replying to {author}: {said}")
        };
        let strip = Strip {
            lead: match lost {
                true => Lead::Icon(Icon::Warning, here.pal.amber),
                false => Lead::Icon(Icon::Reply, here.pal.text_muted),
            },
            words: &line,
            why: None,
            said: None,
            more: None,
            room: SMALL,
        };
        let cancelled = strip.show(ui, here, |ui| {
            let cancel = IconButton::new(Icon::Close, "Cancel reply").size(SMALL);
            cancel.show(ui, here.pal).clicked()
        });
        if cancelled {
            self.reply.clear();
            self.cursor = Cursor::Composer;
        }
    }
}

/// Who reads what is written here, in full and as said where that has no room. Always in view.
fn audience<T>(here: Here, say: impl FnOnce(&[&str]) -> T) -> T {
    match &here.group.direct {
        Some(_) => say(&[
            "Visible to you both, and to whoever runs the server",
            "You both and whoever runs the server",
        ]),
        None => {
            let group = &here.group.name;
            say(&[
                &format!("Visible to everyone in {group}, now and later"),
                &format!("Everyone in {group}, now and later"),
            ])
        }
    }
}

/// The full disclosure, also at the top of every conversation.
pub(super) fn storage(here: Here) -> String {
    match &here.group.direct {
        // Whoever ended it can't read it any more.
        Some(_) if crate::groups::direct::archive(here.group).is_some() => {
            "Messages are saved on your server. You and whoever runs the server can read them."
                .into()
        }
        Some(direct) => format!(
            "Messages are saved on your server. You, {} and whoever runs the server can read them.",
            here.names.of(&direct.peer)
        ),
        None => "Messages are saved on your server. Current and future members, and whoever runs \
                 the server, can read them."
            .into(),
    }
}

/// In place of the box once a direct message has ended.
pub(super) fn ended(ui: &mut Ui, here: Here) {
    let Some(direct) = &here.group.direct else {
        return;
    };
    let peer = here.names.of(&direct.peer);
    let how = format!(
        "You and whoever runs the server can still read it. To write again, message {peer} from a \
         group you share."
    );
    egui::Frame::NONE
        .fill(here.pal.card)
        .stroke(Stroke::new(1.0, here.pal.border_soft))
        .corner_radius(CARD_RADIUS)
        .inner_margin(egui::Margin::symmetric(16, 12))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing.y = 2.0;
            let when = crate::groups::direct::archive_label(direct.ended_at);
            wrapped(ui, text(when, 13.5, here.pal.text));
            wrapped(ui, text(how, 12.5, here.pal.text_muted));
        });
    ui.add_space(12.0);
}
