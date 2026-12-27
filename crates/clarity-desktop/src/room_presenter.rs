//! The presenter's side of the room: this app hosts it.

use std::time::Instant;

use clarity_client::{OutgoingAudio, presenter::PresenterCommand};
use eframe::egui::{
    self, Align, Context, Layout, Margin, PointerButton, Rect, Response, ScrollArea, Sense, Ui,
    UiBuilder, accesskit, vec2,
};

use super::room_people::{Caller, here};
use super::room_stage::{message, paint_pointer, paint_video, stage, video_bounds};
use super::{
    Focus, Parts, Pill, RoomUi, Sheet, Side, Tab, Title, fit, place, surface, tool, way_back,
};
use crate::groups::{Groups, Roster};
use crate::host::{HostEnd, HostStage, OpenRoom, Pointer, PresenterView, Problem, RoomSound};
use crate::icons::{self, Icon};
use crate::left_room::in_words;
use crate::names::{self, Names};
use crate::presenter::{AudioScope, PresenterLink, access, audience, removal, watchers};
use crate::screen_tools::{Look, QUALITY, SAVE};
use crate::share_check::{Gap, UNAVAILABLE};
use crate::state::{AppState, JoinRequest, Session, StageFit, UNREACHABLE};
use crate::theme::Palette;
use crate::ui::{
    self, Button, Choice, Confirm, CopyButton, IconButton, Kind, Presence, Size, Tone, answered,
    banner, card, describe, keyed, meter, mono_text, note, plain, popover, settings_group,
    settings_row, strong, switch_row, tag, text,
};

pub(super) struct Presenter;

fn room(state: &AppState) -> Option<(&PresenterLink, &PresenterView)> {
    match &state.session {
        Session::Hosting { link, view } => Some((link, view)),
        _ => None,
    }
}

/// What is shared, for the end of a sentence.
fn source(link: &PresenterLink) -> &str {
    match link.source_label.as_str() {
        "" => "your screen",
        label => label,
    }
}

/// Why another source could not take over from the one that is still shared, or paused.
fn kept(view: &PresenterView) -> Option<&Problem> {
    let shared = matches!(view.stage(), HostStage::Live { .. } | HostStage::Paused);
    view.problem.as_ref().filter(|_| shared)
}

impl Side for Presenter {
    fn title(&self, state: &AppState) -> Title {
        let Some((link, view)) = room(state) else {
            return Title::default();
        };
        let stage = view.stage();
        let phrase = match stage {
            HostStage::Live { .. } => match view
                .receipt
                .news(Instant::now())
                .and_then(|id| view.viewers.get(id))
                .filter(|card| card.connected)
            {
                Some(card) => format!("{} can see your screen", card.name),
                None => format!("Sharing {}", source(link)),
            },
            HostStage::Idle | HostStage::Choosing | HostStage::Starting => "Not sharing".to_owned(),
            // The pill or the stage says it.
            HostStage::Paused
            | HostStage::Opening
            | HostStage::Closing
            | HostStage::Ended { .. } => String::new(),
        };
        let pill = match stage {
            HostStage::Paused => Pill::Paused,
            _ if view.live() => Pill::Live,
            _ => Pill::None,
        };
        let mut facts = Vec::new();
        if view.can_chat() {
            facts.push(here(view.connected_viewers() + 1));
            facts.extend(view.countdown.as_ref().map(|left| left.label()));
        }
        Title {
            name: "Your room".to_owned(),
            pill,
            phrase,
            access: view.can_chat().then(|| access(link.access_policy)),
            facts,
        }
    }

    fn parts(&self, state: &AppState) -> Parts {
        let Some((_, view)) = room(state) else {
            return Parts::default();
        };
        let shares = matches!(view.stage(), HostStage::Live { .. } | HostStage::Paused);
        let over = matches!(view.stage(), HostStage::Closing | HostStage::Ended { .. });
        let asked = |open: &OpenRoom| !open.requests.is_empty();
        Parts {
            picture: view.stage() == (HostStage::Live { picture: true }),
            tabs: Tab::of(&state.session),
            controls: shares,
            shared: shares,
            notices: !over
                && (view.offline()
                    || kept(view).is_some()
                    || view.sound.missing()
                    || view.open().is_some_and(asked)),
            step: over || view.stage() == HostStage::Idle,
        }
    }

