//! A video in the history. Its place has the final size before anything of it is here, and it plays
//! there. Only its still loads by itself.
use super::{super::view::Here, Enclosed, Fetch, Files, Job, Read, UNPLAYABLE, Want, side_by_side};
use crate::{
    film::{Cover, Film, Reel},
    icons::Icon,
    ui::{Button, Size, heard, keyed, plain, saved_to, text},
};
use clarity_protocol::{ChannelMessage, Media, MediaKind};
use egui::{Layout, Rect, Sense, Ui, UiBuilder, Vec2, pos2, vec2};
use std::{path::Path, time::Duration};

const LARGEST: Vec2 = vec2(400.0, 300.0);
/// The controls need some room, whatever shape it has.
const LEAST: Vec2 = vec2(240.0, 136.0);
/// The line below it, which is there from the start, too.
const CAPTION: f32 = 32.0;

impl Enclosed {
    pub(super) fn is_video(&self) -> bool {
        let Self::Media(Media::Available { kind, .. }) = self else {
            return false;
        };
        *kind == MediaKind::Video
    }

    /// Clarity plays WebM alone. Another file says so before anybody loads it.
    fn foreign(&self) -> bool {
        let Self::Media(Media::Available { name, .. }) = self else {
            return false;
        };
        !name.to_ascii_lowercase().ends_with(".webm")
    }
}

/// How large a video with these sides stands in a conversation that is this wide.
fn place(room: f32, sides: Option<(u16, u16)>) -> Vec2 {
    let (width, height) = sides.unwrap_or((16, 9));
    let shape = f32::from(width.max(1)) / f32::from(height.max(1));
    let room = room.min(LARGEST.x);
    let width = (LARGEST.y * shape).min(room).max(LEAST.x.min(room));
    vec2(width, (width / shape).clamp(LEAST.y, LARGEST.y)).round()
}

impl Files {
    /// One video has its file here at a time, because each can have 50 MB.
    pub(super) fn drop_other_videos(&mut self, message: &str) {
        let other = |read: &Read| {
            read.want() == Want::Play && read.file.is_video() && read.message != message
        };
        self.reads.retain(|read| !other(read));
    }

    /// The video that is here. It pauses once nobody sees its conversation any more.
    pub(in crate::groups::channel_chat) fn video_here(&self) -> Option<&str> {
        let here = |read: &&Read| read.want() == Want::Play && read.file.is_video();
        self.reads.iter().find(here).map(|read| &*read.message)
    }

    /// The row of this message has to be drawn wherever it is, because its video has the display.
    pub(in crate::groups::channel_chat) fn fills_display(&self, message: &str) -> bool {
        let film = self.film.as_ref();
        film.is_some_and(|(of, film)| of == message && film.is_full())
    }

    pub(super) fn video(
        &mut self,
        ui: &mut Ui,
        here: Here,
        message: &ChannelMessage,
        file: &Enclosed,
        about: &str,
    ) {
        let Enclosed::Media(Media::Available {
            name,
            milliseconds,
            width,
            height,
            ..
        }) = file
        else {
            return;
        };
        let room = ui.available_width().min(LARGEST.x);
        let place = place(room, width.zip(*height));
        let whole = vec2(room, place.y + CAPTION);
        let (whole, _) = ui.allocate_exact_size(whole, Sense::hover());
        let picture = Rect::from_min_size(whole.min, place);
        let cover = Cover {
            name,
            length: Duration::from_millis((*milliseconds).into()),
            still: here.pictures.shown(&message.id).cloned(),
            busy: None,
        };
        let mut stage = ui.new_child(UiBuilder::new().max_rect(picture));
        if self.hears() {
            // Nothing plays into a recording.
            stage.disable();
        }
        let pressed = keyed(&mut stage, "video", |ui| {
            self.picture_of_video(ui, here, message, (file, picture, cover))
        });
        if pressed {
            self.play(here, message);
        }
        let line = whole.with_min_y(picture.bottom());
        self.caption_of_video(ui, here, message, line, &format!("{name}, {about}"));
    }

