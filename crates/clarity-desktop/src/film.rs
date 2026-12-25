//! A video that plays in the app, with its controls over it: in a conversation, and the look at a
//! recording before it is sent. Before somebody plays it there is only a [`Cover`].

use std::time::{Duration, Instant};

use clarity_client::{
    FrameSink,
    clip::{Clip, Player, PlayerProblem, PlayerState},
};
use egui::{
    Align2, Color32, FontId, Id, Rect, Response, Sense, TextureHandle, Ui, Vec2, WidgetInfo,
    WidgetType, pos2, vec2,
};

use crate::{
    icons::{self, Icon},
    screen_tools::{Look, button},
    theme::{CONTROL_RADIUS, Palette},
    ui::{
        Motion, PictureBar, Reach, fill_window, focus_ring, heard, line, plain, popover, put,
        slider, spinner, text,
    },
    volume::{Sound, Volume, VolumeRow},
};

/// "0:42", or "1:02:42" from an hour on.
pub fn clock(at: Duration) -> String {
    let seconds = at.as_secs();
    let (hours, minutes, seconds) = (seconds / 3600, seconds / 60 % 60, seconds % 60);
    match hours {
        0 => format!("{minutes}:{seconds:02}"),
        _ => format!("{hours}:{minutes:02}:{seconds:02}"),
    }
}

/// The largest place for a picture of this size inside `room`. It is never larger than it is.
pub fn fit(room: Rect, size: Vec2) -> Rect {
    let size = size.max(Vec2::splat(1.0));
    let scale = (room.width() / size.x).min(room.height() / size.y);
    Rect::from_center_size(room.center(), size * scale.min(1.0))
}

/// A video that is ready to play. What it does right now is the [`PlayerState`] of its player.
#[derive(Clone, Copy)]
pub struct Reel<'a> {
    pub name: &'a str,
    pub clip: &'a Clip,
    pub player: &'a Player,
    pub frames: &'a FrameSink,
    /// What stands there until its own first picture is there.
    pub still: Option<&'a TextureHandle>,
}

impl Reel<'_> {
    /// It plays, or will as soon as it can.
    fn plays(&self) -> bool {
        matches!(
            self.player.state(),
            PlayerState::Playing | PlayerState::Waiting { plays: true }
        )
    }

    fn size(&self) -> Vec2 {
        let (width, height) = self.clip.size().unwrap_or((16, 9));
        vec2(width as f32, height as f32)
    }
}

/// How one video is shown, for as long as it is on screen.
#[derive(Default)]
pub struct Film {
    picture: Motion,
    /// The level that its player has.
    volume: Option<Volume>,
    /// It fills the display.
    full: bool,
    /// Since when it waits for a picture, to say so only after a moment.
    waits: Option<Instant>,
}

impl Film {
    pub fn is_full(&self) -> bool {
        self.full
    }

    /// Fills `rect` with it, and all of the display when somebody wants that. True when it is to play:
    /// whoever has the player makes sure that nothing else does.
    #[must_use]
    pub fn show(&mut self, ui: &mut Ui, pal: &Palette, rect: Rect, reel: Reel) -> bool {
        let volume = usual(ui.ctx());
        if self.volume != Some(volume) {
            self.volume = Some(volume);
            reel.player.set_volume(volume.level());
        }
        self.picture.refresh(ui.ctx(), reel.frames);
        if !self.full {
            return self.draw(ui, pal, rect, reel, Reach::Picture);
        }
        ui.painter()
            .rect_filled(rect, CONTROL_RADIUS, Color32::BLACK);
        let mut play = false;
        let left = fill_window(ui.ctx(), reel.name, |ui| {
            let window = ui.max_rect();
            play = self.draw(ui, pal, window, reel, Reach::Window);
        });
        if left {
            self.full = false;
        }
        if !self.full {
            ui.ctx().request_repaint();
        }
        play
    }

