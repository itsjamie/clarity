//! "@Mara" and ":joy" in the message box. People pick a name and go on seeing a name. The server
//! gets the friend code behind it, which says who is meant.
use super::{
    emoji::{called, results},
    view::Here,
};
use crate::{groups::direct, names::Names};
use clarity_protocol::{GroupSnapshot, code};
use std::{cmp::Reverse, collections::HashMap, ops::Range};

/// The most people or emoji the list offers at once. Typing narrows it.
const OFFERED: usize = 8;

/// What may stand right before and after a mention. The server has the same rule, see
/// `clarity_protocol::code::mentions`.
fn apart(ch: char) -> bool {
    !ch.is_alphanumeric() && !matches!(ch, '@' | '-' | '_' | '/' | '#')
}

/// Whom the list offers: everybody else here, unless they are blocked.
pub(super) fn people<'a>(group: &'a GroupSnapshot, me: &str) -> Vec<&'a str> {
    if let Some(dm) = &group.direct {
        return if me != dm.peer && direct::channel(group).is_some() {
            vec![dm.peer.as_str()]
        } else {
            vec![]
        };
    }
    group
        .members
        .iter()
        .filter(|m| !m.blocked && m.code != me)
        .map(|m| m.code.as_str())
        .collect()
}

/// The names that stand for one person here, with their codes, the longest first. A name that two
/// people share is not in it, and neither is one that reads like a code. The text says the code of
/// those people instead, so nobody is ever mistaken for somebody else.
pub(super) struct Directory<'a>(Vec<(&'a str, &'a str)>);

impl<'a> Directory<'a> {
    pub fn of(names: Names<'a>, group: &'a GroupSnapshot, me: &'a str) -> Self {
        let members = group.members.iter().map(|member| member.code.as_str());
        let peer = group.direct.iter().map(|direct| direct.peer.as_str());
        let mut codes: Vec<_> = members.chain(peer).chain([me]).collect();
        codes.sort_unstable();
        codes.dedup();
        let mut known: Vec<_> = codes
            .into_iter()
            .filter_map(|code| Some((names.known(code)?, code)))
            .collect();
        let mut times = HashMap::<String, usize>::new();
        for (name, _) in &known {
            *times.entry(name.to_lowercase()).or_default() += 1;
        }
        known.retain(|(name, _)| {
            times[&name.to_lowercase()] == 1 && code::mentions(&format!("@{name}")).next().is_none()
        });
        known.sort_by_key(|(name, _)| Reverse(name.len()));
        Self(known)
    }

    /// A message the way it goes into a text field. The codes stay where a name would be read as
    /// another one, such as "Mara" before the word "Lind" when there is a Mara Lind too.
    pub fn shown(&self, text: &str) -> String {
        let mut shown = text.to_owned();
        // The last one first, or the places of the others would move.
        for (place, code) in code::mentions(text).collect::<Vec<_>>().into_iter().rev() {
            if let Some((name, _)) = self.0.iter().find(|(_, own)| *own == code) {
                shown.replace_range(place, &format!("@{name}"));
            }
        }
        if self.coded(&shown) == text {
            shown
        } else {
            text.to_owned()
        }
    }

    /// What a text field means: the same with codes for the names.
    pub fn coded(&self, text: &str) -> String {
        let mut coded = text.to_owned();
        for (place, code) in self.marks(text).into_iter().rev() {
            coded.replace_range(place.start + 1..place.end, code);
        }
        coded
    }

    /// Where a text field names somebody, from the "@" on, and whom.
    pub fn marks(&self, text: &str) -> Vec<(Range<usize>, &'a str)> {
        let mut marks = vec![];
        let mut from = 0;
        while let Some(at) = text[from..].find('@').map(|at| from + at) {
            from = at + 1;
            // Right after a name something else has to come before the next one.
            let free = text[..at].chars().next_back().is_none_or(apart);
            if let Some((end, code)) = free.then(|| self.at_start(&text[from..])).flatten() {
                marks.push((at..from + end, code));
                from += end;
            }
        }
        marks
    }

    /// The name that `text` starts with: where it ends, and whose it is.
    fn at_start(&self, text: &str) -> Option<(usize, &'a str)> {
        self.0.iter().find_map(|(name, code)| {
            let end = covered(text, name)?;
            let next = text[end..].chars().next();
            next.is_none_or(apart).then_some((end, *code))
        })
    }

