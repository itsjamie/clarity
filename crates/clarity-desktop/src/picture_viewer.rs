//! A picture of a conversation in the whole window. The original is fetched for it, so it is as
//! sharp as it was shared.
use super::{
    files::{Enclosed, Fetch, UNSHOWN, Work, fetch_error, io},
    pictures::Shared,
};
use crate::{
    icons::Icon,
    theme::Palette,
    ui::{
        IconButton, Sheet, Tone, banner, describe, focus_ring, heard, plain, saved_to, sheet_room,
        spinner, text,
    },
};
use clarity_client::presence::FileClient;
use egui::{
    Align, Align2, CursorIcon, EventFilter, Frame, Key, Layout, Margin, Rect, Response, Sense,
    TextureHandle, Ui, UiBuilder, Vec2, accesskit, emath::GuiRounding as _, vec2,
};
use std::path::PathBuf;
use tokio::runtime::Handle;

/// How a picture stands in the window.
///
/// ```text
/// Fit    --pressed, while the window is too small for all of its pixels--> Actual
/// Actual --pressed, or the window became large enough--------------------> Fit
/// ```
///
/// No terminal state: it goes with the view.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Zoom {
    /// All of it is in view.
    Fit,
    /// Every one of its pixels has one of the screen, and it goes on outside of the window. This
    /// part of it is in the middle, from 0 to 1.
    Actual(Vec2),
}

impl Zoom {
    /// The picture was pressed at this part of it. `own` is how large it is with all its pixels.
    fn pressed(self, at: Vec2, own: Vec2, stage: Vec2) -> Self {
        match self {
            Self::Fit => Self::Actual(at).kept(own, stage),
            Self::Actual(_) => Self::Fit,
        }
    }

    /// Somebody moved it by so much.
    fn moved(self, by: Vec2, own: Vec2, stage: Vec2) -> Self {
        match self {
            Self::Actual(middle) => Self::Actual(middle - by / own).kept(own, stage),
            Self::Fit => Self::Fit,
        }
    }

    /// Never shows a gap beside it that could be picture, also when the window changes.
    fn kept(self, own: Vec2, stage: Vec2) -> Self {
        let Self::Actual(middle) = self else {
            return self;
        };
        if !cut(own, stage) {
            return Self::Fit;
        }
        let edge = (stage / own / 2.0).min(Vec2::splat(0.5));
        Self::Actual(middle.clamp(edge, Vec2::splat(1.0) - edge))
    }
}

/// Whether there is no room for all pixels.
fn cut(own: Vec2, stage: Vec2) -> bool {
    own.x > stage.x + 0.5 || own.y > stage.y + 0.5
}

/// The original, and one with as many pixels as the window has. A graphics card leaves pixels out
/// when it makes a picture much smaller.
pub(super) struct Original {
    whole: TextureHandle,
    fit: TextureHandle,
}

/// The picture that somebody opened. Closing it, or the end of its message, is the only end.
pub(in crate::groups) struct Viewer {
    pub(super) shared: Shared,
    name: String,
    about: String,
    original: Fetch<Original>,
    zoom: Zoom,
}

/// What somebody wants from the conversation behind it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Ask {
    Close,
    Save,
}

/// The server makes no small picture larger than this, and leaves the ones alone that are smaller.
const SMALL: f32 = 384.0;
const ICON: f32 = 28.0;
/// Between two icons.
const GAP: f32 = 4.0;
const TOOLS: f32 = 2.0 * (ICON + GAP);

impl Viewer {
    pub(super) fn new(shared: Shared, name: &str, about: String) -> Self {
        Self {
            shared,
            name: name.to_owned(),
            about,
            original: Fetch::Going(Work::Due),
            zoom: Zoom::Fit,
        }
    }

    pub(in crate::groups) fn shared(&self) -> &Shared {
        &self.shared
    }

    pub(in crate::groups) fn drive(
        &mut self,
        ctx: &egui::Context,
        runtime: Option<&Handle>,
        client: impl FnOnce() -> Option<FileClient>,
    ) {
        self.original.poll();
        if let Fetch::Going(work) = &mut self.original {
            let (shown, shared) = (ctx.clone(), self.shared.clone());
            work.start(ctx, runtime, || Some(load(client()?, shown, shared)));
        }
    }