    fn draw(&mut self, ui: &mut Ui, pal: &Palette, rect: Rect, reel: Reel, reach: Reach) -> bool {
        let round = match reach {
            Reach::Picture => CONTROL_RADIUS,
            Reach::Window => 0,
        };
        let state = reel.player.state();
        let plays = reel.plays();
        let title = format!("Video {}", reel.name);
        let enabled = ui.is_enabled();
        let picture = ui.interact(rect, ui.id().with("film"), Sense::click());
        picture.widget_info(|| WidgetInfo::labeled(WidgetType::Button, enabled, title.as_str()));
        ui.painter().rect_filled(rect, round, Color32::BLACK);
        if let Some(texture) = self.picture.texture().or(reel.still) {
            // In full screen a small one grows, too.
            let size = reel.size();
            let size = size * (rect.width() / size.x).max(1.0);
            egui::Image::new(texture)
                .corner_radius(round)
                .paint_at(ui, fit(rect, size));
        }
        self.sign(ui, pal, rect, state);
        if plays {
            // Its pictures wake the window, but one that stands still sends none.
            ui.ctx().request_repaint_after(Duration::from_millis(200));
        }
        let bar = PictureBar::new(&picture, reach).round(round);
        let roomy = rect.width() >= 480.0;
        let volume = reel.clip.has_sound().then(|| usual(ui.ctx()));
        let (toggled, (sound, fill)) = bar.show(
            ui,
            |ui| {
                let (icon, label) = match (plays, state) {
                    (true, _) => (Icon::Pause, "Pause"),
                    (_, PlayerState::Ended) => (Icon::Refresh, "Play again"),
                    _ => (Icon::Play, "Play"),
                };
                let toggled = button(Look::Over, icon, label).show(ui, pal).clicked();
                timeline(ui, pal, reel);
                toggled
            },
            |ui| {
                let sound = volume.and_then(|volume| level(ui, pal, volume, roomy));
                let (icon, label) = match self.full {
                    true => (Icon::Collapse, "Leave full screen"),
                    false => (Icon::Expand, "Full screen"),
                };
                let fill = button(Look::Over, icon, label).show(ui, pal);
                (sound, fill.clicked())
            },
        );
        if let Some(sound) = sound {
            keep_volume(ui.ctx(), sound);
        }
        let toggled = toggled || picture.clicked();
        if toggled && plays {
            reel.player.pause();
        }
        if fill || picture.double_clicked() {
            self.full = !self.full;
            ui.ctx().request_repaint();
        }
        if reach == Reach::Picture {
            focus_ring(ui, rect, f32::from(round), &picture);
        }
        toggled && !plays
    }

    /// What is going on, in the middle of the picture.
    fn sign(&mut self, ui: &mut Ui, pal: &Palette, rect: Rect, state: PlayerState) {
        /// A shorter wait is over before anybody could read a sign.
        const PATIENCE: Duration = Duration::from_millis(200);
        if !matches!(state, PlayerState::Waiting { .. }) {
            self.waits = None;
        }
        let why = match state {
            PlayerState::Playing => return,
            PlayerState::Paused | PlayerState::Ended => return play_mark(ui, rect),
            PlayerState::Waiting { .. } => {
                let waited = self.waits.get_or_insert_with(Instant::now).elapsed();
                match PATIENCE.checked_sub(waited) {
                    Some(left) if !left.is_zero() => ui.ctx().request_repaint_after(left),
                    _ => {
                        let middle = Rect::from_center_size(rect.center(), Vec2::splat(24.0));
                        ui.scope_builder(egui::UiBuilder::new().max_rect(middle), |ui| {
                            spinner(ui, pal, 24.0);
                        });
                    }
                }
                return;
            }
            PlayerState::Failed(PlayerProblem::Damaged) => "The video is damaged here.",
            PlayerState::Failed(PlayerProblem::NoSpeakers) => "There are no speakers to play it.",
            PlayerState::Failed(PlayerProblem::MissingParts) => {
                "A part of GStreamer is missing to play it."
            }
        };
        let room = Rect::from_center_size(rect.center(), vec2(rect.width() - 24.0, 40.0));
        ui.painter()
            .rect_filled(room, CONTROL_RADIUS, Color32::from_black_alpha(190));
        let layout = egui::Layout::centered_and_justified(egui::Direction::TopDown);
        let builder = egui::UiBuilder::new().max_rect(room).layout(layout);
        ui.scope_builder(builder, |ui| {
            let said = ui.add(plain(text(why, 13.0, pal.text)).truncate());
            heard(&said);
        });
    }
}

