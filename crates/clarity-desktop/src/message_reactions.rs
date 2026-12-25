//! The emoji under a message: whose they are, and what somebody pressed that the server does not
//! have yet.
use super::emoji::name_of;
use crate::names;
use clarity_protocol::{ChannelMessage, GroupError, Reaction};
use std::collections::HashMap;

/// How many different emoji the server takes under one message.
const MOST: usize = 20;
/// How many people a hint names.
const NAMED: usize = 8;
pub(super) const TOO_MANY: &str = "20 different reactions are the most";

/// What older servers know, in the order in which they stand there.
pub(super) const FIVE: [Reaction; 5] = [
    Reaction::Like,
    Reaction::Love,
    Reaction::Laugh,
    Reaction::Celebrate,
    Reaction::Surprised,
];

/// The word of an older server for this emoji.
pub(super) fn word(emoji: &str) -> Option<Reaction> {
    FIVE.into_iter().find(|word| word.emoji() == emoji)
}

/// The server of this message takes this emoji.
pub(super) fn known(message: &ChannelMessage, emoji: &str) -> bool {
    !few(message) || (word(emoji).is_some() && message.revision.is_some())
}

/// The server knows only five for this message, and one of them for each person.
pub(super) fn few(message: &ChannelMessage) -> bool {
    message.emoji_reactions.is_none()
}

/// One press on an emoji.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Wish {
    pub message: String,
    pub emoji: String,
    /// Adds it, or takes it back.
    pub active: bool,
}

impl Wish {
    /// What a press on an emoji means where these are on screen.
    pub fn toggle(message: &ChannelMessage, emoji: &str, shown: &[Shown]) -> Self {
        let mine = shown.iter().any(|one| one.mine && one.emoji == emoji);
        Self {
            message: message.id.clone(),
            emoji: emoji.to_owned(),
            active: !mine,
        }
    }
}

/// What the user pressed under one message, until the server has it.
///
/// ```text
/// nothing --a press-->                 Waiting
/// Waiting --a press-->                 Waiting, at the end. It takes the place of one for the same
///                                      emoji. Where everyone has a single reaction, of all others
/// Waiting --the first is confirmed-->  Waiting without it, and without one that says the same
/// Waiting --only its emoji is refused-->  Waiting without that emoji, and Failed after the others
/// Waiting --the first fails otherwise-->  Failed, with all of them
/// Failed  --try again-->               Waiting
/// Failed  --OK-->                      nothing
/// Failed  --a press-->                 Waiting, with only that one
/// Failed  --a later page has them-->   nothing. Only the answer got lost
/// ```
///
/// The first one is on its way while `State::Pending` names it, and then no press takes its place.
/// So quick presses end where the last one says. What waits while the server is away goes out over
/// the next connection. No terminal state: a message with nothing left is not in the list.
enum Presses {
    /// With what was refused before them.
    Waiting(Vec<Wish>, Option<Failure>),
    Failed(Failure),
}

/// The last press on each emoji that did not work, and why.
struct Failure {
    wishes: Vec<Wish>,
    error: GroupError,
}

/// Somebody presses the emoji under this message right now.
struct Still {
    message: String,
    emoji: Vec<String>,
    /// In the time of egui.
    until: f64,
}

/// How long the emoji under a message stay in their places after a press, in seconds.
const STILL: f64 = 1.0;

/// The presses of one conversation, the message first that was pressed first.
#[derive(Default)]
pub(super) struct Reactions {
    presses: Vec<(String, Presses)>,
    /// The emoji under each message in the order in which they are on screen. The server goes by
    /// the oldest reaction that still stands, so there an emoji can change its place.
    places: HashMap<String, Vec<String>>,
    still: Option<Still>,
}

impl Reactions {
    /// `running` is on its way to the server.
    pub fn press(&mut self, wish: Wish, single: bool, running: Option<&Wish>) {
        let at = match self.at(&wish.message) {
            Some(at) => at,
            None => {
                let nothing = (wish.message.clone(), Presses::Waiting(vec![], None));
                self.presses.push(nothing);
                self.presses.len() - 1
            }
        };
        let presses = &mut self.presses[at].1;
        if let Presses::Failed(..) = presses {
            *presses = Presses::Waiting(vec![], None);
        }
        if let Presses::Waiting(wishes, _) = presses {
            wishes.retain(|own| Some(own) == running || !(single || own.emoji == wish.emoji));
            wishes.push(wish);
        }
    }

