//! Draws the QR code of a link, the one way that Clarity needs: bytes, error
//! correction M, the smallest version from 1 to 10. The rules are those of
//! ISO/IEC 18004. The web client has its own encoder in `web/src/lib/qr`, and
//! `export-protocol` writes examples from this one to test it with.

pub struct Code {
    pub version: usize,
    pub mask: usize,
    /// Row by row, true where it is dark. The white border is not part of it.
    pub rows: Vec<Vec<bool>>,
}

/// How each version splits its bytes: those for error correction in a block,
/// the number of blocks and the bytes of data in one of them. The blocks
/// counted last have one more byte of data.
const BLOCKS: [(usize, usize, usize, usize); 10] = [
    (10, 1, 16, 0),
    (16, 1, 28, 0),
    (26, 1, 44, 0),
    (18, 2, 32, 0),
    (24, 2, 43, 0),
    (16, 4, 27, 0),
    (18, 4, 31, 0),
    (22, 2, 38, 2),
    (22, 3, 36, 2),
    (26, 4, 43, 1),
];

/// The rows and columns where the small squares of each version have their
/// centers.
const SQUARES: [&[usize]; 10] = [
    &[],
    &[6, 18],
    &[6, 22],
    &[6, 26],
    &[6, 30],
    &[6, 34],
    &[6, 22, 38],
    &[6, 24, 42],
    &[6, 26, 46],
    &[6, 28, 50],
];

/// `None` if the text has more than 213 bytes.
pub fn encode(text: &[u8]) -> Option<Code> {
    let (version, data) = (1..=10).find_map(|v| Some((v, data(v, text)?)))?;
    let bytes = with_correction(version, &data);
    // The first of the best ones, as the standard asks for.
    (0..8)
        .map(|mask| Code {
            version,
            mask,
            rows: draw(version, &bytes, mask),
        })
        .min_by_key(|code| penalty(&code.rows))
}

/// The text with its length in front and padding behind, if it fits.
fn data(version: usize, text: &[u8]) -> Option<Vec<u8>> {
    let (_, short, size, long) = BLOCKS[version - 1];
    let capacity = (short + long) * size + long;
    // The kind of data takes half a byte, so everything behind it is shifted
    // by that much. The end mark takes the other half.
    let mut halves = vec![4];
    let length = text.len().to_be_bytes();
    let length = &length[length.len() - if version < 10 { 1 } else { 2 }..];
    halves.extend(length.iter().chain(text).flat_map(|b| [b >> 4, b & 15]));
    halves.push(0);
    let mut data: Vec<u8> = halves.chunks(2).map(|h| h[0] << 4 | h[1]).collect();
    let free = capacity.checked_sub(data.len())?;
    data.extend([0xec, 0x11].iter().cycle().take(free));
    Some(data)
}

/// Weaves the blocks together: the first byte of each, then the second, and
/// after the data the error correction in the same way.
fn with_correction(version: usize, data: &[u8]) -> Vec<u8> {
    let (extra, short, size, long) = BLOCKS[version - 1];
    let mut rest = data;
    let blocks: Vec<_> = (0..short + long)
        .map(|i| {
            let (block, behind) = rest.split_at(size + usize::from(i >= short));
            rest = behind;
            (block, correction(block, extra))
        })
        .collect();
    let data = (0..=size).flat_map(|i| blocks.iter().filter_map(move |(data, _)| data.get(i)));
    let extra = (0..extra).flat_map(|i| blocks.iter().map(move |(_, extra)| &extra[i]));
    data.chain(extra).copied().collect()
}

/// Reed-Solomon: the rest of a division by the polynomial whose roots are the
/// first `length` powers of two.
fn correction(data: &[u8], length: usize) -> Vec<u8> {
    let mut divisor = vec![1];
    let mut root = 1;
    for _ in 0..length {
        let shifted = [&divisor[..], &[0]].concat();
        let scaled = std::iter::once(0).chain(divisor.iter().map(|c| multiply(*c, root)));
        divisor = shifted.iter().zip(scaled).map(|(a, b)| a ^ b).collect();
        root = multiply(root, 2);
    }
    let mut rest = [data, &vec![0; length]].concat();
    for at in 0..data.len() {
        let factor = rest[at];
        for (byte, c) in rest[at..].iter_mut().zip(&divisor) {
            *byte ^= multiply(*c, factor);
        }
    }
    rest.split_off(data.len())
}

