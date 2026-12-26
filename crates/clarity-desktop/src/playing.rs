//! What is heard in the conversations: one voice message or video at a time, whatever is on screen.
use crate::{
    groups::{Groups, Intent, voice_setup::routes},
    icons::Icon,
    theme::Palette,
    ui::{Button, IconButton, Size, ends, plain, text},
};
use clarity_client::clip::{Clip, FrameSlot, Player, PlayerState, Speed};
use clarity_identity::{Audio, Store};
use clarity_protocol::GroupSnapshot;
use egui::vec2;
use std::{
    cell::{Cell, RefCell},
    sync::Arc,
    time::Duration,
};

/// Where a clip belongs.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Origin {
    pub group: String,
    pub channel: String,
    /// The message it came with, or the nonce of one that is not sent.
    pub id: String,
    /// When that was. None for one that is not sent.
    pub sent_at: Option<u64>,
}

struct Open {
    origin: Origin,
    video: bool,
    length: Duration,
    player: Player,
    frames: Arc<FrameSlot>,
}

/// The clips that somebody has started. Each keeps its place, and at most one plays: starting one
/// pauses the others. What each of them does is in [`Player::state`], and nothing here repeats it.
///
/// A clip closes when its message, its draft or the access to it is gone, and when somebody stops
/// listening. The voice message that was started last plays on wherever they go, and has a bar on
/// every page without its card. A video is only for whoever sees it: it closes with its file, which
/// goes when they open another conversation. Drawing uses the players through a shared reference,
/// because they take care of themselves.
#[derive(Default)]
pub(in crate::groups) struct Playing {
    open: Vec<Open>,
    /// From the settings.
    audio: Audio,
    /// The one that was chosen last for a voice message. The next ones have it too.
    speed: Cell<Speed>,
    /// The message or draft that was started last.
    latest: RefCell<String>,
}

impl Playing {
    /// Before anything else in a frame. Closes every video but the one of this message, whose file
    /// is here, and the voice messages that `stays` refuses. That also learns which one was started
    /// last.
    pub(super) fn drive(
        &mut self,
        audio: &Audio,
        video: Option<&str>,
        stays: impl Fn(&Origin, bool) -> bool,
    ) {
        let latest = self.latest.get_mut();
        self.open.retain(|open| match open.video {
            true => video == Some(&open.origin.id),
            false => stays(&open.origin, open.origin.id == *latest),
        });
        if self.audio != *audio {
            self.audio = audio.clone();
            let (_, output) = routes(audio);
            for open in &self.open {
                open.player.use_output(output.clone());
            }
        }
    }

    /// Closes what this account can't read any more. That can be anything in a group in which
    /// somebody was just blocked.
    pub fn reconcile(&mut self, old: &[GroupSnapshot], new: &[GroupSnapshot]) {
        self.open.retain(|Open { origin, .. }| {
            let group = new.iter().find(|group| group.id == origin.group);
            group.is_some_and(|group| group.channels.iter().any(|c| c.id == origin.channel))
                && !super::newly_blocked(old, new, &origin.group)
        });
    }

    /// Plays a clip that was just loaded, from this place on.
    pub(super) fn start(&mut self, ctx: &egui::Context, origin: Origin, clip: Clip, at: Duration) {
        self.open.retain(|open| open.origin.id != origin.id);
        let frames = Arc::new(FrameSlot::default());
        let ctx = ctx.clone();
        let changed = move || ctx.request_repaint();
        let (_, output) = routes(&self.audio);
        let video = clip.size().is_some();
        let length = clip.length();
        let player = Player::new(clip, output, frames.clone(), changed);
        if !video {
            player.set_speed(self.speed.get());
        }
        if !at.is_zero() {
            player.seek(at);
        }
        let id = origin.id.clone();
        self.open.push(Open {
            origin,
            video,
            length,
            player,
            frames,
        });
        self.play(&id);
    }

    /// Goes on with this one, or starts over after its end. False if it has to be loaded first.
    pub fn play(&self, id: &str) -> bool {
        self.pause_all_but(id);
        id.clone_into(&mut self.latest.borrow_mut());
        let player = self.player(id);
        if let Some(player) = player {
            player.play();
        }
        player.is_some()
    }

    /// One of them is heard.
    pub fn plays(&self) -> bool {
        self.open.iter().any(|open| sounds(&open.player))
    }

    /// Something else wants to be heard, or to hear.
    pub fn pause(&self) {
        self.pause_all_but("");
    }

    fn pause_all_but(&self, id: &str) {
        for open in &self.open {
            if open.origin.id != id && sounds(&open.player) {
                open.player.pause();
            }
        }
    }

