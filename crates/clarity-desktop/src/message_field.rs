//! A field to write a message in. Where the message has a friend code, the field shows the name.
//! It offers people while somebody types "@", and emoji after ":".
use super::{
    Keep, MAX_MESSAGE_BYTES,
    emoji::name_of,
    mentions::{self, Directory, Picking, Sign, Typed},
    view::Here,
};
use crate::ui::{MessageField, Offer, Pointed, Written, has_cursor, suggest, too_long};
use clarity_protocol::emoji::find;
use egui::{
    EventFilter, Id, Key, Modifiers, Rect, TextEdit, Ui,
    text::{CCursor, CCursorRange},
};

pub(super) struct Field<'a> {
    pub id: Id,
    /// What a screen reader calls it.
    pub name: &'a str,
    /// Stands in the empty field.
    pub hint: &'a str,
    /// What the server would get.
    pub body: &'a mut String,
    pub picking: &'a mut Picking,
    /// Gets the emoji that somebody wrote.
    pub keeps: &'a mut Vec<Keep>,
    /// It takes the cursor now.
    pub arrives: bool,
}

/// Where the cursor is, or the end of what is selected, in characters.
fn cursor(ctx: &egui::Context, id: Id) -> Option<usize> {
    let state = TextEdit::load_state(ctx, id)?;
    Some(state.cursor.char_range()?.primary.index.0)
}

fn put_cursor(ctx: &egui::Context, id: Id, at: usize) {
    let mut state = TextEdit::load_state(ctx, id).unwrap_or_default();
    let place = CCursorRange::one(CCursor::new(at));
    state.cursor.set_char_range(Some(place));
    state.store(ctx, id);
}

impl Field<'_> {
    pub fn show(self, ui: &mut Ui, here: Here, names: &Directory) -> Written {
        let id = self.id;
        if self.arrives {
            // Now, so that it gets what is typed in this very frame.
            ui.memory_mut(|memory| memory.request_focus(id));
        }
        let before = names.shown(self.body);
        let mut shown = before.clone();
        if has_cursor(ui, id) {
            let choice = pick_with_keys(ui, here, names, id, &mut shown, self.picking);
            self.keeps.extend(choice);
        }
        let was = shown.clone();
        let marks = |text: &str| names.marks(text).into_iter().map(|(at, _)| at).collect();
        let written = MessageField {
            id,
            name: self.name,
            hint: self.hint,
            text: &mut shown,
            arrives: self.arrives,
            tab_taken: self.picking.is_open(),
        }
        .show(ui, here.pal, marks);
        if shown != was {
            self.keeps.extend(convert(ui.ctx(), id, &was, &mut shown));
        }
        if shown != before {
            *self.body = names.coded(&shown);
        }
        if has_cursor(ui, id) {
            follow(ui, here, id, &shown, self.picking);
        }
        written
    }
}

/// Turns ":joy:" into the emoji as soon as the second colon is there.
fn convert(ctx: &egui::Context, id: Id, was: &str, shown: &mut String) -> Option<Keep> {
    let at = cursor(ctx, id)?;
    let (place, emoji) = mentions::between_colons(was, shown, at)?;
    let typed = shown[place.clone()].chars().count();
    shown.replace_range(place, emoji);
    put_cursor(ctx, id, at - typed + emoji.chars().count());
    ctx.request_repaint();
    Some(Keep::Used(emoji))
}

/// What to remember of a choice from the list.
fn used(typed: &Typed, choice: &str) -> Option<Keep> {
    let emoji = find(choice).filter(|_| typed.sign == Sign::Emoji);
    emoji.map(|emoji| Keep::Used(emoji.text))
}

/// While the list is open it owns these keys. Read before the field gets them.
fn pick_with_keys(
    ui: &Ui,
    here: Here,
    names: &Directory,
    id: Id,
    shown: &mut String,
    picking: &mut Picking,
) -> Option<Keep> {
    let Picking::Open { chosen, .. } = *picking else {
        return None;
    };
    let at = cursor(ui.ctx(), id).unwrap_or_default();
    let typed = Typed::before(shown, at)?;
    let fits = typed.fits(&here);
    if fits.is_empty() {
        // Whoever was on offer has just left.
        return None;
    }
    let pressed = |key| ui.input_mut(|input| input.consume_key(Modifiers::NONE, key));
    if pressed(Key::ArrowDown) {
        picking.step(true, fits.len());
    } else if pressed(Key::ArrowUp) {
        picking.step(false, fits.len());
    } else if (pressed(Key::Enter) || pressed(Key::Tab))
        && let Some(choice) = fits.get(chosen)
    {
        let (text, at) = mentions::put(shown, &typed, names, choice);
        let used = used(&typed, choice);
        *shown = text;
        put_cursor(ui.ctx(), id, at);
        picking.settle();
        return used;
    }
    None
}