    /// True when it is to play.
    fn picture_of_video(
        &mut self,
        ui: &mut Ui,
        here: Here,
        message: &ChannelMessage,
        (file, place, mut cover): (&Enclosed, Rect, Cover),
    ) -> bool {
        let id = &message.id;
        let player = here.playing.player(id).zip(here.playing.frames(id));
        if let Some((clip, (player, frames))) = self.clip(message).cloned().zip(player) {
            let reel = Reel {
                name: cover.name,
                clip: &clip,
                player,
                frames,
                still: cover.still.as_ref(),
            };
            let film = self.film.take_if(|(of, _)| of == id);
            let (_, film) = self
                .film
                .insert(film.unwrap_or_else(|| (id.clone(), Film::default())));
            return film.show(ui, here.pal, place, reel);
        }
        let wants = [Want::Play, Want::Open].into_iter();
        let mut going = wants.filter_map(|want| Some((want, self.read(message, want)?)));
        if let Some((want, read)) = going.find(|(_, read)| read.going()) {
            cover.busy = Some(read.progress.after("Loading…"));
            if cover.show(ui, here.pal, place).clicked() {
                self.forget(message, want);
            }
            return false;
        }
        let play = self.read(message, Want::Play);
        let unplayable = play.is_some_and(|read| read.failure() == Some(UNPLAYABLE));
        if !(unplayable || file.foreign()) {
            return cover.show(ui, here.pal, place).clicked();
        }
        cover.paint(ui, here.pal, place);
        let open = Button::neutral("Open in another app").icon(Icon::Popout);
        let button = vec2(open.natural(ui), Size::Regular.height());
        let button = Rect::from_center_size(place.center(), button);
        let mut middle = ui.new_child(UiBuilder::new().max_rect(button));
        if open.floating().show(&mut middle, here.pal).clicked() {
            self.ask(message, Want::Open);
        }
        false
    }

    /// What it is called, or what became of it, and the button that saves it.
    fn caption_of_video(
        &mut self,
        ui: &mut Ui,
        here: Here,
        message: &ChannelMessage,
        line: Rect,
        about: &str,
    ) {
        const SIDE: f32 = 28.0;
        let button = Rect::from_min_size(
            pos2(line.right() - SIDE, line.center().y - SIDE / 2.0),
            Vec2::splat(SIDE),
        );
        let mut own = self.reads.iter().filter(|read| read.message == message.id);
        let failed = own.find_map(Read::failure);
        let words = Rect::from_min_max(line.min, pos2(button.left() - 8.0, line.bottom()));
        let row = Layout::left_to_right(egui::Align::Center);
        let mut place = ui.new_child(UiBuilder::new().max_rect(words).layout(row));
        let mut say = |words: &str, color| {
            let words = text(words, 12.5, color);
            place.add(plain(words).truncate())
        };
        match (failed, self.saved(message)) {
            (Some(UNPLAYABLE), _) => {
                heard(&say("Clarity Share can't play this video.", here.pal.text))
            }
            (Some(why), _) => heard(&say(why, here.pal.red)),
            (None, Some(path)) => {
                heard(&saved_to(&mut place, here.pal, &path.display().to_string()));
            }
            (None, None) => {
                say(about, here.pal.text_muted);
            }
        }
        let mut place = side_by_side(ui, button);
        self.button(&mut place, here, message, Want::Save, SIDE);
    }

    /// Where the file is, if it was saved.
    pub(super) fn saved(&self, message: &ChannelMessage) -> Option<&Path> {
        let mut own = self.reads.iter().filter(|read| read.message == message.id);
        own.find_map(|read| match &read.job {
            Job::Save(Fetch::Done(path)) | Job::Open(_, Fetch::Done(path)) => Some(path.as_path()),
            _ => None,
        })
    }
}

/// Videos in every state, for pictures and tests. None of them ever starts anything.
#[cfg(any(test, debug_assertions))]
impl Files {
    /// The last one does what the scene is about.
    pub(in crate::groups::channel_chat) fn with_videos(
        messages: &[ChannelMessage],
        scene: &str,
    ) -> Self {
        use super::{Progress, Work, never};
        let mut files = Self::default();
        let mut pose = |message, job| {
            files.ask(message, Want::Save);
            let read = files.reads.last_mut().expect("just asked");
            (read.job, read.progress) = (job, Progress::at(42));
        };
        let [_, train, own] = messages else {
            unreachable!("three videos");
        };
        match scene {
            "video-loading" => {
                pose(train, Job::Save(Fetch::Done("Downloads/train.mp4".into())));
                pose(own, Job::Play(Fetch::Going(Work::Running(never()))));
            }
            "video-failed" => {
                let why = super::not_opened(super::NotOpened::NoApp);
                pose(train, Job::Open(None, Fetch::Failed(why)));
                pose(own, Job::Play(Fetch::Failed(UNPLAYABLE)));
            }
            "video-playing" => {
                let clip = crate::film::made_up();
                pose(own, Job::Play(Fetch::Done(clip.clone())));
                files.start = Some(super::Start {
                    id: own.id.clone(),
                    sent_at: Some(own.sent_at),
                    clip,
                    at: Duration::ZERO,
                });
            }
            _ => {}
        }
        files
    }
}