    /// While nothing is shared this button is on the stage instead.
    fn invite(&self, ui: &mut Ui, pal: &Palette, state: &mut AppState) {
        let Some((view, open)) = room(state).and_then(|(_, view)| Some((view, view.open()?)))
        else {
            return;
        };
        let live = match view.stage() {
            HostStage::Live { .. } => true,
            HostStage::Paused => false,
            _ => return,
        };
        let alone = view.connected_viewers() == 0 && open.requests.is_empty();
        let copy = CopyButton::new("Copy invite link", &open.viewer_url).kind(if live && alone {
            Kind::Primary
        } else {
            Kind::Neutral
        });
        let copy = if ui.ctx().content_rect().width() < 1100.0 {
            copy.icon_only()
        } else {
            copy
        };
        keyed(ui, "invite", |ui| copy.show(ui, pal));
    }

    fn options(&self, ui: &mut Ui, pal: &Palette, state: &mut AppState) {
        let Some((_, view)) = room(state).filter(|(_, view)| view.can_chat()) else {
            return;
        };
        let stays = view.stays_until(Instant::now()).is_some();
        // Nobody is asked when there is nothing to stop and nobody to leave behind.
        let asks = view.takes_frames() || view.connected_viewers() > 0;
        let trigger = IconButton::new(Icon::More, "Room options");
        let trigger = keyed(ui, "options", |ui| trigger.show(ui, pal));
        if state.room.takes_pose("options") {
            ui::open_menu(&trigger);
        }
        ui::menu(ui, pal, &trigger, |ui| {
            if ui::menu_item(ui, pal, Some(Icon::Info), "Room details").clicked() {
                state.room.sheet = Sheet::Details;
            }
            ui::menu_separator(ui, pal);
            if stays && ui::menu_item(ui, pal, Some(Icon::Leave), "Leave room").clicked() {
                match asks {
                    true => state.room.sheet = Sheet::Leave,
                    false => state.leave_session(),
                }
            }
            if ui::menu_danger(ui, pal, Some(Icon::Close), "Close room").clicked() {
                state.room.sheet = Sheet::Close;
            }
        });
    }

    fn notices(&self, ui: &mut Ui, pal: &Palette, state: &mut AppState, people: &Roster) {
        let mut answer = None;
        let Session::Hosting { link, view } = &mut state.session else {
            return;
        };
        if view.offline() {
            let watched =
                matches!(view.stage(), HostStage::Live { .. }) && view.connected_viewers() > 0;
            let lost = match watched {
                true => format!("{UNREACHABLE} Whoever is watching still sees your screen."),
                false => UNREACHABLE.to_owned(),
            };
            banner(ui, pal, Tone::Warning, &lost, None);
        }
        if let Some(problem) = kept(view) {
            let what = match problem.reason {
                Some(_) => "Couldn't change the source",
                None => problem.text.as_str(),
            };
            let failed = match view.stage() {
                HostStage::Paused => format!("{what}. Sharing is still paused."),
                _ => format!("{what}. You're still sharing {}.", source(link)),
            };
            let dismiss = keyed(ui, "kept", |ui| {
                banner(ui, pal, Tone::Error, &failed, Some("Dismiss"))
            });
            if dismiss.is_some_and(|button| button.clicked()) {
                view.problem = None;
            }
        }
        if view.sound.missing() {
            let words = without_sound(&link.audio_scope);
            let dismiss = keyed(ui, "without sound", |ui| {
                banner(ui, pal, Tone::Info, &words, Some("Dismiss"))
            });
            if dismiss.is_some_and(|button| button.clicked()) {
                view.sound.dismiss();
            }
        }
        if let Some(open) = view.open().filter(|open| !open.requests.is_empty()) {
            let names = people.names(&state.store);
            let full = view.full();
            answer = keyed(ui, "requests", |ui| {
                requests(ui, pal, open, full, names, &mut state.room)
            });
        } else {
            state.room.all_requests = false;
        }
        if let Some((peer_id, admit)) = answer {
            state.answer_request(peer_id, admit);
        }
    }