    /// Draws it over the window. `small` stands in until the original is here. `saving` is what
    /// became of the last press on "Download".
    pub(super) fn show(
        &mut self,
        ctx: &egui::Context,
        pal: &Palette,
        small: Option<&TextureHandle>,
        saving: Option<&Fetch<PathBuf>>,
    ) -> Option<Ask> {
        let sheet = Sheet::new("picture", &self.name).subtitle(&self.about);
        let sheet = sheet.width(f32::INFINITY).close_icon().beside(TOOLS);
        let (original, zoom, name) = (&mut self.original, &mut self.zoom, &self.name);
        let out = sheet.show(ctx, pal, |ui| {
            let content = ui.min_rect();
            let height = content.top() + sheet_room(ctx) - ui.cursor().top();
            let size = vec2(ui.available_width(), height.max(80.0));
            // Not a stop for the keyboard, which has Esc.
            let (stage, behind) = ui.allocate_exact_size(size, Sense::CLICK);
            let mut ask = behind.clicked().then_some(Ask::Close);
            // With all its pixels, when there is no room for them.
            let own = match &*original {
                Fetch::Done(done) => Some(done.whole.size_vec2() / ctx.pixels_per_point()),
                _ => None,
            };
            let large = own.filter(|own| cut(*own, stage.size()));
            *zoom = large.map_or(Zoom::Fit, |own| zoom.kept(own, stage.size()));
            let corner = vec2(content.left() + ui.available_width(), content.top());
            // The close icon stands in the corner.
            let corner = corner.to_pos2() - vec2(TOOLS + ICON - 6.0, 2.0);
            let place = Rect::from_min_size(corner, vec2(TOOLS - GAP, ICON));
            let row = Layout::right_to_left(Align::Center);
            let mut tools = ui.new_child(UiBuilder::new().max_rect(place).layout(row));
            tools.spacing_mut().item_spacing.x = GAP;
            let save = IconButton::new(Icon::Download, "Download").size(ICON);
            let save = save.busy(matches!(saving, Some(Fetch::Going(_))));
            if save.show(&mut tools, pal).clicked() {
                ask = Some(Ask::Save);
            }
            if let Some(own) = large {
                let button = IconButton::new(Icon::Fit, "Actual size").size(ICON);
                let button = button.pressed(matches!(zoom, Zoom::Actual(_)));
                if button.show(&mut tools, pal).clicked() {
                    *zoom = zoom.pressed(Vec2::splat(0.5), own, stage.size());
                }
            }
            match (&*original, large, small) {
                (Fetch::Done(done), Some(own), _) => picture(ui, stage, done, own, zoom, name),
                (Fetch::Done(done), None, _) => {
                    still(ui, stage, &done.fit, done.whole.size_vec2(), name);
                }
                (_, _, Some(small)) => {
                    let own = small.size_vec2();
                    // Only a smaller one is all there is of it.
                    let least = match own.max_elem() < SMALL {
                        true => 1.0,
                        false => f32::INFINITY,
                    };
                    let scale = (stage.size() / own).min_elem().min(least);
                    still(ui, stage, small, own * scale, name);
                }
                _ => {}
            }
            if notes(ui, pal, stage, original, saving) {
                *original = Fetch::Going(Work::Due);
            }
            ask
        });
        match out.dismissed {
            true => Some(Ask::Close),
            false => out.inner,
        }
    }
}

/// A picture that has no more to show, in the middle and `own` points large if there is room.
fn still(ui: &mut Ui, stage: Rect, picture: &TextureHandle, own: Vec2, name: &str) {
    let scale = (stage.size() / own.max(Vec2::splat(1.0))).min_elem();
    let place = Rect::from_center_size(stage.center(), own * scale.min(1.0));
    // A press on it is not one beside it.
    let shown = ui.interact(place, ui.id().with("picture"), Sense::CLICK);
    describe(&shown, |node| {
        node.set_role(accesskit::Role::Image);
        node.set_label(name);
    });
    egui::Image::new(picture).paint_at(ui, place);
}

