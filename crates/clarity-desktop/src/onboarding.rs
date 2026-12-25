//! First run: your name and the link that a friend sent you, and then you are
//! where it leads. Without a link your friend code comes first, then Home. The
//! steps are `state::FirstRun`.

use clarity_protocol::links::AppLink;
use egui::{Align2, FontId, Key, Margin, Rect, Sense, Ui, vec2};

use crate::APP;
use crate::pasted::{Pasted, is_for, origin, told_apart};
use crate::settings::{WHO_SEES_NAME, server_address, typed_server};
use crate::state::{AppState, FirstRun, Mode, Wrong};
use crate::theme::Palette;
use crate::ui::{
    Button, Field, Kind, Size, Tone, card, centered_column, copy_field, heading, note, text,
    wrapped,
};

const WIDTH: f32 = 480.0;

pub fn onboarding(ui: &mut Ui, pal: &Palette, state: &mut AppState) {
    let Mode::FirstRun(step) = state.mode.clone() else {
        return;
    };
    // Reserve the space for the fields and Continue before sizing the illustration.
    let compact = ui.available_height() < 540.0;
    centered_column(ui, WIDTH, |ui| {
        ui.spacing_mut().item_spacing.y = 16.0;
        card(ui, pal.card, pal.border_soft, Margin::ZERO, |ui| {
            ui.spacing_mut().item_spacing.y = 0.0;
            welcome(ui, pal, compact);
            let inside = egui::Frame::NONE.inner_margin(if compact { 16 } else { 24 });
            inside.show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = if compact { 10.0 } else { 16.0 };
                match step {
                    FirstRun::Name { wrong } => your_name(ui, pal, state, wrong.as_ref()),
                    FirstRun::Code => your_code(ui, pal, state),
                }
            });
        });
    });
}

/// What this app is, above both steps.
fn welcome(ui: &mut Ui, pal: &Palette, compact: bool) {
    let (height, edge, top, size) = if compact {
        (80.0, 16.0, 8.0, 22.0)
    } else {
        (132.0, 24.0, 22.0, 28.0)
    };
    let (rect, response) =
        ui.allocate_exact_size(vec2(ui.available_width(), height), Sense::hover());
    let sentence = "A private place to talk, call and share your screen with friends.";
    response.widget_info(|| {
        let words = format!("{APP}. {sentence}");
        egui::WidgetInfo::labeled(egui::WidgetType::Label, true, words)
    });
    let art = vec2(360.0, 172.0) * (height / 172.0);
    egui::Image::new(egui::include_image!("../assets/coast.svg"))
        .paint_at(ui, Rect::from_min_size(rect.right_bottom() - art, art));
    let painter = ui.painter();
    let left = rect.left() + edge;
    let name = painter.text(
        egui::pos2(left, rect.top() + top),
        Align2::LEFT_TOP,
        APP,
        FontId::new(size, crate::theme::bold()),
        pal.text_bright,
    );
    let width = rect.width() - art.x - 2.0 * edge;
    let words = painter.layout(sentence.into(), FontId::proportional(13.5), pal.text, width);
    painter.galley(egui::pos2(left, name.bottom() + 4.0), words, pal.text);
}

fn title(ui: &mut Ui, pal: &Palette, words: &str) {
    wrapped(ui, heading(words, 20.0, pal.text_bright));
}