    fn stage(
        &self,
        ui: &mut Ui,
        pal: &Palette,
        state: &mut AppState,
        _: &mut Groups,
        clear: Rect,
    ) -> Response {
        let area = ui.max_rect();
        let picture = self.parts(state).picture;
        let over = stage(ui, picture.then_some(("Your screen", Sense::hover())));
        ui.painter().rect_filled(area, 0, surface(pal, picture));
        if picture && let Session::Hosting { link, view } = &mut state.session {
            link.refresh(ui.ctx(), &mut view.picture);
        }
        let Some((link, view)) = room(state) else {
            return over;
        };
        if picture && let (Some(texture), Some(pixels)) = (view.picture.texture(), view.pixels()) {
            // Exactly what viewers see.
            let bounds = video_bounds(area, pixels, StageFit::Fit, ui.pixels_per_point());
            paint_video(ui.painter(), area, bounds, texture);
            paint_pointer(ui.painter(), area, bounds, &view.pointer);
            return over;
        }
        let gap = state.room.check.gap();
        let back = state.room_return.label();
        match words(ui, pal, clear, link, view, gap, back) {
            None => {}
            Some(Act::Share) => state.start_share(),
            Some(Act::Cancel) => state.stop_share(),
            Some(Act::Leave) => state.leave_session(),
            Some(Act::CheckAgain) => state.room.check.check_again(),
            Some(Act::OpenAnother) => {
                state.leave_session();
                state.open_create();
            }
        }
        over
    }

    fn controls(&self, ui: &mut Ui, pal: &Palette, state: &mut AppState, at: (Look, f32)) {
        let (at, width) = at;
        let Some((link, view)) = room(state) else {
            return;
        };
        let paused = view.stage() == HostStage::Paused;
        let picking = view.open().is_some_and(|open| open.share.busy());
        let bars = (!link.audio_scope.silent()).then_some(0.0);
        // Which words fit. It is wider than "Pause", which so changes nothing about the others.
        let fits = |change, all| {
            let row = [
                tool(at, Icon::Play, "Resume", true),
                tool(at, Icon::Window, "Change source", change),
                tool(at, Icon::Pointer, "Pointers", all),
                tool(at, Icon::Speaker, "Sound", all).level(bars),
                tool(at, Icon::Signal, "Quality", all),
                stop(at),
            ];
            fit(ui, width, &row)
        };
        let (change, all) = (fits(true, false), fits(true, true));
        if paused {
            // What to do next has its word everywhere.
            let resume = tool(Look::Bar, Icon::Play, "Resume", true).kind(Kind::Primary);
            if resume.size(size(at)).show(ui, pal).clicked() {
                state.resume_share();
            }
        } else if tool(at, Icon::Pause, "Pause", true).show(ui, pal).clicked() {
            state.pause_share();
        }
        let change = tool(at, Icon::Window, "Change source", change).busy(picking);
        if change.show(ui, pal).clicked() {
            state.start_share();
        }
        pointers(ui, pal, state, (at, all));
        sound(ui, pal, state, (at, all));
        quality(ui, pal, state, (at, all));
        way_back(ui, pal, state);
        if at == Look::Over && stop(at).show(ui, pal).clicked() {
            state.stop_share();
        }
    }

    fn end(&self, ui: &mut Ui, pal: &Palette, state: &mut AppState) {
        if stop(Look::Bar).show(ui, pal).clicked() {
            state.stop_share();
        }
    }

