//! Pictures that are computed from their number, which stands in the first row
//! as a bar code. Below it a wall of gray tiles moves sideways, and what is
//! drawn on the tiles changes all the time. A decoder that builds a picture on
//! another one than the encoder did shows its tiles in the wrong place, and so
//! does every picture after it that needs an earlier one.

const TILE: usize = 16;
/// The tiles are drawn on with squares of this size.
const DOT: usize = 4;
/// How far the wall moves from one picture to the next.
const STEP: usize = 4;
/// Every how many pictures a tile gets another drawing.
const LASTS: usize = 3;
const BITS: usize = 16;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Shown {
    /// The picture with this number, apart from what compression costs.
    Clean(u32),
    /// Something that nobody sent, by this much.
    Smeared(f32),
}

/// The same number of 0 to `below` for the same place.
fn dice(x: usize, y: usize, z: usize, below: u32) -> u8 {
    let mut n = (x as u32).wrapping_mul(0x9e37_79b1)
        ^ (y as u32).wrapping_mul(0x85eb_ca6b)
        ^ (z as u32).wrapping_mul(0xc2b2_ae35);
    n = (n ^ (n >> 15)).wrapping_mul(0x2c1b_3c6d);
    n = (n ^ (n >> 12)).wrapping_mul(0x297a_2d39);
    ((n ^ (n >> 15)) % below) as u8
}

/// The brightness of a pixel, within the range of a video signal.
fn luma(number: u32, x: usize, y: usize) -> u8 {
    if y < TILE {
        // Every bit stands there once more, turned round.
        let column = x / TILE;
        let bit = number >> (column % BITS) & 1 == 1;
        return match column / BITS {
            0 if bit => 200,
            1 if !bit => 200,
            _ => 50,
        };
    }
    let number = number as usize;
    let x = x + number * STEP;
    let tile = (x / TILE, y / TILE);
    let drawing = (number + usize::from(dice(tile.0, tile.1, 0, LASTS as u32))) / LASTS;
    50 + dice(tile.0, tile.1, 0, 130) + dice(x / DOT, y / DOT, 1 + drawing, 25)
}

/// The brightness of all pixels. A picture needs at least 512 columns.
pub fn paint(number: u32, width: usize, height: usize) -> Vec<u8> {
    let mut all = Vec::with_capacity(width * height * 2);
    for y in 0..height {
        if y % DOT == 0 {
            for x in (0..width).step_by(DOT) {
                all.extend([luma(number, x, y); DOT]);
            }
            all.truncate((y + 1) * width);
        } else {
            all.extend_from_within(all.len() - width..);
        }
    }
    all
}

/// Compares a decoded picture with the one that has its number.
pub fn look(width: usize, height: usize, rgba: &[u8]) -> Shown {
    if width < 2 * BITS * TILE {
        return Shown::Smeared(f32::INFINITY);
    }
    let red = |x: usize, y: usize| i32::from(rgba[(y * width + x) * 4]);
    let bright = |column: usize| red(column * TILE + TILE / 2, TILE / 2) > 127;
    let mut number = 0;
    for bit in 0..BITS {
        if bright(bit) == bright(bit + BITS) {
            return Shown::Smeared(f32::INFINITY);
        }
        number |= u32::from(bright(bit)) << bit;
    }
    let mut worst = 0_f32;
    for top in (TILE..height).step_by(4 * TILE) {
        for left in (0..width).step_by(4 * TILE) {
            let (mut off, mut dots) = (0, 0);
            for y in (top..height.min(top + 4 * TILE)).step_by(DOT) {
                for x in (left..width.min(left + 4 * TILE)).step_by(DOT) {
                    let sent = (i32::from(luma(number, x, y)) - 16) * 255 / 219;
                    off += (red(x + 1, y + 1) - sent).abs();
                    dots += 1;
                }
            }
            worst = worst.max(off as f32 / dots as f32);
        }
    }
    // Poor compression is off by up to 13, and a wrong picture by 36 or more.
    if worst < 24.0 {
        Shown::Clean(number)
    } else {
        Shown::Smeared(worst)
    }
}

#[test]
fn a_picture_is_told_from_one_that_was_built_on_the_wrong_one() {
    const SIZE: (usize, usize) = (640, 368);
    let shown = |luma: Vec<u8>| -> Vec<u8> {
        let gray = |y| ((i32::from(y) - 16) * 255 / 219) as u8;
        luma.into_iter().flat_map(|y| [gray(y); 4]).collect()
    };
    let paint = |number| paint(number, SIZE.0, SIZE.1);
    let look = |luma| look(SIZE.0, SIZE.1, &shown(luma));
    for number in [0, 1, 1000, 65_535] {
        assert_eq!(look(paint(number)), Shown::Clean(number));
    }
    // The decoder adds what changed from 7 to 8 to picture 6.
    let sum = |old: u8, (from, to): (u8, u8)| {
        (i32::from(old) + i32::from(to) - i32::from(from)).clamp(16, 235) as u8
    };
    let smeared: Vec<_> = paint(6)
        .into_iter()
        .zip(paint(7).into_iter().zip(paint(8)))
        .map(|(old, change)| sum(old, change))
        .collect();
    assert!(matches!(look(smeared), Shown::Smeared(_)));
    // It moves the tiles of 6 by one step and calls that 8.
    let mut moved = paint(7);
    moved.splice(..SIZE.0 * TILE, paint(8).drain(..SIZE.0 * TILE));
    assert!(matches!(look(moved), Shown::Smeared(_)));
}