fn your_name(ui: &mut Ui, pal: &Palette, state: &mut AppState, wrong: Option<&Wrong>) {
    let about = |field: fn(&Wrong) -> Option<&str>| wrong.and_then(field);
    title(ui, pal, "What should we call you?");
    let name = Field::new("Your name", &mut state.name_draft)
        .help(WHO_SEES_NAME)
        .error(about(|wrong| match wrong {
            Wrong::Name(why) => Some(why),
            _ => None,
        }))
        .show(ui, pal);
    // The first thing to do here, so typing works at once.
    if opened(ui, "name") {
        name.request_focus();
    }
    let known = state.known_server();
    let help = about_link(&state.link_draft, known.as_deref());
    // What follows the # lets somebody in.
    let hidden = state.link_draft.contains('#');
    let link = Field::new("Invitation link or server address", &mut state.link_draft)
        .hint("Paste it here")
        .help(&help)
        .error(about(|wrong| match wrong {
            Wrong::Link(why) => Some(why),
            _ => None,
        }));
    let link = if hidden { link.secret() } else { link };
    let link = link.show(ui, pal);
    let entered = ui.input(|input| input.key_pressed(Key::Enter));
    let [from_name, from_link] = [&name, &link].map(|field| entered && field.lost_focus());
    let go_on = Button::primary("Continue").size(Size::Large).full_width();
    let go_on = go_on.show(ui, pal).clicked();
    if let Some(Wrong::Profile(why)) = wrong {
        note(ui, pal, Tone::Error, why);
    }
    let sentence = "Joining as a guest? Open the room link in your browser.";
    note(ui, pal, Tone::Info, sentence);

    let Mode::FirstRun(step) = &mut state.mode else {
        return;
    };
    if name.changed() || link.changed() {
        step.typed();
    }
    let missing = known.is_none() && state.link_draft.trim().is_empty();
    if from_name && missing && !state.name_draft.trim().is_empty() {
        // Enter goes on to what is still missing.
        link.request_focus();
    } else if go_on || from_name || from_link {
        match introduce(state, known) {
            Ok(link) => state.introduced(link),
            Err(why) => {
                match why {
                    Wrong::Name(_) => name.request_focus(),
                    Wrong::Link(_) => link.request_focus(),
                    Wrong::Profile(_) => {}
                }
                if let Mode::FirstRun(step) = &mut state.mode {
                    step.refuse(why);
                }
            }
        }
    }
}

/// Where the second field leads, or what belongs there.
fn about_link(typed: &str, known: Option<&str>) -> String {
    match Pasted::read(typed, "") {
        Some(Pasted::Elsewhere(link)) => {
            let what = match &link {
                AppLink::Group { .. } => "You see the group before you join it.",
                AppLink::Device { .. } => {
                    "It brings in the groups of your other device, and your name if you enter none."
                }
            };
            format!("{}. {what}", is_for(&link, ""))
        }
        Some(room @ Pasted::Room { .. }) => room.about(""),
        _ => match known {
            Some(known) => format!(
                "Optional. Leave blank to connect to {}.",
                told_apart(known, "")
            ),
            None => "Paste a group or device link, or enter your server’s address.".into(),
        },
    }
}

fn your_code(ui: &mut Ui, pal: &Palette, state: &mut AppState) {
    let Some(identity) = &state.store.identity else {
        return;
    };
    title(ui, pal, &format!("Welcome, {}", identity.display_name()));
    let sentence = "Send this code to a friend so they can add you.";
    wrapped(ui, text(sentence, 13.5, pal.text));
    let code = identity.friend_code();
    copy_field(ui, pal, "Copy friend code", &code, Kind::Neutral);
    let sentence = "You can copy it again next to your name in the sidebar.";
    note(ui, pal, Tone::Info, sentence);
    let home = Button::primary("Go to Home").size(Size::Large).full_width();
    let home = home.show(ui, pal);
    // Enter goes on, as in the step before.
    if opened(ui, "code") {
        home.request_focus();
    }
    if home.clicked() {
        state.finish_first_run();
    }
}

/// True once, when this step shows for the first time.
fn opened(ui: &Ui, step: &str) -> bool {
    let id = egui::Id::new(("first run", step));
    !ui.data_mut(|data| std::mem::replace(data.get_temp_mut_or(id, false), true))
}

/// What to say when it is neither a link nor a server.
const NEITHER: &str = "That isn't a whole link or the address of a server. An address looks like \
                       https://clarity.example.";