/// The text and the cursor are as the user left them in this frame.
fn follow(ui: &Ui, here: Here, id: Id, shown: &str, picking: &mut Picking) {
    let at = cursor(ui.ctx(), id).unwrap_or_default();
    let typed = Typed::before(shown, at);
    let count = typed.as_ref().map_or(0, |typed| typed.fits(&here).len());
    let was = picking.is_open();
    picking.follow(typed.map(|typed| typed.place), count);
    if picking.is_open() && !was {
        // Tab picks from now on, even if it comes before the next frame.
        let keys = EventFilter {
            tab: true,
            horizontal_arrows: true,
            vertical_arrows: true,
            escape: false,
        };
        ui.memory_mut(|memory| memory.set_focus_lock_filter(id, keys));
        ui.ctx().request_repaint();
    }
}

/// The list above `over`, the box around the field. Call it after the field. Returns what to
/// remember.
pub(super) fn offer(
    ui: &Ui,
    here: Here,
    names: &Directory,
    written: &Written,
    over: Rect,
    (body, picking): (&mut String, &mut Picking),
) -> Option<Keep> {
    let Picking::Open { chosen, .. } = *picking else {
        return None;
    };
    let id = written.response.id;
    let shown = names.shown(body);
    let at = cursor(ui.ctx(), id).unwrap_or_default();
    let typed = Typed::before(&shown, at);
    let Some(typed) = typed.filter(|_| ui.is_enabled()) else {
        picking.settle();
        return None;
    };
    let fits = typed.fits(&here);
    let called: Vec<_> = fits.iter().map(|emoji| name_of(emoji)).collect();
    let offers: Vec<_> = fits
        .iter()
        .zip(&called)
        .map(|(choice, called)| match typed.sign {
            Sign::Emoji => Offer {
                key: choice,
                name: called,
                emoji: Some(choice),
                detail: None,
            },
            Sign::People => {
                let name = here.names.of(choice);
                // Two people can have one name. The code tells who is who.
                let twins = fits.iter().filter(|other| here.names.of(other) == name);
                Offer {
                    key: choice,
                    name,
                    emoji: None,
                    detail: (twins.count() > 1).then_some(*choice),
                }
            }
        })
        .collect();
    let title = match typed.sign {
        Sign::People => "People",
        Sign::Emoji => "Emoji",
    };
    let field = &written.response;
    match suggest(ui, here.pal, field, over, title, &offers, chosen) {
        Some(Pointed::Over(row)) => {
            picking.choose(row);
            ui.ctx().request_repaint();
        }
        Some(Pointed::Picked(row)) => {
            let (text, at) = mentions::put(&shown, &typed, names, fits[row]);
            *body = names.coded(&text);
            put_cursor(ui.ctx(), id, at);
            field.request_focus();
            picking.settle();
            return used(&typed, fits[row]);
        }
        None if !has_cursor(ui, id) => picking.follow(None, 0),
        None => {}
    }
    None
}

/// Puts text where the cursor is, in place of what is selected there, and goes on after it. The
/// field gets the focus, unless somebody goes on picking (`stays`).
pub(super) fn insert(
    ctx: &egui::Context,
    id: Id,
    names: &Directory,
    body: &mut String,
    text: &str,
    stays: bool,
) {
    let mut shown = names.shown(body);
    let end = shown.chars().count();
    let state = TextEdit::load_state(ctx, id).unwrap_or_default();
    let range = state.cursor.char_range().map_or(end..end, |range| {
        let range = range.as_sorted_char_range();
        range.start.0..range.end.0
    });
    let at = insert_at(&mut shown, range, text);
    *body = names.coded(&shown);
    put_cursor(ctx, id, at);
    if !stays {
        ctx.memory_mut(|memory| memory.request_focus(id));
    }
    ctx.request_repaint();
}

fn insert_at(draft: &mut String, range: std::ops::Range<usize>, text: &str) -> usize {
    let start = range.start.min(draft.chars().count());
    let end = range.end.min(draft.chars().count());
    let byte = |n| draft.char_indices().nth(n).map_or(draft.len(), |(i, _)| i);
    draft.replace_range(byte(start)..byte(end), text);
    start + text.chars().count()
}

/// What is wrong with a message that the server would not take. The server counts bytes, and people
/// count characters, so this says how many of them to take off the end before they can `send` or
/// `save` it.
pub(super) fn limit(text: &str, does: &str) -> Option<String> {
    let ends = text.char_indices().map(|(at, ch)| at + ch.len_utf8());
    let over = ends.filter(|end| *end > MAX_MESSAGE_BYTES).count();
    (over > 0).then(|| too_long(over, does))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn emoji_insertion_replaces_unicode_selection() {
        let mut draft = "a🙂bc".to_owned();
        assert_eq!(insert_at(&mut draft, 1..3, "❤"), 2);
        assert_eq!(draft, "a❤c");
    }

    #[test]
    fn a_long_text_says_how_many_characters_have_to_go() {
        let limit = |text: &str| limit(text, "save");
        assert_eq!(limit(&"a".repeat(MAX_MESSAGE_BYTES)), None);
        let long = limit(&"a".repeat(MAX_MESSAGE_BYTES + 12));
        let says = |over| format!("Too long by {over}. Shorten it to save it.");
        assert_eq!(long, Some(says(12)));
        // Each of these takes four bytes.
        let faces = limit(&"🙂".repeat(MAX_MESSAGE_BYTES / 4 + 1));
        assert_eq!(faces, Some(says(1)));
    }
}
