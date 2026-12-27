//! The viewer's side of the room: watching what someone else shares.

use clarity_client::viewer::{EndReason, ViewerCommand};
use eframe::egui::{Context, CursorIcon, Key, PointerButton, Rect, Response, Sense, Ui};

use super::room_people::here;
use super::room_stage::{fit, message, paint_pointer, paint_video, stage, video_bounds};
use super::{
    Focus, Parts, Pill, Side, Tab, Title, over_picture, room_stats, surface, tool, way_back,
};
use crate::groups::{Groups, Roster};
use crate::icons::Icon;
use crate::placement::{Move, Placement};
use crate::screen_tools::{self, Fits, Look, Tools, pressed};
use crate::state::{AppState, RoomReturn, Screen, Session, StageFit, UNREACHABLE};
use crate::theme::Palette;
use crate::ui::{Button, Kind, Select, Size, Tone, banner, context_menu, fill_around, focus_ring};
use crate::volume::Sound;
use crate::watch::{ViewerView, WatchBanner, WatchEnd, WatchPhase, WatchStage};

pub(super) struct Viewer;

impl Side for Viewer {
    fn title(&self, state: &AppState) -> Title {
        let Some(view) = state.session.watching() else {
            return Title::default();
        };
        let mut facts = Vec::new();
        if view.can_chat() {
            facts.extend(view.here.map(|count| here(count as usize)));
            facts.extend(view.countdown.as_ref().map(|left| left.label()));
        }
        Title {
            name: view.title(),
            pill: match view.stage() {
                WatchStage::Watching(None) => Pill::Live,
                WatchStage::Paused => Pill::Paused,
                _ => Pill::None,
            },
            facts,
            // The stage says the rest, or shows it.
            ..Title::default()
        }
    }

    fn parts(&self, state: &AppState) -> Parts {
        let Some(view) = state.session.watching() else {
            return Parts::default();
        };
        let stage = view.stage();
        let away = matches!(state.room.placement, Placement::Window(_));
        let here = stage.has_picture() && !away;
        Parts {
            picture: here,
            tabs: Tab::of(&state.session),
            controls: here,
            shared: view.can_chat() && stage != WatchStage::NotSharing,
            notices: matches!(stage, WatchStage::Watching(Some(_))),
            step: away || matches!(stage, WatchStage::PictureLost | WatchStage::Ended(_)),
        }
    }

    fn notices(&self, ui: &mut Ui, pal: &Palette, state: &mut AppState, _: &Roster) {
        let Some(view) = state.session.watching() else {
            return;
        };
        let WatchStage::Watching(Some(trouble)) = view.stage() else {
            return;
        };
        let trouble = match trouble {
            WatchBanner::ServerLost => format!("{UNREACHABLE} You can keep watching."),
            WatchBanner::PresenterAway => {
                let who = view.presenter_first();
                format!("{who} is reconnecting. You can keep watching.")
            }
        };
        banner(ui, pal, Tone::Warning, &trouble, None);
    }

    fn stage(
        &self,
        ui: &mut Ui,
        pal: &Palette,
        state: &mut AppState,
        groups: &mut Groups,
        clear: Rect,
    ) -> Response {
        match state.room.placement {
            Placement::Window(_) => elsewhere(ui, pal, state, clear),
            Placement::Stage | Placement::Theatre | Placement::Full => {
                screen(ui, pal, state, groups, clear)
            }
        }
    }

    fn controls(&self, ui: &mut Ui, pal: &Palette, state: &mut AppState, at: (Look, f32)) {
        let (at, width) = at;
        let Some(view) = state.session.watching() else {
            return;
        };
        let (who, playing) = (view.presenter_name().to_owned(), plays(view));
        // The system draws native video itself, always whole and without a pointer.
        let inspects = view.stage().has_picture() && !view.native_video;
        let fits = match at {
            Look::Over => Fits::over(width - AMONG),
            Look::Bar => match width {
                656.0.. => Fits::All,
                560.0.. => Fits::Buttons,
                _ => Fits::Few,
            },
        };
        let Some(tools) = tools(state, &who) else {
            return;
        };
        let act = tools.show(ui, pal, (at, fits), |ui| {
            if inspects {
                if at == Look::Bar || fits != Fits::Few {
                    size(ui, pal, state, at);
                }
                let pointer = tool(at, Icon::Pointer, "Pointer", width >= ROOMY)
                    .pressed(state.room.pointing)
                    .enabled(playing)
                    .hint(POINT);
                if pointer.show(ui, pal).clicked() {
                    state.room.pointing = !state.room.pointing;
                }
            }
            way_back(ui, pal, state);
        });
        if let Some(act) = act {
            does(state, act);
        }
    }

