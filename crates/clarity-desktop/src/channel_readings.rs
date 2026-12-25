//! What of a page has to be read again.
//!
//! The server has a number for every conversation that differs after each post, edit, deletion and
//! reaction there. It comes with every page and with every roster of the same connection. When a
//! roster brings another one than the page on screen has, everything read before is old. The own
//! command makes nothing old, because its answer brings its page and its number along.
//!
//! A number starts anywhere and can start over, so it is only compared, and only when a roster or a
//! page arrives. Older servers have none. A block by somebody else and a file that ends do not
//! change it, so an open page is also read now and then.
use clarity_protocol::ChannelMessage;
use std::{
    collections::HashSet,
    time::{Duration, Instant},
};

/// How often the messages on screen are read again from a server without numbers, and how long a
/// refused reading waits.
pub(super) const REFRESH: Duration = Duration::from_secs(5);
/// The same where the server says when something changed.
pub(super) const SELDOM: Duration = Duration::from_secs(60);
/// As many as one answer has.
const PART: usize = 30;
/// Stands for the end of the page. There may be no message.
const END: &str = "";

/// The first and the last message in view.
pub(super) type Sight = (String, String);

#[derive(Default)]
pub(super) struct Readings {
    /// The one that the server told last.
    activity: Option<u32>,
    /// The messages that were read since it changed.
    fresh: HashSet<String>,
    /// There is something new at the end, wherever the reader is.
    more: bool,
    /// The server had no time. Not before then.
    rest: Option<Instant>,
    /// They came over a connection that is gone.
    lost: bool,
}

impl Readings {
    /// An answer with these messages, `last` ones of the page or a part of it.
    pub fn of(messages: &[ChannelMessage], last: bool, activity: Option<u32>) -> Self {
        let ids = messages.iter().map(|message| message.id.clone());
        Self {
            activity,
            fresh: ids.chain(last.then(|| END.to_owned())).collect(),
            ..Self::default()
        }
    }

    /// Goes on from those of the page that an answer belongs to.
    pub fn follow(&mut self, before: Self) {
        self.more = before.more && !self.fresh.contains(END);
        // Another connection has other numbers.
        if self.activity == before.activity && !before.lost {
            self.fresh.extend(before.fresh);
        }
    }

    /// A roster has come, from the connection that the page is from.
    pub fn heard(&mut self, activity: u32) {
        if self.activity != Some(activity) {
            self.activity = Some(activity);
            self.fresh.clear();
        }
    }

    /// Everything is old.
    pub fn expire(&mut self) {
        self.fresh.clear();
    }

    /// The next connection can lead to another server, which knows less.
    pub fn lost(&mut self) {
        self.lost = true;
        self.rest = None;
    }

    pub fn is_lost(&self) -> bool {
        self.lost
    }

    /// This message was read since anything changed or failed.
    pub fn is_fresh(&self, id: &str) -> bool {
        !self.lost && self.fresh.contains(id)
    }

    pub fn more(&mut self) {
        self.more = true;
    }

    pub fn refused(&mut self, now: Instant) {
        self.rest = Some(now + REFRESH);
    }

    pub fn rest(&self) -> Option<Instant> {
        self.rest
    }

    pub fn every(&self) -> Duration {
        match self.activity {
            Some(_) => SELDOM,
            None => REFRESH,
        }
    }

    /// Where the next part ends that has to be read again: before a message, or with the page. Only
    /// what is in view counts. The rest is read when it gets there. `all` of it is old when its
    /// time is over.
    pub fn old(
        &self,
        messages: &[ChannelMessage],
        sight: Option<&Sight>,
        all: bool,
    ) -> Option<Before> {
        if self.more {
            return Some(None);
        }
        let (first, end) = range(messages, sight);
        // Behind the last message is the end.
        let last = if end == messages.len() { end } else { end - 1 };
        let id = |at: usize| messages.get(at).map_or(END, |message| &message.id);
        let old = (first..=last).find(|at| all || !self.fresh.contains(id(*at)))?;
        Some(before(messages, old, end))
    }
}

