//! Examples of links and codes that people paste, and what the Rust code makes
//! of them. With these the web can prove that it reads and writes them the
//! same way.

use clarity_protocol::links::{AppLink, device_code, group_code};
use serde_json::{Value, json};

/// Stands for the code of an invitation in the texts below.
const CODE: &str = "CODE";
const GROUP: &str = "0f1e2d3c4b5a49788796a5b4c3d2e1f0";

const LINKS: [&str; 61] = [
    "https://clarity.example/join#CODE",
    "https://clarity.example/link#K7QM4RTX9P",
    // How the server and the code can be written.
    "https://clarity.example/join/#CODE",
    "https://clarity.example/join#0F1E2D3C4B5A49788796A5B4C3D2E1F0",
    "https://clarity.example/link#k7qm4-rtx9p",
    "HTTPS://Clarity.EXAMPLE/join#CODE",
    "https://clarity.example:443/join#CODE",
    "https://clarity.example:8443/join#CODE",
    "http://localhost:8787/link#K7QM4RTX9P",
    "http://[::1]:8787/join#CODE",
    "http://clarity.example:80/join#CODE",
    "https://m\u{fc}nchen.example/join#CODE",
    "https://game-night_2.example/join#CODE",
    // What can stand around it.
    "Come in! https://clarity.example/join#CODE. See you there.",
    "<https://clarity.example/join#CODE>",
    "[Weekend crew](https://clarity.example/join#CODE)",
    "[https://clarity.example/join#CODE](https://clarity.example/join#CODE)",
    "\u{5165}\u{53e3}https://clarity.example/join#CODE\u{3067}1\u{56de}\u{3060}\u{3051}",
    "https://clarity.example/join#CODE_from_Mara",
    "clarity-share:https://clarity.example/join#CODE",
    "https://clarity.example/join#CODE%20",
    "https://clarity.example/join#CODE?utm_source=chat",
    "https://example.org/join is our page, https://clarity.example/join#CODE",
    "https://example.org/map\thttps://clarity.example/join#CODE",
    // Rust and JavaScript do not agree on whether these two are white space.
    "https://example.org/map\u{feff}https://clarity.example/join#CODE",
    "https://example.org/map\u{85}https://clarity.example/join#CODE",
    "<https://example.org/map><https://clarity.example/join#CODE>",
    "[\"https://example.org/map\",\"https://clarity.example/join#CODE\"]",
    "clarity.example/link#K7QM4-RTX9P",
    " \u{201e}clarity.example/join/#CODE\u{201c}",
    "\u{e9}cole.example/link#K7QM4-RTX9P",
    // The server has to stand first if nothing says where it begins.
    "Come in: clarity.example/join#CODE",
    "clarity.example/join#CODE, or read https://example.org/map first",
    // Two links.
    "https://clarity.example/join#CODE https://friends.example/join#CODE",
    "https://clarity.example/join#CODE,https://clarity.example/link#K7QM4RTX9P",
    "https://clarity.example/join#CODEhttps://clarity.example/join#CODE",
    // Another server than it seems, or none.
    "https://clarity.example@friends.example/join#CODE",
    "https://clarity.example\\@friends.example/join#CODE",
    "https://friends.example/join?from=%20https://clarity.example/join#CODE",
    "https://friends.example/a,https://clarity.example/join#CODE",
    "(https://friends.example/a)(https://clarity.example/join#CODE)",
    "https://clarity%2Eexample/join#CODE",
    "https://clarity.example:port/join#CODE",
    "https:///join#CODE",
    // Another program.
    "steam://clarity.example/join#CODE",
    "steam://openurl/https://clarity.example/join#CODE",
    "mailto:mara@clarity.example/join#CODE",
    // Another page.
    "https://clarity.example/JOIN#CODE",
    "https://clarity.example/LINK#K7QM4RTX9P",
    "https://clarity.example/join//#CODE",
    "https://clarity.example/app/../join#CODE",
    "https://clarity.example/join?#CODE",
    "https://clarity.example/join%23CODE",
    "https://clarity.example/r/room#CODE",
    // No code, or not the right one.
    "",
    "https://clarity.example/join",
    "https://clarity.example/join#",
    "https://clarity.example/join#%E0%A4%A",
    "https://clarity.example/join#CODE0",
    "https://clarity.example/join#K7QM4RTX9P",
    "https://clarity.example/link#CODE",
];

const GROUP_CODES: [&str; 9] = [
    "CODE",
    " \t0F1E2D3C4B5A49788796A5B4C3D2E1F0\r\n",
    "\"CODE\".",
    "\u{200b}CODE\u{a0}",
    "",
    "CODE0",
    "0f1e2d3c4b5a4978 8796a5b4c3d2e1f0",
    "of1e2d3c4b5a49788796a5b4c3d2e1f0",
    "https://clarity.example/join#CODE",
];

const DEVICE_CODES: [&str; 21] = [
    "K7QM4-RTX9P",
    "K7QM4RTX9P",
    " k7qm4 rtx9p\r\n",
    "K7QM4\u{2013}RTX9P",
    // All that a code can have in it.
    "23456-789AB",
    "CDEFG-HJKMN",
    "PQRST-VWXYZ",
    "",
    "K7QM4-RTX9",
    "K7QM4-RTX9PP",
    "Code: K7QM4-RTX9P",
    // What it never has, because people take one for another.
    "K7QM4-RTX90",
    "K7QM4-RTX91",
    "K7QM4-RTX9I",
    "K7QM4-RTX9L",
    "K7QM4-RTX9O",
    "K7QM4-RTX9U",
    "K7QM4-RTX9PO",
    // JavaScript makes SS and S of these in capitals, and K looks like one.
    "K7QM4-RTX\u{df}",
    "K7QM4-RTX9\u{17f}",
    "\u{212a}7QM4-RTX9P",
];

pub fn examples() -> Value {
    let text = |example: &str| example.replace(CODE, GROUP);
    let codes = |examples: &[&str], read: fn(&str) -> Option<String>| -> Value {
        let texts = examples.iter().map(|example| text(example));
        texts
            .map(|text| json!({ "code": read(&text), "text": text }))
            .collect()
    };
    let links: Value = LINKS
        .iter()
        .map(|example| {
            let text = text(example);
            let link = AppLink::parse(&text);
            let written = link.as_ref().map(AppLink::to_string);
            json!({ "link": link.map(parts), "text": text, "written": written })
        })
        .collect();
    json!({
        "links": links,
        "groupCodes": codes(&GROUP_CODES, group_code),
        "deviceCodes": codes(&DEVICE_CODES, device_code),
    })
}

fn parts(link: AppLink) -> Value {
    let (kind, origin, code) = match link {
        AppLink::Group { origin, code } => ("group", origin, code),
        AppLink::Device { origin, code } => ("device", origin, code),
    };
    json!({ "kind": kind, "origin": origin, "code": code })
}

#[test]
fn the_examples_know_every_letter_and_digit_a_device_code_can_have_or_not() {
    use clarity_protocol::links::DEVICE_CODE_ALPHABET;
    let taken: String = DEVICE_CODES.iter().filter_map(|e| device_code(e)).collect();
    for c in ('0'..='9').chain('A'..='Z') {
        let refused = DEVICE_CODES.contains(&format!("K7QM4-RTX9{c}").as_str());
        assert!(taken.contains(c) || refused, "{c}");
        assert_eq!(taken.contains(c), DEVICE_CODE_ALPHABET.contains(c), "{c}");
    }
}
