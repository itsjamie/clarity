//! The People tab: who presents, who watches and how well the picture reaches them.

use clarity_client::REDUCED_VIDEO_KBPS;
use clarity_client::presenter::PresenterCommand;
use clarity_client::viewer::ViewerCommand;
use clarity_protocol::{CHAT_MAX_SENDER_CHARACTERS, SharingState};
use eframe::egui::{Align, Color32, FontId, Key, Label, Layout, Rect, Sense, Ui, UiBuilder, vec2};

use super::{Focus, Sheet, place, takes_focus};
use crate::chrome::doing;
use crate::groups::Roster;
use crate::host::PresenterView;
use crate::icons::Icon;
use crate::names::Names;
use crate::presenter::audience;
use crate::state::{AppState, JoinRequest, Session, ViewerCard};
use crate::theme::{Palette, medium};
use crate::ui::{
    self, Button, Field, IconButton, Presence, Tone, keyed, note, person_name, plain, popover,
    section, text,
};

/// How well the picture reaches someone, worst first.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum Quality {
    /// They are in, but nothing reaches them yet.
    Connecting,
    /// Some of it gets lost on the way.
    Weak,
    /// Smaller than it could be, to stay smooth.
    Reduced,
    Good,
}

impl Quality {
    /// `ceiling` is the most that is sent to anyone, in kbps.
    pub fn of(viewer: &ViewerCard, ceiling: u32) -> Self {
        let lost = super::room_stats::loss(viewer.packets_lost, viewer.packets_sent);
        if !viewer.connected {
            Self::Connecting
        } else if lost.is_some_and(super::room_stats::is_high) {
            Self::Weak
        } else if viewer.target_kbps > 0 && viewer.target_kbps < ceiling {
            Self::Reduced
        } else {
            Self::Good
        }
    }

    pub fn words(self) -> &'static str {
        match self {
            Self::Connecting => "Connecting…",
            Self::Weak => "Weak connection",
            Self::Reduced => "Softer picture to keep up",
            Self::Good => "Good connection",
        }
    }

    pub fn color(self, pal: &Palette) -> Color32 {
        match self {
            Self::Weak => pal.amber,
            Self::Connecting | Self::Reduced | Self::Good => pal.text_dim,
        }
    }
}

/// The most that this app sends to anyone now.
pub(super) fn ceiling(state: &AppState, view: &PresenterView) -> u32 {
    if state.room.data_saver.on {
        view.target_ceiling_kbps.min(REDUCED_VIDEO_KBPS)
    } else {
        view.target_ceiling_kbps
    }
}

/// Somebody who asks to come into your room, as far as this app knows them.
pub struct Caller<'a> {
    pub name: &'a str,
    /// The server knows it only of people who prove it.
    pub code: Option<&'a str>,
    pub friend: bool,
}

impl<'a> Caller<'a> {
    /// For whoever has no code.
    pub const UNKNOWN: &'static str = "Anyone with the link can ask, under any name.";

    pub fn new(request: &'a JoinRequest, names: Names<'a>) -> Self {
        let code = request.friend_code.as_deref();
        Self {
            name: called(names, code, request.name.as_deref().unwrap_or("Guest")),
            code,
            friend: code.is_some_and(|code| names.is_confirmed_friend(code)),
        }
    }

    /// What distinguishes callers with the same name when answering a request.
    pub fn detail(&self) -> String {
        match self.code {
            Some(code) if self.friend => format!("Friend, {code}"),
            Some(code) => code.to_owned(),
            None => Self::UNKNOWN.to_owned(),
        }
    }
}

/// Anyone can type any name, so whoever this app knows goes by the name they have here.
pub(super) fn called<'a>(names: Names<'a>, code: Option<&str>, typed: &'a str) -> &'a str {
    code.and_then(|code| names.known(code)).unwrap_or(typed)
}