/// The message before which a part ends. None is the end of the page.
pub(super) type Before = Option<String>;

/// The messages in view, from the first one to before the last number. Before they were drawn, the
/// last ones.
fn range(messages: &[ChannelMessage], sight: Option<&Sight>) -> (usize, usize) {
    let place = |id: &String| messages.iter().position(|message| message.id == *id);
    let end = sight.and_then(|(_, last)| place(last));
    let end = end.map_or(messages.len(), |at| at + 1);
    let first = sight.and_then(|(first, _)| place(first));
    let first = first.filter(|first| *first < end);
    (first.unwrap_or(end.saturating_sub(PART)), end)
}

fn before(messages: &[ChannelMessage], first: usize, end: usize) -> Before {
    if messages.len() - first <= PART {
        return None;
    }
    messages
        .get(end.min(first + PART))
        .map(|message| message.id.clone())
}

/// The part with this message in it, and as much of what is in view as fits. So a change there
/// brings everything along that is on screen.
pub(super) fn around(messages: &[ChannelMessage], sight: Option<&Sight>, id: &str) -> Before {
    let at = messages.iter().position(|message| message.id == id)?;
    let (first, end) = range(messages, sight);
    if at < first || at >= end.min(first + PART) {
        return before(messages, at, at + 1);
    }
    before(messages, first, end)
}

#[cfg(test)]
mod tests {
    use super::super::tests::{open, page};
    use super::*;

    fn messages(count: usize) -> Vec<ChannelMessage> {
        let one = page(&mut open()).messages.remove(0);
        let numbered = |i: usize| ChannelMessage {
            id: i.to_string(),
            ..one.clone()
        };
        (0..count).map(numbered).collect()
    }

    fn sight(first: usize, last: usize) -> Sight {
        (first.to_string(), last.to_string())
    }

    const LAST: Option<Before> = Some(None);

    fn part(before: usize) -> Option<Before> {
        Some(Some(before.to_string()))
    }

    #[test]
    fn another_number_makes_everything_old_and_the_same_one_nothing() {
        let all = messages(10);
        let mut readings = Readings::of(&all, true, Some(u32::MAX));
        assert_eq!(readings.every(), SELDOM);
        readings.heard(u32::MAX);
        assert_eq!(readings.old(&all, None, false), None);
        // They start over some time.
        readings.heard(0);
        assert_eq!(readings.old(&all, None, false), LAST);
        // Each roster tells it again until the page is here.
        readings.heard(0);
        assert_eq!(readings.old(&all, None, false), LAST);
        let mut next = Readings::of(&all, true, Some(0));
        next.follow(readings);
        assert_eq!(next.old(&all, None, false), None);
        // Nobody writes in an empty conversation until somebody does.
        let mut empty = Readings::of(&[], true, Some(1));
        assert_eq!(empty.old(&[], None, false), None);
        empty.heard(2);
        assert_eq!(empty.old(&[], None, false), LAST);
    }

    #[test]
    fn a_server_without_numbers_is_asked_every_five_seconds() {
        let all = messages(10);
        let mut readings = Readings::of(&all, true, None);
        assert_eq!(readings.every(), REFRESH);
        assert_eq!(readings.old(&all, None, false), None);
        assert_eq!(readings.old(&all, None, true), LAST);
        readings.expire();
        assert_eq!(readings.old(&all, None, false), LAST);
    }