    /// Nothing under this message moves for a moment, also not into the place of an emoji that nobody
    /// has any more. Some people press everything twice, and the second one is meant for the same
    /// emoji.
    pub fn hold(&mut self, message: &str, now: f64) {
        self.still = Some(Still {
            message: message.to_owned(),
            emoji: self.places.get(message).cloned().unwrap_or_default(),
            until: now + STILL,
        });
    }

    /// How many seconds are left of that.
    pub fn held(&self, now: f64) -> Option<f64> {
        self.still.as_ref().map(|still| still.until - now)
    }

    /// The server has it.
    pub fn confirmed(&mut self, wish: &Wish) {
        let Some(at) = self.at(&wish.message) else {
            return;
        };
        let Presses::Waiting(wishes, refused) = &mut self.presses[at].1 else {
            return;
        };
        wishes.retain(|own| own != wish);
        if wishes.is_empty() {
            match refused.take() {
                Some(failure) => self.presses[at].1 = Presses::Failed(failure),
                None => drop(self.presses.remove(at)),
            }
        }
    }

    /// The server does not have it, or nobody knows.
    pub fn refused(&mut self, wish: &Wish, error: GroupError) {
        let Some(at) = self.at(&wish.message) else {
            return;
        };
        let Presses::Waiting(wishes, refused) = &mut self.presses[at].1 else {
            return;
        };
        // Then it says nothing about the others.
        let only_this = matches!(error, GroupError::Invalid | GroupError::LimitReached);
        let back = |own: &Wish| !only_this || own.emoji == wish.emoji;
        let (back, left): (Vec<_>, Vec<_>) = std::mem::take(wishes).into_iter().partition(back);
        let mut wishes = refused.take().map_or(vec![], |failure| failure.wishes);
        for wish in back {
            wishes.retain(|own| own.emoji != wish.emoji);
            wishes.push(wish);
        }
        let failure = Failure { wishes, error };
        self.presses[at].1 = match left.is_empty() {
            true => Presses::Failed(failure),
            false => Presses::Waiting(left, Some(failure)),
        };
    }

    /// This message was read after a press failed. What is there as it was meant did not fail.
    fn compare(&mut self, message: &ChannelMessage, me: &str) {
        let Some(at) = self.at(&message.id) else {
            return;
        };
        let Presses::Failed(Failure { wishes, .. }) = &mut self.presses[at].1 else {
            return;
        };
        if few(message) {
            // The last one was meant to be the only one.
            wishes.drain(..wishes.len().saturating_sub(1));
        }
        let there = on_server(message, me);
        let mine = |emoji: &str| there.iter().any(|one| one.mine && one.emoji == emoji);
        wishes.retain(|wish| mine(&wish.emoji) != wish.active);
        if wishes.is_empty() {
            self.presses.remove(at);
        }
    }

    pub fn retry(&mut self, message: &str) {
        if let Some(at) = self.at(message)
            && let Presses::Failed(failure) = &mut self.presses[at].1
        {
            self.presses[at].1 = Presses::Waiting(std::mem::take(&mut failure.wishes), None);
        }
    }

    pub fn forget(&mut self, message: &str) {
        self.presses.retain(|(own, _)| own != message);
    }

    pub fn next(&self) -> Option<&Wish> {
        self.presses.iter().find_map(|(_, presses)| match presses {
            Presses::Waiting(wishes, _) => wishes.first(),
            Presses::Failed(_) => None,
        })
    }

    pub fn failed(&self, message: &str) -> Option<GroupError> {
        match &self.presses[self.at(message)?].1 {
            Presses::Waiting(..) => None,
            Presses::Failed(failure) => Some(failure.error),
        }
    }

    fn waiting(&self, message: &str) -> &[Wish] {
        match self.at(message).map(|at| &self.presses[at].1) {
            Some(Presses::Waiting(wishes, _)) => wishes,
            _ => &[],
        }
    }

    fn at(&self, message: &str) -> Option<usize> {
        self.presses.iter().position(|(own, _)| own == message)
    }