/// A picture with more pixels than there is room for. A press shows them where it was, and another
/// one all of it again. Dragging, the wheel and the arrow keys move it.
fn picture(ui: &mut Ui, stage: Rect, original: &Original, own: Vec2, zoom: &mut Zoom, name: &str) {
    let (picture, place) = match *zoom {
        Zoom::Fit => {
            let scale = (stage.size() / own).min_elem();
            let place = Rect::from_center_size(stage.center(), own * scale);
            (&original.fit, place)
        }
        Zoom::Actual(middle) => {
            // Between two pixels of the screen it would blur.
            let corner = stage.center() - middle * own;
            let corner = corner.round_to_pixels(ui.pixels_per_point());
            let place = Rect::from_min_size(corner, own);
            (&original.whole, place)
        }
    };
    let seen = place.intersect(stage);
    let shown = ui.interact(seen, ui.id().with("picture"), Sense::click_and_drag());
    let large = matches!(zoom, Zoom::Actual(_));
    describe(&shown, |node| {
        node.set_role(accesskit::Role::Image);
        node.set_label(name);
    });
    let mut painted = ui.new_child(UiBuilder::new().max_rect(stage));
    painted.shrink_clip_rect(stage);
    egui::Image::new(picture).paint_at(&painted, place);
    focus_ring(ui, seen, 4.0, &shown);
    if shown.clicked() {
        let at = shown.interact_pointer_pos().unwrap_or(seen.center());
        *zoom = zoom.pressed((at - place.min) / place.size(), own, stage.size());
    } else if large {
        let by = shown.drag_delta() + turned(ui, &shown, stage.size());
        *zoom = zoom.moved(by, own, stage.size());
    }
    shown.on_hover_cursor(match large {
        true => CursorIcon::ZoomOut,
        false => CursorIcon::ZoomIn,
    });
}

/// How far the wheel and the arrow keys move the picture.
fn turned(ui: &Ui, shown: &Response, stage: Vec2) -> Vec2 {
    let mut by = Vec2::ZERO;
    if shown.contains_pointer() {
        by += ui.input(|input| input.smooth_scroll_delta());
    }
    if shown.has_focus() {
        let arrows = EventFilter {
            horizontal_arrows: true,
            vertical_arrows: true,
            ..Default::default()
        };
        ui.memory_mut(|memory| memory.set_focus_lock_filter(shown.id, arrows));
        let presses = |key| ui.input(|input| input.num_presses(key)) as f32;
        let across = presses(Key::ArrowLeft) - presses(Key::ArrowRight);
        let down = presses(Key::ArrowUp) - presses(Key::ArrowDown);
        by += vec2(across, down) * stage / 5.0;
    }
    by
}

/// What a picture without its original says, and what became of the download. True to try again.
fn notes(
    ui: &mut Ui,
    pal: &Palette,
    stage: Rect,
    original: &Fetch<Original>,
    saving: Option<&Fetch<PathBuf>>,
) -> bool {
    let size = vec2(420.0_f32.min(stage.width() - 32.0), 44.0);
    let place = Align2::CENTER_BOTTOM.align_size_within_rect(size, stage.shrink(12.0));
    let up = Layout::bottom_up(Align::Center);
    let place = UiBuilder::new().id_salt("notes").max_rect(place);
    let mut ui = ui.new_child(place.layout(up));
    ui.spacing_mut().item_spacing.y = 8.0;
    match saving {
        Some(Fetch::Done(path)) => over(&mut ui, pal, |ui| {
            heard(&saved_to(ui, pal, &path.display().to_string()));
        }),
        Some(Fetch::Failed(why)) => {
            banner(&mut ui, pal, Tone::Error, why, None);
        }
        _ => {}
    }
    match original {
        Fetch::Going(_) => over(&mut ui, pal, |ui| {
            spinner(ui, pal, 14.0);
            heard(&ui.add(plain(text("Loading…", 13.0, pal.text))));
        }),
        Fetch::Failed(why) => {
            let again = banner(&mut ui, pal, Tone::Error, why, Some("Try again"));
            return again.is_some_and(|again| again.clicked());
        }
        Fetch::Done(_) => {}
    }
    false
}

/// A few words over the picture.
fn over(ui: &mut Ui, pal: &Palette, words: impl FnOnce(&mut Ui)) {
    let frame = Frame::NONE.fill(pal.raised).corner_radius(16);
    let frame = frame.stroke(egui::Stroke::new(1.0, pal.border));
    frame.inner_margin(Margin::symmetric(12, 6)).show(ui, |ui| {
        ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
            ui.spacing_mut().item_spacing.x = 8.0;
            words(ui);
        });
    });
}

/// The large view without a server, for pictures and tests.
#[cfg(any(test, debug_assertions))]
impl Viewer {
    pub(super) fn answer(&mut self, original: Result<TextureHandle, &'static str>) {
        self.original = match original {
            Ok(whole) => Fetch::Done(Original {
                fit: whole.clone(),
                whole,
            }),
            Err(why) => Fetch::Failed(why),
        };
    }