/// Where it is, and the line along which it moves.
fn timeline(ui: &mut Ui, pal: &Palette, reel: Reel) {
    let whole = reel.clip.length();
    let place = reel.player.place().min(whole);
    let time = |at: Duration| {
        let words = format!("{} / {}", clock(at), clock(whole));
        let font = FontId::proportional(12.5);
        (line(ui, &words, font, Color32::WHITE, f32::INFINITY), words)
    };
    let ((widest, _), (now, words)) = (time(whole), time(place));
    // On a narrow picture the line needs the room.
    if ui.available_width() > widest.size().x + 90.0 {
        let (rect, _) = ui.allocate_exact_size(vec2(widest.size().x, 32.0), Sense::hover());
        put(ui, rect.left_center(), now);
    }
    let length = whole.as_secs_f32();
    let mut at = place.as_secs_f32();
    let step = (length / 100.0).clamp(0.1, 5.0);
    if slider(ui, pal, "Place", &mut at, 0.0..=length, step, &words).changed() {
        reel.player.seek(Duration::from_secs_f32(at));
    }
}

fn level(ui: &mut Ui, pal: &Palette, volume: Volume, roomy: bool) -> Option<Sound> {
    let row = VolumeRow::video(volume);
    if roomy {
        return row.over_picture().show(ui, pal, 150.0);
    }
    let icon = match volume.silent() {
        true => Icon::SpeakerOff,
        false => Icon::Speaker,
    };
    let trigger = button(Look::Over, icon, "Volume").show(ui, pal);
    let row = |ui: &mut Ui| row.show(ui, pal, ui.available_width());
    popover(ui, pal, &trigger, 240.0, row).flatten()
}

const USUAL: &str = "volume of videos";

/// All videos have one volume, until the app ends.
fn usual(ctx: &egui::Context) -> Volume {
    let last = ctx.data(|data| data.get_temp(Id::new(USUAL)));
    last.unwrap_or_default()
}

fn keep_volume(ctx: &egui::Context, sound: Sound) {
    let mut volume = usual(ctx);
    match sound {
        Sound::Mute => {
            volume.toggle();
        }
        Sound::Level(percent, dragging) => {
            volume.set(percent, dragging);
        }
    }
    ctx.data_mut(|data| data.insert_temp(Id::new(USUAL), volume));
    ctx.request_repaint();
}

/// What stands in the middle of a video that can be played.
fn play_mark(ui: &Ui, rect: Rect) {
    let middle = rect.center();
    ui.painter()
        .circle_filled(middle, 26.0, Color32::from_black_alpha(170));
    // A triangle looks centered when its weight is.
    let place = Rect::from_center_size(middle + vec2(1.5, 0.0), Vec2::splat(26.0));
    icons::paint(ui, Icon::Play, place, Color32::WHITE);
}

/// A video before it plays: its still, if it has one, and its length.
pub struct Cover<'a> {
    pub name: &'a str,
    pub length: Duration,
    pub still: Option<TextureHandle>,
    /// What it does right now, such as "Loading… 42%". It cannot be played meanwhile.
    pub busy: Option<String>,
}