/// In the field of 256 numbers that QR codes use.
fn multiply(a: u8, b: u8) -> u8 {
    (0..8).rev().fold(0, |product: u8, bit| {
        let doubled = (product << 1) ^ ((product >> 7) * 0x1d);
        doubled ^ ((b >> bit & 1) * a)
    })
}

fn draw(version: usize, bytes: &[u8], mask: usize) -> Vec<Vec<bool>> {
    let size = 17 + 4 * version;
    // The dotted lines between the big squares come first. What is None after
    // all the patterns belongs to the text.
    let dots = |row: usize, column: usize| {
        (row == 6 || column == 6).then_some((row + column).is_multiple_of(2))
    };
    let mut grid: Vec<Vec<Option<bool>>> = (0..size)
        .map(|row| (0..size).map(|column| dots(row, column)).collect())
        .collect();
    let mut square = |row: usize, column: usize, radius: isize, light: [usize; 2]| {
        for down in -radius..=radius {
            for right in -radius..=radius {
                let row = row.checked_add_signed(down).filter(|r| *r < size);
                let column = column.checked_add_signed(right).filter(|c| *c < size);
                if let (Some(row), Some(column)) = (row, column) {
                    let ring = down.abs().max(right.abs()).unsigned_abs();
                    grid[row][column] = Some(!light.contains(&ring));
                }
            }
        }
    };
    // The big squares have a white line around them.
    for (row, column) in [(3, 3), (3, size - 4), (size - 4, 3)] {
        square(row, column, 4, [2, 4]);
    }
    let centers = SQUARES[version - 1];
    for &row in centers {
        for &column in centers {
            // The other three corners have big squares.
            if row.min(column) > 6 || (row.max(column) > 6 && row.max(column) < size - 7) {
                square(row, column, 2, [1, 1]);
            }
        }
    }
    let dark = |bits: usize, i: usize| Some(bits >> i & 1 == 1);
    // Level M is 0, so this is only the mask.
    let format = with_check(mask, 0x537) ^ 0x5412;
    for i in 0..15 {
        let (row, column) = match i {
            0..6 => (i, 8),
            6 => (7, 8),
            7 => (8, 8),
            8 => (8, 7),
            _ => (8, 14 - i),
        };
        grid[row][column] = dark(format, i);
        let (row, column) = match i {
            0..8 => (8, size - 1 - i),
            _ => (size - 15 + i, 8),
        };
        grid[row][column] = dark(format, i);
    }
    grid[size - 8][8] = Some(true);
    if version >= 7 {
        let bits = with_check(version, 0x1f25);
        for i in 0..18 {
            grid[i / 3][size - 11 + i % 3] = dark(bits, i);
            grid[size - 11 + i % 3][i / 3] = dark(bits, i);
        }
    }

    // The bits run up and down in stripes of two, from the right. The stripes
    // leave out the dotted line.
    let mut bits = bytes
        .iter()
        .flat_map(|b| (0..8).rev().map(move |i| b >> i & 1 == 1));
    let columns: Vec<_> = (0..size).rev().filter(|column| *column != 6).collect();
    for (turn, stripe) in columns.chunks(2).enumerate() {
        for step in 0..size {
            let row = if turn % 2 == 0 { size - 1 - step } else { step };
            for &column in stripe {
                // Some versions have a few modules more than bits.
                grid[row][column].get_or_insert_with(|| {
                    bits.next().unwrap_or(false) ^ turned_over(mask, row, column)
                });
            }
        }
    }
    let row = |row: Vec<Option<bool>>| row.into_iter().flatten().collect();
    grid.into_iter().map(row).collect()
}

/// Puts the check bits behind a value: the rest of a division by `divisor`.
fn with_check(value: usize, divisor: usize) -> usize {
    let length = divisor.ilog2();
    let mut rest = value << length;
    for i in (0..6).rev() {
        if rest >> (length + i) & 1 == 1 {
            rest ^= divisor << i;
        }
    }
    value << length | rest
}

/// Where a mask swaps dark and light.
fn turned_over(mask: usize, row: usize, column: usize) -> bool {
    let product = row * column;
    match mask {
        0 => (row + column).is_multiple_of(2),
        1 => row.is_multiple_of(2),
        2 => column.is_multiple_of(3),
        3 => (row + column).is_multiple_of(3),
        4 => (row / 2 + column / 3).is_multiple_of(2),
        5 => product % 2 + product % 3 == 0,
        6 => (product % 2 + product % 3).is_multiple_of(2),
        _ => ((row + column) % 2 + product % 3).is_multiple_of(2),
    }
}