    #[test]
    fn only_what_is_in_view_is_read_again_and_the_rest_when_it_gets_there() {
        let all = messages(100);
        let mut readings = Readings::of(&all, true, Some(1));
        readings.heard(2);
        // The reader is at the end.
        assert_eq!(readings.old(&all, Some(&sight(92, 99)), false), LAST);
        let mut end = Readings::of(&all[70..], true, Some(2));
        end.follow(readings);
        let readings = end;
        assert_eq!(readings.old(&all, Some(&sight(92, 99)), false), None);
        assert_eq!(readings.old(&all, Some(&sight(70, 80)), false), None);
        // The part above comes with as much of it as fits.
        assert_eq!(readings.old(&all, Some(&sight(60, 72)), false), part(73));
        let mut above = Readings::of(&all[43..73], false, Some(2));
        above.follow(readings);
        let readings = above;
        assert_eq!(readings.old(&all, Some(&sight(60, 72)), false), None);
        assert_eq!(readings.old(&all, Some(&sight(92, 99)), false), None);
        assert_eq!(readings.old(&all, Some(&sight(10, 20)), false), part(21));
        // More than one answer holds, so the rest of it follows.
        assert_eq!(readings.old(&all, Some(&sight(0, 50)), false), part(30));
        // A message that is gone is no place. Then the end counts.
        let gone = ("gone".to_owned(), "gone too".to_owned());
        assert_eq!(readings.old(&all, Some(&gone), false), None);
    }

    #[test]
    fn new_messages_at_the_end_are_read_wherever_the_reader_is() {
        let all = messages(100);
        let up = sight(0, 9);
        let mut readings = Readings::of(&all, true, Some(1));
        readings.more();
        assert_eq!(readings.old(&all, Some(&up), false), LAST);
        // A part from the middle does not bring them.
        let mut middle = Readings::of(&all[0..30], false, Some(1));
        middle.follow(readings);
        assert_eq!(middle.old(&all, Some(&up), false), LAST);
        let mut end = Readings::of(&all[70..], true, Some(1));
        end.follow(middle);
        assert_eq!(end.old(&all, Some(&up), false), None);
    }

    #[test]
    fn a_part_with_another_number_makes_the_others_old() {
        let all = messages(100);
        let whole = Readings::of(&all, true, Some(1));
        let mut part = Readings::of(&all[0..30], false, Some(2));
        part.follow(whole);
        assert_eq!(part.old(&all, Some(&sight(0, 9)), false), None);
        assert_eq!(part.old(&all, Some(&sight(92, 99)), false), LAST);
    }

    #[test]
    fn a_lost_connection_ends_the_rest_and_a_refusal_begins_one() {
        let now = Instant::now();
        let mut readings = Readings::of(&messages(1), true, Some(1));
        assert!(!readings.is_lost() && readings.rest().is_none());
        readings.refused(now);
        assert_eq!(readings.rest(), Some(now + REFRESH));
        readings.lost();
        assert!(readings.is_lost() && readings.rest().is_none());
        // The page of the next connection starts afresh, also with the same number by chance.
        let mut next = Readings::of(&messages(1), true, Some(1));
        assert!(!readings.is_fresh("0") && next.is_fresh("0"));
        readings.fresh.insert("earlier".into());
        next.follow(readings);
        assert!(!next.is_lost() && !next.is_fresh("earlier"));
    }

    #[test]
    fn the_answer_to_a_reaction_brings_what_is_in_view() {
        let all = messages(100);
        // The end of the page is near enough.
        assert_eq!(around(&all, Some(&sight(80, 99)), "85"), None);
        assert_eq!(around(&all, Some(&sight(10, 20)), "15"), Some("21".into()));
        // Not all of it fits, and the message has to be there.
        assert_eq!(around(&all, Some(&sight(10, 60)), "20"), Some("40".into()));
        assert_eq!(around(&all, Some(&sight(10, 60)), "50"), Some("51".into()));
        // Its panel is still open, and it scrolled away.
        assert_eq!(around(&all, Some(&sight(80, 99)), "5"), Some("6".into()));
        assert_eq!(around(&all, None, "gone"), None);
        assert_eq!(around(&messages(3), None, "0"), None);
    }
}
