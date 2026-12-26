//! What the front of a picture says: whether decoding can begin with it, and how
//! large it is.
//!
//! A decoder takes as much memory as a frame asks for, and one of a few bytes can
//! ask for gigabytes. Other values end the whole program. So nothing goes to a
//! decoder before it was looked at here, from a file and from somebody who shares
//! their screen right now.

/// How large a picture may be.
#[derive(Clone, Copy)]
struct Limit {
    side: u32,
    points: u32,
}

impl Limit {
    /// Enough for a screen with 5K.
    const FILE: Self = Self {
        side: 8_192,
        points: 4_096 * 4_096,
    };
    /// Enough for one with 8K. Clarity asks a browser for less than that, but not every one
    /// makes its picture smaller.
    const LIVE: Self = Self {
        side: 8_192,
        points: 8_192 * 4_320,
    };

    fn fits(self, width: u32, height: u32) -> bool {
        let sides = 1..=self.side;
        sides.contains(&width) && sides.contains(&height) && width * height <= self.points
    }

    fn key(self, width: u32, height: u32) -> Option<Frame> {
        self.fits(width, height)
            .then_some(Frame::Key(width, height))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PictureCodec {
    Vp8,
    Vp9,
    Av1,
}

impl PictureCodec {
    /// What has to follow a packet, so that a decoder sees no more of it than [`Frames`] did. The
    /// one for VP9 takes what is left behind a frame for the next one, unless an index says how
    /// long the frame is.
    pub(super) fn seal(self, packet: &[u8]) -> Option<[u8; 6]> {
        const ONE_FRAME: u8 = 0b1101_1000;
        let open = self == Self::Vp9 && vp9_index(packet).is_none();
        let [a, b, c, d] = u32::try_from(packet.len()).ok()?.to_le_bytes();
        open.then_some([ONE_FRAME, a, b, c, d, ONE_FRAME])
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Frame {
    /// Decoding can begin here, with a picture of this width and height.
    Key(u32, u32),
    /// It needs what came before it.
    Change,
}

/// Looks at every packet of a track, in their order.
pub(crate) struct Frames {
    pub(super) codec: PictureCodec,
    limit: Limit,
    /// AV1 says once what is the same for many frames.
    sequence: Option<Sequence>,
    /// Everything is there that a change could need.
    complete: bool,
}

impl Frames {
    pub(super) fn new(codec: PictureCodec) -> Self {
        Self {
            codec,
            limit: Limit::FILE,
            sequence: None,
            complete: false,
        }
    }

    /// For a stream that somebody sends right now.
    pub(crate) fn live(codec: PictureCodec) -> Self {
        Self {
            limit: Limit::LIVE,
            ..Self::new(codec)
        }
    }

    /// Whether a decoder may see this packet of a live stream. There, one without a picture is
    /// nothing unusual, and somebody else watches over those that are missing.
    pub(crate) fn is_harmless(&mut self, packet: &[u8]) -> bool {
        packet.is_empty() || self.read(packet).is_some()
    }

    /// None for a packet that no decoder should see. Without it the changes after it
    /// make no sense either.
    pub(super) fn look(&mut self, packet: &[u8]) -> Option<Frame> {
        // Some encoders write nothing at all for a picture that did not change.
        if packet.is_empty() {
            return None;
        }
        let frame = self.read(packet).flatten();
        self.complete = match frame {
            Some(Frame::Key(..)) => true,
            Some(Frame::Change) => self.complete,
            None => false,
        };
        frame.filter(|_| self.complete)
    }

    /// The first frame of a packet that has any. None for a packet that would harm.
    fn read(&mut self, packet: &[u8]) -> Option<Option<Frame>> {
        match self.codec {
            PictureCodec::Vp8 => vp8(packet, self.limit).map(Some),
            PictureCodec::Vp9 => vp9(packet, self.limit).map(Some),
            PictureCodec::Av1 => self.av1(packet),
        }
    }
}

/// Whether a file may have pictures of this size.
pub(super) fn fits(width: u32, height: u32) -> bool {
    Limit::FILE.fits(width, height)
}

/// RFC 6386, 9.1.
fn vp8(packet: &[u8], limit: Limit) -> Option<Frame> {
    if packet.first()? & 1 != 0 {
        return Some(Frame::Change);
    }
    let &[_, _, _, 0x9D, 0x01, 0x2A, a, b, c, d, ..] = packet else {
        return None;
    };
    // The other two bits only ask to scale the picture.
    let side = |low, high| u32::from(u16::from_le_bytes([low, high]) & 0x3FFF);
    limit.key(side(a, b), side(c, d))
}

/// A packet can have several frames. Its end then says how long each one is. All
/// but the last one are only there for others to refer to.
fn vp9(packet: &[u8], limit: Limit) -> Option<Frame> {
    let Some(sizes) = vp9_index(packet) else {
        return vp9_frame(packet, limit);
    };
    let mut rest = packet;
    let mut first = None;
    for size in sizes {
        let frame;
        (frame, rest) = rest.split_at_checked(size)?;
        let frame = vp9_frame(frame, limit)?;
        first.get_or_insert(frame);
    }
    first
}

/// The sizes of the frames in a packet with an index (VP9 specification, annex B).
fn vp9_index(packet: &[u8]) -> Option<impl Iterator<Item = usize>> {
    let marker = *packet.last()?;
    let (count, width) = (marker & 7, usize::from(marker >> 3 & 3) + 1);
    let length = 2 + width * (usize::from(count) + 1);
    let index = packet.len().checked_sub(length).map(|at| &packet[at..])?;
    let sizes = index[1..length - 1].chunks_exact(width);
    let size = |bytes: &[u8]| {
        bytes
            .iter()
            .rev()
            .fold(0, |all, b| all << 8 | usize::from(*b))
    };
    (marker >> 5 == 0b110 && index[0] == marker).then(|| sizes.map(size))
}

/// VP9 specification, 6.2.
fn vp9_frame(frame: &[u8], limit: Limit) -> Option<Frame> {
    const SYNC: u32 = 0x49_8342;
    let bits = &mut Bits::new(frame);
    if bits.read(2)? != 0b10 {
        return None;
    }
    let profile = bits.read(1)? | bits.read(1)? << 1;
    if profile == 3 && bits.flag()? {
        return None;
    }
    let shows_another = bits.flag()?;
    if shows_another {
        return Some(Frame::Change);
    }
    let is_key = !bits.flag()?;
    let shown = bits.flag()?;
    let resilient = bits.flag()?;
    if is_key {
        if bits.read(24)? != SYNC {
            return None;
        }
        vp9_colors(bits, profile)?;
        let (width, height) = vp9_size(bits)?;
        return limit.key(width, height);
    }
    let intra = !shown && bits.flag()?;
    if !resilient {
        bits.read(2)?;
    }
    let mut says_size = intra;
    if intra {
        if bits.read(24)? != SYNC {
            return None;
        }
        if profile > 0 {
            vp9_colors(bits, profile)?;
        }
        bits.read(8)?;
    } else {
        // Which frames it refers to. It can have the size of one of them.
        bits.read(8 + 3 * 4)?;
        says_size = !(bits.flag()? || bits.flag()? || bits.flag()?);
    }
    if says_size {
        let (width, height) = vp9_size(bits)?;
        limit.key(width, height)?;
    }
    Some(Frame::Change)
}

fn vp9_size(bits: &mut Bits) -> Option<(u32, u32)> {
    Some((bits.read(16)? + 1, bits.read(16)? + 1))
}

fn vp9_colors(bits: &mut Bits, profile: u32) -> Option<()> {
    const RGB: u32 = 7;
    if profile >= 2 {
        bits.read(1)?;
    }
    let subsampled = profile & 1 == 1;
    if bits.read(3)? != RGB {
        bits.read(1)?;
        if subsampled {
            bits.read(3)?;
        }
    } else if subsampled {
        bits.read(1)?;
    }
    Some(())
}

/// The part of a sequence header that it takes to find the size of a frame.
struct Sequence {
    size: (u32, u32),
    /// Whether a frame may have a size of its own. That has as many bits as the one for all.
    own_sizes: bool,
    still: bool,
    /// How long a time is that every shown frame begins with.
    time: Option<u32>,
    /// How long the number of a frame is.
    id: Option<u32>,
    screen_content: Choice,
    whole_motion: Choice,
}

/// Something that is decided for all frames, or by each one.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Choice {
    Always(bool),
    PerFrame,
}

impl Choice {
    fn read(bits: &mut Bits) -> Option<Self> {
        Some(match bits.flag()? {
            true => Self::PerFrame,
            false => Self::Always(bits.flag()?),
        })
    }

    fn made(self, bits: &mut Bits) -> Option<bool> {
        match self {
            Self::Always(choice) => Some(choice),
            Self::PerFrame => bits.flag(),
        }
    }
}

impl Frames {
    /// The chapters are those of the AV1 specification.
    fn av1(&mut self, packet: &[u8]) -> Option<Option<Frame>> {
        const SEQUENCE: u8 = 1;
        const FRAME_HEADER: u8 = 3;
        const FRAME: u8 = 6;
        let mut rest = packet;
        let mut first = None;
        let mut says_what_it_is = false;
        while let Some((&head, mut after)) = rest.split_first() {
            // 5.3.2: more about layers can follow, and then the size.
            if head & 0b100 != 0 {
                after = after.split_first()?.1;
            }
            let content;
            (content, rest) = if head & 0b10 != 0 {
                let (size, width) = av1_size(after)?;
                after[width..].split_at_checked(size)?
            } else {
                (after, &[][..])
            };
            match head >> 3 & 0b1111 {
                SEQUENCE => {
                    self.sequence = Some(Sequence::read(content, self.limit)?);
                    says_what_it_is = true;
                }
                FRAME | FRAME_HEADER => {
                    let frame = self.sequence.as_ref()?.frame(content)?;
                    first.get_or_insert(if says_what_it_is {
                        frame
                    } else {
                        Frame::Change
                    });
                }
                _ => {}
            }
        }
        Some(first)
    }
}

/// 4.10.5.
fn av1_size(bytes: &[u8]) -> Option<(usize, usize)> {
    let mut size = 0;
    for (index, byte) in bytes.iter().enumerate().take(8) {
        size |= u64::from(byte & 0x7F) << (7 * index);
        if byte & 0x80 == 0 {
            return Some((usize::try_from(size).ok()?, index + 1));
        }
    }
    None
}

impl Sequence {
    /// 5.5.
    fn read(content: &[u8], limit: Limit) -> Option<Self> {
        let bits = &mut Bits::new(content);
        let profile = bits.read(3)?;
        let _still_picture = bits.flag()?;
        let still = bits.flag()?;
        let mut time = None;
        if still {
            let _level = bits.read(5)?;
        } else {
            time = Self::timing(bits)?;
        }
        let (width, height) = (bits.read(4)? + 1, bits.read(4)? + 1);
        let own_sizes = limit.fits(1 << width, 1 << height);
        let size = (bits.read(width)? + 1, bits.read(height)? + 1);
        limit.key(size.0, size.1)?;
        let mut id = None;
        if !still && bits.flag()? {
            id = Some(bits.read(4)? + bits.read(3)? + 3);
        }
        // How blocks are predicted.
        bits.read(3)?;
        let mut screen_content = Choice::PerFrame;
        let mut whole_motion = Choice::PerFrame;
        if !still {
            bits.read(4)?;
            let ordered = bits.flag()?;
            if ordered {
                bits.read(2)?;
            }
            screen_content = Choice::read(bits)?;
            if screen_content != Choice::Always(false) {
                whole_motion = Choice::read(bits)?;
            }
            if ordered {
                bits.read(3)?;
            }
        }
        bits.read(3)?;
        Self::colors(bits, profile)?;
        Some(Self {
            size,
            own_sizes,
            still,
            time,
            id,
            screen_content,
            whole_motion,
        })
    }

    /// What is said about time and layers. Returns how long the time of a frame is,
    /// if frames have one.
    fn timing(bits: &mut Bits) -> Option<Option<u32>> {
        // How long the delays are, and the time.
        let mut model = None;
        let mut steady = false;
        if bits.flag()? {
            bits.read(32)?;
            bits.read(32)?;
            steady = bits.flag()?;
            if steady {
                bits.skip_long_number()?;
            }
            if bits.flag()? {
                let delay = bits.read(5)? + 1;
                bits.read(32)?;
                bits.read(5)?;
                model = Some((delay, bits.read(5)? + 1));
            }
        }
        let display_delay = bits.flag()?;
        for _ in 0..=bits.read(5)? {
            bits.read(12)?;
            let level = bits.read(5)?;
            if level > 7 {
                bits.read(1)?;
            }
            if let Some((delay, _)) = model
                && bits.flag()?
            {
                bits.read(delay)?;
                bits.read(delay)?;
                bits.read(1)?;
            }
            if display_delay && bits.flag()? {
                bits.read(4)?;
            }
        }
        Some(model.filter(|_| !steady).map(|(_, time)| time))
    }

    /// 5.5.2. None for values that do not exist. `dav1ddec` ends the whole program when it sees
    /// one of these.
    fn colors(bits: &mut Bits, profile: u32) -> Option<()> {
        let deep = bits.flag()?;
        let deepest = profile == 2 && deep && bits.flag()?;
        let gray = profile != 1 && bits.flag()?;
        let mut rgb = false;
        if bits.flag()? {
            let [primaries, transfer, matrix] = [bits.read(8)?, bits.read(8)?, bits.read(8)?];
            if matches!(primaries, 0 | 3 | 13..=21) || matches!(transfer, 0 | 3) || matrix == 3 {
                return None;
            }
            rgb = (primaries, transfer, matrix) == (1, 13, 0);
        }
        if gray || rgb {
            return Some(());
        }
        bits.read(1)?;
        // Then it says where the colors are between the pixels.
        let has_half_the_lines = match profile {
            0 => true,
            _ => deepest && bits.flag()? && bits.flag()?,
        };
        (!has_half_the_lines || bits.read(2)? != 3).then_some(())
    }

    /// 5.9.2, as far as the flag that a frame has a size of its own.
    fn frame(&self, content: &[u8]) -> Option<Frame> {
        const KEY: u32 = 0;
        const SWITCH: u32 = 3;
        let bits = &mut Bits::new(content);
        let whole = Frame::Key(self.size.0, self.size.1);
        if self.still {
            return Some(whole);
        }
        let shows_another = bits.flag()?;
        if shows_another {
            return Some(Frame::Change);
        }
        let kind = bits.read(2)?;
        let shown = bits.flag()?;
        if shown {
            bits.read(self.time.unwrap_or(0))?;
        } else {
            bits.read(1)?;
        }
        let begins = kind == KEY && shown;
        if !begins && kind != SWITCH {
            bits.read(1)?;
        }
        bits.read(1)?;
        if self.screen_content.made(bits)? {
            self.whole_motion.made(bits)?;
        }
        bits.read(self.id.unwrap_or(0))?;
        let own_size = kind == SWITCH || bits.flag()?;
        if own_size && !self.own_sizes {
            return None;
        }
        Some(if begins { whole } else { Frame::Change })
    }
}

/// Reads bits from the highest to the lowest one of each byte.
struct Bits<'a> {
    bytes: &'a [u8],
    at: usize,
}

impl<'a> Bits<'a> {
    fn new(bytes: &'a [u8]) -> Self {
        Self { bytes, at: 0 }
    }

    /// Up to 32 bits as a number.
    fn read(&mut self, count: u32) -> Option<u32> {
        (0..count).try_fold(0, |number, _| Some(number << 1 | u32::from(self.flag()?)))
    }

    fn flag(&mut self) -> Option<bool> {
        let byte = self.bytes.get(self.at / 8)?;
        let bit = byte >> (7 - self.at % 8) & 1;
        self.at += 1;
        Some(bit == 1)
    }

    /// One that says first how long it is (AV1 specification, 4.10.3).
    fn skip_long_number(&mut self) -> Option<()> {
        let mut zeros = 0;
        while !self.flag()? {
            zeros += 1;
        }
        if zeros < 32 {
            self.read(zeros)?;
        }
        Some(())
    }
}

#[cfg(test)]
mod tests {
    use super::{Frame::*, PictureCodec::*, *};
    use crate::clip::{fixtures, webm};

    /// Packs numbers into bytes, each with so many bits.
    fn pack(fields: &[(u32, u32)]) -> Vec<u8> {
        let bits = fields.iter().flat_map(|&(value, count)| {
            let bit = move |place| (value >> place & 1) as u8;
            (0..count).rev().map(bit)
        });
        let bits: Vec<_> = bits.collect();
        let byte = |bits: &[u8]| {
            let ones = bits.iter().enumerate();
            ones.fold(0, |byte, (place, bit)| byte | bit << (7 - place))
        };
        bits.chunks(8).map(byte).collect()
    }

    /// What is said about each of these packets, one after the other.
    fn look(codec: PictureCodec, packets: &[&[u8]]) -> Vec<Option<Frame>> {
        let mut frames = Frames::new(codec);
        packets.iter().map(|packet| frames.look(packet)).collect()
    }

    fn first(codec: PictureCodec, packet: &[u8]) -> Option<Frame> {
        look(codec, &[packet])[0]
    }

    #[test]
    fn the_size_of_a_picture_is_followed_when_it_changes() {
        for name in [
            "chromium-resized-vp9",
            "chromium-resized-av1",
            "firefox-resized",
        ] {
            let file = fixtures::file(name);
            let track = webm::read(file).unwrap().picture.unwrap();
            let mut frames = Frames::new(track.codec);
            let looks = track
                .index
                .iter()
                .map(|entry| frames.look(&file[entry.place()]));
            let keys: Vec<_> = looks.flatten().filter(|frame| *frame != Change).collect();
            assert_eq!(keys, [Key(160, 90), Key(96, 160)], "{name}");
        }
    }

    #[test]
    fn no_decoder_gets_a_change_without_what_it_changes() {
        let key: &[u8] = &[0x10, 0, 0, 0x9D, 1, 0x2A, 64, 0, 36, 0];
        let change: &[u8] = &[0x11];
        let damaged: &[u8] = &[0x10, 0, 0, 0x9D, 1, 0x2B, 64, 0, 36, 0];
        let seen = look(
            Vp8,
            &[change, key, change, &[], change, damaged, change, key],
        );
        let (key, change) = (Some(Key(64, 36)), Some(Change));
        // An encoder that writes nothing says that nothing changed.
        assert_eq!(seen, [None, key, change, None, change, None, None, key]);
    }

    #[test]
    fn a_picture_in_vp8_is_as_large_as_it_says() {
        let key = |width: u16, height: u16| {
            let [[a, b], [c, d]] = [width, height].map(u16::to_le_bytes);
            first(Vp8, &[0x10, 0, 0, 0x9D, 1, 0x2A, a, b, c, d])
        };
        assert_eq!(key(1920, 1080), Some(Key(1920, 1080)));
        // Two bits of each side are for something else.
        assert_eq!(key(0xC000 | 1920, 0x4000 | 1080), Some(Key(1920, 1080)));
        assert_eq!(key(0, 1080), None);
        assert_eq!(key(1920, 0), None);
        assert_eq!(key(8_193, 16), None);
        assert_eq!(key(4_096, 4_096), Some(Key(4_096, 4_096)));
        assert_eq!(key(4_096, 4_097), None);
        assert_eq!(first(Vp8, &[0x10, 0, 0, 0x9D, 1, 0x2A, 64, 0, 36]), None);
    }

    #[test]
    fn a_live_stream_may_have_larger_screens_and_packets_without_a_picture() {
        let live = |codec, packet: &[u8]| Frames::live(codec).is_harmless(packet);
        let between = part(2, &[]);
        assert!(live(Av1, &between) && live(Av1, &[]) && live(Vp8, &[]));
        assert_eq!(first(Av1, &between), None);
        // Of 6K and 8K.
        for (width, height) in [(6_016, 3_384), (7_680, 4_320)] {
            assert!(live(Vp9, &vp9_key_frame(width, height)));
            assert_eq!(first(Vp9, &vp9_key_frame(width, height)), None);
        }
        assert!(!live(Vp9, &vp9_key_frame(8_192, 4_321)));
        assert!(!live(Vp9, &vp9_key_frame(65_536, 65_536)));
    }

    const MARK: (u32, u32) = (0b10, 2);
    const SYNC: (u32, u32) = (0x49_8342, 24);

    fn sides(width: u32, height: u32) -> [(u32, u32); 2] {
        [(width - 1, 16), (height - 1, 16)]
    }

    fn vp9_key_frame(width: u32, height: u32) -> Vec<u8> {
        // Profile 0, not another one, a key frame, shown, and then the colors.
        let front = [MARK, (0b000_0010, 6), SYNC, (0, 4)];
        pack(&[&front[..], &sides(width, height)].concat())
    }

    /// Puts frames into one packet, as an encoder does with those that are not shown.
    fn together(frames: &[Vec<u8>]) -> Vec<u8> {
        let mark = 0b1100_1000 | (frames.len() - 1) as u8;
        let mut packet = frames.concat();
        packet.push(mark);
        for frame in frames {
            packet.extend((frame.len() as u16).to_le_bytes());
        }
        packet.push(mark);
        packet
    }

    #[test]
    fn a_decoder_finds_nothing_behind_a_frame_that_was_not_looked_at() {
        let frame = vp9_key_frame(64, 64);
        let sealed = [&frame[..], &Vp9.seal(&frame).unwrap()].concat();
        let sizes: Vec<_> = vp9_index(&sealed).unwrap().collect();
        assert_eq!(sizes, [frame.len()]);
        assert_eq!(first(Vp9, &sealed), Some(Key(64, 64)));
        assert_eq!(Vp9.seal(&sealed), None, "it has an index");
        assert_eq!((Vp8.seal(&frame), Av1.seal(&frame)), (None, None));
    }

    #[test]
    fn a_picture_in_vp9_is_as_large_as_it_says() {
        let key = |width, height| first(Vp9, &vp9_key_frame(width, height));
        assert_eq!(key(1920, 1080), Some(Key(1920, 1080)));
        assert_eq!(key(1, 8_192), Some(Key(1, 8_192)));
        assert_eq!(key(65_536, 65_536), None);
        assert_eq!(key(8_192, 8_192), None);
        let whole = vp9_key_frame(64, 64);
        for length in 1..whole.len() {
            assert_eq!(first(Vp9, &whole[..length]), None, "{length}");
        }
        let mut another_format = whole.clone();
        another_format[0] ^= 0x40;
        assert_eq!(first(Vp9, &another_format), None);
        // The other profiles say more about the colors. RGB is the seventh kind.
        let profiles: [&[(u32, u32)]; 5] = [
            &[(0b10, 2), (0b010, 4), SYNC, (1, 3), (0, 1), (0b110, 3)],
            &[(0b10, 2), (0b010, 4), SYNC, (7, 3), (0, 1)],
            &[(0b01, 2), (0b010, 4), SYNC, (1, 1), (1, 3), (0, 1)],
            &[(0b11, 2), (0, 1), (0b010, 4), SYNC, (0, 1), (7, 3), (0, 1)],
            &[
                (0b11, 2),
                (0, 1),
                (0b010, 4),
                SYNC,
                (0, 1),
                (2, 3),
                (0, 1),
                (0, 3),
            ],
        ];
        for profile in profiles {
            let fields = [&[MARK], profile, &sides(320, 200)].concat();
            assert_eq!(
                first(Vp9, &pack(&fields)),
                Some(Key(320, 200)),
                "{profile:?}"
            );
        }
    }

    #[test]
    fn every_frame_of_a_packet_in_vp9_is_looked_at() {
        let key = || vp9_key_frame(64, 64);
        // Not a key frame, shown, not resilient, no reset, three others to refer to.
        let front = [MARK, (0b000_0110, 6), (0, 2), (0, 8), (0, 12)];
        let same_size = pack(&[&front[..], &[(1, 1)]].concat());
        let own_size =
            |width, height| pack(&[&front[..], &[(0, 3)], &sides(width, height)].concat());
        // Not shown and made of itself alone, but others can still be needed.
        let hidden = |width, height| {
            let front = [MARK, (0b000_0100, 6), (1, 1), (0, 2), SYNC, (0, 8)];
            pack(&[&front[..], &sides(width, height)].concat())
        };
        let shown_before = pack(&[MARK, (0b001, 3), (0, 3)]);
        let after_key = |packet: &[u8]| look(Vp9, &[&key(), packet])[1];
        for fine in [
            &same_size,
            &own_size(32, 32),
            &hidden(32, 32),
            &shown_before,
        ] {
            assert_eq!(after_key(fine), Some(Change), "{fine:?}");
            assert_eq!(first(Vp9, fine), None, "nothing to begin with");
            let packet = together(&[hidden(64, 64), fine.clone()]);
            assert_eq!(after_key(&packet), Some(Change));
            let packet = together(&[key(), fine.clone()]);
            assert_eq!(first(Vp9, &packet), Some(Key(64, 64)));
        }
        for huge in [
            vp9_key_frame(65_536, 65_536),
            own_size(9_000, 9),
            hidden(5_000, 5_000),
        ] {
            assert_eq!(after_key(&huge), None, "{huge:?}");
            assert_eq!(first(Vp9, &together(&[key(), huge])), None);
        }
        let mut longer_than_the_packet = together(&[key(), same_size]);
        let at = longer_than_the_packet.len() - 2;
        longer_than_the_packet[at] = 1;
        assert_eq!(first(Vp9, &longer_than_the_packet), None);
    }

    /// The head of a stream in AV1, with so many bits for each side.
    fn av1_sequence(bits: u32, width: u32, height: u32, colors: &[(u32, u32)]) -> Vec<u8> {
        let about = [
            (0, 3),
            (0, 1),
            (0, 1),
            (0, 1),
            (0, 1),
            (0, 5),
            (0, 12),
            (8, 5),
            (0, 1),
        ];
        let size = [
            (bits - 1, 4),
            (bits - 1, 4),
            (width - 1, bits),
            (height - 1, bits),
        ];
        // No numbers of frames, and each frame says whether it has content of a screen.
        let tools = [
            (0, 1),
            (0, 3),
            (0, 4),
            (1, 1),
            (0, 2),
            (1, 1),
            (1, 1),
            (0, 6),
        ];
        part(1, &pack(&[&about[..], &size, &tools, colors].concat()))
    }

    /// A part of a packet, which says how long it is.
    fn part(kind: u8, content: &[u8]) -> Vec<u8> {
        assert!(content.len() < 128);
        [&[kind << 3 | 0b10, content.len() as u8][..], content].concat()
    }

    fn av1_frame(own_size: u32, kind: u32) -> Vec<u8> {
        let resilient: &[(u32, u32)] = if kind == 0 { &[] } else { &[(0, 1)] };
        let front = [(0, 1), (kind, 2), (1, 1)];
        // It has content of a screen and moves by whole points.
        let rest = [(0, 1), (1, 1), (1, 1), (own_size, 1), (0, 8)];
        part(6, &pack(&[&front[..], resilient, &rest].concat()))
    }

    #[test]
    fn a_picture_in_av1_is_as_large_as_its_sequence() {
        const KEY: u32 = 0;
        const BETWEEN: u32 = 1;
        const SWITCH: u32 = 3;
        let packet = |bits, width, height, frames: &[Vec<u8>]| {
            let divider = part(2, &[]);
            let sequence = av1_sequence(bits, width, height, &[(0, 10)]);
            [divider, sequence, frames.concat()].concat()
        };
        let key = packet(11, 1920, 1080, &[av1_frame(0, KEY)]);
        assert_eq!(first(Av1, &key), Some(Key(1920, 1080)));
        let between = av1_frame(0, BETWEEN);
        let shown_before = part(3, &[0x80]);
        // A key frame alone is not enough to begin with.
        let changes = [&between[..], &shown_before, &av1_frame(0, KEY)];
        for change in changes {
            assert_eq!(look(Av1, &[&key, change])[1], Some(Change));
            assert_eq!(first(Av1, change), None, "nothing says what it is");
        }
        let two = packet(16, 1920, 1080, &[av1_frame(0, KEY), between]);
        assert_eq!(first(Av1, &two), Some(Key(1920, 1080)));
        let huge = packet(16, 65_536, 65_536, &[av1_frame(0, KEY)]);
        assert_eq!(first(Av1, &huge), None);
        // One with a size of its own can be as large as its bits allow.
        for frames in [
            &[av1_frame(1, KEY)][..],
            &[av1_frame(0, KEY), av1_frame(1, BETWEEN)],
            &[av1_frame(0, KEY), av1_frame(0, SWITCH)],
        ] {
            let with = |bits| first(Av1, &packet(bits, 1920, 1080, frames));
            assert_eq!(with(12), Some(Key(1920, 1080)), "{frames:?}");
            assert_eq!(with(13), None, "{frames:?}");
        }
        for length in 1..key.len() - 1 {
            assert_eq!(first(Av1, &key[..length]), None, "{length}");
        }
        assert_eq!(first(Av1, &[0x32, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF]), None);
    }

    #[test]
    fn no_decoder_sees_colors_that_do_not_exist() {
        let with = |colors: &[(u32, u32)]| {
            let packet = [av1_sequence(8, 160, 90, colors), av1_frame(0, 0)].concat();
            first(Av1, &packet).is_some()
        };
        let described = |primaries, transfer, matrix| {
            let kind = [(primaries, 8), (transfer, 8), (matrix, 8)];
            with(&[&[(0, 2), (1, 1)][..], &kind, &[(0, 5)]].concat())
        };
        // The usual ones, those of HDR, and RGB.
        for [primaries, transfer, matrix] in [[1, 1, 1], [2, 2, 2], [9, 16, 9], [1, 13, 0]] {
            assert!(described(primaries, transfer, matrix), "{primaries}");
        }
        for primaries in [0, 3, 13, 21] {
            assert!(!described(primaries, 1, 1), "{primaries}");
        }
        for (transfer, matrix) in [(0, 1), (3, 1), (1, 3)] {
            assert!(!described(1, transfer, matrix), "{transfer}, {matrix}");
        }
        let between = |place| with(&[(0, 4), (place, 2), (0, 2)]);
        assert!(between(0) && between(1) && between(2) && !between(3));
        // Gray pictures have no colors that could be anywhere.
        assert!(with(&[(0b01, 2), (0, 1), (0b1111, 4)]));
    }
}
