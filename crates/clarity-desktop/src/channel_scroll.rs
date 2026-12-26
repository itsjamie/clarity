//! Where the reader is in a conversation.
//!
//! egui remembers how far a list is scrolled. That is another place as soon as something above it
//! comes, goes or changes its height. This remembers a message instead, and moves the list so that
//! the message stays where it is on screen.
use egui::Rangef;
use std::collections::HashMap;

/// Scrolling by less than this in one frame is a rounding error.
const EXACT: f32 = 0.1;
/// About five lines.
const FAR: f32 = 120.0;

/// ```text
/// End   --the reader scrolls up-->                 At the first message in view
/// At    --the reader scrolls-->                    At another message, or End
/// At    --something above it changes-->            At, and the list moves instead
/// At    --its message is gone-->                   At what is in view now
/// any   --a message is sent | "Jump to latest"-->  End
/// any   --a quote is opened-->                     Show its original
/// Show  --drawn-->                                 At that message, or End
/// ```
///
/// A list at its End stays there when more arrives.
#[derive(Clone, Debug, Default, PartialEq)]
enum Place {
    #[default]
    End,
    /// The top of this message is `y` below the top of the view, or above it when negative.
    At {
        id: String,
        y: f32,
    },
    Show(String),
}

#[derive(Default)]
pub(super) struct Scroll {
    place: Place,
    /// How tall the list was when it was drawn last.
    height: f32,
    /// How far it was scrolled then. None while `place` alone says where it belongs.
    left: Option<f32>,
    /// How much of it was below the view.
    below: f32,
}

/// Where a list goes that is shorter than its view.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Short {
    /// Search results start where the reader looks first.
    Top,
    /// A conversation touches the message box.
    Bottom,
}

impl Short {
    /// The space above it.
    fn gap(self, height: f32, view: f32) -> f32 {
        match self {
            Self::Top => 0.0,
            Self::Bottom => (view - height).max(0.0),
        }
    }
}

/// Where a frame starts to draw the list.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Start {
    pub offset: f32,
    pub gap: f32,
    short: Short,
    /// The reader has scrolled since the last frame.
    moved: bool,
}

/// The list as it was just drawn, without its gap.
pub(super) struct Drawn<'a> {
    pub start: Start,
    pub height: f32,
    pub view: f32,
    /// Where each message starts, counted from the top of the list.
    pub tops: &'a [(&'a str, f32)],
}

fn last(height: f32, view: f32) -> f32 {
    (height - view).max(0.0)
}

impl Scroll {
    /// To the newest message.
    pub fn go_to_end(&mut self) {
        self.place = Place::End;
        self.left = None;
    }

    /// To this message, a third down the view.
    pub fn show(&mut self, id: &str) {
        self.place = Place::Show(id.into());
        self.left = None;
    }

    /// Another list is in this place for a while.
    pub fn rest(&mut self) {
        self.left = None;
    }

    #[cfg(test)]
    pub fn at_end(&self) -> bool {
        self.place == Place::End
    }

    /// The end is so far away that the reader needs a way back.
    pub fn far(&self) -> bool {
        self.below > FAR
    }

    /// Before drawing. `stored` is how far egui has scrolled the list.
    pub fn begin(&self, stored: f32, view: f32, short: Short) -> Start {
        let moved = self.left.is_some_and(|left| (left - stored).abs() > EXACT);
        Start {
            offset: match self.place {
                Place::End if !moved => last(self.height, view),
                _ => stored,
            },
            gap: short.gap(self.height, view),
            short,
            moved,
        }
    }

    /// After drawing. Returns where the list belongs if it has to be drawn again.
    pub fn end(&mut self, drawn: &Drawn) -> Option<f32> {
        let Drawn { start, view, .. } = *drawn;
        let last = last(drawn.height, view);
        let top = |id: &str| {
            let found = drawn.tops.iter().find(|(own, _)| *own == id);
            found.map(|(_, top)| *top)
        };
        let wanted = match &self.place {
            _ if start.moved => None,
            Place::End => Some(last),
            Place::At { id, y } => top(id).map(|top| top - y),
            Place::Show(id) => top(id).map(|top| top - view / 3.0),
        };
        let belongs = wanted.unwrap_or(start.offset).clamp(0.0, last);
        let wrong = (belongs - start.offset).abs() > 0.5;
        let offset = if wrong {
            belongs
        } else {
            start.offset.clamp(0.0, last)
        };
        let kept = match &self.place {
            Place::At { id, .. } | Place::Show(id) if wanted.is_some() => Some(id.as_str()),
            _ => None,
        };
        let anchor = kept.or_else(|| first_in_view(drawn.tops, offset));
        self.place = match anchor.and_then(|id| Some((id, top(id)?))) {
            Some((id, top)) if offset + EXACT < last => Place::At {
                id: id.into(),
                y: top - offset,
            },
            _ => Place::End,
        };
        self.height = drawn.height;
        self.left = Some(offset);
        self.below = last - offset;
        let gap = start.short.gap(self.height, view);
        (wrong || (gap - start.gap).abs() > 0.5).then_some(offset)
    }
}

