//! The UI kit: every control, row, menu and dialog of the app, so that screens read as composition
//! and behave the same everywhere.
//!
//! What every control here does, so that screens need not think about it:
//!
//! - It has a role and a real name for assistive technology. Tests find it by that name.
//! - Enter and Space use it, and Tab reaches it in reading order.
//! - It shows a focus ring while someone moves around with the keyboard, and none after a click.
//! - It cuts long text with an ellipsis instead of growing past its space, and then shows the whole
//!   text in a tooltip.
//!
//! A screen that has to paint a control itself, such as a tile in a call, calls `widget_info` with a
//! name on its response, then [`focus_ring`] and [`tooltip`].
//!
//! Run a debug build with `CLARITY_SCENE=kit` to see all of it in every state.

use std::sync::Arc;

use egui::{
    Color32, CornerRadius, FontFamily, FontId, FontSelection, Pos2, Rect, Response, RichText, Ui,
    pos2, text::TextWrapping,
};

use crate::{
    color_emoji,
    theme::{bold, medium, mono},
};

#[cfg(any(windows, test))]
mod assist;
mod avatar;
mod bars;
mod button;
mod choice;
mod feedback;
mod field;
#[cfg(debug_assertions)]
pub mod gallery;
mod inline;
mod layer;
mod menu;
mod message;
mod motion;
mod page;
mod paint;
mod picker;
pub(crate) mod place;
mod qr;
mod row;
mod sheet;
mod suggest;
#[cfg(test)]
pub(crate) mod testing;
#[cfg(test)]
mod tests;
mod tile;
mod tools;
mod words;

#[cfg(windows)]
pub use assist::PressableTriggers;
pub use avatar::{Presence, avatar_with, initials};
pub(crate) use avatar::{paint_initials, paint_person};
pub use bars::{live_bars, seek_bars};
pub use button::{Button, IconButton, Kind, Size, answered};
pub use choice::{Select, segmented, slider, switch_row};
pub use feedback::{
    CopyButton, Tone, banner, banner_actions, centered_text, copy_code, copy_field, copy_text,
    empty_state, hear, heard, live_pill, meter, note, notice, outcome, paused_pill, saved_to,
    skeleton, skeleton_fill, spinner, status_icon, tag, waiting,
};
pub use field::{
    Field, beside_field, field_label, finder_field, labelled, search_field, select_all, submitted,
};
pub use inline::{ChipLook, EmojiLook, chip, emoji_button, emoji_face, link, thumbnail};
pub(crate) use layer::first_control;
pub use layer::{
    appeared, by_keyboard, close_layer, goes_on, ignore_second_press, install, keep_focus,
    layer_open, leads, sheet_open, starts_here, with_focus,
};
pub use menu::{
    MenuItem, context_menu, explained, menu, menu_check, menu_danger, menu_heading, menu_item,
    menu_separator, open_menu, open_popover, popover, right_click_opens, side_tooltip, tooltip,
    tooltip_with,
};
pub use message::{
    COMPOSER, COMPOSER_BUTTON, COMPOSER_CAPTION, COMPOSER_INSET, COMPOSER_TALLEST, Caption,
    MESSAGE_AVATAR, MESSAGE_BYLINE, MESSAGE_EDGE, MESSAGE_LINE, MESSAGE_PAD, MESSAGE_TEXT,
    MessageField, Written, has_cursor, message_box, message_caption, message_limit, message_name,
    said, send_button, too_long,
};
pub use motion::Motion;
pub use page::{
    SettingsGroup, SettingsRow, card, card_pair, centered_column, hairline, page_title,
    pane_header, settings_block, settings_field, settings_group, settings_link, settings_row,
    settings_skeleton, settings_switch,
};
pub use paint::focus_ring;
pub(crate) use paint::{
    describe, describe_heading, describe_layer, finish, lighten, line, put, surface,
};
pub use picker::{Grid, PICKER_WIDTH, Picker, PickerPanel, toggle_picker};
pub(crate) use place::{ends, row};
pub use place::{keyed, list_row, moves_to, near, one_stop, passed_going_back};
pub use qr::qr_card;
pub use row::{Badge, NavRow, paint_badge, section};
pub(crate) use row::{person_name, stay_in_view};
pub use sheet::{
    Actions, Choice, Confirm, Sheet, fill_window, finder_results, sheet_room, sheet_text,
    window_filled,
};
pub use suggest::{Offer, Pointed, suggest};
pub use tile::PictureTile;
pub use tools::{PictureBar, Reach, grip, hover_tools, shows_tools};
pub use words::{Words, WordsOutput};

/// Proportional text (Space Grotesk regular) at a size and color.
pub fn text(s: impl Into<String>, size: f32, color: Color32) -> RichText {
    RichText::new(s)
        .font(FontId::new(size, FontFamily::Proportional))
        .color(color)
}

/// Medium-weight text — names, labels, emphasis (Space Grotesk 500).
pub fn strong(s: impl Into<String>, size: f32, color: Color32) -> RichText {
    RichText::new(s)
        .font(FontId::new(size, medium()))
        .color(color)
}

/// Bold text — headings (Space Grotesk 700).
pub fn heading(s: impl Into<String>, size: f32, color: Color32) -> RichText {
    RichText::new(s)
        .font(FontId::new(size, bold()))
        .color(color)
}

/// Monospace text — the design's IBM Plex Mono for codes, metrics, labels.
pub fn mono_text(s: impl Into<String>, size: f32, color: Color32) -> RichText {
    RichText::new(s)
        .font(FontId::new(size, mono()))
        .color(color)
}

/// A label that cannot be selected, for titles and text on controls. Tab does not stop at it.
pub fn plain(text: RichText) -> egui::Label {
    egui::Label::new(color_emoji::label(text)).selectable(false)
}

/// A sentence or two on as many lines as they need, which cannot be selected either. No word is left
/// alone on the last line.
pub fn wrapped(ui: &mut Ui, text: RichText) -> Response {
    let valign = ui.text_valign();
    let text = color_emoji::label(text);
    let job = text.into_layout_job(ui.style(), FontSelection::Default, valign);
    let mut job = Arc::unwrap_or_clone(job);
    job.wrap = TextWrapping::wrap_at_width(ui.available_width());
    let galley = paint::paragraph(ui, job);
    ui.add(egui::Label::new(galley).selectable(false))
}

/// Fills `outer` except for `hole`, which stays unpainted, using up to four
/// axis-aligned rectangles (above, below, left of, and right of the hole).
/// The native video path uses this to keep a region of the window transparent
/// so the subsurface below shows through.
pub fn fill_around(painter: &egui::Painter, outer: Rect, hole: Rect, color: Color32) {
    let hole = hole.intersect(outer);
    if !hole.is_positive() {
        painter.rect_filled(outer, CornerRadius::ZERO, color);
        return;
    }
    let band = |min: Pos2, max: Pos2| {
        let rect = Rect::from_min_max(min, max);
        if rect.is_positive() {
            painter.rect_filled(rect, CornerRadius::ZERO, color);
        }
    };
    band(outer.left_top(), pos2(outer.right(), hole.top()));
    band(pos2(outer.left(), hole.bottom()), outer.right_bottom());
    band(
        pos2(outer.left(), hole.top()),
        pos2(hole.left(), hole.bottom()),
    );
    band(
        pos2(hole.right(), hole.top()),
        pos2(outer.right(), hole.bottom()),
    );
}
