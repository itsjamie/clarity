//! The pictures in the conversations, and the stills of videos. The server makes a small one of each,
//! and only that one loads
//! by itself, near the screen. The rules are those of the browser (`pictures-machine.ts`).
//! `picture_viewer.rs` shows the original.
use super::{
    files::{Enclosed, Work, io},
    viewer::Viewer,
};
use clarity_client::presence::FileClient;
use clarity_protocol::GroupError;
use egui::{TextureHandle, Vec2};
use std::{
    collections::{HashMap, HashSet},
    time::{Duration, Instant},
};
use tokio::runtime::Handle;

/// Where a message is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::groups) struct At {
    pub group: String,
    pub channel: String,
}

impl At {
    pub(super) fn is(&self, group: &str, channel: &str) -> bool {
        self.group == group && self.channel == channel
    }
}

/// A picture or a video that came with a message.
#[derive(Clone, PartialEq, Eq)]
pub(in crate::groups) struct Shared {
    pub at: At,
    /// The message.
    pub id: String,
    pub(super) file: Enclosed,
}

/// The small picture of a file. Waiting is in line, and Loading has the only transfer. Shown is
/// decoded. Failed says why. Somebody can ask for that one again, and one that nobody asked for
/// gets another chance when it comes back on screen.
pub(super) enum Small {
    Waiting {
        asked: bool,
        tries: u8,
    },
    Loading {
        asked: bool,
        tries: u8,
        work: Work<Result<TextureHandle, GroupError>>,
    },
    Shown(TextureHandle),
    Failed {
        asked: bool,
        error: GroupError,
    },
}

struct Picture {
    shared: Shared,
    small: Small,
}

/// The pictures of all messages in memory.
///
/// One that comes near the screen gets in line. If it leaves before its turn, it gives the place
/// up, unless somebody asked for it. The server counts the transfers of everyone behind one
/// address, and people need some for files of their own. So these go one at a time and only a few
/// in a minute, and they rest when the server is busy. What somebody asks for goes first, waits for
/// nothing, and fails at once with its reason.
///
/// Every event names its message, and only one that still waits or loads can start or end. Keep
/// drops everything about messages that are gone, and with it a transfer. No terminal state.
#[derive(Default)]
struct Gallery {
    /// The one that came on screen last is at the end.
    pictures: Vec<Picture>,
    /// The messages on screen, or close to it.
    near: HashSet<String>,
    /// When transfers started that nobody asked for.
    starts: Vec<Instant>,
    /// Until then no other one starts by itself.
    rest: Option<Instant>,
}

/// The server allows 24 transfers a minute. Half of them stay for people.
const PER_MINUTE: usize = 12;
const MINUTE: Duration = Duration::from_secs(60);
/// Decoded pictures take memory. This many cover a few screens.
const SHOWN: usize = 40;
const TRIES: u8 = 3;

/// How long to rest after an error that passes.
fn rests(error: GroupError) -> Option<Duration> {
    let seconds = match error {
        GroupError::LimitReached => 5,
        GroupError::Unavailable => 15,
        GroupError::RateLimited => 30,
        _ => return None,
    };
    Some(Duration::from_secs(seconds))
}

#[derive(Debug, PartialEq, Eq)]
enum Next {
    Nothing,
    /// Nothing may start before that.
    Wait(Duration),
    Start {
        id: String,
        asked: bool,
    },
}

impl Gallery {
    fn at(&self, id: &str) -> Option<usize> {
        self.pictures.iter().position(|own| own.shared.id == id)
    }

    /// It is on screen, or will be soon.
    fn near(&mut self, shared: &Shared) {
        self.near.insert(shared.id.clone());
        let waiting = Picture {
            shared: shared.clone(),
            small: Small::Waiting {
                asked: false,
                tries: 0,
            },
        };
        let Some(i) = self.at(&shared.id) else {
            return self.pictures.push(waiting);
        };
        match self.pictures[i].small {
            Small::Failed {
                asked: false,
                error,
            } if rests(error).is_some() => {
                self.pictures.remove(i);
                self.pictures.push(waiting);
            }
            Small::Shown(_) => {
                let last = self.pictures.remove(i);
                self.pictures.push(last);
            }
            _ => {}
        }
    }

    fn far(&mut self, id: &str) {
        self.near.remove(id);
        self.pictures.retain(|own| {
            own.shared.id != id || !matches!(own.small, Small::Waiting { asked: false, .. })
        });
    }