    fn sheets(&self, ctx: &Context, pal: &Palette, state: &mut AppState) {
        match state.room.sheet.clone() {
            Sheet::None => {}
            Sheet::Details => {
                if details(ctx, pal, state) {
                    state.room.sheet = Sheet::None;
                }
            }
            Sheet::Leave => {
                let now = Instant::now();
                let left = room(state).and_then(|(_, view)| Some((view, view.stays_until(now)?)));
                let Some((view, closes)) = left else {
                    // Nothing would lead back any more.
                    state.room.sheet = Sheet::None;
                    return;
                };
                let stops = match view.takes_frames() {
                    true => "Sharing stops. ",
                    false => "",
                };
                let time = in_words(closes - now);
                let body = format!("{stops}The room stays open for {time}, so you can come back.");
                let choice = Confirm::new("leave-room", "Leave your room?", &body, "Leave room")
                    .show(ctx, pal);
                if choice.is_some() {
                    state.room.sheet = Sheet::None;
                }
                if choice == Some(Choice::Confirm) {
                    state.leave_session();
                }
            }
            Sheet::Close => {
                let alone = room(state).is_none_or(|(_, view)| view.connected_viewers() == 0);
                let body = if alone {
                    "The invite link stops working."
                } else {
                    "Everyone is disconnected and the invite link stops working."
                };
                let choice = Confirm::new("close-room", "Close this room?", body, "Close room")
                    .danger()
                    .show(ctx, pal);
                if choice.is_some() {
                    state.room.sheet = Sheet::None;
                }
                if choice == Some(Choice::Confirm) {
                    state.close_room();
                }
            }
            Sheet::Remove { peer_id, name } => {
                let policy = room(state)
                    .filter(|(_, view)| view.viewers.contains_key(&peer_id))
                    .map(|(link, _)| link.access_policy);
                let Some(policy) = policy else {
                    // Nobody is there to remove, and their menu button is gone too.
                    state.room.sheet = Sheet::None;
                    state.room.focus = Some(Focus::People);
                    return;
                };
                let remove = format!("Remove {name}");
                let title = format!("{remove}?");
                let choice = Confirm::new("remove-viewer", &title, removal(policy), &remove)
                    .danger()
                    .show(ctx, pal);
                if choice.is_some() {
                    state.room.sheet = Sheet::None;
                }
                if choice == Some(Choice::Confirm) {
                    state.room.focus = Some(Focus::People);
                    if let Session::Hosting { link, .. } = &state.session {
                        link.command(PresenterCommand::KickViewer(peer_id));
                    }
                }
            }
        }
    }
}

/// Of a control with a word.
fn size(at: Look) -> Size {
    match at {
        Look::Bar => Size::Large,
        Look::Over => Size::Regular,
    }
}

fn stop(at: Look) -> Button<'static> {
    let stop = Button::danger("Stop sharing").icon(Icon::StopShare);
    stop.size(size(at))
}

/// What someone chose on the stage. Done after drawing, which holds on to the session.
enum Act {
    Share,
    /// The pick, or the share that is starting.
    Cancel,
    Leave,
    CheckAgain,
    OpenAnother,
}

fn words(
    ui: &mut Ui,
    pal: &Palette,
    clear: Rect,
    link: &PresenterLink,
    view: &PresenterView,
    gap: Option<&Gap>,
    back: &str,
) -> Option<Act> {
    let mut act = None;
    let cancel = |ui: &mut Ui, then: Act| {
        let button = Button::new("Cancel").size(Size::Large).show(ui, pal);
        button.clicked().then_some(then)
    };
    if let (HostStage::Idle, Some(gap)) = (view.stage(), gap) {
        let icon = Some(Icon::Warning);
        let why = gap.words().join(" ");
        return message(ui, pal, clear, icon, UNAVAILABLE, &why, |ui| {
            let again = Button::new("Check again").size(Size::Large);
            again.show(ui, pal).clicked().then_some(Act::CheckAgain)
        });
    }
    match view.stage() {
        HostStage::Opening => {
            let title = "Opening your room…";
            act = message(ui, pal, clear, None, title, "", |ui| cancel(ui, Act::Leave));
        }
        HostStage::Idle => {
            let audience = format!("{}.", audience(link.access_policy));
            let (icon, title, body) = match &view.problem {
                Some(problem) => (
                    Icon::Warning,
                    problem.text.as_str(),
                    problem
                        .help
                        .unwrap_or("Nobody sees your screen until you share again."),
                ),
                None => (Icon::ShareScreen, "Share your screen", audience.as_str()),
            };
            let link = view.open().map(|open| open.viewer_url.as_str());
            message(ui, pal, clear, Some(icon), title, body, |ui| {
                let stack = Layout::top_down_justified(Align::Center);
                ui.allocate_ui_with_layout(vec2(200.0, ui.available_height()), stack, |ui| {
                    ui.spacing_mut().item_spacing.y = 8.0;
                    let share = Button::primary("Share screen")
                        .icon(Icon::ShareScreen)
                        .size(Size::Large);
                    if share.show(ui, pal).clicked() {
                        act = Some(Act::Share);
                    }
                    if let Some(link) = link {
                        CopyButton::new("Copy invite link", link)
                            .size(Size::Large)
                            .show(ui, pal);
                    }
                });
            });
        }
        HostStage::Choosing => {
            let icon = Some(Icon::ShareScreen);
            let title = "Choose what to share";
            act = message(ui, pal, clear, icon, title, "", |ui| {
                cancel(ui, Act::Cancel)
            });
        }
        HostStage::Starting => {
            let title = "Starting to share…";
            act = message(ui, pal, clear, None, title, "", |ui| {
                cancel(ui, Act::Cancel)
            });
        }
        HostStage::Live { .. } => {
            let title = "Waiting for the picture…";
            let body = "A minimized window has no picture until you open it.";
            message(ui, pal, clear, None, title, body, |_| ());
        }
        HostStage::Paused => {
            let icon = Some(Icon::Pause);
            let title = "Sharing is paused";
            let body = "Nobody sees or hears anything until you resume.";
            message(ui, pal, clear, icon, title, body, |_| ());
        }
        HostStage::Closing => {
            message(ui, pal, clear, None, "Closing your room…", "", |_| ());
        }
        HostStage::Ended { end, opened } => {
            let icon = match end {
                HostEnd::Closed => Icon::Leave,
                HostEnd::Expired => Icon::Clock,
                HostEnd::CloseUnconfirmed
                | HostEnd::Lost
                | HostEnd::CreateFailed(_)
                | HostEnd::Failed(_) => Icon::Warning,
            };
            let title = end.headline(opened);
            act = message(ui, pal, clear, Some(icon), title, end.detail(), |ui| {
                let retry = end.can_retry(opened);
                let again = Button::primary("Try again").size(Size::Large);
                if retry && again.show(ui, pal).clicked() {
                    return Some(Act::OpenAnother);
                }
                let kind = if retry { Kind::Neutral } else { Kind::Primary };
                let leave = Button::new(back).kind(kind).size(Size::Large);
                leave.show(ui, pal).clicked().then_some(Act::Leave)
            });
        }
    }
    act
}

