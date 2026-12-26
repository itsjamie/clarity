//! Texts and their QR codes. With these the web can prove that its own
//! encoder draws the same.

use clarity_protocol::qr;
use serde_json::{Value, json};

/// Every version and every mask is among them. Some fill their version to the
/// last byte, and two have one byte more than the version before has room for.
///
/// The standard leaves open how exactly to rate a mask, so good encoders pick
/// different ones for most texts. For these texts all the usual ways agree.
const TEXTS: [&str; 14] = [
    "M",
    "Welcome, Zo\u{eb}.",
    "Welcome, Rowan.",
    "Dan \u{5bb6} \u{1f3a7} friends",
    "https://clarity.example/link#A593YEBZR4",
    "http://192.168.1.20:8787/link#WQHNEX5XSB",
    "http://192.168.155.237:8787/link#MH6B5YWSXZ",
    "https://clarity.example/join#b9dc255e021e4edea685541e68791d47",
    "https://clarity.friends.example:8443/join#bfbfecd1a159448aacc4bee68dcecafc",
    "See you later! Aiko shares some pictures. See you soon! Nils shares a screen. Theo brings \
     snacks.",
    "Rowan and Theo are in the lobby. Aiko and Mara are in the garden. Ines brings the new map. \
     Zo\u{eb} and Nils are in the lobby.",
    "Game night is on Friday at 10:45. Game night is on Sunday at 8:45. Game night is on Sunday \
     at 11:00. Nils brings a cake. See you later! Zo\u{eb} brings tea.",
    "Dan shares a video. Mara brings snacks. Zo\u{eb} and Rowan are in voice. Game night is on \
     Saturday at 9:30. Mara brings a cake. Ines shares a video. Game night is on Saturday at \
     10:00.",
    "Mara shares a screen. Zo\u{eb} and Aiko are in voice. Game night is on Friday at 8:00. Game \
     night is on Sunday at 8:00. Mara shares some pictures. Theo brings two friends. Ines and Dan \
     are in the kitchen.",
];

pub fn examples() -> Value {
    codes()
        .map(|(text, code)| {
            let row = |row: &Vec<bool>| -> String {
                row.iter()
                    .map(|dark| if *dark { '1' } else { '0' })
                    .collect()
            };
            json!({
                "text": text,
                "version": code.version,
                "mask": code.mask,
                "rows": code.rows.iter().map(row).collect::<Vec<_>>(),
            })
        })
        .collect()
}

fn codes() -> impl Iterator<Item = (&'static str, qr::Code)> {
    TEXTS.into_iter().map(|text| {
        let code = qr::encode(text.as_bytes()).expect("the examples are short");
        (text, code)
    })
}

#[test]
fn the_examples_have_every_version_and_every_mask() {
    let all = |part: fn(&qr::Code) -> usize| {
        let parts = codes().map(|(_, code)| part(&code));
        parts.collect::<std::collections::BTreeSet<_>>()
    };
    assert!(all(|code| code.version).into_iter().eq(1..=10));
    assert!(all(|code| code.mask).into_iter().eq(0..8));
}

#[test]
fn an_encoder_that_takes_a_byte_too_many_or_too_few_fails_an_example() {
    for (bytes, version) in [(14, 1), (15, 2), (43, 4)] {
        let found = codes().find(|(text, _)| text.len() == bytes);
        assert_eq!(found.map(|(_, code)| code.version), Some(version));
    }
}
