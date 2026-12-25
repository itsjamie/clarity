//! Takes out of pictures and videos what tells where and with what they were
//! made. Pixels, sound and colors stay as they are, and so does the way a
//! picture is turned. Cleaning twice changes nothing more.
use clarity_protocol::GroupError;
use image::metadata::Orientation;

/// Keeps what a decoder needs: the picture, its color profile and how to turn
/// it. What follows the end of the picture goes as well, because phones put a
/// film or a second photo there, with a place of its own. What cannot be read
/// is left out up to the end, and the decoder judges the rest. None without a
/// JPEG.
pub(super) fn jpeg(file: &[u8]) -> Option<Vec<u8>> {
    const START: &[u8] = &[0xff, 0xd8];
    const END: &[u8] = &[0xff, 0xd9];
    if !file.starts_with(START) {
        return None;
    }
    // Zero and restart markers are part of the pixels. A second 0xff only fills.
    let marker = |from: usize| {
        file[from..]
            .windows(2)
            .position(|pair| pair[0] == 0xff && !matches!(pair[1], 0 | 1 | 0xd0..=0xd8 | 0xff))
            .map(|found| from + found)
    };
    let mut out = Vec::with_capacity(file.len());
    out.extend(START);
    let mut turned = false;
    let mut from = START.len();
    while let Some(at) = marker(from) {
        if file[at..].starts_with(END) {
            out.extend(END);
            break;
        }
        let Some(size) = file[at + 2..].first_chunk() else {
            break;
        };
        let end = at + 2 + usize::from(u16::from_be_bytes(*size));
        let Some(body) = file.get(at + 4..end) else {
            break;
        };
        let keep = match file[at + 1] {
            0xe0 => {
                // Its thumbnail can show more than the picture. Say there is none.
                let head = body.strip_prefix(b"JFIF\0");
                if let Some(head) = head.and_then(|rest| rest.first_chunk::<9>()) {
                    out.extend(b"\xff\xe0\0\x10JFIF\0");
                    out.extend(&head[..7]);
                    out.extend([0, 0]);
                }
                false
            }
            0xe1 => {
                if !turned && let Some(exif) = body.strip_prefix(b"Exif\0\0") {
                    turned = true;
                    if let Some(turn) = turn_only(exif) {
                        out.extend([0xff, 0xe1, 0, 2 + 6 + turn.len() as u8]);
                        out.extend(b"Exif\0\0");
                        out.extend(turn);
                    }
                }
                false
            }
            0xe2 => body.starts_with(b"ICC_PROFILE\0"),
            0xee => body.starts_with(b"Adobe"),
            0xe3..=0xef | 0xfe => false,
            _ => true,
        };
        from = end;
        if file[at + 1] == 0xda {
            // The pixels follow the header of a scan.
            from = marker(end).unwrap_or(file.len());
        }
        if keep {
            out.extend(&file[at..from]);
        }
    }
    Some(out)
}

/// The same for a PNG. Texts and times go, and so does what no reader needs
/// to know, because it can hold anything.
pub(super) fn png(file: &[u8]) -> Option<Vec<u8>> {
    const START: &[u8] = b"\x89PNG\r\n\x1a\n";
    const END: &[u8] = b"\0\0\0\0IEND\xaeB`\x82";
    // Two of them had another last letter before the standard was final.
    const SHOWN: [&[u8; 4]; 16] = [
        b"tRNS", b"gAMA", b"cHRM", b"sRGB", b"iCCP", b"cICP", b"mDCV", b"mDCv", b"cLLI", b"cLLi",
        b"sBIT", b"bKGD", b"pHYs", b"acTL", b"fcTL", b"fdAT",
    ];
    let mut rest = file.strip_prefix(START)?;
    let mut out = Vec::with_capacity(file.len());
    out.extend(START);
    let mut turned = false;
    while let Some([a, b, c, d, kind @ ..]) = rest.first_chunk::<8>() {
        let size = u32::from_be_bytes([*a, *b, *c, *d]) as usize;
        // The last one can be cut short. Then it stays so.
        let (chunk, next) = rest.split_at(rest.len().min(size.saturating_add(12)));
        rest = next;
        if kind == b"IEND" {
            out.extend(END);
            break;
        }
        // A capital letter marks what every decoder has to understand.
        if kind[0].is_ascii_uppercase() || SHOWN.contains(&kind) {
            out.extend(chunk);
        } else if kind == b"eXIf" && !turned {
            turned = true;
            if let Some(turn) = chunk[8..].get(..size).and_then(turn_only) {
                out.extend((turn.len() as u32).to_be_bytes());
                out.extend(kind);
                out.extend(turn);
                out.extend(crc(kind.iter().chain(&turn)).to_be_bytes());
            }
        }
    }
    Some(out)
}

/// Exif that says how to turn a picture and nothing else. None when it is
/// upright, or when the camera's own data cannot be read.
fn turn_only(exif: &[u8]) -> Option<[u8; 26]> {
    let turn = Orientation::from_exif_chunk(exif).filter(|o| *o != Orientation::NoTransforms)?;
    // One entry: tag 0x112, one 16-bit number.
    let mut out = *b"MM\0*\0\0\0\x08\0\x01\x01\x12\0\x03\0\0\0\x01\0\0\0\0\0\0\0\0";
    out[19] = turn.to_exif();
    Some(out)
}

