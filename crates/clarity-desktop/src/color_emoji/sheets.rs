//! Where the pictures lie on the sheets that go to the graphics card.

use egui::{Id, IdMap, Pos2, Rect, Vec2};

/// The side of a sheet in pixels. It holds some 300 emoji as large as those in a message.
pub(super) const SIDE: usize = 512;
/// More than a window can show at once.
const SHEETS: usize = 16;
/// Between pictures, or a graphics card that is not exact shows the edge of the next one.
const GAP: usize = 1;
/// A sheet that was not used in so many passes can start over. Every window has its own passes, and
/// sometimes two for a frame, so the last one alone says too little.
const REST: u64 = 8;

/// A square on a sheet.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Place {
    pub sheet: usize,
    /// Its corner, in pixels like the side.
    pub at: [usize; 2],
    pub side: usize,
}

impl Place {
    /// As the parts of the sheet that shapes want.
    pub fn uv(self) -> Rect {
        let at = Pos2::from(self.at.map(|at| at as f32));
        Rect::from_min_size(at, Vec2::splat(self.side as f32)) / SIDE as f32
    }
}

#[derive(Default)]
pub(super) struct Sheets {
    sheets: Vec<Sheet>,
    places: IdMap<Place>,
    pass: u64,
}

#[derive(Default)]
struct Sheet {
    rows: Vec<Row>,
    /// The last pass that needed a picture on it.
    used: u64,
}

/// Pictures of the same size, side by side.
struct Row {
    top: usize,
    side: usize,
    /// Where the next picture goes.
    left: usize,
}

impl Sheets {
    pub fn next_pass(&mut self) {
        self.pass += 1;
    }

    pub fn find(&mut self, picture: Id) -> Option<Place> {
        let place = *self.places.get(&picture)?;
        self.sheets[place.sheet].used = self.pass;
        Some(place)
    }

    /// Finds room for a new picture. The sheet that nobody needed for the longest time starts over
    /// when all are full. While all of them are needed there is no room.
    pub fn add(&mut self, picture: Id, side: usize) -> Option<Place> {
        let mut sheets = self.sheets.iter_mut().enumerate();
        let place = sheets.find_map(|(sheet, room)| Some((sheet, room.place(side)?)));
        let (sheet, at) = match place {
            Some(place) => place,
            None => {
                let sheet = self.empty()?;
                (sheet, self.sheets[sheet].place(side)?)
            }
        };
        let place = Place { sheet, at, side };
        self.sheets[sheet].used = self.pass;
        self.places.insert(picture, place);
        Some(place)
    }

    /// A sheet without pictures.
    fn empty(&mut self) -> Option<usize> {
        if self.sheets.len() < SHEETS {
            self.sheets.push(Sheet::default());
            return Some(self.sheets.len() - 1);
        }
        let sheets = self.sheets.iter_mut().enumerate();
        let (oldest, sheet) = sheets.min_by_key(|(_, sheet)| sheet.used)?;
        if sheet.used + REST > self.pass {
            return None;
        }
        *sheet = Sheet::default();
        self.places.retain(|_, place| place.sheet != oldest);
        Some(oldest)
    }
}

impl Sheet {
    fn place(&mut self, side: usize) -> Option<[usize; 2]> {
        let room = |row: &&mut Row| row.side == side && row.left + side <= SIDE;
        let below = self.rows.last().map_or(0, |row| row.top + row.side + GAP);
        let row = match self.rows.iter_mut().find(room) {
            Some(row) => row,
            None if below + side <= SIDE => self.rows.push_mut(Row {
                top: below,
                side,
                left: 0,
            }),
            None => return None,
        };
        let at = [row.left, row.top];
        row.left += side + GAP;
        Some(at)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pictures_of_all_sizes_lie_apart_on_their_sheets() {
        let mut sheets = Sheets::default();
        let places: Vec<_> = (0..600)
            .map(|i| sheets.add(Id::new(i), [18, 23, 37, 61, 96][i % 5]))
            .map(|place| place.expect("room"))
            .collect();
        let sheet = Rect::from_min_size(Pos2::ZERO, Vec2::splat(1.0));
        let half = 0.5 / SIDE as f32;
        for (i, place) in places.iter().enumerate() {
            assert_eq!(sheets.find(Id::new(i)), Some(*place));
            assert!(sheet.contains_rect(place.uv()), "{place:?}");
            let before = places[..i].iter();
            for other in before.filter(|other| other.sheet == place.sheet) {
                // One pixel stays free between them.
                let grown = place.uv().expand(half).shrink(0.0001);
                assert!(
                    !grown.intersects(other.uv().expand(half)),
                    "{place:?} {other:?}"
                );
            }
        }
    }

    #[test]
    fn the_sheet_that_nobody_needed_for_the_longest_time_starts_over() {
        // Four of them fill a sheet.
        const LARGE: usize = 255;
        let mut sheets = Sheets::default();
        sheets.next_pass();
        for i in 0..4 * SHEETS {
            let place = sheets.add(Id::new(i), LARGE).expect("room");
            assert_eq!(place.sheet, i / 4);
        }
        let rests = 8..12;
        for _ in 0..REST {
            assert_eq!(sheets.add(Id::new("new"), LARGE), None, "all are needed");
            sheets.next_pass();
            for i in (0..4 * SHEETS).filter(|i| !rests.contains(i)) {
                assert!(sheets.find(Id::new(i)).is_some());
            }
        }
        let place = sheets.add(Id::new("new"), LARGE).expect("room");
        assert_eq!((place.sheet, place.at), (2, [0, 0]));
        assert_eq!(sheets.find(Id::new("new")), Some(place));
        for i in 0..4 * SHEETS {
            let gone = sheets.find(Id::new(i)).is_none();
            assert_eq!(gone, rests.contains(&i), "{i}");
        }
    }
}