/// The first and the last message in view.
pub(super) fn in_view<'a>(
    tops: &[(&'a str, f32)],
    offset: f32,
    view: f32,
) -> Option<(&'a str, &'a str)> {
    let above = tops.partition_point(|(_, top)| *top < offset + view);
    let (last, _) = tops.get(above.saturating_sub(1))?;
    Some((first_in_view(tops, offset)?, last))
}

/// The message at the top edge of the view, or the first one when that is still further down.
fn first_in_view<'a>(tops: &[(&'a str, f32)], offset: f32) -> Option<&'a str> {
    let below = tops.partition_point(|(_, top)| *top <= offset);
    tops.get(below.saturating_sub(1)).map(|(id, _)| *id)
}

/// How tall messages were when they were drawn last. Those far out of view leave only their space,
/// so that a long history takes no longer to draw than a short one.
///
/// A message can change while nobody draws it. Its new height counts once it is within reach, which
/// is before anybody sees it.
#[derive(Default)]
pub(super) struct Heights {
    /// How wide the list was, and how many pixels a point had. Others break the lines elsewhere.
    measure: (f32, f32),
    known: HashMap<String, f32>,
}

impl Heights {
    /// Before drawing.
    pub fn begin(&mut self, width: f32, pixels: f32) {
        if self.measure != (width, pixels) {
            self.measure = (width, pixels);
            self.known.clear();
        }
    }

    /// The space of a message that starts at `top`, if none of it is within reach.
    pub fn beyond(&self, reach: Rangef, id: &str, top: f32) -> Option<f32> {
        let height = *self.known.get(id)?;
        (top > reach.max || top + height < reach.min).then_some(height)
    }

