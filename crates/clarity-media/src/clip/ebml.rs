//! The words of WebM: which number means what, and how elements are read and written.
//! WebM is a part of Matroska (RFC 9559), which is made of EBML (RFC 8794).
use std::{cell::Cell, iter, ops::Range};

/// The names are those of RFC 9559.
pub(super) mod id {
    pub const EBML: u32 = 0x1A45_DFA3;
    pub const DOC_TYPE: u32 = 0x4282;
    pub const DOC_TYPE_VERSION: u32 = 0x4287;
    pub const DOC_TYPE_READ_VERSION: u32 = 0x4285;
    pub const SEGMENT: u32 = 0x1853_8067;
    pub const SEEK_HEAD: u32 = 0x114D_9B74;
    pub const SEEK: u32 = 0x4DBB;
    pub const SEEK_ID: u32 = 0x53AB;
    pub const SEEK_POSITION: u32 = 0x53AC;
    pub const INFO: u32 = 0x1549_A966;
    pub const TIMESTAMP_SCALE: u32 = 0x2A_D7B1;
    pub const DURATION: u32 = 0x4489;
    pub const MUXING_APP: u32 = 0x4D80;
    pub const WRITING_APP: u32 = 0x5741;
    pub const TRACKS: u32 = 0x1654_AE6B;
    pub const TRACK_ENTRY: u32 = 0xAE;
    pub const TRACK_NUMBER: u32 = 0xD7;
    pub const TRACK_UID: u32 = 0x73C5;
    pub const TRACK_TYPE: u32 = 0x83;
    pub const FLAG_ENABLED: u32 = 0xB9;
    pub const FLAG_LACING: u32 = 0x9C;
    pub const DEFAULT_DURATION: u32 = 0x23_E383;
    pub const LANGUAGE: u32 = 0x22_B59C;
    pub const CODEC_ID: u32 = 0x86;
    pub const CODEC_PRIVATE: u32 = 0x63A2;
    pub const CODEC_DELAY: u32 = 0x56AA;
    pub const SEEK_PRE_ROLL: u32 = 0x56BB;
    pub const CONTENT_ENCODINGS: u32 = 0x6D80;
    pub const VIDEO: u32 = 0xE0;
    pub const PIXEL_WIDTH: u32 = 0xB0;
    pub const PIXEL_HEIGHT: u32 = 0xBA;
    pub const DISPLAY_WIDTH: u32 = 0x54B0;
    pub const DISPLAY_HEIGHT: u32 = 0x54BA;
    pub const DISPLAY_UNIT: u32 = 0x54B2;
    pub const COLOUR: u32 = 0x55B0;
    pub const MATRIX_COEFFICIENTS: u32 = 0x55B1;
    pub const RANGE: u32 = 0x55B9;
    pub const TRANSFER_CHARACTERISTICS: u32 = 0x55BA;
    pub const PRIMARIES: u32 = 0x55BB;
    pub const AUDIO: u32 = 0xE1;
    pub const SAMPLING_FREQUENCY: u32 = 0xB5;
    pub const CHANNELS: u32 = 0x9F;
    pub const CLUSTER: u32 = 0x1F43_B675;
    pub const TIMESTAMP: u32 = 0xE7;
    pub const SIMPLE_BLOCK: u32 = 0xA3;
    pub const BLOCK_GROUP: u32 = 0xA0;
    pub const BLOCK: u32 = 0xA1;
    pub const BLOCK_DURATION: u32 = 0x9B;
    pub const DISCARD_PADDING: u32 = 0x75A2;
    pub const CUES: u32 = 0x1C53_BB6B;
    pub const CUE_POINT: u32 = 0xBB;
    pub const CUE_TIME: u32 = 0xB3;
    pub const CUE_TRACK_POSITIONS: u32 = 0xB7;
    pub const CUE_TRACK: u32 = 0xF7;
    pub const CUE_CLUSTER_POSITION: u32 = 0xF1;
    pub const TAGS: u32 = 0x1254_C367;
    pub const CHAPTERS: u32 = 0x1043_A770;
    pub const ATTACHMENTS: u32 = 0x1941_A469;
}

pub(super) const TYPE_VIDEO: u32 = 1;
pub(super) const TYPE_AUDIO: u32 = 2;

/// The number of an element. Its first bits say how long it is.
pub(super) fn put_id(file: &mut Vec<u8>, id: u32) {
    let zeros = (id.leading_zeros() / 8) as usize;
    file.extend(&id.to_be_bytes()[zeros..]);
}

/// A size in as few bytes as it needs.
pub(super) fn put_size(file: &mut Vec<u8>, size: usize) {
    put_wide_size(file, size, size_width(size));
}

pub(super) fn size_width(size: usize) -> u32 {
    // All bits set would mean that the size is unknown.
    (usize::BITS - (size + 1).leading_zeros()).div_ceil(7)
}

/// A size in exactly this many bytes, which have to be enough.
pub(super) fn put_wide_size(file: &mut Vec<u8>, size: usize, width: u32) {
    let marked = size as u64 | 1 << (7 * width);
    file.extend(&marked.to_be_bytes()[8 - width as usize..]);
}

pub(super) fn element(id: u32, content: impl AsRef<[u8]>) -> Vec<u8> {
    let content = content.as_ref();
    let mut whole = Vec::with_capacity(content.len() + 12);
    put_id(&mut whole, id);
    put_size(&mut whole, content.len());
    whole.extend(content);
    whole
}

