//! Shared input to the opt-in Clarity layout test and scripts/ui-bench.
pub const PEOPLE: [(&str, &str); 12] = [
    ("MK", "Mara Kovács"),
    ("DR", "Dan Reyes"),
    ("PN", "Priya Nair"),
    ("TI", "Tomás Ito"),
    ("RA", "Ren Aoki"),
    ("JM", "Jules Martin"),
    ("AO", "Ade Okafor"),
    ("NH", "Noor Haddad"),
    ("SL", "Sofia Lindqvist"),
    ("BC", "Ben Carter"),
    ("AB", "Aisha Bello"),
    ("BW", "Bram de Wit"),
];

pub fn roster(frame: usize) -> impl Iterator<Item = (&'static str, &'static str)> {
    PEOPLE.into_iter().enumerate().map(move |(i, (_, name))| {
        let status = if i == frame % PEOPLE.len() {
            "Sharing screen"
        } else {
            "In call"
        };
        (name, status)
    })
}
