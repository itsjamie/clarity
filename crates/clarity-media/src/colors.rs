//! Which colors the numbers of a picture stand for.
//!
//! A picture travels as brightness and tint. There are two common ways to make them from
//! red, green and blue: BT.601, from the days of television, and BT.709. Read in the wrong
//! way, a pure red becomes (232, 0, 2). When nobody says which one it is, GStreamer takes
//! BT.601 for everything with up to 576 lines and BT.709 for the rest.
//!
//! Every picture leaves this computer as BT.709, as it does in Chromium. Not every codec has a
//! place to say so. In a room a note in the header of a packet tells the other side. Only
//! Firefox writes none. It sends BT.601 at any size.
//!
//! The server for calls does not pass the note on. There everything that says nothing is
//! taken for BT.709, because that is what most people send. Chromium takes VP8 without a note
//! for BT.601, so it shows VP8 from a call in slightly different colors, whoever sent it.
use gstreamer::{self as gst, prelude::*};
use std::sync::{Arc, OnceLock};

/// How pictures leave this computer.
pub(crate) const OURS: &str = "bt709";
/// What VP8 is by definition, and what Firefox sends without a word.
pub(crate) const TELEVISION: &str = "bt601";

/// The element that writes the note.
pub(crate) const NOTE: &str = "rtphdrextcolorspace";
pub(crate) const NOTE_URI: &str = "http://www.webrtc.org/experiments/rtp-hdrext/color-space";

/// Which colors the decoders of a stream take its pictures for as long as the pictures
/// themselves say nothing.
#[derive(Clone)]
pub(crate) struct Assumed {
    note: Arc<OnceLock<Colors>>,
    otherwise: &'static str,
}

impl Assumed {
    pub(crate) fn in_a_call() -> Self {
        Self {
            note: Arc::default(),
            otherwise: OURS,
        }
    }

    /// Reads the note from the packets that leave here. It comes with the end of a key frame,
    /// so it is there before any decoder has something to do.
    ///
    /// The element for that would pass it on as a new format. With AV1 this happens in the
    /// middle of a picture. The parser then forgets what it knows, and the picture is lost.
    pub(crate) fn in_a_room(packets: &gst::Pad) -> Self {
        let assumed = Self {
            note: Arc::default(),
            otherwise: TELEVISION,
        };
        let id = packets
            .current_caps()
            .and_then(|caps| number_of_note(&caps));
        if let Some(id) = id {
            let note = assumed.note.clone();
            packets.add_probe(gst::PadProbeType::BUFFER, move |_, info| {
                let packet = info.buffer().and_then(|it| it.map_readable().ok());
                match packet.and_then(|packet| read_note(&packet, id)) {
                    Some(colors) => {
                        let _ = note.set(colors);
                        gst::PadProbeReturn::Remove
                    }
                    None => gst::PadProbeReturn::Ok,
                }
            });
        }
        assumed
    }

    /// Every element of the stream comes by here before it starts. This changes only its
    /// decoder, and what would read the note a second time.
    pub(crate) fn prepare(&self, element: &gst::Element) {
        let is = |kind| {
            let factory = element.factory();
            factory.is_some_and(|factory| factory.has_type(kind))
        };
        const BY_ITSELF: &str = "auto-header-extension";
        if is(gst::ElementFactoryType::DEPAYLOADER) && element.has_property(BY_ITSELF) {
            element.set_property(BY_ITSELF, false);
        }
        let video = gst::ElementFactoryType::DECODER | gst::ElementFactoryType::MEDIA_VIDEO;
        let Some(input) = element.static_pad("sink").filter(|_| is(video)) else {
            return;
        };
        let assumed = self.clone();
        input.add_probe(gst::PadProbeType::EVENT_DOWNSTREAM, move |_, info| {
            if let Some(event) = info.event()
                && let gst::EventView::Caps(format) = event.view()
                && let Some(caps) = assumed.complete(format.caps())
            {
                let event = gst::event::Caps::builder(&caps).seqnum(event.seqnum());
                info.data = Some(gst::PadProbeData::Event(event.build()));
            }
            gst::PadProbeReturn::Ok
        });
    }

