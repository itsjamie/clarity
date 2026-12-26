//! The GIFs for some words, page after page. The words are only in memory, and in the body of a
//! request to the group's own server.

use std::time::{Duration, Instant};

use clarity_protocol::{Gif, GifPage, MAX_GIF_QUERY_CHARS, gif_stem};
use tokio::{
    runtime::Handle,
    sync::oneshot::{self, error::TryRecvError},
};

use super::fetch::{Failure, Way};

/// Searches once nobody has typed for this long.
const STILL: Duration = Duration::from_millis(300);
/// The server counts the searches of the last minute, so there is room for another one soon.
const SOON: Duration = Duration::from_secs(5);
/// Every page counts as a search, and there are only so many in a minute. So the search ends after
/// this many pages in a row without anything new.
const VAIN: u8 = 3;

/// The page to ask for, and how many before it brought nothing new.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Page {
    number: u32,
    vain: u8,
}

const FIRST: Page = Page { number: 1, vain: 0 };

/// Where a search is. `R` is the answer to come.
///
/// ```text
/// any     --other words-->                        Typing. The GIFs for the old words are gone at once
/// Typing  --the words stand still, or Enter-->    Wanted
/// Wanted  --the server is asked-->                Asked
/// Asked   --a page, and there is another one-->   More
/// Asked   --the last page, or several in vain-->  End
/// Asked   --too many searches for now-->          Busy
/// Asked   --anything else-->                      Failed
/// Asked   --another pass-->                       Wanted
/// More    --the end of the list is near-->        Wanted
/// Busy    --after a while, or another pass-->     Wanted
/// Failed  --"Try again", or another pass-->       Wanted
/// ```
///
/// Only Asked has an answer to come, so one to an older question reaches nobody, and its request
/// ends. `busy` says that the server refused the try before. It shows until there is a page. No
/// state is terminal.
#[derive(Debug)]
enum At<R> {
    Typing {
        since: Instant,
    },
    Wanted {
        page: Page,
        busy: bool,
    },
    Asked {
        page: Page,
        busy: bool,
        answer: R,
        pass: String,
    },
    More(Page),
    End,
    Busy {
        page: Page,
        pass: String,
        since: Instant,
    },
    Failed {
        page: Page,
        pass: String,
    },
}

/// What to say about a search.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Says {
    /// The next ones are on their way.
    Waits,
    Nothing,
    Busy,
    Failed,
    /// There are none for these words.
    None,
}

pub(super) struct Machine<R> {
    words: String,
    gifs: Vec<Gif>,
    at: At<R>,
}

impl<R> Default for Machine<R> {
    /// What is popular.
    fn default() -> Self {
        Self {
            words: String::new(),
            gifs: vec![],
            at: At::Wanted {
                page: FIRST,
                busy: false,
            },
        }
    }
}

impl<R> Machine<R> {
    pub fn words(&self) -> &str {
        &self.words
    }

    pub fn gifs(&self) -> &[Gif] {
        &self.gifs
    }

    pub fn says(&self) -> Says {
        match self.at {
            At::Wanted { busy: true, .. } | At::Asked { busy: true, .. } | At::Busy { .. } => {
                Says::Busy
            }
            At::Typing { .. } | At::Wanted { .. } | At::Asked { .. } => Says::Waits,
            At::Failed { .. } => Says::Failed,
            At::End if self.gifs.is_empty() => Says::None,
            At::More(_) | At::End => Says::Nothing,
        }
    }

    /// The text in the field, in every frame.
    pub fn typed(&mut self, text: &str, now: Instant) {
        let words = search_words(text);
        if words != self.words {
            *self = Self {
                words,
                gifs: vec![],
                at: At::Typing { since: now },
            };
        }
    }

    /// Does not wait any longer for more words.
    pub fn enter(&mut self) {
        if let At::Typing { .. } = self.at {
            self.want(FIRST, false);
        }
    }

    /// Somebody sees the end soon.
    pub fn more(&mut self) {
        if let At::More(page) = self.at {
            self.want(page, false);
        }
    }

    pub fn again(&mut self) {
        if let At::Failed { page, .. } = self.at {
            self.want(page, false);
        }
    }

    fn want(&mut self, page: Page, busy: bool) {
        self.at = At::Wanted { page, busy };
    }

    /// Goes on when it is time for that. Returns when it will be.
    fn wait(&mut self, current: &str, now: Instant) -> Option<Instant> {
        let next = match &self.at {
            At::Typing { since } => *since + STILL,
            At::Busy { since, pass, .. } if pass == current => *since + SOON,
            At::Asked { pass, .. } | At::Failed { pass, .. } if pass == current => return None,
            At::Busy { .. } | At::Asked { .. } | At::Failed { .. } => now,
            At::Wanted { .. } | At::More(_) | At::End => return None,
        };
        if next > now {
            return Some(next);
        }
        let (page, busy) = match self.at {
            At::Busy { page, .. } => (page, true),
            At::Asked { page, busy, .. } => (page, busy),
            At::Failed { page, .. } => (page, false),
            _ => (FIRST, false),
        };
        self.want(page, busy);
        None
    }