    /// How the text names somebody.
    fn word<'t>(&self, code: &'t str) -> &'t str
    where
        'a: 't,
    {
        let known = self.0.iter().find(|(_, own)| *own == code);
        known.map_or(code, |(name, _)| name)
    }
}

/// How far `text` starts with this name. Upper and lower case are alike.
fn covered(text: &str, name: &str) -> Option<usize> {
    let mut found = text.char_indices();
    for wanted in name.chars() {
        let (_, ch) = found.next()?;
        if !ch.to_lowercase().eq(wanted.to_lowercase()) {
            return None;
        }
    }
    Some(found.next().map_or(text.len(), |(at, _)| at))
}

/// What a sign in front of a word offers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Sign {
    /// "@": their codes.
    People,
    /// ":".
    Emoji,
}

/// The "@" or ":" that is being typed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Typed<'a> {
    pub sign: Sign,
    /// From the sign to the cursor, in bytes.
    pub place: (usize, usize),
    query: &'a str,
}

/// Where a character is, in bytes.
fn byte(text: &str, cursor: usize) -> usize {
    let at = text.char_indices().nth(cursor);
    at.map_or(text.len(), |(at, _)| at)
}

/// Where the word begins that ends here.
fn word_start(text: &str) -> usize {
    let space = text.char_indices().rfind(|(_, ch)| ch.is_whitespace());
    space.map_or(0, |(at, ch)| at + ch.len_utf8())
}

impl<'a> Typed<'a> {
    /// The word or name right before the cursor, which counts characters. None when nothing is
    /// offered for it.
    pub fn before(text: &'a str, cursor: usize) -> Option<Self> {
        let end = byte(text, cursor);
        Self::emoji(text, end).or_else(|| Self::person(text, end))
    }

    /// Two letters have to follow the ":", so a time, an address and a smile in letters are none.
    fn emoji(text: &'a str, end: usize) -> Option<Self> {
        let start = word_start(&text[..end]);
        let query = text[start..end].strip_prefix(':')?;
        let begins = query.chars().take(2).filter(|ch| ch.is_alphabetic());
        let goes_on = |ch: char| ch.is_alphanumeric() || matches!(ch, '_' | '+' | '-');
        (begins.count() == 2 && query.chars().all(goes_on)).then_some(Self {
            sign: Sign::Emoji,
            place: (start, end),
            query,
        })
    }

    /// The last "@". A name can have spaces.
    fn person(text: &'a str, end: usize) -> Option<Self> {
        let at = text[..end].rfind('@')?;
        let query = &text[at + 1..end];
        let free = text[..at].chars().next_back().is_none_or(apart);
        (free && !query.contains('\n')).then_some(Self {
            sign: Sign::People,
            place: (at, end),
            query,
        })
    }