    /// Before the messages are drawn. Keeps the places of the emoji that are on screen now. New ones
    /// stand behind them. `fresh` says whether a message was read since something failed.
    pub fn settle<'a>(
        &mut self,
        messages: impl IntoIterator<Item = &'a ChannelMessage>,
        fresh: impl Fn(&str) -> bool,
        me: &str,
        now: f64,
    ) {
        self.still.take_if(|still| still.until <= now);
        for message in messages {
            if fresh(&message.id) {
                self.compare(message, me);
            }
            let shown = self.shown(message, me);
            let places: Vec<_> = shown.iter().map(|one| one.emoji.to_owned()).collect();
            if places.is_empty() {
                self.places.remove(&message.id);
            } else {
                self.places.insert(message.id.clone(), places);
            }
        }
    }

    /// Every emoji under a message as it will be once the server has what was pressed. One that
    /// nobody has any more stays until the server knows, and as long as [`Self::hold`] says.
    pub fn shown<'a>(&'a self, message: &'a ChannelMessage, me: &str) -> Vec<Shown<'a>> {
        let few = few(message);
        let mut shown = on_server(message, me);
        for wish in self.waiting(&message.id) {
            if wish.active && few {
                for other in &mut shown {
                    other.wish(false);
                }
            }
            match shown.iter_mut().find(|one| one.emoji == wish.emoji) {
                Some(one) => one.wish(wish.active),
                None if wish.active => shown.push(Shown {
                    emoji: &wish.emoji,
                    mine: true,
                    others: Others::Known(vec![]),
                    pending: true,
                }),
                None => {}
            }
        }
        let still = self
            .still
            .iter()
            .filter(|still| still.message == message.id);
        for emoji in still.flat_map(|still| &still.emoji) {
            match shown.iter_mut().find(|one| one.emoji == emoji) {
                Some(one) => one.pending |= one.count() == 0,
                None => shown.push(Shown {
                    emoji,
                    mine: false,
                    others: Others::Known(vec![]),
                    pending: true,
                }),
            }
        }
        shown.retain(|one| one.pending || one.count() > 0);
        if let Some(places) = self.places.get(&message.id).filter(|_| !few) {
            let place = |one: &Shown| places.iter().position(|own| own == one.emoji);
            shown.sort_by_key(|one| place(one).unwrap_or(places.len()));
        }
        shown
    }
}

/// Who else chose an emoji.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Others<'a> {
    /// First come, first.
    Known(Vec<&'a str>),
    /// Older servers tell only how many.
    Count(usize),
}

/// One emoji under a message.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Shown<'a> {
    pub emoji: &'a str,
    pub mine: bool,
    pub others: Others<'a>,
    /// The server does not have it like this yet, or it goes in a moment.
    pub pending: bool,
}

/// What the server said last.
fn on_server<'a>(message: &'a ChannelMessage, me: &str) -> Vec<Shown<'a>> {
    if let Some(reactions) = &message.emoji_reactions {
        let shown = reactions.iter().map(|reaction| {
            let others = reaction.by.iter().map(String::as_str);
            Shown {
                emoji: &reaction.emoji,
                mine: reaction.by.iter().any(|code| code == me),
                others: Others::Known(others.filter(|code| *code != me).collect()),
                pending: false,
            }
        });
        return shown.collect();
    }
    let counts = message.reactions.as_deref().unwrap_or_default();
    let shown = FIVE.into_iter().map(|word| {
        let count = counts.iter().find(|count| count.reaction == word);
        let (mine, count) = count.map_or((false, 0), |count| (count.mine, count.count));
        Shown {
            emoji: word.emoji(),
            mine,
            others: Others::Count((count as usize).saturating_sub(usize::from(mine))),
            pending: false,
        }
    });
    shown.collect()
}

impl<'a> Shown<'a> {
    fn wish(&mut self, mine: bool) {
        self.pending |= self.mine != mine;
        self.mine = mine;
    }

    pub fn count(&self) -> usize {
        let others = match &self.others {
            Others::Known(others) => others.len(),
            Others::Count(others) => *others,
        };
        others + usize::from(self.mine)
    }