    pub fn drawn(&mut self, id: &str, height: f32) {
        match self.known.get_mut(id) {
            Some(known) => *known = height,
            None => {
                self.known.insert(id.to_owned(), height);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_message_of_known_height_out_of_reach_is_left_out() {
        let reach = Rangef::new(100.0, 200.0);
        let mut heights = Heights::default();
        heights.begin(500.0, 1.0);
        assert_eq!(heights.beyond(reach, "a", 0.0), None);
        heights.drawn("a", 40.0);
        for (top, beyond) in [
            (59.0, true),
            (60.0, false),
            (150.0, false),
            (200.0, false),
            (201.0, true),
        ] {
            let space = heights.beyond(reach, "a", top);
            assert_eq!(space, beyond.then_some(40.0), "at {top}");
        }
        heights.drawn("a", 61.0);
        assert_eq!(heights.beyond(reach, "a", 40.0), None);
        // The same list once more, and then a narrower one.
        heights.begin(500.0, 1.0);
        assert_eq!(heights.beyond(reach, "a", 0.0), Some(61.0));
        heights.begin(499.0, 1.0);
        assert_eq!(heights.beyond(reach, "a", 0.0), None);
    }

    const VIEW: f32 = 300.0;

    /// A list whose rows have these heights, and what egui keeps for it.
    struct List {
        scroll: Scroll,
        stored: f32,
        rows: Vec<(&'static str, f32)>,
    }

    impl List {
        fn new(rows: &[(&'static str, f32)]) -> Self {
            Self {
                scroll: Scroll::default(),
                stored: 0.0,
                rows: rows.to_vec(),
            }
        }

        fn height(&self) -> f32 {
            self.rows.iter().map(|(_, height)| height).sum()
        }

        fn top(&self, id: &str) -> f32 {
            let above = self.rows.iter().take_while(|(own, _)| *own != id);
            above.map(|(_, height)| height).sum()
        }

        /// Draws until the list is in place. Returns how often.
        fn draw(&mut self) -> usize {
            for pass in 1..5 {
                let start = self.scroll.begin(self.stored, VIEW, Short::Bottom);
                let tops: Vec<_> = self
                    .rows
                    .iter()
                    .map(|(id, _)| (*id, self.top(id)))
                    .collect();
                let again = self.scroll.end(&Drawn {
                    start,
                    height: self.height(),
                    view: VIEW,
                    tops: &tops,
                });
                let last = last(self.height(), VIEW);
                self.stored = again.unwrap_or(start.offset.clamp(0.0, last));
                if again.is_none() {
                    return pass;
                }
            }
            panic!("the list never comes to rest");
        }

        /// Where a message is on screen.
        fn at(&self, id: &str) -> f32 {
            self.top(id) - self.stored
        }
    }

    fn list() -> List {
        List::new(&[("a", 200.0), ("b", 200.0), ("c", 200.0), ("d", 200.0)])
    }

    #[test]
    fn a_list_starts_at_its_end_and_stays_there_when_more_arrives() {
        let mut list = list();
        list.draw();
        assert_eq!(list.stored, 500.0);
        list.rows.push(("e", 50.0));
        list.draw();
        assert_eq!(list.stored, 550.0);
        assert!(list.scroll.at_end() && !list.scroll.far());
        assert_eq!(list.draw(), 1);
    }

    #[test]
    fn a_message_stays_in_place_whatever_changes_around_it() {
        let mut list = list();
        list.draw();
        list.stored = 250.0;
        list.draw();
        assert!(!list.scroll.at_end() && list.scroll.far());
        let before = list.at("b");
        // Earlier messages load, one above gets a reaction, and a new one arrives.
        list.rows.insert(0, ("earlier", 700.0));
        list.rows[1].1 += 30.0;
        list.rows.push(("new", 90.0));
        list.draw();
        assert_eq!(list.at("b"), before);
        // The message at the edge grows, and its beginning stays.
        list.rows[2].1 += 400.0;
        list.draw();
        assert_eq!(list.at("b"), before);
        assert_eq!(list.draw(), 1);
    }

    #[test]
    fn scrolling_moves_the_reader_even_by_a_hair() {
        let mut list = list();
        list.draw();
        for _ in 0..40 {
            list.stored -= 0.3;
            list.draw();
        }
        assert!((list.stored - 488.0).abs() < 0.01);
        list.stored = 500.0;
        list.draw();
        assert!(list.scroll.at_end());
    }

    #[test]
    fn a_deleted_message_leaves_the_reader_at_what_is_in_view() {
        let mut list = list();
        list.draw();
        list.stored = 250.0;
        list.draw();
        list.rows.remove(1);
        list.draw();
        assert_eq!(list.stored, 250.0);
        // Nothing is left below, so this is the end now.
        list.rows.truncate(2);
        list.draw();
        assert_eq!(list.stored, 100.0);
        assert!(list.scroll.at_end());
    }

    #[test]
    fn sending_and_jumping_win_over_a_wheel_that_still_turns() {
        let mut list = list();
        list.draw();
        list.stored = 100.0;
        list.draw();
        list.stored = 90.0;
        list.scroll.go_to_end();
        list.draw();
        assert_eq!(list.stored, 500.0);
        list.stored = 480.0;
        list.scroll.show("b");
        list.draw();
        assert_eq!(list.at("b"), VIEW / 3.0);
        // It is an ordinary place from then on.
        list.rows.insert(0, ("earlier", 100.0));
        list.draw();
        assert_eq!(list.at("b"), VIEW / 3.0);
        list.scroll.show("gone");
        list.draw();
        assert_eq!(list.at("b"), VIEW / 3.0);
    }

    #[test]
    fn a_page_set_aside_comes_back_where_it_was() {
        let mut list = list();
        list.draw();
        list.stored = 250.0;
        list.draw();
        let before = list.at("b");
        list.scroll.rest();
        // Results were scrolled in the meantime.
        list.stored = 20.0;
        list.draw();
        assert_eq!(list.at("b"), before);
    }

    #[test]
    fn a_short_list_ends_at_the_bottom_of_the_view() {
        let mut list = List::new(&[("a", 40.0)]);
        list.draw();
        let gap = |list: &List, short| list.scroll.begin(0.0, VIEW, short).gap;
        assert_eq!(gap(&list, Short::Bottom), 260.0);
        list.rows.push(("b", 60.0));
        assert_eq!(list.draw(), 2);
        assert_eq!(gap(&list, Short::Bottom), 200.0);
        assert!(list.scroll.at_end());
        assert_eq!(gap(&list, Short::Top), 0.0, "results start at the top");
    }
}