/// The server that somebody named, and what else their link opens there.
/// `known` is the server of whoever names none.
pub(crate) fn way_in(
    typed: &str,
    known: Option<String>,
) -> Result<(String, Option<Pasted>), &'static str> {
    let found = Pasted::answer(typed, "");
    let server = match &found {
        Some(Pasted::Elsewhere(link)) => origin(link).to_owned(),
        Some(Pasted::Room { url, .. }) => server_address(url).ok_or(NEITHER)?,
        _ if lost_its_end(typed) => {
            return Err("That isn't a whole link. Copy all of it, and paste it here.");
        }
        code => {
            // Before the code, because some addresses have the letters of one.
            if let Some(server) = typed_server(typed) {
                return Ok((server, None));
            }
            let unknown = match code {
                Some(Pasted::Group(_)) => {
                    "This is only a code. Paste the whole link, or enter the address of the \
                     server here and the code later under Add a group."
                }
                Some(Pasted::Device(_)) => {
                    "This is only a code. Enter the address of your server here, and the code \
                     later in Settings, Linked devices. Copy link beside the code gives you both \
                     in one."
                }
                Some(Pasted::Friend(_)) => {
                    "This is a friend code. Enter the address of your server here, and add your \
                     friend after that."
                }
                None if typed.trim().is_empty() => {
                    "Paste the link that a friend sent you, or enter the address of your server."
                }
                _ => return Err(NEITHER),
            };
            known.ok_or(unknown)?
        }
    };
    Ok((server.clone(), Pasted::answer(typed, &server)))
}

/// Whether there is a link without what follows the `#`. A browser takes that
/// out of its address bar, so who copies the address there gets only a part.
/// Any other page still says which server it is on.
fn lost_its_end(typed: &str) -> bool {
    let half = |word: &str| {
        let address = word.split_once("://").map_or(word, |(_, rest)| rest);
        let page = address.split_once('/').map_or("", |(_, page)| page);
        let page = page.split(|c: char| !c.is_alphanumeric()).next();
        matches!(page, Some("join" | "link" | "r"))
    };
    typed.contains('#') || typed.split_whitespace().any(half)
}

/// Saves who this is, from what was typed. Returns what else the link opens.
fn introduce(state: &mut AppState, known: Option<String>) -> Result<Option<Pasted>, Wrong> {
    let name = state.name_draft.trim().to_owned();
    let found = way_in(&state.link_draft, known);
    // The other device brings the name along.
    let named = !name.is_empty() || matches!(found, Ok((_, Some(Pasted::Device(_)))));
    if !named {
        return Err(Wrong::Name("Enter a name to continue."));
    }
    let (server, link) = found.map_err(Wrong::Link)?;
    let profile = |error: &dyn std::fmt::Display| {
        Wrong::Profile(format!("Your profile wasn't saved: {error}"))
    };
    state.store.settings.signaling_server = server;
    state.store.settings.first_run = name.is_empty();
    // The field for it says so.
    state.store.settings.told_name_shows = true;
    state.store.persist_settings().map_err(|e| profile(&e))?;
    let identity = match state.store.identity.clone() {
        // It may be linked by now, or somebody has its friend code.
        Some(mut identity) => {
            identity.set_display_name(name);
            identity
        }
        // The device gets a name in the settings, or goes by what it is.
        None => clarity_identity::Identity::create(name, "").map_err(|error| profile(&error))?,
    };
    let saved = state.store.save_identity(identity);
    saved.map(|()| link).map_err(|error| profile(&error))
}

#[cfg(test)]
mod tests {
    use super::*;

    const HERE: &str = "https://clarity.example";
    const CODE: &str = "0123456789abcdef0123456789abcdef";

