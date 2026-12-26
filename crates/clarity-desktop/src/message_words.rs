//! The words of a message where there is room for one line of them.
use super::view::Here;
use crate::message_parts::without_pictures;

/// A message on one line, for a quote or a name.
pub(super) fn line(here: &Here, body: &str) -> String {
    const LONGEST: usize = 160;
    let line = without_pictures(&here.names.mentions(here.group, body));
    let line = line.split_whitespace().collect::<Vec<_>>().join(" ");
    match line.char_indices().nth(LONGEST) {
        Some((end, _)) => format!("{}…", &line[..end]),
        None => line,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const DAN: &str = "clr-DANI-DANI";

    fn check(run: impl FnOnce(Here)) {
        let mut group = super::super::tests::counts(0).remove(0);
        group.members = vec![clarity_protocol::GroupMember {
            code: DAN.into(),
            name: Some("Dan".into()),
            role: clarity_protocol::GroupRole::Member,
            blocked: false,
            online: false,
            voice_channel_id: None,
        }];
        super::super::tests::with_here(&group, run);
    }

    /// The examples of the browser.
    #[test]
    fn a_quote_reads_with_names_and_is_otherwise_as_it_was_typed() {
        check(|here| {
            let read = line(&here, "Ask @clr-dani-DANI about `code`");
            assert_eq!(read, "Ask @Dan about `code`");
            for typed in [
                "me@clr-DANI-DANI",
                "@clr-DANI-DANIE",
                "x/@clr-DANI-DANI",
                "@clr-DANI",
                "@clr-ZZZZ-ZZZZ",
            ] {
                assert_eq!(line(&here, typed), typed);
            }
        });
    }

    #[test]
    fn a_quote_is_one_line_and_never_long() {
        check(|here| {
            assert_eq!(line(&here, "one\n\n  two"), "one two");
            let cat = "https://media.gifsnap.com/gifs/klipy_1.gif#498x281-Happy-cat";
            assert_eq!(line(&here, &format!("Ha!\n{cat}")), "Ha! GIF: Happy cat");
            assert_eq!(line(&here, &"ä".repeat(500)).chars().count(), 161);
        });
    }
}
