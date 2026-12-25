//! Examples of GIF links and what the Rust code makes of them. With these the
//! web can prove that it reads and writes links the same way.

use clarity_protocol::GifLink;
use serde_json::{Value, json};

/// What follows the address of the provider's GIFs in a word of a message.
const NAMES: [&str; 31] = [
    "klipy_1.gif#498x281-Happy-cat-waves",
    "tenor-2.webp",
    "a.gif#1x4096",
    "a.gif#8x9-caf%C3%A9-%E7%8C%AB-2",
    "a.gif#8x9-cafe%CC%81",
    "a.png",
    "a.GIF#8x9-Cat",
    "cat.mp4.gif",
    "more/a.gif",
    "%2e%2e/a.gif",
    "a.gif?size=1#8x9-Cat",
    "a.gif#",
    "a.gif#Happy-cat",
    "a.gif#0x9-Cat",
    "a.gif#8x0-Cat",
    "a.gif#4097x9-Cat",
    "a.gif#8x4097-Cat",
    "a.gif#08x9-Cat",
    "a.gif#8X9-Cat",
    "a.gif#8x9-",
    "a.gif#8x9--Cat",
    "a.gif#8x9-Cat-",
    "a.gif#8x9-Happy--cat",
    "a.gif#8x9-Happy_cat",
    "a.gif#8x9-Happy.cat",
    "a.gif#8x9-Happy%20cat",
    "a.gif#8x9-café",
    "a.gif#8x9-caf%c3%a9",
    "a.gif#8x9-caf%C3",
    "a.gif#8x9-%E2%80%AE",
    "a.gif#8x9-%CC%81Cat",
];

const OTHERS: [&str; 5] = [
    "http://media.gifsnap.com/gifs/a.gif",
    "HTTPS://media.gifsnap.com/gifs/a.gif",
    "https://mara@media.gifsnap.com/gifs/a.gif",
    "https://media.gifsnap.com:443/gifs/a.gif",
    "https://media.gifsnap.com.example.org/gifs/a.gif",
];

const TITLES: [&str; 7] = [
    " \"Oh, no!\" - it's 100% me ",
    "Zoë ² हिन्दी",
    "น่ารัก, cafe\u{301}",
    "\u{1f389} ... \u{1f389}",
    // The mark behind the heart belongs to no letter.
    "\u{2764}\u{fe0f} tea",
    // The cut falls behind a letter that takes two units in JavaScript, and
    // between two words.
    "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa \u{10348}abc",
    "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa b",
];

pub fn examples() -> Value {
    // The longest name and the longest words, and then one letter more.
    let long = [156, 157].map(|letters| format!("{}.gif", "a".repeat(letters)));
    let wordy = [80, 81].map(|letters| format!("a.gif#8x9-{}", "a".repeat(letters)));
    let read = NAMES
        .map(String::from)
        .into_iter()
        .chain(long)
        .chain(wordy)
        .map(|name| format!("https://media.gifsnap.com/gifs/{name}"))
        .chain(OTHERS.map(String::from))
        .map(|word| json!({ "link": GifLink::parse(&word), "word": word }));
    let written = TITLES.map(|title| {
        let link = GifLink {
            name: "a.gif".into(),
            size: Some((8, 9)),
            title: title.into(),
        };
        json!({ "word": link.to_string(), "link": link })
    });
    json!({ "read": read.collect::<Vec<_>>(), "written": written })
}