/// Everyone who watches: their connection, their name and how they receive the picture. By name,
/// because the list would jump if trouble moved anyone.
pub(super) fn watching<'a>(
    view: &'a PresenterView,
    names: Names<'a>,
) -> Vec<(&'a str, &'a str, &'a ViewerCard)> {
    let mut viewers: Vec<_> = view
        .viewers
        .iter()
        .map(|(peer_id, viewer)| {
            let name = called(names, viewer.friend_code.as_deref(), &viewer.name);
            (peer_id.as_str(), name, viewer)
        })
        .collect();
    viewers.sort_by_key(|(peer_id, name, _)| (name.to_lowercase(), *peer_id));
    viewers
}

/// How many people are in a room, with whoever has it.
pub(super) fn here(count: usize) -> String {
    match count {
        0 | 1 => "Only you here".to_owned(),
        count => format!("{count} here"),
    }
}

pub(super) fn show(ui: &mut Ui, pal: &Palette, state: &mut AppState, people: &Roster) {
    ui.spacing_mut().item_spacing.y = 0.0;
    let name = state.name_in_room();
    let mut remove = None;
    match &state.session {
        Session::None => {}
        Session::Hosting { link, view } => {
            section(ui, pal, &here(view.connected_viewers() + 1), |_| ());
            let sharing = doing(view.sharing().unwrap_or(SharingState::Idle));
            let policy = audience(link.access_policy);
            let ceiling = ceiling(state, view);
            let viewers: Vec<_> = watching(view, people.names(&state.store))
                .into_iter()
                .map(|(peer_id, name, viewer)| {
                    let quality = Quality::of(viewer, ceiling);
                    (peer_id.to_owned(), name.to_owned(), quality)
                })
                .collect();
            own_row(ui, pal, state, &name, sharing);
            for (peer_id, name, quality) in viewers {
                let person = Person {
                    name: &name,
                    you: false,
                    words: quality.words(),
                    color: quality.color(pal),
                };
                keyed(ui, &peer_id, |ui| {
                    person.show(ui, pal, |ui| {
                        let label = format!("Options for {name}");
                        let more = IconButton::new(Icon::More, &label).size(28.0).show(ui, pal);
                        ui::menu(ui, pal, &more, |ui| {
                            let remove_them = format!("Remove {name}");
                            let icon = Some(Icon::PersonRemove);
                            if ui::menu_danger(ui, pal, icon, &remove_them).clicked() {
                                remove = Some((peer_id.clone(), name.clone()));
                            }
                        });
                    });
                });
            }
            ui.add_space(12.0);
            inset(ui, |ui| note(ui, pal, Tone::Info, &format!("{policy}.")));
        }
        Session::Watching { view, .. } => {
            let count = view.here.map(|count| here(count as usize));
            section(ui, pal, count.as_deref().unwrap_or("In this room"), |_| ());
            Person {
                name: view.presenter_first(),
                you: false,
                words: match view.sharing {
                    _ if !view.presenter_connected => "Away",
                    Some(sharing) => doing(sharing),
                    None => "",
                },
                color: pal.text_dim,
            }
            .show(ui, pal, |_| ());
            own_row(ui, pal, state, &name, "");
            ui.add_space(12.0);
            inset(ui, |ui| {
                note(
                    ui,
                    pal,
                    Tone::Info,
                    "Only the presenter sees who else is here.",
                )
            });
        }
    }
    if let Some((peer_id, name)) = remove {
        state.room.sheet = Sheet::Remove { peer_id, name };
    }
}

/// Lines something up with the names of the sections.
pub(super) fn inset<R>(ui: &mut Ui, add: impl FnOnce(&mut Ui) -> R) -> R {
    let bounds = ui.available_rect_before_wrap().shrink2(vec2(8.0, 0.0));
    ui.scope_builder(UiBuilder::new().max_rect(bounds), add)
        .inner
}

/// One line about someone. Only the control at its end can be used.
struct Person<'a> {
    name: &'a str,
    you: bool,
    /// Below the name. May be empty.
    words: &'a str,
    color: Color32,
}