    /// "You, Mara and Dan".
    pub fn who<'n>(&self, name: impl Fn(&'a str) -> &'n str) -> String {
        let you = self.mine.then_some("You");
        match &self.others {
            Others::Known(others) => {
                let mut all: Vec<_> = you
                    .into_iter()
                    .chain(others.iter().map(|c| name(c)))
                    .collect();
                let more = format!("{} more", all.len().saturating_sub(NAMED));
                if all.len() > NAMED {
                    all.truncate(NAMED);
                    all.push(&more);
                }
                names::list(&all)
            }
            Others::Count(0) => you.unwrap_or_default().to_owned(),
            Others::Count(others) => {
                let whom = match (self.mine, others) {
                    (true, 1) => "other",
                    (true, _) => "others",
                    (false, 1) => "person",
                    (false, _) => "people",
                };
                let others = format!("{others} {whom}");
                names::list(&you.into_iter().chain([others.as_str()]).collect::<Vec<_>>())
            }
        }
    }

    /// "Red heart, 3: you, Mara and Dan", for a screen reader. `who` comes from there.
    pub fn name(&self, who: &str) -> String {
        let name = format!("{}, {}", name_of(self.emoji), self.count());
        // An older server may know no more than the number.
        let known =
            self.mine || matches!(&self.others, Others::Known(others) if !others.is_empty());
        if !known {
            return name;
        }
        match who.strip_prefix("You").filter(|_| self.mine) {
            Some(others) => format!("{name}: you{others}"),
            None => format!("{name}: {who}"),
        }
    }
}

/// Nobody can add another emoji. Those that are there can still be joined.
pub(super) fn full(shown: &[Shown]) -> bool {
    shown.iter().filter(|one| one.count() > 0).count() >= MOST
}