/// An element that is made of others.
pub(super) fn parent(id: u32, children: impl IntoIterator<Item = Vec<u8>>) -> Vec<u8> {
    let content: Vec<u8> = children.into_iter().flatten().collect();
    element(id, content)
}

/// Always the same length, so what follows it has a place before the number is
/// known.
pub(super) fn number(id: u32, value: u32) -> Vec<u8> {
    element(id, value.to_be_bytes())
}

/// Reads elements from a file that nobody can trust, and only so many of them.
pub(super) struct Reader<'a> {
    pub file: &'a [u8],
    left: Cell<u32>,
}

/// A part of a file. Its number says what it is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Element {
    pub id: u32,
    /// Where its content is.
    pub place: Range<usize>,
    pub size: Size,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Size {
    Whole,
    /// What it is in ends earlier.
    CutOff,
    /// It was not known yet when the file was written. The element ends with what it
    /// is in, or earlier.
    Open,
}

impl<'a> Reader<'a> {
    pub fn new(file: &'a [u8], most: u32) -> Self {
        let left = Cell::new(most);
        Self { file, left }
    }

    /// From then on every part seems to be at its end.
    pub fn is_used_up(&self) -> bool {
        self.left.get() == 0
    }

    /// The first element here. None at the end, and where no element can begin.
    pub fn element(&self, place: Range<usize>) -> Option<Element> {
        self.left.set(self.left.get().checked_sub(1)?);
        let bytes = self.file.get(place.clone())?;
        // The number keeps the bits that say how long it is.
        let width = bytes.first()?.leading_zeros() as usize + 1;
        let id = bytes.get(..width).filter(|_| width <= 4)?;
        let id = id.iter().fold(0, |id, byte| id << 8 | u32::from(*byte));
        let (size, wide) = read_size(&bytes[width..])?;
        let start = place.start + width + wide;
        let room = place.end - start;
        let (size, length) = if size == (1 << (7 * wide)) - 1 {
            (Size::Open, room)
        } else if size <= room as u64 {
            (Size::Whole, size as usize)
        } else {
            (Size::CutOff, room)
        };
        let can_be_open = matches!(id, id::SEGMENT | id::CLUSTER);
        (size != Size::Open || can_be_open).then(|| Element {
            id,
            place: start..start + length,
            size,
        })
    }

    /// All elements here, up to the first place where none can begin.
    pub fn children(&self, place: &Range<usize>) -> impl Iterator<Item = Element> {
        let Range { mut start, end } = *place;
        iter::from_fn(move || {
            let child = self.element(start..end)?;
            start = child.place.end;
            Some(child)
        })
    }

    pub fn child(&self, place: &Range<usize>, id: u32) -> Option<Range<usize>> {
        let mut children = self.children(place);
        children
            .find(|child| child.id == id)
            .map(|child| child.place)
    }

    /// The bytes of a child. None at all if there is no such child.
    pub fn bytes(&self, place: &Range<usize>, id: u32) -> &'a [u8] {
        self.child(place, id).map_or(&[], |place| &self.file[place])
    }

    /// A text can be filled up with zeros.
    pub fn text(&self, place: &Range<usize>, id: u32) -> &'a [u8] {
        let bytes = self.bytes(place, id);
        let length = bytes.iter().position(|byte| *byte == 0);
        &bytes[..length.unwrap_or(bytes.len())]
    }

    pub fn number(&self, place: &Range<usize>, id: u32) -> Option<u64> {
        self.child(place, id).and_then(|place| self.value(place))
    }

    pub fn value(&self, place: Range<usize>) -> Option<u64> {
        let bytes = Some(&self.file[place]).filter(|bytes| bytes.len() <= 8)?;
        Some(
            bytes
                .iter()
                .fold(0, |all, byte| all << 8 | u64::from(*byte)),
        )
    }
}

/// A number that says first how many bytes it has, and how many those are.
pub(super) fn read_size(bytes: &[u8]) -> Option<(u64, usize)> {
    let width = bytes.first()?.leading_zeros() as usize + 1;
    let bytes = bytes.get(..width).filter(|_| width <= 8)?;
    let all = bytes
        .iter()
        .fold(0, |all, byte| all << 8 | u64::from(*byte));
    Some((all & ((1 << (7 * width)) - 1), width))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sizes_take_as_few_bytes_as_they_can_and_never_look_unknown() {
        let written = |size| {
            let mut file = Vec::new();
            put_size(&mut file, size);
            file
        };
        assert_eq!(written(0), [0x80]);
        assert_eq!(written(126), [0xFE]);
        // One byte with all bits set would be an unknown size.
        assert_eq!(written(127), [0x40, 0x7F]);
        assert_eq!(written(16_382), [0x7F, 0xFE]);
        assert_eq!(written(16_383), [0x20, 0x3F, 0xFF]);
        assert_eq!(written(50 << 20), [0x13, 0x20, 0, 0]);
        let mut wide = Vec::new();
        put_wide_size(&mut wide, 5, 8);
        assert_eq!(wide, [1, 0, 0, 0, 0, 0, 0, 5]);
    }

    #[test]
    fn elements_begin_with_their_number_and_size() {
        assert_eq!(element(id::VIDEO, [7]), [0xE0, 0x81, 7]);
        assert_eq!(number(id::DURATION, 1), [0x44, 0x89, 0x84, 0, 0, 0, 1]);
        let whole = parent(
            id::SEGMENT,
            [element(id::AUDIO, []), element(id::VIDEO, [])],
        );
        assert_eq!(
            whole,
            [0x18, 0x53, 0x80, 0x67, 0x84, 0xE1, 0x80, 0xE0, 0x80]
        );
    }
}
