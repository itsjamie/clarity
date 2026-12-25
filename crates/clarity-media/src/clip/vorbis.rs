//! What a file has to know about Vorbis.

/// A decoder makes tables from the codebooks, and some of them on its stack. A few bytes could ask
/// for gigabytes. The largest codebook of `libvorbis` has 6,561 entries.
const MOST_ENTRIES: u32 = 1 << 15;
/// In all codebooks together. `libvorbis` needs up to 87,952.
const MOST_NUMBERS: u32 = 1 << 20;

/// The three packets that every stream of Vorbis begins with (Vorbis I, 4.2), after
/// they were checked. The comment in the second one is left out, because nobody reads it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct VorbisHead([Vec<u8>; 3]);

impl VorbisHead {
    /// From the `CodecPrivate` of a WebM file. It says first how many packets follow
    /// another one, and how long all but the last are.
    pub(crate) fn read(private: &[u8]) -> Option<Self> {
        let mut rest = private.strip_prefix(&[2])?;
        let first = laced_size(&mut rest)?;
        let second = laced_size(&mut rest)?;
        let (about, rest) = rest.split_at_checked(first)?;
        let (comment, setup) = rest.split_at_checked(second)?;
        for (kind, packet) in [(1, about), (3, comment), (5, setup)] {
            packet.strip_prefix(&[kind])?.strip_prefix(b"vorbis")?;
        }
        let numbers = numbers_in_books(&setup[7..])?;
        let no_comment = b"\x03vorbis\0\0\0\0\0\0\0\0\x01";
        let head = Self([about, no_comment, setup].map(<[u8]>::to_vec));
        let sane = numbers <= MOST_NUMBERS
            && about.len() == 30
            && about[7..11] == [0; 4]
            && (1..=8).contains(&head.channels())
            && (8_000..=192_000).contains(&head.rate());
        sane.then_some(head)
    }

    pub(crate) fn packets(&self) -> &[Vec<u8>; 3] {
        &self.0
    }

    pub(crate) fn channels(&self) -> u8 {
        self.0[0][11]
    }

    pub(crate) fn rate(&self) -> u32 {
        let rate = self.0[0][12..16].iter().rev();
        rate.fold(0, |all, byte| all << 8 | u32::from(*byte))
    }
}

/// How many numbers all codebooks have together. They come first in the last packet.
fn numbers_in_books(setup: &[u8]) -> Option<u32> {
    let mut bits = Bits {
        bytes: setup,
        at: 0,
    };
    let books = bits.read(8)? + 1;
    (0..books).try_fold(0_u32, |all, _| {
        Some(all.saturating_add(numbers_in_book(&mut bits)?))
    })
}

/// Reads one codebook (3.2.1), and returns how many entries it has times how many numbers each
/// one stands for.
fn numbers_in_book(bits: &mut Bits) -> Option<u32> {
    const MARK: u32 = 0x56_4342;
    let is_book = bits.read(24)? == MARK;
    let (each, entries) = (bits.read(16)?, bits.read(24)?);
    if !is_book || each == 0 || entries > MOST_ENTRIES {
        return None;
    }
    let in_order = bits.read(1)? == 1;
    if in_order {
        bits.read(5)?;
        // How many have a code of the same length. The longest has 32 bits.
        let left = (0..32).try_fold(entries, |left: u32, _| {
            left.checked_sub(bits.read(u32::BITS - left.leading_zeros())?)
        })?;
        if left > 0 {
            return None;
        }
    } else {
        let some_are_missing = bits.read(1)? == 1;
        for _ in 0..entries {
            if !some_are_missing || bits.read(1)? == 1 {
                bits.read(5)?;
            }
        }
    }
    let numbers = each * entries;
    let kind = bits.read(4)?;
    if kind == 0 {
        return Some(numbers);
    }
    let listed = match kind {
        // Each number is one of so few that all their combinations are the entries.
        1 => (1..=entries)
            .take_while(|few| few.checked_pow(each).is_some_and(|all| all <= entries))
            .count(),
        2 => numbers as usize,
        _ => return None,
    };
    bits.read(32)?;
    bits.read(32)?;
    let width = bits.read(4)? + 1;
    bits.read(1)?;
    bits.at += listed * width as usize;
    Some(numbers)
}

/// Reads bits from the lowest to the highest one of each byte.
struct Bits<'a> {
    bytes: &'a [u8],
    at: usize,
}

impl Bits<'_> {
    /// Up to 32 bits as a number.
    fn read(&mut self, count: u32) -> Option<u32> {
        let (byte, bit) = (self.at / 8, self.at % 8);
        self.at += count as usize;
        if self.at > self.bytes.len() * 8 {
            return None;
        }
        let near = self.bytes[byte..].iter().take(5).rev();
        let near = near.fold(0, |all, byte| all << 8 | u64::from(*byte));
        Some((near >> bit & ((1 << count) - 1)) as u32)
    }
}