    /// What there is to pick from: friend codes, or emoji.
    pub fn fits(&self, here: &Here<'a>) -> Vec<&'a str> {
        match self.sign {
            Sign::People => self.people(here),
            Sign::Emoji => {
                let results = results(self.query).into_iter();
                results.take(OFFERED).map(|emoji| emoji.text).collect()
            }
        }
    }

    /// Who fits, by name. Those whose name starts this way come before those with such a word in it.
    fn people(&self, here: &Here<'a>) -> Vec<&'a str> {
        let query = self.query.to_lowercase();
        let mut fits: Vec<_> = people(here.group, here.me)
            .into_iter()
            .filter_map(|code| {
                let name = here.names.of(code).to_lowercase();
                let inside = || name.split_whitespace().any(|word| word.starts_with(&query));
                let later = !name.starts_with(&query);
                (!later || inside()).then_some((later, name, code))
            })
            .collect();
        fits.sort_unstable();
        fits.into_iter()
            .take(OFFERED)
            .map(|(.., code)| code)
            .collect()
    }
}

/// The emoji that ":joy:" becomes, once somebody types the second colon. Text that comes in one
/// piece, such as from the clipboard, stays as it is. Returns its place, from the first colon to the
/// cursor.
pub(super) fn between_colons(
    before: &str,
    after: &str,
    cursor: usize,
) -> Option<(Range<usize>, &'static str)> {
    let end = byte(after, cursor);
    let typed = after[..end].strip_suffix(':')?;
    if before.strip_prefix(typed) != Some(&after[end..]) {
        return None;
    }
    let start = word_start(typed);
    let word = typed[start..].strip_prefix(':')?;
    if word.contains(':') {
        return None;
    }
    Some((start..end, called(word).first()?.text))
}

/// The list of people or emoji above the message box.
///
/// ```text
/// Closed   --an "@" or ":" that something fits is before the cursor--> Open, the first one chosen
/// Open     --more or less is typed after it-->                 Open, with the first one chosen
/// Open     --Up | Down | the pointer moves over a row-->       Open, with another one chosen
/// Open     --Enter | Tab | a click on a row-->                 Settled, and the choice is in the text
/// Open     --Esc-->                                            Settled
/// Open     --nothing fits | the cursor leaves-->               Closed
/// Settled  --that sign is not the one before the cursor-->     Closed
/// ```
///
/// While it is Open it owns those keys, so Enter sends only when it is not. Settled remembers the
/// sign by its place, or the list would come back at once. The cursor stays in the field when
/// another window comes to the front, and so does the list.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum Picking {
    #[default]
    Closed,
    Open {
        /// From the sign to the cursor.
        place: (usize, usize),
        chosen: usize,
    },
    Settled {
        at: usize,
    },
}

impl Picking {
    /// The text and the cursor are known again. `place` is the sign before the cursor, if any, and
    /// `count` says how much fits it.
    pub fn follow(&mut self, place: Option<(usize, usize)>, count: usize) {
        *self = match (*self, place) {
            (Self::Settled { at }, Some((now, _))) if at == now => return,
            (Self::Open { place, chosen }, Some(now)) if place == now && chosen < count => return,
            (_, Some(place)) if count > 0 => Self::Open { place, chosen: 0 },
            _ => Self::Closed,
        };
    }

    /// The next one of `count`, or the one before. The ends meet.
    pub fn step(&mut self, down: bool, count: usize) {
        if let Self::Open { chosen, .. } = self {
            *chosen = (*chosen + if down { 1 } else { count - 1 }) % count;
        }
    }

    pub fn choose(&mut self, row: usize) {
        if let Self::Open { chosen, .. } = self {
            *chosen = row;
        }
    }

    /// Somebody was picked, or nobody is wanted.
    pub fn settle(&mut self) {
        if let Self::Open { place: (at, _), .. } = *self {
            *self = Self::Settled { at };
        }
    }