    /// Somebody wants to see it.
    fn ask(&mut self, shared: &Shared) {
        let small = Small::Waiting {
            asked: true,
            tries: 0,
        };
        match self.at(&shared.id).map(|i| &mut self.pictures[i].small) {
            Some(Small::Shown(_) | Small::Loading { .. }) => {}
            Some(own) => *own = small,
            None => self.pictures.push(Picture {
                shared: shared.clone(),
                small,
            }),
        }
    }

    fn start(&mut self, id: &str, now: Instant) {
        let Some(i) = self.at(id) else { return };
        let small = &mut self.pictures[i].small;
        let Small::Waiting { asked, tries } = *small else {
            return;
        };
        *small = Small::Loading {
            asked,
            tries,
            work: Work::Due,
        };
        if !asked {
            self.starts.retain(|start| *start + MINUTE > now);
            self.starts.push(now);
        }
    }

    fn loaded(&mut self, id: &str, picture: TextureHandle) {
        let Some(i) = self.at(id) else { return };
        let small = &mut self.pictures[i].small;
        if !matches!(small, Small::Loading { .. }) {
            return;
        }
        *small = Small::Shown(picture);
        let shown = |own: &Picture| matches!(own.small, Small::Shown(_));
        let mut many = self.pictures.iter().filter(|own| shown(own)).count();
        let near = &self.near;
        self.pictures.retain(|own| {
            let goes =
                many > SHOWN && shown(own) && own.shared.id != id && !near.contains(&own.shared.id);
            many -= usize::from(goes);
            !goes
        });
    }

    fn failed(&mut self, id: &str, error: GroupError, now: Instant) {
        let Some(i) = self.at(id) else { return };
        let small = &mut self.pictures[i].small;
        let Small::Loading { asked, tries, .. } = *small else {
            return;
        };
        let pause = rests(error).filter(|_| !asked);
        *small = match pause.is_some() && tries + 1 < TRIES {
            true => Small::Waiting {
                asked,
                tries: tries + 1,
            },
            false => Small::Failed { asked, error },
        };
        if let Some(pause) = pause {
            self.rest = Some(now + pause);
        }
    }

    /// Forgets the pictures of all other messages.
    fn keep(&mut self, stays: impl Fn(&Shared) -> bool) {
        let near = &mut self.near;
        self.pictures.retain(|own| {
            let stays = stays(&own.shared);
            if !stays {
                near.remove(&own.shared.id);
            }
            stays
        });
    }

    /// The picture whose turn it is.
    fn next(&self, now: Instant) -> Next {
        let line = || {
            self.pictures.iter().filter_map(|own| match own.small {
                Small::Waiting { asked, .. } => Some((&own.shared.id, asked)),
                _ => None,
            })
        };
        let mut loading = self.pictures.iter();
        let busy = loading.any(|own| matches!(own.small, Small::Loading { .. }));
        let first = line().find(|(_, asked)| *asked).or_else(|| line().next());
        let Some((id, asked)) = first.filter(|_| !busy) else {
            return Next::Nothing;
        };
        let recent = self.starts.iter().filter(|start| **start + MINUTE > now);
        let recent: Vec<_> = recent.collect();
        let oldest = recent.len().checked_sub(PER_MINUTE).map(|i| *recent[i]);
        let free = oldest.map(|oldest| oldest + MINUTE).max(self.rest);
        let wait = free.map_or(Duration::ZERO, |free| free.saturating_duration_since(now));
        if !asked && !wait.is_zero() {
            return Next::Wait(wait);
        }
        Next::Start {
            id: id.clone(),
            asked,
        }
    }
}

/// What a frame of a conversation shows of its pictures, and what somebody wants of them.
#[derive(Default)]
pub(super) struct Seen {
    /// On screen, or close to it.
    pub near: Vec<Shared>,
    /// Somebody asks for one that did not load.
    pub ask: Option<Shared>,
    /// Somebody opens one.
    pub open: Option<Viewer>,
}

/// Loads the small pictures of messages near the screen, and keeps them while their messages are in
/// memory.
#[derive(Default)]
pub(in crate::groups) struct Pictures {
    gallery: Gallery,
    /// How large a picture was. The next time its place has the right size.
    sizes: HashMap<String, Vec2>,
}

impl Pictures {
    pub(super) fn get(&self, id: &str) -> Option<&Small> {
        let i = self.gallery.at(id)?;
        Some(&self.gallery.pictures[i].small)
    }

