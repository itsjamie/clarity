//! Looking for a message. The results take the place of the history, which comes back exactly
//! where the reader left it.
use super::Page;

/// ```text
/// Closed   --the search button | Ctrl F-->          Typing
/// Typing   --Enter, and the server answers-->       Showing, which keeps the page it replaces
/// Showing  --Enter, and the server answers-->       Showing
/// Showing  --the field is emptied-->                Typing, and the history is back
/// any      --Esc | sending | leaving-->             Closed, and the history is back
/// any      --no access | somebody newly blocked-->  Closed, and the history is gone too
/// ```
///
/// Results on screen are the page of `State`. An answer that comes after the search was closed
/// belongs to `Request::Left`, which nobody shows.
#[derive(Default)]
pub(super) enum Search {
    #[default]
    Closed,
    Typing(String),
    Showing {
        input: String,
        back: Box<Page>,
    },
}

impl Search {
    pub fn open(&mut self) {
        if matches!(self, Self::Closed) {
            *self = Self::Typing(String::new());
        }
    }

    pub fn is_open(&self) -> bool {
        !matches!(self, Self::Closed)
    }

    pub fn input(&mut self) -> Option<&mut String> {
        match self {
            Self::Closed => None,
            Self::Typing(input) | Self::Showing { input, .. } => Some(input),
        }
    }

    /// The history behind the results.
    pub fn back(&mut self) -> Option<&mut Page> {
        match self {
            Self::Showing { back, .. } => Some(back),
            _ => None,
        }
    }

    /// Results are here for `term`. Returns the page they replace if that has results as well.
    pub fn found(&mut self, term: &str, mut replaced: Page) -> Option<Page> {
        let input = match self {
            Self::Showing { .. } => return Some(replaced),
            Self::Typing(input) => std::mem::take(input),
            Self::Closed => term.into(),
        };
        replaced.scroll.rest();
        *self = Self::Showing {
            input,
            back: Box::new(replaced),
        };
        None
    }

    /// Gives up the results, but not the field. Returns the history behind them.
    pub fn leave(&mut self) -> Option<Page> {
        let Self::Showing { input, back } = self else {
            return None;
        };
        let input = std::mem::take(input);
        let back = std::mem::take(&mut **back);
        *self = Self::Typing(input);
        Some(back)
    }
}

/// What the server accepts of the words in the field.
pub(super) fn term(input: &str) -> Option<String> {
    let term: String = input.trim().chars().take(128).collect();
    (!term.is_empty() && !term.chars().any(char::is_control)).then_some(term)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// One that can be told from others.
    fn page(before: &str) -> Page {
        Page {
            before: Some(before.into()),
            ..Page::default()
        }
    }

    #[test]
    fn the_history_waits_behind_all_results_until_the_search_is_left() {
        let mut search = Search::Closed;
        assert!(search.input().is_none() && search.back().is_none() && search.leave().is_none());
        search.open();
        assert!(search.is_open() && search.back().is_none());
        search.input().unwrap().push_str("cat");
        // The shortcut once more leaves the words alone.
        search.open();
        assert_eq!(search.input().unwrap(), "cat");
        assert!(search.found("cat", page("1")).is_none());
        // These results replace others, which are only good for a comparison.
        search.input().unwrap().push('s');
        let first = |page: Option<Page>| page.unwrap().before.unwrap();
        assert_eq!(first(search.found("cats", page("2"))), "2");
        assert_eq!(search.back().unwrap().before.as_deref(), Some("1"));
        assert_eq!(first(search.leave()), "1");
        // The field stays, with its words.
        assert!(search.leave().is_none());
        assert_eq!(search.input().unwrap(), "cats");
    }

    #[test]
    fn a_term_is_what_the_server_accepts() {
        assert_eq!(term("  two words ").as_deref(), Some("two words"));
        assert_eq!(term("   "), None);
        assert_eq!(term("bell\u{7}"), None);
        assert_eq!(term(&"é".repeat(200)).unwrap().chars().count(), 128);
    }
}