impl Cover<'_> {
    /// Fills `rect`. Clicked when somebody wants to play it, or to stop what it does.
    pub fn show(&self, ui: &mut Ui, pal: &Palette, rect: Rect) -> Response {
        let length = clock(self.length);
        let title = match self.busy {
            Some(_) => format!("Stop loading {}", self.name),
            None => format!("Play {}, {length}", self.name),
        };
        let enabled = ui.is_enabled();
        let response = ui.interact(rect, ui.id().with("film"), Sense::click());
        response.widget_info(|| WidgetInfo::labeled(WidgetType::Button, enabled, title.as_str()));
        self.paint(ui, pal, rect);
        match &self.busy {
            None => play_mark(ui, rect),
            Some(words) => {
                let words = line(
                    ui,
                    words,
                    FontId::proportional(13.0),
                    Color32::WHITE,
                    rect.width() - 40.0,
                );
                let plate = Rect::from_center_size(rect.center(), words.size() + vec2(48.0, 16.0));
                ui.painter()
                    .rect_filled(plate, CONTROL_RADIUS, Color32::from_black_alpha(190));
                // A press stops it.
                let sign = plate.left_center() + vec2(20.0, 0.0);
                let sign = Rect::from_center_size(sign, Vec2::splat(16.0));
                icons::paint(ui, Icon::Close, sign, Color32::WHITE);
                put(ui, plate.left_center() + vec2(34.0, 0.0), words);
            }
        }
        focus_ring(ui, rect, f32::from(CONTROL_RADIUS), &response);
        response.on_hover_cursor(egui::CursorIcon::PointingHand)
    }

    /// Without a way to play it.
    pub fn paint(&self, ui: &Ui, pal: &Palette, rect: Rect) {
        ui.painter().rect_filled(rect, CONTROL_RADIUS, pal.card);
        if let Some(still) = &self.still {
            ui.painter()
                .rect_filled(rect, CONTROL_RADIUS, Color32::BLACK);
            // The server makes stills small, so one is as large as its place here.
            let size = still.size_vec2();
            egui::Image::new(still)
                .corner_radius(CONTROL_RADIUS)
                .paint_at(ui, fit(rect, size * (rect.width() / size.x).max(1.0)));
        }
        let words = line(
            ui,
            &clock(self.length),
            FontId::proportional(12.0),
            Color32::WHITE,
            f32::INFINITY,
        );
        let plate = Align2::RIGHT_BOTTOM.anchor_size(
            pos2(rect.right() - 8.0, rect.bottom() - 8.0),
            words.size() + vec2(12.0, 6.0),
        );
        ui.painter()
            .rect_filled(plate, 5, Color32::from_black_alpha(190));
        put(ui, plate.left_center() + vec2(6.0, 0.0), words);
    }
}

