//! The emoji people can pick and react with. The server and both apps share
//! this one list and its order. The header of the data file explains its
//! columns.

use serde::Serialize;
use std::{collections::HashMap, iter::once, sync::LazyLock};
use ts_rs::TS;

/// The terms the list came with. They belong next to every copy of it.
pub const LICENSE: &str = include_str!("../data/gemoji-LICENSE.txt");

#[derive(Debug, PartialEq, Eq, Serialize, TS)]
pub struct Emoji {
    /// What to send, store and draw, always in exactly this form.
    pub text: &'static str,
    pub name: &'static str,
    /// Other words and phrases for it, separated by `|`. Often empty.
    pub keywords: &'static str,
    /// The Unicode version from 14 on. Older systems cannot draw those.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub since: Option<u8>,
}

#[derive(Debug, Serialize, TS)]
pub struct Category {
    pub name: &'static str,
    pub emoji: Vec<Emoji>,
}

static LIST: LazyLock<Vec<Category>> =
    LazyLock::new(|| parse(include_str!("../data/emoji.tsv")).expect("the emoji list"));
static BY_TEXT: LazyLock<HashMap<&str, &Emoji>> =
    LazyLock::new(|| all().map(|emoji| (emoji.text, emoji)).collect());

/// The whole list in the order to show it.
pub fn categories() -> &'static [Category] {
    &LIST
}

fn all() -> impl Iterator<Item = &'static Emoji> {
    categories().iter().flat_map(|category| &category.emoji)
}

/// Only the exact text of the list counts. The same emoji in another skin
/// tone or without its variation selector is not found.
pub fn find(text: &str) -> Option<&'static Emoji> {
    BY_TEXT.get(text).copied()
}

/// Every word of the query has to begin a word of the name or the keywords.
/// Emoji with exactly this name or keyword come first, then names that start
/// with the query, then the rest, each in the order of the list. Upper and
/// lower case are the same. A query without a letter or digit finds nothing.
pub fn search(query: &str) -> Vec<&'static Emoji> {
    let query = query.trim().to_lowercase();
    let wanted: Vec<&str> = words(&query).collect();
    if wanted.is_empty() {
        return Vec::new();
    }
    let mut found: Vec<_> = all()
        .filter_map(|emoji| Some((rank(emoji, &query, &wanted)?, emoji)))
        .collect();
    found.sort_by_key(|(rank, _)| *rank);
    found.into_iter().map(|(_, emoji)| emoji).collect()
}

fn rank(emoji: &'static Emoji, query: &str, wanted: &[&str]) -> Option<u8> {
    let phrases = || once(emoji.name).chain(emoji.keywords.split('|'));
    let all_found = wanted
        .iter()
        .all(|start| phrases().flat_map(words).any(|word| begins(word, start)));
    all_found.then(|| {
        if phrases().any(|phrase| lower(phrase).eq(query.chars())) {
            0
        } else if begins(emoji.name, query) {
            1
        } else {
            2
        }
    })
}

fn words(text: &str) -> impl Iterator<Item = &str> {
    text.split(|c: char| !c.is_alphanumeric())
        .filter(|word| !word.is_empty())
}

fn begins(text: &str, start: &str) -> bool {
    let mut letters = lower(text);
    start.chars().all(|c| letters.next() == Some(c))
}

fn lower(text: &str) -> impl Iterator<Item = char> {
    text.chars().flat_map(char::to_lowercase)
}