fn crc<'a>(bytes: impl Iterator<Item = &'a u8>) -> u32 {
    !bytes.fold(!0, |sum, byte| {
        (0..8).fold(sum ^ u32::from(*byte), |sum, _| {
            (sum >> 1) ^ (0xedb8_8320 * (sum & 1))
        })
    })
}

/// What a voice message or a video is, by the ending of its name.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Container {
    WebM,
    Mp4,
    Mov,
}

impl Container {
    fn starts(self, file: &[u8]) -> bool {
        let kind = file.get(4..8).unwrap_or_default();
        match self {
            Self::WebM => file.starts_with(&[0x1a, 0x45, 0xdf, 0xa3]),
            Self::Mp4 => kind == b"ftyp",
            Self::Mov => matches!(kind, b"ftyp" | b"moov" | b"mdat" | b"wide" | b"free"),
        }
    }
}

/// What a player uses of a file, of a film or a fragment in it, of a track
/// there, and of the media of a track.
const USED: [&[&[u8; 4]]; 4] = [
    &[
        b"ftyp", b"styp", b"wide", b"mdat", b"mfra", b"sidx", b"ssix",
    ],
    &[b"mvhd", b"mvex", b"iods", b"mfhd"],
    &[
        b"tkhd", b"edts", b"tref", b"trgr", b"tapt", b"tfhd", b"tfdt", b"trun", b"sbgp", b"sgpd",
        b"subs", b"saiz", b"saio",
    ],
    &[b"mdhd", b"hdlr", b"elng", b"minf"],
];

/// What no film can be played without: its header and its samples.
const NEEDED: [&[u8; 4]; 2] = [b"mvhd", b"mdat"];

/// The first box in a film, in its two versions.
const HEADERS: [u64; 2] = [
    u64::from_be_bytes(*b"\0\0\0\x6cmvhd"),
    u64::from_be_bytes(*b"\0\0\0\x78mvhd"),
];

/// The id of a WebM element and the size of its body. None until the whole
/// head is there.
fn element(head: &[u8]) -> Option<(&[u8], u64)> {
    // Both start with a zero bit for every byte that follows their first.
    let length = |bytes: &[u8]| Some(bytes.first()?.leading_zeros() as usize + 1);
    let (id, rest) = head.split_at_checked(length(head)?)?;
    let width = length(rest)?;
    let size = rest.get(..width)?.iter();
    let size = size.fold(0, |size, byte| (size << 8) | u64::from(*byte));
    Some((id, size & ((1 << (7 * width)) - 1)))
}

/// Cleans a film while it arrives, without changing its length, so what points
/// into the file still finds its bytes. What has to go becomes empty space.
///
/// * `Head` collects the size and the kind of the next box or element.
/// * `Body` lets it pass up to `end`, but as zeros up to `empty`. That is all
///   of it when it has to go.
///
/// MP4 and MOV are boxes in boxes. A film (moov) or a fragment (moof) holds
/// tracks (trak, traf), and a track holds its media (mdia). At these levels
/// only the boxes in USED pass, because the others can hold anything. A box
/// that holds others has no body: the next head is that of a box in it. Every
/// box ends within the one around it, or the file is broken. Only what follows
/// the film may be no box at all. It becomes empty up to the end of the file,
/// so a film whose header or samples are still missing then is refused. So is
/// one with a packed header, because nobody can look into it here.
///
/// A program that writes fragments first and finishes the film later leaves
/// the first header between the samples, under any name. Players skip it, but
/// it tells as much as the real one. So it becomes empty too.
///
/// WebM is a row of elements. Tags, attached files and empty space go. The
/// segment and its clusters have no body, because they may leave their size
/// open. A file that is odd or cut off passes, because it may still play.
///
/// After an error the caller gives the file up.
pub(super) struct Cleaner {
    container: Container,
    step: Step,
    /// Bytes taken in so far.
    at: u64,
    /// Where the file ends, and then each box that is open.
    ends: Vec<u64>,
    /// Which of the NEEDED have not come so far. A WebM needs none.
    missing: Vec<&'static [u8; 4]>,
}

#[derive(Debug, PartialEq, Eq)]
enum Step {
    Head(Vec<u8>),
    /// `last` holds the 16 bytes before the next one.
    Body {
        end: u64,
        empty: u64,
        last: u128,
    },
}

impl Step {
    fn body(end: u64, blank: bool) -> Self {
        let empty = if blank { end } else { 0 };
        Self::Body {
            end,
            empty,
            last: 0,
        }
    }
}

impl Cleaner {
    pub(super) fn new(container: Container, size: u32) -> Self {
        Self {
            container,
            step: Step::Head(vec![]),
            at: 0,
            ends: vec![size.into()],
            missing: match container {
                Container::WebM => vec![],
                Container::Mp4 | Container::Mov => NEEDED.to_vec(),
            },
        }
    }