    /// The voice message that was started last, until it ends.
    fn latest(&self) -> Option<&Open> {
        let open = self.find(&self.latest.borrow())?;
        let goes_on = !matches!(
            open.player.state(),
            PlayerState::Ended | PlayerState::Failed(_)
        );
        (goes_on && !open.video).then_some(open)
    }

    pub fn player(&self, id: &str) -> Option<&Player> {
        self.find(id).map(|open| &open.player)
    }

    /// Each time another speed, for the voice message with this player.
    pub(super) fn next_speed(&self, player: &Player) {
        let at = Speed::ALL.iter().position(|speed| *speed == player.speed());
        let next = Speed::ALL[at.map_or(0, |at| (at + 1) % Speed::ALL.len())];
        self.speed.set(next);
        player.set_speed(next);
    }

    /// The pictures of a video, for [`Motion`](crate::ui::Motion).
    pub fn frames(&self, id: &str) -> Option<&Arc<FrameSlot>> {
        self.find(id).map(|open| &open.frames)
    }

    fn find(&self, id: &str) -> Option<&Open> {
        self.open.iter().find(|open| open.origin.id == id)
    }
}

impl Groups {
    /// What somebody listens to while its card is not on the page: the way back to it, and the end
    /// of it. Draw it before the page. True when it shows.
    pub fn playing_bar(&mut self, ui: &mut egui::Ui, pal: &Palette, store: &Store) -> bool {
        const HEIGHT: f32 = 40.0;
        // Often enough for the seconds.
        const TICK: Duration = Duration::from_millis(200);
        let last = ui.ctx().cumulative_frame_nr().saturating_sub(1);
        let roster = self.roster();
        let Some(open) = self.heard_elsewhere(last) else {
            return false;
        };
        let Origin {
            group, channel, id, ..
        } = &open.origin;
        let Some(group) = roster.group(group) else {
            return false;
        };
        let place = match &group.direct {
            Some(direct) => format!("with {}", roster.names(store).of(&direct.peer)),
            None => {
                let mut channels = group.channels.iter();
                let name = channels.find(|own| own.id == *channel).map(|own| &own.name);
                format!("in #{}", name.map_or("", |name| name))
            }
        };
        let sounds = sounds(&open.player);
        let (icon, label) = match sounds {
            true => (Icon::Pause, "Pause"),
            false => (Icon::Play, "Play voice message"),
        };
        let time = clock(self::place(&open.player));
        let time = format!("{time} / {}", clock(open.length));
        // Nothing plays into a recording.
        let free = !self.chats.hear();
        let frame = egui::Frame::NONE.fill(pal.raised);
        let bar = egui::Panel::top("playing").exact_size(HEIGHT).frame(frame);
        let (pressed, back, stopped) = bar
            .show(ui, |ui| {
                let line = ui.max_rect().shrink2(vec2(8.0, 0.0));
                let words = format!("Voice message {place}");
                let leading = |ui: &mut egui::Ui| {
                    let button = IconButton::new(icon, label).enabled(free);
                    let pressed = button.show(ui, pal).clicked();
                    let back = Button::ghost(&words).size(Size::Compact);
                    (pressed, back.show(ui, pal).clicked())
                };
                let trailing = |ui: &mut egui::Ui| {
                    ui.add(plain(text(time, 12.5, pal.text_muted)));
                    let stop = IconButton::new(Icon::Close, "Stop listening");
                    stop.show(ui, pal).clicked()
                };
                let ((pressed, back), stopped) = ends(ui, line, leading, trailing);
                (pressed, back, stopped)
            })
            .inner;
        if sounds {
            ui.ctx().request_repaint_after(TICK);
        }
        if pressed && sounds {
            open.player.pause();
        } else if pressed {
            open.player.play();
        }
        let id = id.clone();
        if stopped {
            self.playing.open.retain(|open| open.origin.id != id);
        } else if back {
            let (group, channel, direct) = (&group.id, channel.clone(), group.direct.is_some());
            match direct {
                true => self.open_direct(group),
                false => self.open_channel(group, &channel),
            }
            self.chats.go_to(group, &channel, &id);
            self.intents.push(Intent::Show);
        }
        true
    }

    /// Call after the page, with what [`Groups::playing_bar`] said before it. That knew only what
    /// was on screen until then.
    pub fn check_playing_bar(&self, ctx: &egui::Context, shown: bool) {
        let elsewhere = self.heard_elsewhere(ctx.cumulative_frame_nr()).is_some();
        if elsewhere != shown {
            ctx.request_repaint();
        }
    }

    /// The clip that was started last, if its card was not on screen since this frame.
    fn heard_elsewhere(&self, since: u64) -> Option<&Open> {
        let open = self.playing.latest()?;
        (!self.chats.shows(&open.origin, since)).then_some(open)
    }
}