/// How hard a picture is to read for a camera.
fn penalty(rows: &[Vec<bool>]) -> usize {
    let size = rows.len();
    let columns: Vec<Vec<bool>> = (0..size)
        .map(|column| rows.iter().map(|row| row[column]).collect())
        .collect();
    let lines: usize = rows
        .iter()
        .chain(&columns)
        .map(|line| line_penalty(line))
        .sum();
    // Every square of two by two in one color.
    let plain = |row: &[bool], next: &[bool], i: usize| {
        row[i] == row[i + 1] && row[i] == next[i] && row[i] == next[i + 1]
    };
    let squares: usize = rows
        .windows(2)
        .map(|pair| {
            (0..size - 1)
                .filter(|i| plain(&pair[0], &pair[1], *i))
                .count()
        })
        .sum();
    // Every full step of 5% away from as much dark as light.
    let area = size * size;
    let dark = rows.iter().flatten().filter(|dark| **dark).count();
    let steps = (dark * 20).abs_diff(area * 10).div_ceil(area) - 1;
    lines + squares * 3 + steps * 10
}

fn line_penalty(line: &[bool]) -> usize {
    // The lengths of light and dark in turn. Light is first, even if it is 0.
    let mut runs = vec![0];
    let mut color = false;
    for &dark in line {
        if dark != color {
            runs.push(0);
            color = dark;
        }
        *runs.last_mut().unwrap() += 1;
    }
    let long: usize = runs
        .iter()
        .filter(|run| **run >= 5)
        .map(|run| run - 2)
        .sum();
    // What looks like a line through a big square: 1, 1, 3, 1, 1 with 4 of
    // light on one side. The white border counts as light.
    runs[0] += line.len();
    if color {
        runs.push(0);
    }
    *runs.last_mut().unwrap() += line.len();
    let alike: usize = runs
        .windows(7)
        .step_by(2)
        .filter(|run| run[2..6] == [run[1], run[1] * 3, run[1], run[1]])
        .map(|run| {
            let sides = [(run[0], run[6]), (run[6], run[0])];
            let light = |(far, near): &&(usize, usize)| *far >= run[1] * 4 && *near >= run[1];
            sides.iter().filter(light).count()
        })
        .sum();
    long + alike * 40
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_version_takes_as_much_text_as_it_has_room_for() {
        let full = [14, 26, 42, 62, 84, 106, 122, 152, 180, 213];
        for (version, length) in (1..).zip(full) {
            let code = encode(&vec![b'a'; length]).unwrap();
            assert_eq!(code.version, version);
            assert_eq!(code.rows.len(), 17 + 4 * version);
            assert!(code.rows.iter().all(|row| row.len() == code.rows.len()));
            let next = encode(&vec![b'a'; length + 1]);
            assert_eq!(
                next.map(|code| code.version),
                (version < 10).then_some(version + 1)
            );
        }
        assert_eq!(encode(b"").unwrap().version, 1);
    }

    // Worked examples that are printed in many places.
    #[test]
    fn check_bits_are_those_of_the_standard() {
        assert_eq!(with_check(5, 0x537) ^ 0x5412, 0b100000011001110);
        assert_eq!(with_check(7, 0x1f25), 0b000111110010010100);
        let hello = [
            32, 91, 11, 120, 209, 114, 220, 77, 67, 64, 236, 17, 236, 17, 236, 17,
        ];
        assert_eq!(
            correction(&hello, 10),
            [196, 35, 39, 119, 235, 215, 231, 226, 93, 23]
        );
    }

    #[test]
    fn a_line_is_worse_the_more_it_misleads_a_camera() {
        let line = |text: &str| -> usize {
            line_penalty(&text.chars().map(|c| c == '1').collect::<Vec<_>>())
        };
        assert_eq!(line("0101010101"), 0);
        assert_eq!(line("1111011110"), 0);
        assert_eq!(line("1111101010"), 3);
        assert_eq!(line("1111111000"), 5);
        // A big square, with the border as light on both of its sides.
        assert_eq!(line("1011101"), 80);
        assert_eq!(line("11010111010011"), 0);
        assert_eq!(line("110101110100001"), 40);
        assert_eq!(line("110010111010011"), 0);
    }
}