impl Person<'_> {
    fn show(self, ui: &mut Ui, pal: &Palette, trailing: impl FnOnce(&mut Ui)) {
        const HEIGHT: f32 = 48.0;
        let size = vec2(ui.available_width(), HEIGHT);
        let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
        let bounds = rect.shrink2(vec2(8.0, 0.0));
        let line = Layout::left_to_right(Align::Center);
        let mut row = ui.new_child(UiBuilder::new().max_rect(bounds).layout(line));
        row.spacing_mut().item_spacing.x = 10.0;
        ui::avatar_with(&mut row, pal, 32.0, self.name, Presence::None);
        let words = bounds.with_min_x(row.cursor().left());
        let about = |ui: &mut Ui, words: Rect| {
            place::column(ui, words, words.width(), |ui| {
                ui.spacing_mut().item_spacing = vec2(6.0, 1.0);
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 4.0;
                    let you = self.you.then_some(pal.text_dim);
                    let look = (FontId::new(13.5, medium()), pal.text_bright);
                    let room = ui.available_width();
                    for part in person_name(ui, self.name, you, look, room).0 {
                        ui.add(Label::new(part).selectable(false));
                    }
                });
                if !self.words.is_empty() {
                    ui.add(plain(text(self.words, 12.5, self.color)).truncate());
                }
            });
        };
        place::split(ui, words, 8.0, about, trailing);
    }
}

/// This user, who can go by another name in this room.
fn own_row(ui: &mut Ui, pal: &Palette, state: &mut AppState, name: &str, words: &str) {
    let person = Person {
        name,
        you: true,
        words,
        color: pal.text_dim,
    };
    person.show(ui, pal, |ui| {
        let edit = IconButton::new(Icon::Pencil, "Change your name")
            .size(28.0)
            .show(ui, pal);
        takes_focus(state, Focus::People, &edit);
        if state.room.takes_pose("name") {
            ui::open_popover(&edit);
            state.room.name_draft = name.to_owned();
        }
        if edit.clicked() {
            state.room.name_draft = name.to_owned();
            state.room.focus = Some(Focus::Name);
        }
        popover(ui, pal, &edit, 240.0, |ui| name_form(ui, pal, state));
    });
}

fn name_form(ui: &mut Ui, pal: &Palette, state: &mut AppState) {
    ui.spacing_mut().item_spacing.y = 12.0;
    let field = Field::new("Your name in this room", &mut state.room.name_draft)
        .limit(CHAT_MAX_SENDER_CHARACTERS)
        .help("Your profile keeps its name.")
        .show(ui, pal);
    takes_focus(state, Focus::Name, &field);
    let name = state.room.name_draft.trim().to_owned();
    let enter = field.lost_focus() && ui.input(|input| input.key_pressed(Key::Enter));
    let save = Button::primary("Save")
        .enabled(!name.is_empty())
        .full_width()
        .show(ui, pal);
    if name.is_empty() || !(enter || save.clicked()) {
        return;
    }
    match &state.session {
        Session::None => {}
        Session::Hosting { link, .. } => {
            link.command(PresenterCommand::SetDisplayName(name.clone()));
        }
        Session::Watching { link, .. } => link.command(ViewerCommand::SetDisplayName(name.clone())),
    }
    state.room.name = Some(name);
    ui::close_layer(ui);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_connection_is_judged_by_its_worst_trouble() {
        let good = ViewerCard {
            connected: true,
            target_kbps: 6000,
            packets_lost: Some(0),
            packets_sent: Some(1000),
            ..Default::default()
        };
        assert_eq!(Quality::of(&good, 6000), Quality::Good);
        let reduced = ViewerCard {
            target_kbps: 2500,
            ..good.clone()
        };
        assert_eq!(Quality::of(&reduced, 6000), Quality::Reduced);
        let lossy = ViewerCard {
            packets_lost: Some(14),
            ..reduced
        };
        assert_eq!(Quality::of(&lossy, 6000), Quality::Weak);
        let gone = ViewerCard {
            connected: false,
            ..lossy
        };
        assert_eq!(Quality::of(&gone, 6000), Quality::Connecting);
        let unknown = ViewerCard {
            target_kbps: 0,
            packets_lost: None,
            ..good
        };
        assert_eq!(Quality::of(&unknown, 6000), Quality::Good);
    }
}
