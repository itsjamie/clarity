//! The immediate-mode fixture uses egui allocation, hit testing and painting,
//! including the same opaque RGBA copy and texture update used by ui::Motion.
use std::sync::Arc;

use crate::{Capture, readback::Target, scene::*};
use egui::{
    Align, Align2, Color32, ColorImage, Context, FontData, FontDefinitions, FontFamily, FontId,
    Layout, Pos2, RawInput, Rect, Sense, TextureHandle, TextureOptions, Ui, UiBuilder, vec2,
};

fn color(value: u32) -> Color32 {
    let [_, r, g, b] = value.to_be_bytes();
    Color32::from_rgb(r, g, b)
}

fn text(ui: &Ui, at: Pos2, anchor: Align2, label: &str, size: f32, ink: u32) {
    ui.painter()
        .text(at, anchor, label, FontId::proportional(size), color(ink));
}

fn block(ui: &mut Ui, w: f32, h: f32, fill: u32, add: impl FnOnce(&mut Ui)) {
    ui.allocate_ui_with_layout(vec2(w, h), Layout::top_down(Align::Min), |ui| {
        let bounds = ui.max_rect();
        ui.painter().rect_filled(bounds, 0, color(fill));
        ui.set_min_size(bounds.size());
        add(ui);
    });
}

fn bar(ui: &mut Ui, width: f32, height: f32, label: &str) {
    block(ui, width, height, PANEL, |ui| {
        text(
            ui,
            ui.max_rect().left_center() + vec2(16., 0.),
            Align2::LEFT_CENTER,
            label,
            15.,
            TEXT,
        );
    });
}

fn sidebar(ui: &mut Ui) {
    block(ui, 64., 756., RAIL, |ui| {
        ui.add_space(12.);
        for label in TILES {
            let (r, _) = ui.allocate_exact_size(vec2(64., 52.), Sense::click());
            let square = Rect::from_center_size(r.center(), vec2(44., 44.));
            ui.painter().rect_filled(square, 11, color(ACCENT));
            text(ui, r.center(), Align2::CENTER_CENTER, label, 15., TEXT);
        }
    });
    block(ui, 240., 756., PANEL, |ui| {
        bar(ui, 240., 44., "Weekend crew");
        for (i, name) in CHANNELS.into_iter().chain(PEOPLE.map(|p| p.1)).enumerate() {
            let (r, _) = ui.allocate_exact_size(vec2(240., 36.), Sense::click());
            if i == 0 {
                ui.painter().rect_filled(r, 0, color(CARD));
            }
            text(
                ui,
                r.left_center() + vec2(16., 0.),
                Align2::LEFT_CENTER,
                name,
                14.,
                MUTED,
            );
        }
    });
}

fn avatar(ui: &Ui, at: Pos2, radius: f32, initials: &str) {
    ui.painter().circle_filled(at, radius, color(ACCENT));
    text(ui, at, Align2::CENTER_CENTER, initials, 13., TEXT);
}

fn chat(ui: &mut Ui, chat: Chat) {
    let height = if chat.wrap.is_some() { 104. } else { 52. };
    for (i, body) in chat.rows() {
        let (initials, name) = PEOPLE[i % PEOPLE.len()];
        let (r, _) = ui.allocate_exact_size(vec2(976., height), Sense::click());
        avatar(ui, r.min + vec2(32., 26.), 16., initials);
        let label = r.min + vec2(60., 16.);
        text(ui, label, Align2::LEFT_CENTER, name, 14., TEXT);
        text(
            ui,
            label + vec2(160., 0.),
            Align2::LEFT_CENTER,
            "10:45 AM",
            12.,
            MUTED,
        );
        if let Some(width) = chat.wrap {
            let galley =
                ui.painter()
                    .layout(body.into(), FontId::proportional(15.), color(TEXT), width);
            ui.painter()
                .galley(label + vec2(0., 10.), galley, color(TEXT));
        } else {
            text(
                ui,
                label + vec2(0., 20.),
                Align2::LEFT_CENTER,
                body,
                15.,
                TEXT,
            );
        }
    }
}

fn call(ui: &mut Ui, active: usize) {
    for (row, people) in PEOPLE.as_chunks::<4>().0.iter().enumerate() {
        ui.horizontal(|ui| {
            for (column, &(initials, name)) in people.iter().enumerate() {
                let (r, _) = ui.allocate_exact_size(vec2(244., 208.), Sense::click());
                let fill = if row * 4 + column == active {
                    ACTIVE
                } else {
                    CARD
                };
                ui.painter().rect_filled(r.shrink(4.), 11, color(fill));
                avatar(ui, r.center() - vec2(0., 14.), 28., initials);
                text(
                    ui,
                    r.center() + vec2(0., 32.),
                    Align2::CENTER_CENTER,
                    name,
                    15.,
                    TEXT,
                );
            }
        });
    }
}