/// Takes a size from the front, as Xiph writes them: 255 means that more follows.
pub(super) fn laced_size(rest: &mut &[u8]) -> Option<usize> {
    let full = rest.iter().take_while(|byte| **byte == 255).count();
    let last = *rest.get(full)?;
    *rest = &rest[full + 1..];
    Some(full * 255 + usize::from(last))
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;

    /// Numbers with so many bits each, one after the other.
    type Fields = Vec<(u32, u32)>;

    fn front(channels: u8, rate: u32, setup: &[u8]) -> Vec<u8> {
        let mut about = b"\x01vorbis\0\0\0\0".to_vec();
        about.push(channels);
        about.extend(rate.to_le_bytes());
        about.extend([0; 12]);
        about.extend([0xB8, 1]);
        let comment = [&b"\x03vorbis"[..], &[0; 300]].concat();
        let sizes = [2, about.len() as u8, 255, (comment.len() - 255) as u8];
        [&sizes, &about[..], &comment, setup].concat()
    }

    /// The last packet with these codebooks. What a decoder needs behind them is missing, but
    /// nobody else can tell.
    fn setup(books: &[Fields]) -> Vec<u8> {
        let count = (books.len() as u32 - 1, 8);
        let bits = [count].into_iter().chain(books.concat());
        let bits = bits.flat_map(|(value, count)| (0..count).map(move |bit| value >> bit & 1));
        let bits: Vec<_> = bits.collect();
        let bytes = bits.chunks(8).map(|bits| {
            let bits = bits.iter().rev();
            bits.fold(0, |byte, bit| byte << 1 | *bit as u8)
        });
        b"\x05vorbis".iter().copied().chain(bytes).collect()
    }

    /// A codebook with so many entries for so many numbers each, up to the lengths of its codes.
    fn begin(each: u32, entries: u32) -> Fields {
        vec![(0x56_4342, 24), (each, 16), (entries, 24)]
    }

    /// All codes have this length.
    fn full(each: u32, length: u32) -> Fields {
        let entries = 1 << length;
        let codes = [(1, 1), (length - 1, 5), (entries, length + 1), (0, 4)];
        [&begin(each, entries)[..], &codes].concat()
    }

    pub(crate) fn private(channels: u8, rate: u32) -> Vec<u8> {
        front(channels, rate, &setup(&[full(1, 1)]))
    }

    fn with_books(books: &[Fields]) -> bool {
        VorbisHead::read(&front(2, 48_000, &setup(books))).is_some()
    }

    #[test]
    fn a_header_is_taken_apart_into_its_packets() {
        let head = VorbisHead::read(&private(2, 44_100)).unwrap();
        assert_eq!((head.channels(), head.rate()), (2, 44_100));
        let [about, comment, last] = head.packets();
        assert_eq!((about.len(), comment.len()), (30, 16));
        assert_eq!(*last, setup(&[full(1, 1)]));
    }

    #[test]
    fn codebooks_of_every_kind_are_read() {
        // What each combination of numbers stands for: the least, a step, and how many bits.
        let list = |kind, width: u32, count| {
            let front = [(kind, 4), (7, 32), (7, 32), (width - 1, 4), (0, 1)];
            [&front[..], &vec![(1, width); count]].concat()
        };
        // One code is short, none has the next length, and two are longer.
        let short_and_long = [(1, 1), (0, 5), (1, 2), (0, 2), (2, 2)];
        let each_one = [&[(0, 1), (0, 1)][..], &[(3, 5); 10]].concat();
        let some = [&[(0, 1), (1, 1)][..], &[(0, 1), (1, 1), (4, 5)].repeat(5)].concat();
        for book in [
            [&begin(4, 3)[..], &short_and_long, &[(0, 4)]].concat(),
            // Three to the power of two are the first nine of these entries.
            [&begin(2, 10)[..], &each_one, &list(1, 7, 3)].concat(),
            [&begin(2, 10)[..], &some, &list(2, 16, 20)].concat(),
        ] {
            // The next one is only found if this one was read to its end.
            assert!(with_books(&[book.clone(), full(1, 1)]), "{book:?}");
            let mut longer = book.clone();
            longer.push((0, 1));
            assert!(!with_books(&[longer, full(1, 1)]), "{book:?}");
        }
        let unknown = [&begin(2, 10)[..], &each_one, &list(3, 7, 3)].concat();
        assert!(!with_books(&[unknown]));
    }

    #[test]
    fn a_decoder_never_makes_tables_without_limit() {
        assert!(with_books(&[full(1, 15)]));
        assert!(!with_books(&[full(1, 16)]));
        assert!(!with_books(&[full(1, 23)]));
        assert!(with_books(&[full(32, 15)]));
        assert!(!with_books(&[full(33, 15)]));
        assert!(!with_books(&vec![full(1, 15); 33]));
        assert!(!with_books(&[full(0, 1)]));
        // Codes that are longer than any.
        let endless = [&begin(1, 9)[..], &[(1, 1), (0, 5)], &[(0, 4); 1_000]].concat();
        assert!(!with_books(&[endless]));
    }

    #[test]
    fn a_header_that_a_decoder_could_trip_over_is_none() {
        assert!(VorbisHead::read(&private(0, 48_000)).is_none());
        assert!(VorbisHead::read(&private(9, 48_000)).is_none());
        assert!(VorbisHead::read(&private(2, 0)).is_none());
        assert!(VorbisHead::read(&private(2, u32::MAX)).is_none());
        let whole = private(2, 48_000);
        for length in 0..whole.len() {
            assert!(VorbisHead::read(&whole[..length]).is_none(), "{length}");
        }
        for at in [0, 1, 2, 3, 4, 10, 11, 34, 341] {
            let mut damaged = whole.clone();
            damaged[at] ^= 0x40;
            assert!(VorbisHead::read(&damaged).is_none(), "{at}");
        }
    }
}