    fn end(&self, ui: &mut Ui, pal: &Palette, state: &mut AppState) {
        let leave = Button::danger(LEAVE).icon(Icon::Leave).size(Size::Large);
        if leave.show(ui, pal).clicked() {
            state.leave_session();
        }
    }
}

const LEAVE: &str = "Leave room";
const POINT: &str = "Click or draw to show something to everyone. Holding Shift does the same.";
/// What a room has among the controls over a picture: the size, the pointer, the chat and the way
/// out of theatre.
const AMONG: f32 = 256.0;

/// The room as one of the shared screens of the app.
fn tools<'a>(state: &AppState, who: &'a str) -> Option<Tools<'a>> {
    let view = state.session.watching()?;
    let readout = view.pixels().map(|size| {
        let fps = view.fps.map(|fps| fps.round() as u32);
        let loss = room_stats::loss(view.packets_lost, view.packets_received);
        screen_tools::readout(size, fps, view.bitrate_kbps, loss)
    });
    Some(Tools {
        name: who,
        picture: view.stage().has_picture(),
        placement: state.room.placement,
        sound: Some(view.volume),
        saving: state.room.data_saver.on,
        reduced: false,
        readout,
        home: if view.native_video {
            screen_tools::Home::NativeRoom
        } else {
            screen_tools::Home::Room
        },
        stop: (Icon::Leave, LEAVE),
    })
}

fn does(state: &mut AppState, act: screen_tools::Act) {
    use screen_tools::Act;
    match act {
        Act::FullScreen => state.room.place(Move::FullScreen),
        Act::PopOut | Act::PictureInPicture => {
            let pixels = state.session.watching().and_then(ViewerView::pixels);
            let ratio = pixels.map_or(16.0 / 9.0, |(width, height)| width as f32 / height as f32);
            let ratio = ratio.clamp(0.25, 4.0);
            state.room.place(if act == Act::PictureInPicture {
                Move::PictureInPicture {
                    ratio,
                    corner: egui::Align2::RIGHT_BOTTOM,
                }
            } else {
                Move::PopOut { ratio }
            });
        }
        Act::BringBack => {
            state.room.place(Move::Back);
            state.room.focus = Some(Focus::Screen);
            state.go(Screen::Room);
        }
        Act::KeepOnTop => state.room.place(Move::KeepOnTop),
        Act::Sound(sound) => {
            let Some(view) = state.session.watching_mut() else {
                return;
            };
            match sound {
                Sound::Mute => {
                    view.volume.toggle();
                }
                Sound::Level(percent, dragging) => {
                    view.volume.set(percent.min(100), dragging);
                }
            }
            // Heard at once, also while the slider moves.
            let level = view.volume.level();
            state.watch_command(ViewerCommand::SetVolume(level));
        }
        Act::Save => state.room.data_saver.on = !state.room.data_saver.on,
        Act::Stop => state.leave_session(),
    }
}

/// All of the stage: the picture, and what keeps it from being seen.
fn screen(
    ui: &mut Ui,
    pal: &Palette,
    state: &mut AppState,
    groups: &mut Groups,
    clear: Rect,
) -> Response {
    let over = picture(ui, pal, state);
    let Some(view) = state.session.watching() else {
        return over;
    };
    if view.stage().has_picture() && !plays(view) {
        // The last picture stays, but nobody should take it for a live one.
        let veil = pal.stage.gamma_multiply(0.84);
        ui.painter().rect_filled(ui.max_rect(), 0, veil);
    }
    let chat = conversation(state, view, groups);
    let back = state.room_return.label();
    match words(ui, pal, clear, view, back, chat) {
        None => {}
        Some(Act::Leave) => state.leave_session(),
        Some(Act::Reconnect) => state.watch_command(ViewerCommand::RestartIce),
        Some(Act::Join) => {
            let url = view.url.clone();
            state.join_room(url);
        }
        Some(Act::Message(chat)) => {
            state.leave_session();
            groups.open_direct(&chat);
            state.go(Screen::Groups);
        }
    }
    over
}