#[derive(Default)]
struct Picture {
    handle: Option<TextureHandle>,
    spare: Option<Arc<ColorImage>>,
}

impl Picture {
    fn upload(&mut self, ctx: &Context, video: &Video, n: usize, partial: bool) {
        let image = self
            .spare
            .get_or_insert_with(|| Arc::new(ColorImage::filled(video.size, Color32::BLACK)));
        let dest = &mut Arc::get_mut(image)
            .expect("previous upload finished")
            .pixels;
        let src = video.frames[n % 2].as_chunks::<4>().0;
        for (to, &[r, g, b, a]) in dest.iter_mut().zip(src) {
            *to = Color32::from_rgba_premultiplied(r, g, b, a);
        }
        let data = image.clone();
        let options = TextureOptions::LINEAR;
        match &mut self.handle {
            None => self.handle = Some(ctx.load_texture("share", data, options)),
            Some(texture) if partial => texture.set_partial([0, 0], data, options),
            Some(texture) => texture.set(data, options),
        }
    }
}

pub struct Egui<'a> {
    ctx: Context,
    scale: f32,
    scene: Scene,
    video: Option<&'a Video>,
    partial: bool,
    picture: Picture,
    target: &'a mut Target,
}

impl<'a> Egui<'a> {
    pub fn new(
        target: &'a mut Target,
        scene: Scene,
        scale: f32,
        video: Option<&'a Video>,
        partial: bool,
    ) -> Self {
        let ctx = Context::default();
        let mut fonts = FontDefinitions::default();
        fonts
            .font_data
            .insert("sg".into(), Arc::new(FontData::from_static(FONT)));
        fonts
            .families
            .get_mut(&FontFamily::Proportional)
            .unwrap()
            .insert(0, "sg".into());
        ctx.set_fonts(fonts);
        Self {
            ctx,
            scale,
            scene,
            video,
            partial,
            picture: Picture::default(),
            target,
        }
    }

    pub fn frame(&mut self, n: usize, read: bool) -> Option<Capture> {
        let scene = self.scene;
        let size = vec2(WIDTH as f32, HEIGHT as f32);
        let mut input = RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, size)),
            ..Default::default()
        };
        input
            .viewports
            .get_mut(&input.viewport_id)
            .unwrap()
            .native_pixels_per_point = Some(self.scale);
        if let Some(video) = self.video {
            self.picture.upload(&self.ctx, video, n, self.partial);
        }
        let mut output = self.ctx.run_ui(input, |ui| {
            ui.spacing_mut().item_spacing = egui::Vec2::ZERO;
            ui.painter().rect_filled(ui.max_rect(), 0, color(BG));
            if scene == Scene::Solid {
                return;
            }
            if let Some(frame) = scene.roster_frame(n) {
                for (name, status) in roster(frame) {
                    let (r, _) = ui.allocate_exact_size(vec2(600., 52.), Sense::click());
                    text(ui, r.left_center(), Align2::LEFT_CENTER, name, 15., TEXT);
                    text(
                        ui,
                        r.right_center(),
                        Align2::RIGHT_CENTER,
                        status,
                        15.,
                        TEXT,
                    );
                }
                return;
            }
            bar(ui, 1280., 44., TITLE);
            ui.scope_builder(
                UiBuilder::new().layout(Layout::left_to_right(Align::Min)),
                |ui| {
                    sidebar(ui);
                    block(ui, 976., 756., BG, |ui| {
                        bar(ui, 976., 44., scene.header());
                        block(ui, 976., 624., BG, |ui| {
                            if let Some(handle) = &self.picture.handle {
                                let r = Rect::from_center_size(
                                    ui.max_rect().center(),
                                    vec2(960., 540.),
                                );
                                let uv = Rect::from_min_max(Pos2::ZERO, egui::pos2(1., 1.));
                                ui.painter().image(handle.id(), r, uv, Color32::WHITE);
                            } else if scene == Scene::Speaker {
                                call(ui, n % PEOPLE.len());
                            } else {
                                chat(ui, scene.chat(n));
                            }
                        });
                        bar(ui, 976., 88., scene.footer(n));
                    });
                },
            );
        });
        let jobs = self.ctx.tessellate(output.shapes, output.pixels_per_point);
        let image = read.then(|| self.target.read(&jobs, &output.textures_delta));
        output.textures_delta.clear();
        std::hint::black_box(jobs);
        image
    }
}