    pub(super) fn shown(&self, id: &str) -> Option<&TextureHandle> {
        match self.get(id)? {
            Small::Shown(picture) => Some(picture),
            _ => None,
        }
    }

    /// Of the small picture, once it was there.
    pub(super) fn size(&self, id: &str) -> Option<Vec2> {
        self.sizes.get(id).copied()
    }

    /// The pictures that are on screen now, or close to it. Those from before are not any more.
    pub(in crate::groups) fn on_screen(&mut self, now: &[Shared]) {
        let gone = |id: &&String| now.iter().all(|own| own.id != **id);
        let left: Vec<_> = self.gallery.near.iter().filter(gone).cloned().collect();
        for id in left {
            self.gallery.far(&id);
        }
        for own in now {
            if !self.gallery.near.contains(&own.id) {
                self.gallery.near(own);
            }
        }
    }

    pub(super) fn ask(&mut self, shared: &Shared) {
        self.gallery.ask(shared);
    }

    /// Takes the answer, and starts the next one. `free` says whether one can load right now, next
    /// to the files that people move.
    pub(in crate::groups) fn drive(
        &mut self,
        ctx: &egui::Context,
        runtime: Option<&Handle>,
        (free, now): (bool, Instant),
        client: impl Fn(&At) -> Option<FileClient>,
    ) {
        let answer = self.gallery.pictures.iter_mut().find_map(|own| {
            let Small::Loading { work, .. } = &mut own.small else {
                return None;
            };
            Some((own.shared.id.clone(), work.poll()?))
        });
        match answer {
            Some((id, Ok(Ok(picture)))) => {
                self.sizes.insert(id.clone(), picture.size_vec2());
                self.gallery.loaded(&id, picture);
            }
            Some((id, Ok(Err(error)))) => self.gallery.failed(&id, error, now),
            // It never reached the server.
            Some((id, Err(_))) => self.gallery.failed(&id, GroupError::Unavailable, now),
            None => {}
        }
        match self.gallery.next(now) {
            Next::Start { id, asked } if asked || free => self.gallery.start(&id, now),
            Next::Wait(wait) => ctx.request_repaint_after(wait),
            _ => {}
        }
        for own in &mut self.gallery.pictures {
            if let Small::Loading { work, .. } = &mut own.small {
                let (shared, shown) = (own.shared.clone(), ctx.clone());
                work.start(ctx, runtime, || {
                    Some(load(client(&shared.at)?, shown, shared))
                });
            }
        }
    }

    /// As if it was just loaded, or could not be, for pictures of the app and tests.
    #[cfg(any(test, debug_assertions))]
    pub(super) fn put(&mut self, shared: &Shared, small: Result<TextureHandle, GroupError>) {
        // Scenes follow each other with other files under the same ids.
        self.gallery.keep(|own| own.id != shared.id);
        self.gallery.ask(shared);
        self.gallery.start(&shared.id, Instant::now());
        match small {
            Ok(picture) => {
                self.sizes.insert(shared.id.clone(), picture.size_vec2());
                self.gallery.loaded(&shared.id, picture);
            }
            Err(error) => self.gallery.failed(&shared.id, error, Instant::now()),
        }
    }

    /// Forgets the pictures of messages that are gone.
    pub(in crate::groups) fn keep(&mut self, stays: impl Fn(&Shared) -> bool) {
        self.gallery.keep(stays);
        let gallery = &self.gallery;
        // One that made room for others comes back when somebody returns to it.
        if self.sizes.len() > 4 * SHOWN {
            self.sizes.retain(|id, _| gallery.at(id).is_some());
        }
    }
}