/// The stage while the picture is in a window of its own.
fn elsewhere(ui: &mut Ui, pal: &Palette, state: &mut AppState, clear: Rect) -> Response {
    let over = stage(ui, None);
    ui.painter()
        .rect_filled(ui.max_rect(), 0, surface(pal, false));
    let title = "This screen is in its own window";
    let act = message(ui, pal, clear, Some(Icon::Popout), title, "", |ui| {
        let back = Button::primary("Bring back").size(Size::Large);
        let back = back.show(ui, pal).clicked();
        let leave = Button::new(LEAVE).size(Size::Large).show(ui, pal);
        let leave = leave.clicked().then_some(screen_tools::Act::Stop);
        back.then_some(screen_tools::Act::BringBack).or(leave)
    });
    if let Some(act) = act {
        does(state, act);
    }
    over
}

/// Draws that window, if there is one.
pub(super) fn window(ctx: &Context, pal: &Palette, state: &mut AppState, groups: &mut Groups) {
    let Placement::Window(window) = state.room.placement else {
        return;
    };
    let Some(view) = state.session.watching() else {
        return;
    };
    let id = ("room screen", view.room_code.clone());
    let ((), closed) = window.show(ctx, id, view.title(), |ui| {
        let all = ui.max_rect();
        let over = screen(ui, pal, state, groups, all);
        let view = state.session.watching();
        let picture = view.is_some_and(|view| view.stage().has_picture());
        over_picture(ui, pal, state, &Viewer, &over, picture);
        if window.full_screen_key(ui) {
            state.room.place(Move::FullScreen);
        }
    });
    if closed {
        state.room.place(Move::Back);
        ctx.request_repaint();
    } else if state.room.placement == Placement::Stage && state.on_screen(Screen::Room) {
        // Somebody brought it back to the page, so show that.
        crate::show_window(ctx);
    }
}

/// Whether the picture is what the presenter shows now. Nobody points at an old one.
fn plays(view: &ViewerView) -> bool {
    matches!(view.stage(), WatchStage::Watching(_))
}

/// From this width on the bar has room for a word.
const ROOMY: f32 = 760.0;

/// What someone chose on the stage. Done after drawing, which holds on to the session.
enum Act {
    Leave,
    Reconnect,
    Join,
    /// Leaves for the direct messages with whoever presented.
    Message(String),
}

/// The direct messages with the presenter of a room that is over, to ask what comes next. None when
/// the way back may lead there already.
fn conversation(state: &AppState, view: &ViewerView, groups: &Groups) -> Option<String> {
    let WatchPhase::Ended(
        WatchEnd::Lost | WatchEnd::Room(EndReason::RoomClosed | EndReason::RoomExpired),
    ) = view.phase
    else {
        return None;
    };
    let presenter = view.presenter.as_ref()?;
    (state.room_return == RoomReturn::Home)
        .then(|| groups.conversations())?
        .into_iter()
        .find(|chat| chat.name.is_none() && chat.context == presenter.code)
        .map(|chat| chat.group)
}