    /// This format with colors, if it is one of pictures and says nothing about them.
    fn complete(&self, caps: &gst::CapsRef) -> Option<gst::Caps> {
        let format = caps.structure(0)?;
        let silent = format.name().starts_with("video/") && !format.has_field("colorimetry");
        silent.then(|| {
            let noted = self.note.get().map(|colors| colors.name());
            let mut caps = caps.to_owned();
            caps.make_mut()
                .set("colorimetry", noted.as_deref().unwrap_or(self.otherwise));
            caps
        })
    }
}

/// The number that notes have in this stream.
fn number_of_note(caps: &gst::CapsRef) -> Option<u8> {
    caps.structure(0)?.iter().find_map(|(field, value)| {
        let number = field.strip_prefix("extmap-")?.parse().ok()?;
        (value.get::<&str>().ok()? == NOTE_URI).then_some(number)
    })
}

/// The note in the header of this packet (RFC 3550, 5.3.1 and RFC 8285).
fn read_note(packet: &[u8], note: u8) -> Option<Colors> {
    let first = *packet.first()?;
    let sources = usize::from(first & 0x0F) * 4;
    let extended = first & 0x10 != 0;
    let (head, rest) = packet.get(12 + sources..)?.split_first_chunk::<4>()?;
    let &[kind @ .., a, b] = head;
    let length = usize::from(u16::from_be_bytes([a, b])) * 4;
    let mut rest = rest.get(..length).filter(|_| extended)?;
    let short = kind == [0xBE, 0xDE];
    while let Some((&first, after)) = rest.split_first() {
        // It is filled up with these.
        if first == 0 {
            rest = after;
            continue;
        }
        let (number, size, after) = if short {
            (first >> 4, first & 0x0F, after)
        } else {
            let (&size, after) = after.split_first()?;
            (first, size.checked_sub(1)?, after)
        };
        let (content, after) = after.split_at_checked(usize::from(size) + 1)?;
        if number == note {
            let &[_, _, matrix, range, ..] = content else {
                return None;
            };
            return Colors::read(matrix.into(), Some(u64::from(range >> 4 & 3)));
        }
        rest = after;
    }
    None
}

/// What a file or a note says about pictures, as far as it changes how they look here.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Colors {
    /// Its number in GStreamer.
    matrix: u8,
    /// Black is 0 and not 16.
    full: bool,
}

impl Colors {
    /// Takes the numbers of ISO/IEC 23091-2 for the matrix and those of WebM for the range. A
    /// note has the same ones. None if they say nothing, or something that is unknown here.
    pub(crate) fn read(matrix: u64, range: Option<u64>) -> Option<Self> {
        let matrix = match matrix {
            1 => 3,     // BT.709
            4 => 2,     // FCC
            5 | 6 => 4, // BT.601
            7 => 5,     // SMPTE 240M
            9 => 6,     // BT.2020
            _ => return None,
        };
        let full = range == Some(2);
        Some(Self { matrix, full })
    }