/// Where the controls stand, and whether there is room for their words.
type Room = (Look, bool);

fn pointers(ui: &mut Ui, pal: &Palette, state: &mut AppState, (at, word): Room) {
    let Session::Hosting { view, .. } = &mut state.session else {
        return;
    };
    let pointers = tool(at, Icon::Pointer, "Pointers", word)
        .pressed(!matches!(view.pointer, Pointer::Off))
        .hint("Let people point at your screen");
    if pointers.show(ui, pal).clicked() {
        view.pointer.toggle();
    }
}

/// A control whose settings are in a popover beside it.
fn settings(
    ui: &mut Ui,
    pal: &Palette,
    state: &mut AppState,
    button: Button,
    pose: &str,
    add: impl FnOnce(&mut Ui, &mut AppState),
) {
    let trigger = button.show(ui, pal);
    if state.room.takes_pose(pose) {
        ui::open_popover(&trigger);
    }
    popover(ui, pal, &trigger, 280.0, |ui| {
        ui.spacing_mut().item_spacing.y = 8.0;
        add(ui, state);
    });
}

fn sound(ui: &mut Ui, pal: &Palette, state: &mut AppState, (at, word): Room) {
    let Some((link, view)) = room(state) else {
        return;
    };
    let (sound, words) = hears(&link.audio_scope, view);
    let icon = match sound {
        true => Icon::Speaker,
        false => Icon::SpeakerOff,
    };
    let dbfs = view.sound.heard().and_then(OutgoingAudio::dbfs);
    let dbfs = dbfs.filter(|_| sound);
    let fixed = link.audio_scope.silent();
    let on = view.sound != RoomSound::Off;
    let level = dbfs.map_or(0.0, loudness);
    let button = tool(at, icon, "Sound", word)
        .hint(&words)
        .level((!fixed).then_some(level));
    settings(ui, pal, state, button, "sound", |ui, state| {
        if fixed {
            ui.add(egui::Label::new(text(&words, 13.5, pal.text)).wrap());
            note(ui, pal, Tone::Info, "Set when you create a room.");
            return;
        }
        if switch_row(ui, pal, on, "Share sound", &words) {
            state.switch_sound();
        }
        if let Some(dbfs) = dbfs {
            let quiet = dbfs <= QUIET;
            let words = if quiet { "Quiet now" } else { "Playing" };
            meter(ui, pal, "Sound level", level, words);
        }
    });
}

/// In decibels below full scale.
const QUIET: i16 = -60;

/// From 0 to 1.
fn loudness(dbfs: i16) -> f32 {
    (f32::from(dbfs) / -f32::from(QUIET) + 1.0).clamp(0.0, 1.0)
}