#[cfg(test)]
mod tests {
    use super::super::super::{
        pictures::Seen,
        tests::{counts, open, with_here},
    };
    use super::*;
    use crate::ui::testing::Bench;
    use egui::Key;

    fn video(id: &str, name: &str, poster: bool) -> ChannelMessage {
        let mut message = open().state.page().unwrap().messages[0].clone();
        message.id = id.into();
        message.media = Some(Media::Available {
            kind: MediaKind::Video,
            name: name.into(),
            size: 24 << 20,
            milliseconds: 65_000,
            width: Some(1280),
            height: Some(720),
            waveform: None,
            poster,
            expires_at: 123,
        });
        message
    }

    fn bench(files: Files, messages: Vec<ChannelMessage>) -> Bench<Files> {
        let groups = counts(0);
        Bench::new(files, move |ui, files| {
            with_here(&groups[0], |here| {
                for message in &messages {
                    let show = |ui: &mut Ui| files.show(ui, here, message, &mut Seen::default());
                    keyed(ui, &message.id, show);
                    ui.label(format!("After {}", message.id));
                }
            });
        })
    }

    fn wants(files: &Files) -> Vec<(&str, Want)> {
        let wants = files.reads.iter().map(|read| (&*read.message, read.want()));
        wants.collect()
    }

    fn set(files: &mut Files, want: Want, job: Job) {
        let read = files.reads.iter_mut().find(|read| read.want() == want);
        read.expect("wanted").job = job;
    }

    #[test]
    fn a_video_has_its_own_shape_with_room_for_the_controls() {
        for (room, sides, size) in [
            (900.0, Some((1920, 1080)), (400.0, 225.0)),
            (900.0, Some((640, 480)), (400.0, 300.0)),
            (900.0, None, (400.0, 225.0)),
            (300.0, Some((1920, 1080)), (300.0, 169.0)),
            (900.0, Some((1080, 1920)), (240.0, 300.0)),
            (900.0, Some((8192, 1)), (400.0, 136.0)),
            (900.0, Some((1, 8192)), (240.0, 300.0)),
            // A small one is as large as any other. A window can be narrower than the controls.
            (900.0, Some((64, 36)), (400.0, 225.0)),
            (200.0, Some((1080, 1920)), (200.0, 300.0)),
        ] {
            assert_eq!(place(room, sides), size.into(), "{room} {sides:?}");
        }
    }

    #[test]
    fn nothing_moves_whatever_a_video_does() {
        let message = video("lake", "Lake.webm", true);
        let mut bench = bench(Files::default(), vec![message.clone()]);
        let place = bench.text("After lake");
        let clip = crate::film::made_up();
        for job in [
            Job::Play(Fetch::Failed("The connection was interrupted. Try again.")),
            Job::Play(Fetch::Failed(UNPLAYABLE)),
            Job::Play(Fetch::Done(clip)),
            Job::Save(Fetch::Done("Downloads/lake.webm".into())),
            Job::Open(None, Fetch::Failed("No app opened it.")),
        ] {
            bench.state.ask(&message, Want::Save);
            set(&mut bench.state, Want::Save, job);
            bench.step(vec![]);
            assert_eq!(bench.text("After lake"), place);
            bench.assert_all_named();
            bench.state.reads.clear();
        }
    }

    #[test]
    fn only_the_still_loads_by_itself() {
        let messages = [("a", true), ("b", false)];
        let messages = messages.map(|(id, poster)| video(id, "Lake.webm", poster));
        let groups = counts(0);
        let state = (Files::default(), Seen::default());
        let bench = Bench::new(state, move |ui, (files, seen)| {
            seen.near.clear();
            with_here(&groups[0], |here| {
                for message in &messages {
                    keyed(ui, &message.id, |ui| files.show(ui, here, message, seen));
                }
            });
        });
        let (files, seen) = &bench.state;
        assert!(files.reads.is_empty());
        let near: Vec<_> = seen.near.iter().map(|own| &*own.id).collect();
        assert_eq!(near, ["a"]);
    }