    fn ask(&mut self, answer: R, pass: &str) {
        if let At::Wanted { page, busy } = self.at {
            self.at = At::Asked {
                page,
                busy,
                answer,
                pass: pass.into(),
            };
        }
    }

    fn answered(&mut self, answer: Result<GifPage, Failure>, now: Instant) {
        let At::Asked { page, pass, .. } = &mut self.at else {
            return;
        };
        let (page, pass) = (*page, std::mem::take(pass));
        self.at = match answer {
            Ok(found) => {
                let before = self.gifs.len();
                for gif in found.gifs {
                    // What is popular changes in between, so a page can repeat some.
                    let known = self.gifs.iter().any(|own| own.name == gif.name);
                    if !known && gif_stem(&gif.name).is_some() {
                        self.gifs.push(gif);
                    }
                }
                let vain = match self.gifs.len() > before {
                    true => 0,
                    false => page.vain + 1,
                };
                match found.next.filter(|_| vain < VAIN) {
                    Some(number) => At::More(Page { number, vain }),
                    None => At::End,
                }
            }
            Err(Failure::Busy) => At::Busy {
                page,
                pass,
                since: now,
            },
            Err(_) => At::Failed { page, pass },
        };
    }
}

pub(super) type Search = Machine<oneshot::Receiver<Result<GifPage, Failure>>>;

impl Search {
    /// When the app has to draw the next frame, so that the search goes on.
    pub fn wake(&self, now: Instant) -> Option<Duration> {
        match self.at {
            At::Typing { since } => Some((since + STILL).saturating_duration_since(now)),
            At::Wanted { .. } => Some(Duration::ZERO),
            _ => None,
        }
    }

    #[cfg(any(test, debug_assertions))]
    pub fn pose(&mut self, answer: Option<Result<GifPage, Failure>>) {
        self.enter();
        let (send, never) = oneshot::channel();
        std::mem::forget(send);
        self.ask(never, super::DEMO);
        if let Some(answer) = answer {
            self.answered(answer, Instant::now());
        }
    }

    /// Before each frame while the panel is open.
    pub fn drive(&mut self, ctx: &egui::Context, runtime: Option<&Handle>, way: &Way) {
        let now = Instant::now();
        if let At::Asked { answer, .. } = &mut self.at {
            match answer.try_recv() {
                Ok(answer) => self.answered(answer, now),
                Err(TryRecvError::Closed) => self.answered(Err(Failure::Unavailable), now),
                Err(TryRecvError::Empty) => {}
            }
        }
        if let Some(next) = self.wait(&way.pass, now) {
            ctx.request_repaint_after(next - now);
        }
        let At::Wanted { page, .. } = self.at else {
            return;
        };
        let Some(runtime) = runtime else { return };
        let (mut send, answer) = oneshot::channel();
        let page = way.clone().search(self.words.clone(), page.number);
        let ctx = ctx.clone();
        runtime.spawn(async move {
            tokio::select! {
                biased;
                () = send.closed() => {}
                page = page => {
                    let _ = send.send(page);
                    ctx.request_repaint();
                }
            }
        });
        self.ask(answer, &way.pass);
    }
}