/// A time as players show it: 0:12, 1:05 or 1:02:05.
pub(super) fn clock(time: Duration) -> String {
    let seconds = time.as_secs();
    let (hours, minutes, seconds) = (seconds / 3600, seconds / 60 % 60, seconds % 60);
    match hours {
        0 => format!("{minutes}:{seconds:02}"),
        _ => format!("{hours}:{minutes:02}:{seconds:02}"),
    }
}

/// How long something plays, to the nearest second. Even the shortest has one.
pub(super) fn length(milliseconds: u32) -> String {
    let seconds = (milliseconds.saturating_add(500) / 1000).max(1);
    clock(Duration::from_secs(seconds.into()))
}

/// What is heard right now. At its end a clip is back at its start.
pub(super) fn place(player: &Player) -> Duration {
    match player.state() {
        PlayerState::Ended => Duration::ZERO,
        _ => player.place(),
    }
}

/// It is heard, or about to be.
pub(super) fn sounds(player: &Player) -> bool {
    matches!(
        player.state(),
        PlayerState::Playing | PlayerState::Waiting { plays: true }
    )
}

/// A second of sound from the recorder of a browser.
#[cfg(any(test, debug_assertions))]
fn clip() -> Clip {
    let file = include_bytes!("../../clarity-media/src/clip/fixtures/chromium-opus.webm");
    Clip::read(file.to_vec()).expect("a clip")
}

#[cfg(any(test, debug_assertions))]
impl Playing {
    /// Somebody heard a part of this message and paused it.
    pub(in crate::groups) fn posed(
        &mut self,
        ctx: &egui::Context,
        group: &str,
        channel: &str,
        id: &str,
    ) {
        let origin = Origin {
            group: group.into(),
            channel: channel.into(),
            id: id.into(),
            sent_at: Some(0),
        };
        self.speed.set(Speed::OneAndAHalf);
        self.start(ctx, origin, clip(), Duration::from_millis(500));
        self.pause();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn origin(id: &str) -> Origin {
        Origin {
            group: "group".into(),
            channel: "text".into(),
            id: id.into(),
            sent_at: Some(1),
        }
    }

    #[test]
    fn one_plays_at_a_time_and_the_others_keep_their_place() {
        let ctx = egui::Context::default();
        let mut playing = Playing::default();
        let heard = |playing: &Playing| {
            let open = playing.open.iter().filter(|open| sounds(&open.player));
            open.map(|open| open.origin.id.clone()).collect::<Vec<_>>()
        };
        assert!(!playing.play("a"));
        let place = Duration::from_millis(400);
        playing.start(&ctx, origin("a"), clip(), place);
        assert_eq!(heard(&playing), ["a"]);
        playing.next_speed(playing.player("a").unwrap());
        playing.start(&ctx, origin("b"), clip(), Duration::ZERO);
        // Whoever wants one voice message faster wants the next one faster too.
        assert_eq!(playing.player("b").unwrap().speed(), Speed::OneAndAHalf);
        assert_eq!(heard(&playing), ["b"]);
        assert!(playing.player("a").unwrap().place() >= place);
        assert!(playing.play("a"));
        assert_eq!(heard(&playing), ["a"]);
        // Something that is not here yet makes room for itself, too.
        assert!(!playing.play("c"));
        assert!(heard(&playing).is_empty());
    }

    #[test]
    fn a_length_is_written_as_in_the_words_of_the_message() {
        for (kind, milliseconds, words) in clarity_protocol::media_words_examples() {
            let said = format!("({})", length(milliseconds));
            assert!(
                words.ends_with(&said),
                "{kind:?} {milliseconds}: {said}, {words}"
            );
        }
        assert_eq!(clock(Duration::from_millis(3_725_900)), "1:02:05");
    }

    #[test]
    fn a_clip_ends_with_its_message() {
        let ctx = egui::Context::default();
        let mut playing = Playing::default();
        for id in ["a", "b"] {
            playing.start(&ctx, origin(id), clip(), Duration::ZERO);
        }
        playing.drive(&Audio::default(), None, |origin, latest| {
            // Whoever decides knows which one was started last.
            assert_eq!(latest, origin.id == "b");
            origin.id != "b"
        });
        assert!(playing.player("b").is_none() && playing.player("a").is_some());
    }

    #[test]
    fn a_video_ends_with_its_file_and_has_no_bar() {
        let ctx = egui::Context::default();
        let mut playing = Playing::default();
        playing.start(&ctx, origin("lake"), crate::film::made_up(), Duration::ZERO);
        assert!(playing.latest().is_none());
        playing.drive(&Audio::default(), Some("lake"), |_, _| false);
        assert!(playing.player("lake").is_some());
        playing.drive(&Audio::default(), None, |_, _| true);
        assert!(playing.player("lake").is_none());
    }
}