/// Whether any sound can reach the others now, also while it is quiet, and what that is. The icon,
/// its bars and the words all come from here.
fn hears(scope: &AudioScope, view: &PresenterView) -> (bool, String) {
    const NOTHING: &str = "The others hear nothing of what you share.";
    if view.stage() == HostStage::Paused {
        let words = "The others hear nothing while sharing is paused.";
        return (false, words.to_owned());
    }
    let words = match view.sound.heard() {
        None if view.sound == RoomSound::Off => NOTHING.to_owned(),
        None => "Checking…".to_owned(),
        Some(OutgoingAudio::Off) => NOTHING.to_owned(),
        Some(OutgoingAudio::Unavailable(_)) => without_sound(scope),
        Some(OutgoingAudio::System { .. }) => {
            "The others hear all sound on this computer, calls too.".to_owned()
        }
        Some(OutgoingAudio::TestTone { .. }) => "The others hear a test tone.".to_owned(),
        Some(OutgoingAudio::Applications {
            sources, missing, ..
        }) if sources.is_empty() && *missing == 0 => scope.play_something().to_owned(),
        Some(OutgoingAudio::Applications {
            sources, missing, ..
        }) => {
            let sources: Vec<_> = sources.iter().map(String::as_str).collect();
            let heard = match &*sources {
                [] => "nothing".to_owned(),
                some => names::list(some),
            };
            let lost = match missing {
                0 => String::new(),
                1 => " One app can't be shared.".to_owned(),
                more => format!(" {more} apps can't be shared."),
            };
            format!("The others hear {heard}.{lost}")
        }
    };
    (view.sound.goes_along().unwrap_or(true), words)
}

/// Sound was wanted, and the source came without.
fn without_sound(scope: &AudioScope) -> String {
    format!("Shared without sound. {}", scope.what_helps())
}

fn quality(ui: &mut Ui, pal: &Palette, state: &mut AppState, (at, word): Room) {
    let quality = tool(at, Icon::Signal, "Quality", word);
    settings(ui, pal, state, quality, "quality", |ui, state| {
        ui.add(plain(strong(QUALITY, 13.5, pal.text_bright)));
        let saver = &mut state.room.data_saver;
        let about = "Everyone gets a smaller picture, and you upload less.";
        if switch_row(ui, pal, saver.on, SAVE, about) {
            saver.on = !saver.on;
        }
    });
}

pub const FULL: &str = "The room is full. You can let people in after someone leaves.";
/// More people than this share one line, which opens a list.
pub const FEW: usize = 3;
const ROW: f32 = 48.0;
/// Between the words of a row and its buttons.
const GAP: f32 = 12.0;

/// Everyone who wants in. Returns whom to answer, and whether to let them in.
fn requests(
    ui: &mut Ui,
    pal: &Palette,
    open: &OpenRoom,
    full: bool,
    names: Names,
    room: &mut RoomUi,
) -> Option<(String, bool)> {
    let count = open.requests.len();
    // Most of the window is for the stage. Half a row says that there are more.
    let rows = (ui.available_height() * 0.3 / ROW).floor().max(1.0) + 0.5;
    let mut answer = None;
    card(
        ui,
        pal.card,
        pal.border_soft,
        Margin::symmetric(12, 0),
        |ui| {
            ui.spacing_mut().item_spacing.y = 0.0;
            if count > FEW {
                let all = &mut room.all_requests;
                let bounds = row(ui);
                let everyone = |ui: &mut Ui, left: Rect| {
                    let mut left = words_in(ui, left);
                    icons::show(&mut left, Icon::PersonAdd, 18.0, pal.text_muted);
                    let everyone = format!("{count} people want to join");
                    let words = plain(strong(&everyone, 13.5, pal.text_bright)).truncate();
                    announce(&left.add(words), &everyone);
                };
                let show = if *all { "Hide" } else { "Show" };
                let ((), button) = place::split(ui, bounds, GAP, everyone, |ui| {
                    Button::new(show).about("who wants to join").show(ui, pal)
                });
                if button.clicked() {
                    *all = !*all;
                }
                describe(&button, |node| node.set_expanded(*all));
                if !*all {
                    return;
                }
                ui::hairline(ui, pal);
            }
            let next = match room.focus {
                Some(Focus::Request { at, admit }) => Some((at.min(count - 1), admit)),
                _ => None,
            };
            let list = ScrollArea::vertical().max_height(rows * ROW);
            list.auto_shrink([false, true]).show(ui, |ui| {
                for (at, request) in open.requests.iter().enumerate() {
                    // By person: a click that began on someone who left must not reach the next.
                    let answered = keyed(ui, &request.peer_id, |ui| {
                        let heard = open.reconnecting.is_none();
                        let possible = (heard && !full, heard);
                        let focus = next.filter(|(next, _)| *next == at).map(|(_, admit)| admit);
                        request_row(ui, pal, request, names, possible, focus)
                    });
                    let Some(Answer { admit, by_key }) = answered else {
                        continue;
                    };
                    answer = Some((request.peer_id.clone(), admit));
                    if by_key {
                        room.focus = Some(match count {
                            1 => Focus::Opener,
                            _ => Focus::Request { at, admit },
                        });
                    }
                }
            });
            if full {
                ui.add(plain(text(FULL, 12.5, pal.text_muted)));
                ui.add_space(12.0);
            }
        },
    );
    answer
}