    /// As after a press in the middle.
    pub(super) fn enlarge(&mut self) {
        self.zoom = Zoom::Actual(Vec2::splat(0.5));
    }
}

async fn load(
    client: FileClient,
    ctx: egui::Context,
    Shared { id, file, .. }: Shared,
) -> Result<Original, &'static str> {
    let Enclosed::File(file) = file else {
        return Err(UNSHOWN);
    };
    let bytes = client.fetch(&id, &file, false, &|_| ()).await;
    let bytes = bytes.map_err(fetch_error)?;
    let (card, window) = ctx.input(|input| {
        let window = input.content_rect().size() * input.pixels_per_point();
        (input.max_texture_side, window)
    });
    let images = tokio::task::spawn_blocking(move || io::original(&bytes, card, window));
    let (whole, fit) = images.await.ok().and_then(Result::ok).ok_or(UNSHOWN)?;
    let show = |image| ctx.load_texture("original", image, egui::TextureOptions::LINEAR);
    let whole = show(whole);
    let fit = fit.map_or_else(|| whole.clone(), show);
    Ok(Original { whole, fit })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::testing::Bench;
    use clarity_protocol::Attachment;

    const OWN: Vec2 = vec2(2000.0, 1000.0);
    const STAGE: Vec2 = vec2(1000.0, 500.0);

    #[test]
    fn a_press_shows_every_pixel_where_it_was_and_another_one_the_whole_picture() {
        let middle = Zoom::Fit.pressed(vec2(0.5, 0.5), OWN, STAGE);
        assert_eq!(middle, Zoom::Actual(vec2(0.5, 0.5)));
        assert_eq!(middle.pressed(vec2(0.1, 0.1), OWN, STAGE), Zoom::Fit);
        // The edge of the picture stays at the edge of the window.
        let corner = Zoom::Fit.pressed(vec2(0.0, 1.0), OWN, STAGE);
        assert_eq!(corner, Zoom::Actual(vec2(0.25, 0.75)));
        // One that is narrower than the window stays in the middle of it.
        let tall = Zoom::Fit.pressed(vec2(0.0, 0.0), vec2(400.0, 4000.0), STAGE);
        assert_eq!(tall, Zoom::Actual(vec2(0.5, 0.0625)));
    }

    #[test]
    fn it_moves_with_the_pointer_but_never_past_its_edge() {
        let middle = Zoom::Actual(vec2(0.5, 0.5));
        let moved = |by| middle.moved(by, OWN, STAGE);
        assert_eq!(moved(vec2(200.0, -100.0)), Zoom::Actual(vec2(0.4, 0.6)));
        assert_eq!(moved(vec2(9000.0, 0.0)), Zoom::Actual(vec2(0.25, 0.5)));
        assert_eq!(Zoom::Fit.moved(vec2(200.0, 0.0), OWN, STAGE), Zoom::Fit);
    }

    #[test]
    fn a_window_with_room_for_every_pixel_shows_the_whole_picture() {
        let middle = Zoom::Actual(vec2(0.5, 0.5));
        assert_eq!(middle.kept(OWN, OWN), Zoom::Fit);
        assert_eq!(middle.kept(OWN, OWN - vec2(9.0, 0.0)), middle);
    }

    struct Scene {
        viewer: Viewer,
        small: Option<TextureHandle>,
        saving: Option<Fetch<PathBuf>>,
        asks: Vec<Ask>,
    }

    fn texture(bench: &Bench<Scene>, width: usize, height: usize) -> TextureHandle {
        let image = egui::ColorImage::filled([width, height], egui::Color32::BLUE);
        let ctx = &bench.ctx;
        ctx.load_texture("test", image, Default::default())
    }

    /// The view in a window of 1000 by 700, before the original is there.
    fn bench() -> Bench<Scene> {
        let shared = Shared {
            at: super::super::pictures::At {
                group: "group".into(),
                channel: "text".into(),
            },
            id: "old".into(),
            file: Enclosed::File(Attachment::Expired),
        };
        let scene = Scene {
            viewer: Viewer::new(shared, "lake.png", "412 KB".into()),
            small: None,
            saving: None,
            asks: vec![],
        };
        Bench::new(scene, |ui, scene| {
            let pal = Palette::clarity();
            let (small, saving) = (scene.small.as_ref(), scene.saving.as_ref());
            let ask = scene.viewer.show(ui.ctx(), &pal, small, saving);
            scene.asks.extend(ask);
        })
    }

    fn with(width: usize, height: usize) -> Bench<Scene> {
        let mut bench = bench();
        let original = texture(&bench, width, height);
        bench.state.viewer.answer(Ok(original));
        bench.step(vec![]);
        bench.step(vec![]);
        bench
    }

    /// Where the picture is, the original or the small one.
    #[track_caller]
    fn place(bench: &Bench<Scene>) -> Rect {
        let scene = &bench.state;
        let shown = match &scene.viewer.original {
            Fetch::Done(original) => original.whole.id(),
            _ => scene.small.as_ref().expect("a small one").id(),
        };
        let boxes = bench.boxes();
        let of = |shape: &&egui::epaint::RectShape| shape.fill_texture_id() == shown;
        boxes.iter().find(of).expect("a picture").rect
    }

    #[test]
    fn a_picture_with_room_for_all_of_it_needs_no_zoom() {
        let bench = with(300, 200);
        assert_eq!(place(&bench).size(), vec2(300.0, 200.0));
        assert!(!bench.has("Actual size"));
        assert!(bench.has("Download") && bench.has("Close"));
        bench.assert_all_named();
        bench.assert_no_id_clash();
    }

    #[test]
    fn a_larger_one_fits_the_window_until_somebody_wants_every_pixel() {
        let mut bench = with(2000, 1250);
        let fit = place(&bench).size();
        assert!(fit.x < 1000.0 && fit.y < 700.0 && (fit.x / fit.y - 1.6).abs() < 0.01);
        assert_eq!(bench.get("Actual size").on, Some(false));
        bench.click("Actual size");
        bench.step(vec![]);
        assert_eq!(place(&bench).size(), vec2(2000.0, 1250.0));
        assert_eq!(bench.get("Actual size").on, Some(true));
        // The arrow keys move it, and it is still the same picture.
        let before = place(&bench).min;
        let picture = egui::accesskit::Role::Image;
        let seen = bench.get_as(picture, "lake.png").rect;
        while bench.focused() != "lake.png" {
            bench.key(Key::Tab);
        }
        bench.key(Key::ArrowRight);
        bench.step(vec![]);
        assert!(place(&bench).min.x < before.x - 100.0);
        // A press on it goes back.
        bench.click_at(seen.center());
        bench.step(vec![]);
        assert_eq!(place(&bench).size(), fit);
        bench.assert_no_id_clash();
    }

    #[test]
    fn esc_and_a_press_beside_the_picture_close_it_but_not_one_on_it() {
        let mut bench = with(300, 200);
        let own = place(&bench);
        bench.click_at(own.center());
        assert_eq!(bench.state.asks, []);
        bench.click_at(own.right_center() + vec2(60.0, 0.0));
        assert_eq!(bench.state.asks, [Ask::Close]);
        let mut bench = with(300, 200);
        bench.key(Key::Escape);
        assert_eq!(bench.state.asks, [Ask::Close]);
    }

    #[test]
    fn the_small_one_stands_in_until_the_original_is_here() {
        let mut bench = bench();
        bench.state.small = Some(texture(&bench, 384, 240));
        bench.step(vec![]);
        assert!(bench.has("Loading…"));
        // It is as large as the original will be, unless there is no more of it.
        assert!(place(&bench).size().x > 700.0);
        bench.state.small = Some(texture(&bench, 120, 80));
        bench.step(vec![]);
        assert_eq!(place(&bench).size(), vec2(120.0, 80.0));
    }

    #[test]
    fn it_says_what_went_wrong_and_what_became_of_the_download() {
        let mut bench = bench();
        bench.state.viewer.answer(Err(UNSHOWN));
        bench.step(vec![]);
        assert!(bench.has(UNSHOWN) && !bench.has("Loading…"));
        bench.click("Try again");
        assert!(matches!(
            bench.state.viewer.original,
            Fetch::Going(Work::Due)
        ));
        bench.step(vec![]);
        assert!(bench.has("Loading…"));
        bench.click("Download");
        assert_eq!(bench.state.asks, [Ask::Save]);
        bench.state.saving = Some(Fetch::Done("lake.png".into()));
        bench.step(vec![]);
        assert!(bench.has("Saved to lake.png"));
    }
}
