//! Content and input trace shared by both renderers. Dimensions are logical pixels.
#[path = "../../../crates/clarity-desktop/src/benchmark_rows.rs"]
mod rows;
pub use rows::{PEOPLE, roster};

pub const WIDTH: u32 = 1280;
pub const HEIGHT: u32 = 800;
pub const FONT: &[u8] =
    include_bytes!("../../../crates/clarity-desktop/assets/fonts/SpaceGrotesk-400.ttf");

pub const BG: u32 = 0x191b24;
pub const PANEL: u32 = 0x12141b;
pub const RAIL: u32 = 0x0b0c10;
pub const CARD: u32 = 0x282b39;
pub const ACCENT: u32 = 0x514881;
pub const ACTIVE: u32 = 0x235143;
pub const TEXT: u32 = 0xf2f3f6;
pub const MUTED: u32 = 0xb7bac9;
pub const TITLE: &str = "Clarity Share     /     Weekend crew";
pub const TILES: [&str; 4] = ["CS", "WC", "SN", "+"];
pub const CHANNELS: [&str; 6] = [
    "#  general",
    "#  trail-maps",
    "#  photos",
    "#  cabin-weekend",
    "Lounge",
    "Movie night",
];
pub const MESSAGES: [&str; 9] = [
    "Has anybody been on the north side of the lake this year?",
    "Yes, last week. The path is dry again.",
    "Then let's meet at the car park at nine.",
    "Could we make it half past nine? My train gets in at ten past.",
    "Works for me.",
    "I still have a spare sleeping bag, two mats and a lamp.",
    "I'd take the lamp.",
    "Same here, if there is a second one.",
    "Who has the key for the cabin?",
];

pub const PARAGRAPHS: [&str; 6] = [
    "The trail on the north shore has reopened. I checked the map this morning and it looks like we can walk all the way to the cabin.",
    "If you are coming by train, meet us outside the station near the bakery. We have room for three more people and their bags.",
    "We should fill the water bottles before we set out. The last place to get drinking water is at the car park near the old mill.",
    "I put the new route in the photos channel. Save it on your phone while you still have a signal, especially the section by the bridge.",
    "Has anyone seen the spare key? We left it in the pocket of a green jacket the last time we went up there in the spring.",
    "I can bring the key and a couple of spare sleeping bags. Let me know by tomorrow evening if you need anything else from town.",
];

#[derive(Clone, Copy)]
pub struct Chat {
    pub first: usize,
    pub wrap: Option<f32>,
}

impl Chat {
    pub fn rows(self) -> impl Iterator<Item = (usize, &'static str)> {
        let count = if self.wrap.is_some() {
            PARAGRAPHS.len()
        } else {
            12
        };
        (self.first..self.first + count).map(move |i| {
            let body = if self.wrap.is_some() {
                PARAGRAPHS[i - self.first]
            } else {
                MESSAGES[i % MESSAGES.len()]
            };
            (i, body)
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Scene {
    Solid,
    Roster,
    Presence,
    Chat,
    Scroll,
    Reflow,
    Typing,
    Speaker,
    Share1080,
    Share4k,
}

impl Scene {
    pub const ALL: [Self; 10] = [
        Self::Solid,
        Self::Roster,
        Self::Presence,
        Self::Chat,
        Self::Scroll,
        Self::Reflow,
        Self::Typing,
        Self::Speaker,
        Self::Share1080,
        Self::Share4k,
    ];

    pub fn roster_frame(self, n: usize) -> Option<usize> {
        match self {
            Self::Roster => Some(0),
            Self::Presence => Some(n),
            _ => None,
        }
    }

    pub fn source_size(self) -> Option<[usize; 2]> {
        match self {
            Self::Share1080 => Some([1920, 1080]),
            Self::Share4k => Some([3840, 2160]),
            _ => None,
        }
    }

    pub fn header(self) -> &'static str {
        match self {
            Self::Speaker => "Lounge    /    12 people",
            Self::Share1080 | Self::Share4k => "Lounge    /    Mara is sharing a screen",
            _ => "#  general",
        }
    }

    pub fn footer(self, n: usize) -> &'static str {
        const DRAFT: &str = "Can we bring the key and pick you up at the train station?";
        match self {
            Self::Typing => &DRAFT[..1 + n % DRAFT.len()],
            Self::Speaker | Self::Share1080 | Self::Share4k => {
                "Mute          Deafen          Share screen          Leave call"
            }
            _ => "Message #general",
        }
    }

    /// Slide through a 200-message history or resize the text column at fixed output size.
    pub fn chat(self, n: usize) -> Chat {
        let first = if self == Self::Scroll {
            (n % 376).abs_diff(188)
        } else {
            188
        };
        let wrap = (self == Self::Reflow).then(|| 400. + 4. * (n % 224).abs_diff(112) as f32);
        Chat { first, wrap }
    }
}

/// Two predecoded, opaque RGBA frames. Each update has a different color and must
/// reach the output. Neither benchmark includes generating the source or decoding.
pub struct Video {
    pub size: [usize; 2],
    pub frames: [Vec<u8>; 2],
}

impl Video {
    pub const COLORS: [[u8; 4]; 2] = [[33, 105, 170, 255], [182, 100, 48, 255]];

    pub fn new(size: [usize; 2]) -> Self {
        let frames = Self::COLORS.map(|color| {
            // A checkerboard around a solid center makes sampling and scaling visible.
            let mut data = color.repeat(size[0] * size[1]);
            for (i, pixel) in data.as_chunks_mut::<4>().0.iter_mut().enumerate() {
                let (x, y) = (i % size[0], i / size[0]);
                if (x / 64 + y / 64) % 2 == 0 && (x < size[0] / 3 || x >= 2 * size[0] / 3) {
                    for c in &mut pixel[..3] {
                        *c /= 2;
                    }
                }
            }
            data
        });
        Self { size, frames }
    }
}