/// A line is a note (`# `), the name of a category (`[..]`) or an emoji.
fn parse(data: &'static str) -> Result<Vec<Category>, &'static str> {
    let mut list = Vec::<Category>::new();
    for line in data.lines().filter(|line| !line.starts_with("# ")) {
        if let Some(name) = line.strip_prefix('[') {
            list.push(Category {
                name: name.strip_suffix(']').ok_or(line)?,
                emoji: Vec::new(),
            });
        } else {
            let emoji = entry(line).ok_or(line)?;
            list.last_mut().ok_or(line)?.emoji.push(emoji);
        }
    }
    Ok(list)
}

fn entry(line: &'static str) -> Option<Emoji> {
    let mut columns = line.split('\t');
    let emoji = Emoji {
        text: columns.next().filter(|text| !text.is_empty())?,
        name: columns.next().filter(|name| !name.is_empty())?,
        keywords: columns.next().unwrap_or_default(),
        since: match columns.next() {
            Some(version) => Some(version.parse().ok()?),
            None => None,
        },
    };
    columns.next().is_none().then_some(emoji)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    #[test]
    fn every_line_of_the_list_is_read() {
        let lines = include_str!("../data/emoji.tsv").lines();
        let entries = lines.filter(|line| line.contains('\t')).count();
        assert_eq!(all().count(), entries);
        assert_eq!(categories().len(), 9);
        assert!(categories().iter().all(|c| !c.emoji.is_empty()));
        // This line starts like a note.
        assert_eq!(find("#\u{fe0f}\u{20e3}").unwrap().keywords, "hash|number");
    }

    #[test]
    fn no_emoji_is_listed_twice_or_without_a_name() {
        let mut seen = HashSet::new();
        for emoji in all() {
            assert!(seen.insert(emoji.text), "{emoji:?}");
            assert!(!emoji.name.trim().is_empty(), "{emoji:?}");
        }
    }

    #[test]
    fn a_line_that_is_not_an_entry_is_refused() {
        for (data, bad) in [
            ("[Faces]\n\n", ""),
            ("[Faces\n", "[Faces"),
            ("[Faces]\nx", "x"),
            ("[Faces]\nx\t", "x\t"),
            ("[Faces]\n\tname", "\tname"),
            ("[Faces]\nx\tname\t\tnew", "x\tname\t\tnew"),
            ("[Faces]\nx\tname\t\t14\tmore", "x\tname\t\t14\tmore"),
            ("x\tname", "x\tname"),
        ] {
            assert_eq!(parse(data).unwrap_err(), bad);
        }
    }

    // Git gives the file these line ends on Windows.
    #[test]
    fn line_ends_are_not_part_of_the_last_column() {
        let list = parse("# note\r\n[Faces]\r\nx\tname\r\ny\tother\tword\t15\r\n").unwrap();
        assert_eq!(list[0].name, "Faces");
        assert_eq!(list[0].emoji[0].name, "name");
        assert_eq!(list[0].emoji[0].since, None);
        assert_eq!(list[0].emoji[1].since, Some(15));
    }

    #[test]
    fn only_the_exact_text_of_the_list_is_found() {
        for text in [
            "\u{1f44d}",
            "\u{2764}\u{fe0f}",
            "\u{1f468}\u{200d}\u{1f4bb}",
        ] {
            assert_eq!(find(text).unwrap().text, text);
        }
        for text in [
            "",
            "a",
            "1",
            "joy",
            "\u{1f44d}\u{1f44d}",
            " \u{1f44d}",
            "\u{1f44d}\u{fe0f}",
            // A heart without its variation selector.
            "\u{2764}",
            // A thumb with a skin tone, and the tone alone.
            "\u{1f44d}\u{1f3fd}",
            "\u{1f3fd}",
            // The flag of a country.
            "\u{1f1e9}\u{1f1ea}",
        ] {
            assert_eq!(find(text), None, "{text:?}");
        }
    }

    fn names(query: &str) -> Vec<&'static str> {
        search(query).iter().map(|emoji| emoji.name).collect()
    }

    #[test]
    fn a_search_puts_exact_words_first_and_then_names_that_begin_with_it() {
        let expected: [(&str, &[&str]); 6] = [
            (
                "joy",
                &[
                    // These have the keyword, in the order of the list.
                    "grinning face with big eyes",
                    "grinning face with smiling eyes",
                    "face with tears of joy",
                    "joystick",
                    "cat with tears of joy",
                ],
            ),
            ("thumbs", &["thumbs up", "thumbs down"]),
            ("thumbs up", &["thumbs up"]),
            (
                "party",
                &[
                    "birthday cake",
                    "balloon",
                    "party popper",
                    "mirror ball",
                    "partying face",
                ],
            ),
            ("PARTY pop", &["party popper"]),
            ("xyz", &[]),
        ];
        for (query, found) in expected {
            assert_eq!(names(query), found, "{query}");
        }
        // Without the signs both would be the same word.
        assert_eq!(names("+1")[0], "thumbs up");
        assert_eq!(names(" -1 ")[0], "thumbs down");
        let hearts = names("heart");
        assert_eq!(hearts[..2], ["heart with arrow", "red heart"]);
        assert!(hearts.contains(&"smiling face with heart-eyes"));
    }

    #[test]
    fn the_words_of_the_first_five_reactions_find_them() {
        for (query, place, text) in [
            ("like", 0, "\u{1f44d}"),
            // These two words belong to other emoji as well.
            ("love", 3, "\u{2764}\u{fe0f}"),
            ("laugh", 1, "\u{1f602}"),
            ("celebrate", 0, "\u{1f389}"),
            ("surprised", 0, "\u{1f62e}"),
        ] {
            assert_eq!(search(query)[place].text, text, "{query}");
        }
    }

    #[test]
    fn every_word_of_a_search_has_to_begin_a_word() {
        assert_eq!(names("tears joy cat"), ["cat with tears of joy"]);
        assert!(names("oystick").is_empty());
        assert!(names("joy xyz").is_empty());
        for nothing in ["", "  ", "+", "?!", "\u{1f44d}"] {
            assert!(names(nothing).is_empty(), "{nothing:?}");
        }
    }
}