    pub fn is_open(&self) -> bool {
        matches!(self, Self::Open { .. })
    }
}

/// Puts the choice in place of what was typed. Returns the text and where the cursor goes, in
/// characters.
pub(super) fn put(
    text: &str,
    typed: &Typed,
    directory: &Directory,
    choice: &str,
) -> (String, usize) {
    let after = &text[typed.place.1..];
    // A space, so that the next word is not taken for a part of the name.
    let gap = if after.starts_with(char::is_whitespace) {
        ""
    } else {
        " "
    };
    let choice = match typed.sign {
        Sign::People => format!("@{}", directory.word(choice)),
        Sign::Emoji => choice.to_owned(),
    };
    let start = format!("{}{choice}{gap}", &text[..typed.place.0]);
    let cursor = start.chars().count() + usize::from(gap.is_empty());
    (start + after, cursor)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::groups::channel_notifications;
    use clarity_protocol::{DirectConversation, DirectState, GroupMember};

    const MARA: &str = "clr-MARA-MARA";
    const LIND: &str = "clr-LIND-LIND";
    const DAN: &str = "clr-DANI-DANI";
    const TWIN: &str = "clr-TWIN-TWIN";

    /// "me" and these people.
    fn group(people: &[(&str, &str)]) -> GroupSnapshot {
        let mut group = channel_notifications::tests::group();
        let someone = group.members[0].clone();
        group.members.truncate(1);
        let members = people.iter().map(|(code, name)| GroupMember {
            code: (*code).into(),
            name: Some((*name).into()),
            ..someone.clone()
        });
        group.members.extend(members);
        group
    }

    fn crew() -> GroupSnapshot {
        group(&[
            (MARA, "Mara"),
            (LIND, "Mara Lind"),
            (DAN, "Dan"),
            (TWIN, "dan"),
        ])
    }

    fn with<R>(group: &GroupSnapshot, check: impl FnOnce(Here, Directory) -> R) -> R {
        super::super::tests::with_here(group, |here| {
            check(here, Directory::of(here.names, group, "me"))
        })
    }

    #[test]
    fn a_field_shows_names_and_the_server_gets_the_codes() {
        with(&crew(), |_, directory| {
            for (shown, coded) in [
                ("hi @Mara, look", format!("hi @{MARA}, look")),
                ("@Mara Lind and @Mara", format!("@{LIND} and @{MARA}")),
                ("(@Mara)\n@Mara Lind!", format!("(@{MARA})\n@{LIND}!")),
                (
                    "nobody@Mara @Marabel @Nobody",
                    "nobody@Mara @Marabel @Nobody".into(),
                ),
                ("@", "@".into()),
            ] {
                assert_eq!(directory.coded(shown), coded);
                assert_eq!(directory.shown(&coded), shown);
            }
            assert_eq!(directory.coded("@mara lind"), format!("@{LIND}"));
        });
    }

    #[test]
    fn nobody_is_mistaken_for_someone_with_the_same_name() {
        with(&crew(), |_, directory| {
            // Two people are called Dan, so the text says which one.
            assert_eq!(directory.coded("@Dan"), "@Dan");
            assert_eq!(directory.shown(&format!("@{DAN}")), format!("@{DAN}"));
            let typed = Typed::before("@", 1).unwrap();
            assert_eq!(put("@", &typed, &directory, TWIN).0, format!("@{TWIN} "));
            // This is Mara and a word, not Mara Lind.
            let text = format!("@{MARA} Lind");
            assert_eq!(directory.shown(&text), text);
        });
        // A name can look like the code of somebody else.
        with(&group(&[(MARA, DAN)]), |_, directory| {
            assert_eq!(directory.coded(&format!("@{DAN}")), format!("@{DAN}"));
            assert_eq!(directory.shown(&format!("@{MARA}")), format!("@{MARA}"));
        });
    }

    #[test]
    fn the_list_offers_who_fits_what_was_typed() {
        let fits = |text: &str, group: &GroupSnapshot| {
            with(group, |here, _| {
                let typed = Typed::before(text, text.chars().count());
                typed.map(|typed| typed.fits(&here).join(" "))
            })
        };
        let crew = crew();
        assert_eq!(fits("@m", &crew), Some(format!("{MARA} {LIND}")));
        assert_eq!(fits("so @Mara l", &crew), Some(LIND.into()));
        // Any word of the name counts, after those that start with it.
        assert_eq!(fits("@lin", &crew), Some(LIND.into()));
        assert_eq!(fits("@x", &crew), Some(String::new()));
        assert_eq!(fits("mail@m", &crew), None);
        assert_eq!(fits("@m\n", &crew), None);
        assert_eq!(fits("nobody", &crew), None);
        let many: Vec<_> = (0..30)
            .map(|i| (format!("clr-{i}"), format!("P{i}")))
            .collect();
        let many: Vec<_> = many.iter().map(|(c, n)| (c.as_str(), n.as_str())).collect();
        let offered = fits("@", &group(&many)).unwrap();
        assert_eq!(offered.split(' ').count(), OFFERED);
    }

    #[test]
    fn the_list_leaves_out_yourself_blocked_people_and_requests() {
        let mut group = channel_notifications::tests::group();
        assert_eq!(people(&group, "me"), ["friend"]);
        group.members.clear();
        group.direct = Some(DirectConversation {
            peer: "dm".into(),
            name: None,
            state: DirectState::Incoming,
            ended_at: None,
        });
        assert!(people(&group, "me").is_empty());
        group.direct.as_mut().unwrap().state = DirectState::Active;
        assert_eq!(people(&group, "me"), ["dm"]);
        assert!(people(&group, "dm").is_empty());
        group.direct.as_mut().unwrap().state = DirectState::Archived;
        assert!(people(&group, "me").is_empty());
    }

    #[test]
    fn a_picked_name_replaces_what_was_typed_and_a_space_follows() {
        with(&crew(), |_, directory| {
            let text = "ßo @ma and";
            let typed = Typed::before(text, 6).unwrap();
            let named = put(text, &typed, &directory, MARA);
            assert_eq!(named, ("ßo @Mara and".into(), 9));
            let typed = Typed::before("@li", 3).unwrap();
            let named = put("@li", &typed, &directory, LIND);
            assert_eq!(named, ("@Mara Lind ".into(), 11));
            let text = "yes :thumbs up";
            let typed = Typed::before(text, 11).unwrap();
            let written = put(text, &typed, &directory, "👍");
            assert_eq!(written, ("yes 👍 up".into(), 6));
        });
    }

    #[test]
    fn a_colon_and_two_letters_offer_emoji() {
        fn query(text: &str) -> Option<Typed<'_>> {
            let typed = Typed::before(text, text.chars().count());
            typed.filter(|typed| typed.sign == Sign::Emoji)
        }
        for (text, wanted) in [
            (":he", "he"),
            ("so :red_heart", "red_heart"),
            ("line\n:he", "he"),
            ("@Mara :he", "he"),
            (":em-ail", "em-ail"),
            (":éa1", "éa1"),
        ] {
            assert_eq!(query(text).unwrap().query, wanted, "{text}");
        }
        for text in [
            ":",
            ":h",
            ":1st",
            "10:30",
            "10:pm",
            "http://he",
            "::he",
            ":he:",
            ":he ",
            ":D",
            ":-)",
            "(:he",
            ":he.",
        ] {
            assert_eq!(query(text), None, "{text}");
        }
        with(&crew(), |here, _| {
            let fits = |text: &'static str| query(text).unwrap().fits(&here);
            assert_eq!(fits(":red_heart"), ["❤️"]);
            assert_eq!(fits(":heart").len(), OFFERED);
            assert!(fits(":qqq").is_empty());
        });
    }

