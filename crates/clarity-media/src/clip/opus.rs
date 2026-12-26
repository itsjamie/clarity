//! What a file has to know about Opus.
use std::time::Duration;

/// The rate of every clock in Opus, whatever the sound was recorded with.
const RATE: u32 = 48_000;

/// The header of a stream of Opus (RFC 7845, 5.1) after it was checked. The
/// first buffer of `streamheader` in the caps of `opusenc` is one, and so is the
/// `CodecPrivate` of a WebM file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct OpusHead(Vec<u8>);

impl OpusHead {
    pub(crate) fn read(bytes: &[u8]) -> Option<Self> {
        let rest = bytes.strip_prefix(b"OpusHead")?;
        let &[
            version,
            channels,
            _,
            _,
            _,
            _,
            _,
            _,
            _,
            _,
            mapping,
            ref table @ ..,
        ] = rest
        else {
            return None;
        };
        // Later versions that begin with the same number can still be read.
        let known = version >> 4 == 0;
        let mapped = match (mapping, channels, table) {
            (0, 1..=2, _) => true,
            // Surround sound says which stream belongs to which speaker.
            (1, 1..=8, &[streams, pairs, ref speakers @ ..]) => {
                let sources = u16::from(streams) + u16::from(pairs);
                let speakers = speakers.get(..usize::from(channels))?;
                let exists = |source: &u8| *source == 255 || u16::from(*source) < sources;
                streams > 0 && pairs <= streams && sources < 256 && speakers.iter().all(exists)
            }
            _ => false,
        };
        (known && mapped).then(|| Self(bytes.to_owned()))
    }

    pub(crate) fn bytes(&self) -> &[u8] {
        &self.0
    }

    pub(crate) fn channels(&self) -> u8 {
        self.0[9]
    }

    /// For surround sound: how many streams there are, how many of them are pairs, and which
    /// source each speaker has.
    pub(super) fn mapping(&self) -> Option<(u8, u8, &[u8])> {
        let &[_, streams, pairs, ref speakers @ ..] = &self.0[18..] else {
            return None;
        };
        let speakers = &speakers[..usize::from(self.channels())];
        (self.0[18] == 1).then_some((streams, pairs, speakers))
    }

    /// The sound at the start that a decoder makes while it settles. Nobody
    /// hears it.
    pub(crate) fn skip(&self) -> Duration {
        samples(u16::from_le_bytes([self.0[10], self.0[11]]).into())
    }
}

/// How many nanoseconds a packet plays, which its first two bytes say (RFC 6716, 3).
pub(super) fn length(packet: &[u8]) -> Option<i64> {
    let kind = packet.first()?;
    let step = u32::from(kind >> 3 & 3);
    let frame = match kind >> 3 {
        0..12 if step == 3 => 2_880,
        0..12 => 480 << step,
        12..16 => 480 << (step & 1),
        _ => 120 << step,
    };
    let frames = match kind & 3 {
        0 => 1,
        1 | 2 => 2,
        _ => u32::from(packet.get(1)? & 0x3F),
    };
    // No packet is longer than 120 ms.
    let samples = Some(frame * frames).filter(|all| (1..=5_760).contains(all))?;
    Some(i64::from(samples) * 1_000_000_000 / i64::from(RATE))
}

/// How long this many samples last.
fn samples(count: u32) -> Duration {
    Duration::from_nanos(u64::from(count) * 1_000_000_000 / u64::from(RATE))
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;

    /// As `opusenc` writes it.
    pub(crate) fn head(channels: u8) -> OpusHead {
        let mut bytes = b"OpusHead\x01\x01\x38\x01\x80\xbb\x00\x00\x00\x00\x00".to_vec();
        bytes[9] = channels;
        OpusHead::read(&bytes).unwrap()
    }

    #[test]
    fn a_header_says_how_many_channels_there_are_and_what_nobody_hears() {
        let mono = head(1);
        assert_eq!(mono.channels(), 1);
        assert_eq!(mono.skip(), Duration::from_micros(6_500));
        assert_eq!(head(2).channels(), 2);
    }

    #[test]
    fn a_packet_says_how_long_it_plays() {
        let length = |packet: &[u8]| length(packet).map(|nanos| nanos / 1_000);
        // Speech has frames of 10 to 60 ms, music of 2.5 to 20.
        for (kind, frame) in [
            (0, 10_000),
            (1, 20_000),
            (6, 40_000),
            (11, 60_000),
            (12, 10_000),
            (15, 20_000),
            (16, 2_500),
            (21, 5_000),
            (26, 10_000),
            (31, 20_000),
        ] {
            assert_eq!(length(&[kind << 3]), Some(frame), "{kind}");
            assert_eq!(length(&[kind << 3 | 1]), Some(frame * 2), "{kind}");
            assert_eq!(
                length(&[kind << 3 | 0b111, 0xC2]),
                Some(frame * 2),
                "{kind}"
            );
        }
        assert_eq!(length(&[31 << 3 | 3, 6]), Some(120_000));
        assert_eq!(length(&[31 << 3 | 3, 7]), None, "too long");
        for nothing in [&[][..], &[3], &[3, 0]] {
            assert_eq!(length(nothing), None);
        }
    }

    #[test]
    fn a_header_that_a_decoder_could_trip_over_is_none() {
        let read = |change: &dyn Fn(&mut Vec<u8>)| {
            let mut bytes = head(2).bytes().to_vec();
            change(&mut bytes);
            OpusHead::read(&bytes)
        };
        assert!(read(&|_| {}).is_some());
        assert!(read(&|b| b[0] = b'o').is_none());
        assert!(read(&|b| b.truncate(18)).is_none());
        assert!(read(&|b| b.clear()).is_none());
        assert!(read(&|b| b[8] = 0x0F).is_some());
        assert!(read(&|b| b[8] = 0x10).is_none(), "another format");
        for channels in [0, 3, 255] {
            assert!(read(&|b| b[9] = channels).is_none(), "{channels}");
        }
        assert!(read(&|b| b[18] = 2).is_none(), "an unknown mapping");
        // 5.1 is four streams, two of them in stereo.
        let surround = |table: &[u8]| {
            read(&|b| {
                b[9] = 6;
                b[18] = 1;
                b.extend(table);
            })
        };
        let whole = surround(&[4, 2, 0, 4, 1, 2, 3, 5]).unwrap();
        assert_eq!(whole.mapping(), Some((4, 2, &[0, 4, 1, 2, 3, 5][..])));
        assert_eq!(head(2).mapping(), None);
        assert!(surround(&[4, 2, 0, 4, 1, 2, 3, 255]).is_some());
        assert!(surround(&[4, 2, 0, 4, 1, 2, 3, 6]).is_none());
        assert!(surround(&[4, 2, 0, 4, 1, 2, 3]).is_none());
        assert!(surround(&[0, 0, 255, 255, 255, 255, 255, 255]).is_none());
        assert!(surround(&[2, 3, 0, 1, 1, 1, 1, 1]).is_none());
        assert!(surround(&[200, 100, 0, 0, 0, 0, 0, 0]).is_none());
        assert!(surround(&[]).is_none());
    }
}