/// The message over the stage, unless the picture plays.
fn words(
    ui: &mut Ui,
    pal: &Palette,
    clear: Rect,
    view: &ViewerView,
    back: &str,
    chat: Option<String>,
) -> Option<Act> {
    let who = view.presenter_name();
    let named = view.presenter_first();
    let leave = |label| (label, Kind::Neutral, Act::Leave);
    let again = |label| (label, Kind::Primary, Act::Reconnect);
    let (icon, title, body, actions) = match view.stage() {
        WatchStage::Watching(_) => return None,
        WatchStage::Joining => (
            None,
            "Joining the room…".into(),
            String::new(),
            vec![leave("Cancel")],
        ),
        WatchStage::Waiting => (
            Some(Icon::Clock),
            "Waiting to be let in".into(),
            format!("{named} has your request."),
            vec![leave("Cancel")],
        ),
        WatchStage::NotSharing => (
            Some(Icon::Monitor),
            format!("Waiting for {who} to share"),
            "You're in. The screen appears here by itself.".into(),
            vec![leave(LEAVE)],
        ),
        WatchStage::Paused => (
            Some(Icon::Pause),
            "Sharing is paused".into(),
            format!("The screen comes back when {who} resumes."),
            vec![leave(LEAVE)],
        ),
        WatchStage::PresenterAway => (
            Some(Icon::Clock),
            format!("{named} is away"),
            "The room stays open for a while in case they come back.".into(),
            vec![leave(LEAVE)],
        ),
        WatchStage::ServerLost { picture } => {
            let out = leave(if view.can_chat() { LEAVE } else { "Cancel" });
            (
                None,
                "Can't reach the server".into(),
                "Trying again…".into(),
                // It is among the controls of the last picture.
                if picture { vec![] } else { vec![out] },
            )
        }
        WatchStage::Starting => (
            None,
            "Waiting for the picture…".into(),
            String::new(),
            vec![leave(LEAVE)],
        ),
        WatchStage::Reconnecting { .. } => (
            None,
            "Reconnecting…".into(),
            format!("The connection to {who} was lost."),
            vec![("Try again", Kind::Neutral, Act::Reconnect)],
        ),
        WatchStage::PictureLost => (
            Some(Icon::Warning),
            "The picture didn't come back".into(),
            "Check your internet connection, then try again.".into(),
            vec![again("Try again"), leave(LEAVE)],
        ),
        WatchStage::Ended(end) => {
            let icon = match end {
                WatchEnd::Room(EndReason::RoomExpired | EndReason::RequestExpired) => Icon::Clock,
                WatchEnd::Room(_) => Icon::Leave,
                WatchEnd::Refused(_) | WatchEnd::Lost | WatchEnd::Failed(_) => Icon::Warning,
            };
            let mut actions = match end.retry() {
                Some(retry) => vec![(retry, Kind::Primary, Act::Join), leave(back)],
                None => vec![(back, Kind::Primary, Act::Leave)],
            };
            actions.extend(chat.map(|chat| ("Message", Kind::Neutral, Act::Message(chat))));
            (
                Some(icon),
                end.headline().into(),
                end.detail(named),
                actions,
            )
        }
    };
    message(ui, pal, clear, icon, &title, &body, |ui| {
        let mut act = None;
        for (label, kind, then) in actions {
            let about = match &then {
                Act::Message(_) => who,
                _ => "",
            };
            let button = Button::new(label).about(about).kind(kind);
            let button = button.size(Size::Large);
            if button.show(ui, pal).clicked() {
                act = Some(then);
            }
        }
        act
    })
}

/// Fills the stage, and paints the picture if there is one. Returns what the controls lie over.
fn picture(ui: &mut Ui, pal: &Palette, state: &mut AppState) -> Response {
    let area = ui.max_rect();
    let Session::Watching { link, view } = &mut state.session else {
        return stage(ui, None);
    };
    let shown = view.stage().has_picture();
    let name = format!("Screen of {}", view.presenter_name());
    let over = stage(
        ui,
        shown.then_some((name.as_str(), Sense::click_and_drag())),
    );
    if shown {
        link.refresh(ui.ctx(), &mut view.picture);
        offers(ui, pal, state, &over);
    }
    let Session::Watching { view, .. } = &mut state.session else {
        return over;
    };
    let playing = plays(view);
    let fill = surface(pal, shown);
    let pixels = view.pixels().filter(|_| shown);
    if view.native_video {
        // The video lies on a Wayland subsurface below the window, and only its own rect may stay
        // unpainted. A hole as big as the stage would show the desktop beside it, and so would one
        // that outlives the picture. The system places the video in this rect.
        let hole = pixels.map(|(width, height)| fit(area, width as f32 / height as f32));
        view.stage_rect = hole;
        match hole {
            Some(hole) => fill_around(ui.painter(), area, hole, fill),
            None => {
                ui.painter().rect_filled(area, 0, fill);
            }
        }
    } else {
        // The shell reads this as "no hole".
        view.stage_rect = None;
        ui.painter().rect_filled(area, 0, fill);
        if let (Some(texture), Some(pixels)) = (view.picture.texture().cloned(), pixels) {
            if playing {
                inspect(ui, state, &over, pixels);
            }
            let bounds = video_bounds(area, pixels, state.stage_fit, ui.pixels_per_point());
            paint_video(ui.painter(), area, bounds, &texture);
            if let Some(view) = state.session.watching() {
                paint_pointer(ui.painter(), area, bounds, &view.pointer);
            }
        }
    }
    if state.room.placement == Placement::Stage {
        // Inside the edge, because there may be nothing outside of it. With the window to itself it
        // needs no ring: the keyboard cannot be anywhere else.
        focus_ring(ui, area.shrink(4.0), 4.0, &over);
    }
    over
}