    #[test]
    fn a_second_colon_puts_the_emoji_in_at_once() {
        /// Types a colon there.
        fn typed(before: &str, at: usize) -> Option<(Range<usize>, &'static str)> {
            let at = byte(before, at);
            let after = format!("{}:{}", &before[..at], &before[at..]);
            between_colons(before, &after, before[..at].chars().count() + 1)
        }
        assert_eq!(typed(":joy", 4), Some((0..5, "😂")));
        assert_eq!(typed("ßo :red_heart yes", 13), Some((4..15, "❤️")));
        assert_eq!(typed("é\n:joy", 6), Some((3..8, "😂")));
        for before in [":", ":qqq", "x:joy", "::joy", "joy", ":red heart"] {
            assert_eq!(typed(before, before.chars().count()), None, "{before}");
        }
        // It was pasted, or something else changed.
        assert_eq!(between_colons("", ":joy:", 5), None);
        assert_eq!(between_colons(":jo", ":joy:", 5), None);
        assert_eq!(between_colons(":joy:", ":joy:", 5), None);
    }

    #[test]
    fn the_list_follows_the_text_and_stays_away_once_settled() {
        let mut picking = Picking::Closed;
        picking.follow(Some((3, 4)), 0);
        assert_eq!(picking, Picking::Closed);
        picking.follow(Some((3, 4)), 3);
        picking.step(false, 3);
        let last = Picking::Open {
            place: (3, 4),
            chosen: 2,
        };
        assert_eq!(picking, last);
        // Nothing was typed since.
        picking.follow(Some((3, 4)), 3);
        assert_eq!(picking, last);
        picking.step(true, 3);
        picking.choose(1);
        picking.follow(Some((3, 5)), 3);
        let first = Picking::Open {
            place: (3, 5),
            chosen: 0,
        };
        assert_eq!(picking, first);
        picking.settle();
        picking.follow(Some((3, 6)), 3);
        assert_eq!(picking, Picking::Settled { at: 3 });
        picking.follow(Some((9, 10)), 3);
        assert!(picking.is_open());
        picking.follow(None, 0);
        assert_eq!(picking, Picking::Closed);
        // Only an open list has something to settle or to move in.
        picking.settle();
        picking.step(true, 3);
        assert_eq!(picking, Picking::Closed);
    }

    #[test]
    fn a_choice_that_no_longer_exists_goes_back_to_the_first() {
        let place = (0, 1);
        let mut picking = Picking::Open { place, chosen: 4 };
        picking.follow(Some(place), 2);
        assert_eq!(picking, Picking::Open { place, chosen: 0 });
    }
}