/// Why presses went back.
pub(super) fn why(error: GroupError) -> &'static str {
    match error {
        GroupError::Invalid => "The server doesn't know this emoji.",
        GroupError::LimitReached => "20 different reactions are the most.",
        GroupError::Conflict => "This message changed in the meantime.",
        GroupError::NotFound => "This message was deleted.",
        // It may be back by the time somebody reads this.
        GroupError::Unavailable => "The server didn't answer.",
        error => super::view::cause(crate::groups::explanation(error)),
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::{by, page, wish};
    use super::*;
    use clarity_protocol::ReactionCount;

    fn message(reactions: &[(&str, &[&str])]) -> ChannelMessage {
        let mut message = page(&mut super::super::tests::open()).messages.remove(0);
        let reactions = reactions.iter().map(|(emoji, people)| by(emoji, people));
        message.emoji_reactions = Some(reactions.collect());
        message
    }

    fn five(reaction: Reaction, count: u32, mine: bool) -> ChannelMessage {
        let mut message = message(&[]);
        message.emoji_reactions = None;
        message.reactions = Some(vec![ReactionCount {
            reaction,
            count,
            mine,
        }]);
        message
    }

    /// "👍2*" where one is yours, and with a "?" at the end while it is on its way.
    fn line(reactions: &Reactions, message: &ChannelMessage) -> String {
        let one = |one: &Shown| {
            let mine = if one.mine { "*" } else { "" };
            let pending = if one.pending { "?" } else { "" };
            format!("{}{}{mine}{pending}", one.emoji, one.count())
        };
        let shown = reactions.shown(message, "me");
        shown.iter().map(one).collect::<Vec<_>>().join(" ")
    }

    #[test]
    fn a_press_waits_until_the_server_has_it() {
        let message = message(&[("👍", &["dan"])]);
        let mut reactions = Reactions::default();
        assert!(reactions.next().is_none());
        for (emoji, active) in [("🎂", true), ("👍", true)] {
            reactions.press(wish("old", emoji, active), false, None);
        }
        assert_eq!(line(&reactions, &message), "👍2*? 🎂1*?");
        let first = reactions.next().unwrap().clone();
        assert_eq!(first, wish("old", "🎂", true));
        reactions.confirmed(&first);
        let next = reactions.next().unwrap().clone();
        assert_eq!(next, wish("old", "👍", true));
        reactions.confirmed(&next);
        assert!(reactions.next().is_none() && reactions.presses.is_empty());
    }

    #[test]
    fn a_later_press_takes_the_place_of_one_that_has_not_left() {
        let add = wish("old", "👍", true);
        let back = wish("old", "👍", false);
        let mut reactions = Reactions::default();
        reactions.press(add.clone(), false, None);
        reactions.press(back.clone(), false, None);
        assert_eq!(reactions.waiting("old"), std::slice::from_ref(&back));
        // This one is at the server already, so the next one follows it.
        reactions.press(add.clone(), false, Some(&back));
        assert_eq!(reactions.waiting("old"), [back.clone(), add.clone()]);
        reactions.press(back.clone(), false, Some(&back));
        assert_eq!(reactions.waiting("old"), [back.clone(), back.clone()]);
        // One answer confirms both, because they say the same.
        reactions.confirmed(&back);
        assert!(reactions.presses.is_empty());
        // Where everyone has a single reaction, the last choice is the only one.
        for emoji in ["👍", "❤️", "😂"] {
            reactions.press(wish("old", emoji, true), true, Some(&add));
        }
        assert_eq!(reactions.waiting("old"), [add, wish("old", "😂", true)]);
    }

    #[test]
    fn what_is_refused_goes_back_until_the_user_decides() {
        let message = message(&[("👍", &["dan"])]);
        let mut reactions = Reactions::default();
        let press = |reactions: &mut Reactions| {
            reactions.press(wish("old", "👍", true), false, None);
            reactions.press(wish("old", "🎂", true), false, None);
        };
        press(&mut reactions);
        reactions.press(wish("other", "👍", true), false, None);
        reactions.refused(&wish("old", "👍", true), GroupError::RateLimited);
        assert_eq!(line(&reactions, &message), "👍1");
        assert_eq!(reactions.failed("old"), Some(GroupError::RateLimited));
        // Other messages go on.
        assert_eq!(reactions.next().unwrap().message, "other");
        reactions.forget("other");
        assert!(reactions.next().is_none());
        // Both of them again.
        reactions.retry("old");
        assert_eq!(line(&reactions, &message), "👍2*? 🎂1*?");
        assert_eq!(reactions.failed("old"), None);
        // Nobody knows what the server has when its connection ends.
        reactions.refused(&wish("old", "👍", true), GroupError::Unavailable);
        assert_eq!(reactions.failed("old"), Some(GroupError::Unavailable));
        // A new press is a new decision.
        reactions.press(wish("old", "😂", true), false, None);
        assert_eq!(line(&reactions, &message), "👍1 😂1*?");
        reactions.refused(&wish("old", "😂", true), GroupError::Invalid);
        reactions.forget("old");
        assert!(reactions.failed("old").is_none() && reactions.presses.is_empty());
        // Late news about something that is over changes nothing.
        reactions.refused(&wish("old", "👍", true), GroupError::Invalid);
        reactions.confirmed(&wish("old", "👍", true));
        reactions.retry("old");
        assert!(reactions.presses.is_empty());
    }

    #[test]
    fn a_refusal_of_one_emoji_is_told_after_the_others_went_out() {
        let message = message(&[("👍", &["dan"])]);
        let cake = wish("old", "🎂", true);
        let like = wish("old", "👍", true);
        let mut reactions = Reactions::default();
        reactions.press(cake.clone(), false, None);
        reactions.press(like.clone(), false, Some(&cake));
        // This one is about the same emoji.
        reactions.press(wish("old", "🎂", false), false, Some(&cake));
        reactions.refused(&cake, GroupError::LimitReached);
        assert_eq!(reactions.waiting("old"), std::slice::from_ref(&like));
        assert_eq!(line(&reactions, &message), "👍2*?");
        assert_eq!(reactions.failed("old"), None);
        reactions.confirmed(&like);
        assert_eq!(reactions.failed("old"), Some(GroupError::LimitReached));
        // It was taken back in the meantime, so nothing is missing.
        reactions.settle([&message], |_| true, "me", 0.0);
        assert!(reactions.presses.is_empty());
        // Any other trouble is about all of them.
        reactions.press(cake.clone(), false, None);
        reactions.press(like.clone(), false, Some(&cake));
        reactions.refused(&cake, GroupError::Invalid);
        reactions.refused(&like, GroupError::RateLimited);
        assert_eq!(reactions.failed("old"), Some(GroupError::RateLimited));
        reactions.retry("old");
        assert_eq!(reactions.waiting("old"), [cake, like]);
    }

    #[test]
    fn what_the_server_has_after_all_did_not_fail() {
        let without = message(&[]);
        let with = message(&[("🎂", &["me"])]);
        let cake = wish("old", "🎂", true);
        let mut reactions = Reactions::default();
        reactions.press(cake.clone(), false, None);
        reactions.press(wish("old", "👍", true), false, Some(&cake));
        reactions.refused(&cake, GroupError::Unavailable);
        reactions.settle([&without], |_| true, "me", 0.0);
        // Read before it failed, so that says nothing.
        reactions.settle([&with], |_| false, "me", 0.0);
        reactions.settle([&with], |_| true, "me", 0.0);
        reactions.retry("old");
        assert_eq!(reactions.waiting("old"), [wish("old", "👍", true)]);
        // The last press is the one that counts.
        let mut reactions = Reactions::default();
        reactions.press(cake.clone(), false, None);
        reactions.press(wish("old", "🎂", false), false, Some(&cake));
        reactions.refused(&cake, GroupError::Unavailable);
        reactions.settle([&with], |_| true, "me", 0.0);
        assert!(reactions.failed("old").is_some());
        reactions.settle([&without], |_| true, "me", 0.0);
        assert!(reactions.presses.is_empty());
        // Where everyone has a single one, the last one takes the place of the others.
        let like = wish("old", "👍", true);
        reactions.press(like.clone(), true, None);
        reactions.press(wish("old", "🎉", true), true, Some(&like));
        reactions.refused(&like, GroupError::Unavailable);
        reactions.settle([&five(Reaction::Like, 1, true)], |_| true, "me", 0.0);
        assert!(reactions.failed("old").is_some());
        reactions.settle([&five(Reaction::Celebrate, 1, true)], |_| true, "me", 0.0);
        assert!(reactions.presses.is_empty());
    }

    #[test]
    fn nothing_moves_for_a_moment_after_a_press() {
        let settle = |reactions: &mut Reactions, message: &ChannelMessage, now| {
            reactions.settle([message], |_| true, "me", now);
        };
        let mut reactions = Reactions::default();
        settle(
            &mut reactions,
            &message(&[("👍", &["me"]), ("❤️", &["dan"])]),
            0.0,
        );
        reactions.hold("old", 0.0);
        let next = message(&[("❤️", &["dan"]), ("🎂", &["mara"])]);
        for now in [0.1, 0.9] {
            settle(&mut reactions, &next, now);
            assert_eq!(line(&reactions, &next), "👍0? ❤️1 🎂1");
            assert_eq!(reactions.held(now), Some(STILL - now));
        }
        settle(&mut reactions, &next, STILL);
        assert_eq!(reactions.held(STILL), None);
        assert_eq!(line(&reactions, &next), "❤️1 🎂1");
        // Older servers have a fixed order, and it is the same there.
        settle(&mut reactions, &five(Reaction::Like, 1, true), 2.0);
        reactions.hold("old", 2.0);
        let next = five(Reaction::Celebrate, 1, false);
        assert_eq!(line(&reactions, &next), "👍0? 🎉1");
        settle(&mut reactions, &next, 3.0);
        assert_eq!(line(&reactions, &next), "🎉1");
    }

    #[test]
    fn an_emoji_keeps_its_place_while_it_is_on_screen() {
        let mut reactions = Reactions::default();
        let first = message(&[("👍", &["me", "dan"]), ("❤️", &["dan"])]);
        reactions.settle([&first], |_| true, "me", 0.0);
        // The one that made it the first is gone, so the server has it second.
        let next = message(&[("🎂", &["mara"]), ("❤️", &["dan"]), ("👍", &["dan"])]);
        assert_eq!(line(&reactions, &next), "👍1 ❤️1 🎂1");
        reactions.settle([&next], |_| true, "me", 0.0);
        assert_eq!(line(&reactions, &next), "👍1 ❤️1 🎂1");
        // One that went away comes back as a new one.
        reactions.settle([&message(&[("🎂", &["mara"])])], |_| true, "me", 0.0);
        assert_eq!(line(&reactions, &next), "🎂1 ❤️1 👍1");
        reactions.settle([&message(&[])], |_| true, "me", 0.0);
        assert!(reactions.places.is_empty());
    }

    #[test]
    fn your_last_one_stays_until_the_server_knows() {
        let message = message(&[("👍", &["me"])]);
        let mut reactions = Reactions::default();
        let shown = reactions.shown(&message, "me");
        let back = Wish::toggle(&message, "👍", &shown);
        assert!(!back.active);
        reactions.press(back, false, None);
        let shown = reactions.shown(&message, "me");
        assert_eq!(
            (shown.len(), shown[0].count(), shown[0].pending),
            (1, 0, true)
        );
        // The second press of a double click takes that back.
        assert!(Wish::toggle(&message, "👍", &shown).active);
    }

    #[test]
    fn older_servers_have_five_and_one_for_each_person() {
        let liked = five(Reaction::Like, 2, true);
        assert!(few(&liked) && known(&liked, "🎉") && !known(&liked, "🎂"));
        let mut reactions = Reactions::default();
        assert_eq!(line(&reactions, &liked), "👍2*");
        reactions.press(wish("old", "🎉", true), true, None);
        assert_eq!(line(&reactions, &liked), "👍1? 🎉1*?");
        // They have a fixed order.
        reactions.settle([&five(Reaction::Surprised, 1, false)], |_| true, "me", 0.0);
        reactions.forget("old");
        let mut both = five(Reaction::Surprised, 1, false);
        both.reactions.as_mut().unwrap().push(ReactionCount {
            reaction: Reaction::Like,
            count: 1,
            mine: false,
        });
        assert_eq!(line(&reactions, &both), "👍1 😮1");
        let mut old = liked.clone();
        old.revision = None;
        assert!(!known(&old, "👍"));
    }

    #[test]
    fn everyone_who_chose_an_emoji_is_named() {
        let shown = |mine, others| Shown {
            emoji: "❤️",
            mine,
            others,
            pending: false,
        };
        let named = |people: &[&'static str], mine| {
            let one = shown(mine, Others::Known(people.to_vec()));
            let who = one.who(|code| code);
            (who.clone(), one.name(&who))
        };
        let told = |who: &str, name: &str| (who.to_owned(), name.to_owned());
        assert_eq!(
            named(&["Mara", "Dan"], true),
            told("You, Mara and Dan", "Red heart, 3: you, Mara and Dan")
        );
        assert_eq!(named(&[], true), told("You", "Red heart, 1: you"));
        assert_eq!(
            named(&["Mara", "Dan"], false),
            told("Mara and Dan", "Red heart, 2: Mara and Dan")
        );
        let many = ["a", "b", "c", "d", "e", "f", "g", "h", "i", "j", "k"];
        assert_eq!(named(&many, true).0, "You, a, b, c, d, e, f, g and 4 more");
        assert_eq!(named(&many[..8], false).0, "a, b, c, d, e, f, g and h");
        for (mine, others, who, name) in [
            (true, 0, "You", "Red heart, 1: you"),
            (true, 1, "You and 1 other", "Red heart, 2: you and 1 other"),
            (
                true,
                2,
                "You and 2 others",
                "Red heart, 3: you and 2 others",
            ),
            (false, 1, "1 person", "Red heart, 1"),
            (false, 2, "2 people", "Red heart, 2"),
        ] {
            let one = shown(mine, Others::Count(others));
            assert_eq!(one.who(|code| code), who);
            assert_eq!(one.name(who), name);
        }
    }

    #[test]
    fn twenty_different_emoji_are_the_most() {
        let emoji: Vec<_> = clarity_protocol::emoji::categories()
            .iter()
            .flat_map(|category| category.emoji.iter().map(|emoji| emoji.text))
            .take(MOST)
            .collect();
        let all: Vec<(&str, &[&str])> = emoji.iter().map(|emoji| (*emoji, &["dan"][..])).collect();
        let reactions = Reactions::default();
        assert!(!full(&reactions.shown(&message(&all[1..]), "me")));
        assert!(full(&reactions.shown(&message(&all), "me")));
    }
}