async fn load(
    client: FileClient,
    ctx: egui::Context,
    Shared { id, file, .. }: Shared,
) -> Result<Result<TextureHandle, GroupError>, &'static str> {
    let bytes = match &file {
        Enclosed::File(file) => client.fetch(&id, file, true, &|_| ()).await,
        Enclosed::Media(media) => client.fetch_media(&id, media, true, &|_| ()).await,
    };
    let bytes = match bytes {
        Ok(bytes) => bytes,
        Err(error) => return Ok(Err(error)),
    };
    let image = tokio::task::spawn_blocking(move || match file {
        Enclosed::File(_) => io::thumbnail(&bytes),
        Enclosed::Media(_) => io::still(&bytes),
    });
    let image = image.await;
    // A picture that cannot be drawn stays that way.
    let image = image.ok().and_then(Result::ok).ok_or(GroupError::Invalid);
    let shown = |image| ctx.load_texture("attachment", image, egui::TextureOptions::LINEAR);
    Ok(image.map(shown))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shared(id: &str) -> Shared {
        Shared {
            at: At {
                group: "group".into(),
                channel: "text".into(),
            },
            id: id.into(),
            file: Enclosed::File(clarity_protocol::Attachment::Expired),
        }
    }

    fn texture() -> TextureHandle {
        let image = egui::ColorImage::filled([4, 3], egui::Color32::BLUE);
        egui::Context::default().load_texture("test", image, Default::default())
    }

    /// Pictures of messages that just came near the screen.
    fn near(ids: &[&str]) -> Gallery {
        let mut gallery = Gallery::default();
        for id in ids {
            gallery.near(&shared(id));
        }
        gallery
    }

    fn show(gallery: &mut Gallery, id: &str, now: Instant) {
        gallery.near(&shared(id));
        gallery.start(id, now);
        gallery.loaded(id, texture());
    }

    fn states(gallery: &Gallery) -> Vec<String> {
        let state = |own: &Picture| match own.small {
            Small::Waiting { .. } => "waits",
            Small::Loading { .. } => "loads",
            Small::Shown(_) => "shows",
            Small::Failed { .. } => "failed",
        };
        let all = gallery.pictures.iter();
        all.map(|own| format!("{} {}", own.shared.id, state(own)))
            .collect()
    }

    fn turn(id: &str, asked: bool) -> Next {
        Next::Start {
            id: id.into(),
            asked,
        }
    }

    #[test]
    fn what_is_near_the_screen_loads_one_after_the_other() {
        let now = Instant::now();
        let mut gallery = near(&["a", "b"]);
        assert_eq!(gallery.next(now), turn("a", false));
        gallery.start("a", now);
        assert_eq!(states(&gallery), ["a loads", "b waits"]);
        assert_eq!(gallery.next(now), Next::Nothing);
        gallery.loaded("a", texture());
        assert_eq!(states(&gallery), ["a shows", "b waits"]);
        assert_eq!(gallery.next(now), turn("b", false));
    }

    #[test]
    fn a_message_that_scrolls_away_gives_up_its_place_but_not_a_transfer_that_began() {
        let mut gallery = near(&["a", "b"]);
        gallery.start("a", Instant::now());
        gallery.far("a");
        gallery.far("b");
        assert_eq!(states(&gallery), ["a loads"]);
        // Somebody asked for this one.
        let mut gallery = near(&["a"]);
        gallery.ask(&shared("a"));
        gallery.far("a");
        assert_eq!(states(&gallery), ["a waits"]);
    }

    #[test]
    fn what_somebody_asks_for_goes_first_and_says_at_once_why_it_failed() {
        let now = Instant::now();
        let mut gallery = near(&["a", "b"]);
        gallery.ask(&shared("b"));
        assert_eq!(gallery.next(now), turn("b", true));
        gallery.start("b", now);
        gallery.failed("b", GroupError::LimitReached, now);
        assert_eq!(states(&gallery), ["a waits", "b failed"]);
        // It took no time from the others, and it is another try to ask again.
        assert!(gallery.starts.is_empty() && gallery.rest.is_none());
        gallery.ask(&shared("b"));
        assert_eq!(gallery.next(now), turn("b", true));
    }

    #[test]
    fn twelve_in_a_minute_start_by_themselves_so_people_can_still_move_files() {
        let begin = Instant::now();
        let at = |ms| begin + Duration::from_millis(ms);
        let mut gallery = Gallery::default();
        for i in 0..12 {
            show(&mut gallery, &format!("m{i}"), at(i * 100));
        }
        gallery.near(&shared("next"));
        let wait = Duration::from_secs(58);
        assert_eq!(gallery.next(at(2_000)), Next::Wait(wait));
        assert_eq!(gallery.next(at(60_000)), turn("next", false));
        // What is over does not add up.
        show(&mut gallery, "next", at(60_050));
        assert_eq!(gallery.starts.len(), 12);
        gallery.near(&shared("another"));
        let wait = Duration::from_millis(50);
        assert_eq!(gallery.next(at(60_050)), Next::Wait(wait));
        // Nobody who asks has to wait for that.
        gallery.ask(&shared("another"));
        assert_eq!(gallery.next(at(60_050)), turn("another", true));
    }

    #[test]
    fn it_rests_after_an_error_that_passes_and_stops_after_three_tries() {
        let begin = Instant::now();
        let at = |seconds| begin + Duration::from_secs(seconds);
        let mut gallery = near(&["a"]);
        gallery.start("a", at(0));
        gallery.failed("a", GroupError::LimitReached, at(1));
        assert_eq!(states(&gallery), ["a waits"]);
        assert_eq!(gallery.next(at(1)), Next::Wait(Duration::from_secs(5)));
        assert_eq!(gallery.next(at(6)), turn("a", false));
        for error in [GroupError::Unavailable, GroupError::RateLimited] {
            gallery.start("a", at(6));
            gallery.failed("a", error, at(6));
        }
        assert_eq!(states(&gallery), ["a failed"]);
        assert_eq!(gallery.next(at(90)), Next::Nothing);
        // It gets another chance when it comes back on screen.
        gallery.far("a");
        gallery.near(&shared("a"));
        assert_eq!(states(&gallery), ["a waits"]);
    }

    #[test]
    fn a_file_that_is_gone_is_left_alone_also_when_it_comes_back_on_screen() {
        let now = Instant::now();
        let mut gallery = near(&["a"]);
        gallery.start("a", now);
        gallery.failed("a", GroupError::NotFound, now);
        assert!(gallery.rest.is_none());
        gallery.far("a");
        gallery.near(&shared("a"));
        assert_eq!(states(&gallery), ["a failed"]);
    }

    #[test]
    fn forty_stay_decoded_and_the_ones_that_left_the_screen_first_go() {
        let now = Instant::now();
        let many = |count| {
            let mut gallery = Gallery::default();
            for i in 0..count {
                show(&mut gallery, &format!("m{i}"), now);
            }
            gallery
        };
        let mut gallery = many(SHOWN);
        for id in ["m0", "m1", "m2"] {
            gallery.far(id);
        }
        // Somebody went back to this one for a moment.
        gallery.near(&shared("m0"));
        gallery.far("m0");
        show(&mut gallery, "next", now);
        assert_eq!(gallery.pictures.len(), SHOWN);
        assert!(gallery.at("m1").is_none() && gallery.at("m0").is_some());
        // Nothing on screen goes, however many there are.
        assert_eq!(many(SHOWN + 1).pictures.len(), SHOWN + 1);
    }

    #[test]
    fn what_ends_after_its_message_is_gone_or_did_not_begin_changes_nothing() {
        let now = Instant::now();
        let mut gallery = near(&["a"]);
        gallery.start("a", now);
        gallery.keep(|_| false);
        gallery.start("a", now);
        gallery.loaded("a", texture());
        gallery.failed("a", GroupError::Unavailable, now);
        assert!(gallery.pictures.is_empty() && gallery.near.is_empty());
        assert!(gallery.rest.is_none());
        let mut gallery = near(&["a"]);
        gallery.loaded("a", texture());
        gallery.failed("a", GroupError::NotFound, now);
        assert_eq!(states(&gallery), ["a waits"]);
        gallery.start("a", now);
        gallery.loaded("a", texture());
        gallery.ask(&shared("a"));
        gallery.keep(|_| true);
        assert_eq!(states(&gallery), ["a shows"]);
    }

    #[test]
    fn a_picture_waits_only_while_its_message_is_near_the_screen() {
        let mut pictures = Pictures::default();
        let [a, b] = ["a", "b"].map(shared);
        pictures.on_screen(&[a, b.clone()]);
        pictures.on_screen(&[b]);
        assert!(pictures.get("a").is_none() && pictures.get("b").is_some());
    }

    #[test]
    fn it_waits_for_the_files_of_people_and_tries_again_without_a_server() {
        let (ctx, now) = (egui::Context::default(), Instant::now());
        let mut pictures = Pictures::default();
        pictures.on_screen(&[shared("a")]);
        for (free, state) in [(false, "a waits"), (true, "a loads"), (true, "a waits")] {
            pictures.drive(&ctx, None, (free, now), |_| None);
            assert_eq!(states(&pictures.gallery), [state]);
        }
        let rest = pictures.gallery.next(now);
        assert_eq!(rest, Next::Wait(Duration::from_secs(15)));
    }

    #[test]
    fn a_picture_that_made_room_for_others_gets_its_place_back_at_the_right_size() {
        let mut pictures = Pictures::default();
        pictures.put(&shared("a"), Ok(texture()));
        pictures.keep(|_| false);
        assert!(pictures.get("a").is_none());
        assert_eq!(pictures.size("a"), Some(egui::vec2(4.0, 3.0)));
    }
}