    fn enter(typed: &str) -> Result<(String, Option<Pasted>), &'static str> {
        way_in(typed, None)
    }

    #[test]
    fn a_link_names_its_server_and_is_followed_there() {
        let group = Some(Pasted::Group(CODE.into()));
        for link in [
            format!("{HERE}/join#{CODE}"),
            format!(" clarity.example/join#{CODE}\n"),
            format!("clarity-share:{HERE}/join#{CODE}"),
            format!("Come in: {HERE}/join#{CODE} See you there"),
        ] {
            assert_eq!(enter(&link), Ok((HERE.into(), group.clone())), "{link}");
        }
        let device = Some(Pasted::Device("K7QM4RTX9P".into()));
        let link = format!("{HERE}/link#K7QM4RTX9P");
        assert_eq!(enter(&link), Ok((HERE.into(), device)));
        let url = format!("{HERE}/r/one?access=approval#secret");
        let room = Some(Pasted::Room {
            url: url.clone(),
            on: None,
        });
        for text in [url.clone(), format!("Come and watch: {url} See you there")] {
            assert_eq!(enter(&text), Ok((HERE.into(), room.clone())), "{text}");
        }
        // The link counts and not the server that the app came with.
        let known = Some("https://friends.example".to_owned());
        let link = format!("{HERE}/join#{CODE}");
        assert_eq!(way_in(&link, known), Ok((HERE.into(), group)));
    }

    #[test]
    fn an_address_leads_to_its_server_and_nothing_else() {
        let pages = ["", "/", "/friends", "/groups/crew?from=mail"];
        for page in pages {
            let address = format!("{HERE}{page}");
            assert_eq!(enter(&address), Ok((HERE.into(), None)), "{page}");
        }
        assert_eq!(enter(" clarity.example "), Ok((HERE.into(), None)));
        // This one has the ten letters of a code for a device.
        let server = "https://chat.maxx.de".to_owned();
        assert_eq!(enter("chat.maxx.de"), Ok((server, None)));
        assert_eq!(enter("my server"), Err(NEITHER));
    }

    #[test]
    fn a_code_or_a_part_of_one_is_never_taken_for_a_server() {
        let known = || Some(HERE.to_owned());
        let device = Some(Pasted::Device("K7QM4RTX9P".into()));
        for code in ["K7QM4-RTX9P", "k7qm4-rtx9p", "K7qm4rtx9p", "k7qm4 rtx9p."] {
            let why = enter(code).expect_err(code);
            assert!(why.starts_with("This is only a code."), "{code}: {why}");
            assert_eq!(way_in(code, known()), Ok((HERE.into(), device.clone())));
        }
        for part in [
            &CODE[1..],
            "K7QM4-RTX9",
            "k7qm4rtx90",
            "7BAZ-XB6X",
            "clarity",
        ] {
            for known in [None, known()] {
                assert_eq!(way_in(part, known), Err(NEITHER), "{part}");
            }
        }
    }

    #[test]
    fn a_link_that_lost_its_end_is_not_taken_for_a_server() {
        for link in ["/join", "/join#", "/join#0123", "/link", "/r/one", "/#x"] {
            for server in [HERE, "clarity.example", " clarity.example"] {
                for text in [
                    format!("{server}{link} "),
                    format!("Come in: {server}{link} See you there."),
                    format!("Come in ({server}{link})"),
                ] {
                    let why = enter(&text).expect_err(&text);
                    assert!(why.starts_with("That isn't a whole link."), "{text}: {why}");
                }
            }
        }
    }

    #[test]
    fn a_code_alone_needs_a_server_that_is_known() {
        let known = || Some(HERE.to_owned());
        let group = Some(Pasted::Group(CODE.into()));
        for (code, found) in [
            (CODE, group),
            ("K7QM4-RTX9P", Some(Pasted::Device("K7QM4RTX9P".into()))),
        ] {
            let why = enter(code).expect_err(code);
            assert!(why.starts_with("This is only a code."), "{why}");
            assert_eq!(way_in(code, known()), Ok((HERE.into(), found)));
        }
        let why = enter(" ").expect_err("nothing was entered");
        assert!(why.starts_with("Paste the link"), "{why}");
        assert_eq!(way_in(" ", known()), Ok((HERE.into(), None)));
    }
}