    /// Takes the next bytes in. The first ones have to show what the name says.
    pub(super) fn push(&mut self, mut bytes: &[u8], out: &mut Vec<u8>) -> Result<(), GroupError> {
        if self.at == 0 && !self.container.starts(bytes) {
            return Err(GroupError::Invalid);
        }
        while let Some((byte, rest)) = bytes.split_first() {
            match &mut self.step {
                Step::Head(head) => {
                    head.push(*byte);
                    self.at += 1;
                    bytes = rest;
                    if self.container == Container::WebM {
                        self.open_element(out);
                    } else {
                        self.open_box(out)?;
                    }
                }
                Step::Body { end, empty, last } => {
                    let some = bytes.len().min((*end - self.at) as usize);
                    let (now, rest) = bytes.split_at(some);
                    for byte in now {
                        self.at += 1;
                        let byte = if self.at > *empty { *byte } else { 0 };
                        out.push(byte);
                        *last = *last << 8 | u128::from(byte);
                        if HEADERS.contains(&(*last as u64)) {
                            // Before it stands the head of the film, with its size.
                            let size = (*last >> 96) as u64;
                            *empty = (self.at + size).saturating_sub(16);
                        }
                    }
                    bytes = rest;
                }
            }
            self.close();
        }
        Ok(())
    }

    /// Whether the whole file has arrived, with all that a film needs.
    pub(super) fn finish(self) -> Result<(), GroupError> {
        if self.ends == [self.at] && self.missing.is_empty() {
            Ok(())
        } else {
            Err(GroupError::Invalid)
        }
    }

    /// Decides about an element as soon as its head is complete.
    fn open_element(&mut self, out: &mut Vec<u8>) {
        let Step::Head(head) = &mut self.step else {
            return;
        };
        let Some((id, size)) = element(head) else {
            // Nothing follows when the file is cut off here.
            if self.at == self.ends[0] {
                out.append(head);
            }
            return;
        };
        let inside = matches!(id, b"\x18\x53\x80\x67" | b"\x1f\x43\xb6\x75");
        let blank = matches!(id, b"\x12\x54\xc3\x67" | b"\x19\x41\xa4\x69" | b"\xec");
        if blank {
            // The id of empty space is short, so its size gets more bytes, up to eight.
            let width = (head.len() - 1).min(8);
            let rest = head.len() - 1 - width;
            let mark = 1 << (7 * width);
            // An odd size can be larger than that has room for.
            let field = mark | (size + rest as u64).min(mark - 1);
            head.fill(0);
            head[0] = 0xec;
            head[1..=width].copy_from_slice(&field.to_be_bytes()[8 - width..]);
        }
        out.append(head);
        if !inside {
            let end = self.at.saturating_add(size).min(self.ends[0]);
            self.step = Step::body(end, blank);
        }
    }

    /// The same for a box.
    fn open_box(&mut self, out: &mut Vec<u8>) -> Result<(), GroupError> {
        let Step::Head(head) = &mut self.step else {
            return Ok(());
        };
        let Some((size, rest)) = head.split_first_chunk::<4>() else {
            return Ok(());
        };
        let Some((kind, long)) = rest.split_first_chunk::<4>() else {
            return Ok(());
        };
        let parent = *self.ends.last().expect("the file itself");
        let start = self.at - head.len() as u64;
        let mut end = match (u32::from_be_bytes(*size), long.first_chunk::<8>()) {
            // Up to the end of what it is in.
            (0, _) => parent,
            (1, Some(size)) => start.saturating_add(u64::from_be_bytes(*size)),
            // Where the long size has no room, nothing fits.
            (1, None) if start + 16 <= parent => return Ok(()),
            (size, _) => start + u64::from(size),
        };
        let level = self.ends.len();
        let inside = matches!(
            (level, kind),
            (1, b"moov" | b"moof") | (2, b"trak" | b"traf") | (3, b"mdia")
        );
        let blank = !inside && !USED[level - 1].contains(&kind);
        self.missing.retain(|needed| blank || *needed != kind);
        if end < self.at || end > parent {
            if !blank || level > 1 {
                return Err(GroupError::Invalid);
            }
            // Some cameras add notes behind the last box. No size means that
            // the empty space goes up to the end.
            head.fill(0);
            end = parent;
        }
        if blank {
            head[4..8].copy_from_slice(b"free");
        }
        out.append(head);
        if inside {
            self.ends.push(end);
        } else {
            self.step = Step::body(end, blank);
        }
        Ok(())
    }

    /// Goes on to the next one once this one has ended.
    fn close(&mut self) {
        if matches!(self.step, Step::Body { end, .. } if end == self.at) {
            self.step = Step::Head(vec![]);
        }
        while self.ends.len() > 1 && self.ends.last() == Some(&self.at) {
            self.ends.pop();
        }
        // Some programs end a list of boxes with a zero. No head fits there.
        let end = *self.ends.last().expect("the file itself");
        let boxes = self.container != Container::WebM;
        if boxes && self.step == Step::Head(vec![]) && (1..8).contains(&(end - self.at)) {
            self.step = Step::body(end, true);
        }
    }
}

#[cfg(test)]
mod tests;