    /// The name in the format of a stream. Its end says how light becomes brightness, and no
    /// player here changes anything about that.
    pub(crate) fn name(self) -> String {
        let range = if self.full { 1 } else { 2 };
        format!("{range}:{}:5:1", self.matrix)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const HD: Option<Colors> = Some(Colors {
        matrix: 3,
        full: false,
    });

    fn format(text: &str) -> gst::Caps {
        text.parse().unwrap()
    }

    /// A packet with one source more than usual, and this extension of its header.
    fn packet(kind: [u8; 2], extension: &[u8]) -> Vec<u8> {
        let words = (extension.len() / 4) as u8;
        let mut packet = vec![0x91, 0xE0, 0, 1, 0, 0, 0, 0, 0, 0, 0, 7, 0, 0, 0, 8];
        packet.extend([kind[0], kind[1], 0, words]);
        packet.extend(extension);
        packet.extend([1, 2, 3]);
        packet
    }

    #[test]
    fn a_note_is_found_among_the_extensions_of_a_packet() {
        // The number and the length of each one share a byte.
        let short = [0x41, 9, 9, 0x83, 1, 13, 1, 0x10, 0, 0, 0, 0];
        assert_eq!(read_note(&packet([0xBE, 0xDE], &short), 8), HD);
        assert_eq!(read_note(&packet([0xBE, 0xDE], &short), 4), None, "short");
        assert_eq!(read_note(&packet([0xBE, 0xDE], &short), 5), None);
        // Or each has its own.
        let long = [4, 0, 8, 4, 1, 13, 6, 0x20, 0, 0, 0, 0];
        assert_eq!(read_note(&packet([0x10, 0], &long), 8), None, "no length");
        let long = [4, 1, 9, 8, 4, 1, 13, 6, 0x20, 0, 0, 0];
        let television = Some(Colors {
            matrix: 4,
            full: true,
        });
        assert_eq!(read_note(&packet([0x10, 0], &long), 8), television);
        let mut without = packet([0xBE, 0xDE], &short);
        without[0] = 0x81;
        assert_eq!(read_note(&without, 8), None);
    }

    #[test]
    fn a_damaged_packet_has_no_note() {
        let whole = packet([0xBE, 0xDE], &[0x83, 1, 13, 1, 0x10, 0, 0, 0]);
        assert_eq!(read_note(&whole, 8), HD);
        for length in 0..28 {
            assert_eq!(read_note(&whole[..length], 8), None, "{length}");
        }
        let too_long = packet([0xBE, 0xDE], &[0x8F, 1, 13, 1]);
        assert_eq!(read_note(&too_long, 8), None);
    }

    #[test]
    fn the_format_of_a_stream_says_which_number_a_note_has() {
        crate::ensure_gstreamer().unwrap();
        let caps = format!("application/x-rtp,extmap-4=(string)a,extmap-11=(string)\"{NOTE_URI}\"");
        assert_eq!(number_of_note(&format(&caps)), Some(11));
        assert_eq!(number_of_note(&format("application/x-rtp")), None);
    }

    #[test]
    fn only_pictures_that_say_nothing_are_taken_for_something() {
        crate::ensure_gstreamer().unwrap();
        let assumed = Assumed::in_a_call();
        for (given, expected) in [
            ("video/x-vp8", Some("video/x-vp8,colorimetry=bt709")),
            (
                "video/x-vp9,width=640,height=360",
                Some("video/x-vp9,width=640,height=360,colorimetry=bt709"),
            ),
            ("video/x-av1,colorimetry=bt601", None),
            ("application/x-rtp,media=video", None),
        ] {
            let complete = assumed.complete(&format(given));
            assert_eq!(complete, expected.map(format), "{given}");
        }
        let _ = assumed.note.set(Colors::read(6, Some(1)).unwrap());
        let noted = assumed.complete(&format("video/x-vp8"));
        assert_eq!(
            noted,
            Some(format("video/x-vp8,colorimetry=(string)2:4:5:1"))
        );
    }

    #[test]
    fn a_file_says_which_colors_it_has() {
        let name = |matrix, range| Colors::read(matrix, range).map(Colors::name);
        assert_eq!(name(1, Some(2)).as_deref(), Some("1:3:5:1"));
        assert_eq!(name(1, Some(1)).as_deref(), Some("2:3:5:1"));
        assert_eq!(name(6, None).as_deref(), Some("2:4:5:1"));
        for unknown in [0, 2, 3, 8, 10, u64::MAX] {
            assert_eq!(name(unknown, Some(1)), None, "{unknown}");
        }
    }
}