/// Has a screen reader say that someone new is at the door.
fn announce(words: &Response, what: &str) {
    describe(words, |node| {
        node.set_role(accesskit::Role::Status);
        node.set_label(what);
        node.set_live(accesskit::Live::Polite);
    });
}

fn row(ui: &mut Ui) -> Rect {
    let size = vec2(ui.available_width(), ROW);
    ui.allocate_exact_size(size, Sense::hover()).0
}

/// The start of a row, for icons and text that is cut before it reaches the buttons.
fn words_in(ui: &mut Ui, bounds: Rect) -> Ui {
    let line = Layout::left_to_right(Align::Center);
    let mut ui = ui.new_child(UiBuilder::new().max_rect(bounds).layout(line));
    ui.spacing_mut().item_spacing.x = 8.0;
    ui.shrink_clip_rect(bounds);
    ui
}

/// What someone at the door is told.
struct Answer {
    admit: bool,
    /// Or by assistive technology, which presses a button without having focus on it.
    by_key: bool,
}

/// `can_admit` and `can_decline` say which answers reach the server. `focus` is the one that takes
/// the keyboard now.
fn request_row(
    ui: &mut Ui,
    pal: &Palette,
    request: &JoinRequest,
    names: Names,
    (can_admit, can_decline): (bool, bool),
    focus: Option<bool>,
) -> Option<Answer> {
    let caller = Caller::new(request, names);
    let detail = caller.detail();
    let Caller { name, code, friend } = caller;
    let words = |ui: &mut Ui, left: Rect| {
        let mut ui = words_in(ui, left);
        ui::avatar_with(&mut ui, pal, 32.0, name, Presence::None);
        // The name gives way before the rest, which says who this is.
        let rest = match code {
            None => 180.0,
            Some(_) if friend => 150.0,
            Some(_) => 210.0,
        };
        let room = (ui.available_width() - rest).max(60.0);
        let who = ui.scope(|ui| {
            ui.set_max_width(room);
            ui.add(plain(strong(name, 13.5, pal.text_bright)).truncate())
        });
        announce(&who.inner, &format!("{name} wants to join"));
        let asks = ui.add(plain(text("wants to join", 13.5, pal.text_muted)));
        match code {
            _ if friend => {
                let known = tag(&mut ui, pal, "Friend");
                ui::tooltip(known, pal, &detail, None);
            }
            Some(code) => {
                ui.add(plain(mono_text(code, 11.5, pal.text_dim)).truncate());
            }
            None => {
                let unknown = tag(&mut ui, pal, "Unverified");
                ui::tooltip(unknown, pal, &detail, None);
                ui::tooltip(asks, pal, &detail, None);
            }
        }
    };
    let answers = |ui: &mut Ui| {
        ui.spacing_mut().item_spacing.x = 8.0;
        let answer = |button: Response, admit| {
            // Someone with the link can type a friend's name. Make the distinction at each
            // answer, even when names are clipped or the screen reader skips the row.
            describe(&button, |node| node.set_description(detail.as_str()));
            let button = ui::explained(button, pal, name, None, &detail);
            if focus == Some(admit) {
                button.request_focus();
            }
            let by_key = !button.clicked_by(PointerButton::Primary);
            answered(&button).then_some(Answer { admit, by_key })
        };
        let decline = Button::neutral("Decline")
            .about(name)
            .enabled(can_decline)
            .show(ui, pal);
        let admit = Button::primary("Let in")
            .about(name)
            .enabled(can_admit)
            .show(ui, pal);
        answer(admit, true).or(answer(decline, false))
    };
    let bounds = row(ui);
    let ((), answer) = place::split(ui, bounds, GAP, words, answers);
    answer
}