    #[test]
    fn a_press_loads_a_video_and_another_press_stops_it() {
        let messages = vec![video("a", "A.webm", false), video("b", "B.webm", false)];
        let mut bench = bench(Files::default(), messages);
        bench.focus("Play A.webm, 1:05");
        bench.key(Key::Enter);
        bench.step(vec![]);
        assert_eq!(wants(&bench.state), [("a", Want::Play)]);
        // Whoever uses the keyboard is still there.
        assert_eq!(bench.focused(), "Stop loading A.webm");
        bench.key(Key::Enter);
        bench.step(vec![]);
        assert!(bench.state.reads.is_empty());
        assert_eq!(bench.focused(), "Play A.webm, 1:05");
    }

    #[test]
    fn no_video_plays_into_a_recording() {
        let messages = vec![video("a", "A.webm", false)];
        let files = Files::recording(&egui::Context::default());
        let mut bench = bench(files, messages);
        assert!(!bench.get("Play A.webm, 1:05").enabled);
        bench.click("Play A.webm, 1:05");
        assert!(bench.state.reads.is_empty());
        bench.state.discard_recording();
        bench.step(vec![]);
        bench.click("Play A.webm, 1:05");
        assert_eq!(wants(&bench.state), [("a", Want::Play)]);
    }

    #[test]
    fn one_video_is_here_at_a_time() {
        let (a, b) = (video("a", "A.webm", false), video("b", "B.webm", false));
        let mut bench = bench(Files::default(), vec![a.clone(), b]);
        bench.state.ask(&a, Want::Play);
        let clip = crate::film::made_up();
        set(&mut bench.state, Want::Play, Job::Play(Fetch::Done(clip)));
        assert_eq!(bench.state.video_here(), Some("a"));
        bench.click("Play B.webm, 1:05");
        assert_eq!(wants(&bench.state), [("b", Want::Play)]);
        bench.state.leave();
        assert_eq!(bench.state.video_here(), None);
    }

    #[test]
    fn what_clarity_cannot_play_opens_in_another_app() {
        let (film, own) = (
            video("mp4", "Lake.MP4", false),
            video("own", "A.webm", false),
        );
        let mut bench = bench(Files::default(), vec![film.clone(), own.clone()]);
        assert!(!bench.has("Play Lake.MP4, 1:05"));
        bench.click("Open in another app");
        assert_eq!(wants(&bench.state), [("mp4", Want::Open)]);
        bench.step(vec![]);
        bench.click("Stop loading Lake.MP4");
        assert!(bench.state.reads.is_empty());
        // Its name says nothing about this one.
        bench.state.ask(&own, Want::Play);
        let failed = Job::Play(Fetch::Failed(UNPLAYABLE));
        set(&mut bench.state, Want::Play, failed);
        bench.state.ask(&film, Want::Save);
        bench.step(vec![]);
        assert!(bench.has("Clarity Share can't play this video."));
        assert!(!bench.has("Play A.webm, 1:05"));
        // Without a connection, it can still be asked for again.
        let failed = Job::Play(Fetch::Failed("The connection was interrupted."));
        set(&mut bench.state, Want::Play, failed);
        bench.step(vec![]);
        assert!(bench.has("Play A.webm, 1:05"));
        assert_eq!(bench.spoken(), ["The connection was interrupted."]);
    }

    #[test]
    fn a_video_that_was_saved_opens_from_there() {
        let message = video("a", "Lake.mp4", false);
        let mut files = Files::default();
        files.ask(&message, Want::Save);
        let saved = std::path::PathBuf::from("Downloads/lake.mp4");
        let done = Job::Save(Fetch::Done(saved.clone()));
        set(&mut files, Want::Save, done);
        for _ in 0..2 {
            files.ask(&message, Want::Open);
            let read = files.read(&message, Want::Open).unwrap();
            assert!(matches!(&read.job, Job::Open(Some(before), _) if *before == saved));
            let done = Job::Open(None, Fetch::Done(saved.clone()));
            set(&mut files, Want::Open, done);
            // The one that opened it knows as well.
            files.forget(&message, Want::Save);
        }
    }
}