/// What the server takes to search for: some words on one line.
fn search_words(text: &str) -> String {
    let apart = |c: char| c.is_whitespace() || c.is_control();
    let words: Vec<_> = text.split(apart).filter(|word| !word.is_empty()).collect();
    let words: String = words.join(" ").chars().take(MAX_GIF_QUERY_CHARS).collect();
    words.trim_end().to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    type One = Machine<u8>;

    fn page(names: &[&str], next: Option<u32>) -> Result<GifPage, Failure> {
        let gif = |name: &&str| Gif {
            name: (*name).into(),
            title: String::new(),
            width: 4,
            height: 3,
            still: true,
        };
        let gifs = names.iter().map(gif).collect();
        Ok(GifPage { gifs, next })
    }

    fn names(search: &One) -> Vec<&str> {
        search.gifs().iter().map(|gif| gif.name.as_str()).collect()
    }

    fn asked(search: &One) -> Option<u32> {
        match search.at {
            At::Asked { page, .. } => Some(page.number),
            _ => None,
        }
    }

    /// Asks and gets this answer.
    fn answer(search: &mut One, answer: Result<GifPage, Failure>, now: Instant) {
        search.ask(1, "one");
        assert!(asked(search).is_some(), "nothing to ask for");
        search.answered(answer, now);
    }

    #[test]
    fn it_starts_with_what_is_popular_and_goes_on_page_by_page() {
        let now = Instant::now();
        let mut search = One::default();
        assert_eq!((search.words(), search.says()), ("", Says::Waits));
        answer(&mut search, page(&["a.gif", "b.webp"], Some(2)), now);
        assert_eq!(search.says(), Says::Nothing);
        search.ask(1, "one");
        assert_eq!(asked(&search), None, "nobody is near the end yet");
        search.more();
        search.ask(1, "one");
        assert_eq!((asked(&search), search.says()), (Some(2), Says::Waits));
        // Some come again, and one has a name that nobody can load.
        let two = page(&["b.webp", "c.gif", "../d.gif"], None);
        search.answered(two, now);
        assert_eq!(names(&search), ["a.gif", "b.webp", "c.gif"]);
        assert!(matches!(search.at, At::End));
        search.more();
        assert!(matches!(search.at, At::End));
    }

    #[test]
    fn other_words_wait_until_they_stand_still_and_drop_what_was_there() {
        let now = Instant::now();
        let mut search = One::default();
        answer(&mut search, page(&["a.gif"], Some(2)), now);
        search.typed(" ", now);
        assert_eq!(names(&search), ["a.gif"], "these are the same words");
        search.typed("cat", now);
        assert!(names(&search).is_empty() && search.says() == Says::Waits);
        search.typed("cats ", now + STILL / 2);
        let next = search.wait("one", now + STILL);
        assert_eq!(next, Some(now + STILL + STILL / 2));
        search.ask(1, "one");
        assert_eq!(asked(&search), None);
        assert_eq!(search.wait("one", now + 2 * STILL), None);
        search.ask(1, "one");
        assert_eq!((asked(&search), search.words()), (Some(1), "cats"));
        // Enter does not wait.
        search.typed("dogs", now);
        search.enter();
        search.ask(1, "one");
        assert_eq!(asked(&search), Some(1));
    }

    #[test]
    fn an_answer_to_other_words_counts_for_nothing() {
        let now = Instant::now();
        let mut search = One::default();
        search.ask(1, "one");
        search.typed("cats", now);
        // Its receiver is gone with the question.
        search.answered(page(&["old.gif"], None), now);
        assert!(names(&search).is_empty() && search.says() == Says::Waits);
    }

    #[test]
    fn a_refused_search_tries_again_by_itself_and_says_so_until_there_is_a_page() {
        let now = Instant::now();
        let mut search = One::default();
        answer(&mut search, page(&["a.gif"], Some(2)), now);
        search.more();
        answer(&mut search, Err(Failure::Busy), now);
        assert_eq!(search.says(), Says::Busy);
        assert_eq!(names(&search), ["a.gif"]);
        assert_eq!(search.wait("one", now), Some(now + SOON));
        search.wait("one", now + SOON);
        assert_eq!(search.says(), Says::Busy);
        search.ask(2, "one");
        assert_eq!((asked(&search), search.says()), (Some(2), Says::Busy));
        search.answered(page(&["b.gif"], None), now);
        assert_eq!(search.says(), Says::Nothing);
        assert_eq!(names(&search), ["a.gif", "b.gif"]);
    }

    #[test]
    fn a_failed_search_waits_for_the_user_or_another_pass() {
        let now = Instant::now();
        let mut search = One::default();
        answer(&mut search, Err(Failure::Unavailable), now);
        assert_eq!(search.says(), Says::Failed);
        assert_eq!(search.wait("one", now + 100 * SOON), None);
        assert_eq!(search.says(), Says::Failed);
        search.again();
        assert_eq!(search.says(), Says::Waits);
        answer(&mut search, Err(Failure::Refused), now);
        search.wait("two", now);
        assert_eq!(search.says(), Says::Waits);
        // The server started again while it was asked.
        search.ask(1, "one");
        search.wait("two", now);
        assert_eq!(asked(&search), None);
        search.ask(2, "two");
        assert_eq!(asked(&search), Some(1));
        search.answered(Err(Failure::Busy), now);
        search.wait("three", now);
        assert!(matches!(search.at, At::Wanted { busy: true, .. }));
    }

    #[test]
    fn it_ends_after_a_few_pages_without_anything_new() {
        let now = Instant::now();
        let mut search = One::default();
        answer(&mut search, page(&["a.gif"], Some(2)), now);
        for next in 3..=5 {
            assert!(matches!(search.at, At::More(_)), "page {next}");
            search.more();
            answer(&mut search, page(&["a.gif"], Some(next)), now);
        }
        assert!(matches!(search.at, At::End));
        let mut search = One::default();
        search.typed("xyz", now);
        search.enter();
        answer(&mut search, page(&[], None), now);
        assert_eq!(search.says(), Says::None);
    }

    #[test]
    fn words_go_out_on_one_line_and_not_too_long() {
        assert_eq!(
            search_words("  happy\n\tcat \u{7}waves "),
            "happy cat waves"
        );
        assert_eq!(search_words(" \n"), "");
        let long = search_words(&"ä ".repeat(100));
        assert_eq!(long.chars().count(), MAX_GIF_QUERY_CHARS - 1);
    }
}