/// Returns whether it was closed.
fn details(ctx: &Context, pal: &Palette, state: &AppState) -> bool {
    let Some((link, view, open)) =
        room(state).and_then(|(link, view)| Some((link, view, view.open()?)))
    else {
        return true;
    };
    let left = view.countdown.as_ref().map(|left| left.label());
    ui::Sheet::new("room-details", "Room details")
        .close_icon()
        .show(ctx, pal, |ui| {
            settings_group(ui, pal, None, |ui| {
                let who = watchers(link.access_policy);
                settings_row(ui, pal, "Who can join", who, |_| ());
                if let Some(left) = left {
                    settings_row(ui, pal, "Closes by itself", &left, |_| ());
                }
                settings_row(ui, pal, "Room ID", &open.room_id, |ui| {
                    let copy = CopyButton::new("Copy room ID", &open.room_id);
                    copy.kind(Kind::Ghost).icon_only().show(ui, pal)
                });
            });
        })
        .dismissed
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::host::HostEvent;
    use clarity_protocol::SharingState;

    #[test]
    fn the_sound_control_says_what_the_others_hear_now() {
        let apps = |sources: &[&str], missing| OutgoingAudio::Applications {
            sources: sources.iter().map(|&name| name.to_owned()).collect(),
            missing,
            dbfs: -30,
        };
        let room = |reading: Option<OutgoingAudio>| {
            let mut view = super::super::demo::presenter_view("alone");
            if let Some(reading) = reading {
                view.sound.measured(reading);
            }
            view
        };
        let says = |scope, reading, sound, words: &str| {
            let view = room(reading);
            assert_eq!(hears(&scope, &view), (sound, words.to_owned()));
        };
        use AudioScope::Filtered as Apps;
        says(Apps, None, true, "Checking…");
        let words = "The others hear Halo.";
        says(Apps, Some(apps(&["Halo"], 0)), true, words);
        let words = "The others hear Halo and Music. One app can't be shared.";
        says(Apps, Some(apps(&["Halo", "Music"], 1)), true, words);
        let words = "The others hear nothing. 2 apps can't be shared.";
        says(Apps, Some(apps(&[], 2)), false, words);
        // Nobody chose an app here.
        let words = "Nothing yet. Play something in an app to share it.";
        says(Apps, Some(apps(&[], 0)), true, words);
        let gone = OutgoingAudio::Unavailable("0x88890004".to_owned());
        let words = "Shared without sound. Change the source to add it.";
        says(Apps, Some(gone), false, words);
        let nothing = "The others hear nothing of what you share.";
        says(AudioScope::Off, Some(OutgoingAudio::Off), false, nothing);
        #[cfg(windows)]
        {
            let one = AudioScope::Application("Halo".to_owned());
            let words = "Nothing yet. Play something in the app you chose.";
            says(one, Some(apps(&[], 0)), true, words);
            let none = OutgoingAudio::Unavailable(AudioScope::NO_SINGLE_APPS.to_owned());
            let words = "Shared without sound. This version of Windows can't share the sound of \
                         single apps.";
            says(AudioScope::Unsupported, Some(none), false, words);
        }

        let mut view = room(Some(apps(&["Halo"], 0)));
        view.sound.switch();
        assert_eq!(hears(&Apps, &view), (false, nothing.to_owned()));
        view.sound.switch();
        view.on(HostEvent::Sharing(SharingState::Paused));
        view.sound.measured(apps(&["Halo"], 0));
        let paused = "The others hear nothing while sharing is paused.";
        assert_eq!(hears(&Apps, &view), (false, paused.to_owned()));
    }

    #[test]
    fn the_bars_reach_from_silence_to_the_limit() {
        assert_eq!([-96, QUIET, -30, 0].map(loudness), [0.0, 0.0, 0.5, 1.0]);
    }
}
