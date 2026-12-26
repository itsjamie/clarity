//! What every page is built on: its header, or its title and the column below.

use eframe::egui::{self, Rect, vec2};

use crate::theme::Palette;

/// The top of a page. What comes next starts right under its line, so that a
/// panel at the side meets it.
pub fn page_header<L, T>(
    ui: &mut egui::Ui,
    pal: &Palette,
    leading: impl FnOnce(&mut egui::Ui) -> L,
    trailing: impl FnOnce(&mut egui::Ui) -> T,
) -> (L, T) {
    let gap = std::mem::take(&mut ui.spacing_mut().item_spacing.y);
    let shown = crate::ui::pane_header(ui, pal, leading, trailing);
    ui.spacing_mut().item_spacing.y = gap;
    shown
}

/// Where a panel at the right of a page is drawn, from the line of the header
/// down to the edge. The page makes room for it, so that it covers nothing.
pub fn side_panel(
    ui: &mut egui::Ui,
    pal: &Palette,
    id: impl std::hash::Hash + std::fmt::Debug,
    rect: Rect,
) -> egui::Ui {
    ui.painter().rect_filled(rect, 0, pal.panel);
    let line = egui::Stroke::new(1.0, pal.border_soft);
    ui.painter().vline(rect.left() + 0.5, rect.y_range(), line);
    let inside = rect.with_min_x(rect.left() + 1.0);
    let id = egui::Id::new(("side panel", id));
    // What stands on it asks what is below.
    let fill = egui::Frame::new().fill(pal.panel);
    let stack = egui::UiStackInfo::new(egui::UiKind::Frame).with_frame(fill);
    let panel = egui::UiBuilder::new().id(id).max_rect(inside);
    let mut ui = ui.new_child(panel.ui_stack_info(stack));
    ui.shrink_clip_rect(inside);
    ui
}

/// A page: its title, one line about it, and what belongs to it. Every page has
/// the same measure, in the middle of the pane, so that a wide window gets
/// equal margins and a narrow one is filled. It scrolls by its title, so another
/// section opens at its top.
pub fn page_column(
    ui: &mut egui::Ui,
    pal: &Palette,
    title: &str,
    sub: &str,
    body: impl FnOnce(&mut egui::Ui),
) {
    const MEASURE: f32 = 720.0;
    const SIDE: f32 = 32.0;
    const ABOVE: f32 = 24.0;
    const BELOW: f32 = 40.0;
    egui::ScrollArea::vertical()
        .id_salt(("page", title))
        .auto_shrink([false, false])
        .show(ui, |ui| {
            let pane = ui.available_rect_before_wrap();
            let width = (pane.width() - 2.0 * SIDE).min(MEASURE);
            let left = ((pane.width() - width) / 2.0).round();
            let column = Rect::from_min_size(
                pane.min + vec2(left, ABOVE),
                vec2(width, (pane.height() - ABOVE).max(0.0)),
            );
            // No control of another page is one of this, or it would have the focus here.
            let page = egui::UiBuilder::new().id_salt(title).max_rect(column);
            ui.scope_builder(page, |ui| {
                ui.spacing_mut().item_spacing.y = 16.0;
                // A banner above the page leaves its controls alone.
                let title = |ui: &mut egui::Ui| crate::ui::page_title(ui, pal, title, sub);
                crate::ui::starts_here(&crate::ui::keyed(ui, "title", title));
                crate::ui::keyed(ui, "body", body);
                crate::ui::keep_focus(ui);
            });
            ui.add_space(BELOW);
        });
}