/// A short video for pictures and tests.
#[cfg(any(test, debug_assertions))]
pub fn made_up() -> Clip {
    let file = include_bytes!("../../clarity-media/src/clip/fixtures/chromium-vp9.webm");
    Clip::read(file.to_vec()).expect("a video of the tests")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::{testing::Bench, window_filled};
    use clarity_client::voice::VoiceOutput;
    use egui::{Key, ViewportCommand};

    const PLACE: Rect = Rect {
        min: pos2(40.0, 40.0),
        max: pos2(560.0, 340.0),
    };
    const PICTURE: &str = "Video Lake";

    struct Open {
        film: Film,
        clip: Clip,
        player: Player,
        frames: FrameSink,
    }

    impl Open {
        fn plays(&self) -> bool {
            reel(&self.clip, &self.player, &self.frames).plays()
        }
    }

    fn reel<'a>(clip: &'a Clip, player: &'a Player, frames: &'a FrameSink) -> Reel<'a> {
        Reel {
            name: "Lake",
            clip,
            player,
            frames,
            still: None,
        }
    }

    /// A video that somebody just opened, in the middle of a window.
    fn bench(place: Rect) -> Bench<Open> {
        let (clip, frames) = (made_up(), FrameSink::default());
        let player = Player::new(clip.clone(), VoiceOutput::Test, frames.clone(), || {});
        let open = Open {
            film: Film::default(),
            clip,
            player,
            frames,
        };
        let mut bench = Bench::new(open, move |ui, open: &mut Open| {
            let reel = reel(&open.clip, &open.player, &open.frames);
            if open.film.show(ui, &Palette::clarity(), place, reel) {
                open.player.play();
            }
            let ctx = ui.ctx();
            let full = window_filled(ctx);
            if ui.input(|input| input.viewport().fullscreen) != Some(full) {
                ctx.send_viewport_cmd(ViewportCommand::Fullscreen(full));
            }
        });
        bench.point_at(place.center());
        bench
    }

    #[test]
    fn a_clock_shows_hours_only_from_one_on() {
        for (seconds, words) in [(0, "0:00"), (65, "1:05"), (600, "10:00"), (3762, "1:02:42")] {
            assert_eq!(clock(Duration::from_secs(seconds)), words);
        }
    }

    #[test]
    fn a_video_plays_and_pauses_with_a_click_with_space_and_with_its_button() {
        let mut bench = bench(PLACE);
        assert!(!bench.state.plays(), "nothing plays by itself");
        bench.click(PICTURE);
        assert!(bench.state.plays());
        bench.focus(PICTURE);
        bench.key(Key::Space);
        assert!(!bench.state.plays());
        bench.step(vec![]);
        bench.click("Play");
        assert!(bench.state.plays());
        bench.step(vec![]);
        bench.click("Pause");
        assert!(!bench.state.plays());
    }

    #[test]
    fn a_video_goes_to_the_place_that_somebody_chose_and_stays_paused() {
        let mut bench = bench(PLACE);
        let line = bench.get("Place").rect;
        bench.click_at(line.center());
        let at = bench.state.player.place().as_secs_f32();
        let half = bench.state.clip.length().as_secs_f32() / 2.0;
        assert!((at - half).abs() < 0.2, "{at} of {half}");
        assert!(!bench.state.plays());
    }

    #[test]
    fn full_screen_has_the_window_to_itself_until_esc_or_its_button() {
        let mut bench = bench(PLACE);
        for leave in ["Esc", "Leave full screen"] {
            bench.click("Full screen");
            assert!(bench.state.film.full);
            bench.step(vec![]);
            assert!(bench.asked().contains(&ViewportCommand::Fullscreen(true)));
            let all = bench.get(PICTURE).rect;
            assert_eq!(all.size(), vec2(1000.0, 700.0));
            match leave {
                "Esc" => bench.key(Key::Escape),
                _ => bench.click(leave),
            }
            bench.step(vec![]);
            bench.step(vec![]);
            assert!(!bench.state.film.full, "{leave}");
            assert_eq!(bench.get(PICTURE).rect, PLACE);
            assert!(bench.asked().contains(&ViewportCommand::Fullscreen(false)));
        }
    }

    #[test]
    fn controls_stay_inside_the_picture_and_apart_at_any_size() {
        for width in [240.0, 300.0, 400.0, 480.0, 900.0] {
            let place = Rect::from_min_size(pos2(20.0, 20.0), vec2(width, 300.0));
            let mut bench = bench(place);
            bench.step(vec![]);
            let controls: Vec<_> = bench
                .seen()
                .filter(|seen| seen.control && seen.name != PICTURE)
                .map(|seen| (seen.name.clone(), seen.rect))
                .collect();
            for (i, (name, rect)) in controls.iter().enumerate() {
                assert!(place.contains_rect(*rect), "{name} at {width}");
                for (other, place) in &controls[..i] {
                    let apart = !rect.shrink(0.5).intersects(*place);
                    assert!(apart, "{name} and {other} at {width}");
                }
            }
            assert!(bench.get("Place").rect.width() >= 80.0, "at {width}");
            bench.assert_all_named();
        }
    }

    #[test]
    fn all_videos_have_one_volume() {
        let mut bench = bench(PLACE);
        bench.click("Mute");
        bench.step(vec![]);
        assert!(bench.has("Unmute"));
        assert_eq!(bench.state.film.volume.map(Volume::level), Some(0.0));
        bench.state.film = Film::default();
        bench.step(vec![]);
        assert!(bench.has("Unmute"));
    }

    #[test]
    fn a_cover_says_what_it_is_and_how_long() {
        let cover = |ui: &mut Ui, (busy, clicks): &mut (bool, u32)| {
            let cover = Cover {
                name: "Lake",
                length: Duration::from_secs(65),
                still: None,
                busy: busy.then(|| "Loading… 42%".into()),
            };
            *clicks += u32::from(cover.show(ui, &Palette::clarity(), PLACE).clicked());
        };
        let mut bench = Bench::new((false, 0), cover);
        bench.click("Play Lake, 1:05");
        assert!((bench.text("1:05").right() - PLACE.right() + 14.0).abs() < 1.0);
        bench.state.0 = true;
        bench.step(vec![]);
        bench.click("Stop loading Lake");
        bench.text("Loading… 42%");
        assert_eq!(bench.state.1, 2);
    }
}
