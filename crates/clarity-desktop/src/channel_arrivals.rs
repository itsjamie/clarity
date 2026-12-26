//! What others write in a conversation while somebody listens to it. Whoever looks at it sees the
//! messages come.
use super::{Filter, Page};
use clarity_protocol::ChannelMessage;
use std::collections::HashSet;

/// The messages that a conversation showed last.
///
/// ```text
/// Nothing  --a page that ends with the newest message-->  Shown, and nothing is new
/// Shown    --the next one-->                              Shown. New is what others wrote below
///                                                         the last message that was there before
/// ```
///
/// Results of a search and pages from further up leave it as it is, and so does another
/// conversation on screen. What came in the meantime is new afterwards. No terminal state.
#[derive(Debug, Default, PartialEq, Eq)]
pub(super) enum Arrivals {
    #[default]
    Nothing,
    Shown(HashSet<String>),
}

impl Arrivals {
    /// More of them are only counted.
    const READ: usize = 3;

    /// A page is on screen for the first time. Returns what to say about it. `read` says one
    /// message.
    pub(super) fn follow(
        &mut self,
        page: &Page,
        me: &str,
        read: impl Fn(&ChannelMessage) -> String,
    ) -> Option<String> {
        if !matches!(page.filter, Filter::All) || page.before.is_some() {
            return None;
        }
        let shown = page.messages.iter().map(|message| message.id.clone());
        let Self::Shown(known) = std::mem::replace(self, Self::Shown(shown.collect())) else {
            return None;
        };
        // It need not be the one that was the last. That can be deleted by now.
        let mut messages = page.messages.iter();
        let last = messages.rposition(|message| known.contains(&message.id));
        let below = &page.messages[last.map_or(0, |last| last + 1)..];
        let new = || below.iter().filter(|message| message.author != me);
        let more = last.is_none() && page.has_older;
        match new().count() {
            0 => None,
            count if more => Some(format!("More than {count} new messages")),
            count if count > Self::READ => Some(format!("{count} new messages")),
            _ => Some(new().map(read).collect::<Vec<_>>().join("\n")),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{super::tests, *};

    /// "dan: 1" is message 1, and Dan wrote it.
    fn page(messages: &[&str]) -> Page {
        let one = tests::page(&mut tests::open()).messages[0].clone();
        let message = |said: &&str| {
            let (author, id) = said.split_once(": ").expect("somebody says something");
            ChannelMessage {
                id: id.into(),
                author: author.into(),
                body: id.into(),
                ..one.clone()
            }
        };
        Page {
            messages: messages.iter().map(message).collect(),
            ..Page::default()
        }
    }

    fn follow(arrivals: &mut Arrivals, page: &Page) -> Option<String> {
        let read = |message: &ChannelMessage| format!("{}: {}", message.author, message.body);
        arrivals.follow(page, "me", read)
    }

    #[test]
    fn what_others_write_below_the_known_messages_is_said_once() {
        let mut arrivals = Arrivals::default();
        let mut say = |messages: &[&str]| follow(&mut arrivals, &page(messages));
        assert_eq!(say(&["dan: 1", "me: 2"]), None, "it was there before");
        let read = say(&["dan: 1", "me: 2", "dan: 3", "me: 4", "mara: 5"]);
        assert_eq!(read.as_deref(), Some("dan: 3\nmara: 5"));
        assert_eq!(
            say(&["dan: 1", "me: 2", "dan: 3", "me: 4", "mara: 5"]),
            None
        );
        // Messages from further up are loaded, and one's own arrive.
        assert_eq!(say(&["dan: 0", "dan: 1", "mara: 5", "me: 6"]), None);
        let four = ["dan: 1", "me: 6", "dan: 7", "dan: 8", "mara: 9", "dan: 10"];
        assert_eq!(say(&four).as_deref(), Some("4 new messages"));
    }

    #[test]
    fn a_message_is_new_although_the_last_known_one_is_deleted() {
        let mut arrivals = Arrivals::default();
        let mut say = |messages: &[&str]| follow(&mut arrivals, &page(messages));
        assert_eq!(say(&["dan: 1", "dan: helo"]), None);
        assert_eq!(
            say(&["dan: 1", "dan: hello"]).as_deref(),
            Some("dan: hello")
        );
        assert_eq!(say(&["dan: 1"]), None);
    }

    #[test]
    fn everything_is_new_where_none_of_the_known_messages_is_left() {
        let mut arrivals = Arrivals::default();
        assert_eq!(follow(&mut arrivals, &page(&[])), None);
        let first = page(&["dan: 1"]);
        assert_eq!(follow(&mut arrivals, &first).as_deref(), Some("dan: 1"));
        // So many came that the page begins after the last one.
        let mut later = page(&["dan: 7", "me: 8", "dan: 9"]);
        later.has_older = true;
        let words = "More than 2 new messages";
        assert_eq!(follow(&mut arrivals, &later).as_deref(), Some(words));
    }

    #[test]
    fn results_and_pages_from_further_up_say_nothing_and_what_came_meanwhile_is_new() {
        let mut arrivals = Arrivals::default();
        assert_eq!(follow(&mut arrivals, &page(&["dan: 1", "dan: 2"])), None);
        let mut results = page(&["dan: 1", "dan: 3"]);
        results.filter = Filter::Matching("d".into());
        assert_eq!(follow(&mut arrivals, &results), None);
        let mut earlier = page(&["dan: 0", "dan: 1"]);
        earlier.before = Some("2".into());
        assert_eq!(follow(&mut arrivals, &earlier), None);
        let back = page(&["dan: 1", "dan: 2", "dan: 3"]);
        assert_eq!(follow(&mut arrivals, &back).as_deref(), Some("dan: 3"));
    }
}