/// What can be done with the picture itself: Enter fills the display, and there is a menu.
fn offers(ui: &mut Ui, pal: &Palette, state: &mut AppState, over: &Response) {
    let fill = pressed(ui, over).then_some(screen_tools::Act::FullScreen);
    let Some(who) = state.session.watching().map(|view| view.presenter_name()) else {
        return;
    };
    let Some(tools) = tools(state, who) else {
        return;
    };
    let mut act = fill;
    context_menu(ui, pal, over, |ui| {
        act = tools.menu(ui, pal).or(act.take());
    });
    if let Some(act) = act {
        does(state, act);
    }
}

/// A click on the picture zooms to its actual size there, and back. With Shift, or while the pointer
/// is on, it shows the place to everyone instead, and dragging draws.
fn inspect(ui: &mut Ui, state: &mut AppState, over: &Response, pixels: (u32, u32)) {
    let area = over.rect;
    let bounds = video_bounds(area, pixels, state.stage_fit, ui.pixels_per_point());
    let hit = area.intersect(bounds);
    let typing = ui.ctx().text_edit_focused();
    let whole = ui.input(|input| input.modifiers.is_none() && input.key_pressed(Key::F));
    if !typing && whole {
        state.stage_fit = StageFit::Fit;
    }
    let pointing = state.room.pointing || ui.input(|input| input.modifiers.shift);
    let zoomed = matches!(state.stage_fit, StageFit::Native(..));
    if over.hover_pos().is_some_and(|at| hit.contains(at)) {
        ui.ctx().set_cursor_icon(match (pointing, zoomed) {
            (true, _) => CursorIcon::Crosshair,
            (false, true) => CursorIcon::ZoomOut,
            (false, false) => CursorIcon::ZoomIn,
        });
    }
    // Points travel to everyone, so a line sends about twelve of them in a second.
    let last = over.id.with("last point");
    let now = ui.input(|input| input.time);
    let due = ui.data(|data| data.get_temp::<f64>(last).is_none_or(|at| now - at >= 0.08));
    let drawing = pointing && over.dragged_by(PointerButton::Primary) && due;
    let clicked = over.clicked_by(PointerButton::Primary);
    let Some(at) = over
        .interact_pointer_pos()
        .filter(|at| hit.contains(*at) && (clicked || drawing))
    else {
        return;
    };
    let share = (at - bounds.min) / bounds.size() * f32::from(u16::MAX);
    let (x, y) = (share.x as u16, share.y as u16);
    if pointing {
        ui.data_mut(|data| data.insert_temp(last, now));
        if let Session::Watching { link, .. } = &state.session {
            link.command(ViewerCommand::Point(x, y));
        }
    } else {
        state.stage_fit = if zoomed {
            StageFit::Fit
        } else {
            StageFit::Native(x, y)
        };
    }
}

fn size(ui: &mut Ui, pal: &Palette, state: &mut AppState, at: Look) {
    #[derive(Clone, Copy, PartialEq)]
    enum Fit {
        Whole,
        Fill,
        Actual,
    }
    let now = match state.stage_fit {
        StageFit::Fit => Fit::Whole,
        StageFit::Fill => Fit::Fill,
        StageFit::Native(..) => Fit::Actual,
    };
    let options = [
        (Fit::Whole, "Fit"),
        (Fit::Fill, "Fill"),
        (Fit::Actual, "Actual size"),
    ];
    // While the pointer is on, a click points.
    let keys = match (now, state.room.pointing) {
        (Fit::Whole, false) => {
            "Click the screen for its actual size. Click again or press F to go back."
        }
        (Fit::Whole, true) => "",
        (Fit::Fill, false) => {
            "Cuts off the edges. Click the screen for its actual size, or press F to fit."
        }
        (Fit::Actual, false) => "Click the screen or press F to fit.",
        (Fit::Fill | Fit::Actual, true) => "Press F to fit.",
    };
    let mut select = Select::new("Picture size").width(128.0).hint(keys);
    if at == Look::Bar {
        select = select.large();
    }
    if let Some(picked) = select.show(ui, pal, &options, now) {
        state.stage_fit = match picked {
            Fit::Whole => StageFit::Fit,
            Fit::Fill => StageFit::Fill,
            Fit::Actual => StageFit::Native(u16::MAX / 2, u16::MAX / 2),
        };
    }
}
